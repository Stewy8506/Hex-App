//! Agents' model lists saved between runs in `model-cache.json`.
//!
//! Some agents take seconds to report their models (Qoder's CLI boots for
//! ~6 s before its first session answers). The picker shows the list saved
//! by the previous run at once and refreshes it in the background.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ui::modals::model_picker::ModelEntry;

/// Bump when `ModelEntry` changes shape so old caches are ignored, not misread.
const MODEL_CACHE_VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
struct ModelCacheFile {
    version: u32,
    /// Agent instance id → that agent's models, in the agent's order.
    agents: HashMap<String, Vec<ModelEntry>>,
}

fn default_path() -> Option<PathBuf> {
    crate::preferences::default_config_dir().map(|dir| dir.join("model-cache.json"))
}

/// The saved model lists, or nothing when absent, unreadable, or outdated.
pub fn load() -> HashMap<String, Vec<ModelEntry>> {
    default_path()
        .map(|path| read_from(&path))
        .unwrap_or_default()
}

/// Save `agents`' model lists, replacing the previous file.
pub fn save(agents: &HashMap<String, Vec<ModelEntry>>) -> Result<(), String> {
    let path = default_path().ok_or_else(|| "model cache path is unavailable".to_string())?;
    write_to(&path, agents)
}

fn read_from(path: &Path) -> HashMap<String, Vec<ModelEntry>> {
    let Ok(bytes) = fs::read(path) else {
        return HashMap::new();
    };
    match serde_json::from_slice::<ModelCacheFile>(&bytes) {
        Ok(file) if file.version == MODEL_CACHE_VERSION => file.agents,
        // A cache is only a speed-up: anything unexpected means start empty.
        _ => HashMap::new(),
    }
}

fn write_to(path: &Path, agents: &HashMap<String, Vec<ModelEntry>>) -> Result<(), String> {
    let file = ModelCacheFile {
        version: MODEL_CACHE_VERSION,
        agents: agents.clone(),
    };
    let bytes = serde_json::to_vec(&file)
        .map_err(|error| format!("could not serialize the model cache: {error}"))?;
    hex_harness::atomic_write(path, &bytes)
        .map_err(|error| format!("could not save {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_other_versions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("model-cache.json");
        assert!(read_from(&path).is_empty());

        let mut agents = HashMap::new();
        agents.insert(
            "qoder".to_string(),
            vec![
                ModelEntry::new("kmodel", "Kimi-K2.8-Preview", "Qoder", false)
                    .with_agent("qoder")
                    .with_cost(Some("0.80x".into())),
            ],
        );
        write_to(&path, &agents).expect("write");
        assert_eq!(read_from(&path), agents);

        fs::write(&path, br#"{"version":999,"agents":{"qoder":[]}}"#).expect("write");
        assert!(read_from(&path).is_empty());
        fs::write(&path, b"not json").expect("write");
        assert!(read_from(&path).is_empty());
    }
}
