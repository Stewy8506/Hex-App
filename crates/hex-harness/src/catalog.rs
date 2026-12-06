//! Durable UI-session → harness-instance catalog.
//!
//! Persisted beside `preferences.json` so a restart resumes every session
//! against the backend that owns it. Deliberately not an event store: the
//! runtime owns transcript state; this only records routing identity.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::instance::{HarnessInstanceId, HarnessKind};

/// Schema version of the on-disk catalog.
pub const CATALOG_VERSION: u32 = 1;

/// One routed session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogEntry {
    pub instance_id: HarnessInstanceId,
    pub kind: HarnessKind,
    pub native_session_id: String,
    /// The owning harness can be asked to resume this session after a restart.
    pub can_resume: bool,
    /// Last time this entry was touched (epoch milliseconds).
    pub updated_at_ms: i64,
}

impl Default for CatalogEntry {
    fn default() -> Self {
        Self {
            instance_id: HarnessInstanceId::hex(),
            kind: HarnessKind::Hex,
            native_session_id: String::new(),
            can_resume: true,
            updated_at_ms: 0,
        }
    }
}

impl CatalogEntry {
    pub fn new(
        instance_id: impl Into<HarnessInstanceId>,
        kind: HarnessKind,
        native_session_id: impl Into<String>,
    ) -> Self {
        Self {
            instance_id: instance_id.into(),
            kind,
            native_session_id: native_session_id.into(),
            can_resume: false,
            updated_at_ms: now_ms(),
        }
    }

    pub fn with_resume(mut self, can_resume: bool) -> Self {
        self.can_resume = can_resume;
        self
    }
}

/// UI session id → routing entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionCatalog {
    pub version: u32,
    pub entries: BTreeMap<String, CatalogEntry>,
}

impl Default for SessionCatalog {
    fn default() -> Self {
        Self {
            version: CATALOG_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

impl SessionCatalog {
    /// Load the catalog at `path`, falling back to an empty catalog when it is
    /// absent. A corrupt file is reported to the caller (and left on disk) so
    /// routing is never silently rewritten from a bad read.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(format!("could not read session catalog: {err}")),
        };
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut catalog: Self =
            serde_json::from_str(&text).map_err(|err| format!("invalid session catalog: {err}"))?;
        // Unknown future versions are read leniently: entries that still parse
        // win over losing every routing decision.
        if catalog.version > CATALOG_VERSION {
            catalog.version = CATALOG_VERSION;
        }
        Ok(catalog)
    }

    /// Load, or recover with an empty catalog when the file is unreadable.
    pub fn load_or_default(path: &Path) -> Self {
        Self::load(path).unwrap_or_default()
    }

    /// Atomically persist the catalog (write-and-rename), creating parents.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|err| format!("could not encode session catalog: {err}"))?;
        crate::atomic_write(path, text.as_bytes())
            .map_err(|err| format!("could not write session catalog: {err}"))
    }

    /// Record (or replace) the routing entry for a UI session.
    pub fn record(&mut self, session_id: impl Into<String>, entry: CatalogEntry) {
        self.entries.insert(session_id.into(), entry);
    }

    /// Record a native id for an existing instance, preserving `can_resume`.
    pub fn record_session(
        &mut self,
        session_id: &str,
        instance_id: &HarnessInstanceId,
        kind: HarnessKind,
        native_session_id: &str,
        can_resume: bool,
    ) {
        let entry = CatalogEntry {
            instance_id: instance_id.clone(),
            kind,
            native_session_id: native_session_id.to_string(),
            can_resume,
            updated_at_ms: now_ms(),
        };
        self.entries.insert(session_id.to_string(), entry);
    }

    pub fn get(&self, session_id: &str) -> Option<&CatalogEntry> {
        self.entries.get(session_id)
    }

    pub fn remove(&mut self, session_id: &str) -> Option<CatalogEntry> {
        self.entries.remove(session_id)
    }

    /// Instance that owns `session_id`; unknown sessions are treated as HEX.
    pub fn instance_for(&self, session_id: &str) -> HarnessInstanceId {
        self.entries
            .get(session_id)
            .map(|entry| entry.instance_id.clone())
            .unwrap_or_else(HarnessInstanceId::hex)
    }

    /// Native id to resume against, or `None` when this session cannot resume.
    pub fn resume_target(&self, session_id: &str) -> Option<&CatalogEntry> {
        self.entries
            .get(session_id)
            .filter(|entry| entry.can_resume && !entry.native_session_id.is_empty())
    }

    /// True when this session must be replayed read-only after a restart.
    pub fn needs_transcript_replay(&self, session_id: &str) -> bool {
        self.entries
            .get(session_id)
            .map(|entry| !entry.can_resume)
            .unwrap_or(false)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drop entries for an instance that no longer exists.
    pub fn retain_instances(&mut self, live: &[HarnessInstanceId]) {
        self.entries
            .retain(|_, entry| live.iter().any(|id| id == &entry.instance_id));
    }
}

/// `session_catalog.json` next to a directory that already holds preferences.
pub fn default_path(config_dir: &Path) -> PathBuf {
    config_dir.join("session_catalog.json")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(dir: &tempfile::TempDir) -> PathBuf {
        default_path(dir.path()).join("nested")
    }

    #[test]
    fn missing_catalog_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = SessionCatalog::load(&temp_path(&dir)).unwrap();
        assert!(catalog.is_empty());
        assert_eq!(catalog.instance_for("unknown"), HarnessInstanceId::hex());
    }

    #[test]
    fn records_and_round_trips_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_path(&dir);
        let mut catalog = SessionCatalog::default();
        catalog.record_session(
            "ui-1",
            &HarnessInstanceId::new("claude-acp"),
            HarnessKind::Acp,
            "native-1",
            true,
        );
        catalog.save(&path).unwrap();

        let loaded = SessionCatalog::load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(
            loaded.instance_for("ui-1"),
            HarnessInstanceId::new("claude-acp")
        );
        assert_eq!(
            loaded.resume_target("ui-1").unwrap().native_session_id,
            "native-1"
        );
        assert!(!loaded.needs_transcript_replay("ui-1"));
    }

    #[test]
    fn non_resumable_sessions_require_replay() {
        let mut catalog = SessionCatalog::default();
        catalog.record_session(
            "ui-2",
            &HarnessInstanceId::new("gemini"),
            HarnessKind::Acp,
            "native-2",
            false,
        );
        assert!(catalog.resume_target("ui-2").is_none());
        assert!(catalog.needs_transcript_replay("ui-2"));
    }

    #[test]
    fn corrupt_catalog_is_reported_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = default_path(dir.path());
        fs::write(&path, "{not json").unwrap();
        assert!(SessionCatalog::load(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
        assert!(SessionCatalog::load_or_default(&path).is_empty());
    }

    #[test]
    fn removing_unknown_instance_drops_its_sessions() {
        let mut catalog = SessionCatalog::default();
        catalog.record_session(
            "keep",
            &HarnessInstanceId::hex(),
            HarnessKind::Hex,
            "n1",
            true,
        );
        catalog.record_session(
            "drop",
            &HarnessInstanceId::new("gone"),
            HarnessKind::Acp,
            "n2",
            true,
        );
        catalog.retain_instances(&[HarnessInstanceId::hex()]);
        assert!(catalog.get("keep").is_some());
        assert!(catalog.get("drop").is_none());
    }

    #[test]
    fn loads_legacy_and_future_versions_leniently() {
        let dir = tempfile::tempdir().unwrap();
        let path = default_path(dir.path());
        fs::write(
            &path,
            r#"{"entries":{"ui-1":{"instance_id":"claude-acp","kind":"acp","native_session_id":"native-1","can_resume":true,"updated_at_ms":1}}}"#,
        )
        .unwrap();
        let legacy = SessionCatalog::load(&path).unwrap();
        // Missing version defaults to current schema (serde default).
        assert_eq!(legacy.version, CATALOG_VERSION);
        assert_eq!(
            legacy.instance_for("ui-1"),
            HarnessInstanceId::new("claude-acp")
        );

        fs::write(
            &path,
            r#"{"version":99,"entries":{"ui-2":{"instance_id":"hex","kind":"hex","native_session_id":"native-2","can_resume":false,"updated_at_ms":2}}}"#,
        )
        .unwrap();
        let future = SessionCatalog::load(&path).unwrap();
        assert_eq!(future.version, CATALOG_VERSION);
        assert_eq!(future.instance_for("ui-2"), HarnessInstanceId::hex());
    }
}
