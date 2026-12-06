//! The boolean capability record every UI surface gates on.
//!
//! Copied from T3 Code's rule: views check a flag, never a provider name.
//! Adapters answer honestly; absent capabilities hide surfaces instead of
//! breaking them.

use serde::{Deserialize, Serialize};

use crate::instance::HarnessKind;

/// What one harness instance can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessCapabilities {
    /// Incremental assistant text deltas.
    pub streaming_text: bool,
    /// Reasoning/"thinking" deltas.
    pub thoughts: bool,
    /// Structured tool-call cards.
    pub tool_cards: bool,
    /// Bounded unified diffs attached to tool results.
    pub diffs: bool,
    /// Blocking approval prompts.
    pub approvals: bool,
    /// Scoped "allow for this session" leases (HEX-only today).
    pub approval_lease: bool,
    /// Runtime execution modes (Plan / Agent / Code / Chat).
    pub modes: bool,
    /// Plan artifacts written to disk and surfaced as cards.
    pub plan_artifacts: bool,
    /// Plan/todo checklist updates.
    pub todos: bool,
    /// Blocking clarification questions.
    pub clarification: bool,
    /// Durable session listing beyond the current process.
    pub session_list: bool,
    /// Resume a session by native id after a restart.
    pub session_resume: bool,
    /// Fork a session into an independent one.
    pub session_fork: bool,
    /// Enumerate models.
    pub model_listing: bool,
    /// Switch the model of a live session.
    pub model_switching: bool,
    /// Attach local files to a prompt.
    pub attachments: bool,
    /// Teams runtime over the HEX cloud transport.
    pub teams: bool,
    /// Extension manager.
    pub extensions: bool,
    /// Provider-key vault.
    pub vault: bool,
    /// Cloud account / device / update surfaces.
    pub cloud: bool,
    /// Review-mode turns (Codex `review`).
    pub review_mode: bool,
    /// The harness CLI reports its own login state.
    pub auth_status: bool,
    /// Session config options can be read/updated (`session/set_config_option`).
    pub config_options: bool,
}

impl Default for HarnessCapabilities {
    /// Conservative default: only what every ACP-shaped harness guarantees.
    fn default() -> Self {
        Self {
            streaming_text: true,
            thoughts: false,
            tool_cards: true,
            diffs: true,
            approvals: true,
            approval_lease: false,
            modes: false,
            plan_artifacts: false,
            todos: false,
            clarification: false,
            session_list: false,
            session_resume: false,
            session_fork: false,
            model_listing: false,
            model_switching: false,
            attachments: true,
            teams: false,
            extensions: false,
            vault: false,
            cloud: false,
            review_mode: false,
            auth_status: false,
            config_options: false,
        }
    }
}

impl HarnessCapabilities {
    /// Everything the HEX Agent runtime supports.
    pub fn hex() -> Self {
        Self {
            streaming_text: true,
            thoughts: true,
            tool_cards: true,
            diffs: true,
            approvals: true,
            approval_lease: true,
            modes: true,
            plan_artifacts: true,
            todos: true,
            clarification: true,
            session_list: true,
            session_resume: true,
            session_fork: true,
            model_listing: true,
            model_switching: true,
            attachments: true,
            teams: true,
            extensions: true,
            vault: true,
            cloud: true,
            review_mode: false,
            auth_status: true,
            config_options: false,
        }
    }

    /// Human-readable capability matrix rows for UI surfaces.
    pub fn matrix(&self) -> Vec<(String, bool)> {
        vec![
            ("Streaming text".to_string(), self.streaming_text),
            ("Thoughts".to_string(), self.thoughts),
            ("Tool cards".to_string(), self.tool_cards),
            ("Diffs".to_string(), self.diffs),
            ("Approvals".to_string(), self.approvals),
            ("Approval lease".to_string(), self.approval_lease),
            ("Modes".to_string(), self.modes),
            ("Plan artifacts".to_string(), self.plan_artifacts),
            ("Todos".to_string(), self.todos),
            ("Clarification".to_string(), self.clarification),
            ("Session list".to_string(), self.session_list),
            ("Session resume".to_string(), self.session_resume),
            ("Session fork".to_string(), self.session_fork),
            ("Model listing".to_string(), self.model_listing),
            ("Model switching".to_string(), self.model_switching),
            ("Attachments".to_string(), self.attachments),
            ("Teams".to_string(), self.teams),
            ("Extensions".to_string(), self.extensions),
            ("Vault".to_string(), self.vault),
            ("Cloud".to_string(), self.cloud),
            ("Review mode".to_string(), self.review_mode),
            ("Auth status".to_string(), self.auth_status),
            ("Config options".to_string(), self.config_options),
        ]
    }

    /// A spec-pure ACP agent: everything is advertised by the agent itself, so
    /// start from the conservative default and let the handshake widen it.
    pub fn generic_acp() -> Self {
        Self::default()
    }

    /// Codex `app-server`: threads/turns/items, approvals, resume, fork, model
    /// catalog. No review turn, no live model switch, no thread listing, no
    /// live mode switching, and no auth status stream yet.
    pub fn codex() -> Self {
        Self {
            streaming_text: true,
            thoughts: true,
            tool_cards: true,
            diffs: true,
            approvals: true,
            approval_lease: false,
            modes: false,
            plan_artifacts: false,
            todos: true,
            clarification: false,
            session_list: false,
            session_resume: true,
            session_fork: true,
            model_listing: true,
            model_switching: false,
            attachments: true,
            teams: false,
            extensions: false,
            vault: false,
            cloud: false,
            review_mode: false,
            auth_status: false,
            config_options: false,
        }
    }

    /// Claude Code's native CLI: streaming, permission modes, todo checklist,
    /// resume by session id. No catalog endpoint and no live model switch.
    pub fn claude() -> Self {
        Self {
            streaming_text: true,
            thoughts: true,
            tool_cards: true,
            diffs: false,
            approvals: true,
            approval_lease: false,
            modes: true,
            plan_artifacts: false,
            todos: true,
            clarification: false,
            session_list: false,
            session_resume: true,
            session_fork: false,
            model_listing: false,
            model_switching: false,
            attachments: true,
            teams: false,
            extensions: false,
            vault: false,
            cloud: false,
            review_mode: false,
            auth_status: false,
            config_options: false,
        }
    }

    /// Qoder CLI over spec-pure ACP. The handshake widens resume and modes;
    /// the CLI reports its own login state via `qodercli status`.
    pub fn qoder() -> Self {
        Self {
            auth_status: true,
            ..Self::default()
        }
    }

    pub fn for_kind(kind: HarnessKind) -> Self {
        match kind {
            HarnessKind::Hex => Self::hex(),
            HarnessKind::Acp => Self::generic_acp(),
            HarnessKind::Codex => Self::codex(),
            HarnessKind::Claude => Self::claude(),
            HarnessKind::Qoder => Self::qoder(),
        }
    }

    /// Widen the agent-advertised flags with what the ACP handshake reported.
    /// Capabilities only ever start false and are switched on by evidence.
    pub fn with_acp_advertised(
        mut self,
        load_session: bool,
        prompt_attachments: bool,
        models: bool,
        modes: bool,
    ) -> Self {
        self.session_resume = self.session_resume || load_session;
        self.attachments = self.attachments || prompt_attachments;
        self.model_listing = self.model_listing || models;
        self.model_switching = self.model_switching || models;
        self.modes = self.modes || modes;
        self
    }

    /// True when any HEX-only destination is available. Used to hide the whole
    /// HEX workspace group without naming the harness in view code.
    pub fn hex_workspaces(&self) -> bool {
        self.teams || self.extensions || self.vault || self.cloud
    }

    /// Approvals may offer a scoped lease ("allow for this session").
    pub fn offers_lease(&self) -> bool {
        self.approvals && self.approval_lease
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_capabilities_cover_hex_surfaces() {
        let caps = HarnessCapabilities::hex();
        assert!(caps.hex_workspaces());
        assert!(caps.offers_lease());
        assert!(caps.clarification && caps.todos && caps.plan_artifacts);
    }

    #[test]
    fn claude_supports_modes_and_resume_but_no_catalog() {
        let caps = HarnessCapabilities::for_kind(HarnessKind::Claude);
        assert!(caps.modes && caps.approvals && caps.todos && caps.session_resume);
        assert!(!caps.model_listing && !caps.session_fork && !caps.review_mode);
        assert!(!caps.hex_workspaces());
    }

    #[test]
    fn generic_acp_never_claims_hex_only_surfaces() {
        let caps = HarnessCapabilities::generic_acp();
        assert!(!caps.hex_workspaces());
        assert!(!caps.offers_lease());
        assert!(!caps.clarification);
        assert!(!caps.session_list);
        assert!(caps.streaming_text && caps.tool_cards);
    }

    #[test]
    fn qoder_starts_conservative_but_reports_auth() {
        let caps = HarnessCapabilities::for_kind(HarnessKind::Qoder);
        assert!(caps.auth_status && caps.streaming_text && caps.approvals);
        assert!(!caps.hex_workspaces() && !caps.session_fork && !caps.model_listing);
        let widened = caps.with_acp_advertised(true, true, false, false);
        assert!(widened.session_resume && widened.attachments);
        assert!(!widened.modes && !widened.model_listing);
    }

    #[test]
    fn advertised_flags_only_widen() {
        let caps = HarnessCapabilities::generic_acp().with_acp_advertised(true, false, true, false);
        assert!(caps.session_resume);
        assert!(caps.model_switching);
        assert!(!caps.clarification);
        assert!(!caps.teams);
    }

    #[test]
    fn codex_claims_only_what_the_adapter_implements() {
        let caps = HarnessCapabilities::for_kind(HarnessKind::Codex);
        assert!(caps.session_resume && caps.session_fork && caps.model_listing);
        // No review turn, no live model switch, no thread listing, no live mode switch, no auth status.
        assert!(
            !caps.review_mode
                && !caps.model_switching
                && !caps.session_list
                && !caps.modes
                && !caps.auth_status
        );
        assert!(!caps.teams);
    }

    #[test]
    fn matrix_exposes_all_capabilities() {
        let rows = HarnessCapabilities::hex().matrix();
        assert!(rows
            .iter()
            .any(|(name, on)| name == "Streaming text" && *on));
        assert!(rows.iter().any(|(name, on)| name == "Teams" && *on));
        assert!(rows.iter().any(|(name, on)| name == "Review mode" && !*on));
        assert_eq!(rows.len(), 23);
    }
}
