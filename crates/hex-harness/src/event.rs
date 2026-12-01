//! The normalized event union adapters emit and the cockpit drains.
//!
//! This starts as today's `AcpEvent` union from the desktop bridge, with the
//! HEX wire-superset variants behind the `hex-events` feature. Spec-pure ACP and
//! Codex adapters emit only the neutral variants plus their own translation of
//! plan/permission updates, so the UI renders what each harness can actually
//! produce.

use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::mpsc;

use crate::instance::HarnessKind;

/// One entry of an agent-supplied plan/checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanEntry {
    pub content: String,
    pub status: PlanEntryStatus,
    /// Protocol-provided ordering hint (`high`, `medium`, `low`).
    pub priority: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanEntryStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl PlanEntryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    /// Parse the ACP/Codex status vocabulary. Unknown values stay pending.
    pub fn parse(value: &str) -> Self {
        match value {
            "in_progress" | "inProgress" | "running" => Self::InProgress,
            "completed" | "complete" | "done" => Self::Completed,
            "failed" | "error" | "cancelled" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

/// One selectable option on a protocol-native permission request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    /// Protocol option kind (`allow_once`, `allow_always`, `reject_once`, …).
    pub kind: String,
}

impl PermissionOption {
    pub fn allows(&self) -> bool {
        self.kind.starts_with("allow")
    }
}

/// One selectable execution mode advertised by a harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeOption {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// Login/readiness state a harness CLI reported itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthState {
    pub provider: String,
    pub signed_in: bool,
    pub detail: Option<String>,
}

/// High-level harness events dispatched to the desktop cockpit UI.
#[derive(Debug, Clone, PartialEq)]
pub enum HarnessEvent {
    /// Handshake completed for one harness instance.
    Connected {
        kind: HarnessKind,
        server_name: String,
        server_version: String,
    },
    /// The instance's transport was interrupted or closed.
    Disconnected { kind: HarnessKind, reason: String },
    /// Live streaming text chunk for a conversation session.
    TokenChunk { session_id: String, text: String },
    /// Streaming reasoning chunk; only emitted when the model produced one.
    ThoughtChunk { session_id: String, text: String },
    /// Turn generation completed for the active prompt.
    TurnComplete { session_id: String },
    /// Token usage of the completed turn; drives the context gauge.
    TurnUsage {
        session_id: String,
        input_tokens: u64,
        output_tokens: u64,
        model_id: Option<String>,
        context_limit: Option<u64>,
    },
    /// A harness-supplied plan/checklist update (ACP `plan`, Codex plan items).
    PlanEntries {
        session_id: String,
        entries: Vec<PlanEntry>,
    },
    /// The runtime synthesized or updated the session title.
    SessionTitleUpdated { session_id: String, title: String },
    /// Agent initiated a tool call.
    ToolCall {
        session_id: String,
        call_id: String,
        tool_name: String,
        arguments_json: String,
    },
    /// Tool execution finished with result or error.
    ToolResult {
        session_id: String,
        call_id: String,
        output_text: String,
        is_error: bool,
        /// Bounded unified diff for file-edit tools, when the harness sent one.
        diff: Option<String>,
    },
    /// Protocol-native permission request (ACP `session/request_permission`).
    PermissionRequest {
        session_id: String,
        request_id: String,
        title: String,
        detail: Option<String>,
        options: Vec<PermissionOption>,
    },
    /// Runtime requests operator approval for privileged tool execution.
    ApprovalRequest {
        session_id: String,
        approval_id: String,
        tool_name: String,
        risk_level: String,
        command: String,
        description: Option<String>,
    },
    /// Provider status or health update.
    StatusUpdate {
        provider_name: String,
        is_healthy: bool,
        latency_ms: Option<u64>,
    },
    /// Modes the harness advertises for a session.
    ModeOptions {
        session_id: String,
        modes: Vec<ModeOption>,
    },
    /// The harness moved the session into another mode on its own.
    CurrentMode { session_id: String, mode_id: String },
    /// Harness-reported login/readiness state.
    Auth(AuthState),
    /// A stderr diagnostic line from the harness child (never contains keys:
    /// adapters redact before emitting).
    Diagnostic { kind: HarnessKind, line: String },

    // ---- HEX wire-superset events (capability-gated, feature `hex-events`) ----
    /// Runtime changed the live session execution mode.
    #[cfg(feature = "hex-events")]
    ModeChanged {
        session_id: String,
        mode: hex_protocol::models::SessionMode,
    },
    /// Authoritative replacement snapshot for the session's live checklist.
    #[cfg(feature = "hex-events")]
    TodosUpdated {
        session_id: String,
        todos: Vec<hex_protocol::models::TodoItem>,
    },
    /// A durable Markdown plan was written under `.hex/plans/`.
    #[cfg(feature = "hex-events")]
    PlanArtifactReady {
        session_id: String,
        plan: hex_protocol::models::PlanArtifact,
    },
    /// The runtime is blocked waiting for an operator clarification.
    #[cfg(feature = "hex-events")]
    ClarificationRequested(hex_protocol::models::ClarifyRequestNotification),
    /// Cloud account lifecycle change pushed by the backend (`cloud/event`).
    #[cfg(feature = "hex-events")]
    CloudAccount(hex_protocol::models::CloudEvent),
    /// Extension lifecycle or credential state changed; payload is a revision.
    #[cfg(feature = "hex-events")]
    ExtensionsChanged { revision: String },
    /// Verified team runtime lifecycle, peer, and turn event.
    #[cfg(feature = "hex-events")]
    Team(hex_protocol::models::TeamEvent),
}

impl HarnessEvent {
    /// Session this event belongs to, when it is session-scoped.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::TokenChunk { session_id, .. }
            | Self::ThoughtChunk { session_id, .. }
            | Self::TurnComplete { session_id }
            | Self::TurnUsage { session_id, .. }
            | Self::PlanEntries { session_id, .. }
            | Self::SessionTitleUpdated { session_id, .. }
            | Self::ToolCall { session_id, .. }
            | Self::ToolResult { session_id, .. }
            | Self::PermissionRequest { session_id, .. }
            | Self::ApprovalRequest { session_id, .. }
            | Self::ModeOptions { session_id, .. }
            | Self::CurrentMode { session_id, .. } => Some(session_id),
            #[cfg(feature = "hex-events")]
            Self::ModeChanged { session_id, .. }
            | Self::TodosUpdated { session_id, .. }
            | Self::PlanArtifactReady { session_id, .. } => Some(session_id),
            #[cfg(feature = "hex-events")]
            Self::ClarificationRequested(request) => Some(&request.session_id),
            _ => None,
        }
    }

    /// Merge adjacent streaming deltas of the same kind and session.
    pub fn coalesce(&mut self, next: &HarnessEvent) -> bool {
        match (self, next) {
            (
                HarnessEvent::TokenChunk { session_id, text },
                HarnessEvent::TokenChunk {
                    session_id: next_session,
                    text: next_text,
                },
            )
            | (
                HarnessEvent::ThoughtChunk { session_id, text },
                HarnessEvent::ThoughtChunk {
                    session_id: next_session,
                    text: next_text,
                },
            ) if session_id == next_session => {
                text.push_str(next_text);
                true
            }
            _ => false,
        }
    }
}

/// Lossless fan-out for UI events. The transport already applies backpressure;
/// the desktop queue must not introduce a second dropping hop.
#[derive(Debug, Clone, Default)]
pub struct HarnessEventBus {
    subscribers: Arc<StdMutex<Vec<mpsc::UnboundedSender<HarnessEvent>>>>,
}

impl HarnessEventBus {
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<HarnessEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    pub fn send(&self, event: HarnessEvent) {
        self.subscribers.lock().unwrap().retain(|tx| {
            if tx.is_closed() {
                false
            } else {
                tx.send(event.clone()).is_ok()
            }
        });
    }

    /// Number of live subscribers (diagnostics/tests).
    pub fn subscriber_count(&self) -> usize {
        self.subscribers.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_only_same_kind_and_session() {
        let mut token = HarnessEvent::TokenChunk {
            session_id: "s1".into(),
            text: "a".into(),
        };
        assert!(token.coalesce(&HarnessEvent::TokenChunk {
            session_id: "s1".into(),
            text: "b".into(),
        }));
        assert!(!token.coalesce(&HarnessEvent::TokenChunk {
            session_id: "s2".into(),
            text: "c".into(),
        }));
        assert!(!token.coalesce(&HarnessEvent::TurnComplete {
            session_id: "s1".into(),
        }));
        match token {
            HarnessEvent::TokenChunk { text, .. } => assert_eq!(text, "ab"),
            _ => unreachable!(),
        }
    }

    #[test]
    fn session_scoping_is_reported() {
        let event = HarnessEvent::PlanEntries {
            session_id: "s9".into(),
            entries: vec![PlanEntry {
                content: "step".into(),
                status: PlanEntryStatus::InProgress,
                priority: None,
            }],
        };
        assert_eq!(event.session_id(), Some("s9"));
        assert_eq!(
            HarnessEvent::Disconnected {
                kind: HarnessKind::Hex,
                reason: "closed".into()
            }
            .session_id(),
            None
        );
    }

    #[test]
    fn bus_fans_out_losslessly_and_drops_closed_subscribers() {
        let bus = HarnessEventBus::default();
        let mut rx = bus.subscribe();
        bus.send(HarnessEvent::TurnComplete {
            session_id: "a".into(),
        });
        bus.send(HarnessEvent::TurnComplete {
            session_id: "b".into(),
        });
        assert_eq!(rx.try_recv().unwrap().session_id(), Some("a"));
        assert_eq!(rx.try_recv().unwrap().session_id(), Some("b"));
        drop(rx);
        bus.send(HarnessEvent::TurnComplete {
            session_id: "c".into(),
        });
        assert_eq!(bus.subscriber_count(), 0);
    }

    #[test]
    fn permission_option_kinds_are_classified() {
        let allow = PermissionOption {
            option_id: "1".into(),
            name: "Allow".into(),
            kind: "allow_once".into(),
        };
        let reject = PermissionOption {
            option_id: "2".into(),
            name: "Reject".into(),
            kind: "reject_once".into(),
        };
        assert!(allow.allows());
        assert!(!reject.allows());
    }
}
