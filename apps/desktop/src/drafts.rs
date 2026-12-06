//! Durable per-session composer drafts persisted to `drafts.json`.
//!
//! Corrupt files are backed up aside as `drafts.json.corrupt-<unix-seconds>`
//! before falling back to empty, empty drafts are never stored, and writes go
//! through a temporary sibling file so a crash mid-flush cannot truncate the
//! previous revision.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Maximum number of sessions with a stored draft; oldest entries are evicted
/// in a batch once the cap is exceeded.
const DRAFT_ENTRY_CAP: usize = 200;
const DRAFT_ENTRY_RETAIN: usize = 128;
/// Drafts larger than this are kept for the running session but not persisted,
/// so an accidental paste of a huge log cannot bloat `drafts.json`. Any
/// previously saved draft for the same session is left untouched rather than
/// deleted.
const DRAFT_PERSIST_LIMIT: usize = 256 * 1024;
/// Schema version of persisted drafts.
const DRAFT_SCHEMA_VERSION: u32 = 1;

/// Human-facing size of [`persist_limit`] for UI notices.
pub fn persist_limit_display() -> String {
    if DRAFT_PERSIST_LIMIT.is_multiple_of(1024) {
        format!("{} KB", DRAFT_PERSIST_LIMIT / 1024)
    } else {
        format!("{} bytes", DRAFT_PERSIST_LIMIT)
    }
}

/// The persist limit in bytes, for callers that need to distinguish the
/// oversize case from other `set()` failures.
pub fn persist_limit() -> usize {
    DRAFT_PERSIST_LIMIT
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DraftEntry {
    content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<String>,
    updated_at: i64,
}

fn default_draft_schema_version() -> u32 {
    DRAFT_SCHEMA_VERSION
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct DraftFile {
    #[serde(default = "default_draft_schema_version")]
    version: u32,
    drafts: BTreeMap<String, DraftEntry>,
}

/// In-memory draft table backed by `drafts.json` in the desktop config dir.
pub struct DraftStore {
    path: Option<PathBuf>,
    entries: BTreeMap<String, DraftEntry>,
    dirty: bool,
}

impl DraftStore {
    pub fn load() -> Self {
        let path = crate::preferences::default_config_dir().map(|dir| dir.join("drafts.json"));
        Self::load_from(path)
    }

    fn load_from(path: Option<PathBuf>) -> Self {
        let entries = path
            .as_deref()
            .and_then(|path| match fs::read(path) {
                Ok(bytes) => match serde_json::from_slice::<DraftFile>(&bytes) {
                    Ok(mut file) => {
                        // Unknown future versions are read leniently so a downgrade
                        // does not discard recoverable drafts.
                        if file.version > DRAFT_SCHEMA_VERSION {
                            log::warn!(
                                "drafts file version {} is newer than supported {}; loading leniently",
                                file.version,
                                DRAFT_SCHEMA_VERSION
                            );
                            file.version = DRAFT_SCHEMA_VERSION;
                        }
                        Some(file.drafts)
                    }
                    Err(error) => {
                        if let Some(backup) = backup_corrupt_drafts(path) {
                            log::warn!(
                                "corrupt drafts file moved to {} ({error})",
                                backup.display()
                            );
                        }
                        None
                    }
                },
                Err(_) => None,
            })
            .unwrap_or_default();
        Self {
            path,
            entries,
            dirty: false,
        }
    }

    pub fn get(&self, session_id: &str) -> Option<&str> {
        self.entries
            .get(session_id)
            .map(|entry| entry.content.as_str())
            .filter(|content| !content.trim().is_empty())
    }

    pub fn get_attachments(&self, session_id: &str) -> &[String] {
        self.entries
            .get(session_id)
            .map(|entry| entry.attachments.as_slice())
            .unwrap_or(&[])
    }

    /// Records `content` as the draft for `session_id`, removing the entry when
    /// the draft becomes blank. Returns true when the stored value changed.
    pub fn set(&mut self, session_id: &str, content: &str) -> bool {
        self.set_with_attachments(session_id, content, &[])
    }

    /// Records `content` and `attachments` as the draft for `session_id`,
    /// removing the entry only when both become empty.
    pub fn set_with_attachments(
        &mut self,
        session_id: &str,
        content: &str,
        attachments: &[String],
    ) -> bool {
        if content.trim().is_empty() && attachments.is_empty() {
            return self.remove(session_id);
        }
        if content.len() > DRAFT_PERSIST_LIMIT {
            // Never delete an existing saved draft just because the new content
            // is too large to persist. The oversized text stays in the live
            // editor buffer; the last persisted revision is preserved.
            return false;
        }
        let updated_at = chrono::Utc::now().timestamp();
        let unchanged = self
            .entries
            .get(session_id)
            .is_some_and(|entry| entry.content == content && entry.attachments == attachments);
        if unchanged {
            return false;
        }
        self.entries.insert(
            session_id.to_string(),
            DraftEntry {
                content: content.to_string(),
                attachments: attachments.to_vec(),
                updated_at,
            },
        );
        self.trim_to_cap();
        self.dirty = true;
        true
    }

    pub fn remove(&mut self, session_id: &str) -> bool {
        if self.entries.remove(session_id).is_some() {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Serializes dirty drafts and returns `(path, bytes)` so callers can offload
    /// the blocking file write to a background executor while clearing `dirty`.
    pub fn snapshot_for_flush(&mut self) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
        if !self.dirty {
            return Ok(None);
        }
        let Some(path) = self.path.clone() else {
            self.dirty = false;
            return Ok(None);
        };
        let file = DraftFile {
            version: DRAFT_SCHEMA_VERSION,
            drafts: self.entries.clone(),
        };
        let bytes = serde_json::to_vec(&file)
            .map_err(|error| format!("could not serialize drafts: {error}"))?;
        self.dirty = false;
        Ok(Some((path, bytes)))
    }

    /// Writes a serialized draft snapshot atomically to `path`.
    pub fn write_snapshot(path: &Path, bytes: &[u8]) -> Result<(), String> {
        let parent = path
            .parent()
            .ok_or_else(|| format!("drafts path has no parent: {}", path.display()))?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, bytes)
            .map_err(|error| format!("could not write {}: {error}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, path) {
            #[cfg(windows)]
            if path.exists() {
                fs::remove_file(path)
                    .and_then(|_| fs::rename(&temporary, path))
                    .map_err(|replace| {
                        format!(
                            "could not replace {} after {error}: {replace}",
                            path.display()
                        )
                    })?;
                return Ok(());
            }
            let _ = fs::remove_file(&temporary);
            return Err(format!("could not replace {}: {error}", path.display()));
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), String> {
        if let Some((path, bytes)) = self.snapshot_for_flush()? {
            if let Err(error) = Self::write_snapshot(&path, &bytes) {
                self.dirty = true;
                return Err(error);
            }
        }
        Ok(())
    }

    fn trim_to_cap(&mut self) {
        if self.entries.len() <= DRAFT_ENTRY_CAP {
            return;
        }
        let mut order: Vec<(String, i64)> = self
            .entries
            .iter()
            .map(|(id, entry)| (id.clone(), entry.updated_at))
            .collect();
        order.sort_unstable_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        for (id, _) in order {
            if self.entries.len() <= DRAFT_ENTRY_RETAIN {
                break;
            }
            self.entries.remove(&id);
        }
    }
}

fn backup_corrupt_drafts(path: &Path) -> Option<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let file_name = path.file_name()?.to_string_lossy();
    let mut candidate = path.with_file_name(format!("{file_name}.corrupt-{stamp}"));
    let mut suffix = 1u32;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{file_name}.corrupt-{stamp}-{suffix}"));
        suffix = suffix.saturating_add(1);
    }
    fs::rename(path, &candidate).ok()?;
    Some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn store_in(directory: &tempfile::TempDir) -> DraftStore {
        DraftStore::load_from(Some(directory.path().join("drafts.json")))
    }

    #[test]
    fn drafts_round_trip_and_empty_drafts_are_dropped() {
        let directory = tempfile::tempdir().expect("temp directory");
        let mut store = store_in(&directory);
        assert!(store.set("session-a", "unfinished prompt"));
        assert!(!store.set("session-b", "   "));
        store.flush().expect("flush");

        let reloaded = store_in(&directory);
        assert_eq!(reloaded.get("session-a"), Some("unfinished prompt"));
        assert_eq!(reloaded.get("session-b"), None);

        let mut store = reloaded;
        assert!(store.set("session-a", ""));
        store.flush().expect("flush");
        assert_eq!(store_in(&directory).get("session-a"), None);
    }

    #[test]
    fn unchanged_sets_do_not_mark_the_store_dirty() {
        let mut store = DraftStore::load_from(None);
        assert!(store.set("session-a", "draft"));
        assert!(!store.set("session-a", "draft"));
        let _ = store.flush();
        assert!(!store.is_dirty());
    }

    #[test]
    fn corrupt_files_fall_back_to_an_empty_store() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("drafts.json");
        fs::write(&path, b"not json").expect("write corrupt drafts");
        let mut store = DraftStore::load_from(Some(path));
        assert_eq!(store.get("session-a"), None);
        let backups: Vec<_> = fs::read_dir(directory.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("drafts.json.corrupt-"))
            })
            .collect();
        assert_eq!(backups.len(), 1, "corrupt drafts file must be backed up");
        assert!(store.set("session-a", "recovered"));
        store.flush().expect("flush over corrupt file");
        assert_eq!(store_in(&directory).get("session-a"), Some("recovered"));
    }

    #[test]
    fn oversized_drafts_are_not_persisted_and_do_not_delete_saved_drafts() {
        let directory = tempfile::tempdir().expect("temp directory");
        let mut store = store_in(&directory);
        let huge = "x".repeat(DRAFT_PERSIST_LIMIT + 1);

        // A first oversized draft has nothing to replace.
        assert!(!store.set("session-a", &huge));
        assert_eq!(store.get("session-a"), None);

        // A later oversized draft must not erase the last persisted revision.
        assert!(store.set("session-a", "keep me"));
        assert!(!store.set("session-a", &huge));
        assert_eq!(store.get("session-a"), Some("keep me"));
    }

    #[test]
    fn entry_cap_evicts_the_oldest_drafts() {
        let mut store = DraftStore::load_from(None);
        for index in 0..(DRAFT_ENTRY_CAP + 5) {
            store.set(&format!("session-{index}"), "draft");
        }
        assert!(store.entries.len() <= DRAFT_ENTRY_CAP);
        assert_eq!(
            store.get(&format!("session-{}", DRAFT_ENTRY_CAP + 4)),
            Some("draft")
        );
    }

    #[test]
    fn attachment_only_drafts_round_trip() {
        let directory = tempfile::tempdir().expect("temp directory");
        let mut store = store_in(&directory);
        let attachments = vec!["/tmp/screenshot.png".to_string()];
        assert!(store.set_with_attachments("session-a", "", &attachments));
        store.flush().expect("flush");

        let reloaded = store_in(&directory);
        assert_eq!(reloaded.get("session-a"), None);
        assert_eq!(
            reloaded.get_attachments("session-a"),
            attachments.as_slice()
        );
    }

    #[test]
    fn loads_legacy_drafts_without_version_field() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("drafts.json");
        fs::write(
            &path,
            br#"{"drafts":{"session-a":{"content":"legacy","attachments":[],"updated_at":1}}}"#,
        )
        .expect("write legacy drafts");

        let store = store_in(&directory);
        assert_eq!(store.get("session-a"), Some("legacy"));
    }

    #[test]
    fn persists_schema_version_and_reads_future_versions_leniently() {
        let directory = tempfile::tempdir().expect("temp directory");
        let mut store = store_in(&directory);
        assert!(store.set("session-a", "hello"));
        store.flush().expect("flush");

        let raw = fs::read_to_string(directory.path().join("drafts.json")).expect("read drafts");
        let value: serde_json::Value = serde_json::from_str(&raw).expect("parse drafts json");
        assert_eq!(value["version"], DRAFT_SCHEMA_VERSION);

        fs::write(
            directory.path().join("drafts.json"),
            br#"{"version":99,"drafts":{"session-a":{"content":"future","attachments":[],"updated_at":1}}}"#,
        )
        .expect("write future drafts");
        let reloaded = store_in(&directory);
        assert_eq!(reloaded.get("session-a"), Some("future"));
    }
}
