//! ACP v1 wire types.
//!
//! Field names follow the published schema (`camelCase`, with `_meta` and
//! extension fields tolerated). Unknown session-update discriminators are
//! reported as [`SessionUpdate::Unknown`] so the caller can ignore them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Protocol version this client requests.
pub const PROTOCOL_VERSION: u16 = 1;

/// `Implementation` — client/agent identity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Implementation {
    pub name: String,
    pub version: String,
}

/// Alias matching the wire name.
pub type ClientInfo = Implementation;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FsCapabilities {
    pub read_text_file: bool,
    pub write_text_file: bool,
}

/// Filesystem/terminal capabilities the client advertises. HEX advertises none
/// of them, so agents perform their own file and shell work.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClientCapabilities {
    pub fs: FsCapabilities,
    pub terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeRequest {
    pub protocol_version: u16,
    #[serde(default)]
    pub client_capabilities: ClientCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_info: Option<Implementation>,
}

impl Default for InitializeRequest {
    fn default() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            client_capabilities: ClientCapabilities::default(),
            client_info: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptCapabilities {
    pub image: bool,
    pub audio: bool,
    pub embedded_context: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentCapabilities {
    /// The agent supports `session/load` for existing sessions.
    pub load_session: bool,
    pub prompt_capabilities: PromptCapabilities,
    /// Opaque session-lifecycle capabilities (list/resume/close/…).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub session_capabilities: Value,
}

impl AgentCapabilities {
    /// The agent advertises a named session capability block.
    pub fn advertises(&self, key: &str) -> bool {
        self.session_capabilities
            .get(key)
            .map(|value| !value.is_null() && value != &Value::Bool(false))
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResponse {
    pub protocol_version: u16,
    #[serde(default)]
    pub agent_capabilities: AgentCapabilities,
    #[serde(default)]
    pub agent_info: Option<Implementation>,
    #[serde(default)]
    pub auth_methods: Vec<AuthMethod>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticateRequest {
    pub method_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionRequest {
    pub cwd: String,
    #[serde(default)]
    pub mcp_servers: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMode {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModeState {
    pub current_mode_id: String,
    #[serde(default)]
    pub available_modes: Vec<SessionMode>,
}

/// One model an agent offers for its sessions (Qoder advertises these in
/// `session/new`; spec-pure agents may omit the block entirely).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelInfo {
    pub model_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionModelState {
    #[serde(default)]
    pub available_models: Vec<ModelInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_model_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionResponse {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<SessionModeState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<SessionModelState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_options: Option<Value>,
}

/// One prompt content block. `type: "text"` is the only kind HEX sends; other
/// kinds round-trip through `extra` untouched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".to_string(),
            text: Some(text.into()),
            extra: serde_json::Map::new(),
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptRequest {
    pub session_id: String,
    pub prompt: Vec<ContentBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptResponse {
    #[serde(default)]
    pub stop_reason: Option<StopReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallLocation {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolCallContent {
    Content {
        content: ContentBlock,
    },
    #[serde(rename_all = "camelCase")]
    Diff {
        path: String,
        #[serde(default)]
        old_text: Option<String>,
        #[serde(default)]
        new_text: String,
    },
    Terminal {
        #[serde(rename = "terminalId")]
        terminal_id: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolCall {
    pub tool_call_id: String,
    pub title: String,
    pub kind: Option<String>,
    pub status: Option<ToolCallStatus>,
    pub content: Option<Vec<ToolCallContent>>,
    pub locations: Option<Vec<ToolCallLocation>>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
    pub name: Option<String>,
}

impl ToolCall {
    /// Concatenated text content blocks, for the tool card's body.
    pub fn text_output(&self) -> String {
        let Some(content) = self.content.as_ref() else {
            return String::new();
        };
        let mut text = String::new();
        for item in content {
            if let ToolCallContent::Content { content } = item {
                if let Some(chunk) = content.as_text() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(chunk);
                }
            }
        }
        text
    }

    /// First bounded diff supplied with the call, formatted as a unified diff.
    pub fn diff(&self) -> Option<String> {
        let content = self.content.as_ref()?;
        for item in content {
            if let ToolCallContent::Diff {
                path,
                old_text,
                new_text,
            } = item
            {
                return Some(format_diff(path, old_text.as_deref(), new_text));
            }
        }
        None
    }
}

/// All-optional update to an existing tool call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolCallUpdate {
    pub tool_call_id: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub status: Option<ToolCallStatus>,
    pub content: Option<Vec<ToolCallContent>>,
    pub locations: Option<Vec<ToolCallLocation>>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
    pub name: Option<String>,
}

impl ToolCallUpdate {
    /// Fold the update's content into a stable text body.
    pub fn text_output(&self) -> String {
        self.as_tool_call().text_output()
    }

    pub fn diff(&self) -> Option<String> {
        self.as_tool_call().diff()
    }

    fn as_tool_call(&self) -> ToolCall {
        ToolCall {
            tool_call_id: self.tool_call_id.clone(),
            title: self.title.clone().unwrap_or_default(),
            kind: self.kind.clone(),
            status: self.status,
            content: self.content.clone(),
            locations: self.locations.clone(),
            raw_input: self.raw_input.clone(),
            raw_output: self.raw_output.clone(),
            name: self.name.clone(),
        }
    }
}

fn format_diff(path: &str, old_text: Option<&str>, new_text: &str) -> String {
    let mut diff = String::new();
    diff.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
    if let Some(old) = old_text {
        for line in old.lines() {
            diff.push('-');
            diff.push_str(line);
            diff.push('\n');
        }
    }
    for line in new_text.lines() {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    diff
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryPriority {
    High,
    Medium,
    Low,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryStatus {
    Pending,
    InProgress,
    Completed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub content: String,
    #[serde(default)]
    pub priority: Option<PlanEntryPriority>,
    #[serde(default)]
    pub status: Option<PlanEntryStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableCommand {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub input: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageUpdate {
    pub used: u64,
    pub size: u64,
    #[serde(default)]
    pub cost: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    /// `allow_once`, `allow_always`, `reject_once`, `reject_always`, or a
    /// future kind this client preserves verbatim.
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestPermissionRequest {
    pub session_id: String,
    pub tool_call: ToolCallUpdate,
    pub options: Vec<PermissionOption>,
}

/// The client's answer to `session/request_permission`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PermissionOutcome {
    Selected {
        #[serde(rename = "optionId")]
        option_id: String,
    },
    Cancelled,
}

/// A parsed `session/update` notification.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionUpdate {
    UserMessageChunk {
        text: String,
    },
    AgentMessageChunk {
        text: String,
    },
    AgentThoughtChunk {
        text: String,
    },
    ToolCall(Box<ToolCall>),
    ToolCallUpdate(Box<ToolCallUpdate>),
    Plan {
        entries: Vec<PlanEntry>,
    },
    AvailableCommands {
        commands: Vec<AvailableCommand>,
    },
    CurrentMode {
        mode_id: String,
    },
    SessionInfo {
        title: Option<String>,
    },
    Usage(UsageUpdate),
    /// A variant this build does not render. Ignored, never guessed at.
    Unknown {
        kind: String,
    },
}

impl SessionUpdate {
    /// Parse from the raw `update` object. Malformed known variants degrade to
    /// `Unknown` so one bad notification cannot kill the reader loop.
    pub fn parse(value: &Value) -> Self {
        let Some(kind) = value.get("sessionUpdate").and_then(Value::as_str) else {
            return Self::Unknown {
                kind: String::new(),
            };
        };
        let text = |value: &Value| -> String {
            value
                .get("content")
                .and_then(|content| content.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        match kind {
            "user_message_chunk" => Self::UserMessageChunk { text: text(value) },
            "agent_message_chunk" => Self::AgentMessageChunk { text: text(value) },
            "agent_thought_chunk" => Self::AgentThoughtChunk { text: text(value) },
            "tool_call" => match serde_json::from_value::<ToolCall>(value.clone()) {
                Ok(call) => Self::ToolCall(Box::new(call)),
                Err(_) => Self::Unknown {
                    kind: kind.to_string(),
                },
            },
            "tool_call_update" => match serde_json::from_value::<ToolCallUpdate>(value.clone()) {
                Ok(update) => Self::ToolCallUpdate(Box::new(update)),
                Err(_) => Self::Unknown {
                    kind: kind.to_string(),
                },
            },
            "plan" => {
                let entries = value
                    .get("entries")
                    .cloned()
                    .and_then(|entries| serde_json::from_value::<Vec<PlanEntry>>(entries).ok())
                    .unwrap_or_default();
                Self::Plan { entries }
            }
            "available_commands_update" => {
                let commands = value
                    .get("availableCommands")
                    .cloned()
                    .and_then(|commands| {
                        serde_json::from_value::<Vec<AvailableCommand>>(commands).ok()
                    })
                    .unwrap_or_default();
                Self::AvailableCommands { commands }
            }
            "current_mode_update" => Self::CurrentMode {
                mode_id: value
                    .get("currentModeId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            "session_info_update" => Self::SessionInfo {
                title: value
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|title| !title.trim().is_empty())
                    .map(|title| title.to_string()),
            },
            "usage_update" => {
                let used = value.get("used").and_then(Value::as_u64).unwrap_or(0);
                let size = value.get("size").and_then(Value::as_u64).unwrap_or(0);
                Self::Usage(UsageUpdate {
                    used,
                    size,
                    cost: value.get("cost").cloned().filter(|cost| !cost.is_null()),
                })
            }
            other => Self::Unknown {
                kind: other.to_string(),
            },
        }
    }
}

/// A decoded `session/update` notification.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionNotification {
    pub session_id: String,
    pub update: SessionUpdate,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_streamed_text_and_thoughts() {
        let update = serde_json::json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "hi" }
        });
        assert_eq!(
            SessionUpdate::parse(&update),
            SessionUpdate::AgentMessageChunk { text: "hi".into() }
        );
        let thought = serde_json::json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": "hmm" }
        });
        assert_eq!(
            SessionUpdate::parse(&thought),
            SessionUpdate::AgentThoughtChunk { text: "hmm".into() }
        );
    }

    #[test]
    fn parses_qoder_session_modes_and_models() {
        let response: NewSessionResponse = serde_json::from_value(serde_json::json!({
            "sessionId": "s1",
            "modes": {
                "availableModes": [
                    { "id": "default", "name": "Default", "description": "Prompts for approval" },
                    { "id": "acceptEdits", "name": "Accept Edits" }
                ],
                "currentModeId": "default"
            },
            "models": {
                "availableModels": [
                    { "modelId": "auto", "name": "Auto (default)", "description": "Vision" },
                    { "modelId": "efficient", "name": "Efficient" }
                ],
                "currentModelId": "auto"
            }
        }))
        .unwrap();
        assert_eq!(response.modes.unwrap().available_modes.len(), 2);
        let models = response.models.unwrap();
        assert_eq!(models.current_model_id.as_deref(), Some("auto"));
        assert_eq!(models.available_models[0].model_id, "auto");

        let bare: NewSessionResponse =
            serde_json::from_value(serde_json::json!({ "sessionId": "s2" })).unwrap();
        assert!(bare.modes.is_none() && bare.models.is_none());
    }

    #[test]
    fn unknown_variants_are_ignored_not_guessed() {
        let update = serde_json::json!({ "sessionUpdate": "plan_update", "planId": "p" });
        assert_eq!(
            SessionUpdate::parse(&update),
            SessionUpdate::Unknown {
                kind: "plan_update".into()
            }
        );
    }

    #[test]
    fn parses_plan_entries_with_unknown_status() {
        let update = serde_json::json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "read", "priority": "high", "status": "completed" },
                { "content": "write", "status": "weird_new_status" }
            ]
        });
        match SessionUpdate::parse(&update) {
            SessionUpdate::Plan { entries } => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].status, Some(PlanEntryStatus::Completed));
                assert_eq!(entries[1].status, Some(PlanEntryStatus::Unknown));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn tool_call_diff_and_output_are_extracted() {
        let call: ToolCall = serde_json::from_value(serde_json::json!({
            "toolCallId": "t1",
            "title": "Edit file",
            "kind": "edit",
            "status": "completed",
            "content": [
                { "type": "content", "content": { "type": "text", "text": "done" } },
                { "type": "diff", "path": "src/lib.rs", "oldText": "a\n", "newText": "b\n" }
            ]
        }))
        .unwrap();
        assert_eq!(call.text_output(), "done");
        let diff = call.diff().unwrap();
        assert!(diff.contains("--- a/src/lib.rs"));
        assert!(diff.contains("-a"));
        assert!(diff.contains("+b"));
        assert_eq!(call.status, Some(ToolCallStatus::Completed));
    }

    #[test]
    fn permission_outcome_serializes_to_the_schema_shape() {
        let selected = serde_json::to_value(PermissionOutcome::Selected {
            option_id: "allow-once".into(),
        })
        .unwrap();
        assert_eq!(
            selected,
            serde_json::json!({ "outcome": "selected", "optionId": "allow-once" })
        );
        let cancelled = serde_json::to_value(PermissionOutcome::Cancelled).unwrap();
        assert_eq!(cancelled, serde_json::json!({ "outcome": "cancelled" }));
    }

    #[test]
    fn initialize_defaults_to_v1_with_no_client_fs_capabilities() {
        let request = InitializeRequest::default();
        assert_eq!(request.protocol_version, PROTOCOL_VERSION);
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["protocolVersion"], 1);
        assert_eq!(value["clientCapabilities"]["fs"]["readTextFile"], false);
        assert_eq!(value["clientCapabilities"]["terminal"], false);
    }

    #[test]
    fn agent_capabilities_read_load_session_and_session_blocks() {
        let caps: AgentCapabilities = serde_json::from_value(serde_json::json!({
            "loadSession": true,
            "promptCapabilities": { "image": false, "embeddedContext": true },
            "sessionCapabilities": { "list": {}, "resume": {} }
        }))
        .unwrap();
        assert!(caps.load_session);
        assert!(caps.prompt_capabilities.embedded_context);
        assert!(caps.advertises("list"));
        assert!(!caps.advertises("close"));
    }

    #[test]
    fn usage_update_drives_the_context_gauge() {
        let update = serde_json::json!({
            "sessionUpdate": "usage_update", "used": 12, "size": 200
        });
        assert_eq!(
            SessionUpdate::parse(&update),
            SessionUpdate::Usage(UsageUpdate {
                used: 12,
                size: 200,
                cost: None
            })
        );
    }

    #[test]
    fn stop_reason_round_trips_with_unknown_fallback() {
        let reason: StopReason = serde_json::from_value(serde_json::json!("end_turn")).unwrap();
        assert_eq!(reason, StopReason::EndTurn);
        let reason: StopReason = serde_json::from_value(serde_json::json!("brand_new")).unwrap();
        assert_eq!(reason, StopReason::Unknown);
    }
}
