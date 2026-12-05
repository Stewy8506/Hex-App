//! Asynchronous ACP JSON-RPC 2.0 Bridge connecting HEX Desktop to `harness_core`.
//!
//! Provides bidirectional communication with the autonomous AI runtime:
//! - Connection management: spawned Python ACP child process over stdio
//!   (a Unix-socket connect helper exists for forward compatibility)
//! - Client capabilities handshake via `initialize`
//! - Outbound commands: `new_session`, `send_prompt`, `cancel_session`, `send_approval_decision`
//! - Inbound notification processing: `session/update` (text deltas, nested tool
//!   lifecycle, `stream_end`, terminal `status`) and `session/approvalRequest`
//! - Automatic reconnect loop with exponential backoff

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hex_protocol::client::AcpClient;
use hex_protocol::error::AcpError;
use hex_protocol::models::{
    ApprovalDecisionResponse, ApprovalRequestNotification, ClarifyRequestNotification,
    ClarifyResponseParams, ClarifyResponseResult, ClientInfo, JsonRpcNotification,
    SessionCommandResponse, SessionMode, SessionPromptParams, SessionUpdateNotification,
    TeamActivityMutation, TeamActivityStatus, TeamBlackboardNoteParams, TeamConflictReport,
    TeamContractChangeParams, TeamPeerQueryParams, TeamPeerQueryResult, TeamScopeClaimParams,
    TeamScopeReleaseParams, TeamScopeRenewParams, TeamTaskClaimParams, TeamTaskClaimResult,
    TeamTaskList, TeamTaskOfferParams, VaultActivateResult, VaultStatus, VaultTransferParams,
    VaultTransferResult,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Mutex;

use crate::ui::modals::approval::ToolApprovalChoice;

// The normalized event union lives in `hex-harness`; the HEX adapter emits the
// superset variants (modes, todos, plan artifacts, clarification, teams, cloud,
// extensions) that other harnesses never produce.
pub use hex_harness::{
    HarnessEvent as AcpEvent, HarnessEventBus as AcpEventBus,
    HarnessEventReceiver as AcpEventReceiver, HarnessKind,
};

/// Explicit connection lifecycle state exposed to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
}

/// ACP client bridge connecting the desktop cockpit to `harness_core`.
#[derive(Clone)]
pub struct AcpBridge {
    client: Arc<Mutex<Option<AcpClient>>>,
    event_tx: AcpEventBus,
    is_connected: Arc<AtomicBool>,
    state: Arc<std::sync::Mutex<ConnectionState>>,
    workspace_root: Arc<std::sync::Mutex<Option<PathBuf>>>,
    /// Monotonic id for the most recently attached client. A transport close
    /// handler only tears down the bridge when it still owns this id, so a
    /// stale close from a previous connection cannot clobber a newer one.
    connection_generation: Arc<AtomicU64>,
    /// Sessions with an in-flight turn, shared by every cockpit window so quit
    /// guards see work running anywhere in the process, not just the focused
    /// window.
    active_turns: Arc<std::sync::Mutex<HashSet<String>>>,
}

impl std::fmt::Debug for AcpBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpBridge")
            .field("is_connected", &self.is_connected())
            .field("workspace_root", &self.workspace_root())
            .finish()
    }
}

impl PartialEq for AcpBridge {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.client, &other.client)
    }
}

impl Default for AcpBridge {
    fn default() -> Self {
        Self::new()
    }
}

fn emit_bus_event(event_tx: &AcpEventBus, event: AcpEvent) {
    let dropped = event_tx.send_tracked(event);
    if dropped > 0 {
        log::warn!(
            "acp_bridge event bus saturated: dropped {dropped} subscriber delivery(s) (total dropped: {})",
            event_tx.dropped_count()
        );
    }
}

impl AcpBridge {
    /// Construct a new detached ACP bridge.
    pub fn new() -> Self {
        Self {
            client: Arc::new(Mutex::new(None)),
            event_tx: AcpEventBus::default(),
            is_connected: Arc::new(AtomicBool::new(false)),
            state: Arc::new(std::sync::Mutex::new(ConnectionState::Disconnected)),
            workspace_root: Arc::new(std::sync::Mutex::new(None)),
            connection_generation: Arc::new(AtomicU64::new(0)),
            active_turns: Arc::new(std::sync::Mutex::new(HashSet::new())),
        }
    }

    /// Construct bridge with an explicit workspace directory root.
    pub fn with_workspace(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            client: Arc::new(Mutex::new(None)),
            event_tx: AcpEventBus::default(),
            is_connected: Arc::new(AtomicBool::new(false)),
            state: Arc::new(std::sync::Mutex::new(ConnectionState::Disconnected)),
            workspace_root: Arc::new(std::sync::Mutex::new(Some(workspace_root.into()))),
            connection_generation: Arc::new(AtomicU64::new(0)),
            active_turns: Arc::new(std::sync::Mutex::new(HashSet::new())),
        }
    }

    /// Current workspace root passed to `spawn_acp_server` on connect/reconnect.
    pub fn workspace_root(&self) -> Option<PathBuf> {
        self.workspace_root.lock().ok().and_then(|g| g.clone())
    }

    /// Update the workspace root used when spawning or reconnecting the ACP child.
    pub fn set_workspace_root(&self, workspace_root: Option<PathBuf>) {
        if let Ok(mut guard) = self.workspace_root.lock() {
            *guard = workspace_root;
        }
    }

    /// Subscribe to high-level UI events (tokens, tool cards, approvals).
    pub fn subscribe(&self) -> AcpEventReceiver {
        self.event_tx.subscribe()
    }

    /// Clone of the lossless event bus, for adapters that fan events into a
    /// multi-harness registry.
    pub fn events_bus(&self) -> AcpEventBus {
        self.event_tx.clone()
    }

    /// Record that `session_id` has an in-flight turn. Shared across windows.
    pub fn mark_turn_active(&self, session_id: &str) {
        if let Ok(mut turns) = self.active_turns.lock() {
            turns.insert(session_id.to_string());
        }
    }

    /// Clear the in-flight marker for `session_id`, returning whether it was
    /// set. Idempotent so late completions cannot corrupt another window.
    pub fn mark_turn_finished(&self, session_id: &str) -> bool {
        self.active_turns
            .lock()
            .map(|mut turns| turns.remove(session_id))
            .unwrap_or(false)
    }

    /// Number of in-flight turns across every window sharing this bridge.
    pub fn active_turn_count(&self) -> usize {
        self.active_turns
            .lock()
            .map(|turns| turns.len())
            .unwrap_or(0)
    }

    /// Snapshot of in-flight session ids across every window.
    pub fn active_turn_ids(&self) -> Vec<String> {
        self.active_turns
            .lock()
            .map(|turns| turns.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Drop every in-flight marker and return the sessions that were active.
    pub fn clear_active_turns(&self) -> Vec<String> {
        self.active_turns
            .lock()
            .map(|mut turns| turns.drain().collect())
            .unwrap_or_default()
    }

    /// Check whether the bridge is actively connected.
    pub fn is_connected(&self) -> bool {
        matches!(self.connection_state(), ConnectionState::Connected)
    }

    /// Current connection lifecycle state.
    pub fn connection_state(&self) -> ConnectionState {
        self.state
            .lock()
            .map(|guard| *guard)
            .unwrap_or(ConnectionState::Disconnected)
    }

    fn set_connection_state(&self, next: ConnectionState) {
        self.is_connected
            .store(next == ConnectionState::Connected, Ordering::SeqCst);
        if let Ok(mut guard) = self.state.lock() {
            *guard = next;
        }
    }

    /// Check an optional feature advertised by the connected runtime.
    pub async fn supports_feature(&self, feature: &str) -> bool {
        let client = self.client.lock().await.clone();
        match client {
            Some(client) => client.supports_feature(feature).await,
            None => false,
        }
    }

    /// Initialize bridge wrapping an existing initialized `AcpClient`.
    pub async fn from_client(client: AcpClient) -> Self {
        let bridge = Self::new();
        bridge.attach_client(client, "HEX Runtime", "unknown").await;
        bridge
    }

    /// Connect directly via generic async streams (e.g. duplex pipes in tests).
    pub async fn connect_streams<R, W>(&self, reader: R, writer: W) -> Result<(), AcpError>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let client = AcpClient::from_streams(reader, writer);
        let resp = client
            .initialize(Some(ClientInfo {
                name: "HEX Desktop Cockpit".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            }))
            .await?;

        let server_name = resp.server_info.name.clone();
        let server_version = resp.server_info.version.clone();

        self.attach_client(client, &server_name, &server_version)
            .await;
        Ok(())
    }

    /// Connect to local ACP Unix domain socket (e.g. `/tmp/hex-acp.sock`).
    pub async fn connect_socket(&self, socket_path: &Path) -> Result<(), AcpError> {
        #[cfg(unix)]
        {
            let stream = tokio::net::UnixStream::connect(socket_path).await?;
            let (reader, writer) = stream.into_split();
            self.connect_streams(reader, writer).await
        }
        #[cfg(not(unix))]
        {
            let _ = socket_path;
            Err(AcpError::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "Unix domain sockets are not available on this platform",
            )))
        }
    }

    /// Spawn the Python backend ACP server via stdio (`python -m harness_core.client.cli acp`).
    pub async fn connect_server(&self) -> Result<(), AcpError> {
        let workspace_root = self.workspace_root();
        let client = AcpClient::spawn_acp_server(workspace_root.as_deref()).await?;
        let resp = client
            .initialize(Some(ClientInfo {
                name: "HEX Desktop Cockpit".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            }))
            .await?;

        let server_name = resp.server_info.name.clone();
        let server_version = resp.server_info.version.clone();

        self.attach_client(client, &server_name, &server_version)
            .await;
        Ok(())
    }

    /// Automatically connect by spawning the trusted ACP child process over stdio.
    ///
    /// B34: auto-connect previously adopted a predictable `/tmp/hex-acp.sock`
    /// whenever it existed, without authenticating the peer. Any local process
    /// able to create that socket could impersonate the backend and receive
    /// prompts and approval decisions. Auto-connect now only spawns the child we
    /// control; `connect_socket` remains an explicit, deliberate caller choice.
    pub async fn connect_auto(&self) -> Result<(), AcpError> {
        self.connect_server().await
    }

    /// Attach active client and spawn notification subscriber task.
    async fn attach_client(&self, client: AcpClient, server_name: &str, server_version: &str) {
        let mut notif_rx = client.subscribe_lossless().await;
        let mut closed_rx = client.subscribe_closed();
        let event_tx = self.event_tx.clone();
        let is_connected = Arc::clone(&self.is_connected);
        let state = Arc::clone(&self.state);
        let client_slot = Arc::clone(&self.client);
        let generation_slot = Arc::clone(&self.connection_generation);

        // Bump and read the generation while holding the client lock, so a
        // close handler either runs fully before this attach or sees the new
        // generation and leaves the fresh client alone.
        let generation = {
            let mut lock = self.client.lock().await;
            let generation = generation_slot.fetch_add(1, Ordering::SeqCst) + 1;
            *lock = Some(client);
            is_connected.store(true, Ordering::SeqCst);
            if let Ok(mut guard) = state.lock() {
                *guard = ConnectionState::Connected;
            }
            generation
        };
        emit_bus_event(
            &event_tx,
            AcpEvent::Connected {
                kind: HarnessKind::Hex,
                server_name: server_name.to_string(),
                server_version: server_version.to_string(),
            },
        );

        // Demux JSON-RPC notifications into AcpEvent. The lossless ACP path
        // waits for capacity instead of discarding streamed deltas.
        let demux_tx = event_tx.clone();
        tokio::spawn(async move {
            while let Some(packet) = notif_rx.recv().await {
                Self::dispatch_notification(&packet.notification, &demux_tx);
            }
        });

        // Authoritative disconnect: fires once when the transport reader ends.
        let close_tx = event_tx.clone();
        let close_connected = Arc::clone(&is_connected);
        let close_state = Arc::clone(&state);
        let close_generation = Arc::clone(&generation_slot);
        tokio::spawn(async move {
            if closed_rx.recv().await.is_ok() {
                let mut lock = client_slot.lock().await;
                // A reconnect may have attached a newer client while this
                // close was in flight; never tear that connection down.
                if close_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                *lock = None;
                close_connected.store(false, Ordering::SeqCst);
                if let Ok(mut guard) = close_state.lock() {
                    *guard = ConnectionState::Disconnected;
                }
                drop(lock);
                emit_bus_event(
                    &close_tx,
                    AcpEvent::Disconnected {
                        kind: HarnessKind::Hex,
                        reason: "ACP connection closed".to_string(),
                    },
                );
            }
        });
    }

    /// Parse and dispatch incoming ACP JSON-RPC notification into typed AcpEvent.
    ///
    /// Speaks the canonical server wire contract (see
    /// `hex_protocol::models::SessionUpdateNotification`): text deltas, nested
    /// tool lifecycle payloads, `stream_end`, and terminal `status` updates all
    /// arrive as `session/update` notifications.
    pub fn dispatch_notification(notif: &JsonRpcNotification, event_tx: &AcpEventBus) {
        match notif.method.as_str() {
            "session/update" => {
                if let Some(ref params_val) = notif.params {
                    if let Ok(update) =
                        serde_json::from_value::<SessionUpdateNotification>(params_val.clone())
                    {
                        let turn_terminal = update.is_turn_terminal();
                        if update.update_type == "agent_thought" {
                            if let Some(delta) = update.delta.clone() {
                                if !delta.is_empty() {
                                    emit_bus_event(
                                        event_tx,
                                        AcpEvent::ThoughtChunk {
                                            session_id: update.session_id.clone(),
                                            text: delta,
                                        },
                                    );
                                }
                            }
                        } else if let Some(delta) = update.delta.clone() {
                            if !delta.is_empty() {
                                emit_bus_event(
                                    event_tx,
                                    AcpEvent::TokenChunk {
                                        session_id: update.session_id.clone(),
                                        text: delta,
                                    },
                                );
                            }
                        }

                        if let Some(mode) = update.mode {
                            emit_bus_event(
                                event_tx,
                                AcpEvent::ModeChanged {
                                    session_id: update.session_id.clone(),
                                    mode,
                                },
                            );
                        }

                        if let Some(title) = update.title.clone() {
                            let trimmed = title.trim();
                            if !trimmed.is_empty() {
                                emit_bus_event(
                                    event_tx,
                                    AcpEvent::SessionTitleUpdated {
                                        session_id: update.session_id.clone(),
                                        title: trimmed.to_string(),
                                    },
                                );
                            }
                        }

                        if let Some(todos) = update.todos {
                            emit_bus_event(
                                event_tx,
                                AcpEvent::TodosUpdated {
                                    session_id: update.session_id.clone(),
                                    todos,
                                },
                            );
                        }

                        if let Some(plan) = update.plan {
                            emit_bus_event(
                                event_tx,
                                AcpEvent::PlanArtifactReady {
                                    session_id: update.session_id.clone(),
                                    plan,
                                },
                            );
                        }

                        if update.update_type == "tool" {
                            if let Some(tool_val) = update.tool.clone() {
                                if let Ok(tool) = serde_json::from_value::<
                                    hex_protocol::models::ToolUpdate,
                                >(tool_val)
                                {
                                    match tool.event_type.as_str() {
                                        "start" => {
                                            emit_bus_event(
                                                event_tx,
                                                AcpEvent::ToolCall {
                                                    session_id: update.session_id.clone(),
                                                    call_id: tool.call_id,
                                                    tool_name: tool.tool_id,
                                                    arguments_json: tool.payload,
                                                },
                                            );
                                        }
                                        "complete" | "error" => {
                                            emit_bus_event(
                                                event_tx,
                                                AcpEvent::ToolResult {
                                                    session_id: update.session_id.clone(),
                                                    call_id: tool.call_id,
                                                    output_text: tool.payload,
                                                    is_error: tool.event_type == "error",
                                                    diff: tool.diff,
                                                },
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }

                        if turn_terminal {
                            if let Some(usage) = update.usage.clone() {
                                emit_bus_event(
                                    event_tx,
                                    AcpEvent::TurnUsage {
                                        session_id: update.session_id.clone(),
                                        input_tokens: usage.input_tokens,
                                        output_tokens: usage.output_tokens,
                                        model_id: usage.model_id,
                                        context_limit: usage.context_limit,
                                    },
                                );
                            }
                            emit_bus_event(
                                event_tx,
                                AcpEvent::TurnComplete {
                                    session_id: update.session_id,
                                },
                            );
                        }
                    }
                }
            }
            "session/clarifyRequest" => {
                if let Some(ref params_val) = notif.params {
                    if let Ok(request) =
                        serde_json::from_value::<ClarifyRequestNotification>(params_val.clone())
                    {
                        emit_bus_event(event_tx, AcpEvent::ClarificationRequested(request));
                    }
                }
            }
            "session/approvalRequest" | "approval/request" => {
                if let Some(ref params_val) = notif.params {
                    if let Ok(appr) =
                        serde_json::from_value::<ApprovalRequestNotification>(params_val.clone())
                    {
                        emit_bus_event(
                            event_tx,
                            AcpEvent::ApprovalRequest {
                                session_id: appr.session_id,
                                approval_id: appr.approval_id,
                                tool_name: appr.tool_name,
                                risk_level: if appr.risk_level.is_empty() {
                                    "R3".to_string()
                                } else {
                                    appr.risk_level
                                },
                                command: appr.parameters,
                                description: if appr.reason.is_empty() {
                                    None
                                } else {
                                    Some(appr.reason)
                                },
                            },
                        );
                    }
                }
            }
            "status" | "provider/status" => {
                if let Some(ref params) = notif.params {
                    let provider_name = params
                        .get("provider")
                        .and_then(|v| v.as_str())
                        .unwrap_or("HEX Agent")
                        .to_string();
                    let is_healthy = params
                        .get("isHealthy")
                        .or_else(|| params.get("connected"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let latency_ms = params.get("latencyMs").and_then(|v| v.as_u64());

                    emit_bus_event(
                        event_tx,
                        AcpEvent::StatusUpdate {
                            provider_name,
                            is_healthy,
                            latency_ms,
                        },
                    );
                }
            }
            "extensions/changed" => {
                if let Some(revision) = notif
                    .params
                    .as_ref()
                    .and_then(|params| params.get("revision"))
                    .and_then(|revision| revision.as_str())
                    .filter(|revision| !revision.is_empty())
                {
                    emit_bus_event(
                        event_tx,
                        AcpEvent::ExtensionsChanged {
                            revision: revision.to_string(),
                        },
                    );
                }
            }
            "cloud/event" => {
                if let Some(ref params_val) = notif.params {
                    if let Ok(event) = serde_json::from_value::<hex_protocol::models::CloudEvent>(
                        params_val.clone(),
                    ) {
                        if event.kind.starts_with("team/") {
                            if let Ok(team) = serde_json::from_value::<
                                hex_protocol::models::TeamEvent,
                            >(params_val.clone())
                            {
                                emit_bus_event(event_tx, AcpEvent::Team(team));
                            }
                        } else {
                            emit_bus_event(event_tx, AcpEvent::CloudAccount(event));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Create a new session in `harness_core`, returning the full response
    /// (session id, cwd, model, provider) so the UI can show real identity.
    pub async fn new_session_full(
        &self,
        cwd: Option<&str>,
        model: Option<&str>,
    ) -> Result<hex_protocol::models::SessionNewResponse, AcpError> {
        self.new_session_full_with_mode(cwd, model, None).await
    }

    pub async fn new_session_full_with_mode(
        &self,
        cwd: Option<&str>,
        model: Option<&str>,
        mode: Option<SessionMode>,
    ) -> Result<hex_protocol::models::SessionNewResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_new_with_mode(cwd, model, mode).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Create a new session in `harness_core`.
    pub async fn new_session(
        &self,
        cwd: Option<&str>,
        model: Option<&str>,
    ) -> Result<String, AcpError> {
        Ok(self.new_session_full(cwd, model).await?.session_id)
    }

    /// Load a durable session with its paged history (B28 recovery, resume).
    pub async fn load_session_paged(
        &self,
        session_id: &str,
    ) -> Result<hex_protocol::models::PagedSessionLoad, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_load_paged(session_id).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// List durable backend sessions, including inactive on-disk ones.
    pub async fn list_sessions(
        &self,
    ) -> Result<Vec<hex_protocol::models::SessionListItem>, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_list().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// List registered HEX projects (`~/.hex/projects.json`) from the runtime.
    pub async fn project_list(
        &self,
    ) -> Result<hex_protocol::models::ProjectListResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.project_list().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Register a directory as a HEX project and optionally switch to it.
    pub async fn project_add(
        &self,
        path: &str,
        name: Option<&str>,
        switch: bool,
    ) -> Result<hex_protocol::models::ProjectMutationResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            let resp = client.project_add(path, name, switch).await?;
            if switch {
                self.set_workspace_root(Some(PathBuf::from(&resp.active_workspace)));
            }
            Ok(resp)
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Switch the ACP server's active workspace to another registered project.
    pub async fn project_switch(
        &self,
        path_or_id: &str,
    ) -> Result<hex_protocol::models::ProjectMutationResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            let resp = client.project_switch(path_or_id).await?;
            self.set_workspace_root(Some(PathBuf::from(&resp.active_workspace)));
            Ok(resp)
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Remove a project from `~/.hex/projects.json` without touching files on disk.
    pub async fn project_remove(
        &self,
        path_or_id: &str,
    ) -> Result<hex_protocol::models::ProjectRemoveResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.project_remove(path_or_id).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Rename a session on the runtime (persists the operator-facing title).
    pub async fn rename_session(
        &self,
        session_id: &str,
        title: &str,
    ) -> Result<hex_protocol::models::SessionRenameResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_rename(session_id, title).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Delete a session: in-memory state, transcript rows, and metadata file.
    pub async fn delete_session(
        &self,
        session_id: &str,
    ) -> Result<hex_protocol::models::SessionDeleteResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_delete(session_id).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Archive or unarchive a session.
    pub async fn archive_session(
        &self,
        session_id: &str,
        archived: bool,
    ) -> Result<hex_protocol::models::SessionFlagResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_archive(session_id, archived).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Pin or unpin a session.
    pub async fn pin_session(
        &self,
        session_id: &str,
        pinned: bool,
    ) -> Result<hex_protocol::models::SessionFlagResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_pin(session_id, pinned).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn extensions_list(
        &self,
    ) -> Result<hex_protocol::models::ExtensionsListResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_list().await
    }

    pub async fn skills_list(
        &self,
        params: hex_protocol::models::SkillsListParams,
    ) -> Result<hex_protocol::models::SkillsListResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.skills_list(params).await
    }

    pub async fn session_subagents(
        &self,
        session_id: &str,
    ) -> Result<Vec<hex_protocol::models::SubagentInfo>, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.session_subagents(session_id).await
    }

    pub async fn extensions_get(
        &self,
        extension_id: &str,
    ) -> Result<hex_protocol::models::ExtensionDetailResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_get(extension_id).await
    }

    pub async fn extensions_set_enabled(
        &self,
        params: hex_protocol::models::ExtensionSetEnabledParams,
    ) -> Result<hex_protocol::models::ExtensionMutationResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_set_enabled(params).await
    }

    pub async fn extensions_install(
        &self,
        params: hex_protocol::models::ExtensionInstallParams,
    ) -> Result<hex_protocol::models::ExtensionMutationResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_install(params).await
    }

    pub async fn extensions_uninstall(
        &self,
        extension_id: &str,
        expected_revision: Option<&str>,
    ) -> Result<hex_protocol::models::ExtensionUninstallResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client
            .extensions_uninstall(extension_id, expected_revision)
            .await
    }

    pub async fn extensions_health(
        &self,
        extension_id: &str,
    ) -> Result<hex_protocol::models::ExtensionHealthResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_health(extension_id).await
    }

    pub async fn extensions_credential_set(
        &self,
        params: hex_protocol::models::ExtensionCredentialSetParams,
    ) -> Result<hex_protocol::models::ExtensionCredentialSetResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_credential_set(params).await
    }

    pub async fn extensions_credential_delete(
        &self,
        params: hex_protocol::models::ExtensionCredentialDeleteParams,
    ) -> Result<hex_protocol::models::ExtensionCredentialDeleteResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_credential_delete(params).await
    }

    pub async fn extensions_search(
        &self,
        params: hex_protocol::models::ExtensionSearchParams,
    ) -> Result<hex_protocol::models::ExtensionSearchResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_search(params).await
    }

    pub async fn extensions_update(
        &self,
        extension_id: &str,
        expected_revision: Option<&str>,
    ) -> Result<hex_protocol::models::ExtensionMutationResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client
            .extensions_update(extension_id, expected_revision)
            .await
    }

    pub async fn extensions_updates_check(
        &self,
    ) -> Result<hex_protocol::models::ExtensionUpdatesResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_updates_check().await
    }

    pub async fn extensions_sources_list(
        &self,
    ) -> Result<hex_protocol::models::ExtensionSourcesResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_sources_list().await
    }

    pub async fn extensions_sources_add(
        &self,
        params: hex_protocol::models::ExtensionSourceAddParams,
    ) -> Result<hex_protocol::models::ExtensionSourcesResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_sources_add(params).await
    }

    pub async fn extensions_sources_remove(
        &self,
        source_id: &str,
    ) -> Result<hex_protocol::models::ExtensionSourcesResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_sources_remove(source_id).await
    }

    pub async fn extensions_lock_write(
        &self,
        expected_revision: Option<&str>,
    ) -> Result<hex_protocol::models::ExtensionLockWriteResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_lock_write(expected_revision).await
    }

    pub async fn extensions_lock_read(
        &self,
    ) -> Result<hex_protocol::models::ExtensionLockDocument, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_lock_read().await
    }

    pub async fn extensions_lock_sync(
        &self,
        expected_revision: Option<&str>,
    ) -> Result<hex_protocol::models::ExtensionLockSyncResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.extensions_lock_sync(expected_revision).await
    }

    pub async fn extension_skills_list(
        &self,
        params: hex_protocol::models::SkillsListParams,
    ) -> Result<hex_protocol::models::SkillsListResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.skills_list(params).await
    }

    pub async fn mcp_servers_list(
        &self,
    ) -> Result<hex_protocol::models::McpServersResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.mcp_servers_list().await
    }

    pub async fn mcp_server_save(
        &self,
        params: hex_protocol::models::McpServerSaveParams,
    ) -> Result<hex_protocol::models::McpServersResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.mcp_server_save(params).await
    }

    pub async fn mcp_server_remove(
        &self,
        id: &str,
    ) -> Result<hex_protocol::models::McpServersResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.mcp_server_remove(id).await
    }

    pub async fn cloud_tasks_list(
        &self,
    ) -> Result<hex_protocol::models::CloudTasksResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.cloud_tasks_list().await
    }

    pub async fn cloud_task_submit(
        &self,
        params: hex_protocol::models::CloudTaskSubmitParams,
    ) -> Result<hex_protocol::models::CloudTaskResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.cloud_task_submit(params).await
    }

    pub async fn cloud_task_cancel(
        &self,
        task_id: &str,
    ) -> Result<hex_protocol::models::CloudTaskResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.cloud_task_cancel(task_id).await
    }

    pub async fn get_config(&self) -> Result<hex_protocol::models::ConfigGetResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.config_get().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn set_config(
        &self,
        updates: serde_json::Value,
        expected_revision: Option<String>,
    ) -> Result<hex_protocol::models::ConfigSetResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client
                .config_set(updates, expected_revision.as_deref())
                .await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn providers_list(
        &self,
    ) -> Result<hex_protocol::models::ProvidersListResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.providers_list().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn set_provider_credential(
        &self,
        provider: &str,
        credential: &str,
    ) -> Result<hex_protocol::models::ProviderCredentialMutationResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.set_provider_credential(provider, credential).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn set_provider_endpoint(
        &self,
        provider: &str,
        base_url: &str,
    ) -> Result<hex_protocol::models::ProviderEndpointMutationResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.set_provider_endpoint(provider, base_url).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn delete_provider_credential(
        &self,
        provider: &str,
    ) -> Result<hex_protocol::models::ProviderCredentialMutationResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.delete_provider_credential(provider).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Fetch the live model catalog from the backend's configured providers (B32).
    pub async fn list_models(
        &self,
        session_id: &str,
    ) -> Result<hex_protocol::models::ModelCatalog, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_models(session_id).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Fetch the live tool registry exposed by the runtime.
    pub async fn tools_list(&self) -> Result<Vec<hex_protocol::models::ToolDefinition>, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.tools_list().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Invoke a runtime gateway tool (`tools/call`).
    pub async fn tools_call(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<hex_protocol::models::ToolCallResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.tools_call(name, arguments).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Read the live tool registry and effective approval policy.
    pub async fn tools_policy_get(
        &self,
    ) -> Result<hex_protocol::models::ToolsPolicyResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.tools_policy_get().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Apply one tool policy update using the current settings revision.
    pub async fn tools_policy_set(
        &self,
        tool: &str,
        mode: &str,
        expected_revision: &str,
    ) -> Result<hex_protocol::models::ToolPolicyMutationResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.tools_policy_set(tool, mode, expected_revision).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// List registered skills through an existing ACP session.
    pub async fn list_skills(
        &self,
        session_id: &str,
    ) -> Result<hex_protocol::models::SessionCommandResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_command(session_id, "/skills", None).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Enable or disable a registered skill through the runtime `/skill` command.
    pub async fn toggle_skill(
        &self,
        session_id: &str,
        name: &str,
        enable: bool,
    ) -> Result<hex_protocol::models::SessionCommandResponse, AcpError> {
        let args = format!("{} {}", if enable { "enable" } else { "disable" }, name);
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client
                .session_command(session_id, "/skill", Some(args.as_str()))
                .await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Read-only dry-run retention sweep (`maintenance/gcPreview`).
    pub async fn gc_preview(&self) -> Result<hex_protocol::models::GcPreviewResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.gc_preview().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Execute HEX retention garbage collection (`maintenance/gcRun`).
    pub async fn gc_run(
        &self,
        full_vacuum: bool,
    ) -> Result<hex_protocol::models::GcPreviewResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.gc_run(full_vacuum).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Inspect `.hex/data` storage footprint and project build caches (`maintenance/storageBreakdown`).
    pub async fn storage_breakdown(
        &self,
    ) -> Result<hex_protocol::models::StorageBreakdownResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.storage_breakdown().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Preview or safely remove derived build caches (`maintenance/cleanArtifacts`).
    pub async fn clean_artifacts(
        &self,
        params: hex_protocol::models::CleanArtifactsParams,
    ) -> Result<hex_protocol::models::CleanArtifactsResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.clean_artifacts(params).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Apply a model selection to the session via the backend `/model` command.
    /// Success carries the confirmed canonical model/provider identity.
    pub async fn set_session_model(
        &self,
        session_id: &str,
        model_id: &str,
    ) -> Result<hex_protocol::models::SessionCommandResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client
                .session_command(session_id, "model", Some(model_id))
                .await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Apply a live-session execution mode through the ACP `/mode` command.
    pub async fn set_session_mode(
        &self,
        session_id: &str,
        mode: SessionMode,
    ) -> Result<SessionCommandResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_set_mode(session_id, mode).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Resolve or skip a blocking runtime clarification request.
    pub async fn send_clarify_response(
        &self,
        params: ClarifyResponseParams,
    ) -> Result<ClarifyResponseResult, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_clarify_response(params).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Start a project-scoped Teams runtime on the local agent.
    pub async fn team_start(
        &self,
        team_id: &str,
        project_session_id: &str,
    ) -> Result<hex_protocol::models::TeamRuntimeStatus, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_start(team_id, project_session_id).await
    }

    /// Read live runtime status for a project-scoped Teams session.
    pub async fn team_status(
        &self,
        project_session_id: &str,
    ) -> Result<hex_protocol::models::TeamRuntimeStatus, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        let value = client.team_status(Some(project_session_id)).await?;
        serde_json::from_value(value).map_err(Into::into)
    }

    /// Stop a Teams runtime while preserving its durable outbox and history.
    pub async fn team_stop(&self, project_session_id: &str) -> Result<(), AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_stop(Some(project_session_id)).await?;
        Ok(())
    }

    /// Connect an eligible enrolled peer through authenticated E2EE transport.
    pub async fn team_connect(
        &self,
        project_session_id: &str,
        device_record_id: &str,
        transport: &str,
    ) -> Result<(), AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client
            .team_connect(project_session_id, device_record_id, transport)
            .await?;
        Ok(())
    }

    /// Transfer Coordinator authority through a verified backend lease.
    pub async fn team_handoff(
        &self,
        params: hex_protocol::models::TeamHandoffParams,
    ) -> Result<hex_protocol::models::TeamRuntimeStatus, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_handoff(params).await
    }

    /// Read pending Team approvals without exposing tool arguments.
    pub async fn team_approval_status(
        &self,
        project_session_id: &str,
    ) -> Result<hex_protocol::models::TeamApprovalStatus, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_approval_status(project_session_id).await
    }

    /// Sign and deliver a one-time Team approval decision.
    pub async fn team_approval_respond(
        &self,
        params: hex_protocol::models::TeamApprovalRespondParams,
    ) -> Result<hex_protocol::models::TeamApprovalResponse, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_approval_respond(params).await
    }

    /// Disconnect a peer without stopping the durable team session.
    pub async fn team_disconnect(
        &self,
        project_session_id: &str,
        device_record_id: &str,
    ) -> Result<(), AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client
            .team_disconnect(project_session_id, device_record_id)
            .await?;
        Ok(())
    }

    /// Flush durable team turns through authenticated peer delivery.
    pub async fn team_flush(&self, project_session_id: &str) -> Result<(), AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_flush(project_session_id).await?;
        Ok(())
    }

    /// Read signed fast-lane state for one explicitly selected session.
    pub async fn team_activity_status(
        &self,
        project_session_id: &str,
        limit: u32,
    ) -> Result<TeamActivityStatus, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_activity_status(project_session_id, limit).await
    }

    /// Claim a soft file/symbol scope for a local task.
    pub async fn team_scope_claim(
        &self,
        project_session_id: &str,
        params: TeamScopeClaimParams,
    ) -> Result<TeamActivityMutation, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_scope_claim(project_session_id, params).await
    }

    /// Release an owned soft scope.
    pub async fn team_scope_release(
        &self,
        project_session_id: &str,
        params: TeamScopeReleaseParams,
    ) -> Result<TeamActivityMutation, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_scope_release(project_session_id, params).await
    }

    /// Extend an active soft scope without changing its identity.
    pub async fn team_scope_renew(
        &self,
        project_session_id: &str,
        params: TeamScopeRenewParams,
    ) -> Result<TeamActivityMutation, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_scope_renew(project_session_id, params).await
    }

    /// Publish a redacted architectural note to the shared blackboard.
    pub async fn team_blackboard_note(
        &self,
        project_session_id: &str,
        params: TeamBlackboardNoteParams,
    ) -> Result<TeamActivityMutation, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client
            .team_blackboard_note(project_session_id, params)
            .await
    }

    /// Publish a public interface contract change.
    pub async fn team_contract_change(
        &self,
        project_session_id: &str,
        params: TeamContractChangeParams,
    ) -> Result<TeamActivityMutation, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client
            .team_contract_change(project_session_id, params)
            .await
    }

    /// Ask an enrolled peer a bounded one-hop question and cache its answer.
    pub async fn team_peer_query(
        &self,
        project_session_id: &str,
        params: TeamPeerQueryParams,
    ) -> Result<TeamPeerQueryResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_peer_query(project_session_id, params).await
    }

    /// Publish a signed shared task-queue offer for the team.
    pub async fn team_task_offer(
        &self,
        project_session_id: &str,
        params: TeamTaskOfferParams,
    ) -> Result<TeamActivityMutation, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_task_offer(project_session_id, params).await
    }

    /// Claim a shared task offer; omitting the task id claims a non-overlapping open offer.
    pub async fn team_task_claim(
        &self,
        project_session_id: &str,
        params: TeamTaskClaimParams,
    ) -> Result<TeamTaskClaimResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_task_claim(project_session_id, params).await
    }

    /// List open shared task-queue offers.
    pub async fn team_task_list(
        &self,
        project_session_id: &str,
        limit: u32,
    ) -> Result<TeamTaskList, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_task_list(project_session_id, limit).await
    }

    /// Check the workspace for `jj` conflicts that need team reconciliation.
    pub async fn team_conflict_report(
        &self,
        project_session_id: &str,
    ) -> Result<TeamConflictReport, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.team_conflict_report(project_session_id).await
    }

    /// List provider keys stored in the OS keychain vault (`cloud/vault/status`).
    pub async fn vault_status(&self) -> Result<VaultStatus, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.vault_status().await
    }

    /// Push vaulted provider keys to an enrolled peer over the E2EE session.
    pub async fn vault_push(
        &self,
        params: VaultTransferParams,
    ) -> Result<VaultTransferResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.vault_push(params).await
    }

    /// Pull vaulted provider keys from an enrolled peer over the E2EE session.
    pub async fn vault_pull(
        &self,
        params: VaultTransferParams,
    ) -> Result<VaultTransferResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.vault_pull(params).await
    }

    /// Copy one vaulted provider key into the local credentials store.
    pub async fn vault_activate(&self, provider: &str) -> Result<VaultActivateResult, AcpError> {
        let client = self
            .client
            .lock()
            .await
            .clone()
            .ok_or(AcpError::ConnectionClosed)?;
        client.vault_activate(provider).await
    }

    /// Fetch local cloud account/device status (`cloud/auth/status`).
    pub async fn cloud_auth_status(
        &self,
    ) -> Result<hex_protocol::models::CloudAuthStatus, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_auth_status().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Register a new cloud account (`cloud/auth/register`).
    pub async fn cloud_auth_register(
        &self,
        email: &str,
        password: &str,
    ) -> Result<serde_json::Value, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_auth_register(email, password).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Sign in and enroll or reuse this device (`cloud/auth/login`).
    pub async fn cloud_auth_login(
        &self,
        email: &str,
        password: &str,
    ) -> Result<hex_protocol::models::CloudAuthStatus, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_auth_login(email, password).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Sign out on this device (`cloud/auth/logout`).
    pub async fn cloud_auth_logout(
        &self,
    ) -> Result<hex_protocol::models::CloudAuthStatus, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_auth_logout().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// List enrolled devices (`cloud/devices/list`).
    pub async fn cloud_devices_list(
        &self,
        include_revoked: bool,
    ) -> Result<Vec<hex_protocol::models::CloudDevice>, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_devices_list(include_revoked).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Revoke an enrolled device (`cloud/devices/revoke`).
    pub async fn cloud_devices_revoke(
        &self,
        device_record_id: &str,
    ) -> Result<hex_protocol::models::CloudRevokeResult, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_devices_revoke(device_record_id).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Check hex-backend for signed component updates (`cloud/update/check`).
    pub async fn cloud_update_check(
        &self,
    ) -> Result<hex_protocol::models::CloudUpdatePlan, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_update_check().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Check for updates with an explicit installed set, channel, and platform.
    pub async fn cloud_update_check_with(
        &self,
        params: hex_protocol::models::CloudUpdateCheckParams,
    ) -> Result<hex_protocol::models::CloudUpdatePlan, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_update_check_with(params).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Read whether telemetry is enabled for this signed-in client.
    pub async fn cloud_telemetry_status(
        &self,
    ) -> Result<hex_protocol::models::CloudTelemetryStatus, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_telemetry_status().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Record one anonymous operational telemetry event.
    pub async fn cloud_telemetry_record(
        &self,
        event: hex_protocol::models::CloudTelemetryEvent,
    ) -> Result<hex_protocol::models::CloudTelemetryReceipt, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_telemetry_record(event).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Fetch the verified remote-config bundle (`cloud/config/evaluate`).
    pub async fn cloud_config_evaluate(
        &self,
    ) -> Result<hex_protocol::models::CloudFlags, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.cloud_config_evaluate().await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Fetch one validated history page for a turn field ("prompt"/"response").
    pub async fn history_content_page(
        &self,
        session_id: &str,
        turn_index: usize,
        field: &str,
        offset: usize,
    ) -> Result<hex_protocol::models::ToolResultPage, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client
                .session_history_content(session_id, turn_index, field, offset)
                .await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Send a user prompt to the active session and return the authoritative
    /// final result (status, content, taskId) once the turn completes.
    pub async fn send_prompt(
        &self,
        session_id: &str,
        prompt: &str,
    ) -> Result<hex_protocol::models::SessionPromptResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_prompt(session_id, prompt).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    pub async fn send_prompt_params(
        &self,
        params: SessionPromptParams,
    ) -> Result<hex_protocol::models::SessionPromptResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_prompt_params(params).await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Send a prompt with operator-attached local file paths; the runtime
    /// reads each one (size-bounded) and includes it in the turn.
    pub async fn send_prompt_with_attachments(
        &self,
        session_id: &str,
        prompt: &str,
        attachments: &[String],
    ) -> Result<hex_protocol::models::SessionPromptResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client
                .session_prompt_with_attachments(session_id, prompt, attachments)
                .await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Cancel active generation on a session.
    pub async fn cancel_session(&self, session_id: &str) -> Result<(), AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            client.session_cancel(session_id).await?;
            Ok(())
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Send operator approval decision back to `harness_core`.
    ///
    /// B27/B30: decisions use the server's canonical vocabulary and the lease
    /// TTL travels as a validated field, never as reason text. A scoped lease
    /// only accompanies `Session`; once-off approvals never widen authority.
    pub async fn send_approval_decision(
        &self,
        approval_id: &str,
        choice: ToolApprovalChoice,
        lease_ttl_seconds: Option<u64>,
    ) -> Result<ApprovalDecisionResponse, AcpError> {
        let client_opt = self.client.lock().await.clone();
        if let Some(client) = client_opt {
            let decision_str = match choice {
                ToolApprovalChoice::Once => "approve",
                ToolApprovalChoice::Session => "approve_scope",
                ToolApprovalChoice::Deny => "deny",
            };
            let ttl = match choice {
                ToolApprovalChoice::Session => lease_ttl_seconds,
                _ => None,
            };
            client
                .session_approval_decision_with_ttl(approval_id, decision_str, None, ttl)
                .await
        } else {
            Err(AcpError::ConnectionClosed)
        }
    }

    /// Assemble the authoritative final answer for a completed turn.
    ///
    /// B31: when the server truncated the inline response it advertises
    /// `turnIndex`/`responseChars`; the full text is fetched page by page and
    /// validated so a lagged stream can never be presented as the final answer.
    pub async fn fetch_canonical_final(
        &self,
        session_id: &str,
        response: &hex_protocol::models::SessionPromptResponse,
    ) -> Result<String, AcpError> {
        let client_opt = self.client.lock().await.clone();
        let Some(client) = client_opt else {
            return Err(AcpError::ConnectionClosed);
        };
        match (response.turn_index, response.response_chars) {
            (Some(turn), Some(total)) => {
                let mut text = String::new();
                let mut offset = 0usize;
                loop {
                    let page = client
                        .session_history_content(session_id, turn, "response", offset)
                        .await?;
                    let end = offset
                        .checked_add(page.content.chars().count())
                        .ok_or_else(|| {
                            AcpError::InvalidResponse("response page overflow".into())
                        })?;
                    if page.total_chars != total
                        || end > total
                        || (end < total && end == offset)
                        || page.next_offset != (end < total).then_some(end)
                    {
                        return Err(AcpError::InvalidResponse(
                            "invalid canonical response page".into(),
                        ));
                    }
                    text.push_str(&page.content);
                    if end == total {
                        return Ok(text);
                    }
                    offset = end;
                }
            }
            (None, None) => Ok(response.text_content()),
            _ => Err(AcpError::InvalidResponse(
                "incomplete final-response paging metadata".into(),
            )),
        }
    }

    /// Exponential-backoff reconnect loop that stops after `max_attempts`
    /// failed connection attempts and returns the last error.
    pub async fn reconnect_with_attempts(
        &self,
        max_delay: Duration,
        max_attempts: usize,
    ) -> Result<(), AcpError> {
        let mut delay = Duration::from_millis(500);
        let attempts = max_attempts.max(1);
        let mut last_error = None;
        self.set_connection_state(ConnectionState::Reconnecting);
        for _attempt in 0..attempts {
            if self.is_connected() {
                self.set_connection_state(ConnectionState::Connected);
                return Ok(());
            }
            tokio::time::sleep(delay).await;
            // Another path may have reconnected while we slept; never clobber it.
            if self.is_connected() {
                self.set_connection_state(ConnectionState::Connected);
                return Ok(());
            }
            match self.connect_auto().await {
                Ok(()) => return Ok(()),
                Err(error) => last_error = Some(error),
            }
            delay = (delay * 2).min(max_delay);
        }
        if !self.is_connected() {
            self.set_connection_state(ConnectionState::Disconnected);
        }
        Err(last_error.unwrap_or(AcpError::ConnectionClosed))
    }

    /// Retry connecting with exponential backoff until the transport is up.
    ///
    /// B28: the caller supervises this loop and re-arms it on every later
    /// disconnect; session recovery happens after it returns.
    pub async fn reconnect_with_backoff(&self, max_delay: Duration) {
        let mut delay = Duration::from_millis(500);
        self.set_connection_state(ConnectionState::Reconnecting);
        while !self.is_connected() {
            tokio::time::sleep(delay).await;
            // Another path may have reconnected while we slept; never clobber it.
            if self.is_connected() {
                self.set_connection_state(ConnectionState::Connected);
                return;
            }
            if self.connect_auto().await.is_ok() {
                return;
            }
            delay = (delay * 2).min(max_delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn connected_flag_tracks_connection_state_transitions() {
        let bridge = AcpBridge::new();
        assert!(!bridge.is_connected());
        bridge.set_connection_state(ConnectionState::Connected);
        assert!(bridge.is_connected());
        bridge.set_connection_state(ConnectionState::Reconnecting);
        assert!(!bridge.is_connected());
        bridge.set_connection_state(ConnectionState::Disconnected);
        assert!(!bridge.is_connected());
    }

    #[tokio::test]
    async fn test_acp_bridge_handshake_and_session() {
        let (client_read, mut server_write) = tokio::io::duplex(4096);
        let (server_read, client_write) = tokio::io::duplex(4096);

        let bridge = AcpBridge::new();
        let mut events = bridge.subscribe();

        // Spawn mock ACP server
        tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                let method = req.get("method").and_then(|v| v.as_str()).unwrap();
                let id = req.get("id").cloned();

                match method {
                    "initialize" => {
                        assert_eq!(req["params"]["hexContractVersion"], 1);
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": "2024-11-05",
                                "protocolDialect": "hex-private-acp/1",
                                "hexContractVersion": 1,
                                "capabilities": {
                                    "session": {
                                        "streaming": true,
                                        "cancel": true,
                                        "history": true
                                    },
                                    "tools": {
                                        "listChanged": false
                                    },
                                    "features": ["settings.read", "settings.write"]
                                },
                                "serverInfo": {
                                    "name": "harness_core_mock",
                                    "version": "1.0.0"
                                }
                            }
                        });
                        server_write
                            .write_all((serde_json::to_string(&resp).unwrap() + "\n").as_bytes())
                            .await
                            .unwrap();
                    }
                    "session/new" => {
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "sessionId": "ses_mock_123",
                                "cwd": "/workspace",
                                "model": "claude-3-7-sonnet"
                            }
                        });
                        server_write
                            .write_all((serde_json::to_string(&resp).unwrap() + "\n").as_bytes())
                            .await
                            .unwrap();
                    }
                    "session/approvalDecision" => {
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "approvalId": "appr_123",
                                "status": "acknowledged",
                                "decision": "approve"
                            }
                        });
                        server_write
                            .write_all((serde_json::to_string(&resp).unwrap() + "\n").as_bytes())
                            .await
                            .unwrap();
                    }
                    _ => {}
                }
            }
        });

        // Connect streams
        bridge
            .connect_streams(client_read, client_write)
            .await
            .expect("connect failed");
        assert!(bridge.is_connected());
        assert!(bridge.supports_feature("settings.read").await);
        assert!(bridge.supports_feature("settings.write").await);
        assert!(!bridge.supports_feature("settings.schema").await);

        // Verify connected event received
        let evt = events.recv().await.unwrap();
        assert_eq!(
            evt,
            AcpEvent::Connected {
                kind: HarnessKind::Hex,
                server_name: "harness_core_mock".to_string(),
                server_version: "1.0.0".to_string(),
            }
        );

        // Verify new_session
        let session_id = bridge.new_session(None, None).await.unwrap();
        assert_eq!(session_id, "ses_mock_123");

        // Verify approval decision
        let appr_resp = bridge
            .send_approval_decision("appr_123", ToolApprovalChoice::Once, None)
            .await
            .unwrap();
        assert_eq!(appr_resp.approval_id, "appr_123");
        assert_eq!(appr_resp.decision, "approve");
    }

    #[tokio::test]
    async fn lossless_bridge_preserves_large_stream_bursts() {
        let (client_read, mut server_write) = tokio::io::duplex(64 * 1024);
        let (server_read, client_write) = tokio::io::duplex(64 * 1024);
        let bridge = AcpBridge::new();
        let mut events = bridge.subscribe();

        tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                let method = req["method"].as_str().unwrap();
                let id = req.get("id").cloned();
                let response = match method {
                    "initialize" => serde_json::json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "capabilities": {
                                "session": {"streaming": true, "cancel": true, "history": true},
                                "tools": {"listChanged": false}
                            },
                            "serverInfo": {"name": "burst_mock", "version": "1"}
                        }
                    }),
                    "session/list" => {
                        for index in 0..600 {
                            let update = serde_json::json!({
                                "jsonrpc": "2.0", "method": "session/update",
                                "params": {
                                    "sessionId": "ses_burst",
                                    "updateType": "agent_response",
                                    "delta": format!("{index},")
                                }
                            });
                            server_write
                                .write_all(
                                    (serde_json::to_string(&update).unwrap() + "\n").as_bytes(),
                                )
                                .await
                                .unwrap();
                        }
                        let terminal = serde_json::json!({
                            "jsonrpc": "2.0", "method": "session/update",
                            "params": {
                                "sessionId": "ses_burst",
                                "updateType": "stream_end",
                                "status": "Ready"
                            }
                        });
                        server_write
                            .write_all(
                                (serde_json::to_string(&terminal).unwrap() + "\n").as_bytes(),
                            )
                            .await
                            .unwrap();
                        serde_json::json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": {"sessions": []}
                        })
                    }
                    _ => continue,
                };
                server_write
                    .write_all((serde_json::to_string(&response).unwrap() + "\n").as_bytes())
                    .await
                    .unwrap();
            }
        });

        bridge
            .connect_streams(client_read, client_write)
            .await
            .unwrap();
        assert!(matches!(
            events.recv().await,
            Some(AcpEvent::Connected { .. })
        ));
        bridge.list_sessions().await.unwrap();

        let mut expected = String::new();
        for index in 0..600 {
            let chunk = format!("{index},");
            expected.push_str(&chunk);
            let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                event,
                AcpEvent::TokenChunk {
                    session_id: "ses_burst".to_string(),
                    text: chunk,
                }
            );
        }
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap(),
            AcpEvent::TurnComplete {
                session_id: "ses_burst".to_string()
            }
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), events.recv())
                .await
                .is_err()
        );
        assert_eq!(expected.chars().filter(|ch| *ch == ',').count(), 600);
    }

    #[test]
    fn test_dispatch_notification_to_events() {
        let tx = AcpEventBus::default();
        let mut rx = tx.subscribe();

        // 1. Token chunk (canonical server shape: updateType=agent_response)
        let notif = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: "session/update".to_string(),
            params: Some(serde_json::json!({
                "sessionId": "ses_1",
                "updateType": "agent_response",
                "delta": "Hello from ACP"
            })),
        };
        AcpBridge::dispatch_notification(&notif, &tx);
        let evt = rx.try_recv().unwrap();
        assert_eq!(
            evt,
            AcpEvent::TokenChunk {
                session_id: "ses_1".to_string(),
                text: "Hello from ACP".to_string(),
            }
        );

        // 2. Approval Request
        let notif_appr = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: "session/approvalRequest".to_string(),
            params: Some(serde_json::json!({
                "sessionId": "ses_1",
                "approvalId": "appr_99",
                "toolName": "bash",
                "riskLevel": "R4",
                "parameters": "rm -rf build/",
                "reason": "Deleting build artifacts"
            })),
        };
        AcpBridge::dispatch_notification(&notif_appr, &tx);
        let evt_appr = rx.try_recv().unwrap();
        assert_eq!(
            evt_appr,
            AcpEvent::ApprovalRequest {
                session_id: "ses_1".to_string(),
                approval_id: "appr_99".to_string(),
                tool_name: "bash".to_string(),
                risk_level: "R4".to_string(),
                command: "rm -rf build/".to_string(),
                description: Some("Deleting build artifacts".to_string()),
            }
        );
    }

    #[test]
    fn test_dispatch_thought_and_diff_routing() {
        let tx = AcpEventBus::default();
        let mut rx = tx.subscribe();

        // agent_thought routes to ThoughtChunk, never TokenChunk.
        let notif = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: "session/update".to_string(),
            params: Some(serde_json::json!({
                "sessionId": "ses_9",
                "updateType": "agent_thought",
                "delta": "considering the diff shape"
            })),
        };
        AcpBridge::dispatch_notification(&notif, &tx);
        let evt = rx.try_recv().unwrap();
        assert_eq!(
            evt,
            AcpEvent::ThoughtChunk {
                session_id: "ses_9".to_string(),
                text: "considering the diff shape".to_string(),
            }
        );
        assert!(
            rx.try_recv().is_err(),
            "thought must not double-route as TokenChunk"
        );

        let mode_notif = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: "session/update".to_string(),
            params: Some(serde_json::json!({
                "sessionId": "ses_9",
                "updateType": "mode",
                "mode": "plan"
            })),
        };
        AcpBridge::dispatch_notification(&mode_notif, &tx);
        assert_eq!(
            rx.try_recv().unwrap(),
            AcpEvent::ModeChanged {
                session_id: "ses_9".to_string(),
                mode: hex_protocol::models::SessionMode::Plan,
            }
        );

        // tool complete with a diff carries it through to ToolResult.
        let notif_tool = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: "session/update".to_string(),
            params: Some(serde_json::json!({
                "sessionId": "ses_9",
                "updateType": "tool",
                "tool": {
                    "eventType": "complete",
                    "toolId": "write_file",
                    "callId": "call_7",
                    "durationMs": 12,
                    "payload": "wrote notes.txt",
                    "diff": "--- a/notes.txt\n+++ b/notes.txt\n@@ -1 +1 @@\n-old\n+new"
                }
            })),
        };
        AcpBridge::dispatch_notification(&notif_tool, &tx);
        let evt_tool = rx.try_recv().unwrap();
        match evt_tool {
            AcpEvent::ToolResult { call_id, diff, .. } => {
                assert_eq!(call_id, "call_7");
                assert_eq!(
                    diff.as_deref(),
                    Some("--- a/notes.txt\n+++ b/notes.txt\n@@ -1 +1 @@\n-old\n+new")
                );
            }
            other => panic!("expected ToolResult, got {other:?}"),
        }
    }

    #[test]
    fn extension_notifications_forward_only_the_catalog_revision() {
        let tx = AcpEventBus::default();
        let mut rx = tx.subscribe();
        let notification: JsonRpcNotification = serde_json::from_value(serde_json::json!({
            "jsonrpc": "2.0",
            "method": "extensions/changed",
            "params": {
                "revision": "sha256:catalog-v7",
                "credential": "must-not-be-forwarded"
            }
        }))
        .unwrap();

        AcpBridge::dispatch_notification(&notification, &tx);

        assert!(matches!(
            rx.try_recv(),
            Ok(AcpEvent::ExtensionsChanged { revision }) if revision == "sha256:catalog-v7"
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn planning_notifications_dispatch_as_structured_events() {
        let tx = AcpEventBus::default();
        let mut rx = tx.subscribe();
        let todos = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "ses_plan",
                "updateType": "todo",
                "todos": [{
                    "id": "todo_1",
                    "content": "Inspect the parser",
                    "status": "in_progress",
                    "parent": null,
                    "updatedAt": "2026-11-29T12:00:00Z"
                }]
            }
        });
        AcpBridge::dispatch_notification(&serde_json::from_value(todos).unwrap(), &tx);
        match rx.try_recv().unwrap() {
            AcpEvent::TodosUpdated { session_id, todos } => {
                assert_eq!(session_id, "ses_plan");
                assert_eq!(todos.len(), 1);
                assert_eq!(todos[0].content, "Inspect the parser");
                assert_eq!(
                    todos[0].status,
                    hex_protocol::models::TodoStatus::InProgress
                );
            }
            other => panic!("expected TodosUpdated, got {other:?}"),
        }

        let plan = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "ses_plan",
                "updateType": "plan",
                "plan": {
                    "path": ".hex/plans/parser.md",
                    "title": "Parser Plan",
                    "markdown": "# Parser Plan"
                }
            }
        });
        AcpBridge::dispatch_notification(&serde_json::from_value(plan).unwrap(), &tx);
        match rx.try_recv().unwrap() {
            AcpEvent::PlanArtifactReady { session_id, plan } => {
                assert_eq!(session_id, "ses_plan");
                assert_eq!(plan.path, ".hex/plans/parser.md");
                assert_eq!(plan.markdown.as_deref(), Some("# Parser Plan"));
            }
            other => panic!("expected PlanArtifactReady, got {other:?}"),
        }

        let title_notif = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "ses_plan",
                "updateType": "title",
                "title": "Plan Mode QA Guide"
            }
        });
        AcpBridge::dispatch_notification(&serde_json::from_value(title_notif).unwrap(), &tx);
        match rx.try_recv().unwrap() {
            AcpEvent::SessionTitleUpdated { session_id, title } => {
                assert_eq!(session_id, "ses_plan");
                assert_eq!(title, "Plan Mode QA Guide");
            }
            other => panic!("expected SessionTitleUpdated, got {other:?}"),
        }

        let clarify = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/clarifyRequest",
            "params": {
                "sessionId": "ses_plan",
                "clarifyId": "clarify_1",
                "question": "Which parser?",
                "options": ["Tree-sitter", "Hand-written"],
                "context": "Both are already used in the repository.",
                "allowFreeform": false
            }
        });
        AcpBridge::dispatch_notification(&serde_json::from_value(clarify).unwrap(), &tx);
        match rx.try_recv().unwrap() {
            AcpEvent::ClarificationRequested(request) => {
                assert_eq!(request.session_id, "ses_plan");
                assert_eq!(request.clarify_id, "clarify_1");
                assert_eq!(request.options.len(), 2);
                assert!(!request.allow_freeform);
            }
            other => panic!("expected ClarificationRequested, got {other:?}"),
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn event_bus_preserves_bursts_beyond_old_broadcast_capacity() {
        let bus = AcpEventBus::default();
        let mut rx = bus.subscribe();
        let mut expected = String::new();
        for index in 0..1024 {
            let chunk = format!("{index},");
            expected.push_str(&chunk);
            bus.send(AcpEvent::TokenChunk {
                session_id: "ses_burst".to_string(),
                text: chunk,
            });
        }
        bus.send(AcpEvent::TurnComplete {
            session_id: "ses_burst".to_string(),
        });

        let mut streamed = String::new();
        for _ in 0..1024 {
            match rx.try_recv().unwrap() {
                AcpEvent::TokenChunk { text, .. } => streamed.push_str(&text),
                other => panic!("expected token chunk, got {other:?}"),
            }
        }
        assert_eq!(streamed, expected);
        assert_eq!(
            rx.try_recv().unwrap(),
            AcpEvent::TurnComplete {
                session_id: "ses_burst".to_string()
            }
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn adjacent_chunks_coalesce_without_crossing_event_boundaries() {
        let mut token = AcpEvent::TokenChunk {
            session_id: "ses_1".to_string(),
            text: "Hello".to_string(),
        };
        assert!(token.coalesce(&AcpEvent::TokenChunk {
            session_id: "ses_1".to_string(),
            text: " world".to_string(),
        }));
        assert_eq!(
            token,
            AcpEvent::TokenChunk {
                session_id: "ses_1".to_string(),
                text: "Hello world".to_string(),
            }
        );
        assert!(!token.coalesce(&AcpEvent::TokenChunk {
            session_id: "ses_2".to_string(),
            text: "other".to_string(),
        }));
        assert!(!token.coalesce(&AcpEvent::TurnComplete {
            session_id: "ses_1".to_string(),
        }));
    }

    /// Load a wire fixture captured from the real Python ACP server
    /// (tests/fixtures/acp_wire, regenerated by tests/client/test_acp_wire_contract.py).
    /// The fixtures are vendored under the crate so CI builds without the
    /// sibling Harness checkout.
    fn wire_fixture(name: &str) -> Vec<serde_json::Value> {
        let path = format!(
            "{}/tests/fixtures/acp_wire/{}",
            env!("CARGO_MANIFEST_DIR"),
            name
        );
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing wire fixture {path}: {e}"));
        text.lines()
            .filter(|ln| !ln.trim().is_empty())
            .map(|ln| serde_json::from_str(ln).unwrap())
            .collect()
    }

    fn dispatch_fixture(
        name: &str,
    ) -> (Vec<AcpEvent>, hex_protocol::models::SessionPromptResponse) {
        let lines = wire_fixture(name);
        let tx = AcpEventBus::default();
        let mut rx = tx.subscribe();
        let mut final_response = None;
        for line in &lines {
            if line.get("method").is_some() {
                let notif: JsonRpcNotification = serde_json::from_value(line.clone()).unwrap();
                AcpBridge::dispatch_notification(&notif, &tx);
            } else {
                final_response = Some(
                    serde_json::from_value::<hex_protocol::models::SessionPromptResponse>(
                        line.get("result").cloned().unwrap(),
                    )
                    .unwrap(),
                );
            }
        }
        let mut events = Vec::new();
        while let Ok(evt) = rx.try_recv() {
            events.push(evt);
        }
        (
            events,
            final_response.expect("fixture must end with a prompt response"),
        )
    }

    #[test]
    fn test_real_server_streamed_turn_fixture() {
        let (events, resp) = dispatch_fixture("turn_streamed.jsonl");
        assert_eq!(events.len(), 6, "events: {events:?}");
        assert_eq!(
            events[0],
            AcpEvent::TokenChunk {
                session_id: "ses_fixture".into(),
                text: "Hello".into()
            }
        );
        assert_eq!(
            events[1],
            AcpEvent::TokenChunk {
                session_id: "ses_fixture".into(),
                text: " world".into()
            }
        );
        let call_id = match &events[2] {
            AcpEvent::ToolCall {
                call_id,
                tool_name,
                arguments_json,
                ..
            } => {
                assert_eq!(tool_name, "list_files");
                assert!(arguments_json.contains("path"));
                call_id.clone()
            }
            other => panic!("expected ToolCall, got {other:?}"),
        };
        match &events[3] {
            AcpEvent::ToolResult {
                call_id: result_call_id,
                output_text,
                is_error,
                ..
            } => {
                assert_eq!(
                    result_call_id, &call_id,
                    "tool result must correlate with its start"
                );
                assert!(output_text.contains("a.py"));
                assert!(!is_error);
            }
            other => panic!("expected ToolResult, got {other:?}"),
        }
        assert_eq!(
            events[4],
            AcpEvent::TurnComplete {
                session_id: "ses_fixture".into()
            }
        );
        assert_eq!(
            events[5],
            AcpEvent::TurnComplete {
                session_id: "ses_fixture".into()
            }
        );

        assert!(resp.is_completed());
        assert_eq!(resp.text_content(), "Fixture answer.");
        assert_eq!(resp.task_id.as_deref(), Some("tsk_fixture"));
    }

    #[test]
    fn test_real_server_nonstreamed_turn_fixture() {
        let (events, resp) = dispatch_fixture("turn_nonstreamed.jsonl");
        assert_eq!(events.len(), 2, "events: {events:?}");
        assert_eq!(
            events[0],
            AcpEvent::TokenChunk {
                session_id: "ses_fixture".into(),
                text: "Fixture answer.".into()
            }
        );
        assert_eq!(
            events[1],
            AcpEvent::TurnComplete {
                session_id: "ses_fixture".into()
            }
        );
        assert!(resp.is_completed());
        assert_eq!(resp.text_content(), "Fixture answer.");
    }

    async fn bridge_with_history_pages(
        pages: Vec<serde_json::Value>,
    ) -> (
        AcpBridge,
        std::sync::Arc<std::sync::Mutex<Vec<(usize, String)>>>,
    ) {
        let (client_read, mut server_write) = tokio::io::duplex(65536);
        let (server_read, client_write) = tokio::io::duplex(65536);
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = requests.clone();

        tokio::spawn(async move {
            let mut pages = pages.into_iter();
            let mut lines = BufReader::new(server_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                let method = req.get("method").and_then(|v| v.as_str()).unwrap();
                let id = req.get("id").cloned();
                let result = match method {
                    "initialize" => serde_json::json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": {
                            "session": { "streaming": true, "cancel": true, "history": true },
                            "tools": { "listChanged": false }
                        },
                        "serverInfo": { "name": "harness_core_mock", "version": "1.0.0" }
                    }),
                    "session/historyContent" => {
                        let params = req.get("params").unwrap();
                        let offset =
                            params.get("offset").and_then(|v| v.as_u64()).unwrap() as usize;
                        let field = params
                            .get("field")
                            .and_then(|v| v.as_str())
                            .unwrap()
                            .to_string();
                        log.lock().unwrap().push((offset, field));
                        // An unexpected extra request yields an undecodable page
                        // so the fetch fails fast instead of hanging.
                        pages.next().unwrap_or(serde_json::Value::Null)
                    }
                    _ => continue,
                };
                let resp = serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result });
                server_write
                    .write_all((serde_json::to_string(&resp).unwrap() + "\n").as_bytes())
                    .await
                    .unwrap();
            }
        });

        let bridge = AcpBridge::new();
        bridge
            .connect_streams(client_read, client_write)
            .await
            .unwrap();
        (bridge, requests)
    }

    fn paged_prompt_response(
        turn: Option<usize>,
        total: Option<usize>,
        preview: &str,
    ) -> hex_protocol::models::SessionPromptResponse {
        hex_protocol::models::SessionPromptResponse {
            session_id: "ses_page".into(),
            status: "completed".into(),
            content: vec![hex_protocol::models::ContentBlock::text(preview)],
            task_id: None,
            response_chars: total,
            turn_index: turn,
        }
    }

    #[tokio::test]
    async fn test_fetch_canonical_final_assembles_validated_pages() {
        let (bridge, requests) = bridge_with_history_pages(vec![
            serde_json::json!({ "content": "01234", "nextOffset": 5, "totalChars": 10 }),
            serde_json::json!({ "content": "56789", "nextOffset": null, "totalChars": 10 }),
        ])
        .await;

        let resp = paged_prompt_response(Some(2), Some(10), "01234");
        let text = bridge
            .fetch_canonical_final("ses_page", &resp)
            .await
            .unwrap();
        assert_eq!(text, "0123456789");
        assert_eq!(
            *requests.lock().unwrap(),
            vec![(0, "response".to_string()), (5, "response".to_string())]
        );
    }

    #[tokio::test]
    async fn test_fetch_canonical_final_rejects_inconsistent_total() {
        let (bridge, _) = bridge_with_history_pages(vec![serde_json::json!({
            "content": "01234", "nextOffset": 5, "totalChars": 9
        })])
        .await;

        let resp = paged_prompt_response(Some(2), Some(10), "01234");
        let err = bridge
            .fetch_canonical_final("ses_page", &resp)
            .await
            .unwrap_err();
        assert!(matches!(err, AcpError::InvalidResponse(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn test_fetch_canonical_final_rejects_stalled_page() {
        let (bridge, _) = bridge_with_history_pages(vec![serde_json::json!({
            "content": "", "nextOffset": null, "totalChars": 10
        })])
        .await;

        let resp = paged_prompt_response(Some(2), Some(10), "");
        let err = bridge
            .fetch_canonical_final("ses_page", &resp)
            .await
            .unwrap_err();
        assert!(matches!(err, AcpError::InvalidResponse(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn test_fetch_canonical_final_rejects_missing_next_offset() {
        let (bridge, _) = bridge_with_history_pages(vec![serde_json::json!({
            "content": "01234", "nextOffset": null, "totalChars": 10
        })])
        .await;

        let resp = paged_prompt_response(Some(2), Some(10), "01234");
        let err = bridge
            .fetch_canonical_final("ses_page", &resp)
            .await
            .unwrap_err();
        assert!(matches!(err, AcpError::InvalidResponse(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn test_fetch_canonical_final_rejects_mixed_metadata() {
        let (bridge, requests) = bridge_with_history_pages(vec![]).await;

        let resp = paged_prompt_response(Some(2), None, "preview");
        let err = bridge
            .fetch_canonical_final("ses_page", &resp)
            .await
            .unwrap_err();
        assert!(matches!(err, AcpError::InvalidResponse(_)), "got {err:?}");
        assert!(requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_fetch_canonical_final_uses_inline_text_without_metadata() {
        let (bridge, requests) = bridge_with_history_pages(vec![]).await;

        let resp = paged_prompt_response(None, None, "inline answer");
        let text = bridge
            .fetch_canonical_final("ses_page", &resp)
            .await
            .unwrap();
        assert_eq!(text, "inline answer");
        assert!(requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_disconnect_clears_client_slot_and_updates_connection_state() {
        let (bridge, _requests) = bridge_with_history_pages(vec![]).await;
        assert_eq!(bridge.connection_state(), ConnectionState::Connected);
        assert!(bridge.is_connected());
        assert!(bridge.client.lock().await.is_some());

        // Drop the underlying mock server after connect_streams completes.
        let (client_read, server_write) = tokio::io::duplex(1024);
        let (server_read, client_write) = tokio::io::duplex(1024);
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            if let Ok(Some(line)) = lines.next_line().await {
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "protocolDialect": "hex-private-acp/1",
                        "hexContractVersion": 1,
                        "capabilities": {
                            "session": {
                                "streaming": true,
                                "cancel": true,
                                "history": true
                            },
                            "tools": {
                                "listChanged": false
                            }
                        },
                        "serverInfo": {
                            "name": "harness_core_mock",
                            "version": "1.0.0"
                        }
                    }
                });
                let mut sw = server_write;
                sw.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
                sw.flush().await.unwrap();
                let _ = shutdown_rx.await;
                drop(sw);
            }
        });

        let bridge = AcpBridge::new();
        let mut events = bridge.subscribe();
        bridge
            .connect_streams(client_read, client_write)
            .await
            .unwrap();
        let _ = shutdown_tx.send(());
        server.await.unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while bridge.is_connected() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!bridge.is_connected());
        assert_eq!(bridge.connection_state(), ConnectionState::Disconnected);
        assert!(
            bridge.client.lock().await.is_none(),
            "client slot must be cleared on disconnect so is_connected and client cannot disagree"
        );
        let mut saw_disconnected = false;
        while let Ok(ev) = events.try_recv() {
            if matches!(ev, AcpEvent::Disconnected { .. }) {
                saw_disconnected = true;
            }
        }
        assert!(saw_disconnected);
    }
}
