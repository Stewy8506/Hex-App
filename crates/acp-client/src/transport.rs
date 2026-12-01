//! Newline-delimited JSON-RPC framing and a tiny lossless subscriber bus.
//!
//! ACP over stdio frames one JSON value per line. Nothing here interprets the
//! protocol itself; framing errors are surfaced, never retried silently.

use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;

use crate::error::AcpClientError;

/// Lossless fan-out. Slow subscribers buffer instead of dropping frames.
pub struct Bus<T> {
    subscribers: Arc<Mutex<Vec<mpsc::UnboundedSender<T>>>>,
}

impl<T: Clone> Clone for Bus<T> {
    fn clone(&self) -> Self {
        Self {
            subscribers: Arc::clone(&self.subscribers),
        }
    }
}

impl<T: Clone> Default for Bus<T> {
    fn default() -> Self {
        Self {
            subscribers: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl<T: Clone> Bus<T> {
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<T> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    pub fn send(&self, value: T) {
        self.subscribers.lock().unwrap().retain(|tx| {
            if tx.is_closed() {
                false
            } else {
                tx.send(value.clone()).is_ok()
            }
        });
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.lock().unwrap().len()
    }
}

/// A spawned agent child with its pipes.
pub struct AgentChild {
    pub child: Child,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: tokio::process::ChildStderr,
}

/// Launch `command args…` with inherited cwd and an explicit environment.
///
/// The child is killed when the handle drops so a crashed cockpit cannot leave
/// orphaned agents behind.
pub fn spawn_agent(
    command: &str,
    args: &[String],
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Result<AgentChild, AcpClientError> {
    let mut cmd = Command::new(command);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (key, value) in env {
        cmd.env(key, value);
    }
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| AcpClientError::Spawn(format!("{command}: {err}")))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| AcpClientError::Spawn("agent stdin unavailable".to_string()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AcpClientError::Spawn("agent stdout unavailable".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| AcpClientError::Spawn("agent stderr unavailable".to_string()))?;
    Ok(AgentChild {
        child,
        stdin,
        stdout,
        stderr,
    })
}

/// Split a reader into JSON frames. Used by both the child and test streams.
pub async fn read_frames<R>(reader: R, tx: mpsc::UnboundedSender<serde_json::Value>)
where
    R: AsyncRead + Unpin,
{
    let mut lines = BufReader::new(reader).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<serde_json::Value>(trimmed) {
                    Ok(value) => {
                        if tx.send(value).is_err() {
                            return;
                        }
                    }
                    Err(err) => {
                        log::debug!("acp-client: ignoring non-JSON stdout line: {err}");
                    }
                }
            }
            Ok(None) => return,
            Err(_) => return,
        }
    }
}

/// Write one frame per line, flushing every time so an agent never waits.
pub async fn write_frame<W>(writer: &mut W, value: &serde_json::Value) -> Result<(), AcpClientError>
where
    W: AsyncWrite + Unpin,
{
    let mut line = serde_json::to_string(value)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

/// Bounded stderr tail for diagnostics surfaces.
#[derive(Debug, Clone, Default)]
pub struct StderrTail {
    lines: Arc<Mutex<VecDeque<String>>>,
    limit: usize,
}

impl StderrTail {
    pub fn new(limit: usize) -> Self {
        Self {
            lines: Arc::new(Mutex::new(VecDeque::new())),
            limit: limit.max(1),
        }
    }

    pub fn push(&self, line: String) {
        let mut lines = self.lines.lock().unwrap();
        if lines.len() >= self.limit {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().iter().cloned().collect()
    }

    /// Last line, for a one-line diagnostic chip.
    pub fn last(&self) -> Option<String> {
        self.lines.lock().unwrap().back().cloned()
    }
}

/// Drain a child's stderr into the bounded tail.
pub async fn pump_stderr<R>(reader: R, tail: StderrTail)
where
    R: AsyncRead + Unpin,
{
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            tail.push(trimmed.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_are_split_on_newlines_and_survive_junk() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n",
            "not json\n",
            "\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\"}\n"
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        read_frames(input.as_bytes(), tx).await;
        assert_eq!(rx.try_recv().unwrap()["id"], 1);
        assert_eq!(rx.try_recv().unwrap()["method"], "session/update");
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn frames_round_trip_through_the_writer() {
        let (mut client, server) = tokio::io::duplex(4096);
        let value = serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "initialize"});
        write_frame(&mut client, &value).await.unwrap();
        // Close the write end so the reader observes EOF after the frame.
        drop(client);
        let (tx, mut rx) = mpsc::unbounded_channel();
        read_frames(server, tx).await;
        assert_eq!(rx.try_recv().unwrap(), value);
    }

    #[test]
    fn stderr_tail_is_bounded_and_keeps_the_newest_lines() {
        let tail = StderrTail::new(2);
        tail.push("one".into());
        tail.push("two".into());
        tail.push("three".into());
        assert_eq!(tail.lines(), vec!["two".to_string(), "three".to_string()]);
        assert_eq!(tail.last().as_deref(), Some("three"));
    }

    #[test]
    fn bus_drops_only_closed_subscribers() {
        let bus: Bus<u32> = Bus::default();
        let mut rx = bus.subscribe();
        bus.send(1);
        assert_eq!(rx.try_recv().unwrap(), 1);
        drop(rx);
        bus.send(2);
        assert_eq!(bus.subscriber_count(), 0);
    }
}
