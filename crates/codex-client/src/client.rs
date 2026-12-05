//! Codex app-server client: request correlation, typed events, and approval
//! round-trips over stdio.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use acp_client::transport::{read_frames, spawn_agent, write_frame, Bus, StderrTail};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::protocol::*;
use crate::CodexError;

const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Debug, Clone)]
pub struct CodexClientConfig {
    pub client_name: String,
    pub client_version: String,
    /// Per-request ceiling. `turn/start` returns immediately; turn completion
    /// arrives as a notification.
    pub request_timeout: Duration,
    pub stderr_tail_lines: usize,
}

impl Default for CodexClientConfig {
    fn default() -> Self {
        Self {
            client_name: "hex-desktop".to_string(),
            client_version: env!("CARGO_PKG_VERSION").to_string(),
            request_timeout: Duration::from_secs(120),
            stderr_tail_lines: 64,
        }
    }
}

/// Codex's approval request kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalKind {
    Command,
    Patch,
}

/// Operator decision mapped onto Codex's decision vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Accept,
    AcceptForSession,
    Decline,
    Cancel,
}

impl ApprovalDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::AcceptForSession => "acceptForSession",
            Self::Decline => "decline",
            Self::Cancel => "cancel",
        }
    }
}

/// A Codex approval request awaiting an operator decision.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalRequest {
    pub request_id: u64,
    pub kind: ApprovalKind,
    pub thread_id: Option<String>,
    pub command: Option<String>,
    pub reason: Option<String>,
    pub grant_root: Option<String>,
    pub item_id: Option<String>,
}

/// One server notification, normalized.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    ThreadStarted {
        thread_id: String,
    },
    TurnStarted {
        thread_id: String,
        turn_id: String,
    },
    ItemStarted {
        thread_id: String,
        turn_id: String,
        item: ThreadItem,
    },
    ItemCompleted {
        thread_id: String,
        turn_id: String,
        item: ThreadItem,
    },
    TurnCompleted(TurnCompleted),
    /// A notification this build does not model.
    Unknown {
        method: String,
    },
}

type Pending = StdMutex<HashMap<u64, oneshot::Sender<Result<Value, CodexError>>>>;

struct Inner {
    outbound: mpsc::UnboundedSender<Value>,
    pending: Pending,
    next_id: AtomicU64,
    events: Bus<ServerEvent>,
    completions: Bus<TurnCompleted>,
    approvals: Bus<ApprovalRequest>,
    closed: broadcast::Sender<()>,
    is_closed: AtomicBool,
    stderr: StderrTail,
    child: StdMutex<Option<tokio::process::Child>>,
    timeout: Duration,
    config: CodexClientConfig,
}

/// One Codex app-server connection.
#[derive(Clone)]
pub struct CodexClient {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for CodexClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexClient")
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl CodexClient {
    pub fn spawn(
        command: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
        config: CodexClientConfig,
    ) -> Result<Self, CodexError> {
        let agent = spawn_agent(command, args, env, cwd)?;
        let client = Self::attach(agent.stdout, agent.stdin, Some(agent.stderr), config);
        *client.inner.child.lock().unwrap() = Some(agent.child);
        Ok(client)
    }

    pub fn from_streams<R, W>(reader: R, writer: W, config: CodexClientConfig) -> Self
    where
        R: tokio::io::AsyncRead + Send + Unpin + 'static,
        W: tokio::io::AsyncWrite + Send + Unpin + 'static,
    {
        Self::attach(reader, writer, None, config)
    }

    fn attach<R, W>(
        reader: R,
        mut writer: W,
        stderr: Option<tokio::process::ChildStderr>,
        config: CodexClientConfig,
    ) -> Self
    where
        R: tokio::io::AsyncRead + Send + Unpin + 'static,
        W: tokio::io::AsyncWrite + Send + Unpin + 'static,
    {
        let (outbound, mut outbound_rx) = mpsc::unbounded_channel::<Value>();
        let (closed, _) = broadcast::channel(1);
        let stderr_tail = StderrTail::new(config.stderr_tail_lines);
        let inner = Arc::new(Inner {
            outbound,
            pending: StdMutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            events: Bus::default(),
            completions: Bus::default(),
            approvals: Bus::default(),
            closed,
            is_closed: AtomicBool::new(false),
            stderr: stderr_tail.clone(),
            child: StdMutex::new(None),
            timeout: config.request_timeout,
            config: config.clone(),
        });

        tokio::spawn(async move {
            while let Some(value) = outbound_rx.recv().await {
                if write_frame(&mut writer, &value).await.is_err() {
                    return;
                }
            }
        });

        if let Some(stderr) = stderr {
            tokio::spawn(acp_client::transport::pump_stderr(stderr, stderr_tail));
        }

        let reader_inner = Arc::clone(&inner);
        tokio::spawn(async move {
            let (frame_tx, mut frame_rx) = mpsc::unbounded_channel();
            let pump = tokio::spawn(read_frames(reader, frame_tx));
            while let Some(value) = frame_rx.recv().await {
                dispatch_frame(&reader_inner, value);
            }
            let _ = pump.await;
            close_inner(&reader_inner);
        });

        Self { inner }
    }

    fn send(&self, value: Value) -> Result<(), CodexError> {
        if self.is_closed() {
            return Err(CodexError::Closed);
        }
        self.inner
            .outbound
            .send(value)
            .map_err(|_| CodexError::Closed)
    }

    /// Lower-level request used by tests and for methods without a typed helper.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, CodexError> {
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
        match tokio::time::timeout(self.inner.timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CodexError::Closed),
            Err(_) => {
                self.inner.pending.lock().unwrap().remove(&id);
                Err(CodexError::Timeout(method.to_string()))
            }
        }
    }

    pub async fn initialize(&self) -> Result<InitializeResponse, CodexError> {
        let params = json!({
            "clientInfo": {
                "name": self.inner.config.client_name,
                "title": "HEX Desktop Cockpit",
                "version": self.inner.config.client_version,
            }
        });
        let value = self.request(METHOD_INITIALIZE, params).await?;
        Ok(InitializeResponse::parse(&value))
    }

    pub async fn start_thread(
        &self,
        params: ThreadStartParams,
    ) -> Result<ThreadStartResponse, CodexError> {
        let value = self.request(METHOD_THREAD_START, params.to_json()).await?;
        ThreadStartResponse::parse(&value).ok_or_else(|| {
            CodexError::InvalidResponse("thread/start returned no thread id".to_string())
        })
    }

    pub async fn resume_thread(&self, thread_id: &str) -> Result<ThreadStartResponse, CodexError> {
        let value = self
            .request(METHOD_THREAD_RESUME, json!({ "threadId": thread_id }))
            .await?;
        ThreadStartResponse::parse(&value).ok_or_else(|| {
            CodexError::InvalidResponse("thread/resume returned no thread id".to_string())
        })
    }

    /// Fork a thread into an independent one.
    pub async fn fork_thread(&self, thread_id: &str) -> Result<ThreadStartResponse, CodexError> {
        let value = self
            .request(METHOD_THREAD_FORK, json!({ "threadId": thread_id }))
            .await?;
        ThreadStartResponse::parse(&value).ok_or_else(|| {
            CodexError::InvalidResponse("thread/fork returned no thread id".to_string())
        })
    }

    /// Start a turn. Completion arrives on [`Self::subscribe_turn_completed`].
    pub async fn start_turn(
        &self,
        thread_id: &str,
        text: &str,
        model: Option<&str>,
        approval_policy: Option<&str>,
    ) -> Result<TurnStartResponse, CodexError> {
        let mut params = json!({
            "threadId": thread_id,
            "input": [{ "type": "text", "text": text }],
        });
        if let Some(model) = model {
            params["model"] = json!(model);
        }
        if let Some(policy) = approval_policy {
            params["approvalPolicy"] = json!(policy);
        }
        let value = self.request(METHOD_TURN_START, params).await?;
        Ok(TurnStartResponse::parse(&value))
    }

    pub async fn interrupt(&self, thread_id: &str) -> Result<(), CodexError> {
        self.request(METHOD_TURN_INTERRUPT, json!({ "threadId": thread_id }))
            .await
            .map(|_| ())
    }

    /// Raw `model/list` result (mapped by the adapter).
    pub async fn list_models(&self) -> Result<Value, CodexError> {
        self.request(METHOD_MODEL_LIST, json!({})).await
    }

    /// Answer an approval request with a native decision.
    pub fn respond_approval(
        &self,
        request_id: u64,
        decision: ApprovalDecision,
    ) -> Result<(), CodexError> {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "result": { "decision": decision.as_str() },
        }))
    }

    pub fn subscribe_events(&self) -> mpsc::UnboundedReceiver<ServerEvent> {
        self.inner.events.subscribe()
    }

    /// Turn completions are correlated by `(thread_id, turn_id)`.
    pub fn subscribe_turn_completed(&self) -> mpsc::UnboundedReceiver<TurnCompleted> {
        self.inner.completions.subscribe()
    }

    pub fn subscribe_approvals(&self) -> mpsc::UnboundedReceiver<ApprovalRequest> {
        self.inner.approvals.subscribe()
    }

    pub fn subscribe_closed(&self) -> broadcast::Receiver<()> {
        self.inner.closed.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed.load(Ordering::SeqCst)
    }

    pub fn stderr_tail(&self) -> Vec<String> {
        self.inner.stderr.lines()
    }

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
    let pending: Vec<oneshot::Sender<Result<Value, CodexError>>> = inner
        .pending
        .lock()
        .unwrap()
        .drain()
        .map(|(_, tx)| tx)
        .collect();
    for tx in pending {
        let _ = tx.send(Err(CodexError::Closed));
    }
    let _ = inner.closed.send(());
}

fn dispatch_frame(inner: &Arc<Inner>, value: Value) {
    let method = value
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    match (method, value.get("id")) {
        (Some(method), Some(id)) => {
            let Some(request_id) = id.as_u64() else {
                return;
            };
            let params = value.get("params").cloned().unwrap_or(Value::Null);
            let approval = match method.as_str() {
                REQUEST_EXEC_APPROVAL => Some(ApprovalRequest {
                    request_id,
                    kind: ApprovalKind::Command,
                    thread_id: params
                        .get("threadId")
                        .or_else(|| params.get("conversationId"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    command: params
                        .get("command")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    reason: params
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    grant_root: None,
                    item_id: params
                        .get("itemId")
                        .or_else(|| params.get("callId"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                }),
                REQUEST_PATCH_APPROVAL => Some(ApprovalRequest {
                    request_id,
                    kind: ApprovalKind::Patch,
                    thread_id: params
                        .get("conversationId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    command: None,
                    reason: params
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    grant_root: params
                        .get("grantRoot")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    item_id: params
                        .get("callId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                }),
                _ => None,
            };
            match approval {
                Some(approval) => inner.approvals.send(approval),
                None => {
                    // Never leave an unknown request hanging.
                    let _ = inner.outbound.send(json!({
                        "jsonrpc": "2.0",
                        "id": request_id,
                        "error": {
                            "code": METHOD_NOT_FOUND,
                            "message": format!("method not found: {method}")
                        }
                    }));
                }
            }
        }
        (Some(method), None) => {
            let params = value.get("params").cloned().unwrap_or(Value::Null);
            let event = match method.as_str() {
                NOTIFY_THREAD_STARTED => params
                    .get("thread")
                    .and_then(|thread| thread.get("id"))
                    .and_then(Value::as_str)
                    .map(|thread_id| ServerEvent::ThreadStarted {
                        thread_id: thread_id.to_string(),
                    }),
                NOTIFY_TURN_STARTED => {
                    let thread_id = params.get("threadId").and_then(Value::as_str);
                    let turn_id = params
                        .get("turn")
                        .and_then(|turn| turn.get("id"))
                        .and_then(Value::as_str);
                    match (thread_id, turn_id) {
                        (Some(thread_id), Some(turn_id)) => Some(ServerEvent::TurnStarted {
                            thread_id: thread_id.to_string(),
                            turn_id: turn_id.to_string(),
                        }),
                        _ => None,
                    }
                }
                NOTIFY_ITEM_STARTED | NOTIFY_ITEM_COMPLETED => {
                    let thread_id = params
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let turn_id = params
                        .get("turnId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    params.get("item").and_then(ThreadItem::parse).map(|item| {
                        if method == NOTIFY_ITEM_STARTED {
                            ServerEvent::ItemStarted {
                                thread_id,
                                turn_id,
                                item,
                            }
                        } else {
                            ServerEvent::ItemCompleted {
                                thread_id,
                                turn_id,
                                item,
                            }
                        }
                    })
                }
                NOTIFY_TURN_COMPLETED => TurnCompleted::parse(&params).map(|completed| {
                    inner.completions.send(completed.clone());
                    ServerEvent::TurnCompleted(completed)
                }),
                _ => Some(ServerEvent::Unknown { method }),
            };
            if let Some(event) = event {
                inner.events.send(event);
            }
        }
        (None, Some(id)) => {
            let Some(request_id) = id.as_u64() else {
                return;
            };
            let Some(tx) = inner.pending.lock().unwrap().remove(&request_id) else {
                return;
            };
            let result = match value.get("error") {
                Some(error) => Err(CodexError::Rpc {
                    code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown Codex error")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn closed_transport_fails_requests() {
        let (client_read, server_write) = tokio::io::duplex(4096);
        let (server_read, client_write) = tokio::io::duplex(4096);
        drop(server_read);
        drop(server_write);
        let client =
            CodexClient::from_streams(client_read, client_write, CodexClientConfig::default());
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(client.is_closed());
        assert!(client.initialize().await.is_err());
    }

    #[test]
    fn approval_decisions_use_the_codex_vocabulary() {
        assert_eq!(ApprovalDecision::Accept.as_str(), "accept");
        assert_eq!(
            ApprovalDecision::AcceptForSession.as_str(),
            "acceptForSession"
        );
        assert_eq!(ApprovalDecision::Decline.as_str(), "decline");
        assert_eq!(ApprovalDecision::Cancel.as_str(), "cancel");
    }
}
