//! Native Claude Code adapter over the CLI's `stream-json` interface.
//!
//! The ACP adapter already drives Claude Code through its ACP bridge; this
//! adapter talks to `claude` directly, which is what Anthropic's Agent SDKs
//! wrap. That keeps Claude-specific behaviour (subagents, hooks, permission
//! modes) intact without reimplementing the agent loop against the Messages
//! API. One CLI process is live at a time: the CLI is per-conversation, so
//! starting or resuming a session restarts it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use claude_client::{
    ClaudeClient, ClaudeClientConfig, ClaudePermissionRequest, PermissionDecision, ServerEvent,
};
use hex_harness::{
    ApprovalChoice, ApprovalResponse, HarnessAdapter, HarnessCapabilities, HarnessError,
    HarnessEvent, HarnessEventBus, HarnessInstance, HarnessKind, ModeOption, NewSession, PlanEntry,
    PlanEntryStatus, PromptRequest, SessionRef,
};

use crate::chat::app_runtime;

/// One Claude turn can run long; the cockpit must not wait forever.
const TURN_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Result of querying `claude auth status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeAuthStatus {
    pub logged_in: bool,
    pub auth_method: String,
    pub api_provider: String,
}

/// Parses JSON output from `claude auth status`.
pub fn parse_claude_auth_status(raw: &str) -> Option<ClaudeAuthStatus> {
    let v: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let logged_in = v.get("loggedIn")?.as_bool()?;
    let auth_method = v
        .get("authMethod")
        .and_then(|val| val.as_str())
        .unwrap_or("none")
        .to_string();
    let api_provider = v
        .get("apiProvider")
        .and_then(|val| val.as_str())
        .unwrap_or("firstParty")
        .to_string();
    Some(ClaudeAuthStatus {
        logged_in,
        auth_method,
        api_provider,
    })
}

/// Probes local Claude Code CLI authentication status (`claude auth status`).
pub async fn probe_claude_auth_status(command: &str) -> Result<ClaudeAuthStatus, String> {
    let program = if command.trim().is_empty() {
        "claude"
    } else {
        command.trim()
    };
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(["auth", "status"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(2), cmd.output())
        .await
        .map_err(|_| "Timed out checking `claude auth status`".to_string())?
        .map_err(|err| format!("Failed to run `{program} auth status`: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Some(status) = parse_claude_auth_status(&stdout) {
        return Ok(status);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() && !stderr.is_empty() {
        return Err(stderr);
    }
    Err("Unexpected output from `claude auth status`".to_string())
}

/// Claude models the CLI accepts via `--model`, newest first, with the
/// `--effort` levels each one takes and the level it defaults to.
///
/// Mirrors the bundled Claude manifest in T3 Code (MIT) so the picker lists
/// real versions instead of the CLI's `opus`/`sonnet` aliases.
const CLAUDE_MODELS: &[(&str, &str, &[&str], Option<&str>)] = &[
    (
        "claude-opus-5-5",
        "Claude Opus 5.5",
        FULL_EFFORT,
        Some("medium"),
    ),
    (
        "claude-sonnet-5-5",
        "Claude Sonnet 5.5",
        FULL_EFFORT,
        Some("high"),
    ),
    (
        "claude-fable-5-2",
        "Claude Fable 5.2",
        FULL_EFFORT,
        Some("medium"),
    ),
    (
        "claude-haiku-5-5",
        "Claude Haiku 5.5",
        FULL_EFFORT,
        Some("medium"),
    ),
    (
        "claude-fable-5-1",
        "Claude Fable 5.1",
        FULL_EFFORT,
        Some("medium"),
    ),
    (
        "claude-fable-5",
        "Claude Fable 5",
        FULL_EFFORT,
        Some("medium"),
    ),
    ("claude-opus-5", "Claude Opus 5", FULL_EFFORT, Some("high")),
    (
        "claude-opus-4-8",
        "Claude Opus 4.8",
        FULL_EFFORT,
        Some("high"),
    ),
    (
        "claude-opus-4-7",
        "Claude Opus 4.7",
        FULL_EFFORT,
        Some("xhigh"),
    ),
    (
        "claude-opus-4-6",
        "Claude Opus 4.6",
        NO_XHIGH_EFFORT,
        Some("high"),
    ),
    (
        "claude-opus-4-5",
        "Claude Opus 4.5",
        NO_XHIGH_EFFORT,
        Some("high"),
    ),
    (
        "claude-sonnet-5",
        "Claude Sonnet 5",
        FULL_EFFORT,
        Some("high"),
    ),
    (
        "claude-sonnet-4-6",
        "Claude Sonnet 4.6",
        NO_XHIGH_EFFORT,
        Some("high"),
    ),
    ("claude-haiku-4-5", "Claude Haiku 4.5", &[], None),
];
const FULL_EFFORT: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const NO_XHIGH_EFFORT: &[&str] = &["low", "medium", "high", "max"];

/// The Claude Code CLI's model catalog, available once authenticated.
pub fn claude_cli_model_catalog() -> Vec<hex_harness::ModelEntry> {
    CLAUDE_MODELS
        .iter()
        .map(
            |(id, name, efforts, default_effort)| hex_harness::ModelEntry {
                id: id.to_string(),
                name: name.to_string(),
                provider: Some("Claude Code".to_string()),
                context_limit: None,
                switchable: true,
                efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
                default_effort: default_effort.map(str::to_string),
                ..Default::default()
            },
        )
        .collect()
}

/// Whether `model` takes `--effort` at all (unknown ids are passed through).
fn model_takes_effort(model: Option<&str>) -> bool {
    model.is_none_or(|model| {
        CLAUDE_MODELS
            .iter()
            .find(|(id, ..)| *id == model)
            .is_none_or(|(_, _, efforts, _)| !efforts.is_empty())
    })
}

/// The CLI's permission modes, in the order the cockpit offers them.
fn permission_modes() -> Vec<ModeOption> {
    [
        (
            "default",
            "Manual",
            "Ask before tools that change files or run commands.",
        ),
        (
            "acceptEdits",
            "Accept edits",
            "Apply file edits without asking.",
        ),
        (
            "plan",
            "Plan",
            "Read-only: research and propose, never execute.",
        ),
        (
            "dontAsk",
            "Don't ask",
            "Deny anything not already allowed by rules.",
        ),
        (
            "bypassPermissions",
            "Bypass permissions",
            "Run every tool unattended. Use with care.",
        ),
    ]
    .into_iter()
    .map(|(id, name, description)| ModeOption {
        id: id.to_string(),
        name: name.to_string(),
        description: Some(description.to_string()),
    })
    .collect()
}

/// Adapter for one configured Claude Code instance.
///
/// Each active conversation runs in its own `ClaudeClient` subprocess keyed by
/// `session_id`, so multiple Claude tabs can run in parallel.
pub struct ClaudeAdapter {
    instance: HarnessInstance,
    /// Active CLI processes keyed by native `session_id`.
    clients: Arc<Mutex<HashMap<String, ClaudeClient>>>,
    /// Optional preflight process spawned by `connect()` before a session id exists.
    warm_client: Mutex<Option<ClaudeClient>>,
    workspace: Mutex<Option<PathBuf>>,
    capabilities: HarnessCapabilities,
    bus: HarnessEventBus,
    /// Permission requests by id → `(session_id, request)` for targeted replies.
    permissions: Arc<Mutex<HashMap<String, (String, ClaudePermissionRequest)>>>,
}

impl std::fmt::Debug for ClaudeAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeAdapter")
            .field("instance", &self.instance.id)
            .field("connected", &self.is_connected())
            .field("active_sessions", &self.clients.lock().unwrap().len())
            .finish()
    }
}

impl ClaudeAdapter {
    pub fn new(instance: HarnessInstance) -> Self {
        Self {
            instance,
            clients: Arc::new(Mutex::new(HashMap::new())),
            warm_client: Mutex::new(None),
            workspace: Mutex::new(None),
            capabilities: HarnessCapabilities::claude(),
            bus: HarnessEventBus::default(),
            permissions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn stderr_tail(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for client in self.clients.lock().unwrap().values() {
            lines.extend(client.stderr_tail());
        }
        if lines.is_empty() {
            if let Some(client) = self.warm_client.lock().unwrap().as_ref() {
                lines.extend(client.stderr_tail());
            }
        }
        lines
    }

    fn client_for(&self, session_id: &str) -> Result<ClaudeClient, HarnessError> {
        self.clients
            .lock()
            .unwrap()
            .get(session_id)
            .filter(|client| !client.is_closed())
            .cloned()
            .ok_or(HarnessError::NotConnected)
    }

    /// Base flags, from the instance launch spec, plus the session's own flags.
    fn launch_args(
        &self,
        session_id: Option<&str>,
        resume: bool,
        model: Option<&str>,
        mode: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Vec<String>, HarnessError> {
        let spec = self.instance.launch_spec()?;
        spec.validate()?;
        let mut args = spec.args.clone();
        if let Some(model) = model.filter(|model| !model.trim().is_empty()) {
            args.push("--model".to_string());
            args.push(model.to_string());
        }
        if let Some(effort) = effort.filter(|effort| !effort.trim().is_empty()) {
            if model_takes_effort(model) {
                args.push("--effort".to_string());
                args.push(effort.to_string());
            }
        }
        if let Some(mode) = mode.filter(|mode| !mode.trim().is_empty()) {
            args.push("--permission-mode".to_string());
            args.push(mode.to_string());
        }
        if let Some(session_id) = session_id.filter(|id| !id.trim().is_empty()) {
            args.push(if resume { "--resume" } else { "--session-id" }.to_string());
            args.push(session_id.to_string());
        }
        Ok(args)
    }

    /// Spawn a dedicated process bound to `session_id` without disturbing other
    /// live Claude sessions.
    fn spawn_session_client(
        &self,
        session_id: &str,
        resume: bool,
        model: Option<&str>,
        mode: Option<&str>,
        effort: Option<&str>,
    ) -> Result<ClaudeClient, HarnessError> {
        let workspace = self
            .workspace
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| HarnessError::Io("no workspace for Claude session".to_string()))?;
        let spec = self.instance.launch_spec()?;
        let args = self.launch_args(Some(session_id), resume, model, mode, effort)?;
        let env: Vec<(String, String)> = spec
            .env
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let client = ClaudeClient::spawn(
            &spec.command,
            &args,
            &env,
            Some(workspace.as_path()),
            ClaudeClientConfig::default(),
        )
        .map_err(|err| HarnessError::Transport(err.to_string()))?;

        let session_slot = Arc::new(Mutex::new(Some(session_id.to_string())));
        self.forward_events(client.subscribe_events(), Arc::clone(&session_slot));
        self.forward_permissions(client.subscribe_permissions(), Arc::clone(&session_slot));

        let bus = self.bus.clone();
        let clients_ref = Arc::clone(&self.clients);
        let sid_owned = session_id.to_string();
        let mut closed = client.subscribe_closed();
        app_runtime().spawn(async move {
            let _ = closed.recv().await;
            let all_closed = {
                let mut map = clients_ref.lock().unwrap();
                if map.get(&sid_owned).is_some_and(|entry| entry.is_closed()) {
                    map.remove(&sid_owned);
                }
                map.values().all(|entry| entry.is_closed())
            };
            if all_closed {
                bus.send(HarnessEvent::Disconnected {
                    kind: HarnessKind::Claude,
                    reason: "Claude Code exited".to_string(),
                });
            }
        });

        // Retire any unused preflight client once a real session starts.
        if let Some(warm) = self.warm_client.lock().unwrap().take() {
            app_runtime().spawn(async move { warm.shutdown().await });
        }
        if let Some(previous) = self
            .clients
            .lock()
            .unwrap()
            .insert(session_id.to_string(), client.clone())
        {
            app_runtime().spawn(async move { previous.shutdown().await });
        }
        Ok(client)
    }

    fn forward_events(
        &self,
        mut events: tokio::sync::mpsc::UnboundedReceiver<ServerEvent>,
        session_slot: Arc<Mutex<Option<String>>>,
    ) {
        let bus = self.bus.clone();
        app_runtime().spawn(async move {
            while let Some(event) = events.recv().await {
                if let ServerEvent::SessionStarted(init) = &event {
                    *session_slot.lock().unwrap() = Some(init.session_id.clone());
                }
                let active_session = session_slot.lock().unwrap().clone().unwrap_or_default();
                for forwarded in translate_event(event, &active_session) {
                    bus.send(forwarded);
                }
            }
        });
    }

    fn forward_permissions(
        &self,
        mut permissions: tokio::sync::mpsc::UnboundedReceiver<ClaudePermissionRequest>,
        session_slot: Arc<Mutex<Option<String>>>,
    ) {
        let bus = self.bus.clone();
        let registry = Arc::clone(&self.permissions);
        app_runtime().spawn(async move {
            while let Some(request) = permissions.recv().await {
                let approval_id = request.request_id.clone();
                let summary = request.summary();
                let session_id = session_slot.lock().unwrap().clone().unwrap_or_default();
                registry
                    .lock()
                    .unwrap()
                    .insert(approval_id.clone(), (session_id.clone(), request.clone()));
                bus.send(HarnessEvent::ApprovalRequest {
                    session_id,
                    approval_id,
                    tool_name: request.tool_name.clone(),
                    risk_level: "R3".to_string(),
                    command: summary,
                    description: request.description.clone(),
                });
            }
        });
    }
}

/// Map one CLI event onto normalized harness events.
fn translate_event(event: ServerEvent, session_id: &str) -> Vec<HarnessEvent> {
    match event {
        ServerEvent::SessionStarted(init) => {
            let mut events = vec![HarnessEvent::ModeOptions {
                session_id: init.session_id.clone(),
                modes: permission_modes(),
            }];
            if let Some(mode) = init.permission_mode.clone() {
                events.push(HarnessEvent::CurrentMode {
                    session_id: init.session_id.clone(),
                    mode_id: mode,
                });
            }
            if let Some(version) = init.version.clone() {
                events.push(HarnessEvent::Diagnostic {
                    kind: HarnessKind::Claude,
                    line: format!(
                        "Claude Code {version}{}",
                        init.model
                            .map(|model| format!(" · {model}"))
                            .unwrap_or_default()
                    ),
                });
            }
            events
        }
        ServerEvent::TextDelta { text } | ServerEvent::AssistantText { text } => {
            vec![HarnessEvent::TokenChunk {
                session_id: session_id.to_string(),
                text,
            }]
        }
        ServerEvent::ThinkingDelta { text } | ServerEvent::AssistantThinking { text } => {
            vec![HarnessEvent::ThoughtChunk {
                session_id: session_id.to_string(),
                text,
            }]
        }
        ServerEvent::ToolUse { id, name, input } => {
            if name == "TodoWrite" {
                return translate_todos(&input, session_id);
            }
            vec![HarnessEvent::ToolCall {
                session_id: session_id.to_string(),
                call_id: id,
                tool_name: name,
                arguments_json: input.to_string(),
            }]
        }
        ServerEvent::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => vec![HarnessEvent::ToolResult {
            session_id: session_id.to_string(),
            call_id: tool_use_id,
            output_text: claude_client::ContentBlock::tool_result_text(&content),
            is_error,
            diff: None,
        }],
        ServerEvent::Result(result) => {
            let resolved_session = result
                .session_id
                .clone()
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| session_id.to_string());
            let mut events = vec![HarnessEvent::TurnComplete {
                session_id: resolved_session,
            }];
            if let Some(error) = result.error_text() {
                events.push(HarnessEvent::Diagnostic {
                    kind: HarnessKind::Claude,
                    line: error,
                });
            }
            events
        }
        ServerEvent::Diagnostic { line } => vec![HarnessEvent::Diagnostic {
            kind: HarnessKind::Claude,
            line,
        }],
        ServerEvent::PermissionRequest(_) => Vec::new(),
        ServerEvent::Unknown => Vec::new(),
    }
}

/// Claude's TodoWrite tool carries the plan checklist.
fn translate_todos(input: &serde_json::Value, session_id: &str) -> Vec<HarnessEvent> {
    let Some(todos) = input.get("todos").and_then(|todos| todos.as_array()) else {
        return Vec::new();
    };
    let entries = todos
        .iter()
        .filter_map(|todo| {
            let content = todo.get("content").and_then(|value| value.as_str())?;
            let status = match todo.get("status").and_then(|value| value.as_str()) {
                Some("completed") => PlanEntryStatus::Completed,
                Some("in_progress") => PlanEntryStatus::InProgress,
                _ => PlanEntryStatus::Pending,
            };
            Some(PlanEntry {
                content: content.to_string(),
                status,
                priority: None,
            })
        })
        .collect::<Vec<_>>();
    vec![HarnessEvent::PlanEntries {
        session_id: session_id.to_string(),
        entries,
    }]
}

fn decision_for(choice: ApprovalChoice) -> PermissionDecision {
    match choice {
        // Claude Code has no session-scoped lease over stdout; "always" maps
        // onto allowing this call rather than silently widening authority.
        ApprovalChoice::Once | ApprovalChoice::Always => PermissionDecision::Allow,
        ApprovalChoice::Deny => PermissionDecision::Deny,
    }
}

#[async_trait]
impl HarnessAdapter for ClaudeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    fn instance(&self) -> &HarnessInstance {
        &self.instance
    }

    fn capabilities(&self) -> HarnessCapabilities {
        self.capabilities
    }

    fn events(&self) -> HarnessEventBus {
        self.bus.clone()
    }

    async fn connect(&self, workspace: &std::path::Path) -> Result<(), HarnessError> {
        *self.workspace.lock().unwrap() = Some(workspace.to_path_buf());
        let spec = self.instance.launch_spec()?;
        spec.validate()?;
        let args = self.launch_args(None, false, None, None, None)?;
        let env: Vec<(String, String)> = spec
            .env
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let client = ClaudeClient::spawn(
            &spec.command,
            &args,
            &env,
            Some(workspace),
            ClaudeClientConfig::default(),
        )
        .map_err(|err| HarnessError::Transport(err.to_string()))?;
        let session_slot = Arc::new(Mutex::new(None));
        self.forward_events(client.subscribe_events(), Arc::clone(&session_slot));
        self.forward_permissions(client.subscribe_permissions(), Arc::clone(&session_slot));
        let bus = self.bus.clone();
        let clients_ref = Arc::clone(&self.clients);
        let mut closed = client.subscribe_closed();
        app_runtime().spawn(async move {
            let _ = closed.recv().await;
            if clients_ref.lock().unwrap().values().all(|c| c.is_closed()) {
                bus.send(HarnessEvent::Disconnected {
                    kind: HarnessKind::Claude,
                    reason: "Claude Code exited".to_string(),
                });
            }
        });
        self.bus.send(HarnessEvent::Connected {
            kind: HarnessKind::Claude,
            server_name: "Claude Code".to_string(),
            server_version: String::new(),
        });
        if let Some(previous) = self.warm_client.lock().unwrap().replace(client) {
            app_runtime().spawn(async move { previous.shutdown().await });
        }
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.clients
            .lock()
            .unwrap()
            .values()
            .any(|client| !client.is_closed())
            || self
                .warm_client
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|client| !client.is_closed())
    }

    async fn new_session(&self, req: NewSession) -> Result<SessionRef, HarnessError> {
        if let Some(workspace) = req
            .workspace
            .filter(|workspace| !workspace.is_empty())
            .map(PathBuf::from)
        {
            *self.workspace.lock().unwrap() = Some(workspace);
        }
        // The CLI accepts a caller-chosen id, which keeps the catalog stable
        // before the first turn starts.
        let session_id = uuid::Uuid::new_v4().to_string();
        self.spawn_session_client(
            &session_id,
            false,
            req.model.as_deref(),
            req.mode.as_deref(),
            req.effort.as_deref(),
        )?;
        Ok(SessionRef::new(self.instance.id.clone(), session_id))
    }

    async fn load_session(&self, id: &str) -> Result<SessionRef, HarnessError> {
        if self.client_for(id).is_err() {
            self.spawn_session_client(id, true, None, None, None)?;
        }
        Ok(SessionRef::new(self.instance.id.clone(), id))
    }

    async fn fork_session(&self, _session: &SessionRef) -> Result<SessionRef, HarnessError> {
        // Claude resumes a conversation; it has no fork primitive.
        Err(HarnessError::unsupported("forking a Claude conversation"))
    }

    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<(), HarnessError> {
        let client = match self.client_for(&session.native_session_id) {
            Ok(client) => client,
            Err(_) => {
                self.spawn_session_client(&session.native_session_id, true, None, None, None)?
            }
        };
        let mut results = client.subscribe_results();
        let mut text = req.text;
        if !req.attachments.is_empty() {
            text.push_str("\n\nAttached files (read them as needed):");
            for path in &req.attachments {
                text.push_str("\n- ");
                text.push_str(path);
            }
        }
        client
            .send_user_text(&text)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;

        let session_id = session.native_session_id.clone();
        let completed = tokio::time::timeout(TURN_TIMEOUT, async {
            while let Some(result) = results.recv().await {
                let matches = result
                    .session_id
                    .as_deref()
                    .map(|id| id == session_id)
                    .unwrap_or(true);
                if matches {
                    return Some(result);
                }
            }
            None
        })
        .await
        .map_err(|_| HarnessError::Transport("Claude turn timed out".to_string()))?
        .ok_or_else(|| HarnessError::Transport("Claude Code exited mid-turn".to_string()))?;

        self.bus.send(HarnessEvent::TurnComplete {
            session_id: session_id.clone(),
        });
        match completed.error_text() {
            Some(error) => Err(HarnessError::Transport(error)),
            None => Ok(()),
        }
    }

    async fn cancel(&self, session: &SessionRef) -> Result<(), HarnessError> {
        self.client_for(&session.native_session_id)?
            .interrupt()
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))
    }

    async fn set_mode(&self, session: &SessionRef, mode: &str) -> Result<(), HarnessError> {
        let mode = mode.trim();
        // Reject ids the CLI would refuse, so a stale preference cannot look
        // like a successful switch.
        if !permission_modes().iter().any(|option| option.id == mode) {
            return Err(HarnessError::unsupported(format!(
                "Claude permission mode `{mode}`"
            )));
        }
        if let Ok(client) = self.client_for(&session.native_session_id) {
            client
                .set_permission_mode(mode)
                .await
                .map_err(|err| HarnessError::Transport(err.to_string()))?;
        } else {
            self.spawn_session_client(&session.native_session_id, true, None, Some(mode), None)?;
        }
        self.bus.send(HarnessEvent::CurrentMode {
            session_id: session.native_session_id.clone(),
            mode_id: mode.to_string(),
        });
        Ok(())
    }

    async fn respond_approval(&self, req: ApprovalResponse) -> Result<(), HarnessError> {
        let entry = self.permissions.lock().unwrap().remove(&req.approval_id);
        let Some((session_id, _)) = entry else {
            return Err(HarnessError::Protocol(format!(
                "Claude approval {} is not pending",
                req.approval_id
            )));
        };
        let client = self.client_for(&session_id).or_else(|_| {
            self.warm_client
                .lock()
                .unwrap()
                .clone()
                .ok_or(HarnessError::NotConnected)
        })?;
        client
            .respond_permission(&req.approval_id, decision_for(req.choice))
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))
    }

    async fn list_models(
        &self,
        _session: Option<&SessionRef>,
    ) -> Result<Vec<hex_harness::ModelEntry>, HarnessError> {
        // The CLI exposes no catalog endpoint; models are free-form ids.
        Err(HarnessError::unsupported(
            "model catalog (Claude Code takes a model id via --model)",
        ))
    }

    async fn shutdown(&self) -> Result<(), HarnessError> {
        // Take all clients out before awaiting so no guard is held across awaits.
        let mut clients: Vec<ClaudeClient> = self
            .clients
            .lock()
            .unwrap()
            .drain()
            .map(|(_, client)| client)
            .collect();
        if let Some(warm) = self.warm_client.lock().unwrap().take() {
            clients.push(warm);
        }
        for client in clients {
            client.shutdown().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hex_harness::{HarnessInstanceId, LaunchSpec};
    use serde_json::json;

    fn adapter() -> ClaudeAdapter {
        ClaudeAdapter::new(HarnessInstance::new(
            HarnessInstanceId::new("claude-native"),
            HarnessKind::Claude,
            "Claude Code",
            LaunchSpec::binary(
                "claude",
                vec![
                    "-p".to_string(),
                    "--input-format".to_string(),
                    "stream-json".to_string(),
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                    "--verbose".to_string(),
                    "--permission-prompt-tool".to_string(),
                    "stdio".to_string(),
                ],
            ),
        ))
    }

    #[test]
    fn capabilities_describe_native_claude() {
        let caps = adapter().capabilities();
        assert!(caps.streaming_text && caps.thoughts && caps.tool_cards);
        assert!(caps.approvals && caps.modes && caps.todos && caps.session_resume);
        assert!(!caps.session_fork && !caps.review_mode && !caps.teams);
        // No catalog endpoint and no live model switch.
        assert!(!caps.model_listing && !caps.model_switching);
    }

    #[tokio::test]
    async fn unknown_permission_modes_are_rejected_before_any_process() {
        let adapter = adapter();
        let session = SessionRef::new("claude-native", "sess_1");
        let error = adapter.set_mode(&session, "yolo").await.unwrap_err();
        assert!(matches!(error, HarnessError::Unsupported(_)), "{error:?}");
    }

    #[test]
    fn every_mode_has_an_id_and_name() {
        let modes = permission_modes();
        assert_eq!(modes.len(), 5);
        assert!(modes.iter().any(|mode| mode.id == "plan"));
        assert!(modes.iter().all(|mode| !mode.name.is_empty()));
        assert!(modes
            .iter()
            .all(|mode| mode.description.as_deref().is_some_and(|d| !d.is_empty())));
    }

    #[test]
    fn catalog_lists_versions_with_their_effort_levels() {
        let catalog = claude_cli_model_catalog();
        assert_eq!(catalog[0].id, "claude-opus-5-5");
        assert!(catalog.iter().all(|model| !model.id.contains("default")));
        let opus_46 = catalog.iter().find(|m| m.id == "claude-opus-4-6").unwrap();
        assert_eq!(opus_46.efforts, ["low", "medium", "high", "max"]);
        assert_eq!(opus_46.default_effort.as_deref(), Some("high"));
        let haiku_45 = catalog.iter().find(|m| m.id == "claude-haiku-4-5").unwrap();
        assert!(haiku_45.efforts.is_empty());
    }

    #[test]
    fn launch_args_append_session_and_defaults() {
        let adapter = adapter();
        let args = adapter
            .launch_args(
                Some("sess_1"),
                false,
                Some("claude-sonnet-5-5"),
                Some("plan"),
                Some("xhigh"),
            )
            .unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("--session-id sess_1"));
        assert!(joined.contains("--model claude-sonnet-5-5"));
        assert!(joined.contains("--permission-mode plan"));
        assert!(joined.contains("--effort xhigh"));
        // Haiku 4.5 has no effort levels, so the flag is dropped.
        let haiku = adapter
            .launch_args(None, false, Some("claude-haiku-4-5"), None, Some("high"))
            .unwrap();
        assert!(!haiku.join(" ").contains("--effort"));
        // Resuming uses --resume instead of --session-id.
        let resumed = adapter
            .launch_args(Some("sess_1"), true, None, None, None)
            .unwrap();
        assert!(resumed.join(" ").contains("--resume sess_1"));
        assert!(!resumed.join(" ").contains("--session-id"));
        // No blank flags when nothing is configured.
        let bare = adapter.launch_args(None, false, None, None, None).unwrap();
        assert!(!bare.join(" ").contains("--model"));
    }

    #[test]
    fn text_and_thinking_map_to_chunks() {
        assert_eq!(
            translate_event(ServerEvent::TextDelta { text: "hi".into() }, "sess_1"),
            vec![HarnessEvent::TokenChunk {
                session_id: "sess_1".into(),
                text: "hi".into()
            }]
        );
        assert_eq!(
            translate_event(
                ServerEvent::AssistantText {
                    text: "whole".into()
                },
                "sess_1"
            ),
            vec![HarnessEvent::TokenChunk {
                session_id: "sess_1".into(),
                text: "whole".into()
            }]
        );
        assert!(matches!(
            translate_event(
                ServerEvent::ThinkingDelta {
                    text: "hmm".into()
                },
                "sess_1"
            )[0],
            HarnessEvent::ThoughtChunk { ref session_id, .. } if session_id == "sess_1"
        ));
    }

    #[test]
    fn tool_use_and_results_map_to_cards() {
        let events = translate_event(
            ServerEvent::ToolUse {
                id: "toolu_1".into(),
                name: "Bash".into(),
                input: json!({ "command": "cargo test" }),
            },
            "sess_1",
        );
        match &events[0] {
            HarnessEvent::ToolCall {
                session_id,
                tool_name,
                arguments_json,
                ..
            } => {
                assert_eq!(session_id, "sess_1");
                assert_eq!(tool_name, "Bash");
                assert!(arguments_json.contains("cargo test"));
            }
            other => panic!("unexpected {other:?}"),
        }
        let events = translate_event(
            ServerEvent::ToolResult {
                tool_use_id: "toolu_1".into(),
                content: json!([{ "type": "text", "text": "ok" }]),
                is_error: false,
            },
            "sess_1",
        );
        match &events[0] {
            HarnessEvent::ToolResult {
                session_id,
                output_text,
                is_error,
                diff,
                ..
            } => {
                assert_eq!(session_id, "sess_1");
                assert_eq!(output_text, "ok");
                assert!(!is_error && diff.is_none());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn todo_writes_become_plan_entries() {
        let events = translate_event(
            ServerEvent::ToolUse {
                id: "toolu_2".into(),
                name: "TodoWrite".into(),
                input: json!({ "todos": [
                    { "content": "read the code", "status": "completed" },
                    { "content": "write the fix", "status": "in_progress" },
                    { "content": "run tests", "status": "pending" }
                ]}),
            },
            "sess_1",
        );
        match &events[0] {
            HarnessEvent::PlanEntries {
                session_id,
                entries,
            } => {
                assert_eq!(session_id, "sess_1");
                assert_eq!(entries.len(), 3);
                assert_eq!(entries[0].status, PlanEntryStatus::Completed);
                assert_eq!(entries[1].status, PlanEntryStatus::InProgress);
                assert_eq!(entries[2].status, PlanEntryStatus::Pending);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn failed_results_complete_the_turn_and_report_the_error() {
        let events = translate_event(
            ServerEvent::Result(claude_client::ClaudeResult {
                subtype: "error_during_execution".into(),
                is_error: true,
                result: Some("boom".into()),
                session_id: Some("sess_1".into()),
                total_cost_usd: None,
                num_turns: Some(1),
                stop_reason: None,
            }),
            "sess_fallback",
        );
        assert!(matches!(
            &events[0],
            HarnessEvent::TurnComplete { session_id } if session_id == "sess_1"
        ));
        assert!(matches!(
            &events[1],
            HarnessEvent::Diagnostic { line, .. } if line == "boom"
        ));
    }

    #[test]
    fn approvals_never_widen_authority() {
        assert_eq!(
            decision_for(ApprovalChoice::Always),
            PermissionDecision::Allow
        );
        assert_eq!(decision_for(ApprovalChoice::Deny), PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn disconnected_adapter_reports_not_connected() {
        let adapter = adapter();
        assert!(!adapter.is_connected());
        assert!(adapter
            .cancel(&SessionRef::new("claude-native", "sess_1"))
            .await
            .is_err());
        assert!(adapter.new_session(NewSession::default()).await.is_err());
        assert!(adapter.list_models(None).await.is_err());
    }

    #[test]
    fn launch_args_isolate_parallel_session_ids() {
        let adapter = adapter();
        let a = adapter
            .launch_args(
                Some("ses_alpha"),
                false,
                Some("claude-sonnet-4-6"),
                None,
                None,
            )
            .expect("args for session A");
        let b = adapter
            .launch_args(Some("ses_beta"), true, None, Some("plan"), None)
            .expect("args for session B");
        assert!(a.windows(2).any(|w| w == ["--session-id", "ses_alpha"]));
        assert!(b.windows(2).any(|w| w == ["--resume", "ses_beta"]));
        assert!(b.windows(2).any(|w| w == ["--permission-mode", "plan"]));
    }

    #[test]
    fn parse_claude_auth_status_handles_signed_out_and_signed_in_json() {
        let signed_out = r#"{
            "loggedIn": false,
            "authMethod": "none",
            "apiProvider": "firstParty"
        }"#;
        assert_eq!(
            parse_claude_auth_status(signed_out),
            Some(ClaudeAuthStatus {
                logged_in: false,
                auth_method: "none".into(),
                api_provider: "firstParty".into(),
            })
        );

        let signed_in = r#"{
            "loggedIn": true,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty"
        }"#;
        assert_eq!(
            parse_claude_auth_status(signed_in),
            Some(ClaudeAuthStatus {
                logged_in: true,
                auth_method: "claude.ai".into(),
                api_provider: "firstParty".into(),
            })
        );

        assert_eq!(parse_claude_auth_status("not json"), None);
    }
}
