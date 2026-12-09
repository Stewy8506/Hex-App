//! Bounded Shell and Python cell runner for Hex Notebooks.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::watch;

use crate::acp_bridge::AcpBridge;

use super::model::{CellRunStatus, MAX_CELL_OUTPUT_BYTES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellExecutionOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub runner_label: String,
    pub status: CellRunStatus,
}

/// Redact common credential patterns before displaying or persisting cell output.
pub fn redact_secrets_basic(text: &str) -> String {
    let mut out = text.to_string();
    for prefix in ["sk-", "AIza", "ghp_", "xoxb-", "xoxp-"] {
        while let Some(idx) = out.find(prefix) {
            let end = out[idx..]
                .find(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\'' || ch == '&')
                .map(|rel| idx + rel)
                .unwrap_or(out.len());
            if end <= idx + prefix.len() {
                break;
            }
            out.replace_range(idx..end, "[REDACTED]");
        }
    }
    out
}

fn cap_output(raw: &[u8]) -> String {
    let capped = if raw.len() > MAX_CELL_OUTPUT_BYTES {
        &raw[..MAX_CELL_OUTPUT_BYTES]
    } else {
        raw
    };
    let mut text = String::from_utf8_lossy(capped).into_owned();
    if raw.len() > MAX_CELL_OUTPUT_BYTES {
        text.push_str("\n\n[Output truncated at 256 KiB]");
    }
    redact_secrets_basic(&text)
}

async fn read_bounded_stream<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(n) = reader.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        if buf.len() < MAX_CELL_OUTPUT_BYTES + 64 {
            let take = n.min((MAX_CELL_OUTPUT_BYTES + 64) - buf.len());
            buf.extend_from_slice(&chunk[..take]);
        }
    }
    buf
}

fn resolve_python_binary(workspace: &Path) -> PathBuf {
    let ws_venv = workspace.join(".venv/bin/python");
    if ws_venv.is_file() {
        return ws_venv;
    }
    if let Some(parent) = workspace.parent() {
        let harness_venv = parent.join("Harness/.venv/bin/python");
        if harness_venv.is_file() {
            return harness_venv;
        }
    }
    PathBuf::from("python3")
}

/// The shell that runs Shell cells, reading the script from stdin.
#[cfg(windows)]
fn shell_cell_command() -> (&'static str, &'static [&'static str]) {
    (
        "powershell.exe",
        &["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "-"],
    )
}

/// The shell that runs Shell cells, reading the script from stdin.
#[cfg(not(windows))]
fn shell_cell_command() -> (&'static str, &'static [&'static str]) {
    if Path::new("/bin/zsh").exists() {
        ("/bin/zsh", &["-s"])
    } else {
        ("/bin/sh", &["-s"])
    }
}

/// Execute a Shell cell inside `workspace` with timeout, cancellation, and bounded logs.
pub async fn execute_shell_cell(
    workspace: &Path,
    code: &str,
    timeout: Duration,
    cancel_rx: watch::Receiver<bool>,
) -> CellExecutionOutput {
    let (shell_bin, shell_args) = shell_cell_command();
    run_subprocess_script(
        workspace, shell_bin, shell_args, code, "Shell", timeout, cancel_rx,
    )
    .await
}

/// Execute a Python cell via Harness `tools/call("code_kernel")` when policy allows,
/// falling back cleanly to a local bounded `python3` subprocess when blocked or offline.
pub async fn execute_python_cell(
    workspace: &Path,
    notebook_id: &str,
    code: &str,
    bridge: Option<&AcpBridge>,
    timeout: Duration,
    cancel_rx: watch::Receiver<bool>,
) -> CellExecutionOutput {
    if let Some(bridge) = bridge.filter(|b| b.is_connected()) {
        let started = Instant::now();
        let args = serde_json::json!({
            "code": code,
            "owner": format!("nb:{notebook_id}"),
            "timeout": timeout.as_secs().max(1),
        });
        if let Ok(resp) = bridge.tools_call("code_kernel", args).await {
            let raw = resp.output_text();
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                let blocked_for_approval = val.get("approvalId").is_some()
                    || val
                        .get("error")
                        .and_then(|v| v.as_str())
                        .is_some_and(|e| e.contains("Denied by gateway policy"));
                if !blocked_for_approval {
                    let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                    let stdout = redact_secrets_basic(
                        val.get("stdout").and_then(|v| v.as_str()).unwrap_or(""),
                    );
                    let stderr = redact_secrets_basic(
                        val.get("stderr").and_then(|v| v.as_str()).unwrap_or(""),
                    );
                    let duration_ms = val
                        .get("duration_seconds")
                        .and_then(|v| v.as_f64())
                        .map(|s| (s * 1000.0) as u64)
                        .unwrap_or_else(|| started.elapsed().as_millis() as u64);
                    return CellExecutionOutput {
                        stdout,
                        stderr,
                        exit_code: Some(if ok { 0 } else { 1 }),
                        duration_ms,
                        runner_label: "Harness Kernel".to_string(),
                        status: if ok {
                            CellRunStatus::Succeeded
                        } else {
                            CellRunStatus::Failed
                        },
                    };
                }
            }
        }
    }

    let python = resolve_python_binary(workspace);
    run_subprocess_script(
        workspace,
        &python.to_string_lossy(),
        &["-u", "-"],
        code,
        "Python Subprocess",
        timeout,
        cancel_rx,
    )
    .await
}

async fn run_subprocess_script(
    workspace: &Path,
    program: &str,
    args: &[&str],
    script: &str,
    runner_label: &str,
    timeout: Duration,
    mut cancel_rx: watch::Receiver<bool>,
) -> CellExecutionOutput {
    let started = Instant::now();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return CellExecutionOutput {
                stdout: String::new(),
                stderr: format!("Failed to start {program}: {err}"),
                exit_code: None,
                duration_ms: started.elapsed().as_millis() as u64,
                runner_label: runner_label.to_string(),
                status: CellRunStatus::Failed,
            };
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(script.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        match stdout_pipe {
            Some(r) => read_bounded_stream(r).await,
            None => Vec::new(),
        }
    });
    let stderr_task = tokio::spawn(async move {
        match stderr_pipe {
            Some(r) => read_bounded_stream(r).await,
            None => Vec::new(),
        }
    });

    let wait_status = tokio::select! {
        res = child.wait() => {
            match res {
                Ok(status) => Ok(status),
                Err(err) => Err((CellRunStatus::Failed, format!("Wait failed: {err}"))),
            }
        }
        _ = tokio::time::sleep(timeout) => {
            let _ = child.kill().await;
            Err((CellRunStatus::TimedOut, format!("Timed out after {}s", timeout.as_secs())))
        }
        _ = async {
            while !*cancel_rx.borrow() {
                if cancel_rx.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        } => {
            let _ = child.kill().await;
            Err((CellRunStatus::Canceled, "Execution stopped by user.".to_string()))
        }
    };

    let stdout_bytes = stdout_task.await.unwrap_or_default();
    let stderr_bytes = stderr_task.await.unwrap_or_default();
    let duration_ms = started.elapsed().as_millis() as u64;

    match wait_status {
        Ok(exit) => {
            let code = exit.code();
            CellExecutionOutput {
                stdout: cap_output(&stdout_bytes),
                stderr: cap_output(&stderr_bytes),
                exit_code: code,
                duration_ms,
                runner_label: runner_label.to_string(),
                status: if exit.success() {
                    CellRunStatus::Succeeded
                } else {
                    CellRunStatus::Failed
                },
            }
        }
        Err((status, note)) => {
            let mut stderr = cap_output(&stderr_bytes);
            if !stderr.is_empty() {
                stderr.push('\n');
            }
            stderr.push_str(&note);
            CellExecutionOutput {
                stdout: cap_output(&stdout_bytes),
                stderr,
                exit_code: None,
                duration_ms,
                runner_label: runner_label.to_string(),
                status,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn redacts_common_secret_tokens() {
        let dirty = "token=sk-abc1234567890 key=\"ghp_secretvalue123\"";
        let clean = redact_secrets_basic(dirty);
        assert!(!clean.contains("sk-abc1234567890"));
        assert!(!clean.contains("ghp_secretvalue123"));
        assert!(clean.contains("[REDACTED]"));
    }

    #[test]
    fn executes_shell_and_python_cells_and_handles_timeout() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = TempDir::new().unwrap();
        let (_tx, rx) = watch::channel(false);

        let shell_out = rt.block_on(execute_shell_cell(
            dir.path(),
            "echo hello-notebook",
            Duration::from_secs(5),
            rx.clone(),
        ));
        assert_eq!(shell_out.status, CellRunStatus::Succeeded);
        assert!(shell_out.stdout.contains("hello-notebook"));

        let py_out = rt.block_on(execute_python_cell(
            dir.path(),
            "nb_test",
            "print(6 * 7)",
            None,
            Duration::from_secs(5),
            rx.clone(),
        ));
        assert_eq!(py_out.status, CellRunStatus::Succeeded);
        assert!(py_out.stdout.contains("42"));

        let timeout_out = rt.block_on(execute_shell_cell(
            dir.path(),
            "sleep 2",
            Duration::from_millis(80),
            rx,
        ));
        assert_eq!(timeout_out.status, CellRunStatus::TimedOut);
    }
}
