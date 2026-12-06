//! Small shared helpers for harness adapters.
//!
//! Keeps adapter boilerplate consistent (workspace resolution, lock access) so
//! transport-specific adapters focus on protocol translation.

use std::path::PathBuf;
use std::sync::Mutex;

use hex_harness::HarnessError;

/// Resolves a requested working directory, falling back to the adapter's bound
/// workspace. Returns a user-facing error when neither is available.
pub fn resolve_cwd(
    workspace: &Mutex<Option<PathBuf>>,
    requested: Option<String>,
    missing_workspace_error: &str,
) -> Result<PathBuf, HarnessError> {
    if let Some(cwd) = requested.filter(|cwd| !cwd.is_empty()) {
        return Ok(PathBuf::from(cwd));
    }
    workspace
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .ok_or_else(|| HarnessError::Io(missing_workspace_error.to_string()))
}

/// Clones a mutex-guarded optional client.
pub fn clone_client<T: Clone>(client: &Mutex<Option<T>>) -> Result<T, HarnessError> {
    client
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .ok_or(HarnessError::NotConnected)
}

/// Reads stderr tail from a mutex-guarded optional client.
pub fn stderr_tail<T>(client: &Mutex<Option<T>>, f: impl FnOnce(&T) -> Vec<String>) -> Vec<String> {
    client
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(f)
        .unwrap_or_default()
}
