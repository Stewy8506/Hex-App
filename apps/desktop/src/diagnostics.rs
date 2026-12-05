//! Durable file logging, crash report generation, and log-folder reveal for
//! HEX Desktop (`~/Library/Logs/HEX/desktop.log` on macOS).

use std::collections::VecDeque;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const RECENT_LOG_CAP: usize = 60;

static LOG_FILE: OnceLock<Mutex<Option<BufWriter<File>>>> = OnceLock::new();
static RECENT_LINES: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static FILE_FLOOR: OnceLock<log::LevelFilter> = OnceLock::new();
static LOGGER: DesktopLogger = DesktopLogger;

struct DesktopLogger;

impl log::Log for DesktopLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let floor = FILE_FLOOR.get().copied().unwrap_or(log::LevelFilter::Info);
        metadata.level() <= floor || metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!(
            "[{now}] [{}] {}: {}",
            record.level(),
            record.target(),
            record.args()
        );
        push_recent_line(&line);
        if record.level() <= log::Level::Warn {
            eprintln!(
                "[{}] {}: {}",
                record.level(),
                record.target(),
                record.args()
            );
        }
        let file_floor = FILE_FLOOR.get().copied().unwrap_or(log::LevelFilter::Info);
        if record.level() <= file_floor {
            if let Some(lock) = LOG_FILE.get() {
                if let Ok(mut guard) = lock.lock() {
                    if let Some(writer) = guard.as_mut() {
                        let _ = writeln!(writer, "{line}");
                        let _ = writer.flush();
                    }
                }
            }
        }
    }

    fn flush(&self) {
        if let Some(lock) = LOG_FILE.get() {
            if let Ok(mut guard) = lock.lock() {
                if let Some(writer) = guard.as_mut() {
                    let _ = writer.flush();
                }
            }
        }
    }
}

fn push_recent_line(line: &str) {
    let ring = RECENT_LINES.get_or_init(|| Mutex::new(VecDeque::with_capacity(RECENT_LOG_CAP)));
    if let Ok(mut guard) = ring.lock() {
        if guard.len() >= RECENT_LOG_CAP {
            guard.pop_front();
        }
        guard.push_back(line.to_string());
    }
}

fn recent_log_snapshot() -> Vec<String> {
    RECENT_LINES
        .get()
        .and_then(|ring| ring.lock().ok())
        .map(|guard| guard.iter().cloned().collect())
        .unwrap_or_default()
}

/// Parses `HEX_LOG` (`error`, `warn`, `info`, `debug`, `trace`, `off`),
/// defaulting to [`log::LevelFilter::Info`] so file logs capture diagnostics.
pub fn parse_log_filter(value: Option<&str>) -> log::LevelFilter {
    match value
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "off" => log::LevelFilter::Off,
        "error" => log::LevelFilter::Error,
        "warn" => log::LevelFilter::Warn,
        "debug" => log::LevelFilter::Debug,
        "trace" => log::LevelFilter::Trace,
        "info" | "" => log::LevelFilter::Info,
        _ => log::LevelFilter::Info,
    }
}

/// OS-specific directory holding `desktop.log` and crash reports.
pub fn log_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library/Logs/HEX"))
    }
    #[cfg(windows)]
    {
        env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("APPDATA"))
            .map(PathBuf::from)
            .map(|root| root.join("hex-desktop/logs"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
            .map(|root| root.join("hex-desktop/logs"))
    }
}

/// Path to the active rolling log file (`HEX_LOG_PATH` override, else `desktop.log`).
pub fn log_file_path() -> Option<PathBuf> {
    if let Some(custom) = env::var_os("HEX_LOG_PATH").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(custom));
    }
    log_dir().map(|dir| dir.join("desktop.log"))
}

fn rotate_log_if_needed(path: &Path, max_bytes: u64) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() < max_bytes {
        return;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let backup1 = path.with_file_name(format!("{name}.1"));
    let backup2 = path.with_file_name(format!("{name}.2"));
    if backup1.exists() {
        let _ = fs::rename(&backup1, &backup2);
    }
    let _ = fs::rename(path, &backup1);
}

/// Initializes rolling file logging and stderr warnings. Safe to call once at startup.
pub fn init_logging() {
    let floor = parse_log_filter(env::var("HEX_LOG").ok().as_deref());
    let _ = FILE_FLOOR.set(floor);
    let writer = log_file_path().and_then(|path| {
        let parent = path.parent()?;
        fs::create_dir_all(parent).ok()?;
        rotate_log_if_needed(&path, MAX_LOG_BYTES);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        Some(BufWriter::new(file))
    });
    let _ = LOG_FILE.set(Mutex::new(writer));
    let _ = log::set_logger(&LOGGER);
    let effective = match floor {
        log::LevelFilter::Off => log::LevelFilter::Warn,
        other => other.max(log::LevelFilter::Warn),
    };
    log::set_max_level(effective);
    log::info!(
        "HEX Desktop {} ({}) logging initialized",
        env!("CARGO_PKG_VERSION"),
        env!("HEX_GIT_SHA")
    );
}

fn format_crash_report(
    message: &str,
    location: Option<&str>,
    backtrace: &str,
    recent_logs: &[String],
) -> String {
    let mut out = String::new();
    let now = chrono::Local::now().to_rfc3339();
    out.push_str("HEX Desktop Crash Report\n");
    out.push_str(&format!("Timestamp: {now}\n"));
    out.push_str(&format!(
        "Version:   {} ({} · {})\n",
        env!("CARGO_PKG_VERSION"),
        env!("HEX_GIT_SHA"),
        env!("HEX_BUILD_PROFILE")
    ));
    out.push_str(&format!(
        "Platform:  {}-{}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    if let Some(loc) = location {
        out.push_str(&format!("Location:  {loc}\n"));
    }
    out.push_str(&format!("Panic:     {message}\n"));
    if !recent_logs.is_empty() {
        out.push_str("\n--- Recent Log Lines ---\n");
        for line in recent_logs {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !backtrace.trim().is_empty() {
        out.push_str("\n--- Backtrace ---\n");
        out.push_str(backtrace);
        if !backtrace.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn write_crash_report_to(dir: &Path, report: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut candidate = dir.join(format!("crash-{stamp}.txt"));
    let mut suffix = 1u32;
    while candidate.exists() {
        candidate = dir.join(format!("crash-{stamp}-{suffix}.txt"));
        suffix = suffix.saturating_add(1);
    }
    fs::write(&candidate, report)?;
    Ok(candidate)
}

/// Installs a panic hook that writes a durable crash report to the log
/// directory before delegating to the previous hook / aborting.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown panic payload");
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()));
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let recent = recent_log_snapshot();
        let report = format_crash_report(message, location.as_deref(), &backtrace, &recent);

        if let Some(dir) = log_dir() {
            match write_crash_report_to(&dir, &report) {
                Ok(path) => {
                    log::error!(
                        "HEX Desktop panicked; crash report saved to {}",
                        path.display()
                    );
                    eprintln!("HEX Desktop crash report written to {}", path.display());
                }
                Err(err) => {
                    eprintln!("HEX Desktop failed to write crash report: {err}");
                }
            }
        }
        previous(info);
    }));
}

/// Ensures the log directory exists and opens it in the OS file manager.
pub fn reveal_logs() -> Result<PathBuf, String> {
    let path = log_file_path().ok_or_else(|| "Log directory path is unavailable.".to_string())?;
    let dir = path
        .parent()
        .ok_or_else(|| "Log directory path has no parent.".to_string())?
        .to_path_buf();
    fs::create_dir_all(&dir)
        .map_err(|err| format!("Could not create log directory {}: {err}", dir.display()))?;
    if !path.exists() {
        let _ = OpenOptions::new().create(true).append(true).open(&path);
    }
    crate::platform::open_path(&dir)
        .map_err(|err| format!("Could not open {}: {err}", dir.display()))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn hex_log_filter_parses_levels_with_info_default() {
        assert_eq!(parse_log_filter(None), log::LevelFilter::Info);
        assert_eq!(parse_log_filter(Some("")), log::LevelFilter::Info);
        assert_eq!(parse_log_filter(Some("DEBUG")), log::LevelFilter::Debug);
        assert_eq!(parse_log_filter(Some("warn")), log::LevelFilter::Warn);
        assert_eq!(parse_log_filter(Some("off")), log::LevelFilter::Off);
        assert_eq!(parse_log_filter(Some("bogus")), log::LevelFilter::Info);
    }

    #[test]
    fn log_rotation_shifts_oversized_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let log_path = dir.path().join("desktop.log");
        fs::write(&log_path, vec![b'a'; 128]).expect("write initial log");

        rotate_log_if_needed(&log_path, 64);
        assert!(!log_path.exists());
        assert_eq!(
            fs::read(dir.path().join("desktop.log.1"))
                .expect("backup 1")
                .len(),
            128
        );

        fs::write(&log_path, vec![b'b'; 96]).expect("write second log");
        rotate_log_if_needed(&log_path, 64);
        assert_eq!(
            fs::read(dir.path().join("desktop.log.1"))
                .expect("backup 1")
                .len(),
            96
        );
        assert_eq!(
            fs::read(dir.path().join("desktop.log.2"))
                .expect("backup 2")
                .len(),
            128
        );
    }

    #[test]
    fn crash_report_writes_readable_artifact_with_recent_logs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let report = format_crash_report(
            "boom",
            Some("src/main.rs:42:5"),
            "0: main\n",
            &["[2026-12-04] [INFO] test: starting".to_string()],
        );
        let path = write_crash_report_to(dir.path(), &report).expect("write crash");
        let text = fs::read_to_string(&path).expect("read crash");
        assert!(text.contains("HEX Desktop Crash Report"));
        assert!(text.contains("Panic:     boom"));
        assert!(text.contains("Location:  src/main.rs:42:5"));
        assert!(text.contains("[INFO] test: starting"));
        assert!(text.contains("--- Backtrace ---"));

        let second = write_crash_report_to(dir.path(), &report).expect("second crash");
        assert_ne!(path, second);
    }
}
