//! Live Teams workspace: session setup, Coordinator state, peers, and activity.

use std::rc::Rc;

use gpui::prelude::{FluentBuilder, InteractiveElement, Styled};
use gpui::*;
use hex_protocol::models::{
    CloudAuthStatus, TeamActivityEvent, TeamActivityStatus, TeamBlackboardNoteParams,
    TeamConflictReport, TeamContractChangeParams, TeamEvent, TeamPeerQueryParams,
    TeamPeerQueryResult, TeamRuntimeStatus, TeamScopeClaimParams, TeamScopeLock,
    TeamScopeRenewParams, TeamTaskClaimParams, TeamTaskClaimResult, TeamTaskOffer,
    TeamTaskOfferParams, VaultStatus, VaultTransferParams, VaultTransferResult,
};

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{button, text_field, ButtonTone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupField {
    Team,
    Session,
    Task,
    Paths,
    Symbols,
    Ttl,
    ClaimId,
    Summary,
    Goal,
    Providers,
    Note,
    ContractPath,
    ContractSymbol,
    ContractBefore,
    ContractAfter,
    Peer,
    Transport,
    Question,
}

impl SetupField {
    const ALL: [Self; 18] = [
        Self::Team,
        Self::Session,
        Self::Task,
        Self::Paths,
        Self::Symbols,
        Self::Ttl,
        Self::ClaimId,
        Self::Summary,
        Self::Goal,
        Self::Providers,
        Self::Note,
        Self::ContractPath,
        Self::ContractSymbol,
        Self::ContractBefore,
        Self::ContractAfter,
        Self::Peer,
        Self::Transport,
        Self::Question,
    ];

    fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|field| *field == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamAction {
    Open,
    Start,
    Refresh,
    Stop,
    Flush,
    Connect,
    Disconnect(String),
    Handoff(String),
    Approve(String),
    Deny(String),
    Claim,
    Release { task_id: String, claim_id: String },
    Renew { task_id: String, claim_id: String },
    OfferTask,
    ClaimTask { task_id: String },
    VaultPush { device_record_id: String },
    VaultPull { device_record_id: String },
    VaultActivate(String),
    CheckConflicts,
    Note,
    TogglePin,
    Contract,
    Query,
    QueryPeer(String),
    ToggleBlackboard,
    SignIn,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TeamCommandResult {
    Status(TeamRuntimeStatus),
    Stopped,
    Mutated,
    Query(TeamPeerQueryResult),
    Loaded {
        status: TeamRuntimeStatus,
        tasks: Vec<TeamTaskOffer>,
        vault: VaultStatus,
    },
    Claim(TeamTaskClaimResult),
    Transfer(VaultTransferResult),
    Conflicts(TeamConflictReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupStepState {
    Done,
    Current,
    Locked,
}

pub type TeamActionHandler = Rc<dyn Fn(TeamAction, &ClickEvent, &mut Window, &mut App)>;
pub type TeamFieldHandler = Rc<dyn Fn(SetupField, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, PartialEq)]
pub struct TeamWorkspace {
    pub team_id: String,
    pub project_session_id: String,
    pub status: Option<TeamRuntimeStatus>,
    pub error: Option<String>,
    pub activity: Vec<TeamEvent>,
    pub busy: bool,
    task_id: String,
    paths: String,
    symbols: String,
    ttl_seconds: String,
    claim_id: String,
    scope_summary: String,
    note_body: String,
    pin_note: bool,
    contract_path: String,
    contract_symbol: String,
    contract_before: String,
    contract_after: String,
    peer_device_id: String,
    transport: String,
    question: String,
    offer_goal: String,
    providers: String,
    task_queue: Vec<TeamTaskOffer>,
    vault: Option<VaultStatus>,
    last_claim: Option<TeamTaskClaimResult>,
    last_transfer: Option<VaultTransferResult>,
    last_conflicts: Option<TeamConflictReport>,
    blackboard_open: bool,
    last_query: Option<TeamPeerQueryResult>,
    field: SetupField,
    cursor: usize,
}

impl Default for TeamWorkspace {
    fn default() -> Self {
        Self {
            team_id: String::new(),
            project_session_id: String::new(),
            status: None,
            error: None,
            activity: Vec::new(),
            busy: false,
            task_id: String::new(),
            paths: String::new(),
            symbols: String::new(),
            ttl_seconds: "120".into(),
            claim_id: String::new(),
            scope_summary: String::new(),
            note_body: String::new(),
            pin_note: false,
            contract_path: String::new(),
            contract_symbol: String::new(),
            contract_before: String::new(),
            contract_after: String::new(),
            peer_device_id: String::new(),
            transport: "auto".into(),
            question: String::new(),
            offer_goal: String::new(),
            providers: String::new(),
            task_queue: Vec::new(),
            vault: None,
            last_claim: None,
            last_transfer: None,
            last_conflicts: None,
            blackboard_open: true,
            last_query: None,
            field: SetupField::Team,
            cursor: 0,
        }
    }
}

impl TeamWorkspace {
    pub fn is_selected_session(&self, project_session_id: Option<&str>) -> bool {
        self.project_session_id()
            .is_some_and(|selected| project_session_id == Some(selected))
    }

    pub fn matches_selection(&self, team_id: &str, project_session_id: &str) -> bool {
        self.team_id == team_id && self.project_session_id == project_session_id
    }

    pub fn is_selected_event(&self, event: &TeamEvent) -> bool {
        self.is_selected_session(event.project_session_id.as_deref())
            && event
                .team_id
                .as_deref()
                .is_none_or(|team_id| team_id == self.team_id)
    }

    pub fn can_handoff(&self) -> bool {
        self.live_status().is_some_and(|status| {
            status.mode == "TEAM_PRIMARY_HOST"
                && status
                    .local_role
                    .as_deref()
                    .is_some_and(|role| matches!(role, "owner" | "admin" | "developer"))
        })
    }

    pub fn can_handoff_to(&self, target_device_id: &str) -> bool {
        self.can_handoff()
            && self.live_status().is_some_and(|status| {
                status.peers.iter().any(|peer| {
                    peer.device_record_id == target_device_id
                        && !peer.closed
                        && peer.host_eligible
                        && peer
                            .role
                            .as_deref()
                            .is_some_and(|role| matches!(role, "owner" | "admin" | "developer"))
                })
            })
    }

    pub fn selected_status(&self) -> Option<&TeamRuntimeStatus> {
        self.status.as_ref().filter(|status| {
            status.project_session_id == self.project_session_id && status.team_id == self.team_id
        })
    }

    pub fn live_status(&self) -> Option<&TeamRuntimeStatus> {
        self.selected_status().filter(|status| status.running)
    }

    pub fn apply_event(&mut self, event: TeamEvent) {
        if !self.is_selected_event(&event) {
            return;
        }
        if event.event_id.as_ref().is_some_and(|event_id| {
            self.activity
                .iter()
                .any(|existing| existing.event_id.as_deref() == Some(event_id.as_str()))
        }) || self.activity.contains(&event)
        {
            return;
        }
        self.activity.insert(0, event);
        self.activity.truncate(40);
    }

    pub fn apply_status(&mut self, status: TeamRuntimeStatus) {
        if !status.team_id.is_empty() {
            self.team_id = status.team_id.clone();
        }
        if !status.project_session_id.is_empty() {
            self.project_session_id = status.project_session_id.clone();
        }
        self.status = Some(status);
    }

    pub fn set_query_result(&mut self, result: TeamPeerQueryResult) {
        self.last_query = Some(result);
    }

    pub fn set_task_queue(&mut self, offers: Vec<TeamTaskOffer>) {
        self.task_queue = offers;
    }

    pub fn set_vault_status(&mut self, vault: VaultStatus) {
        self.vault = Some(vault);
    }

    pub fn set_claim_result(&mut self, result: TeamTaskClaimResult) {
        self.last_claim = Some(result);
    }

    pub fn set_transfer_result(&mut self, result: VaultTransferResult) {
        self.last_transfer = Some(result);
    }

    pub fn set_conflict_report(&mut self, report: TeamConflictReport) {
        self.last_conflicts = Some(report);
    }

    pub fn task_offer_params(&self) -> Result<TeamTaskOfferParams, String> {
        Ok(TeamTaskOfferParams {
            task_id: required(&self.task_id, "Task ID")?,
            goal: required(&self.offer_goal, "Task goal")?,
            paths: parse_optional_list(&self.paths),
            symbols: parse_optional_list(&self.symbols),
        })
    }

    pub fn claim_task_params(&self, task_id: &str) -> Result<TeamTaskClaimParams, String> {
        Ok(TeamTaskClaimParams {
            task_id: Some(required(task_id, "Task ID")?),
            paths: parse_optional_list(&self.paths),
            symbols: parse_optional_list(&self.symbols),
        })
    }

    pub fn peer_signing_key(&self, device_record_id: &str) -> Option<&str> {
        self.live_status()?
            .peers
            .iter()
            .find(|peer| peer.device_record_id == device_record_id && !peer.closed)
            .and_then(|peer| peer.signing_public_key.as_deref())
            .filter(|key| !key.trim().is_empty())
    }

    pub fn can_vault_transfer_to(&self, device_record_id: &str) -> bool {
        self.live_status().is_some_and(|status| status.running)
            && self.peer_signing_key(device_record_id).is_some()
    }

    pub fn vault_providers(&self) -> Result<Vec<String>, String> {
        parse_providers(&self.providers)
    }

    pub fn vault_params(&self, device_record_id: &str) -> Result<VaultTransferParams, String> {
        Ok(VaultTransferParams {
            peer_device_id: required(device_record_id, "Peer device ID")?,
            peer_signing_public_key: self
                .peer_signing_key(device_record_id)
                .ok_or_else(|| {
                    format!("No verified signing key is available for {device_record_id}.")
                })?
                .to_string(),
            providers: self.vault_providers()?,
        })
    }

    pub fn select_peer(&mut self, device_record_id: String) {
        self.peer_device_id = device_record_id;
        self.focus_field(SetupField::Question);
    }

    pub fn toggle_pin(&mut self) {
        if !self.busy {
            self.pin_note = !self.pin_note;
        }
    }

    pub fn toggle_blackboard(&mut self) {
        if !self.busy {
            self.blackboard_open = !self.blackboard_open;
        }
    }

    pub fn claim_params(&self) -> Result<TeamScopeClaimParams, String> {
        let ttl_seconds =
            self.ttl_seconds.trim().parse::<u32>().map_err(|_| {
                "Scope TTL must be a whole number from 1 to 300 seconds.".to_string()
            })?;
        if !(1..=300).contains(&ttl_seconds) {
            return Err("Scope TTL must be from 1 to 300 seconds.".into());
        }
        Ok(TeamScopeClaimParams {
            task_id: required(&self.task_id, "Task ID")?,
            paths: parse_list(&self.paths),
            symbols: parse_list(&self.symbols),
            ttl_seconds,
            claim_id: optional(&self.claim_id, "Claim ID")?,
            summary: optional(&self.scope_summary, "Scope summary")?,
        })
    }

    pub fn renew_params(
        &self,
        task_id: &str,
        claim_id: &str,
    ) -> Result<TeamScopeRenewParams, String> {
        let ttl_seconds =
            self.ttl_seconds.trim().parse::<u32>().map_err(|_| {
                "Scope TTL must be a whole number from 1 to 300 seconds.".to_string()
            })?;
        if !(1..=300).contains(&ttl_seconds) {
            return Err("Scope TTL must be from 1 to 300 seconds.".into());
        }
        Ok(TeamScopeRenewParams {
            task_id: required(task_id, "Task ID")?,
            claim_id: required(claim_id, "Claim ID")?,
            ttl_seconds,
            summary: optional(&self.scope_summary, "Scope summary")?,
        })
    }

    pub fn note_params(&self) -> Result<TeamBlackboardNoteParams, String> {
        Ok(TeamBlackboardNoteParams {
            body: required(&self.note_body, "Blackboard note")?,
            task_id: optional(&self.task_id, "Task ID")?,
            pinned: self.pin_note,
        })
    }

    pub fn contract_params(&self) -> Result<TeamContractChangeParams, String> {
        Ok(TeamContractChangeParams {
            task_id: required(&self.task_id, "Task ID")?,
            path: required(&self.contract_path, "Contract path")?,
            symbol: required(&self.contract_symbol, "Contract symbol")?,
            before: optional(&self.contract_before, "Before")?.unwrap_or_default(),
            after: optional(&self.contract_after, "After")?.unwrap_or_default(),
        })
    }

    pub fn query_params(
        &self,
        device_record_id: Option<&str>,
    ) -> Result<TeamPeerQueryParams, String> {
        Ok(TeamPeerQueryParams {
            device_record_id: required(
                device_record_id.unwrap_or(&self.peer_device_id),
                "Peer device ID",
            )?,
            question: required(&self.question, "Question")?,
            task_id: required(&self.task_id, "Task ID")?,
        })
    }

    pub fn connect_params(&self) -> Result<(String, String), String> {
        let transport = required(&self.transport, "Transport")?;
        if !matches!(transport.as_str(), "auto" | "webrtc" | "relay") {
            return Err("Transport must be auto, webrtc, or relay.".into());
        }
        Ok((required(&self.peer_device_id, "Peer device ID")?, transport))
    }

    pub fn enter_action(&self) -> TeamAction {
        match self.field {
            SetupField::Note => TeamAction::Note,
            SetupField::ContractAfter => TeamAction::Contract,
            SetupField::Question => TeamAction::Query,
            SetupField::Peer => TeamAction::Connect,
            SetupField::Goal => TeamAction::OfferTask,
            _ => TeamAction::Start,
        }
    }

    fn project_session_id(&self) -> Option<&str> {
        (!self.project_session_id.is_empty()).then_some(self.project_session_id.as_str())
    }

    fn fastlane(&self) -> Option<&TeamActivityStatus> {
        self.status.as_ref()?.activity.as_ref()
    }

    fn selected_value(&self) -> &str {
        self.field_value(self.field)
    }

    fn field_value(&self, field: SetupField) -> &str {
        match field {
            SetupField::Team => &self.team_id,
            SetupField::Session => &self.project_session_id,
            SetupField::Task => &self.task_id,
            SetupField::Paths => &self.paths,
            SetupField::Symbols => &self.symbols,
            SetupField::Ttl => &self.ttl_seconds,
            SetupField::ClaimId => &self.claim_id,
            SetupField::Summary => &self.scope_summary,
            SetupField::Goal => &self.offer_goal,
            SetupField::Providers => &self.providers,
            SetupField::Note => &self.note_body,
            SetupField::ContractPath => &self.contract_path,
            SetupField::ContractSymbol => &self.contract_symbol,
            SetupField::ContractBefore => &self.contract_before,
            SetupField::ContractAfter => &self.contract_after,
            SetupField::Peer => &self.peer_device_id,
            SetupField::Transport => &self.transport,
            SetupField::Question => &self.question,
        }
    }

    fn selected_value_mut(&mut self) -> &mut String {
        match self.field {
            SetupField::Team => &mut self.team_id,
            SetupField::Session => &mut self.project_session_id,
            SetupField::Task => &mut self.task_id,
            SetupField::Paths => &mut self.paths,
            SetupField::Symbols => &mut self.symbols,
            SetupField::Ttl => &mut self.ttl_seconds,
            SetupField::ClaimId => &mut self.claim_id,
            SetupField::Summary => &mut self.scope_summary,
            SetupField::Goal => &mut self.offer_goal,
            SetupField::Providers => &mut self.providers,
            SetupField::Note => &mut self.note_body,
            SetupField::ContractPath => &mut self.contract_path,
            SetupField::ContractSymbol => &mut self.contract_symbol,
            SetupField::ContractBefore => &mut self.contract_before,
            SetupField::ContractAfter => &mut self.contract_after,
            SetupField::Peer => &mut self.peer_device_id,
            SetupField::Transport => &mut self.transport,
            SetupField::Question => &mut self.question,
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        if self.busy {
            return;
        }
        let cursor = self.cursor.min(self.selected_value().len());
        self.selected_value_mut().insert_str(cursor, text);
        self.cursor = cursor + text.len();
    }

    pub fn backspace(&mut self) {
        if self.busy || self.cursor == 0 {
            return;
        }
        let value = self.selected_value();
        let previous = value[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let cursor = self.cursor;
        self.selected_value_mut()
            .replace_range(previous..cursor, "");
        self.cursor = previous;
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let value = self.selected_value();
        self.cursor = if delta < 0 {
            value[..self.cursor]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            value[self.cursor..]
                .char_indices()
                .nth(1)
                .map_or(value.len(), |(i, _)| self.cursor + i)
        };
    }

    pub fn focus_field(&mut self, field: SetupField) {
        self.field = field;
        self.cursor = self.selected_value().len();
    }

    pub fn mark_stopped(&mut self) {
        if let Some(status) = &mut self.status {
            status.running = false;
            status.mode = "stopped".into();
            status.peers.clear();
            status.connecting.clear();
            status.last_error = None;
        }
    }

    pub fn handle_key(&mut self, key: &str, text: Option<&str>) -> bool {
        match key {
            "tab" => {
                self.field = self.field.next();
                self.cursor = self.selected_value().len();
            }
            "backspace" => self.backspace(),
            "left" | "arrowleft" => self.move_cursor(-1),
            "right" | "arrowright" => self.move_cursor(1),
            "enter" | "escape" => return false,
            _ => {
                if let Some(text) = text {
                    self.insert_text(text);
                }
            }
        }
        true
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        cloud: Option<&CloudAuthStatus>,
        on_action: TeamActionHandler,
        on_field: TeamFieldHandler,
    ) -> Div {
        if !self.selected_status().is_some_and(|status| status.running) {
            return self.render_empty_state(theme, cloud, &on_action, &on_field);
        }
        let mut content = div()
            .id("teams_workspace_scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.mockup_canvas)
            .p(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(20.0))
            .child(self.render_header(theme))
            .child(self.render_setup(theme, &on_action, &on_field));

        if let Some(status) = self.selected_status() {
            content = content.child(self.render_status(status, theme, &on_action, &on_field));
            content = content.child(self.render_fastlane(theme, &on_action, &on_field));
        }
        if let Some(error) = &self.error {
            content = content.child(
                div()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .border_1()
                    .border_color(theme.rose_fg())
                    .text_color(theme.rose_fg())
                    .text_size(theme.font(13.0))
                    .child(error.clone()),
            );
        }
        div()
            .size_full()
            .child(content.child(self.render_activity(theme)))
    }

    /// What Teams shows before a project session is joined: what the
    /// feature is for, and a checklist that walks through joining one.
    fn render_empty_state(
        &self,
        theme: &HermesTheme,
        cloud: Option<&CloudAuthStatus>,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        let pitch = div()
            .flex_1()
            .min_w(px(280.0))
            .max_w(px(440.0))
            .flex()
            .flex_col()
            .gap(theme.space(16.0))
            .child(Self::avatar_cluster(theme))
            .child(
                div()
                    .text_size(theme.font(24.0))
                    .font_weight(theme.title_weight())
                    .line_height(relative(1.25))
                    .text_color(theme.mockup_text_bright)
                    .child("Build with your team, each on your own machine"),
            )
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .line_height(relative(1.5))
                    .text_color(theme.mockup_text_muted)
                    .child(
                        "Everyone runs their own agent locally. HEX keeps the whole team's \
                         turns in order, so you see each other's work as it lands.",
                    ),
            )
            .child(
                div()
                    .pt(theme.space(4.0))
                    .flex()
                    .flex_col()
                    .gap(theme.space(14.0))
                    .child(Self::benefit(
                        "workflow",
                        "One shared session",
                        "Every verified turn syncs to the whole team.",
                        theme,
                    ))
                    .child(Self::benefit(
                        "team",
                        "Split the work",
                        "Offer tasks, claim files, and ask a peer's agent questions.",
                        theme,
                    ))
                    .child(Self::benefit(
                        "shield",
                        "Code and keys stay put",
                        "Source and credentials are never stored on HEX servers.",
                        theme,
                    )),
            );

        let mut columns = div()
            .w_full()
            .max_w(px(960.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .justify_center()
            .gap(theme.space(40.0))
            .child(pitch)
            .child(self.render_setup_card(theme, cloud, on_action, on_field));
        if let Some(error) = &self.error {
            columns = columns.child(
                div()
                    .w_full()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .border_1()
                    .border_color(theme.rose_fg())
                    .text_color(theme.rose_fg())
                    .text_size(theme.font(13.0))
                    .child(error.clone()),
            );
        }
        div().size_full().child(
            div()
                .id("teams_workspace_scroll")
                .size_full()
                .overflow_y_scroll()
                .bg(theme.mockup_canvas)
                .p(theme.space(32.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(columns),
        )
    }

    fn render_setup_card(
        &self,
        theme: &HermesTheme,
        cloud: Option<&CloudAuthStatus>,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        let signed_in = cloud.is_some_and(|status| status.logged_in);
        let trusted = signed_in && cloud.is_some_and(|status| status.device_enrolled);
        let ids_ready =
            !self.team_id.trim().is_empty() && !self.project_session_id.trim().is_empty();

        let account = if signed_in {
            Self::setup_step(
                SetupStepState::Done,
                "1",
                "Signed in",
                cloud
                    .and_then(|status| status.email.clone())
                    .unwrap_or_else(|| "Your HEX account is connected.".into()),
                None,
                theme,
            )
        } else {
            Self::setup_step(
                SetupStepState::Current,
                "1",
                "Sign in to HEX",
                "Teammates find each other through your HEX account.".into(),
                Some(Self::action_button(
                    on_action,
                    TeamAction::SignIn,
                    "Sign in",
                    ButtonTone::Accent,
                    true,
                    theme,
                )),
                theme,
            )
        };
        let device = Self::setup_step(
            if trusted {
                SetupStepState::Done
            } else if signed_in {
                SetupStepState::Current
            } else {
                SetupStepState::Locked
            },
            "2",
            "This device is trusted",
            if trusted {
                "Peers can verify turns that come from this machine.".into()
            } else if signed_in {
                "It's enrolled when you start or join a session.".into()
            } else {
                "Happens automatically after you sign in.".into()
            },
            None,
            theme,
        );

        let rejoin_hint = (!self.team_id.trim().is_empty()
            && self.project_session_id.trim().is_empty())
        .then_some("Your last team is filled in. Add the session ID to rejoin.");
        let join_body = div()
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(self.render_field(theme, SetupField::Team, "Team ID", "team_…", on_field))
            .child(self.render_field(
                theme,
                SetupField::Session,
                "Project session ID",
                "proj_…",
                on_field,
            ))
            .when_some(rejoin_hint, |body, hint| {
                body.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_dim)
                        .child(hint),
                )
            })
            .child(div().flex().justify_end().child(Self::action_button(
                on_action,
                TeamAction::Start,
                "Join session",
                ButtonTone::Accent,
                signed_in && !self.busy && ids_ready,
                theme,
            )));
        let join = Self::setup_step(
            if signed_in {
                SetupStepState::Current
            } else {
                SetupStepState::Locked
            },
            "3",
            "Join a project session",
            "Your team owner can share these two IDs.".into(),
            None,
            theme,
        )
        .child(
            div()
                .pl(theme.space(34.0))
                .when(!signed_in, |body| body.opacity(0.5))
                .child(join_body),
        );

        div()
            .flex_1()
            .min_w(px(300.0))
            .max_w(px(420.0))
            .p(theme.space(20.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(18.0))
            .child(
                div()
                    .text_size(theme.font(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text_dim)
                    .child("GET SET UP"),
            )
            .child(account)
            .child(device)
            .child(join)
    }

    fn setup_step(
        state: SetupStepState,
        number: &str,
        title: &str,
        detail: String,
        action: Option<Stateful<Div>>,
        theme: &HermesTheme,
    ) -> Div {
        let badge = div()
            .size(px(22.0))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(theme.font(11.0))
            .font_weight(FontWeight::SEMIBOLD);
        let badge = match state {
            SetupStepState::Done => badge
                .bg(theme.sage_bg())
                .text_color(theme.sage_fg())
                .child(icon_svg("check", 12.0).text_color(theme.sage_fg())),
            SetupStepState::Current => badge
                .bg(theme.accent_tint_soft())
                .text_color(theme.accent_blue)
                .child(number.to_string()),
            SetupStepState::Locked => badge
                .border_1()
                .border_color(theme.mockup_border_strong)
                .text_color(theme.mockup_text_dim)
                .child(number.to_string()),
        };
        let locked = state == SetupStepState::Locked;
        div().flex().flex_col().gap(theme.space(10.0)).child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(theme.space(12.0))
                .child(badge)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme.space(2.0))
                        .child(
                            div()
                                .text_size(theme.font(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if locked {
                                    theme.mockup_text_dim
                                } else {
                                    theme.mockup_text
                                })
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(theme.font(12.0))
                                .text_color(if locked {
                                    theme.mockup_text_dim
                                } else {
                                    theme.mockup_text_muted
                                })
                                .truncate()
                                .child(detail),
                        ),
                )
                .when_some(action, |row, action| row.child(action)),
        )
    }

    fn benefit(icon: &str, title: &str, detail: &str, theme: &HermesTheme) -> Div {
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(theme.space(12.0))
            .child(
                div()
                    .size(px(28.0))
                    .flex_none()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_chip)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg(icon, 14.0).text_color(theme.mockup_text_muted)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(2.0))
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .text_color(theme.mockup_text_muted)
                            .child(detail.to_string()),
                    ),
            )
    }

    fn avatar_cluster(theme: &HermesTheme) -> Div {
        let colors = [theme.accent_blue, theme.sage_fg(), theme.warning_amber()];
        let mut row = div().flex().flex_row().items_center();
        for (index, color) in colors.into_iter().enumerate() {
            row = row.child(
                div()
                    .size(px(36.0))
                    .when(index > 0, |avatar| avatar.ml(-theme.space(10.0)))
                    .rounded_full()
                    .border_2()
                    .border_color(theme.mockup_canvas)
                    .bg(theme.mockup_surface_raised)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg("device", 16.0).text_color(color)),
            );
        }
        row.child(
            div()
                .ml(theme.space(12.0))
                .px(theme.space(8.0))
                .py(theme.space(3.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_chip)
                .text_size(theme.font(11.0))
                .text_color(theme.mockup_text_muted)
                .child("Teams"),
        )
    }

    pub fn render_session_header(
        &self,
        theme: &HermesTheme,
        on_open: TeamActionHandler,
    ) -> Option<Stateful<Div>> {
        let status = self.live_status()?;
        let coordinator = status.primary_device_record_id.as_deref()
            == Some(status.local_device_id.as_str())
            || (status.primary_device_record_id.is_none() && status.mode == "TEAM_PRIMARY_HOST");
        let connected = status
            .peers
            .iter()
            .filter(|peer| !peer.closed)
            .collect::<Vec<_>>();
        let mut peers = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(8.0))
            .flex_wrap();
        if connected.is_empty() && status.connecting.is_empty() {
            peers = peers.child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_muted)
                    .child("No authenticated peer links yet"),
            );
        }
        peers =
            peers.children(connected.into_iter().map(|peer| {
                let transport = match peer.transport.as_deref() {
                    Some("webrtc") => "direct",
                    Some("relay") => "relay",
                    Some("auto") | None => "connecting",
                    Some(other) => other,
                };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(5.0))
                    .max_w(px(190.0))
                    .child(div().size(px(6.0)).flex_none().rounded_full().bg(
                        if transport == "relay" {
                            theme.warning_amber()
                        } else if transport == "connecting" {
                            theme.mockup_text_dim
                        } else {
                            theme.sage_fg()
                        },
                    ))
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(peer.device_record_id.clone()),
                    )
                    .child(self.chip(
                        transport,
                        if transport == "relay" {
                            theme.warning_amber()
                        } else {
                            theme.mockup_text_dim
                        },
                        theme,
                    ))
            }));
        peers = peers.children(status.connecting.iter().map(|device_record_id| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(5.0))
                .max_w(px(190.0))
                .child(
                    div()
                        .size(px(6.0))
                        .flex_none()
                        .rounded_full()
                        .bg(theme.mockup_text_dim),
                )
                .child(
                    div()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(device_record_id.clone()),
                )
                .child(self.chip("connecting", theme.mockup_text_dim, theme))
        }));
        Some(
            div()
                .id("team_session_header")
                .debug_selector(|| "team_session_header".to_string())
                .w_full()
                .flex_none()
                .min_h(px(44.0))
                .px(theme.space(20.0))
                .py(theme.space(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(10.0))
                .border_b_1()
                .border_color(theme.mockup_border)
                .bg(theme.mockup_surface)
                .cursor_pointer()
                .on_click(
                    move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                        on_open(TeamAction::Open, event, window, cx);
                    },
                )
                .child(
                    div()
                        .text_color(theme.accent_blue)
                        .child(icon_svg("team", 16.0)),
                )
                .child(
                    div()
                        .max_w(px(210.0))
                        .text_size(theme.font(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.mockup_text)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(status.project_session_id.clone()),
                )
                .child(self.chip(
                    if coordinator {
                        "Coordinator"
                    } else {
                        "Replica"
                    },
                    theme.accent_blue,
                    theme,
                ))
                .child(self.chip(
                    &format!("Epoch {}", status.host_epoch),
                    theme.mockup_text_muted,
                    theme,
                ))
                .child(self.chip(
                    &format!(
                        "Turn {} / {}",
                        status.applied_turn_seq, status.committed_turn_seq
                    ),
                    theme.mockup_text_muted,
                    theme,
                ))
                .when(status.pending_turns > 0, |header| {
                    header.child(self.chip(
                        &format!("{} queued", status.pending_turns),
                        theme.warning_amber(),
                        theme,
                    ))
                })
                .child(peers)
                .child(
                    div()
                        .flex_none()
                        .text_size(theme.font(11.0))
                        .text_color(theme.accent_blue)
                        .child("Open Teams"),
                ),
        )
    }

    fn render_header(&self, theme: &HermesTheme) -> Div {
        div().flex().flex_col().gap(theme.space(6.0))
            .child(div().flex().items_center().gap(theme.space(10.0))
                .child(div().text_color(theme.accent_blue).child(icon_svg("team", 16.0)))
                .child(div().text_size(theme.font(24.0)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text).child("Teams")))
            .child(div().text_size(theme.font(13.0)).text_color(theme.mockup_text_muted)
                .child("Peer-executed turns, sequenced by a rotating Coordinator. Source and credentials stay on each device."))
    }

    fn render_setup(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        let fields = div()
            .flex()
            .flex_row()
            .gap(theme.space(12.0))
            .child(self.render_field(theme, SetupField::Team, "Team ID", "team_…", on_field))
            .child(self.render_field(
                theme,
                SetupField::Session,
                "Project session ID",
                "proj_…",
                on_field,
            ));
        div()
            .p(theme.space(16.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(12.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Project session"),
            )
            .child(fields)
            .child(div().flex().justify_end().child(Self::action_button(
                on_action,
                TeamAction::Start,
                if self.selected_status().is_some_and(|s| s.running) {
                    "Running"
                } else {
                    "Start session"
                },
                ButtonTone::Accent,
                !self.busy && !self.team_id.is_empty() && !self.project_session_id.is_empty(),
                theme,
            )))
    }

    fn render_status(
        &self,
        status: &TeamRuntimeStatus,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        let coordinator = status.mode == "TEAM_PRIMARY_HOST";
        div().flex().flex_col().gap(theme.space(14.0))
            .child(div().flex().flex_row().items_center().gap(theme.space(8.0)).flex_wrap()
                .child(self.chip(if coordinator { "Coordinator" } else { "Replica" }, theme.accent_blue, theme))
                .child(self.chip(&format!("Epoch {}", status.host_epoch), theme.mockup_text_muted, theme))
                .child(self.chip(&format!("Turn {} / {}", status.applied_turn_seq, status.committed_turn_seq), theme.mockup_text_muted, theme))
                .child(self.chip(&format!("{} queued", status.pending_turns), if status.pending_turns > 0 { theme.warning_amber() } else { theme.mockup_text_muted }, theme)))
                .child(self.chip(status.local_role.as_deref().unwrap_or("role unknown"), theme.mockup_text_muted, theme))
                .when(status.approvals.as_ref().is_some_and(|approvals| !approvals.incoming.is_empty()), |pending| {
                    pending.child(self.chip(&format!("{} approvals", status.approvals.as_ref().map_or(0, |approvals| approvals.incoming.len())), theme.warning_amber(), theme))
                })
            .child(div().flex().flex_row().gap(theme.space(8.0)).flex_wrap()
                .child(Self::action_button(on_action, TeamAction::Refresh, "Refresh", ButtonTone::Neutral, !self.busy, theme))
                .child(Self::action_button(on_action, TeamAction::Flush, "Flush turns", ButtonTone::Neutral, status.running && !self.busy, theme))
                .child(Self::action_button(on_action, TeamAction::Stop, "Stop", ButtonTone::Destructive, status.running && !self.busy, theme)))
            .child(self.render_approvals(status, theme, on_action))
            .child(div().text_size(theme.font(11.0)).text_color(theme.mockup_text_dim)
                .child(format!("Session {} · Coordinator {}", status.project_session_id,
                    status.primary_device_record_id.as_deref().unwrap_or("electing"))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Peers & transport"),
                    )
                    .when(status.peers.is_empty(), |empty| {
                        empty.child(
                            div()
                                .p(theme.space(14.0))
                                .rounded(px(crate::theme::RadiusTokens::ROW))
                                .bg(theme.mockup_surface)
                                .text_size(theme.font(13.0))
                                .text_color(theme.mockup_text_muted)
                                .child("No authenticated peer links yet. Eligible online peers connect automatically."),
                        )
                    })
                    .children(status.peers.iter().map(|peer| {
                        let transport = peer.transport.as_deref().unwrap_or("connecting");
                        div()
                            .p(theme.space(12.0))
                            .rounded(px(crate::theme::RadiusTokens::ROW))
                            .bg(theme.mockup_surface)
                            .border_1()
                            .border_color(theme.mockup_border)
                            .flex()
                            .flex_col()
                            .gap(theme.space(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(theme.space(10.0))
                                    .child(
                                        div()
                                            .size(px(8.0))
                                            .rounded_full()
                                            .bg(if peer.closed { theme.rose_fg() } else { theme.sage_fg() }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(theme.space(2.0))
                                            .child(
                                                div()
                                                    .text_size(theme.font(13.0))
                                                    .text_color(theme.mockup_text)
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(peer.device_record_id.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(theme.font(11.0))
                                                    .text_color(theme.mockup_text_muted)
                                                    .child(format!(
                                                        "{} · {} pending",
                                                        peer.role.as_deref().unwrap_or("peer"),
                                                        peer.pending_turns
                                                    )),
                                            ),
                                    )
                                    .child(self.chip(
                                        transport,
                                        if transport == "relay" {
                                            theme.warning_amber()
                                        } else {
                                            theme.mockup_text_muted
                                        },
                                        theme,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(theme.space(8.0))
                                    .flex_wrap()
                                    .child(self.chip(
                                        &format!("{} scopes", peer.pending_scopes),
                                        theme.mockup_text_muted,
                                        theme,
                                    ))
                                    .child(self.chip(
                                        &format!("{} activities", peer.pending_activities),
                                        theme.mockup_text_muted,
                                        theme,
                                    ))
                                    .child(self.chip(
                                        &format!("{} queued events", peer.activity_queue),
                                        theme.mockup_text_muted,
                                        theme,
                                    ))
                                    .child(self.chip(
                                        &format!("{} queries", peer.pending_queries),
                                        theme.mockup_text_muted,
                                        theme,
                                    ))
                                    .child(self.chip(
                                        &format!("{} approvals", peer.pending_approvals),
                                        if peer.pending_approvals > 0 { theme.warning_amber() } else { theme.mockup_text_muted },
                                        theme,
                                    ))
                                    .when(peer.receiving_turn, |receiving| {
                                        receiving.child(self.chip(
                                            "receiving turn",
                                            theme.warning_amber(),
                                            theme,
                                        ))
                                    })
                                    .child(Self::action_button(
                                        on_action,
                                        TeamAction::QueryPeer(peer.device_record_id.clone()),
                                        "Ask",
                                        ButtonTone::Neutral,
                                        !self.busy,
                                        theme,
                                    ))
                                    .child(Self::action_button(
                                        on_action,
                                        TeamAction::Disconnect(peer.device_record_id.clone()),
                                        "Disconnect",
                                        ButtonTone::Neutral,
                                        !self.busy,
                                        theme,
                                    )),
                            )
                    }))
            )
            .child(div().p(theme.space(14.0)).rounded(px(crate::theme::RadiusTokens::ROW)).bg(theme.mockup_surface).border_1()
                .border_color(theme.mockup_border).flex().flex_col().gap(theme.space(10.0))
                .child(div().text_size(theme.font(13.0)).font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text).child("Manual peer connection"))
                .child(div().flex().flex_row().gap(theme.space(12.0)).flex_wrap()
                    .child(self.render_field(theme, SetupField::Peer, "Peer device ID", "dev_…", on_field))
                    .child(self.render_field(theme, SetupField::Transport, "Transport", "auto · webrtc · relay", on_field)))
                .child(div().flex().justify_end()
                    .child(Self::action_button(on_action, TeamAction::Connect, "Connect peer", ButtonTone::Neutral,
                        status.running && !self.busy && !self.peer_device_id.is_empty(), theme)))
                    .when(self.can_handoff(), |handoff| {
                        handoff.child(Self::action_button(on_action, TeamAction::Handoff(self.peer_device_id.clone()),
                            "Handoff Coordinator", ButtonTone::Accent,
                            status.running && !self.busy && !self.peer_device_id.is_empty()
                                && self.can_handoff_to(&self.peer_device_id), theme))
                    }))
    }

    fn render_approvals(
        &self,
        status: &TeamRuntimeStatus,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
    ) -> Div {
        let Some(approvals) = &status.approvals else {
            return div();
        };
        let eligible = matches!(
            approvals.local_role.as_str(),
            "owner" | "admin" | "developer"
        );
        div()
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Peer approvals"),
            )
            .when(approvals.incoming.is_empty(), |empty| {
                empty.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No peer is waiting for a signed decision."),
                )
            })
            .children(approvals.incoming.iter().map(|request| {
                div()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_col()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_wrap()
                            .gap(theme.space(8.0))
                            .child(self.chip(&request.risk_class, theme.warning_amber(), theme))
                            .child(
                                div()
                                    .text_size(theme.font(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text)
                                    .child(request.tool_name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .child(request.summary.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child(format!(
                                "{} · task {} · epoch {} · expires {}",
                                request.author_device_record_id,
                                request.task_id,
                                request.host_epoch,
                                request.expires_at
                            )),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(format!("Exact arguments SHA-256: {}", request.args_sha256)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(theme.space(8.0))
                            .child(Self::action_button(
                                on_action,
                                TeamAction::Deny(request.request_id.clone()),
                                "Deny",
                                ButtonTone::Destructive,
                                eligible && status.running && !self.busy,
                                theme,
                            ))
                            .child(Self::action_button(
                                on_action,
                                TeamAction::Approve(request.request_id.clone()),
                                "Approve exact invocation",
                                ButtonTone::Accent,
                                eligible && status.running && !self.busy,
                                theme,
                            )),
                    )
            }))
            .when(!approvals.outgoing.is_empty(), |outgoing| {
                outgoing.child(
                    div()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_muted)
                        .child(format!(
                            "{} local approval{} waiting for a peer.",
                            approvals.outgoing.len(),
                            if approvals.outgoing.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        )),
                )
            })
    }

    fn render_fastlane(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        let Some(fastlane) = self.fastlane() else {
            return div().p(theme.space(14.0)).rounded(px(crate::theme::RadiusTokens::ROW)).bg(theme.mockup_surface)
                .text_size(theme.font(13.0)).text_color(theme.mockup_text_muted)
                .child("Fast-lane state is unavailable. Refresh the session to load signed peer activity.");
        };
        let mut content = div().flex().flex_col().gap(theme.space(16.0))
            .child(div().flex().flex_row().items_center().justify_between()
                .child(div().text_size(theme.font(16.0)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text).child("Live collaboration"))
                .child(Self::action_button(on_action, TeamAction::ToggleBlackboard,
                    if self.blackboard_open { "Hide blackboard" } else { "Open blackboard" },
                    ButtonTone::Neutral, !self.busy, theme)))
            .when(fastlane.store.corrupt, |warning| {
                warning.child(
                    div()
                        .p(theme.space(12.0))
                        .rounded(px(crate::theme::RadiusTokens::ROW))
                        .border_1()
                        .border_color(theme.rose_fg())
                        .text_size(theme.font(12.0))
                        .text_color(theme.rose_fg())
                        .child("The local activity journal is corrupt. Existing verified state is shown, but new activity is rejected until the journal is repaired."),
                )
            })
            .child(self.render_peer_states(fastlane, theme))
            .child(self.render_recent_activity(fastlane, theme))
            .child(self.render_scopes(fastlane, theme, on_action))
            .child(self.render_scope_controls(theme, on_action, on_field))
            .child(self.render_task_queue(theme, on_action, on_field))
            .child(self.render_query_controls(theme, on_action, on_field))
            .child(self.render_vault(theme, on_action, on_field));
        if self.blackboard_open {
            content = content
                .child(self.render_blackboard(fastlane, theme))
                .child(self.render_note_controls(theme, on_action, on_field))
                .child(self.render_contract_controls(theme, on_action, on_field));
        }
        if let Some(result) = &self.last_query {
            content = content.child(
                div()
                    .p(theme.space(14.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_col()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .text_size(theme.font(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.accent_blue)
                            .child(format!("Answer from {}", result.device_record_id)),
                    )
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .text_color(theme.mockup_text)
                            .child(result.answer.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child(format!(
                                "{} · {}",
                                if result.cached { "cached" } else { "uncached" },
                                if result.shared {
                                    "shared"
                                } else {
                                    "local only"
                                }
                            )),
                    ),
            );
        }
        content
    }

    fn render_peer_states(&self, fastlane: &TeamActivityStatus, theme: &HermesTheme) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Peer state"),
            )
            .when(fastlane.peer_state.is_empty(), |c| {
                c.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No peer state events in this epoch."),
                )
            })
            .children(fastlane.peer_state.iter().take(8).map(|event| {
                div()
                    .p(theme.space(10.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(
                        self.chip(
                            event
                                .data
                                .get("state")
                                .and_then(|v| v.as_str())
                                .unwrap_or(&event.kind),
                            theme.accent_blue,
                            theme,
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(event.summary.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(event.author_device_record_id.clone()),
                    )
            }))
    }

    fn render_recent_activity(&self, fastlane: &TeamActivityStatus, theme: &HermesTheme) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Verified activity"),
            )
            .when(fastlane.recent.is_empty(), |empty| {
                empty.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No signed fast-lane events in this epoch."),
                )
            })
            .children(fastlane.recent.iter().take(12).map(|event| {
                div()
                    .p(theme.space(10.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(self.chip(&event.kind, theme.accent_blue, theme))
                    .child(self.chip("signed", theme.sage_fg(), theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(event.summary.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(event.author_device_record_id.clone()),
                    )
            }))
    }

    fn render_scopes(
        &self,
        fastlane: &TeamActivityStatus,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
    ) -> Div {
        let local_device_id = self
            .status
            .as_ref()
            .map(|status| status.local_device_id.as_str());
        div()
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Active scopes"),
                    )
                    .child(self.chip(
                        &format!(
                                "{} conflicts",
                                fastlane
                                    .scope_locks
                                    .iter()
                                    .filter(|lock| lock.conflicts)
                                    .count()
                            ),
                        theme.warning_amber(),
                        theme,
                    )),
            )
            .when(fastlane.scope_locks.is_empty(), |c| {
                c.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No active file or symbol claims."),
                )
            })
            .children(
                fastlane
                    .scope_locks
                    .iter()
                    .map(|lock| self.render_scope(lock, local_device_id, theme, on_action)),
            )
    }

    fn render_scope(
        &self,
        lock: &TeamScopeLock,
        local_device_id: Option<&str>,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
    ) -> Div {
        let event = &lock.event;
        let task_id = event
            .data
            .get("task_id")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let claim_id = event
            .data
            .get("claim_id")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let owned = local_device_id == Some(event.author_device_record_id.as_str());
        div()
            .p(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(if lock.conflicts {
                theme.warning_amber()
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(theme.space(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .flex_wrap()
                    .child(self.chip(
                        if lock.conflicts {
                            "Conflict"
                        } else {
                            "Claimed"
                        },
                        if lock.conflicts {
                            theme.warning_amber()
                        } else {
                            theme.sage_fg()
                        },
                        theme,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .child(event.summary.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(format!(
                                "{} · expires {}",
                                event.author_device_record_id, lock.expires_at
                            )),
                    ),
            )
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_muted)
                    .child(format!(
                        "{}{}",
                        event.paths.join(", "),
                        if event.symbols.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", event.symbols.join(", "))
                        }
                    )),
            )
            .when(owned && !task_id.is_empty() && !claim_id.is_empty(), |c| {
                c.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(theme.space(8.0))
                        .child(Self::action_button(
                            on_action,
                            TeamAction::Renew {
                                task_id: task_id.into(),
                                claim_id: claim_id.into(),
                            },
                            "Renew",
                            ButtonTone::Neutral,
                            !self.busy,
                            theme,
                        ))
                        .child(Self::action_button(
                            on_action,
                            TeamAction::Release {
                                task_id: task_id.into(),
                                claim_id: claim_id.into(),
                            },
                            "Release",
                            ButtonTone::Neutral,
                            !self.busy,
                            theme,
                        )),
                )
            })
    }

    fn render_scope_controls(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        div()
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Claim a soft scope"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(theme.space(12.0))
                    .flex_wrap()
                    .child(self.render_field(
                        theme,
                        SetupField::Task,
                        "Task ID",
                        "task_…",
                        on_field,
                    ))
                    .child(self.render_field(
                        theme,
                        SetupField::Ttl,
                        "TTL seconds",
                        "120",
                        on_field,
                    ))
                    .child(self.render_field(
                        theme,
                        SetupField::ClaimId,
                        "Claim ID (optional)",
                        "reuse to renew",
                        on_field,
                    )),
            )
            .child(self.render_field(
                theme,
                SetupField::Paths,
                "Paths (comma separated)",
                "src/parser.rs, src/lib.rs",
                on_field,
            ))
            .child(self.render_field(
                theme,
                SetupField::Symbols,
                "Symbols (comma separated)",
                "parse, Parser",
                on_field,
            ))
            .child(self.render_field(
                theme,
                SetupField::Summary,
                "Summary",
                "Editing parser",
                on_field,
            ))
            .child(div().flex().justify_end().child(Self::action_button(
                on_action,
                TeamAction::Claim,
                "Claim scope",
                ButtonTone::Accent,
                !self.busy && !self.task_id.is_empty(),
                theme,
            )))
    }

    fn render_query_controls(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        div()
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Ask a peer"),
            )
            .child(self.render_field(theme, SetupField::Peer, "Peer device ID", "dev_…", on_field))
            .child(self.render_field(
                theme,
                SetupField::Question,
                "Question",
                "Which interface is canonical?",
                on_field,
            ))
            .child(div().flex().justify_end().child(Self::action_button(
                on_action,
                TeamAction::Query,
                "Ask peer",
                ButtonTone::Neutral,
                !self.busy
                    && !self.peer_device_id.is_empty()
                    && !self.question.is_empty()
                    && !self.task_id.is_empty(),
                theme,
            )))
    }

    fn render_task_queue(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        div()
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Shared task queue"),
                    )
                    .child(self.chip(
                        &format!("{} open", self.task_queue.len()),
                        theme.accent_blue,
                        theme,
                    )),
            )
            .when(self.task_queue.is_empty(), |empty| {
                empty.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No open offers. Refresh the session to load the signed queue."),
                )
            })
            .children(
                self.task_queue
                    .iter()
                    .map(|offer| self.render_offer(offer, theme, on_action)),
            )
            .when_some(self.last_claim.as_ref(), |c, claim| {
                c.child(
                    div()
                        .p(theme.space(10.0))
                        .rounded(px(crate::theme::RadiusTokens::ROW))
                        .border_1()
                        .border_color(theme.sage_fg())
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text)
                        .child(format!(
                            "Claimed {} ({}) by {} — offered by {}",
                            claim.task_id,
                            claim.claim_id,
                            if claim.claimed_by.is_empty() {
                                "you"
                            } else {
                                &claim.claimed_by
                            },
                            if claim.offered_by.is_empty() {
                                "unknown"
                            } else {
                                &claim.offered_by
                            }
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Offer a task"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(theme.space(12.0))
                            .flex_wrap()
                            .child(self.render_field(
                                theme,
                                SetupField::Task,
                                "Task ID",
                                "task_…",
                                on_field,
                            ))
                            .child(self.render_field(
                                theme,
                                SetupField::Goal,
                                "Goal",
                                "Rewrite the parser",
                                on_field,
                            )),
                    )
                    .child(div().flex().justify_end().child(Self::action_button(
                        on_action,
                        TeamAction::OfferTask,
                        "Offer task",
                        ButtonTone::Accent,
                        !self.busy
                            && !self.task_id.trim().is_empty()
                            && !self.offer_goal.trim().is_empty(),
                        theme,
                    ))),
            )
    }

    fn render_offer(
        &self,
        offer: &TeamTaskOffer,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
    ) -> Div {
        let scope = if offer.paths.is_empty() && offer.symbols.is_empty() {
            String::new()
        } else if offer.symbols.is_empty() {
            offer.paths.join(", ")
        } else if offer.paths.is_empty() {
            format!("· {}", offer.symbols.join(", "))
        } else {
            format!("{} · {}", offer.paths.join(", "), offer.symbols.join(", "))
        };
        div()
            .p(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .flex_wrap()
                    .child(self.chip(&offer.data.task_id, theme.accent_blue, theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(offer.data.goal.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(offer.author_device_record_id.clone()),
                    ),
            )
            .when(!scope.is_empty(), |c| {
                c.child(
                    div()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_muted)
                        .child(scope),
                )
            })
            .child(div().flex().justify_end().child(Self::action_button(
                on_action,
                TeamAction::ClaimTask {
                    task_id: offer.data.task_id.clone(),
                },
                "Claim task",
                ButtonTone::Neutral,
                !self.busy,
                theme,
            )))
    }

    fn render_vault(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        let vault = self.vault.as_ref();
        let stored = vault
            .map(|vault| vault.providers.clone())
            .unwrap_or_default();
        let keychain = vault.map(|vault| vault.keychain_available).unwrap_or(false);
        div().p(theme.space(14.0)).rounded(px(crate::theme::RadiusTokens::ROW)).bg(theme.mockup_surface).border_1()
            .border_color(theme.mockup_border).flex().flex_col().gap(theme.space(10.0))
            .child(div().flex().flex_row().items_center().gap(theme.space(8.0)).flex_wrap()
                .child(div().text_size(theme.font(14.0)).font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text).child("Provider key vault"))
                .child(self.chip(if keychain { "Keychain ready" } else { "Keychain unavailable" },
                    if keychain { theme.sage_fg() } else { theme.warning_amber() }, theme))
                .child(self.chip(&format!("{} keys", stored.len()), theme.accent_blue, theme)))
            .child(div().text_size(theme.font(11.0)).text_color(theme.mockup_text_muted)
                .child("Provider keys stay in the OS keychain and move directly between devices over the encrypted peer session — never through the backend."))
            .when(!stored.is_empty(), |c| c.child(div().flex().flex_row().gap(theme.space(6.0)).flex_wrap()
                .children(stored.iter().map(|provider| {
                    div().flex().flex_row().items_center().gap(theme.space(4.0))
                        .child(self.chip(provider, theme.accent_blue, theme))
                        .child(Self::action_button(on_action, TeamAction::VaultActivate(provider.clone()),
                            "Activate", ButtonTone::Neutral, !self.busy && keychain, theme))
                }))))
            .child(self.render_field(theme, SetupField::Providers,
                "Providers (comma separated)", "anthropic, openai", on_field))
            .child(self.render_peers_vault(theme, on_action))
            .when_some(self.last_transfer.as_ref(), |c, transfer| {
                c.child(div().text_size(theme.font(11.0)).text_color(theme.mockup_text_muted)
                    .child(if transfer.pushed.is_empty() {
                        format!("Pulled {} from {}.", transfer.imported.join(", "), transfer.peer_device_record_id)
                    } else {
                        format!("Pushed {} to {}.", transfer.pushed.join(", "), transfer.peer_device_record_id)
                    }))
            })
            .when_some(self.last_conflicts.as_ref(), |c, report| {
                c.child(div().text_size(theme.font(11.0)).text_color(theme.mockup_text_muted)
                    .child(if !report.checked {
                        format!("Conflict check skipped: {}", report.reason.as_deref().unwrap_or("jj is unavailable"))
                    } else if report.reported.is_empty() {
                        "No jj conflicts need reconciliation.".to_string()
                    } else {
                        format!("{} conflict change{}: {}", report.reported.len(),
                            if report.reported.len() == 1 { "" } else { "s" },
                            report.reported.iter().map(|entry| entry.change_id.as_str()).collect::<Vec<_>>().join(", "))
                    }))
            })
            .child(div().flex().justify_end()
                .child(Self::action_button(on_action, TeamAction::CheckConflicts,
                    "Check jj conflicts", ButtonTone::Neutral, !self.busy, theme)))
    }

    fn render_peers_vault(&self, theme: &HermesTheme, on_action: &TeamActionHandler) -> Div {
        let Some(status) = self.live_status() else {
            return div()
                .text_size(theme.font(12.0))
                .text_color(theme.mockup_text_muted)
                .child("Start the runtime to transfer keys with enrolled peers.");
        };
        div().flex().flex_col().gap(theme.space(6.0)).children(
            status.peers.iter().filter(|peer| !peer.closed).map(|peer| {
                let ready = self.can_vault_transfer_to(&peer.device_record_id);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .flex_wrap()
                    .child(
                        div()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .child(peer.device_record_id.clone()),
                    )
                    .child(div().flex_1())
                    .child(Self::action_button(
                        on_action,
                        TeamAction::VaultPull {
                            device_record_id: peer.device_record_id.clone(),
                        },
                        "Pull keys",
                        ButtonTone::Neutral,
                        ready && !self.busy,
                        theme,
                    ))
                    .child(Self::action_button(
                        on_action,
                        TeamAction::VaultPush {
                            device_record_id: peer.device_record_id.clone(),
                        },
                        "Push keys",
                        ButtonTone::Neutral,
                        ready && !self.busy,
                        theme,
                    ))
            }),
        )
    }

    fn render_blackboard(&self, fastlane: &TeamActivityStatus, theme: &HermesTheme) -> Div {
        div()
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Blackboard"),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child(format!("{} journal events", fastlane.store.journal_events)),
                    ),
            )
            .when(fastlane.blackboard.is_empty(), |c| {
                c.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No notes, contract changes, or cached answers yet."),
                )
            })
            .children(
                fastlane
                    .blackboard
                    .iter()
                    .take(20)
                    .map(|event| self.render_blackboard_event(event, theme)),
            )
    }

    fn render_blackboard_event(&self, event: &TeamActivityEvent, theme: &HermesTheme) -> Div {
        let pinned = event
            .data
            .get("pinned")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let contract_detail = event
            .data
            .get("before")
            .and_then(|value| value.as_str())
            .zip(event.data.get("after").and_then(|value| value.as_str()))
            .map(|(before, after)| format!("{before} → {after}"));
        let detail = if let Some(answer) = event.data.get("answer").and_then(|value| value.as_str())
        {
            answer.to_string()
        } else if let Some(body) = event.data.get("body").and_then(|value| value.as_str()) {
            body.to_string()
        } else if let Some(contract_detail) = contract_detail {
            contract_detail
        } else {
            event.summary.clone()
        };
        div()
            .p(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_sidebar)
            .flex()
            .flex_col()
            .gap(theme.space(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(self.chip(
                        event.kind.as_str(),
                        if pinned {
                            theme.warning_amber()
                        } else {
                            theme.accent_blue
                        },
                        theme,
                    ))
                    .when(pinned, |c| {
                        c.child(self.chip("Pinned", theme.warning_amber(), theme))
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(event.author_device_record_id.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text)
                    .child(detail),
            )
            .when(!event.paths.is_empty() || !event.symbols.is_empty(), |c| {
                c.child(
                    div()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_muted)
                        .child(format!(
                            "{}{}",
                            event.paths.join(", "),
                            if event.symbols.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", event.symbols.join(", "))
                            }
                        )),
                )
            })
    }

    fn render_note_controls(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        div()
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Publish a blackboard note"),
            )
            .child(self.render_field(
                theme,
                SetupField::Note,
                "Note",
                "Architectural invariant or coordination note",
                on_field,
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(Self::action_button(
                        on_action,
                        TeamAction::TogglePin,
                        if self.pin_note {
                            "Pinned: on"
                        } else {
                            "Pinned: off"
                        },
                        ButtonTone::Neutral,
                        !self.busy,
                        theme,
                    ))
                    .child(Self::action_button(
                        on_action,
                        TeamAction::Note,
                        "Publish note",
                        ButtonTone::Accent,
                        !self.busy && !self.note_body.is_empty(),
                        theme,
                    )),
            )
    }

    fn render_contract_controls(
        &self,
        theme: &HermesTheme,
        on_action: &TeamActionHandler,
        on_field: &TeamFieldHandler,
    ) -> Div {
        div()
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Publish a contract change"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(theme.space(12.0))
                    .flex_wrap()
                    .child(self.render_field(
                        theme,
                        SetupField::ContractPath,
                        "Path",
                        "src/api.rs",
                        on_field,
                    ))
                    .child(self.render_field(
                        theme,
                        SetupField::ContractSymbol,
                        "Public symbol",
                        "run",
                        on_field,
                    )),
            )
            .child(self.render_field(
                theme,
                SetupField::ContractBefore,
                "Before",
                "Previous signature",
                on_field,
            ))
            .child(self.render_field(
                theme,
                SetupField::ContractAfter,
                "After",
                "New signature",
                on_field,
            ))
            .child(div().flex().justify_end().child(Self::action_button(
                on_action,
                TeamAction::Contract,
                "Publish contract",
                ButtonTone::Accent,
                !self.busy
                    && !self.task_id.is_empty()
                    && !self.contract_path.is_empty()
                    && !self.contract_symbol.is_empty(),
                theme,
            )))
    }

    fn render_activity(&self, theme: &HermesTheme) -> Div {
        div()
            .p(theme.space(16.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Live activity"),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child("Verified runtime events"),
                    ),
            )
            .when(self.activity.is_empty(), |c| {
                c.child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_muted)
                        .child("No team events in this desktop session yet."),
                )
            })
            .children(self.activity.iter().take(12).map(|event| {
                let warning = event.kind == "team/runtime_error";
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(10.0))
                    .py(theme.space(6.0))
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .child(div().size(px(6.0)).rounded_full().bg(if warning {
                        theme.rose_fg()
                    } else {
                        theme.accent_blue
                    }))
                    .child(
                        div()
                            .flex_1()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .child(event.kind.clone()),
                    )
                    .when(event.activity_kind.is_some(), |c| {
                        c.child(self.chip(
                            event.activity_kind.as_deref().unwrap_or(""),
                            theme.accent_blue,
                            theme,
                        ))
                    })
                    .when(event.relayed == Some(true), |c| {
                        c.child(self.chip("relayed", theme.mockup_text_muted, theme))
                    })
                    .when(event.duplicate == Some(true), |c| {
                        c.child(self.chip("duplicate", theme.warning_amber(), theme))
                    })
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child(
                                event
                                    .turn_seq
                                    .map(|seq| format!("turn {seq}"))
                                    .unwrap_or_else(|| {
                                        event
                                            .host_epoch
                                            .map(|epoch| format!("epoch {epoch}"))
                                            .unwrap_or_default()
                                    }),
                            ),
                    )
            }))
    }

    fn render_field(
        &self,
        theme: &HermesTheme,
        field: SetupField,
        label: &str,
        placeholder: &str,
        on_field: &TeamFieldHandler,
    ) -> Stateful<Div> {
        let on_field = on_field.clone();
        text_field(
            label,
            self.field_value(field),
            self.cursor,
            self.cursor,
            placeholder,
            false,
            self.field == field,
            self.busy,
            theme,
            Some(Rc::new(move |event, window, cx| {
                on_field(field, event, window, cx)
            })),
        )
    }

    fn action_button(
        on_action: &TeamActionHandler,
        action: TeamAction,
        label: &str,
        tone: ButtonTone,
        enabled: bool,
        theme: &HermesTheme,
    ) -> Stateful<Div> {
        let on_action = on_action.clone();
        button(
            label,
            tone,
            enabled,
            false,
            theme,
            Rc::new(move |event, window, cx| on_action(action.clone(), event, window, cx)),
        )
    }

    fn chip(&self, label: &str, color: Rgba, theme: &HermesTheme) -> Div {
        div()
            .px(theme.space(8.0))
            .py(theme.space(4.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .bg(theme.mockup_chip)
            .text_size(theme.font(11.0))
            .text_color(color)
            .child(label.to_string())
    }
}

fn required(value: &str, label: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.contains('\0') {
        return Err(format!(
            "{label} must be a non-empty string without NUL characters."
        ));
    }
    Ok(value.to_string())
}

fn optional(value: &str, label: &str) -> Result<Option<String>, String> {
    let value = value.trim();
    if value.contains('\0') {
        return Err(format!("{label} cannot contain NUL characters."));
    }
    Ok((!value.is_empty()).then(|| value.to_string()))
}

fn parse_list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    for item in value
        .split(['\n', ','])
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        if !items.iter().any(|existing| existing == item) {
            items.push(item.to_string());
        }
    }
    items
}

fn parse_optional_list(value: &str) -> Option<Vec<String>> {
    let items = parse_list(value);
    (!items.is_empty()).then_some(items)
}

fn parse_providers(value: &str) -> Result<Vec<String>, String> {
    let providers = parse_list(value);
    if providers.is_empty() {
        return Err("Enter at least one provider id (e.g. anthropic, openai).".into());
    }
    if providers.len() > 8 {
        return Err("A vault transfer carries at most 8 provider keys.".into());
    }
    for provider in &providers {
        let valid = provider.len() >= 2
            && provider.len() <= 32
            && provider
                .chars()
                .next()
                .is_some_and(|char| char.is_ascii_lowercase())
            && provider
                .chars()
                .all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_');
        if !valid {
            return Err(format!(
                "Provider id \"{provider}\" must be 2-32 lowercase letters, digits, or underscores."
            ));
        }
    }
    Ok(providers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn text_editing_preserves_utf8_boundaries() {
        let mut workspace = TeamWorkspace::default();
        workspace.insert_text("aé");
        workspace.move_cursor(-1);
        workspace.insert_text("界");
        assert_eq!(workspace.team_id, "a界é");
        workspace.backspace();
        assert_eq!(workspace.team_id, "aé");
        workspace.move_cursor(1);
        workspace.move_cursor(-1);
        workspace.backspace();
        assert_eq!(workspace.team_id, "é");
    }

    #[test]
    fn tab_switches_fields_and_busy_blocks_editing() {
        let mut workspace = TeamWorkspace::default();
        workspace.insert_text("team-a");
        assert!(workspace.handle_key("tab", None));
        workspace.insert_text("project-a");
        assert_eq!(workspace.project_session_id, "project-a");
        workspace.busy = true;
        workspace.backspace();
        workspace.insert_text("x");
        assert_eq!(workspace.project_session_id, "project-a");
    }

    #[test]
    fn stopping_preserves_the_last_verified_identity_and_progress() {
        let mut workspace = TeamWorkspace::default();
        workspace.status = Some(TeamRuntimeStatus {
            running: true,
            team_id: "team-a".into(),
            project_session_id: "project-a".into(),
            local_device_id: "device-a".into(),
            mode: "TEAM_PRIMARY_HOST".into(),
            host_epoch: 7,
            primary_device_record_id: Some("device-a".into()),
            committed_turn_seq: 12,
            applied_turn_seq: 11,
            pending_turns: 1,
            peers: vec![],
            connecting: vec!["device-b".into()],
            last_error: Some("transient".into()),
            activity: None,
            local_role: None,
            approvals: None,
        });
        workspace.mark_stopped();
        let status = workspace.status.as_ref().unwrap();
        assert!(!status.running);
        assert_eq!(status.team_id, "team-a");
        assert_eq!(status.project_session_id, "project-a");
        assert_eq!(status.host_epoch, 7);
        assert_eq!(status.committed_turn_seq, 12);
        assert_eq!(status.applied_turn_seq, 11);
        assert!(status.connecting.is_empty());
        assert!(status.last_error.is_none());
    }

    #[test]
    fn stale_commands_require_the_same_team_and_session() {
        let mut workspace = TeamWorkspace::default();
        workspace.team_id = "team-alpha".into();
        workspace.project_session_id = "project-shared".into();
        assert!(workspace.matches_selection("team-alpha", "project-shared"));
        assert!(!workspace.matches_selection("team-beta", "project-shared"));
        assert!(!workspace.matches_selection("team-alpha", "project-other"));

        workspace.apply_status(TeamRuntimeStatus {
            running: true,
            team_id: "team-alpha".into(),
            project_session_id: "project-shared".into(),
            local_device_id: "device-a".into(),
            mode: "TEAM_REPLICA_PEER".into(),
            host_epoch: 1,
            primary_device_record_id: Some("device-b".into()),
            committed_turn_seq: 0,
            applied_turn_seq: 0,
            pending_turns: 0,
            peers: vec![],
            connecting: vec![],
            last_error: None,
            activity: None,
            local_role: None,
            approvals: None,
        });
        assert!(workspace.live_status().is_some());
        workspace.team_id = "team-beta".into();
        assert!(workspace.live_status().is_none());
    }

    #[test]
    fn activity_only_keeps_unique_events_for_the_selected_team_and_session() {
        let mut workspace = TeamWorkspace::default();
        workspace.team_id = "team-a".into();
        workspace.project_session_id = "project-a".into();
        let event = TeamEvent {
            kind: "team/peer_connected".into(),
            team_id: Some("team-a".into()),
            project_session_id: Some("project-a".into()),
            host_epoch: Some(1),
            turn_seq: None,
            device_record_id: Some("device-a".into()),
            author_device_record_id: None,
            mode: Some("TEAM_PRIMARY_HOST".into()),
            error_type: None,
            activity_kind: None,
            event_id: Some("event-1".into()),
            relayed: None,
            duplicate: None,
        };
        let other = TeamEvent {
            project_session_id: Some("project-b".into()),
            ..event.clone()
        };
        let other_team = TeamEvent {
            team_id: Some("team-b".into()),
            ..event.clone()
        };
        workspace.apply_event(event.clone());
        workspace.apply_event(event);
        let mut duplicate = workspace.activity[0].clone();
        duplicate.duplicate = Some(true);
        workspace.apply_event(duplicate);
        workspace.apply_event(other);
        workspace.apply_event(other_team);
        assert_eq!(workspace.activity.len(), 1);
        assert_eq!(workspace.activity[0].kind, "team/peer_connected");
    }

    #[test]
    fn form_actions_and_parameters_follow_the_focused_field() {
        let mut workspace = TeamWorkspace::default();
        workspace.task_id = " task-1 ".into();
        workspace.paths = "src/a.rs, src/a.rs\nsrc/b.rs".into();
        workspace.symbols = "parse, run".into();
        workspace.ttl_seconds = "60".into();
        let params = workspace.claim_params().unwrap();
        assert_eq!(params.task_id, "task-1");
        assert_eq!(params.paths, vec!["src/a.rs", "src/b.rs"]);
        assert_eq!(params.ttl_seconds, 60);

        workspace.focus_field(SetupField::Note);
        assert_eq!(workspace.enter_action(), TeamAction::Note);
        workspace.focus_field(SetupField::ContractAfter);
        assert_eq!(workspace.enter_action(), TeamAction::Contract);
        workspace.focus_field(SetupField::Question);
        assert_eq!(workspace.enter_action(), TeamAction::Query);
        workspace.focus_field(SetupField::Peer);
        assert_eq!(workspace.enter_action(), TeamAction::Connect);

        workspace.ttl_seconds = "0".into();
        assert!(workspace.claim_params().is_err());
        workspace.transport = "teleport".into();
        assert!(workspace.connect_params().is_err());
    }

    #[test]
    fn query_and_renewal_parameters_validate_the_selected_peer_and_ttl() {
        let mut workspace = TeamWorkspace::default();
        workspace.task_id = "task-1".into();
        workspace.question = "Which interface is canonical?".into();
        workspace.ttl_seconds = "45".into();
        let query = workspace.query_params(Some("device-b")).unwrap();
        assert_eq!(query.device_record_id, "device-b");
        assert_eq!(query.task_id, "task-1");
        let renewal = workspace.renew_params("task-1", "claim-1").unwrap();
        assert_eq!(renewal.claim_id, "claim-1");
        assert_eq!(renewal.ttl_seconds, 45);

        workspace.ttl_seconds = "301".into();
        assert!(workspace.renew_params("task-1", "claim-1").is_err());
        workspace.select_peer("device-c".into());
        assert_eq!(workspace.field, SetupField::Question);
        assert_eq!(
            workspace.query_params(None).unwrap().device_record_id,
            "device-c"
        );
    }

    #[test]
    fn session_header_only_shows_the_matching_live_runtime() {
        let mut workspace = TeamWorkspace::default();
        workspace.team_id = "team-a".into();
        workspace.project_session_id = "project-a".into();
        workspace.status = Some(TeamRuntimeStatus {
            running: true,
            team_id: "team-a".into(),
            project_session_id: "project-a".into(),
            local_device_id: "device-a".into(),
            mode: "TEAM_PRIMARY_HOST".into(),
            host_epoch: 3,
            primary_device_record_id: Some("device-a".into()),
            committed_turn_seq: 4,
            applied_turn_seq: 4,
            pending_turns: 1,
            peers: vec![
                hex_protocol::models::TeamPeerStatus {
                    device_record_id: "device-b".into(),
                    role: Some("developer".into()),
                    host_eligible: true,
                    transport: Some("webrtc".into()),
                    closed: false,
                    pending_turns: 0,
                    pending_scopes: 0,
                    pending_activities: 0,
                    activity_queue: 0,
                    pending_queries: 0,
                    pending_approvals: 0,
                    receiving_turn: false,
                    remote_role: None,
                    last_error: None,
                    signing_public_key: None,
                },
                hex_protocol::models::TeamPeerStatus {
                    device_record_id: "device-c".into(),
                    role: Some("developer".into()),
                    host_eligible: true,
                    transport: Some("relay".into()),
                    closed: false,
                    pending_turns: 0,
                    pending_scopes: 0,
                    pending_activities: 0,
                    activity_queue: 0,
                    pending_queries: 0,
                    pending_approvals: 0,
                    receiving_turn: false,
                    remote_role: None,
                    last_error: None,
                    signing_public_key: None,
                },
            ],
            connecting: vec!["device-d".into()],
            last_error: None,
            activity: None,
            local_role: None,
            approvals: None,
        });
        let theme = HermesTheme::default();
        workspace.status.as_mut().unwrap().local_role = Some("owner".into());
        workspace.peer_device_id = "device-b".into();
        assert!(workspace.can_handoff());
        assert!(workspace.can_handoff_to("device-b"));
        workspace.status.as_mut().unwrap().peers[0].host_eligible = false;
        assert!(!workspace.can_handoff_to("device-b"));
        workspace.status.as_mut().unwrap().peers[0].host_eligible = true;
        workspace.status.as_mut().unwrap().peers[0].role = Some("observer".into());
        assert!(!workspace.can_handoff_to("device-b"));
        let header = workspace.render_session_header(&theme, Rc::new(|_, _, _, _| {}));
        assert!(header.is_some());
        let _ = header.unwrap();

        workspace.project_session_id = "project-b".into();
        assert!(workspace.selected_status().is_none());
        assert!(workspace.live_status().is_none());
        assert!(workspace
            .render_session_header(&theme, Rc::new(|_, _, _, _| {}))
            .is_none());

        workspace.project_session_id = "project-a".into();
        workspace.status.as_mut().unwrap().running = false;
        assert!(workspace.selected_status().is_some());
        assert!(workspace.live_status().is_none());
        assert!(workspace
            .render_session_header(&theme, Rc::new(|_, _, _, _| {}))
            .is_none());
    }

    #[test]
    fn fastlane_workspace_renders_scopes_blackboard_and_controls() {
        let event = TeamActivityEvent {
            version: 1,
            event_id: "event-1".into(),
            kind: "INTENT_CLAIM".into(),
            project_session_id: "project-a".into(),
            host_epoch: 3,
            author_device_record_id: "device-a".into(),
            created_at: 1_800_000_000,
            summary: "Edit parser".into(),
            paths: vec!["src/parser.rs".into()],
            symbols: vec!["parse".into()],
            data: serde_json::json!({"task_id": "task-1", "claim_id": "claim-1", "ttl_seconds": 60}),
        };
        let mut workspace = TeamWorkspace::default();
        workspace.team_id = "team-a".into();
        workspace.project_session_id = "project-a".into();
        workspace.status = Some(TeamRuntimeStatus {
            running: true,
            team_id: "team-a".into(),
            project_session_id: "project-a".into(),
            local_device_id: "device-a".into(),
            mode: "TEAM_PRIMARY_HOST".into(),
            host_epoch: 3,
            primary_device_record_id: Some("device-a".into()),
            committed_turn_seq: 4,
            applied_turn_seq: 4,
            pending_turns: 0,
            peers: vec![hex_protocol::models::TeamPeerStatus {
                device_record_id: "device-b".into(),
                role: Some("developer".into()),
                host_eligible: true,
                transport: Some("relay".into()),
                closed: false,
                pending_turns: 2,
                pending_scopes: 1,
                pending_activities: 3,
                activity_queue: 4,
                pending_queries: 1,
                pending_approvals: 1,
                receiving_turn: true,
                remote_role: Some("developer".into()),
                last_error: None,
                signing_public_key: Some("ed25519:device-b-key".into()),
            }],
            connecting: vec![],
            last_error: None,
            activity: Some(TeamActivityStatus {
                store: hex_protocol::models::TeamActivityStoreStatus {
                    events: 1,
                    journal_events: 1,
                    bytes: 256,
                    event_limit: 1024,
                    bytes_limit: 8_388_608,
                    corrupt: false,
                    path: "/ws/.hex/team_blackboard.jsonl".into(),
                },
                scope_locks: vec![TeamScopeLock {
                    event,
                    expires_at: 1_800_000_060,
                    conflicts: true,
                }],
                peer_state: vec![],
                blackboard: vec![],
                recent: vec![],
            }),
            local_role: Some("developer".into()),
            approvals: Some(hex_protocol::models::TeamApprovalStatus {
                incoming: vec![hex_protocol::models::TeamApprovalRequest {
                    request_id: "approval-1".into(),
                    project_session_id: "project-a".into(),
                    host_epoch: 3,
                    task_id: "task-1".into(),
                    tool_name: "shell".into(),
                    risk_class: "R3".into(),
                    args_sha256: "a".repeat(64),
                    summary: "Run the verified test command".into(),
                    created_at: 1_800_000_000,
                    expires_at: 1_800_000_120,
                    author_device_record_id: "device-b".into(),
                }],
                outgoing: vec![],
                local_device_id: "device-a".into(),
                local_role: "developer".into(),
            }),
        });
        let theme = HermesTheme::default();
        let _ = workspace.render(
            &theme,
            None,
            Rc::new(|_, _, _, _| {}),
            Rc::new(|_, _, _, _| {}),
        );
    }

    #[test]
    fn task_offer_and_claim_params_validate_inputs() {
        let mut workspace = TeamWorkspace::default();
        workspace.task_id = "  ".into();
        workspace.offer_goal = "Rewrite the parser".into();
        assert!(workspace.task_offer_params().is_err());

        workspace.task_id = "task_a".into();
        workspace.offer_goal = "   ".into();
        assert!(workspace.task_offer_params().is_err());

        workspace.offer_goal = "Rewrite the parser".into();
        workspace.paths = "src/parser.rs, src/parser.rs, src/lib.rs".into();
        workspace.symbols = " parse , Parser ".into();
        let params = workspace.task_offer_params().unwrap();
        assert_eq!(params.task_id, "task_a");
        assert_eq!(params.goal, "Rewrite the parser");
        assert_eq!(params.paths.unwrap(), vec!["src/parser.rs", "src/lib.rs"]);
        assert_eq!(params.symbols.unwrap(), vec!["parse", "Parser"]);

        workspace.paths.clear();
        workspace.symbols.clear();
        let empty = workspace.task_offer_params().unwrap();
        assert!(empty.paths.is_none() && empty.symbols.is_none());

        let claim = workspace.claim_task_params("task_b").unwrap();
        assert_eq!(claim.task_id.as_deref(), Some("task_b"));
        assert!(claim.paths.is_none() && claim.symbols.is_none());
        assert!(workspace.claim_task_params("  ").is_err());
    }

    #[test]
    fn vault_provider_lists_are_validated() {
        assert!(parse_providers("  ").is_err());
        assert!(parse_providers("a, ab").is_err());
        assert!(parse_providers("Anthropic").is_err());
        assert!(parse_providers("anthropic, open-router").is_err());
        let nine = (0..9).map(|index| format!("p{index}")).collect::<Vec<_>>();
        assert!(parse_providers(&nine.join(", ")).is_err());

        let providers = parse_providers("anthropic, openai, anthropic").unwrap();
        assert_eq!(providers, vec!["anthropic", "openai"]);

        let mut workspace = TeamWorkspace::default();
        workspace.providers = " hex_gateway , custom ".into();
        assert_eq!(
            workspace.vault_providers().unwrap(),
            vec!["hex_gateway", "custom"]
        );
        workspace.providers = "1bad".into();
        assert!(workspace.vault_providers().is_err());
    }

    #[test]
    fn vault_params_require_a_running_peer_with_a_signing_key() {
        let mut workspace = TeamWorkspace::default();
        workspace.team_id = "team-a".into();
        workspace.project_session_id = "project-a".into();
        workspace.providers = "anthropic".into();
        workspace.status = Some(status_with_peer("ed25519:device-b-key"));
        workspace.status.as_mut().unwrap().running = false;
        assert!(!workspace.can_vault_transfer_to("device-b"));
        workspace.status.as_mut().unwrap().running = true;
        assert!(workspace.peer_signing_key("device-b").is_some());
        assert!(workspace.peer_signing_key("device-z").is_none());
        assert!(workspace.can_vault_transfer_to("device-b"));

        let params = workspace.vault_params("device-b").unwrap();
        assert_eq!(params.peer_device_id, "device-b");
        assert_eq!(params.peer_signing_public_key, "ed25519:device-b-key");
        assert_eq!(params.providers, vec!["anthropic"]);

        workspace.status.as_mut().unwrap().peers[0].signing_public_key = None;
        assert!(workspace.peer_signing_key("device-b").is_none());
        assert!(workspace.vault_params("device-b").is_err());

        workspace.status.as_mut().unwrap().peers[0].closed = true;
        assert!(workspace.peer_signing_key("device-b").is_none());
    }

    #[test]
    fn task_queue_and_vault_state_render_in_the_workspace() {
        let mut workspace = TeamWorkspace::default();
        workspace.team_id = "team-a".into();
        workspace.project_session_id = "project-a".into();
        workspace.status = Some(status_with_peer("ed25519:device-b-key"));
        workspace.providers = "anthropic".into();
        workspace.task_id = "task_a".into();
        workspace.offer_goal = "Rewrite the parser".into();
        workspace.set_task_queue(vec![hex_protocol::models::TeamTaskOffer {
            event_id: "evt_1".into(),
            author_device_record_id: "device-c".into(),
            created_at: 1_800_000_000,
            paths: vec!["src/parser.rs".into()],
            symbols: vec![],
            data: hex_protocol::models::TeamTaskOfferData {
                task_id: "task_a".into(),
                goal: "Rewrite the parser".into(),
                state: "open".into(),
                claim_id: String::new(),
            },
        }]);
        workspace.set_vault_status(hex_protocol::models::VaultStatus {
            providers: vec!["anthropic".into()],
            keychain_available: true,
        });
        workspace.set_claim_result(hex_protocol::models::TeamTaskClaimResult {
            task_id: "task_a".into(),
            claim_id: "claim_1".into(),
            state: "claimed".into(),
            claimed_by: "device-a".into(),
            offered_by: "device-c".into(),
        });
        workspace.set_transfer_result(hex_protocol::models::VaultTransferResult {
            pushed: vec!["anthropic".into()],
            imported: vec![],
            from_device: None,
            peer_device_record_id: "device-b".into(),
        });
        workspace.set_conflict_report(hex_protocol::models::TeamConflictReport {
            checked: true,
            conflicts: 1,
            reason: None,
            reported: vec![hex_protocol::models::TeamConflictReported {
                change_id: "abc123def".into(),
                files: vec!["src/merge.rs".into()],
            }],
        });
        let theme = HermesTheme::default();
        let _ = workspace.render(
            &theme,
            None,
            Rc::new(|_, _, _, _| {}),
            Rc::new(|_, _, _, _| {}),
        );
    }

    fn status_with_peer(signing_key: &str) -> TeamRuntimeStatus {
        TeamRuntimeStatus {
            running: true,
            team_id: "team-a".into(),
            project_session_id: "project-a".into(),
            local_device_id: "device-a".into(),
            mode: "TEAM_PRIMARY_HOST".into(),
            host_epoch: 3,
            primary_device_record_id: Some("device-a".into()),
            committed_turn_seq: 4,
            applied_turn_seq: 4,
            pending_turns: 0,
            peers: vec![hex_protocol::models::TeamPeerStatus {
                device_record_id: "device-b".into(),
                role: Some("developer".into()),
                host_eligible: true,
                transport: Some("relay".into()),
                closed: false,
                pending_turns: 0,
                pending_scopes: 0,
                pending_activities: 0,
                activity_queue: 0,
                pending_queries: 0,
                pending_approvals: 0,
                receiving_turn: false,
                remote_role: None,
                last_error: None,
                signing_public_key: Some(signing_key.into()),
            }],
            connecting: vec![],
            last_error: None,
            activity: None,
            local_role: None,
            approvals: None,
        }
    }
}
