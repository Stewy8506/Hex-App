//! The normalized event union adapters emit and the cockpit drains.
//!
//! This starts as today's `AcpEvent` union from the desktop bridge, with the
//! HEX wire-superset variants behind the `hex-events` feature. Spec-pure ACP and
//! Codex adapters emit only the neutral variants plus their own translation of
//! plan/permission updates, so the UI renders what each harness can actually
//! produce.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::{mpsc, Notify};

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
    /// Session config options advertised/updated by the harness (ACP config options).
    ConfigOptions {
        session_id: String,
        options: serde_json::Value,
    },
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
            | Self::CurrentMode { session_id, .. }
            | Self::ConfigOptions { session_id, .. } => Some(session_id),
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

/// Default per-subscriber high-watermark for bounded event delivery.
/// Coalescible token/thought chunks merge into the queue tail before triggering
/// drops, and critical control/approval events are never dropped.
pub const DEFAULT_EVENT_HIGH_WATERMARK: usize = 2048;

impl HarnessEvent {
    /// Returns `true` when this event is a control, lifecycle, approval, or
    /// tool/plan event that must never be dropped even under UI backpressure.
    pub fn is_lossless(&self) -> bool {
        !matches!(
            self,
            Self::TokenChunk { .. }
                | Self::ThoughtChunk { .. }
                | Self::StatusUpdate { .. }
                | Self::TurnUsage { .. }
                | Self::Diagnostic { .. }
        )
    }

    fn is_coalescible_delta(&self) -> bool {
        matches!(self, Self::TokenChunk { .. } | Self::ThoughtChunk { .. })
    }
}

#[derive(Debug)]
struct SubscriberQueue {
    queue: VecDeque<HarnessEvent>,
    closed: bool,
}

#[derive(Debug)]
struct SubscriberChannel {
    state: StdMutex<SubscriberQueue>,
    notify: Notify,
}

impl SubscriberChannel {
    fn new() -> Self {
        Self {
            state: StdMutex::new(SubscriberQueue {
                queue: VecDeque::new(),
                closed: false,
            }),
            notify: Notify::new(),
        }
    }
}

/// Bounded fan-out receiver returned by [`HarnessEventBus::subscribe`].
#[derive(Debug)]
pub struct HarnessEventReceiver {
    channel: Arc<SubscriberChannel>,
}

impl HarnessEventReceiver {
    /// Receive the next queued event, or `None` once all senders close and the queue drains.
    pub async fn recv(&mut self) -> Option<HarnessEvent> {
        loop {
            let notified = self.channel.notify.notified();
            {
                let mut guard = self.channel.state.lock().unwrap();
                if let Some(event) = guard.queue.pop_front() {
                    return Some(event);
                }
                if guard.closed {
                    return None;
                }
            }
            notified.await;
        }
    }

    /// Attempt to receive an event without blocking.
    pub fn try_recv(&mut self) -> Result<HarnessEvent, mpsc::error::TryRecvError> {
        let mut guard = self.channel.state.lock().unwrap();
        if let Some(event) = guard.queue.pop_front() {
            Ok(event)
        } else if guard.closed {
            Err(mpsc::error::TryRecvError::Disconnected)
        } else {
            Err(mpsc::error::TryRecvError::Empty)
        }
    }

    /// Returns `true` when closed and no queued events remain.
    pub fn is_closed(&self) -> bool {
        self.channel
            .state
            .lock()
            .map(|guard| guard.closed && guard.queue.is_empty())
            .unwrap_or(true)
    }
}

impl Drop for HarnessEventReceiver {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.channel.state.lock() {
            guard.closed = true;
            guard.queue.clear();
        }
        self.channel.notify.notify_waiters();
    }
}

/// Bounded fan-out event bus for UI events with adjacent delta coalescing,
/// lossless delivery for approvals/lifecycle/tool events, and drop accounting
/// for saturated token/status streams.
#[derive(Debug, Clone)]
pub struct HarnessEventBus {
    subscribers: Arc<StdMutex<Vec<Arc<SubscriberChannel>>>>,
    high_watermark: usize,
    dropped_events: Arc<AtomicU64>,
}

impl Default for HarnessEventBus {
    fn default() -> Self {
        Self::with_high_watermark(DEFAULT_EVENT_HIGH_WATERMARK)
    }
}

impl HarnessEventBus {
    pub fn with_high_watermark(high_watermark: usize) -> Self {
        Self {
            subscribers: Arc::new(StdMutex::new(Vec::new())),
            high_watermark: high_watermark.max(1),
            dropped_events: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn subscribe(&self) -> HarnessEventReceiver {
        let channel = Arc::new(SubscriberChannel::new());
        self.subscribers.lock().unwrap().push(channel.clone());
        HarnessEventReceiver { channel }
    }

    /// Push `event` to all live subscribers without tracking per-call drops.
    pub fn send(&self, event: HarnessEvent) {
        let _ = self.send_tracked(event);
    }

    /// Push `event` to all live subscribers and return how many subscriber
    /// deliveries were dropped due to queue saturation above high-watermark.
    pub fn send_tracked(&self, event: HarnessEvent) -> u64 {
        let mut dropped_this_call = 0u64;
        let lossless = event.is_lossless();
        let coalescible = event.is_coalescible_delta();
        self.subscribers.lock().unwrap().retain(|channel| {
            let mut guard = channel.state.lock().unwrap();
            if guard.closed {
                return false;
            }
            if !lossless && guard.queue.len() >= self.high_watermark {
                if coalescible {
                    if let Some(back) = guard.queue.back_mut() {
                        if back.coalesce(&event) {
                            drop(guard);
                            channel.notify.notify_one();
                            return true;
                        }
                    }
                    // Coalesce into an earlier delta for the same session if present
                    // rather than dropping text under a mixed burst.
                    if let Some(existing) = guard.queue.iter_mut().rev().find(|candidate| {
                        candidate.session_id() == event.session_id()
                            && candidate.is_coalescible_delta()
                    }) {
                        if existing.coalesce(&event) {
                            drop(guard);
                            channel.notify.notify_one();
                            return true;
                        }
                    }
                    // Evict one older low-priority StatusUpdate/TurnUsage/Diagnostic
                    // if available before giving up on a delta.
                    if let Some(pos) = guard.queue.iter().position(|queued| {
                        matches!(
                            queued,
                            HarnessEvent::StatusUpdate { .. }
                                | HarnessEvent::TurnUsage { .. }
                                | HarnessEvent::Diagnostic { .. }
                        )
                    }) {
                        guard.queue.remove(pos);
                        guard.queue.push_back(event.clone());
                        dropped_this_call += 1;
                        drop(guard);
                        channel.notify.notify_one();
                        return true;
                    }
                }
                dropped_this_call += 1;
                return true;
            }
            guard.queue.push_back(event.clone());
            drop(guard);
            channel.notify.notify_one();
            true
        });
        if dropped_this_call > 0 {
            self.dropped_events
                .fetch_add(dropped_this_call, Ordering::Relaxed);
        }
        dropped_this_call
    }

    /// Number of live subscribers (diagnostics/tests).
    pub fn subscriber_count(&self) -> usize {
        self.subscribers.lock().unwrap().len()
    }

    /// Total number of non-critical events dropped after hitting high-watermark.
    pub fn dropped_count(&self) -> u64 {
        self.dropped_events.load(Ordering::Relaxed)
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

    #[test]
    fn high_watermark_coalesces_tokens_drops_telemetry_and_keeps_approvals_lossless() {
        let bus = HarnessEventBus::with_high_watermark(4);
        let mut rx = bus.subscribe();

        // Status floods past high-watermark are bounded and accounted for.
        for idx in 0..10 {
            bus.send(HarnessEvent::StatusUpdate {
                provider_name: format!("p{idx}"),
                is_healthy: true,
                latency_ms: Some(idx),
            });
        }
        assert!(bus.dropped_count() >= 6);

        // Adjacent token chunks coalesce even when full if one sits at the tail
        // or inside the queue after evicting telemetry.
        bus.send(HarnessEvent::TokenChunk {
            session_id: "s1".into(),
            text: "hello ".into(),
        });
        bus.send(HarnessEvent::TokenChunk {
            session_id: "s1".into(),
            text: "world".into(),
        });

        // Lossless control/approval events always enqueue regardless of watermark.
        bus.send(HarnessEvent::ApprovalRequest {
            session_id: "s1".into(),
            approval_id: "ap_crit".into(),
            tool_name: "run_shell".into(),
            risk_level: "high".into(),
            command: "rm -rf".into(),
            description: None,
        });

        let mut drained = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            drained.push(ev);
        }
        assert!(drained.iter().any(|ev| matches!(
            ev,
            HarnessEvent::ApprovalRequest { approval_id, .. } if approval_id == "ap_crit"
        )));
        assert!(drained.iter().any(|ev| matches!(
            ev,
            HarnessEvent::TokenChunk { text, .. } if text == "hello world"
        )));
    }
}
