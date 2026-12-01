//! Claude Code stream-json client: typed events, permission round-trips, and
//! interrupt control requests over stdio.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use acp_client::transport::{pump_stderr, read_frames, spawn_agent, write_frame, Bus, StderrTail};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

use crate::protocol::*;
use crate::ClaudeError;

/// How the CLI was launched, for the parts of the stream this client decodes.
#[derive(Debug, Clone)]
pub struct ClaudeClientConfig {
    /// `--include-partial-messages` was passed, so text also arrives as deltas.
    pub include_partial_messages: bool,
    pub stderr_tail_lines: usize,
}

impl Default for ClaudeClientConfig {
    fn default() -> Self {
        Self {
            include_partial_messages: true,
            stderr_tail_lines: 64,
        }
    }
}

/// Operator decision for a `can_use_tool` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny,
}

struct Shared {
    writer: AsyncMutex<Option<Box<dyn AsyncWrite + Unpin + Send>>>,
    events: Bus<ServerEvent>,
    results: Bus<ClaudeResult>,
    permissions: Bus<ClaudePermissionRequest>,
    closed: Bus<()>,
    stderr: StderrTail,
    child: StdMutex<Option<Child>>,
    /// Permission requests by id, so an allow can echo the original input.
    pending_permissions: StdMutex<HashMap<String, ClaudePermissionRequest>>,
    /// Interrupt acknowledgements by control request id.
    pending_controls: StdMutex<HashMap<String, oneshot::Sender<()>>>,
    next_request: AtomicU64,
    closed_flag: AtomicBool,
    include_partial: bool,
}

impl Shared {
    fn request_id(&self) -> String {
        let n = self.next_request.fetch_add(1, Ordering::Relaxed);
        format!("hex-{n}")
    }

    fn mark_closed(&self) {
        if self.closed_flag.swap(true, Ordering::SeqCst) {
            return;
        }
        self.closed.send(());
        let mut pending = self.pending_controls.lock().unwrap();
        pending.clear();
    }
}

/// One CLI process (or, in tests, one pair of streams).
#[derive(Clone)]
pub struct ClaudeClient {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for ClaudeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeClient")
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl ClaudeClient {
    /// Spawn `command args…` and speak stream-json over its pipes.
    pub fn spawn(
        command: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
        config: ClaudeClientConfig,
    ) -> Result<Self, ClaudeError> {
        let agent = spawn_agent(command, args, env, cwd)?;
        let acp_client::transport::AgentChild {
            child,
            stdin,
            stdout,
            stderr,
        } = agent;
        let client = Self::build(stdout, stdin, Some(child), Some(stderr), config);
        Ok(client)
    }

    /// Build a client over arbitrary streams (tests, or an embedded CLI).
    pub fn from_streams<R, W>(reader: R, writer: W, config: ClaudeClientConfig) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::build(reader, writer, None, None, config)
    }

    fn build<R, W>(
        reader: R,
        writer: W,
        child: Option<Child>,
        stderr: Option<tokio::process::ChildStderr>,
        config: ClaudeClientConfig,
    ) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let shared = Arc::new(Shared {
            writer: AsyncMutex::new(Some(Box::new(writer))),
            events: Bus::default(),
            results: Bus::default(),
            permissions: Bus::default(),
            closed: Bus::default(),
            stderr: StderrTail::new(config.stderr_tail_lines),
            child: StdMutex::new(child),
            pending_permissions: StdMutex::new(HashMap::new()),
            pending_controls: StdMutex::new(HashMap::new()),
            next_request: AtomicU64::new(1),
            closed_flag: AtomicBool::new(false),
            include_partial: config.include_partial_messages,
        });
        if let Some(stderr) = stderr {
            let tail = shared.stderr.clone();
            tokio::spawn(async move { pump_stderr(stderr, tail).await });
        }
        let reader_shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let pump = tokio::spawn(async move { read_frames(reader, tx).await });
            while let Some(frame) = rx.recv().await {
                handle_frame(&reader_shared, frame);
            }
            let _ = pump.await;
            reader_shared.mark_closed();
        });
        Self { shared }
    }

    pub fn subscribe_events(&self) -> mpsc::UnboundedReceiver<ServerEvent> {
        self.shared.events.subscribe()
    }

    pub fn subscribe_results(&self) -> mpsc::UnboundedReceiver<ClaudeResult> {
        self.shared.results.subscribe()
    }

    pub fn subscribe_permissions(&self) -> mpsc::UnboundedReceiver<ClaudePermissionRequest> {
        self.shared.permissions.subscribe()
    }

    pub fn subscribe_closed(&self) -> mpsc::UnboundedReceiver<()> {
        self.shared.closed.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed_flag.load(Ordering::SeqCst)
    }

    pub fn stderr_tail(&self) -> Vec<String> {
        self.shared.stderr.lines()
    }

    async fn write(&self, value: Value) -> Result<(), ClaudeError> {
        if self.is_closed() {
            return Err(ClaudeError::Closed);
        }
        let mut writer = self.shared.writer.lock().await;
        let Some(writer) = writer.as_mut() else {
            return Err(ClaudeError::Closed);
        };
        write_frame(writer, &value).await
    }

    /// Send one operator turn. The CLI keeps running between turns.
    pub async fn send_user_text(&self, text: &str) -> Result<(), ClaudeError> {
        self.write(json!({
            "type": "user",
            "message": { "role": "user", "content": text }
        }))
        .await
    }

    /// Send pre-built content blocks (text plus images, for example).
    pub async fn send_user_blocks(&self, content: Value) -> Result<(), ClaudeError> {
        self.write(json!({
            "type": "user",
            "message": { "role": "user", "content": content }
        }))
        .await
    }

    /// Ask the CLI to stop the current turn. Resolves when the CLI acknowledges.
    pub async fn interrupt(&self) -> Result<(), ClaudeError> {
        let request_id = self.shared.request_id();
        let (tx, rx) = oneshot::channel();
        self.shared
            .pending_controls
            .lock()
            .unwrap()
            .insert(request_id.clone(), tx);
        self.write(json!({
            "type": "control_request",
            "request_id": request_id,
            "request": { "subtype": "interrupt" }
        }))
        .await?;
        match tokio::time::timeout(Duration::from_secs(5), rx).await {
            Ok(Ok(())) | Err(_) => Ok(()),
            // A closed pipe is reported by the next call; an interrupt that
            // cannot be acknowledged must not fail the cancel path.
            Ok(Err(_)) => Ok(()),
        }
    }

    /// Switch permission mode mid-session (the CLI's own mode vocabulary).
    pub async fn set_permission_mode(&self, mode: &str) -> Result<(), ClaudeError> {
        let request_id = self.shared.request_id();
        self.write(json!({
            "type": "control_request",
            "request_id": request_id,
            "request": { "subtype": "set_permission_mode", "mode": mode }
        }))
        .await
    }

    /// Answer a `can_use_tool` request. An allow echoes the original input.
    pub async fn respond_permission(
        &self,
        request_id: &str,
        decision: PermissionDecision,
    ) -> Result<(), ClaudeError> {
        let request = self
            .shared
            .pending_permissions
            .lock()
            .unwrap()
            .remove(request_id)
            .ok_or_else(|| {
                ClaudeError::InvalidResponse(format!("permission {request_id} is not pending"))
            })?;
        let response = match decision {
            PermissionDecision::Allow => json!({
                "behavior": "allow",
                "updatedInput": request.input,
            }),
            PermissionDecision::Deny => json!({
                "behavior": "deny",
                "message": "Denied by the operator.",
            }),
        };
        self.write(json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": request_id,
                "response": response,
            }
        }))
        .await
    }

    /// Close stdin and stop the process. Safe to call twice.
    pub async fn shutdown(&self) {
        {
            let mut writer = self.shared.writer.lock().await;
            writer.take();
        }
        let child = self.shared.child.lock().unwrap().take();
        if let Some(mut child) = child {
            if tokio::time::timeout(Duration::from_secs(2), child.wait())
                .await
                .is_err()
            {
                let _ = child.kill().await;
            }
        }
        self.shared.mark_closed();
    }
}

/// Decode one stdout line into publisher calls.
fn handle_frame(shared: &Shared, frame: Value) {
    let kind = frame.get("type").and_then(Value::as_str).unwrap_or_default();
    match kind {
        "system" => {
            let subtype = frame
                .get("subtype")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match subtype {
                "init" => match serde_json::from_value::<SessionInit>(frame) {
                    Ok(init) => shared.events.send(ServerEvent::SessionStarted(init)),
                    Err(err) => shared.events.send(ServerEvent::Diagnostic {
                        line: format!("unreadable session init: {err}"),
                    }),
                },
                "error" => {
                    let message = frame
                        .get("error")
                        .or_else(|| frame.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("claude reported an error")
                        .to_string();
                    shared
                        .events
                        .send(ServerEvent::Diagnostic { line: message });
                }
                // "status" and hook lifecycle lines are not needed by the cockpit.
                _ => {}
            }
        }
        "assistant" => {
            let blocks = frame
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(|content| serde_json::from_value::<Vec<ContentBlock>>(content.clone()).ok())
                .unwrap_or_default();
            for block in blocks {
                match block {
                    ContentBlock::Text { text } => {
                        // With partial messages the deltas already carried this
                        // text, so the full block would duplicate it.
                        if !text.is_empty() && !shared.include_partial {
                            shared.events.send(ServerEvent::AssistantText { text });
                        }
                    }
                    ContentBlock::Thinking { thinking } => {
                        if !thinking.is_empty() {
                            shared
                                .events
                                .send(ServerEvent::AssistantThinking { text: thinking });
                        }
                    }
                    ContentBlock::ToolUse { id, name, input } => {
                        shared
                            .events
                            .send(ServerEvent::ToolUse { id, name, input });
                    }
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } => {
                        shared.events.send(ServerEvent::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        });
                    }
                    ContentBlock::Unknown => {}
                }
            }
        }
        "user" => {
            let blocks = frame
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(|content| serde_json::from_value::<Vec<ContentBlock>>(content.clone()).ok())
                .unwrap_or_default();
            for block in blocks {
                if let ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } = block
                {
                    shared.events.send(ServerEvent::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    });
                }
            }
        }
        "stream_event" => {
            let Some(event) = frame.get("event") else {
                return;
            };
            if event.get("type").and_then(Value::as_str) != Some("content_block_delta") {
                return;
            }
            let Some(delta) = event.get("delta") else {
                return;
            };
            match delta.get("type").and_then(Value::as_str) {
                Some("text_delta") => {
                    if let Some(text) = delta.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            shared
                                .events
                                .send(ServerEvent::TextDelta { text: text.to_string() });
                        }
                    }
                }
                Some("thinking_delta") => {
                    if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                        if !text.is_empty() {
                            shared
                                .events
                                .send(ServerEvent::ThinkingDelta { text: text.to_string() });
                        }
                    }
                }
                _ => {}
            }
        }
        "result" => match serde_json::from_value::<ClaudeResult>(frame) {
            Ok(result) => {
                shared.events.send(ServerEvent::Result(result.clone()));
                shared.results.send(result);
            }
            Err(err) => shared.events.send(ServerEvent::Diagnostic {
                line: format!("unreadable result line: {err}"),
            }),
        },
        "control_request" => {
            let request_id = frame
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let Some(request) = frame.get("request") else {
                return;
            };
            if request.get("subtype").and_then(Value::as_str) != Some("can_use_tool") {
                return;
            }
            let request = ClaudePermissionRequest {
                request_id,
                tool_name: request
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string(),
                input: request.get("input").cloned().unwrap_or(Value::Null),
                description: request
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                suggestions: request
                    .get("permission_suggestions")
                    .cloned()
                    .unwrap_or(Value::Array(Vec::new())),
            };
            shared
                .pending_permissions
                .lock()
                .unwrap()
                .insert(request.request_id.clone(), request.clone());
            shared.permissions.send(request);
        }
        "control_response" => {
            let Some(response) = frame.get("response") else {
                return;
            };
            if let Some(request_id) = response.get("request_id").and_then(Value::as_str) {
                if let Some(tx) = shared
                    .pending_controls
                    .lock()
                    .unwrap()
                    .remove(request_id)
                {
                    let _ = tx.send(());
                }
            }
        }
        _ => {}
    }
}
