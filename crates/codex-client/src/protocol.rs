//! Codex app-server method names, params, and tolerant event parsing.

use serde_json::{json, Value};

pub const METHOD_INITIALIZE: &str = "initialize";
pub const METHOD_THREAD_START: &str = "thread/start";
pub const METHOD_THREAD_RESUME: &str = "thread/resume";
pub const METHOD_THREAD_FORK: &str = "thread/fork";
pub const METHOD_THREAD_LIST: &str = "thread/list";
pub const METHOD_TURN_START: &str = "turn/start";
pub const METHOD_TURN_INTERRUPT: &str = "turn/interrupt";
pub const METHOD_MODEL_LIST: &str = "model/list";
pub const METHOD_REVIEW_START: &str = "review/start";

pub const NOTIFY_THREAD_STARTED: &str = "thread/started";
pub const NOTIFY_TURN_STARTED: &str = "turn/started";
pub const NOTIFY_TURN_COMPLETED: &str = "turn/completed";
pub const NOTIFY_ITEM_STARTED: &str = "item/started";
pub const NOTIFY_ITEM_COMPLETED: &str = "item/completed";

pub const REQUEST_EXEC_APPROVAL: &str = "execCommandApproval";
pub const REQUEST_PATCH_APPROVAL: &str = "applyPatchApproval";

/// `initialize` response fields we surface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InitializeResponse {
    pub user_agent: Option<String>,
    pub codex_home: Option<String>,
    pub platform_family: Option<String>,
    pub platform_os: Option<String>,
}

impl InitializeResponse {
    pub fn parse(value: &Value) -> Self {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Self {
            user_agent: text("userAgent"),
            codex_home: text("codexHome"),
            platform_family: text("platformFamily"),
            platform_os: text("platformOs"),
        }
    }
}

/// `thread/start` request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadStartParams {
    pub cwd: Option<String>,
    pub model: Option<String>,
    /// `untrusted` | `on-failure` | `on-request` | `never`.
    pub approval_policy: Option<String>,
    /// `read-only` | `workspace-write` | `danger-full-access`.
    pub sandbox: Option<String>,
}

impl ThreadStartParams {
    pub fn to_json(&self) -> Value {
        let mut value = json!({});
        let map = value.as_object_mut().expect("object");
        if let Some(cwd) = &self.cwd {
            map.insert("cwd".into(), json!(cwd));
        }
        if let Some(model) = &self.model {
            map.insert("model".into(), json!(model));
        }
        if let Some(policy) = &self.approval_policy {
            map.insert("approvalPolicy".into(), json!(policy));
        }
        if let Some(sandbox) = &self.sandbox {
            map.insert("sandbox".into(), json!(sandbox));
        }
        value
    }
}

/// `thread/start` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadStartResponse {
    pub thread_id: String,
    pub model: Option<String>,
    pub approval_policy: Option<String>,
}

impl ThreadStartResponse {
    pub fn parse(value: &Value) -> Option<Self> {
        let thread_id = value
            .get("thread")
            .and_then(|thread| thread.get("id"))
            .and_then(Value::as_str)
            .or_else(|| value.get("threadId").and_then(Value::as_str))?
            .to_string();
        Some(Self {
            thread_id,
            model: value
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string),
            approval_policy: value
                .get("approvalPolicy")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

/// `turn/start` response: the turn is accepted, not finished.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnStartResponse {
    pub turn_id: Option<String>,
    pub status: Option<String>,
}

impl TurnStartResponse {
    pub fn parse(value: &Value) -> Self {
        let turn = value.get("turn");
        Self {
            turn_id: turn
                .and_then(|turn| turn.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string),
            status: turn
                .and_then(|turn| turn.get("status"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// `turn/completed` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnCompleted {
    pub thread_id: String,
    pub turn_id: String,
    pub status: String,
    pub error: Option<String>,
}

impl TurnCompleted {
    pub fn parse(params: &Value) -> Option<Self> {
        let turn = params.get("turn")?;
        Some(Self {
            thread_id: params.get("threadId")?.as_str()?.to_string(),
            turn_id: turn.get("id")?.as_str()?.to_string(),
            status: turn
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
            error: turn
                .get("error")
                .and_then(|error| {
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .or_else(|| error.as_str())
                })
                .map(str::to_string),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    InProgress,
    Completed,
    Failed,
    Declined,
    Unknown,
}

impl ItemStatus {
    pub fn parse(value: Option<&Value>) -> Self {
        match value.and_then(Value::as_str) {
            Some("inProgress") | Some("in_progress") | Some("running") => Self::InProgress,
            Some("completed") | Some("complete") => Self::Completed,
            Some("failed") | Some("error") => Self::Failed,
            Some("declined") | Some("cancelled") => Self::Declined,
            _ => Self::Unknown,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Declined)
    }
}

/// One typed thread item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadItem {
    AgentMessage {
        id: String,
        text: String,
    },
    Reasoning {
        id: String,
        summary: Vec<String>,
        content: Vec<String>,
    },
    UserMessage {
        id: String,
        text: String,
    },
    CommandExecution {
        id: String,
        command: String,
        aggregated_output: Option<String>,
        exit_code: Option<i64>,
        status: ItemStatus,
    },
    FileChange {
        id: String,
        status: ItemStatus,
        changes: Value,
    },
    Plan {
        id: String,
        text: String,
    },
    /// A typed item this build does not render yet.
    Other {
        id: String,
        kind: String,
        status: ItemStatus,
        raw: Value,
    },
}

impl ThreadItem {
    pub fn id(&self) -> &str {
        match self {
            Self::AgentMessage { id, .. }
            | Self::Reasoning { id, .. }
            | Self::UserMessage { id, .. }
            | Self::CommandExecution { id, .. }
            | Self::FileChange { id, .. }
            | Self::Plan { id, .. }
            | Self::Other { id, .. } => id,
        }
    }

    pub fn status(&self) -> ItemStatus {
        match self {
            Self::CommandExecution { status, .. }
            | Self::FileChange { status, .. }
            | Self::Other { status, .. } => *status,
            _ => ItemStatus::Unknown,
        }
    }

    /// Parse from an `item/started` or `item/completed` payload.
    pub fn parse(value: &Value) -> Option<Self> {
        let id = value.get("id").and_then(Value::as_str)?.to_string();
        let status = ItemStatus::parse(value.get("status"));
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let strings = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|entry| {
                            entry.as_str().map(str::to_string).or_else(|| {
                                entry
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                            })
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Some(match text("type").as_str() {
            "agentMessage" => Self::AgentMessage {
                id,
                text: text("text"),
            },
            "reasoning" => Self::Reasoning {
                id,
                summary: strings("summary"),
                content: strings("content"),
            },
            "userMessage" => {
                let text = value
                    .get("content")
                    .and_then(Value::as_array)
                    .map(|blocks| {
                        blocks
                            .iter()
                            .filter_map(|block| block.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                Self::UserMessage { id, text }
            }
            "commandExecution" => Self::CommandExecution {
                id,
                command: text("command"),
                aggregated_output: value
                    .get("aggregatedOutput")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                exit_code: value.get("exitCode").and_then(Value::as_i64),
                status,
            },
            "fileChange" => Self::FileChange {
                id,
                status,
                changes: value.get("changes").cloned().unwrap_or(Value::Null),
            },
            "plan" => Self::Plan {
                id,
                text: text("text"),
            },
            kind => Self::Other {
                id,
                kind: kind.to_string(),
                status,
                raw: value.clone(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_start_response_parses_the_thread_object() {
        let value = json!({
            "thread": { "id": "th_1" },
            "model": "gpt-5-codex",
            "approvalPolicy": "on-request"
        });
        let parsed = ThreadStartResponse::parse(&value).unwrap();
        assert_eq!(parsed.thread_id, "th_1");
        assert_eq!(parsed.model.as_deref(), Some("gpt-5-codex"));
        assert_eq!(parsed.approval_policy.as_deref(), Some("on-request"));
        assert!(ThreadStartResponse::parse(&json!({})).is_none());
    }

    #[test]
    fn thread_start_params_serialize_only_set_fields() {
        let params = ThreadStartParams {
            cwd: Some("/tmp/p".into()),
            approval_policy: Some("never".into()),
            ..ThreadStartParams::default()
        };
        assert_eq!(
            params.to_json(),
            json!({ "cwd": "/tmp/p", "approvalPolicy": "never" })
        );
    }

    #[test]
    fn turn_start_response_reads_the_accepted_turn() {
        let parsed = TurnStartResponse::parse(&json!({
            "turn": { "id": "turn_1", "status": "inProgress" }
        }));
        assert_eq!(parsed.turn_id.as_deref(), Some("turn_1"));
        assert_eq!(parsed.status.as_deref(), Some("inProgress"));
    }

    #[test]
    fn turn_completed_carries_status_and_error() {
        let completed = TurnCompleted::parse(&json!({
            "threadId": "th_1",
            "turn": {
                "id": "turn_1",
                "status": "failed",
                "error": { "message": "rate limited" }
            }
        }))
        .unwrap();
        assert_eq!(completed.thread_id, "th_1");
        assert_eq!(completed.status, "failed");
        assert_eq!(completed.error.as_deref(), Some("rate limited"));
    }

    #[test]
    fn items_parse_into_typed_variants() {
        let message = ThreadItem::parse(&json!({
            "type": "agentMessage", "id": "i1", "text": "hello"
        }))
        .unwrap();
        assert_eq!(
            message,
            ThreadItem::AgentMessage {
                id: "i1".into(),
                text: "hello".into()
            }
        );

        let reasoning = ThreadItem::parse(&json!({
            "type": "reasoning", "id": "i2",
            "summary": ["think"], "content": [{"text": "more"}]
        }))
        .unwrap();
        match reasoning {
            ThreadItem::Reasoning {
                summary, content, ..
            } => {
                assert_eq!(summary, vec!["think".to_string()]);
                assert_eq!(content, vec!["more".to_string()]);
            }
            other => panic!("unexpected {other:?}"),
        }

        let command = ThreadItem::parse(&json!({
            "type": "commandExecution", "id": "i3",
            "command": "cargo test", "aggregatedOutput": "ok", "exitCode": 0,
            "status": "completed"
        }))
        .unwrap();
        match command {
            ThreadItem::CommandExecution {
                command,
                aggregated_output,
                exit_code,
                status,
                ..
            } => {
                assert_eq!(command, "cargo test");
                assert_eq!(aggregated_output.as_deref(), Some("ok"));
                assert_eq!(exit_code, Some(0));
                assert_eq!(status, ItemStatus::Completed);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unknown_items_are_preserved_not_dropped() {
        let item = ThreadItem::parse(&json!({
            "type": "webSearch", "id": "i4", "query": "rust"
        }))
        .unwrap();
        match item {
            ThreadItem::Other { kind, raw, .. } => {
                assert_eq!(kind, "webSearch");
                assert_eq!(raw["query"], "rust");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(ThreadItem::parse(&json!({"type": "agentMessage"})).is_none());
    }

    #[test]
    fn item_status_is_terminal_only_when_finished() {
        assert!(!ItemStatus::parse(Some(&json!("inProgress"))).is_terminal());
        assert!(ItemStatus::parse(Some(&json!("completed"))).is_terminal());
        assert!(ItemStatus::parse(Some(&json!("failed"))).is_terminal());
        assert_eq!(ItemStatus::parse(None), ItemStatus::Unknown);
    }
}
