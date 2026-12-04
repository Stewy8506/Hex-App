//! HEX Desktop entry point: opens the interactive chat cockpit wired to the
//! real ACP backend (F02). Theme, menus, and shortcuts are registered through
//! `chat::init_app`, the same path exercised by the acceptance tests.

use gpui::*;
use hex_desktop::acp_bridge::AcpBridge;
use hex_desktop::chat::{app_runtime, init_app, open_chat_window_with_notice};
use hex_desktop::preferences::{resolve_startup_workspace, DesktopPreferences};

/// Filesystem asset source so `svg().path("icons/…")` resolves against the
/// crate's `assets/` directory when running from a source checkout.
struct FsAssets {
    base: std::path::PathBuf,
}
impl AssetSource for FsAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        std::fs::read(self.base.join(path))
            .map(|data| Some(std::borrow::Cow::Owned(data)))
            .map_err(|err| err.into())
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let dir = self.base.join(path);
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Some(name) = entry.path().file_name() {
                    out.push(SharedString::from(format!(
                        "{path}/{}",
                        name.to_string_lossy()
                    )));
                }
            }
        }
        Ok(out)
    }
}

/// Minimal logger that preserves diagnostics (including the ACP child's stderr,
/// B35) on the desktop's stderr. The GUI does not render to stderr, so this is
/// safe; the TUI installs no logger and keeps its terminal clean.
struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}: {}", record.level(), record.target(), record.args());
        }
    }
    fn flush(&self) {}
}

static LOGGER: StderrLogger = StderrLogger;

fn resolve_assets_base() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(macos_dir) = exe.parent() {
            let bundled = macos_dir.join("../Resources/assets");
            if bundled.is_dir() {
                return bundled;
            }
        }
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
}

fn main() {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Warn);

    let app = Application::new().with_assets(FsAssets {
        base: resolve_assets_base(),
    });
    app.run(|cx: &mut App| {
        init_app(cx);
        hex_desktop::platform::set_app_icon();

        let cli_workspace = std::env::args_os()
            .nth(1)
            .map(std::path::PathBuf::from);
        let cwd = std::env::current_dir().ok();
        let (prefs, startup_notice) = DesktopPreferences::load_with_notice();
        if let Some(ref notice) = startup_notice {
            log::warn!("{notice}");
            eprintln!("{notice}");
        }
        let resolved = resolve_startup_workspace(cli_workspace, cwd, &prefs);
        let (bridge, workspace) = match resolved {
            Some(ws) => (AcpBridge::with_workspace(ws.clone()), ws),
            None => (AcpBridge::new(), std::path::PathBuf::new()),
        };
        let rt = app_runtime().handle().clone();

        if let Err(err) =
            open_chat_window_with_notice(cx, bridge, rt, workspace, prefs, startup_notice)
        {
            eprintln!("HEX Desktop failed to open its window: {err}");
        }
    });
}