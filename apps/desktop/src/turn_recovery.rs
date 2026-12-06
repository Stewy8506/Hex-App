//! Crash-recovery snapshot for in-flight turn/feed state.
//!
//! This is intentionally small: it persists enough metadata to detect that a
//! turn was interrupted by a crash/restart so the UI can surface recovery.
//! Transcript content remains owned by the runtime/session store.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

fn default_snapshot_schema_version() -> u32 {
    SNAPSHOT_SCHEMA_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InFlightTurnSnapshot {
    pub session_id: String,
    pub turn_id: Option<String>,
    pub prompt_preview: String,
    pub model_id: String,
    pub started_at_ms: i64,
    pub last_status: String,
}

impl Default for InFlightTurnSnapshot {
    fn default() -> Self {
        Self {
            session_id: String::new(),
            turn_id: None,
            prompt_preview: String::new(),
            model_id: String::new(),
            started_at_ms: 0,
            last_status: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct SnapshotFile {
    #[serde(default = "default_snapshot_schema_version")]
    version: u32,
    turns: BTreeMap<String, InFlightTurnSnapshot>,
}

impl Default for SnapshotFile {
    fn default() -> Self {
        Self {
            version: SNAPSHOT_SCHEMA_VERSION,
            turns: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TurnRecoveryStore {
    path: Option<PathBuf>,
    file: SnapshotFile,
}

impl TurnRecoveryStore {
    pub fn load() -> Self {
        let path =
            crate::preferences::default_config_dir().map(|dir| dir.join("inflight_turns.json"));
        Self::load_from(path)
    }

    fn load_from(path: Option<PathBuf>) -> Self {
        let file = path
            .as_deref()
            .and_then(|path| match fs::read_to_string(path) {
                Ok(text) if !text.trim().is_empty() => serde_json::from_str::<SnapshotFile>(&text)
                    .ok()
                    .map(|mut f| {
                        if f.version > SNAPSHOT_SCHEMA_VERSION {
                            f.version = SNAPSHOT_SCHEMA_VERSION;
                        }
                        f
                    }),
                _ => None,
            })
            .unwrap_or_default();
        Self { path, file }
    }

    pub fn interrupted_sessions(&self) -> Vec<InFlightTurnSnapshot> {
        self.file.turns.values().cloned().collect()
    }

    pub fn mark_started(&mut self, snapshot: InFlightTurnSnapshot) -> Result<(), String> {
        if snapshot.session_id.trim().is_empty() {
            return Ok(());
        }
        self.file
            .turns
            .insert(snapshot.session_id.clone(), snapshot);
        self.save()
    }

    pub fn mark_status(
        &mut self,
        session_id: &str,
        status: impl Into<String>,
    ) -> Result<(), String> {
        if let Some(entry) = self.file.turns.get_mut(session_id) {
            entry.last_status = status.into();
            self.save()?;
        }
        Ok(())
    }

    pub fn clear_session(&mut self, session_id: &str) -> Result<(), String> {
        if self.file.turns.remove(session_id).is_some() {
            self.save()?;
        }
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let bytes = serde_json::to_vec_pretty(&self.file)
            .map_err(|err| format!("could not encode inflight turn snapshot: {err}"))?;
        hex_harness::atomic_write(path, &bytes)
            .map_err(|err| format!("could not write inflight turn snapshot: {err}"))
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &tempfile::TempDir) -> TurnRecoveryStore {
        TurnRecoveryStore::load_from(Some(dir.path().join("inflight_turns.json")))
    }

    #[test]
    fn round_trips_inflight_turn_snapshot() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = store_in(&dir);
        store
            .mark_started(InFlightTurnSnapshot {
                session_id: "s1".to_string(),
                turn_id: Some("t1".to_string()),
                prompt_preview: "hello".to_string(),
                model_id: "gpt-5".to_string(),
                started_at_ms: 123,
                last_status: "running".to_string(),
            })
            .expect("save");
        let reloaded = store_in(&dir);
        let sessions = reloaded.interrupted_sessions();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].session_id, "s1");
        assert_eq!(sessions[0].last_status, "running");

        let mut reloaded = reloaded;
        reloaded.clear_session("s1").expect("clear");
        assert!(store_in(&dir).interrupted_sessions().is_empty());
    }

    #[test]
    fn status_update_is_persisted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = store_in(&dir);
        store
            .mark_started(InFlightTurnSnapshot {
                session_id: "s1".to_string(),
                last_status: "running".to_string(),
                ..Default::default()
            })
            .expect("save");
        store.mark_status("s1", "streaming").expect("status");
        let reloaded = store_in(&dir);
        assert_eq!(reloaded.interrupted_sessions()[0].last_status, "streaming");
    }

    #[test]
    fn loads_legacy_snapshot_without_version() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("inflight_turns.json");
        fs::write(
            &path,
            r#"{"turns":{"s1":{"session_id":"s1","turn_id":null,"prompt_preview":"hi","model_id":"","started_at_ms":1,"last_status":"running"}}}"#,
        )
        .expect("write");
        let store = store_in(&dir);
        assert_eq!(store.interrupted_sessions()[0].session_id, "s1");
    }
}
