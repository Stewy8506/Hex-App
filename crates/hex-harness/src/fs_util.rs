//! Portable atomic filesystem helpers shared across crates.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn sibling_temp_path(target: &Path) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".{stem}.tmp.{}-{seq}", std::process::id()))
}

/// Atomically writes `bytes` to `path` via a unique sibling temporary file and
/// rename, with Windows fallback for replacing an already-present target.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp = sibling_temp_path(path);
    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        #[cfg(windows)]
        if path.exists() {
            fs::remove_file(path)?;
            if let Err(replace_err) = fs::rename(&tmp, path) {
                let _ = fs::remove_file(&tmp);
                return Err(replace_err);
            }
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn atomic_write_creates_parents_and_replaces_existing_file() {
        let dir = tempdir().expect("tempdir");
        let target = dir.path().join("nested").join("config.json");
        atomic_write(&target, br#"{"v":1}"#).expect("initial write");
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"v":1}"#);

        atomic_write(&target, br#"{"v":2}"#).expect("overwrite");
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"v":2}"#);
    }
}
