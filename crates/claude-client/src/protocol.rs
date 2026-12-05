//! Typed views over Claude Code's stream-json lines.
//!
//! The CLI evolves; unknown fields are ignored and unknown block/message types
//! degrade to `Unknown` instead of failing the stream.

use serde::Deserialize;
use serde_json::Value;

/// One configured MCP server entry in Claude Code's `system/init` handshake.
/// Older builds emitted bare server names; current builds emit objects with
/// `name` and `status`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum McpServerStatus {
    Name(String),
    Entry {
        name: String,
        #[serde(default)]
        status: Option<String>,
    },
}

/// `system` / `subtype: "init"`: the session handshake.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SessionInit {
    pub session_id: String,
    #[serde(default)]
    pub model: Option<String>,
    /// `default`, `acceptEdits`, `plan`, `dontAsk`, `bypassPermissions`, …
    #[serde(default, rename = "permissionMode")]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerStatus>,
    #[serde(default, rename = "claude_code_version")]
    pub version: Option<String>,
}

/// One content block of an assistant or (synthetic) user message.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    Thinking {
        #[serde(default)]
        thinking: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        content: Value,
        #[serde(default)]
        is_error: bool,
    },
    #[serde(other)]
    Unknown,
}

impl ContentBlock {
    /// Flatten a tool_result payload into text for the cockpit.
    pub fn tool_result_text(content: &Value) -> String {
        match content {
            Value::String(text) => text.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }
}

/// The CLI's `result` line: one turn terminated.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ClaudeResult {
    /// `success`, `error_max_turns`, `error_during_execution`, …
    #[serde(default)]
    pub subtype: String,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub total_cost_usd: Option<f64>,
    #[serde(default)]
    pub num_turns: Option<u64>,
    #[serde(default)]
    pub stop_reason: Option<String>,
}

impl ClaudeResult {
    /// Short human-readable failure text, when the turn failed.
    pub fn error_text(&self) -> Option<String> {
        if !self.is_error && self.subtype.starts_with("success") {
            return None;
        }
        Some(
            self.result
                .clone()
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| self.subtype.clone()),
        )
    }
}

/// A `can_use_tool` control request awaiting the operator.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudePermissionRequest {
    pub request_id: String,
    pub tool_name: String,
    pub input: Value,
    pub description: Option<String>,
    /// CLI permission suggestions (rule/mode proposals); forwarded verbatim so
    /// the UI can show them without this crate interpreting them.
    pub suggestions: Value,
}

impl ClaudePermissionRequest {
    /// Best-effort one-line command/argument summary for the approval card.
    pub fn summary(&self) -> String {
        for key in ["command", "file_path", "path", "url", "pattern", "query"] {
            if let Some(value) = self.input.get(key).and_then(Value::as_str) {
                return value.to_string();
            }
        }
        self.description
            .clone()
            .unwrap_or_else(|| self.tool_name.clone())
    }
}

/// Decoded stdout traffic.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    SessionStarted(SessionInit),
    /// Complete assistant text (only used when partial messages are off).
    AssistantText {
        text: String,
    },
    AssistantThinking {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: Value,
        is_error: bool,
    },
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    Result(ClaudeResult),
    PermissionRequest(ClaudePermissionRequest),
    /// CLI status/error system lines and other non-fatal chatter.
    Diagnostic {
        line: String,
    },
    Unknown,
}
