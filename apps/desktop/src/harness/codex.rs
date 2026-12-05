//! Codex adapter: translates `codex app-server` threads, turns, items, and
//! approvals into `HarnessEvent`s.
//!
//! Codex streams whole typed items rather than text deltas, so an
//! `agentMessage` item becomes one assistant chunk. Tool calls are
//! `commandExecution` and `fileChange` items; approvals are Codex's own
//! `execCommandApproval` / `applyPatchApproval` requests.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use codex_client::{
    ApprovalDecision, ApprovalKind, ApprovalRequest as CodexApproval, CodexClient,
    CodexClientConfig, ServerEvent, ThreadItem, ThreadStartParams,
};
use hex_harness::{
    ApprovalChoice, ApprovalResponse, HarnessAdapter, HarnessCapabilities, HarnessError,
    HarnessEvent, HarnessEventBus, HarnessInstance, HarnessKind, ModelEntry, NewSession, PlanEntry,
    PlanEntryStatus, PromptRequest, SessionRef,
};

use crate::chat::app_runtime;

/// Upper bound for one Codex turn. The agent stops sending if it hangs; the
/// cockpit must not stream forever on a dead turn.
const TURN_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Adapter for one configured Codex instance.
pub struct CodexAdapter {
    instance: HarnessInstance,
    client: Mutex<Option<CodexClient>>,
    workspace: Mutex<Option<PathBuf>>,
    capabilities: Mutex<HarnessCapabilities>,
    bus: HarnessEventBus,
    /// Approval requests by id, for correlating the operator decision.
    approvals: Arc<Mutex<HashMap<String, CodexApproval>>>,
}

impl std::fmt::Debug for CodexAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexAdapter")
            .field("instance", &self.instance.id)
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl CodexAdapter {
    pub fn new(instance: HarnessInstance) -> Self {
        Self {
            instance,
            client: Mutex::new(None),
            workspace: Mutex::new(None),
            capabilities: Mutex::new(HarnessCapabilities::codex()),
            bus: HarnessEventBus::default(),
            approvals: Arc::new(Mutex::new(HashMap::new())),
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

    fn client(&self) -> Result<CodexClient, HarnessError> {
        self.client
            .lock()
            .unwrap()
            .clone()
            .ok_or(HarnessError::NotConnected)
    }

    fn cwd(&self, requested: Option<String>) -> Result<PathBuf, HarnessError> {
        if let Some(cwd) = requested.filter(|cwd| !cwd.is_empty()) {
            return Ok(PathBuf::from(cwd));
        }
        self.workspace
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| HarnessError::Io("no workspace for Codex session".to_string()))
    }

    fn forward_events(&self, mut events: tokio::sync::mpsc::UnboundedReceiver<ServerEvent>) {
        let bus = self.bus.clone();
        app_runtime().spawn(async move {
            while let Some(event) = events.recv().await {
                for forwarded in translate_event(event) {
                    bus.send(forwarded);
                }
            }
        });
    }

    fn forward_approvals(
        &self,
        mut approvals: tokio::sync::mpsc::UnboundedReceiver<CodexApproval>,
    ) {
        let bus = self.bus.clone();
        let registry = Arc::clone(&self.approvals);
        app_runtime().spawn(async move {
            while let Some(request) = approvals.recv().await {
                let approval_id = request.request_id.to_string();
                let tool_name = match request.kind {
                    ApprovalKind::Command => "shell",
                    ApprovalKind::Patch => "apply_patch",
                };
                let command = request
                    .command
                    .clone()
                    .or_else(|| request.grant_root.clone())
                    .unwrap_or_else(|| tool_name.to_string());
                registry
                    .lock()
                    .unwrap()
                    .insert(approval_id.clone(), request.clone());
                bus.send(HarnessEvent::ApprovalRequest {
                    session_id: request.thread_id.clone().unwrap_or_default(),
                    approval_id,
                    tool_name: tool_name.to_string(),
                    risk_level: "R3".to_string(),
                    command,
                    description: request.reason.clone(),
                });
            }
        });
    }
}

/// Map one Codex notification onto normalized events. Items stream as whole
/// values, so completed messages arrive once.
fn translate_event(event: ServerEvent) -> Vec<HarnessEvent> {
    match event {
        ServerEvent::ThreadStarted { .. } | ServerEvent::TurnStarted { .. } => Vec::new(),
        ServerEvent::ItemStarted {
            thread_id, item, ..
        } => match item {
            ThreadItem::CommandExecution { id, command, .. } => vec![HarnessEvent::ToolCall {
                session_id: thread_id,
                call_id: id,
                tool_name: "shell".to_string(),
                arguments_json: serde_json::json!({ "command": command }).to_string(),
            }],
            ThreadItem::FileChange { id, changes, .. } => vec![HarnessEvent::ToolCall {
                session_id: thread_id,
                call_id: id,
                tool_name: "apply_patch".to_string(),
                arguments_json: changes.to_string(),
            }],
            ThreadItem::Reasoning {
                summary, content, ..
            } => {
                let text = summary
                    .into_iter()
                    .chain(content)
                    .collect::<Vec<_>>()
                    .join("\n");
                (!text.is_empty())
                    .then_some(HarnessEvent::ThoughtChunk {
                        session_id: thread_id,
                        text,
                    })
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        },
        ServerEvent::ItemCompleted {
            thread_id, item, ..
        } => match item {
            ThreadItem::AgentMessage { text, .. } => (!text.is_empty())
                .then_some(HarnessEvent::TokenChunk {
                    session_id: thread_id,
                    text,
                })
                .into_iter()
                .collect(),
            ThreadItem::Reasoning {
                summary, content, ..
            } => {
                let text = summary
                    .into_iter()
                    .chain(content)
                    .collect::<Vec<_>>()
                    .join("\n");
                (!text.is_empty())
                    .then_some(HarnessEvent::ThoughtChunk {
                        session_id: thread_id,
                        text,
                    })
                    .into_iter()
                    .collect()
            }
            ThreadItem::CommandExecution {
                id,
                aggregated_output,
                exit_code,
                status,
                ..
            } => vec![HarnessEvent::ToolResult {
                session_id: thread_id,
                call_id: id,
                output_text: aggregated_output.unwrap_or_default(),
                is_error: status == codex_client::ItemStatus::Failed
                    || exit_code.is_some_and(|code| code != 0),
                diff: None,
            }],
            ThreadItem::FileChange {
                id,
                status,
                changes,
            } => vec![HarnessEvent::ToolResult {
                session_id: thread_id,
                call_id: id,
                output_text: String::new(),
                is_error: status == codex_client::ItemStatus::Failed,
                diff: Some(format_changes(&changes)),
            }],
            ThreadItem::Plan { text, .. } => vec![HarnessEvent::PlanEntries {
                session_id: thread_id,
                entries: vec![PlanEntry {
                    content: text,
                    status: PlanEntryStatus::Completed,
                    priority: None,
                }],
            }],
            ThreadItem::UserMessage { .. } | ThreadItem::Other { .. } => Vec::new(),
        },
        ServerEvent::TurnCompleted(completed) => {
            let mut events = vec![HarnessEvent::TurnComplete {
                session_id: completed.thread_id,
            }];
            if completed.status == "failed" {
                events.push(HarnessEvent::Diagnostic {
                    kind: HarnessKind::Codex,
                    line: completed.error.unwrap_or_else(|| "turn failed".to_string()),
                });
            }
            events
        }
        ServerEvent::Unknown { .. } => Vec::new(),
    }
}

/// Render Codex `fileChange` payloads as a bounded unified diff.
fn format_changes(changes: &serde_json::Value) -> String {
    let Some(map) = changes.as_object() else {
        return changes.to_string();
    };
    let mut diff = String::new();
    for (path, change) in map {
        let kind = change
            .get("type")
            .or_else(|| change.get("kind"))
            .and_then(|kind| kind.as_str())
            .unwrap_or("update");
        diff.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
        if kind != "delete" {
            if let Some(content) = change
                .get("content")
                .or_else(|| change.get("newContent"))
                .and_then(|content| content.as_str())
            {
                for line in content.lines() {
                    diff.push('+');
                    diff.push_str(line);
                    diff.push('\n');
                }
            }
        }
        if kind == "delete" {
            diff.push_str("(deleted)\n");
        }
    }
    diff
}

fn decision_for(choice: ApprovalChoice) -> ApprovalDecision {
    match choice {
        ApprovalChoice::Once => ApprovalDecision::Accept,
        ApprovalChoice::Always => ApprovalDecision::AcceptForSession,
        ApprovalChoice::Deny => ApprovalDecision::Decline,
    }
}

#[async_trait]
impl HarnessAdapter for CodexAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Codex
    }

    fn instance(&self) -> &HarnessInstance {
        &self.instance
    }

    fn capabilities(&self) -> HarnessCapabilities {
        *self.capabilities.lock().unwrap()
    }

    fn events(&self) -> HarnessEventBus {
        self.bus.clone()
    }

    async fn connect(&self, workspace: &std::path::Path) -> Result<(), HarnessError> {
        let spec = self.instance.launch_spec()?.clone();
        spec.validate()?;
        *self.workspace.lock().unwrap() = Some(workspace.to_path_buf());
        let env: Vec<(String, String)> = spec
            .env
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let client = CodexClient::spawn(
            &spec.command,
            &spec.args,
            &env,
            Some(workspace),
            CodexClientConfig::default(),
        )
        .map_err(|err| HarnessError::Transport(err.to_string()))?;
        let info = client
            .initialize()
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;

        self.forward_events(client.subscribe_events());
        self.forward_approvals(client.subscribe_approvals());

        let bus = self.bus.clone();
        let mut closed = client.subscribe_closed();
        app_runtime().spawn(async move {
            let _ = closed.recv().await;
            bus.send(HarnessEvent::Disconnected {
                kind: HarnessKind::Codex,
                reason: "Codex app-server exited".to_string(),
            });
        });

        self.bus.send(HarnessEvent::Connected {
            kind: HarnessKind::Codex,
            server_name: info
                .user_agent
                .unwrap_or_else(|| "codex app-server".to_string()),
            server_version: info.platform_os.unwrap_or_default(),
        });
        *self.client.lock().unwrap() = Some(client);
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
        let client = self.client()?;
        let cwd = self.cwd(req.workspace)?;
        let thread = client
            .start_thread(ThreadStartParams {
                cwd: Some(cwd.to_string_lossy().to_string()),
                model: req.model,
                approval_policy: Some(req.mode.clone().unwrap_or_else(|| "on-request".to_string())),
                sandbox: None,
            })
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        Ok(SessionRef::new(self.instance.id.clone(), thread.thread_id))
    }

    async fn load_session(&self, id: &str) -> Result<SessionRef, HarnessError> {
        let thread = self
            .client()?
            .resume_thread(id)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        Ok(SessionRef::new(self.instance.id.clone(), thread.thread_id))
    }

    async fn fork_session(&self, session: &SessionRef) -> Result<SessionRef, HarnessError> {
        let thread = self
            .client()?
            .fork_thread(&session.native_session_id)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        Ok(SessionRef::new(self.instance.id.clone(), thread.thread_id))
    }

    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<(), HarnessError> {
        let client = self.client()?;
        let mut text = req.text;
        if !req.attachments.is_empty() {
            text.push_str("\n\nAttached files (read them as needed):");
            for path in &req.attachments {
                text.push_str("\n- ");
                text.push_str(path);
            }
        }
        // Subscribe before starting so a fast completion cannot be missed.
        let mut completions = client.subscribe_turn_completed();
        let thread_id = session.native_session_id.clone();
        let started = client
            .start_turn(&thread_id, &text, None, None)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        let turn_id = started.turn_id.clone();
        let completed = tokio::time::timeout(TURN_TIMEOUT, async {
            while let Some(completed) = completions.recv().await {
                if completed.thread_id == thread_id
                    && turn_id
                        .as_ref()
                        .map(|turn| completed.turn_id == *turn)
                        .unwrap_or(true)
                {
                    return Some(completed);
                }
            }
            None
        })
        .await
        .map_err(|_| HarnessError::Transport("Codex turn timed out".to_string()))?
        .ok_or_else(|| HarnessError::Transport("Codex connection closed mid-turn".to_string()))?;

        self.bus.send(HarnessEvent::TurnComplete {
            session_id: thread_id.clone(),
        });
        match completed.status.as_str() {
            "failed" => Err(HarnessError::Transport(
                completed
                    .error
                    .unwrap_or_else(|| "Codex turn failed".to_string()),
            )),
            _ => Ok(()),
        }
    }

    async fn cancel(&self, session: &SessionRef) -> Result<(), HarnessError> {
        self.client()?
            .interrupt(&session.native_session_id)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))
    }

    async fn respond_approval(&self, req: ApprovalResponse) -> Result<(), HarnessError> {
        let request_id: u64 = req
            .approval_id
            .parse()
            .map_err(|_| HarnessError::Protocol("non-numeric Codex approval id".to_string()))?;
        let known = self
            .approvals
            .lock()
            .unwrap()
            .remove(&req.approval_id)
            .is_some();
        if !known {
            return Err(HarnessError::Protocol(format!(
                "Codex approval {} is not pending",
                req.approval_id
            )));
        }
        self.client()?
            .respond_approval(request_id, decision_for(req.choice))
            .map_err(|err| HarnessError::Transport(err.to_string()))
    }

    async fn list_models(
        &self,
        _session: Option<&SessionRef>,
    ) -> Result<Vec<ModelEntry>, HarnessError> {
        let value = self
            .client()?
            .list_models()
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        let entries = value
            .get("models")
            .or_else(|| value.get("data"))
            .and_then(|models| models.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(entries
            .into_iter()
            .filter_map(|model| {
                let id = model
                    .get("id")
                    .or_else(|| model.get("model"))
                    .and_then(|id| id.as_str())?
                    .to_string();
                Some(ModelEntry {
                    name: model
                        .get("displayName")
                        .or_else(|| model.get("name"))
                        .and_then(|name| name.as_str())
                        .unwrap_or(&id)
                        .to_string(),
                    switchable: true,
                    context_limit: model.get("contextWindow").and_then(|limit| limit.as_u64()),
                    provider: Some("codex".to_string()),
                    id,
                })
            })
            .collect())
    }

    async fn shutdown(&self) -> Result<(), HarnessError> {
        if let Some(client) = self.client.lock().unwrap().take() {
            client.shutdown();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hex_harness::{HarnessInstanceId, LaunchSpec};
    use serde_json::json;

    fn adapter() -> CodexAdapter {
        CodexAdapter::new(HarnessInstance::new(
            HarnessInstanceId::new("codex"),
            HarnessKind::Codex,
            "Codex",
            LaunchSpec::binary("codex", vec!["app-server".to_string()]),
        ))
    }

    #[test]
    fn capabilities_match_codex_surfaces() {
        let caps = adapter().capabilities();
        assert!(caps.session_resume && caps.session_fork);
        // Nothing here implements review, a live model switch, or thread listing.
        assert!(!caps.review_mode && !caps.model_switching && !caps.session_list);
        assert!(!caps.teams && !caps.vault && !caps.offers_lease());
    }

    #[test]
    fn agent_messages_become_assistant_chunks_once() {
        let events = translate_event(ServerEvent::ItemCompleted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            item: ThreadItem::AgentMessage {
                id: "i1".into(),
                text: "hello".into(),
            },
        });
        assert_eq!(
            events,
            vec![HarnessEvent::TokenChunk {
                session_id: "th_1".into(),
                text: "hello".into()
            }]
        );
        // An empty message is not streamed.
        assert!(translate_event(ServerEvent::ItemCompleted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            item: ThreadItem::AgentMessage {
                id: "i2".into(),
                text: String::new()
            },
        })
        .is_empty());
    }

    #[test]
    fn command_items_map_to_tool_calls_and_results() {
        let started = translate_event(ServerEvent::ItemStarted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            item: ThreadItem::CommandExecution {
                id: "i2".into(),
                command: "cargo test".into(),
                aggregated_output: None,
                exit_code: None,
                status: codex_client::ItemStatus::InProgress,
            },
        });
        match &started[0] {
            HarnessEvent::ToolCall {
                tool_name,
                arguments_json,
                ..
            } => {
                assert_eq!(tool_name, "shell");
                assert!(arguments_json.contains("cargo test"));
            }
            other => panic!("unexpected {other:?}"),
        }

        let done = translate_event(ServerEvent::ItemCompleted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            item: ThreadItem::CommandExecution {
                id: "i2".into(),
                command: "cargo test".into(),
                aggregated_output: Some("ok".into()),
                exit_code: Some(1),
                status: codex_client::ItemStatus::Completed,
            },
        });
        match &done[0] {
            HarnessEvent::ToolResult {
                output_text,
                is_error,
                ..
            } => {
                assert_eq!(output_text, "ok");
                assert!(*is_error, "non-zero exit is an error surface");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn file_changes_carry_a_diff() {
        let events = translate_event(ServerEvent::ItemCompleted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            item: ThreadItem::FileChange {
                id: "i3".into(),
                status: codex_client::ItemStatus::Completed,
                changes: json!({ "src/lib.rs": { "type": "update", "content": "fn main() {}" } }),
            },
        });
        match &events[0] {
            HarnessEvent::ToolResult {
                diff: Some(diff), ..
            } => {
                assert!(diff.contains("--- a/src/lib.rs"));
                assert!(diff.contains("+fn main() {}"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn reasoning_maps_to_thoughts() {
        let events = translate_event(ServerEvent::ItemCompleted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            item: ThreadItem::Reasoning {
                id: "i4".into(),
                summary: vec!["check".into()],
                content: vec!["the tests".into()],
            },
        });
        match &events[0] {
            HarnessEvent::ThoughtChunk { text, .. } => assert_eq!(text, "check\nthe tests"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn failed_turns_emit_a_diagnostic() {
        let events = translate_event(ServerEvent::TurnCompleted(codex_client::TurnCompleted {
            thread_id: "th_1".into(),
            turn_id: "turn_1".into(),
            status: "failed".into(),
            error: Some("rate limited".into()),
        }));
        assert!(matches!(
            &events[0],
            HarnessEvent::TurnComplete { session_id } if session_id == "th_1"
        ));
        assert!(matches!(
            &events[1],
            HarnessEvent::Diagnostic { line, .. } if line == "rate limited"
        ));
    }

    #[test]
    fn approval_choices_map_to_codex_decisions() {
        assert_eq!(decision_for(ApprovalChoice::Once), ApprovalDecision::Accept);
        assert_eq!(
            decision_for(ApprovalChoice::Always),
            ApprovalDecision::AcceptForSession
        );
        assert_eq!(
            decision_for(ApprovalChoice::Deny),
            ApprovalDecision::Decline
        );
    }

    #[tokio::test]
    async fn disconnected_adapter_reports_not_connected() {
        let adapter = adapter();
        assert!(!adapter.is_connected());
        assert_eq!(
            adapter
                .new_session(NewSession::default())
                .await
                .unwrap_err(),
            HarnessError::NotConnected
        );
        assert!(adapter
            .cancel(&SessionRef::new("codex", "th_1"))
            .await
            .is_err());
    }
}
