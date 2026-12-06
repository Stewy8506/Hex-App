//! ACP client: request correlation, notification fan-out, and permission
//! round-trips over a spawned agent's stdio.
//!
//! The client owns exactly one child process. It never interprets HEX concepts;
//! unknown server methods are answered with `-32601` and unknown notifications
//! are dropped, as the protocol requires of a client that did not advertise
//! those capabilities.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{broadcast, mpsc, oneshot, Notify};

use crate::error::AcpClientError;
use crate::protocol::{
    AgentCapabilities, AuthenticateRequest, ContentBlock, Implementation, InitializeRequest,
    InitializeResponse, NewSessionRequest, NewSessionResponse, PermissionOption, PermissionOutcome,
    PromptRequest, PromptResponse, RequestPermissionRequest, SessionNotification, ToolCallUpdate,
};
use crate::transport::{read_frames, spawn_agent, write_frame, Bus, StderrTail};

/// JSON-RPC method-not-found, the required answer to a method we never
/// advertised support for.
const METHOD_NOT_FOUND: i64 = -32601;

/// Client configuration.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub client_info: Implementation,
    /// Per-request ceiling for handshake and session metadata RPCs, and the
    /// inactivity ceiling between streaming updates on `session/prompt`.
    pub request_timeout: Duration,
    /// Absolute ceiling for a single `session/prompt` turn.
    pub turn_timeout: Duration,
    /// How many stderr lines to retain for diagnostics.
    pub stderr_tail_lines: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            client_info: Implementation {
                name: "HEX Desktop Cockpit".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
            request_timeout: Duration::from_secs(120),
            turn_timeout: Duration::from_secs(30 * 60),
            stderr_tail_lines: 64,
        }
    }
}

/// A permission request awaiting an operator decision.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequested {
    /// JSON-RPC request id to answer with.
    pub request_id: u64,
    pub session_id: String,
    pub tool_call: ToolCallUpdate,
    pub options: Vec<PermissionOption>,
}

/// Re-export so callers answer with the schema type directly.
pub type PermissionReply = PermissionOutcome;

/// Marker for a closed transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportClosed;

type Pending = StdMutex<HashMap<u64, oneshot::Sender<Result<Value, AcpClientError>>>>;

struct Inner {
    outbound: mpsc::UnboundedSender<Value>,
    pending: Pending,
    next_id: AtomicU64,
    updates: Bus<SessionNotification>,
    permissions: Bus<PermissionRequested>,
    closed: broadcast::Sender<()>,
    is_closed: AtomicBool,
    capabilities: StdMutex<Option<AgentCapabilities>>,
    /// Permission request id → session id, so `session/cancel` can answer
    /// every outstanding permission with the `cancelled` outcome.
    pending_permissions: StdMutex<HashMap<u64, String>>,
    stderr: StderrTail,
    child: StdMutex<Option<tokio::process::Child>>,
    timeout: Duration,
    turn_timeout: Duration,
    activity: Notify,
    client_info: Implementation,
}

/// One ACP agent connection.
#[derive(Clone)]
pub struct AcpClient {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for AcpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpClient")
            .field("closed", &self.is_closed())
            .field("pending", &self.pending_len())
            .finish()
    }
}

impl AcpClient {
    /// Spawn an agent process and attach to its stdio.
    pub fn spawn(
        command: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
        config: ClientConfig,
    ) -> Result<Self, AcpClientError> {
        let agent = spawn_agent(command, args, env, cwd)?;
        let client = Self::attach(agent.stdout, agent.stdin, Some(agent.stderr), config);
        *client.inner.child.lock().unwrap() = Some(agent.child);
        Ok(client)
    }

    /// Attach to an in-memory transport (tests, future socket transports).
    pub fn from_streams<R, W>(reader: R, writer: W, config: ClientConfig) -> Self
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        Self::attach(reader, writer, None, config)
    }

    fn attach<R, W>(
        reader: R,
        mut writer: W,
        stderr: Option<tokio::process::ChildStderr>,
        config: ClientConfig,
    ) -> Self
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (outbound, mut outbound_rx) = mpsc::unbounded_channel::<Value>();
        let (closed, _) = broadcast::channel(1);
        let stderr_tail = StderrTail::new(config.stderr_tail_lines);
        let inner = Arc::new(Inner {
            outbound,
            pending: StdMutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            updates: Bus::default(),
            permissions: Bus::default(),
            closed,
            is_closed: AtomicBool::new(false),
            capabilities: StdMutex::new(None),
            pending_permissions: StdMutex::new(HashMap::new()),
            stderr: stderr_tail.clone(),
            child: StdMutex::new(None),
            timeout: config.request_timeout,
            turn_timeout: config.turn_timeout.max(config.request_timeout),
            activity: Notify::new(),
            client_info: config.client_info.clone(),
        });

        // Writer: one JSON value per line, flushed per frame.
        tokio::spawn(async move {
            while let Some(value) = outbound_rx.recv().await {
                if write_frame(&mut writer, &value).await.is_err() {
                    return;
                }
            }
        });

        // Stderr tail for diagnostics.
        if let Some(stderr) = stderr {
            let tail = stderr_tail;
            tokio::spawn(crate::transport::pump_stderr(stderr, tail));
        }

        // Reader: correlate responses, fan out notifications, answer unknowns.
        let reader_inner = Arc::clone(&inner);
        tokio::spawn(async move {
            let (frame_tx, mut frame_rx) = mpsc::unbounded_channel();
            let pump = tokio::spawn(read_frames(reader, frame_tx));
            // Dispatch as frames arrive; the pump closing its sender ends the
            // loop exactly when the transport ends.
            while let Some(value) = frame_rx.recv().await {
                dispatch_frame(&reader_inner, value);
            }
            let _ = pump.await;
            close_inner(&reader_inner);
        });

        Self { inner }
    }

    fn send(&self, value: Value) -> Result<(), AcpClientError> {
        if self.is_closed() {
            return Err(AcpClientError::Closed);
        }
        self.inner
            .outbound
            .send(value)
            .map_err(|_| AcpClientError::Closed)
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, AcpClientError> {
        let (id, rx) = self.send_request(method, params)?;
        match tokio::time::timeout(self.inner.timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AcpClientError::Closed),
            Err(_) => {
                self.inner.pending.lock().unwrap().remove(&id);
                Err(AcpClientError::Timeout(method.to_string()))
            }
        }
    }

    async fn request_prompt(&self, params: Value) -> Result<Value, AcpClientError> {
        let (id, mut rx) = self.send_request("session/prompt", params)?;
        let absolute_deadline = tokio::time::Instant::now() + self.inner.turn_timeout;
        let idle_duration = self.inner.timeout;
        loop {
            let notified = self.inner.activity.notified();
            let now = tokio::time::Instant::now();
            if now >= absolute_deadline {
                self.inner.pending.lock().unwrap().remove(&id);
                return Err(AcpClientError::Timeout("session/prompt".to_string()));
            }
            let idle_deadline = (now + idle_duration).min(absolute_deadline);
            tokio::select! {
                res = &mut rx => {
                    return match res {
                        Ok(result) => result,
                        Err(_) => Err(AcpClientError::Closed),
                    };
                }
                _ = notified => {
                    // Streaming updates or permission replies reset the idle budget.
                    continue;
                }
                _ = tokio::time::sleep_until(idle_deadline) => {
                    // Do not time out the agent while waiting on the operator to
                    // answer a pending permission request.
                    if !self.inner.pending_permissions.lock().unwrap().is_empty()
                        && tokio::time::Instant::now() < absolute_deadline
                    {
                        continue;
                    }
                    self.inner.pending.lock().unwrap().remove(&id);
                    return Err(AcpClientError::Timeout("session/prompt".to_string()));
                }
            }
        }
    }

    fn send_request(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(u64, oneshot::Receiver<Result<Value, AcpClientError>>), AcpClientError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().unwrap().insert(id, tx);
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) = self.send(frame) {
            self.inner.pending.lock().unwrap().remove(&id);
            return Err(err);
        }
        Ok((id, rx))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), AcpClientError> {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    /// `initialize` — negotiate protocol version and read agent capabilities.
    pub async fn initialize(&self) -> Result<InitializeResponse, AcpClientError> {
        let request = InitializeRequest {
            client_info: Some(self.inner.client_info.clone()),
            ..InitializeRequest::default()
        };
        self.initialize_with(request).await
    }

    /// `initialize` with an explicit request (client info, capabilities).
    pub async fn initialize_with(
        &self,
        request: InitializeRequest,
    ) -> Result<InitializeResponse, AcpClientError> {
        let value = self
            .request("initialize", serde_json::to_value(&request)?)
            .await?;
        let response: InitializeResponse = serde_json::from_value(value)
            .map_err(|err| AcpClientError::InvalidResponse(format!("initialize: {err}")))?;
        *self.inner.capabilities.lock().unwrap() = Some(response.agent_capabilities.clone());
        Ok(response)
    }

    /// Capabilities reported by the most recent handshake.
    pub fn agent_capabilities(&self) -> Option<AgentCapabilities> {
        self.inner.capabilities.lock().unwrap().clone()
    }

    /// `authenticate` with a method advertised by the handshake.
    pub async fn authenticate(&self, method_id: &str) -> Result<(), AcpClientError> {
        let request = AuthenticateRequest {
            method_id: method_id.to_string(),
        };
        self.request("authenticate", serde_json::to_value(request)?)
            .await
            .map(|_| ())
    }

    /// `session/new`.
    pub async fn new_session(&self, cwd: &Path) -> Result<NewSessionResponse, AcpClientError> {
        let request = NewSessionRequest {
            cwd: cwd.to_string_lossy().to_string(),
            mcp_servers: Vec::new(),
        };
        let value = self
            .request("session/new", serde_json::to_value(&request)?)
            .await?;
        serde_json::from_value(value)
            .map_err(|err| AcpClientError::InvalidResponse(format!("session/new: {err}")))
    }

    /// `session/load` — only valid when the agent advertises `loadSession`.
    pub async fn load_session(
        &self,
        session_id: &str,
        cwd: &Path,
    ) -> Result<NewSessionResponse, AcpClientError> {
        if !self
            .agent_capabilities()
            .map(|caps| caps.load_session)
            .unwrap_or(false)
        {
            return Err(AcpClientError::Unsupported(
                "session/load (agent did not advertise loadSession)".to_string(),
            ));
        }
        let params = json!({
            "sessionId": session_id,
            "cwd": cwd.to_string_lossy(),
            "mcpServers": [],
        });
        let value = self.request("session/load", params).await?;
        // The schema allows an empty result; the session id is then the one we
        // asked for.
        let response: NewSessionResponse =
            serde_json::from_value(value).unwrap_or_else(|_| NewSessionResponse {
                session_id: session_id.to_string(),
                modes: None,
                models: None,
                config_options: None,
            });
        Ok(response)
    }

    /// `session/prompt` with one text block.
    pub async fn prompt(
        &self,
        session_id: &str,
        text: &str,
    ) -> Result<PromptResponse, AcpClientError> {
        self.prompt_blocks(session_id, vec![ContentBlock::text(text)])
            .await
    }

    /// `session/prompt` with explicit content blocks.
    pub async fn prompt_blocks(
        &self,
        session_id: &str,
        prompt: Vec<ContentBlock>,
    ) -> Result<PromptResponse, AcpClientError> {
        let request = PromptRequest {
            session_id: session_id.to_string(),
            prompt,
        };
        let value = self.request_prompt(serde_json::to_value(&request)?).await?;
        Ok(serde_json::from_value(value).unwrap_or(PromptResponse { stop_reason: None }))
    }

    /// `session/cancel` (a notification). Pending permission requests for that
    /// session are answered `cancelled`, as the protocol requires.
    pub async fn cancel(&self, session_id: &str) -> Result<(), AcpClientError> {
        self.notify("session/cancel", json!({ "sessionId": session_id }))?;
        self.cancel_pending_permissions(session_id);
        Ok(())
    }

    /// `session/set_mode`.
    pub async fn set_mode(&self, session_id: &str, mode_id: &str) -> Result<(), AcpClientError> {
        let params = json!({ "sessionId": session_id, "modeId": mode_id });
        self.request("session/set_mode", params).await.map(|_| ())
    }

    /// `session/set_model` — valid when the session advertised a model catalog.
    pub async fn set_model(&self, session_id: &str, model_id: &str) -> Result<(), AcpClientError> {
        let params = json!({ "sessionId": session_id, "modelId": model_id });
        self.request("session/set_model", params).await.map(|_| ())
    }

    /// `session/set_config_option` — updates a session config option when the
    /// agent advertises configurable options.
    pub async fn set_config_option(
        &self,
        session_id: &str,
        config_id: &str,
        value: serde_json::Value,
    ) -> Result<serde_json::Value, AcpClientError> {
        let params = json!({
            "sessionId": session_id,
            "configId": config_id,
            "value": value,
        });
        self.request("session/set_config_option", params).await
    }

    /// Answer a `session/request_permission` request.
    pub fn respond_permission(
        &self,
        request_id: u64,
        outcome: PermissionOutcome,
    ) -> Result<(), AcpClientError> {
        let known = self
            .inner
            .pending_permissions
            .lock()
            .unwrap()
            .remove(&request_id)
            .is_some();
        if !known {
            return Err(AcpClientError::Unsupported(format!(
                "permission request {request_id} is not pending"
            )));
        }
        self.inner.activity.notify_waiters();
        self.send(json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "result": outcome,
        }))
    }

    /// Answer every outstanding permission for a session with `cancelled`.
    pub fn cancel_pending_permissions(&self, session_id: &str) {
        let to_cancel: Vec<u64> = {
            let pending = self.inner.pending_permissions.lock().unwrap();
            pending
                .iter()
                .filter(|(_, owner)| owner.as_str() == session_id)
                .map(|(id, _)| *id)
                .collect()
        };
        for id in to_cancel {
            let _ = self.respond_permission(id, PermissionOutcome::Cancelled);
        }
    }

    /// Stream of parsed `session/update` notifications.
    pub fn subscribe_updates(&self) -> mpsc::UnboundedReceiver<SessionNotification> {
        self.inner.updates.subscribe()
    }

    /// Stream of permission requests awaiting a reply.
    pub fn subscribe_permissions(&self) -> mpsc::UnboundedReceiver<PermissionRequested> {
        self.inner.permissions.subscribe()
    }

    /// Fires once when the transport ends.
    pub fn subscribe_closed(&self) -> broadcast::Receiver<()> {
        self.inner.closed.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed.load(Ordering::SeqCst)
    }

    pub fn stderr_tail(&self) -> Vec<String> {
        self.inner.stderr.lines()
    }

    fn pending_len(&self) -> usize {
        self.inner.pending.lock().unwrap().len()
    }

    /// Kill the child (if any) and fail outstanding requests.
    pub fn shutdown(&self) {
        if let Some(mut child) = self.inner.child.lock().unwrap().take() {
            let _ = child.start_kill();
        }
        close_inner(&self.inner);
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.start_kill();
        }
    }
}

fn close_inner(inner: &Arc<Inner>) {
    if inner.is_closed.swap(true, Ordering::SeqCst) {
        return;
    }
    let pending: Vec<oneshot::Sender<Result<Value, AcpClientError>>> = inner
        .pending
        .lock()
        .unwrap()
        .drain()
        .map(|(_, tx)| tx)
        .collect();
    for tx in pending {
        let _ = tx.send(Err(AcpClientError::Closed));
    }
    inner.pending_permissions.lock().unwrap().clear();
    let _ = inner.closed.send(());
}

/// Route one decoded frame. Must not block the reader.
fn dispatch_frame(inner: &Arc<Inner>, value: Value) {
    let method = value
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    match (method, value.get("id")) {
        // Server → client request (needs a response).
        (Some(method), Some(id)) => {
            let Some(request_id) = id.as_u64() else {
                return;
            };
            if method == "session/request_permission" {
                let Some(params) = value.get("params") else {
                    return;
                };
                match serde_json::from_value::<RequestPermissionRequest>(params.clone()) {
                    Ok(request) => {
                        inner
                            .pending_permissions
                            .lock()
                            .unwrap()
                            .insert(request_id, request.session_id.clone());
                        inner.permissions.send(PermissionRequested {
                            request_id,
                            session_id: request.session_id,
                            tool_call: request.tool_call,
                            options: request.options,
                        });
                        inner.activity.notify_waiters();
                    }
                    Err(_) => {
                        // Malformed permission request: answer cancelled so the
                        // agent is never left waiting on us.
                        let _ = inner.outbound.send(json!({
                            "jsonrpc": "2.0",
                            "id": request_id,
                            "result": PermissionOutcome::Cancelled,
                        }));
                    }
                }
                return;
            }
            // Never advertised: refuse instead of guessing or hanging.
            let _ = inner.outbound.send(json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "error": { "code": METHOD_NOT_FOUND, "message": format!("method not found: {method}") },
            }));
        }
        // Notification.
        (Some(method), None) => {
            if method != "session/update" {
                return;
            }
            let Some(params) = value.get("params") else {
                return;
            };
            let session_id = params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let Some(update) = params.get("update") else {
                return;
            };
            inner.updates.send(SessionNotification {
                session_id,
                update: crate::protocol::SessionUpdate::parse(update),
            });
            inner.activity.notify_waiters();
        }
        // Response to one of our requests.
        (None, Some(id)) => {
            let Some(request_id) = id.as_u64() else {
                return;
            };
            let Some(tx) = inner.pending.lock().unwrap().remove(&request_id) else {
                return;
            };
            let result = match value.get("error") {
                Some(error) => Err(AcpClientError::Rpc {
                    code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown ACP error")
                        .to_string(),
                    data: error.get("data").cloned(),
                }),
                None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(result);
        }
        (None, None) => {}
    }
}
