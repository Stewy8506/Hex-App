//! The one trait protocol translation is confined to.

use std::path::Path;

use async_trait::async_trait;

use crate::capabilities::HarnessCapabilities;
use crate::error::HarnessError;
use crate::event::{HarnessEventBus, PermissionOption};
use crate::instance::{HarnessInstance, HarnessKind, ModelEntry};

/// Native session identifier scoped to one harness instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRef {
    pub instance_id: crate::instance::HarnessInstanceId,
    pub native_session_id: String,
}

impl SessionRef {
    pub fn new(
        instance_id: impl Into<crate::instance::HarnessInstanceId>,
        native_session_id: impl Into<String>,
    ) -> Self {
        Self {
            instance_id: instance_id.into(),
            native_session_id: native_session_id.into(),
        }
    }
}

/// Request to create a session on a harness.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewSession {
    /// Working directory; defaults to the instance workspace.
    pub workspace: Option<String>,
    pub model: Option<String>,
    /// Harness-specific mode id (HEX `SessionMode`, ACP mode id, Codex `read-only`, …).
    pub mode: Option<String>,
    pub title: Option<String>,
    /// Reasoning effort id (`low` … `max`) for harnesses that take one at launch.
    pub effort: Option<String>,
}

/// One prompt turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptRequest {
    pub text: String,
    /// Local file paths the harness may read.
    pub attachments: Vec<String>,
}

/// Operator approval decision returned to a harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalChoice {
    /// Allow this one call.
    Once,
    /// Allow for the rest of the session (only where the harness offers it).
    Always,
    /// Deny.
    Deny,
}

/// Approval response, including protocol-native option ids when present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponse {
    /// Approval id (HEX) or JSON-RPC request id (ACP/Codex).
    pub approval_id: String,
    pub choice: ApprovalChoice,
    /// Native option id selected on a protocol-native permission request.
    pub option_id: Option<String>,
    /// Scoped lease length in seconds. Only honored when the harness supports
    /// leases and the choice is [`ApprovalChoice::Always`].
    pub lease_ttl_seconds: Option<u64>,
}

impl ApprovalResponse {
    pub fn once(approval_id: impl Into<String>) -> Self {
        Self {
            approval_id: approval_id.into(),
            choice: ApprovalChoice::Once,
            option_id: None,
            lease_ttl_seconds: None,
        }
    }

    pub fn deny(approval_id: impl Into<String>) -> Self {
        Self {
            choice: ApprovalChoice::Deny,
            ..Self::once(approval_id)
        }
    }

    /// Pick a native permission option by operator intent, degrading to the
    /// strictest matching option instead of widening authority.
    pub fn select_native(options: &[PermissionOption], choice: ApprovalChoice) -> Option<String> {
        let preferred: &[&str] = match choice {
            ApprovalChoice::Once => &["allow_once", "allow"],
            ApprovalChoice::Always => &["allow_always", "allow_once", "allow"],
            ApprovalChoice::Deny => &["reject_once", "reject", "deny"],
        };
        for kind in preferred {
            if let Some(option) = options.iter().find(|option| option.kind == *kind) {
                return Some(option.option_id.clone());
            }
        }
        None
    }
}

/// One adapter per configured harness instance.
#[async_trait]
pub trait HarnessAdapter: Send + Sync {
    /// Protocol family this adapter speaks.
    fn kind(&self) -> HarnessKind;

    /// The configured instance (identity, launch spec, defaults).
    fn instance(&self) -> &HarnessInstance;

    /// What this instance can do. Honest and conservative.
    fn capabilities(&self) -> HarnessCapabilities;

    /// Event stream drained by the UI on its ticks.
    fn events(&self) -> HarnessEventBus;

    /// Spawn or attach the harness for `workspace` and complete its handshake.
    async fn connect(&self, workspace: &Path) -> Result<(), HarnessError>;

    /// Whether the transport is currently live.
    fn is_connected(&self) -> bool;

    /// Create a session, returning its native identifiers.
    async fn new_session(&self, req: NewSession) -> Result<SessionRef, HarnessError>;

    /// Load an existing native session (resume). Unsupported harnesses must
    /// return [`HarnessError::Unsupported`] instead of fabricating one.
    async fn load_session(&self, id: &str) -> Result<SessionRef, HarnessError>;

    /// Send one prompt turn.
    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<(), HarnessError>;

    /// Cancel the active turn.
    async fn cancel(&self, session: &SessionRef) -> Result<(), HarnessError>;

    /// Switch the harness's native mode on a live session (`mode` is the
    /// protocol's own id). Harnesses that fix their mode at session creation
    /// stay unsupported, so the mode surface gates on this result instead of
    /// assuming a switch happened.
    async fn set_mode(&self, _session: &SessionRef, _mode: &str) -> Result<(), HarnessError> {
        Err(HarnessError::unsupported("switching session mode"))
    }

    /// Set a session config option (`session/set_config_option` in ACP).
    /// Returns the raw agent response when supported.
    async fn set_config_option(
        &self,
        _session: &SessionRef,
        _config_id: &str,
        _value: serde_json::Value,
    ) -> Result<serde_json::Value, HarnessError> {
        Err(HarnessError::unsupported("setting config options"))
    }

    /// Answer a permission/approval request.
    async fn respond_approval(&self, req: ApprovalResponse) -> Result<(), HarnessError>;

    /// Enumerate models. Harnesses that only discover models per live session
    /// receive the session they should ask about.
    async fn list_models(
        &self,
        session: Option<&SessionRef>,
    ) -> Result<Vec<ModelEntry>, HarnessError>;

    /// Fork a session. Defaults to unsupported so capability flags stay honest.
    async fn fork_session(&self, _session: &SessionRef) -> Result<SessionRef, HarnessError> {
        Err(HarnessError::unsupported("fork session"))
    }

    /// Stop the harness child and release the transport.
    async fn shutdown(&self) -> Result<(), HarnessError> {
        Ok(())
    }
}
