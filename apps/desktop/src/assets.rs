//! Filesystem asset lookup shared by the app entry point and render code.

use std::path::PathBuf;
use std::sync::OnceLock;

fn assets_base() -> &'static PathBuf {
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(macos_dir) = exe.parent() {
                let bundled = macos_dir.join("../Resources/assets");
                if bundled.is_dir() {
                    return bundled;
                }
            }
        }
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
    })
}

pub fn resolve_assets_base() -> PathBuf {
    assets_base().clone()
}

/// True when a bundled asset exists, so callers can fall back instead of
/// asking the asset loader for a file that is not there.
pub fn asset_exists(path: &str) -> bool {
    assets_base().join(path).is_file()
}
