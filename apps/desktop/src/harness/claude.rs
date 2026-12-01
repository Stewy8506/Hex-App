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

/// The CLI's permission modes, in the order the cockpit offers them.
fn permission_modes() -> Vec<ModeOption> {
    [
        ("default", "Manual", "Ask before tools that change files or run commands."),
        ("acceptEdits", "Accept edits", "Apply file edits without asking."),
        ("plan", "Plan", "Read-only: research and propose, never execute."),
        ("dontAsk", "Don't ask", "Deny anything not already allowed by rules."),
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
pub struct ClaudeAdapter {
    instance: HarnessInstance,
    client: Mutex<Option<ClaudeClient>>,
    workspace: Mutex<Option<PathBuf>>,
    capabilities: HarnessCapabilities,
    bus: HarnessEventBus,
    /// The native session the live process is bound to.
    session: Mutex<Option<String>>,
    /// Permission requests by id, for the operator's answer.
    permissions: Arc<Mutex<HashMap<String, ClaudePermissionRequest>>>,
}

impl std::fmt::Debug for ClaudeAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeAdapter")
            .field("instance", &self.instance.id)
            .field("connected", &self.is_connected())
            .field("session", &self.session_id())
            .finish()
    }
}

impl ClaudeAdapter {
    pub fn new(instance: HarnessInstance) -> Self {
        Self {
            instance,
            client: Mutex::new(None),
            workspace: Mutex::new(None),
            capabilities: HarnessCapabilities::claude(),
            bus: HarnessEventBus::default(),
            session: Mutex::new(None),
            permissions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn stderr_tail(&self) -> Vec<String> {
        self.client
            .lock()
            .unwrap()
            .as_ref()
            .map(|client| client.stderr_tail())
            .unwrap_or_default()
    }

    fn session_id(&self) -> Option<String> {
        self.session.lock().unwrap().clone()
    }

    fn client(&self) -> Result<ClaudeClient, HarnessError> {
        self.client
            .lock()
            .unwrap()
            .clone()
            .ok_or(HarnessError::NotConnected)
    }

    /// Base flags, from the instance launch spec, plus the session's own flags.
    fn launch_args(
        &self,
        session_id: Option<&str>,
        resume: bool,
        model: Option<&str>,
        mode: Option<&str>,
    ) -> Result<Vec<String>, HarnessError> {
        let spec = self.instance.launch_spec()?;
        spec.validate()?;
        let mut args = spec.args.clone();
        if let Some(model) = model.filter(|model| !model.trim().is_empty()) {
            args.push("--model".to_string());
            args.push(model.to_string());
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

    /// Replace the live process, binding it to `session_id`.
    fn restart(
        &self,
        session_id: Option<&str>,
        resume: bool,
        model: Option<&str>,
        mode: Option<&str>,
    ) -> Result<(), HarnessError> {
        let workspace = self
            .workspace
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| HarnessError::Io("no workspace for Claude session".to_string()))?;
        let spec = self.instance.launch_spec()?;
        let args = self.launch_args(session_id, resume, model, mode)?;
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

        self.forward_events(client.subscribe_events());
        self.forward_permissions(client.subscribe_permissions());

        let bus = self.bus.clone();
        let mut closed = client.subscribe_closed();
        app_runtime().spawn(async move {
            let _ = closed.recv().await;
            bus.send(HarnessEvent::Disconnected {
                kind: HarnessKind::Claude,
                reason: "Claude Code exited".to_string(),
            });
        });

        // Stop the previous process only once the replacement is live so a
        // failed restart keeps the old conversation usable.
        if let Some(previous) = self.client.lock().unwrap().replace(client) {
            app_runtime().spawn(async move { previous.shutdown().await });
        }
        *self.session.lock().unwrap() = session_id.map(str::to_string);
        Ok(())
    }

    fn forward_events(&self, mut events: tokio::sync::mpsc::UnboundedReceiver<ServerEvent>) {
        let bus = self.bus.clone();
        let session = Arc::new(Mutex::new(None::<String>));
        let self_session = Arc::clone(&session);
        app_runtime().spawn(async move {
            while let Some(event) = events.recv().await {
                if let ServerEvent::SessionStarted(init) = &event {
                    *self_session.lock().unwrap() = Some(init.session_id.clone());
                }
                for forwarded in translate_event(event) {
                    bus.send(forwarded);
                }
            }
        });
    }

    fn forward_permissions(
        &self,
        mut permissions: tokio::sync::mpsc::UnboundedReceiver<ClaudePermissionRequest>,
    ) {
        let bus = self.bus.clone();
        let registry = Arc::clone(&self.permissions);
        app_runtime().spawn(async move {
            while let Some(request) = permissions.recv().await {
                let approval_id = request.request_id.clone();
                let summary = request.summary();
                registry
                    .lock()
                    .unwrap()
                    .insert(approval_id.clone(), request.clone());
                bus.send(HarnessEvent::ApprovalRequest {
                    session_id: String::new(),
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
fn translate_event(event: ServerEvent) -> Vec<HarnessEvent> {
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
                session_id: String::new(),
                text,
            }]
        }
        ServerEvent::ThinkingDelta { text } | ServerEvent::AssistantThinking { text } => {
            vec![HarnessEvent::ThoughtChunk {
                session_id: String::new(),
                text,
            }]
        }
        ServerEvent::ToolUse { id, name, input } => {
            if name == "TodoWrite" {
                return translate_todos(&input);
            }
            vec![HarnessEvent::ToolCall {
                session_id: String::new(),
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
            session_id: String::new(),
            call_id: tool_use_id,
            output_text: claude_client::ContentBlock::tool_result_text(&content),
            is_error,
            diff: None,
        }],
        ServerEvent::Result(result) => {
            let mut events = vec![HarnessEvent::TurnComplete {
                session_id: result.session_id.clone().unwrap_or_default(),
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
fn translate_todos(input: &serde_json::Value) -> Vec<HarnessEvent> {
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
        session_id: String::new(),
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
        let args = self.launch_args(None, false, None, None)?;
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
        self.forward_events(client.subscribe_events());
        self.forward_permissions(client.subscribe_permissions());
        let bus = self.bus.clone();
        let mut closed = client.subscribe_closed();
        app_runtime().spawn(async move {
            let _ = closed.recv().await;
            bus.send(HarnessEvent::Disconnected {
                kind: HarnessKind::Claude,
                reason: "Claude Code exited".to_string(),
            });
        });
        self.bus.send(HarnessEvent::Connected {
            kind: HarnessKind::Claude,
            server_name: "Claude Code".to_string(),
            server_version: String::new(),
        });
        *self.client.lock().unwrap() = Some(client);
        *self.session.lock().unwrap() = None;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.client
            .lock()
            .unwrap()
            .as_ref()
            .map(|client| !client.is_closed())
            .unwrap_or(false)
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
        self.restart(
            Some(&session_id),
            false,
            req.model.as_deref(),
            req.mode.as_deref(),
        )?;
        Ok(SessionRef::new(self.instance.id.clone(), session_id))
    }

    async fn load_session(&self, id: &str) -> Result<SessionRef, HarnessError> {
        self.restart(Some(id), true, None, None)?;
        Ok(SessionRef::new(self.instance.id.clone(), id))
    }

    async fn fork_session(&self, _session: &SessionRef) -> Result<SessionRef, HarnessError> {
        // Claude resumes a conversation; it has no fork primitive.
        Err(HarnessError::unsupported("forking a Claude conversation"))
    }

    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<(), HarnessError> {
        // Adopting an existing session starts a fresh process bound to it.
        if self.session_id().as_deref() != Some(session.native_session_id.as_str()) {
            self.restart(Some(&session.native_session_id), true, None, None)?;
        }
        let client = self.client()?;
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

    async fn cancel(&self, _session: &SessionRef) -> Result<(), HarnessError> {
        self.client()?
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
        if self.session_id().as_deref() == Some(session.native_session_id.as_str()) {
            self.client()?
                .set_permission_mode(mode)
                .await
                .map_err(|err| HarnessError::Transport(err.to_string()))?;
        } else {
            // The CLI carries the mode on the process, so a conversation the
            // live process is not bound to is resumed with the new mode.
            self.restart(Some(&session.native_session_id), true, None, Some(mode))?;
        }
        self.bus.send(HarnessEvent::CurrentMode {
            session_id: session.native_session_id.clone(),
            mode_id: mode.to_string(),
        });
        Ok(())
    }

    async fn respond_approval(&self, req: ApprovalResponse) -> Result<(), HarnessError> {
        let known = self
            .permissions
            .lock()
            .unwrap()
            .remove(&req.approval_id)
            .is_some();
        if !known {
            return Err(HarnessError::Protocol(format!(
                "Claude approval {} is not pending",
                req.approval_id
            )));
        }
        self.client()?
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
        // Take the client out before awaiting so no guard is held across it.
        let client = self.client.lock().unwrap().take();
        if let Some(client) = client {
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
    fn launch_args_append_session_and_defaults() {
        let adapter = adapter();
        let args = adapter
            .launch_args(Some("sess_1"), false, Some("claude-sonnet-5-5"), Some("plan"))
            .unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("--session-id sess_1"));
        assert!(joined.contains("--model claude-sonnet-5-5"));
        assert!(joined.contains("--permission-mode plan"));
        // Resuming uses --resume instead of --session-id.
        let resumed = adapter.launch_args(Some("sess_1"), true, None, None).unwrap();
        assert!(resumed.join(" ").contains("--resume sess_1"));
        assert!(!resumed.join(" ").contains("--session-id"));
        // No blank flags when nothing is configured.
        let bare = adapter.launch_args(None, false, None, None).unwrap();
        assert!(!bare.join(" ").contains("--model"));
    }

    #[test]
    fn text_and_thinking_map_to_chunks() {
        assert_eq!(
            translate_event(ServerEvent::TextDelta {
                text: "hi".into()
            }),
            vec![HarnessEvent::TokenChunk {
                session_id: String::new(),
                text: "hi".into()
            }]
        );
        assert_eq!(
            translate_event(ServerEvent::AssistantText {
                text: "whole".into()
            }),
            vec![HarnessEvent::TokenChunk {
                session_id: String::new(),
                text: "whole".into()
            }]
        );
        assert!(matches!(
            translate_event(ServerEvent::ThinkingDelta {
                text: "hmm".into()
            })[0],
            HarnessEvent::ThoughtChunk { .. }
        ));
    }

    #[test]
    fn tool_use_and_results_map_to_cards() {
        let events = translate_event(ServerEvent::ToolUse {
            id: "toolu_1".into(),
            name: "Bash".into(),
            input: json!({ "command": "cargo test" }),
        });
        match &events[0] {
            HarnessEvent::ToolCall {
                tool_name,
                arguments_json,
                ..
            } => {
                assert_eq!(tool_name, "Bash");
                assert!(arguments_json.contains("cargo test"));
            }
            other => panic!("unexpected {other:?}"),
        }
        let events = translate_event(ServerEvent::ToolResult {
            tool_use_id: "toolu_1".into(),
            content: json!([{ "type": "text", "text": "ok" }]),
            is_error: false,
        });
        match &events[0] {
            HarnessEvent::ToolResult {
                output_text,
                is_error,
                diff,
                ..
            } => {
                assert_eq!(output_text, "ok");
                assert!(!is_error && diff.is_none());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn todo_writes_become_plan_entries() {
        let events = translate_event(ServerEvent::ToolUse {
            id: "toolu_2".into(),
            name: "TodoWrite".into(),
            input: json!({ "todos": [
                { "content": "read the code", "status": "completed" },
                { "content": "write the fix", "status": "in_progress" },
                { "content": "run tests", "status": "pending" }
            ]}),
        });
        match &events[0] {
            HarnessEvent::PlanEntries { entries, .. } => {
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
        let events = translate_event(ServerEvent::Result(claude_client::ClaudeResult {
            subtype: "error_during_execution".into(),
            is_error: true,
            result: Some("boom".into()),
            session_id: Some("sess_1".into()),
            total_cost_usd: None,
            num_turns: Some(1),
            stop_reason: None,
        }));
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
        assert!(adapter.cancel(&SessionRef::new("claude-native", "sess_1")).await.is_err());
        assert!(adapter.new_session(NewSession::default()).await.is_err());
        assert!(adapter.list_models(None).await.is_err());
    }
}
