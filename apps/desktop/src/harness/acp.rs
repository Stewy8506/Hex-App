//! Generic ACP adapter: translates a spec-pure Agent Client Protocol agent into
//! `HarnessEvent`s.
//!
//! Everything this adapter emits is what the agent actually sent. Absent
//! features are absent, not synthesized: no teams, no vault, no cloud, no
//! clarifications, no lease approvals. Capabilities are widened only by the
//! handshake.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use acp_client::{AcpClient, ClientConfig, PermissionOutcome, SessionUpdate, ToolCallStatus};
use async_trait::async_trait;
use hex_harness::{
    ApprovalChoice, ApprovalResponse, HarnessAdapter, HarnessCapabilities, HarnessError,
    HarnessEvent, HarnessEventBus, HarnessInstance, HarnessKind, ModelEntry, NewSession,
    PermissionOption, PlanEntry, PlanEntryStatus, PromptRequest, SessionRef,
};

use crate::chat::app_runtime;

/// Adapter for one configured ACP agent instance.
/// Marks a session failure caused by a missing sign-in.
const AUTH_REQUIRED: &str = "sign-in required";

/// Whether `err` came from an agent that wants the user to sign in first.
pub fn is_auth_required(err: &HarnessError) -> bool {
    err.detail().contains(AUTH_REQUIRED)
}

pub struct AcpAdapter {
    instance: HarnessInstance,
    client: Mutex<Option<AcpClient>>,
    workspace: Mutex<Option<PathBuf>>,
    capabilities: Mutex<HarnessCapabilities>,
    /// Model catalog advertised by the latest session response, if any.
    models: Mutex<Vec<ModelEntry>>,
    bus: HarnessEventBus,
    /// Permission options per outstanding request id, so an operator choice can
    /// be mapped onto a native option without widening authority.
    permission_options: std::sync::Arc<Mutex<HashMap<String, Vec<PermissionOption>>>>,
}

impl std::fmt::Debug for AcpAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpAdapter")
            .field("instance", &self.instance.id)
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl AcpAdapter {
    pub fn new(instance: HarnessInstance) -> Self {
        let capabilities = HarnessCapabilities::for_kind(instance.kind);
        Self {
            instance,
            client: Mutex::new(None),
            workspace: Mutex::new(None),
            capabilities: Mutex::new(capabilities),
            models: Mutex::new(Vec::new()),
            bus: HarnessEventBus::default(),
            permission_options: std::sync::Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn with_capabilities(mut self, capabilities: HarnessCapabilities) -> Self {
        self.capabilities = Mutex::new(capabilities);
        self
    }

    /// Latest stderr lines from the agent child, for diagnostics surfaces.
    pub fn stderr_tail(&self) -> Vec<String> {
        super::util::stderr_tail(&self.client, |client| client.stderr_tail())
    }

    fn client(&self) -> Result<AcpClient, HarnessError> {
        super::util::clone_client(&self.client)
    }

    /// Map a `session/new` failure, naming a missing sign-in plainly.
    fn session_error(&self, err: acp_client::AcpClientError) -> HarnessError {
        if err.is_auth_required() {
            return HarnessError::Transport(format!(
                "{AUTH_REQUIRED}: {} is not signed in ({err})",
                self.instance.name
            ));
        }
        HarnessError::Transport(err.to_string())
    }

    fn cwd(&self, requested: Option<String>) -> Result<PathBuf, HarnessError> {
        super::util::resolve_cwd(&self.workspace, requested, "no workspace for ACP session")
    }

    fn record_session_modes(&self, session_id: &str, modes: Option<acp_client::SessionModeState>) {
        let Some(modes) = modes else {
            return;
        };
        if !modes.available_modes.is_empty() {
            self.capabilities.lock().unwrap().modes = true;
        }
        self.bus.send(HarnessEvent::ModeOptions {
            session_id: session_id.to_string(),
            modes: modes
                .available_modes
                .into_iter()
                .map(|mode| hex_harness::ModeOption {
                    id: mode.id,
                    name: mode.name,
                    description: mode.description,
                })
                .collect(),
        });
    }

    /// Remember a session-advertised model catalog (Qoder sends one in
    /// `session/new`); listing is claimed only on that evidence.
    fn record_session_models(&self, models: Option<acp_client::SessionModelState>) {
        let Some(models) = models else {
            return;
        };
        if models.available_models.is_empty() {
            return;
        }
        let entries: Vec<ModelEntry> = models
            .available_models
            .into_iter()
            .map(|model| ModelEntry {
                id: model.model_id,
                name: model.name,
                provider: None,
                context_limit: None,
                switchable: false,
                description: model.description,
                ..Default::default()
            })
            .collect();
        self.capabilities.lock().unwrap().model_listing = true;
        *self.models.lock().unwrap() = entries;
    }

    /// Forward parsed updates into the harness event bus.
    fn forward_updates(
        &self,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<acp_client::SessionNotification>,
    ) {
        let bus = self.bus.clone();
        app_runtime().spawn(async move {
            while let Some(notification) = rx.recv().await {
                for event in translate_update(notification.session_id, notification.update) {
                    bus.send(event);
                }
            }
        });
    }

    /// Forward permission requests, remembering their native options.
    fn forward_permissions(
        &self,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<acp_client::client::PermissionRequested>,
    ) {
        let bus = self.bus.clone();
        let options = std::sync::Arc::clone(&self.permission_options);
        app_runtime().spawn(async move {
            while let Some(request) = rx.recv().await {
                let request_id = request.request_id.to_string();
                let native: Vec<PermissionOption> = request
                    .options
                    .iter()
                    .map(|option| PermissionOption {
                        option_id: option.option_id.clone(),
                        name: option.name.clone(),
                        kind: option.kind.clone(),
                    })
                    .collect();
                options
                    .lock()
                    .unwrap()
                    .insert(request_id.clone(), native.clone());
                let detail = request
                    .tool_call
                    .raw_input
                    .as_ref()
                    .map(|raw| truncate_json(raw, 600));
                bus.send(HarnessEvent::PermissionRequest {
                    session_id: request.session_id,
                    request_id,
                    title: request
                        .tool_call
                        .title
                        .clone()
                        .unwrap_or_else(|| "Permission requested".to_string()),
                    detail,
                    options: native,
                });
            }
        });
    }
}

fn truncate_json(value: &serde_json::Value, limit: usize) -> String {
    let text = value.to_string();
    if text.chars().count() <= limit {
        text
    } else {
        let truncated: String = text.chars().take(limit).collect();
        format!("{truncated}…")
    }
}

/// Map one ACP update onto zero or more normalized events.
fn translate_update(session_id: String, update: SessionUpdate) -> Vec<HarnessEvent> {
    match update {
        SessionUpdate::AgentMessageChunk { text } => (!text.is_empty())
            .then_some(HarnessEvent::TokenChunk { session_id, text })
            .into_iter()
            .collect(),
        SessionUpdate::AgentThoughtChunk { text } => (!text.is_empty())
            .then_some(HarnessEvent::ThoughtChunk { session_id, text })
            .into_iter()
            .collect(),
        SessionUpdate::ToolCall(call) => vec![HarnessEvent::ToolCall {
            session_id,
            call_id: call.tool_call_id.clone(),
            tool_name: call
                .name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| call.title.clone()),
            arguments_json: call
                .raw_input
                .as_ref()
                .map(|raw| truncate_json(raw, 4000))
                .unwrap_or_default(),
        }],
        SessionUpdate::ToolCallUpdate(update) => {
            let terminal = matches!(
                update.status,
                Some(ToolCallStatus::Completed) | Some(ToolCallStatus::Failed)
            );
            if terminal {
                let output = update
                    .raw_output
                    .as_ref()
                    .map(|raw| {
                        raw.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| truncate_json(raw, 4000))
                    })
                    .filter(|output| !output.is_empty())
                    .unwrap_or_else(|| update.text_output());
                vec![HarnessEvent::ToolResult {
                    session_id,
                    call_id: update.tool_call_id.clone(),
                    output_text: output,
                    is_error: update.status == Some(ToolCallStatus::Failed),
                    diff: update.diff(),
                }]
            } else {
                let title = update
                    .title
                    .clone()
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| "Tool call".to_string());
                vec![HarnessEvent::ToolCall {
                    session_id,
                    call_id: update.tool_call_id.clone(),
                    tool_name: update.name.clone().unwrap_or(title),
                    arguments_json: update
                        .raw_input
                        .as_ref()
                        .map(|raw| truncate_json(raw, 4000))
                        .unwrap_or_default(),
                }]
            }
        }
        SessionUpdate::Plan { entries } => vec![HarnessEvent::PlanEntries {
            session_id,
            entries: entries
                .into_iter()
                .map(|entry| PlanEntry {
                    content: entry.content,
                    status: match entry.status {
                        Some(acp_client::PlanEntryStatus::Completed) => PlanEntryStatus::Completed,
                        Some(acp_client::PlanEntryStatus::InProgress) => {
                            PlanEntryStatus::InProgress
                        }
                        Some(acp_client::PlanEntryStatus::Pending) | None => {
                            PlanEntryStatus::Pending
                        }
                        Some(acp_client::PlanEntryStatus::Unknown) => PlanEntryStatus::Pending,
                    },
                    priority: entry.priority.map(|priority| {
                        match priority {
                            acp_client::PlanEntryPriority::High => "high",
                            acp_client::PlanEntryPriority::Medium => "medium",
                            acp_client::PlanEntryPriority::Low => "low",
                            acp_client::PlanEntryPriority::Unknown => "medium",
                        }
                        .to_string()
                    }),
                })
                .collect(),
        }],
        SessionUpdate::SessionInfo { title: Some(title) } => {
            vec![HarnessEvent::SessionTitleUpdated { session_id, title }]
        }
        SessionUpdate::SessionInfo { title: None } => Vec::new(),
        SessionUpdate::CurrentMode { mode_id } => {
            vec![HarnessEvent::CurrentMode {
                session_id,
                mode_id,
            }]
        }
        SessionUpdate::Usage(usage) => vec![HarnessEvent::TurnUsage {
            session_id,
            input_tokens: usage.used,
            output_tokens: 0,
            model_id: None,
            context_limit: (usage.size > 0).then_some(usage.size),
        }],
        // Available commands and future variants are not modeled yet; dropping
        // them at the boundary is the protocol's extension rule.
        SessionUpdate::AvailableCommands { .. } | SessionUpdate::Unknown { .. } => Vec::new(),
        SessionUpdate::UserMessageChunk { .. } => Vec::new(),
    }
}

#[async_trait]
impl HarnessAdapter for AcpAdapter {
    fn kind(&self) -> HarnessKind {
        self.instance.kind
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
        let client = AcpClient::spawn(
            &spec.command,
            &spec.args,
            &env,
            Some(workspace),
            ClientConfig {
                client_info: acp_client::Implementation {
                    name: "HEX Desktop Cockpit".to_string(),
                    version: env!("CARGO_PKG_VERSION").to_string(),
                },
                ..ClientConfig::default()
            },
        )
        .map_err(|err| HarnessError::Transport(err.to_string()))?;

        let handshake = client
            .initialize()
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;

        let advertised = handshake.agent_capabilities.clone();
        {
            let mut capabilities = self.capabilities.lock().unwrap();
            *capabilities = HarnessCapabilities::for_kind(self.instance.kind).with_acp_advertised(
                advertised.load_session,
                advertised.prompt_capabilities.embedded_context,
                false,
                false,
            );
        }

        // No eager `authenticate`: ACP calls for it only after the agent
        // answers `auth_required`, and Qoder's `qodercli-login` method opens a
        // browser sign-in even when the CLI is already signed in. Sessions
        // report a missing sign-in through `session_error` instead.

        // One reader per stream; both feed the shared bus.
        self.forward_updates(client.subscribe_updates());
        self.forward_permissions(client.subscribe_permissions());

        let bus = self.bus.clone();
        let kind = self.instance.kind;
        let mut closed = client.subscribe_closed();
        app_runtime().spawn(async move {
            let _ = closed.recv().await;
            bus.send(HarnessEvent::Disconnected {
                kind,
                reason: "ACP agent exited".to_string(),
            });
        });

        let info = handshake.agent_info.clone().unwrap_or_default();
        self.bus.send(HarnessEvent::Connected {
            kind: self.instance.kind,
            server_name: if info.name.is_empty() {
                spec.command.clone()
            } else {
                info.name
            },
            server_version: info.version,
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
        // Transport first: a disconnected adapter reports NotConnected rather
        // than a misleading workspace error.
        let client = self.client()?;
        let cwd = self.cwd(req.workspace)?;
        let response = client
            .new_session(&cwd)
            .await
            .map_err(|err| self.session_error(err))?;
        self.record_session_modes(&response.session_id, response.modes);
        self.record_session_models(response.models);
        if let Some(mode) = req.mode.filter(|mode| !mode.trim().is_empty()) {
            // A stale mode id must not abort session creation: report it instead.
            if let Err(err) = client.set_mode(&response.session_id, &mode).await {
                self.bus.send(HarnessEvent::Diagnostic {
                    kind: self.instance.kind,
                    line: format!("Could not apply default mode `{mode}`: {err}"),
                });
            }
        }
        if let Some(model) = req.model.filter(|model| !model.trim().is_empty()) {
            if let Err(err) = client.set_model(&response.session_id, &model).await {
                self.bus.send(HarnessEvent::Diagnostic {
                    kind: self.instance.kind,
                    line: format!("Could not apply default model `{model}`: {err}"),
                });
            }
        }
        Ok(SessionRef::new(
            self.instance.id.clone(),
            response.session_id,
        ))
    }

    async fn set_mode(&self, session: &SessionRef, mode: &str) -> Result<(), HarnessError> {
        if !self.capabilities().modes {
            return Err(HarnessError::unsupported(
                "session/set_mode (agent advertised no modes)",
            ));
        }
        self.client()?
            .set_mode(&session.native_session_id, mode)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        self.bus.send(HarnessEvent::CurrentMode {
            session_id: session.native_session_id.clone(),
            mode_id: mode.to_string(),
        });
        Ok(())
    }

    async fn set_config_option(
        &self,
        session: &SessionRef,
        config_id: &str,
        value: serde_json::Value,
    ) -> Result<serde_json::Value, HarnessError> {
        // ACP agents may support config options even when not advertised in our
        // static capability snapshot; attempt the call and surface the agent error.
        let result = self
            .client()?
            .set_config_option(&session.native_session_id, config_id, value)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        if let Some(options) = result
            .get("configOptions")
            .cloned()
            .or_else(|| result.get("options").cloned())
        {
            self.bus.send(HarnessEvent::ConfigOptions {
                session_id: session.native_session_id.clone(),
                options,
            });
        }
        Ok(result)
    }

    async fn load_session(&self, id: &str) -> Result<SessionRef, HarnessError> {
        if !self.capabilities().session_resume {
            return Err(HarnessError::unsupported(
                "session/load (agent did not advertise loadSession)",
            ));
        }
        let cwd = self.cwd(None)?;
        let client = self.client()?;
        let response = client
            .load_session(id, &cwd)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))?;
        self.record_session_modes(&response.session_id, response.modes);
        self.record_session_models(response.models);
        if let Some(options) = response.config_options.clone() {
            self.bus.send(HarnessEvent::ConfigOptions {
                session_id: response.session_id.clone(),
                options,
            });
        }
        Ok(SessionRef::new(
            self.instance.id.clone(),
            response.session_id,
        ))
    }

    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<(), HarnessError> {
        let client = self.client()?;
        let mut prompt = vec![acp_client::ContentBlock::text(req.text)];
        if !req.attachments.is_empty() {
            let mut listing = String::from("Attached files (read them as needed):\n");
            for path in &req.attachments {
                listing.push_str("- ");
                listing.push_str(path);
                listing.push('\n');
            }
            prompt.push(acp_client::ContentBlock::text(listing));
        }
        let result = client
            .prompt_blocks(&session.native_session_id, prompt)
            .await;
        // The turn is over either way; streamed deltas already reached the feed.
        self.bus.send(HarnessEvent::TurnComplete {
            session_id: session.native_session_id.clone(),
        });
        result.map(|_| ()).map_err(|err| {
            self.bus.send(HarnessEvent::Diagnostic {
                kind: self.instance.kind,
                line: err.to_string(),
            });
            HarnessError::Transport(err.to_string())
        })
    }

    async fn cancel(&self, session: &SessionRef) -> Result<(), HarnessError> {
        self.client()?
            .cancel(&session.native_session_id)
            .await
            .map_err(|err| HarnessError::Transport(err.to_string()))
    }

    async fn respond_approval(&self, req: ApprovalResponse) -> Result<(), HarnessError> {
        let request_id: u64 = req
            .approval_id
            .parse()
            .map_err(|_| HarnessError::Protocol("non-numeric ACP permission id".to_string()))?;
        let options = self
            .permission_options
            .lock()
            .unwrap()
            .remove(&req.approval_id)
            .unwrap_or_default();
        let native = req
            .option_id
            .clone()
            .or_else(|| ApprovalResponse::select_native(&options, req.choice));
        let outcome = match native {
            Some(option_id) => PermissionOutcome::Selected { option_id },
            // No rejecting option and no operator choice: cancel rather than
            // silently widening authority.
            None => PermissionOutcome::Cancelled,
        };
        let client = self.client()?;
        client
            .respond_permission(request_id, outcome)
            .map_err(|err| HarnessError::Transport(err.to_string()))
    }

    async fn list_models(
        &self,
        _session: Option<&SessionRef>,
    ) -> Result<Vec<ModelEntry>, HarnessError> {
        // ACP v1 has no catalog RPC; agents like Qoder advertise models in the
        // session response, so the catalog exists once a session has started.
        let models = self.models.lock().unwrap().clone();
        if !models.is_empty() {
            return Ok(models);
        }
        // OpenCode lists its models on the command line before any session.
        if let Some(command) = crate::harness::opencode::opencode_command(&self.instance) {
            let env: Vec<(String, String)> = self
                .instance
                .launch_spec()
                .map(|spec| {
                    spec.env
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let models = crate::harness::opencode::opencode_model_catalog(&command, &env).await?;
            if !models.is_empty() {
                return Ok(models);
            }
            return Err(HarnessError::unsupported(
                "model catalog (OpenCode has no connected providers; run `opencode auth login`)",
            ));
        }
        // Agents like Qoder advertise models only in `session/new`, so open a
        // session just to read them. It sees no prompt and is never shown.
        let client = self.client()?;
        let cwd = self.cwd(None)?;
        let response = client
            .new_session(&cwd)
            .await
            .map_err(|err| self.session_error(err))?;
        self.record_session_models(response.models);
        let models = self
            .models
            .lock()
            .map(|models| models.clone())
            .unwrap_or_default();
        if models.is_empty() {
            return Err(HarnessError::unsupported(
                "model catalog (agent advertised no models)",
            ));
        }
        Ok(models)
    }

    async fn shutdown(&self) -> Result<(), HarnessError> {
        if let Some(client) = self.client.lock().unwrap().take() {
            client.shutdown();
        }
        Ok(())
    }
}

/// Map an operator approval choice onto ACP permission option kinds. Exposed for
/// tests and for capability-gated UI copy.
pub fn preferred_kinds(choice: ApprovalChoice) -> &'static [&'static str] {
    match choice {
        ApprovalChoice::Once => &["allow_once", "allow"],
        ApprovalChoice::Always => &["allow_always", "allow_once", "allow"],
        ApprovalChoice::Deny => &["reject_once", "reject", "deny"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hex_harness::{HarnessInstanceId, LaunchSpec};

    fn adapter() -> AcpAdapter {
        AcpAdapter::new(HarnessInstance::new(
            HarnessInstanceId::new("test-acp"),
            HarnessKind::Acp,
            "Test ACP",
            LaunchSpec::binary("true", vec![]),
        ))
    }

    #[test]
    fn generic_acp_adapter_claims_no_hex_surfaces() {
        let adapter = adapter();
        assert_eq!(adapter.kind(), HarnessKind::Acp);
        let caps = adapter.capabilities();
        assert!(!caps.hex_workspaces());
        assert!(!caps.clarification);
        assert!(!caps.offers_lease());
        assert!(caps.streaming_text);
    }

    #[test]
    fn qoder_instance_keeps_its_kind_and_auth_capability() {
        let adapter = AcpAdapter::new(HarnessInstance::new(
            HarnessInstanceId::new("qoder"),
            HarnessKind::Qoder,
            "Qoder",
            LaunchSpec::binary("qodercli", vec!["--acp".to_string()]),
        ));
        assert_eq!(adapter.kind(), HarnessKind::Qoder);
        assert!(adapter.capabilities().auth_status);
        assert!(!adapter.capabilities().hex_workspaces());
    }

    #[test]
    fn session_advertised_models_widen_listing_only() {
        let adapter = adapter();
        adapter.record_session_models(Some(acp_client::SessionModelState {
            available_models: vec![acp_client::ModelInfo {
                model_id: "auto".into(),
                name: "Auto".into(),
                description: None,
            }],
            current_model_id: Some("auto".into()),
        }));
        assert!(adapter.capabilities().model_listing);
        assert!(!adapter.capabilities().model_switching);
        assert_eq!(adapter.models.lock().unwrap().len(), 1);
        adapter.record_session_models(None);
        assert_eq!(
            adapter.models.lock().unwrap().len(),
            1,
            "absence never narrows"
        );
    }

    #[test]
    fn text_and_thought_chunks_translate_only_when_non_empty() {
        let events = translate_update(
            "s1".into(),
            SessionUpdate::AgentMessageChunk { text: "hi".into() },
        );
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], HarnessEvent::TokenChunk { text, .. } if text == "hi"));
        assert!(translate_update(
            "s1".into(),
            SessionUpdate::AgentMessageChunk {
                text: String::new()
            }
        )
        .is_empty());
        assert!(matches!(
            &translate_update(
                "s1".into(),
                SessionUpdate::AgentThoughtChunk { text: "why".into() }
            )[0],
            HarnessEvent::ThoughtChunk { .. }
        ));
    }

    #[test]
    fn tool_updates_become_results_only_when_terminal() {
        let update: acp_client::ToolCallUpdate = serde_json::from_value(serde_json::json!({
            "toolCallId": "t1",
            "status": "in_progress",
            "title": "Reading"
        }))
        .unwrap();
        assert!(matches!(
            &translate_update("s1".into(), SessionUpdate::ToolCallUpdate(Box::new(update)))[0],
            HarnessEvent::ToolCall { tool_name, .. } if tool_name == "Reading"
        ));

        let done: acp_client::ToolCallUpdate = serde_json::from_value(serde_json::json!({
            "toolCallId": "t1",
            "status": "completed",
            "rawOutput": { "stdout": "ok" }
        }))
        .unwrap();
        match &translate_update("s1".into(), SessionUpdate::ToolCallUpdate(Box::new(done)))[0] {
            HarnessEvent::ToolResult {
                call_id,
                output_text,
                is_error,
                ..
            } => {
                assert_eq!(call_id, "t1");
                assert!(output_text.contains("ok"));
                assert!(!is_error);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn acp_plan_maps_to_neutral_plan_entries() {
        let update = serde_json::json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "a", "status": "completed", "priority": "high" },
                { "content": "b", "status": "in_progress" }
            ]
        });
        let events = translate_update("s1".into(), acp_client::SessionUpdate::parse(&update));
        match &events[0] {
            HarnessEvent::PlanEntries { entries, .. } => {
                assert_eq!(entries[0].status, PlanEntryStatus::Completed);
                assert_eq!(entries[0].priority.as_deref(), Some("high"));
                assert_eq!(entries[1].status, PlanEntryStatus::InProgress);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn usage_and_titles_reach_the_cockpit() {
        let usage = translate_update(
            "s1".into(),
            SessionUpdate::Usage(acp_client::UsageUpdate {
                used: 10,
                size: 200,
                cost: None,
            }),
        );
        assert!(matches!(
            &usage[0],
            HarnessEvent::TurnUsage {
                input_tokens: 10,
                context_limit: Some(200),
                ..
            }
        ));
        let title = translate_update(
            "s1".into(),
            SessionUpdate::SessionInfo {
                title: Some("Refactor".into()),
            },
        );
        assert!(matches!(
            &title[0],
            HarnessEvent::SessionTitleUpdated { title, .. } if title == "Refactor"
        ));
    }

    #[test]
    fn unmodeled_updates_are_dropped_at_the_boundary() {
        assert!(
            translate_update("s1".into(), SessionUpdate::Unknown { kind: "x".into() }).is_empty()
        );
        assert!(translate_update(
            "s1".into(),
            SessionUpdate::AvailableCommands { commands: vec![] }
        )
        .is_empty());
    }

    #[test]
    fn approval_choice_kinds_never_widen_authority() {
        assert_eq!(preferred_kinds(ApprovalChoice::Once)[0], "allow_once");
        assert_eq!(preferred_kinds(ApprovalChoice::Always)[0], "allow_always");
        assert_eq!(preferred_kinds(ApprovalChoice::Deny)[0], "reject_once");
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
            .respond_approval(ApprovalResponse::once("1"))
            .await
            .is_err());
        assert!(adapter.list_models(None).await.is_err());
    }
}
