use super::*;

impl ChatView {
    // ------------------------------------------------------------------
    // Approvals & palette
    // ------------------------------------------------------------------

    pub(super) fn send_approval_result(
        &mut self,
        result: ToolApprovalResult,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        let approval_id = result.request_id.clone();
        let choice = result.choice;
        let ttl = result.lease_seconds();
        let approval_session = match &self.shell.active_modal {
            ActiveModal::Approval(modal) if modal.request_id == approval_id => {
                modal.session_id.clone()
            }
            _ => None,
        };
        if let Some(session_id) = approval_session.as_deref() {
            if !self.harness.is_hex_session(session_id) {
                let adapter = self.harness.adapter_for_session(session_id);
                let request = hex_harness::ApprovalResponse {
                    approval_id: approval_id.clone(),
                    choice: match choice {
                        ToolApprovalChoice::Once => hex_harness::ApprovalChoice::Once,
                        ToolApprovalChoice::Session => hex_harness::ApprovalChoice::Always,
                        ToolApprovalChoice::Deny => hex_harness::ApprovalChoice::Deny,
                    },
                    option_id: None,
                    lease_ttl_seconds: ttl,
                };
                let id = approval_id.clone();
                let rt = self.rt.clone();
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { adapter.respond_approval(request).await })
                        .await;
                    this.update(cx, |view, cx| {
                        let mapped = match res {
                            Ok(Ok(())) => Ok(Ok(ApprovalDecisionResponse {
                                approval_id: id.clone(),
                                status: "applied".to_string(),
                                decision: "acp_permission".to_string(),
                                applied: Some(true),
                                outcome: Some(if choice == ToolApprovalChoice::Deny {
                                    "DENY".to_string()
                                } else {
                                    "APPROVE".to_string()
                                }),
                                lease_id: None,
                                lease_ttl_seconds: ttl,
                            })),
                            Ok(Err(err)) => Ok(Err(AcpError::InvalidResponse(err.detail()))),
                            Err(err) => Err(err),
                        };
                        view.apply_approval_outcome(&id, choice, mapped, cx);
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        if !bridge.is_connected() {
            self.apply_approval_outcome(
                &approval_id,
                choice,
                Ok(Err(AcpError::ConnectionClosed)),
                cx,
            );
            return;
        }
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let id = approval_id.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .send_approval_decision(&approval_id, choice, ttl)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.apply_approval_outcome(&id, choice, res, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Apply the server's typed approval outcome (B27).
    ///
    /// Nothing is announced before the runtime confirms it. An unapplied or
    /// failed decision leaves the modal open and retryable instead of claiming
    /// an approval that never happened.
    pub(super) fn apply_approval_outcome(
        &mut self,
        approval_id: &str,
        choice: ToolApprovalChoice,
        res: Result<Result<ApprovalDecisionResponse, AcpError>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        if let ActiveModal::Approval(modal) = &mut self.shell.active_modal {
            if modal.request_id == approval_id {
                modal.is_submitting = false;
            }
        }
        let approval_session = if let ActiveModal::Approval(modal) = &self.shell.active_modal {
            if modal.request_id == approval_id {
                modal.session_id.clone()
            } else {
                None
            }
        } else {
            None
        };
        match res {
            Ok(Ok(resp)) if resp.status == "applied" && resp.applied != Some(false) => {
                let outcome = resp.outcome.clone().unwrap_or_else(|| match choice {
                    ToolApprovalChoice::Deny => "DENY".to_string(),
                    _ => "APPROVE".to_string(),
                });
                let card_state = if outcome == "DENY" {
                    ApprovalCardState::Denied
                } else {
                    ApprovalCardState::Approved
                };
                self.mark_approval_card(approval_id, approval_session.as_deref(), card_state);
                self.shell.dismiss_modal();
                let notice = if outcome == "DENY" {
                    "Approval denied; the runtime blocked the action.".to_string()
                } else if let (Some(lease_id), Some(ttl)) = (&resp.lease_id, resp.lease_ttl_seconds)
                {
                    format!("Approved for this session; lease {lease_id} expires in {ttl}s.")
                } else if choice == ToolApprovalChoice::Session {
                    "Approved for this session with the default scoped lease.".to_string()
                } else {
                    "Approved once; the runtime executed the action.".to_string()
                };
                self.shell.feed.add_system_notice(notice);
            }
            Ok(Ok(resp)) => {
                // B35: a late decision against an already expired/canceled/resolved
                // approval is ignored, not applied — say so precisely instead of
                // prompting a futile retry.
                self.shell
                    .feed
                    .add_system_notice(late_approval_notice(&resp.status, &resp.approval_id));
            }
            Ok(Err(err)) => {
                self.shell.feed.add_system_notice(format!(
                    "Approval decision failed: {err}. No decision confirmed; retry or deny."
                ));
            }
            Err(err) => {
                self.shell.feed.add_system_notice(format!(
                    "Approval task aborted: {err}. No decision confirmed; retry or deny."
                ));
            }
        }
        cx.notify();
    }

    /// Marks the in-feed approval card(s) with the runtime-confirmed outcome.
    pub(super) fn mark_approval_card(
        &mut self,
        approval_id: &str,
        session_id: Option<&str>,
        state: ApprovalCardState,
    ) {
        let mut touched = false;
        if let Some(sid) = session_id {
            if self.shell.active_session_id.as_deref() == Some(sid) {
                touched |= self.shell.feed.update_approval_state(approval_id, state);
            } else if let Some(session) = self.cached_session_mut(sid) {
                touched |= session.feed.update_approval_state(approval_id, state);
            }
        }
        if !touched {
            self.shell.feed.update_approval_state(approval_id, state);
        }
    }

    /// Approval ids whose decision modal is still waiting (open or queued).
    pub(super) fn reviewable_approval_ids(&self) -> std::collections::HashSet<String> {
        std::iter::once(&self.shell.active_modal)
            .chain(self.shell.modal_queue.iter())
            .filter_map(|modal| match modal {
                ActiveModal::Approval(approval) => Some(approval.request_id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Brings the decision modal for `approval_id` to the front, from the
    /// in-feed Review button. Whatever was open waits behind it.
    pub(super) fn review_approval(&mut self, approval_id: &str, cx: &mut Context<Self>) {
        if matches!(
            &self.shell.active_modal,
            ActiveModal::Approval(active) if active.request_id == approval_id
        ) {
            return;
        }
        let Some(position) = self.shell.modal_queue.iter().position(|modal| {
            matches!(modal, ActiveModal::Approval(queued) if queued.request_id == approval_id)
        }) else {
            return;
        };
        let Some(target) = self.shell.modal_queue.remove(position) else {
            return;
        };
        let previous = std::mem::replace(&mut self.shell.active_modal, target);
        if !matches!(previous, ActiveModal::None) {
            self.shell.modal_queue.push_front(previous);
        }
        cx.notify();
    }

    pub(super) fn execute_palette_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        match action {
            PaletteAction::NewChat => self.request_new_chat(cx),
            PaletteAction::AddProject => self.add_project_via_picker(cx),
            PaletteAction::OpenNotebooks => self.open_notebooks(cx),
            PaletteAction::SelectSession(id) => self.switch_session(id, cx),
            PaletteAction::SwitchModel => self.request_model_picker(cx),
            PaletteAction::SwitchMode(mode) => self.set_session_mode(mode, cx),
            PaletteAction::ToggleSidebar => self.toggle_sidebar_and_save(cx),
            PaletteAction::ToggleRightSidebar => self.toggle_right_sidebar_and_save(cx),
            PaletteAction::NewTab => self.open_new_tab(cx),
            PaletteAction::ReopenClosedTab => self.reopen_closed_tab(cx),
            // These need the window: run them as the keyboard shortcut would,
            // once the palette has closed.
            PaletteAction::ToggleWorkbench => {
                cx.defer(|cx| cx.dispatch_action(&shortcuts::ToggleWorkbench));
            }
            PaletteAction::FindInConversation => {
                cx.defer(|cx| cx.dispatch_action(&shortcuts::FindInConversation));
            }
            PaletteAction::ShowShortcuts => {
                cx.defer(|cx| cx.dispatch_action(&shortcuts::ShowShortcuts));
            }
            PaletteAction::ClearHistory => {
                self.shell.feed.clear();
                cx.notify();
            }
            PaletteAction::OpenSettings => self.open_settings_modal(cx),
            PaletteAction::OpenExtensions => self.open_extensions(cx),
            PaletteAction::ReviewChanges => {
                cx.defer(|cx| cx.dispatch_action(&shortcuts::ReviewChanges));
            }
            PaletteAction::OpenCheckpoints => self.open_checkpoints_modal(cx),
            PaletteAction::OpenWorktrees => self.open_worktrees_modal(cx),
            PaletteAction::OpenQuickAsk => self.open_quick_ask_modal(cx),
            PaletteAction::OpenProcesses => self.open_processes_modal(cx),
            PaletteAction::OpenSetting(key) => self.open_setting(key, cx),
            PaletteAction::ExportTranscript => self.export_transcript(cx),
            PaletteAction::Custom(label) => {
                if let Some(instance_id) = label.strip_prefix("harness:") {
                    self.set_active_harness(instance_id, cx);
                } else {
                    self.shell
                        .feed
                        .add_system_notice(format!("{label} is not available in the desktop yet."));
                    cx.notify();
                }
            }
        }
    }

    /// Writes the active conversation to `<workspace>/.hex/exports/` as
    /// Markdown, mirroring the on-screen feed (user bubbles, assistant prose
    /// with tool-call summaries, system notices).
    pub(super) fn export_transcript(&mut self, cx: &mut Context<Self>) {
        if self.shell.feed.is_empty() {
            self.shell
                .feed
                .add_system_notice("Nothing to export yet — the transcript is empty.");
            cx.notify();
            return;
        }
        let mut md = String::from("# HEX session transcript\n\n");
        for item in self.shell.feed.iter_items() {
            match item {
                MessageItem::User(card) => {
                    md.push_str("## You\n\n");
                    md.push_str(card.content.trim());
                    md.push_str("\n\n");
                }
                MessageItem::Assistant(view) => {
                    md.push_str("## HEX");
                    if !view.model_name.is_empty() {
                        md.push_str(&format!(" ({})", view.model_name));
                    }
                    md.push_str("\n\n");
                    md.push_str(view.content.trim());
                    md.push_str("\n\n");
                    for call in &view.tool_calls {
                        let outcome = match call.status {
                            crate::ui::tool_card::ToolStatus::Running => "running",
                            crate::ui::tool_card::ToolStatus::Success => "ok",
                            crate::ui::tool_card::ToolStatus::Failed => "failed",
                        };
                        md.push_str(&format!("- Tool `{}` — {}\n", call.tool_name, outcome));
                    }
                    if !view.tool_calls.is_empty() {
                        md.push('\n');
                    }
                }
                MessageItem::SystemNotice(notice) => {
                    md.push_str(&format!("> {notice}\n\n"));
                }
                MessageItem::Approval(card) => {
                    md.push_str(&format!(
                        "> Approval `{}` — {}\n\n",
                        card.tool_name,
                        card.state.label()
                    ));
                }
                MessageItem::Clarify(card) => {
                    let outcome = match &card.outcome {
                        ClarifyOutcome::Answered(answer) => format!("answered: {answer}"),
                        ClarifyOutcome::Skipped => "skipped".to_string(),
                        ClarifyOutcome::Closed(reason) => format!("closed: {reason}"),
                    };
                    md.push_str(&format!(
                        "> Clarification — {} ({outcome})\n\n",
                        card.request.question
                    ));
                }
                MessageItem::PlanArtifact(card) => {
                    md.push_str(&format!("## Plan: {}\n\n", card.plan.title));
                    md.push_str(&format!("Path: `{}`\n\n", card.plan.path));
                    if let Some(markdown) = &card.plan.markdown {
                        md.push_str(markdown.trim());
                        md.push_str("\n\n");
                    }
                }
            }
        }
        let exports_dir = self.workspace.join(".hex").join("exports");
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let session = self
            .shell
            .active_session_id
            .clone()
            .unwrap_or_else(|| "session".to_string());
        let path = exports_dir.join(format!("{session}-{stamp}.md"));
        match std::fs::create_dir_all(&exports_dir).and_then(|_| std::fs::write(&path, md)) {
            Ok(()) => {
                self.shell
                    .feed
                    .add_system_notice(format!("Transcript exported to {}", path.display()));
            }
            Err(e) => {
                self.shell
                    .feed
                    .add_system_notice(format!("Export failed: {e}"));
            }
        }
        cx.notify();
    }

    /// B32: open the picker immediately from the cached catalog (instant),
    /// while refreshing in the background when connected.
    pub(super) fn request_model_picker(&mut self, cx: &mut Context<Self>) {
        self.request_model_picker_with_refresh(false, cx);
    }

    /// The composer's model pill toggles the picker open and shut.
    pub(super) fn toggle_model_picker(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::ModelPicker(_)) {
            self.shell.dismiss_modal();
            cx.notify();
            return;
        }
        self.request_model_picker(cx);
    }

    /// The agent the open chat runs on, or the one new chats will use.
    pub(super) fn current_model_agent(&self) -> String {
        match self.shell.active_session_id.as_deref() {
            Some(sid) => self
                .harness
                .adapter_for_session(sid)
                .instance()
                .id
                .as_str()
                .to_string(),
            None => self.harness.active_id().as_str().to_string(),
        }
    }

    /// Rail entries for the model picker: HEX, every installed agent, then
    /// known agents that aren't installed (greyed, with an install hint).
    /// Inside a chat, other agents are listed but locked: a chat can't move
    /// to another agent mid-conversation.
    fn model_picker_agents(&self, current_agent: &str) -> Vec<PickerAgent> {
        const KNOWN_AGENTS: [&str; 6] = [
            "claude-native",
            "codex",
            "qoder",
            "opencode",
            "gemini",
            "kiro",
        ];
        let in_session = self.shell.active_session_id.is_some();
        let current_name = self
            .harness
            .adapter_for_instance(&hex_harness::HarnessInstanceId::new(current_agent))
            .map(|adapter| adapter.instance().name.clone())
            .unwrap_or_else(|| agent_display_name(current_agent));
        let lock = |agent: &mut PickerAgent| {
            if in_session && agent.id != current_agent {
                agent.locked_reason = Some(format!(
                    "This chat runs on {current_name}. Start a new chat to use {}.",
                    agent.name
                ));
            }
        };
        let mut agents = vec![PickerAgent::new(HEX_AGENT_ID, "HEX Agent")];
        for (instance, _) in self.harness.picker_rows() {
            let id = instance.id.as_str();
            if id == HEX_AGENT_ID || agents.iter().any(|a| a.id == id) {
                continue;
            }
            agents.push(PickerAgent::new(id, instance.name.clone()));
        }
        for candidate in self.harness.visible_candidates() {
            if agents.iter().any(|a| a.id == candidate.id)
                || !KNOWN_AGENTS.contains(&candidate.id.as_str())
            {
                continue;
            }
            let mut agent = PickerAgent::new(candidate.id.clone(), candidate.name.clone());
            agent.installed = false;
            agent.install_hint = candidate.install_hint.clone();
            agent.status = ModelPickerStatus::Ready;
            agents.push(agent);
        }
        for agent in &mut agents {
            lock(agent);
        }
        agents
    }

    pub(super) fn request_model_picker_with_refresh(
        &mut self,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        let (search_query, previous_rail) = match &self.shell.active_modal {
            ActiveModal::ModelPicker(picker) => {
                (picker.search_query.clone(), Some(picker.rail.clone()))
            }
            _ => (String::new(), None),
        };
        let session_id = self.shell.active_session_id.clone();
        self.model_picker_generation = self.model_picker_generation.wrapping_add(1);
        let request_id = self.model_picker_generation;
        let favorites: HashSet<String> = self.preferences.favorite_models.iter().cloned().collect();
        let current_agent = self.current_model_agent();
        let (selected_model, selected_provider) = if current_agent == HEX_AGENT_ID {
            (
                self.model_id.clone().unwrap_or_default(),
                self.current_provider.clone(),
            )
        } else {
            (
                self.preferences
                    .harness_defaults
                    .get(&current_agent)
                    .and_then(|defaults| defaults.model.clone())
                    .unwrap_or_default(),
                String::new(),
            )
        };
        let agents = self.model_picker_agents(&current_agent);
        let mut picker = ModelPickerModal::for_agents(
            agents.clone(),
            current_agent.clone(),
            selected_model,
            selected_provider,
        )
        .with_preferences(
            favorites,
            self.reasoning_effort.clone(),
            self.custom_base_url.clone(),
        )
        .with_agent_efforts(
            self.preferences
                .harness_defaults
                .iter()
                .filter_map(|(agent, defaults)| Some((agent.clone(), defaults.effort.clone()?)))
                .collect(),
        );
        picker.request_id = request_id;
        picker.session_id = session_id.clone();
        if current_agent != HEX_AGENT_ID {
            let config_rows = session_id
                .as_deref()
                .and_then(|sid| self.session_config_options.get(sid))
                .map(|options| {
                    crate::ui::modals::settings::provider_option_descriptors(Some(options), None)
                })
                .unwrap_or_default();
            picker.set_config_rows(config_rows);
        }
        if !force_refresh {
            if !self.model_catalog.is_empty() {
                picker.set_agent_catalog(HEX_AGENT_ID, self.model_catalog.clone(), None);
            }
            for (agent, models) in &self.agent_model_cache {
                if agents.iter().any(|a| &a.id == agent && a.installed) {
                    picker.set_agent_catalog(agent, models.clone(), None);
                }
            }
        }
        if let Some(rail) = previous_rail {
            picker = picker.with_rail(rail);
        }
        if !search_query.is_empty() {
            picker.set_search(search_query);
        }
        picker.is_refreshing = true;
        self.shell.show_model_picker(picker);

        // HEX and the current agent load now; other agents load when their tab
        // is opened or a search starts (see `sync_model_picker_loads`).
        if let Some(picker) = self.model_picker_mut(request_id) {
            picker.mark_requested(HEX_AGENT_ID);
        }
        self.load_hex_models(request_id, session_id, cx);
        if current_agent != HEX_AGENT_ID
            && (force_refresh || !self.agent_model_cache.contains_key(&current_agent))
        {
            if let Some(picker) = self.model_picker_mut(request_id) {
                picker.mark_requested(&current_agent);
            }
            if let Some(adapter) = self
                .harness
                .adapter_for_instance(&hex_harness::HarnessInstanceId::new(&current_agent))
            {
                self.load_agent_models(request_id, adapter, cx);
            }
        }
        self.sync_model_picker_loads(cx);
    }

    /// Start loading catalogs the open picker now needs (its tab, or every
    /// agent while searching).
    pub(super) fn sync_model_picker_loads(&mut self, cx: &mut Context<Self>) {
        let (request_id, agents) = match &mut self.shell.active_modal {
            ActiveModal::ModelPicker(picker) => (picker.request_id, picker.take_agents_to_load()),
            _ => return,
        };
        for agent in agents {
            if agent == HEX_AGENT_ID {
                continue;
            }
            if let Some(adapter) = self
                .harness
                .adapter_for_instance(&hex_harness::HarnessInstanceId::new(&agent))
            {
                self.load_agent_models(request_id, adapter, cx);
            }
        }
    }

    /// Ask the HEX runtime for its catalog and fill the HEX tab.
    fn load_hex_models(
        &mut self,
        request_id: u64,
        session_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.bridge.is_connected() {
            if let Some(picker) = self.model_picker_mut(request_id) {
                picker.is_refreshing = false;
                if !picker.agent_ready(HEX_AGENT_ID) {
                    picker.set_agent_error(
                        HEX_AGENT_ID,
                        "Not connected to the HEX runtime — cannot load the model catalog.",
                    );
                }
            }
            cx.notify();
            return;
        }
        let sid = session_id.clone().unwrap_or_else(|| "default".to_string());
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.list_models(&sid).await })
                .await;
            this.update(cx, |view, cx| {
                if view.model_picker_generation != request_id
                    || view.shell.active_session_id != session_id
                {
                    return;
                }
                match res {
                    Ok(Ok(catalog)) => {
                        let entries: Vec<ModelEntry> = catalog
                            .models
                            .iter()
                            .map(ModelEntry::from_catalog)
                            .collect();
                        let active_model = catalog.active_model.clone();
                        let active_provider = catalog.provider.clone();
                        let warning = catalog.error.clone();
                        let preserve_home_draft = session_id.is_none() && view.draft_model_manual;
                        let catalog_changed = view.model_catalog != entries;
                        if preserve_home_draft {
                            view.model_catalog = entries.clone();
                        } else {
                            view.apply_model_catalog(catalog, session_id.is_none());
                        }
                        let (selected_model, selected_provider) = if preserve_home_draft {
                            (
                                view.model_id.clone().unwrap_or_default(),
                                view.current_provider.clone(),
                            )
                        } else {
                            let selected_model = view
                                .model_id
                                .clone()
                                .filter(|model| !model.is_empty())
                                .unwrap_or(active_model);
                            let selected_provider = if view.current_provider.trim().is_empty() {
                                active_provider
                            } else {
                                view.current_provider.clone()
                            };
                            (selected_model, selected_provider)
                        };
                        if let Some(picker) = view.model_picker_mut(request_id) {
                            picker.is_refreshing = false;
                            let stale = !picker.agent_ready(HEX_AGENT_ID)
                                || catalog_changed
                                || picker
                                    .agent(HEX_AGENT_ID)
                                    .and_then(|agent| agent.warning.clone())
                                    != warning;
                            if stale && picker.current_agent == HEX_AGENT_ID {
                                picker.set_catalog(
                                    entries,
                                    selected_model,
                                    selected_provider,
                                    warning,
                                );
                            } else if stale {
                                picker.set_agent_catalog(HEX_AGENT_ID, entries, warning);
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        if let Some(picker) = view.model_picker_mut(request_id) {
                            picker.is_refreshing = false;
                            if !picker.agent_ready(HEX_AGENT_ID) {
                                picker.set_agent_error(
                                    HEX_AGENT_ID,
                                    format!("Could not load the model catalog: {err}"),
                                );
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(picker) = view.model_picker_mut(request_id) {
                            picker.is_refreshing = false;
                            if !picker.agent_ready(HEX_AGENT_ID) {
                                picker.set_agent_error(
                                    HEX_AGENT_ID,
                                    format!("Model catalog task aborted: {err}"),
                                );
                            }
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn toggle_favorite_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self
            .preferences
            .favorite_models
            .iter()
            .position(|id| id == model_id)
        {
            self.preferences.favorite_models.remove(pos);
        } else {
            self.preferences.favorite_models.push(model_id.to_string());
        }
        let _ = self.save_desktop_preferences();
        if let ActiveModal::ModelPicker(picker) = &mut self.shell.active_modal {
            picker.toggle_favorite(model_id);
        }
        cx.notify();
    }

    pub(super) fn set_reasoning_effort_local(&mut self, effort: &str) -> String {
        let normalized = match effort.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => "none".to_string(),
            "ultra" => "max".to_string(),
            other => other.to_string(),
        };
        self.reasoning_effort = normalized.clone();
        self.shell
            .composer
            .model_pill
            .set_reasoning_effort(normalized.clone());
        if let ActiveModal::ModelPicker(picker) = &mut self.shell.active_modal {
            picker.reasoning_effort = normalized.clone();
        }
        normalized
    }

    pub(super) fn persist_reasoning_effort(&mut self, normalized: String, cx: &mut Context<Self>) {
        if self.bridge.is_connected() {
            let bridge = self.bridge.clone();
            let rt = self.rt.clone();
            let updates = serde_json::json!({
                "model": {
                    "reasoningEffort": normalized
                }
            });
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move { bridge.set_config(updates, None).await })
                    .await;
                if let Ok(Err(err)) = res {
                    let _ = this.update(cx, |view, cx| {
                        view.show_toast_error(format!("Reasoning effort update failed: {err}"), cx);
                    });
                }
            })
            .detach();
        }
    }

    /// Carry out what a key press or click in the model picker asked for.
    pub(super) fn apply_model_picker_effect(
        &mut self,
        effect: PickerEffect,
        cx: &mut Context<Self>,
    ) {
        match effect {
            PickerEffect::None => {}
            PickerEffect::Select {
                agent,
                model_id,
                provider,
            } => {
                self.shell.dismiss_modal();
                // Only reachable outside a chat: other agents are locked inside one.
                if agent != self.current_model_agent() {
                    self.set_active_harness(&agent, cx);
                }
                self.apply_model_choice(model_id, provider, cx);
            }
            PickerEffect::Effort(effort) => {
                let normalized = self.set_reasoning_effort_local(&effort);
                self.persist_reasoning_effort(normalized, cx);
            }
            PickerEffect::AgentEffort { agent, value } => {
                self.preferences
                    .harness_defaults
                    .entry(agent)
                    .or_default()
                    .effort = Some(value);
                if let Err(err) = self.save_desktop_preferences() {
                    self.shell
                        .feed
                        .add_system_notice(format!("Could not save the reasoning level: {err}"));
                }
                self.populate_agent_settings_rows();
                self.sync_composer_harness_model_state(cx);
                cx.notify();
            }
            PickerEffect::Config { id, value } => self.execute_set_config_option(id, value, cx),
        }
    }

    pub(super) fn model_picker_mut(&mut self, request_id: u64) -> Option<&mut ModelPickerModal> {
        if let ActiveModal::ModelPicker(picker) = &mut self.shell.active_modal {
            if picker.request_id == request_id {
                return Some(picker);
            }
        }
        self.shell
            .modal_queue
            .iter_mut()
            .find_map(|modal| match modal {
                ActiveModal::ModelPicker(picker) if picker.request_id == request_id => Some(picker),
                _ => None,
            })
    }

    // ------------------------------------------------------------------
    // Cloud account (cloud/* ACP surface)
    // ------------------------------------------------------------------

    /// Open the account modal over cached status, then refresh live status
    /// and, when signed in, the device roster.
    pub(super) fn open_account_modal(&mut self, cx: &mut Context<Self>) {
        self.shell.active_modal =
            ActiveModal::Account(AccountModal::new(self.cloud_status.clone()));
        cx.notify();
        self.refresh_account_modal_data(cx);
    }

    /// Refresh the open account modal: live status plus devices when signed in.
    pub(super) fn refresh_account_modal_data(&mut self, cx: &mut Context<Self>) {
        if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
            modal.busy = true;
            modal.error = None;
        } else {
            return;
        }
        let rt = self.rt.clone();
        let bridge_status = self.bridge.clone();
        let bridge_devices = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let status_res = rt
                .spawn(async move { bridge_status.cloud_auth_status().await })
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                    match status_res {
                        Ok(Ok(status)) => {
                            modal.status = Some(status.clone());
                            view.cloud_status = Some(status);
                            view.sync_tasks_signed_in(cx);
                        }
                        Ok(Err(err)) => modal.error = Some(format!("{err}")),
                        Err(err) => {
                            modal.error = Some(format!("Account status task aborted: {err}"))
                        }
                    }
                } else {
                    return;
                }
                cx.notify();
            })
            .ok();

            // Devices are only fetched when the fresh status says signed in.
            let signed_in = this
                .read_with(cx, |view, _| {
                    view.cloud_status
                        .as_ref()
                        .map(|s| s.logged_in)
                        .unwrap_or(false)
                })
                .ok()
                .unwrap_or(false);
            if !signed_in {
                this.update(cx, |view, cx| {
                    if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                        modal.busy = false;
                    }
                    cx.notify();
                })
                .ok();
                return;
            }
            let res = rt
                .spawn(async move { bridge_devices.cloud_devices_list(false).await })
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(devices)) => modal.set_devices(devices),
                        Ok(Err(err)) => modal.error = Some(format!("{err}")),
                        Err(err) => modal.error = Some(format!("Device list task aborted: {err}")),
                    }
                    modal.busy = false;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Dispatch a modal-requested account action to the ACP backend.
    pub(super) fn execute_account_action(&mut self, action: AccountAction, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        match action {
            AccountAction::SubmitLogin { email, password } => {
                if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
                    modal.busy = true;
                    modal.error = None;
                }
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_auth_login(&email, &password).await })
                        .await;
                    this.update(cx, |view, cx| {
                        let mut refresh_modal = false;
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            match res {
                                Ok(Ok(status)) => {
                                    view.cloud_status = Some(status);
                                    modal.mode = crate::ui::modals::account::AccountMode::Devices;
                                    modal.busy = false;
                                    modal.error = None;
                                    modal.notice = Some("Signed in.".to_string());
                                    refresh_modal = true;
                                }
                                Ok(Err(err)) => {
                                    modal.busy = false;
                                    modal.error = Some(format!("{err}"));
                                }
                                Err(err) => {
                                    modal.busy = false;
                                    modal.error = Some(format!("Sign-in task aborted: {err}"));
                                }
                            }
                        }
                        view.sync_tasks_signed_in(cx);
                        view.refresh_cloud_status(cx);
                        if refresh_modal {
                            view.refresh_account_modal_data(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            AccountAction::SubmitRegister { email, password } => {
                if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
                    modal.busy = true;
                    modal.error = None;
                }
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_auth_register(&email, &password).await })
                        .await;
                    this.update(cx, |view, cx| {
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            match res {
                                Ok(Ok(_)) => {
                                    modal.mode = crate::ui::modals::account::AccountMode::Login;
                                    modal.notice =
                                        Some("Account created — sign in to continue.".to_string());
                                }
                                Ok(Err(err)) => modal.error = Some(format!("{err}")),
                                Err(err) => {
                                    modal.error = Some(format!("Registration task aborted: {err}"))
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            AccountAction::Logout => {
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_auth_logout().await })
                        .await;
                    this.update(cx, |view, cx| {
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            match res {
                                Ok(Ok(status)) => {
                                    view.cloud_status = Some(status);
                                    modal.mode = crate::ui::modals::account::AccountMode::Login;
                                    modal.set_devices(Vec::new());
                                    modal.notice = Some("Signed out.".to_string());
                                }
                                Ok(Err(err)) => modal.error = Some(format!("{err}")),
                                Err(err) => {
                                    modal.error = Some(format!("Sign-out task aborted: {err}"))
                                }
                            }
                        }
                        view.refresh_cloud_status(cx);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            AccountAction::RevokeDevice(device_record_id) => {
                if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
                    modal.busy = true;
                    modal.error = None;
                }
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_devices_revoke(&device_record_id).await })
                        .await;
                    this.update(cx, |view, cx| {
                        let mut refresh_modal = false;
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            match res {
                                Ok(Ok(result)) => {
                                    modal.notice =
                                        Some(format!("Revoked {}.", result.device_record_id));
                                    refresh_modal = true;
                                }
                                Ok(Err(err)) => modal.error = Some(format!("{err}")),
                                Err(err) => {
                                    modal.error = Some(format!("Revoke task aborted: {err}"))
                                }
                            }
                        }
                        view.refresh_cloud_status(cx);
                        if refresh_modal {
                            view.refresh_account_modal_data(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Load one agent's model catalog into the open picker (and the cache),
    /// checking sign-in first for agents that need it.
    /// Remember an agent's freshly loaded catalog so the next picker opens instantly.
    fn cache_agent_models(&mut self, request_id: u64, agent_id: &str) {
        let loaded = self
            .model_picker_mut(request_id)
            .filter(|picker| picker.agent_ready(agent_id))
            .map(|picker| {
                picker
                    .models
                    .iter()
                    .filter(|m| m.agent == agent_id)
                    .cloned()
                    .collect::<Vec<_>>()
            });
        if let Some(models) = loaded {
            self.agent_model_cache.insert(agent_id.to_string(), models);
        }
    }

    pub(super) fn load_agent_models(
        &mut self,
        request_id: u64,
        adapter: std::sync::Arc<dyn hex_harness::HarnessAdapter>,
        cx: &mut Context<Self>,
    ) {
        let instance_id = adapter.instance().id.as_str().to_string();
        let instance_name = adapter.instance().name.clone();
        let inst = adapter.instance().clone();
        if inst.kind == hex_harness::HarnessKind::Claude {
            let cmd = inst
                .launch_spec()
                .map(|spec| spec.command.clone())
                .unwrap_or_else(|_| "claude".to_string());
            let rt = self.rt.clone();
            let model_name = instance_name.clone();
            let agent_id = instance_id.clone();
            cx.spawn(async move |this, cx| {
                let auth_res = rt
                    .spawn(async move {
                        crate::harness::claude::probe_claude_auth_status(&cmd).await
                    })
                    .await;
                this.update(cx, |view, cx| {
                    if view.model_picker_mut(request_id).is_none() {
                        return;
                    }
                    match auth_res {
                        Ok(Ok(status)) => {
                            let logged_in = status.logged_in;
                            let auth_method = status.auth_method.clone();
                            view.claude_auth_status = Some(status);
                            view.sync_composer_harness_model_state(cx);
                            if let Some(picker) = view.model_picker_mut(request_id) {
                                if !logged_in {
                                    picker.set_agent_notice(&agent_id,
                                        format!("{model_name} needs sign-in"),
                                        format!(
                                            "{model_name} is installed, but not signed in or configured yet (authMethod: {auth_method}).\nRun `claude auth login` in your terminal (or set ANTHROPIC_API_KEY), then check again."
                                        ),
                                        "Check sign-in again",
                                    );
                                } else {
                                    let entries = crate::harness::claude::claude_cli_model_catalog()
                                        .into_iter()
                                        .map(|m| {
                                            ModelEntry::new(
                                                m.id,
                                                m.name,
                                                model_name.clone(),
                                                false,
                                            )
                                            .with_efforts(m.efforts, m.default_effort)
                                        })
                                        .collect::<Vec<_>>();
                                    picker.set_agent_catalog(&agent_id, entries, None);
                                }
                            }
                        }
                        Ok(Err(err)) => {
                            if let Some(picker) = view.model_picker_mut(request_id) {
                                picker.set_agent_notice(&agent_id,
                                    format!("{model_name} setup incomplete"),
                                    format!(
                                        "Could not verify authentication (`{err}`).\nRun `claude auth login` in your terminal, then check again."
                                    ),
                                    "Check sign-in again",
                                );
                            }
                        }
                        Err(err) => {
                            if let Some(picker) = view.model_picker_mut(request_id) {
                                picker.set_agent_error(&agent_id, format!("Auth check aborted: {err}"));
                            }
                        }
                    }
                    view.cache_agent_models(request_id, &agent_id);
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }

        if inst.kind == hex_harness::HarnessKind::Qoder {
            let cmd = inst
                .launch_spec()
                .map(|spec| spec.command.clone())
                .unwrap_or_else(|_| "qodercli".to_string());
            let rt = self.rt.clone();
            let model_name = instance_name.clone();
            let agent_id = instance_id.clone();
            let catalog_adapter = adapter.clone();
            cx.spawn(async move |this, cx| {
                let auth_res = rt
                    .spawn(async move {
                        crate::harness::qoder::probe_qoder_auth_status(&cmd).await
                    })
                    .await;
                this.update(cx, |view, cx| {
                    if view.model_picker_mut(request_id).is_none() {
                        return;
                    }
                    match auth_res {
                        Ok(Ok(status)) => {
                            let logged_in = status.logged_in;
                            view.qoder_auth_status = Some(status);
                            view.qoder_auth_probed_at = Some(Instant::now());
                            view.sync_composer_harness_model_state(cx);
                            if !logged_in {
                                if let Some(picker) = view.model_picker_mut(request_id) {
                                    picker.set_agent_notice(&agent_id,
                                        format!("{model_name} needs sign-in"),
                                        format!(
                                            "{model_name} is installed, but not signed in yet.\nRun `qodercli login` in your terminal, then check again."
                                        ),
                                        "Check sign-in again",
                                    );
                                }
                            } else {
                                view.load_adapter_model_catalog(request_id, catalog_adapter, cx);
                            }
                        }
                        Ok(Err(err)) => {
                            if let Some(picker) = view.model_picker_mut(request_id) {
                                picker.set_agent_notice(&agent_id,
                                    format!("{model_name} setup incomplete"),
                                    format!(
                                        "Could not verify authentication (`{err}`).\nRun `qodercli login` in your terminal, then check again."
                                    ),
                                    "Check sign-in again",
                                );
                            }
                        }
                        Err(err) => {
                            if let Some(picker) = view.model_picker_mut(request_id) {
                                picker.set_agent_error(&agent_id, format!("Auth check aborted: {err}"));
                            }
                        }
                    }
                    view.cache_agent_models(request_id, &agent_id);
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }

        self.load_adapter_model_catalog(request_id, adapter, cx);
    }

    /// Connect the adapter if needed and fill the open picker with its catalog.
    fn load_adapter_model_catalog(
        &mut self,
        request_id: u64,
        adapter: std::sync::Arc<dyn hex_harness::HarnessAdapter>,
        cx: &mut Context<Self>,
    ) {
        let rt = self.rt.clone();
        let workspace = self.workspace.clone();
        let model_name = adapter.instance().name.clone();
        let agent_id = adapter.instance().id.as_str().to_string();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    if !adapter.is_connected() {
                        adapter.connect(&workspace).await?;
                    }
                    adapter.list_models(None).await
                })
                .await;
            this.update(cx, |view, cx| {
                if view.model_picker_mut(request_id).is_none() {
                    return;
                }
                let acp_models = if view.current_model_agent() != agent_id {
                    Vec::new()
                } else {
                    view.shell
                        .active_session_id
                        .as_deref()
                        .and_then(|sid| view.session_config_options.get(sid))
                        .and_then(crate::ui::modals::settings::model_config_choices)
                        .map(|(_, choices)| choices)
                        .unwrap_or_default()
                };
                let Some(picker) = view.model_picker_mut(request_id) else {
                    cx.notify();
                    return;
                };
                match res {
                    Ok(Ok(models)) if models.is_empty() && acp_models.is_empty() => {
                        picker.set_agent_error(
                            &agent_id,
                            format!("{model_name} reported no models."),
                        );
                    }
                    Ok(Ok(models)) => {
                        let mut entries = models
                            .into_iter()
                            .map(|model| {
                                let provider =
                                    model.provider.clone().unwrap_or_else(|| model_name.clone());
                                ModelEntry::new(model.id, model.name, provider, false)
                                    .with_efforts(model.efforts, model.default_effort)
                            })
                            .collect::<Vec<_>>();
                        for choice in acp_models {
                            if !entries.iter().any(|entry| entry.id == choice.value) {
                                entries.push(ModelEntry::new(
                                    choice.value,
                                    choice.label,
                                    model_name.clone(),
                                    false,
                                ));
                            }
                        }
                        picker.set_agent_catalog(&agent_id, entries, None);
                    }
                    Ok(Err(err)) => picker.set_agent_error(
                        &agent_id,
                        format!("{model_name} has no model catalog: {}", err.detail()),
                    ),
                    Err(err) => picker
                        .set_agent_error(&agent_id, format!("Model catalog task aborted: {err}")),
                }
                view.cache_agent_models(request_id, &agent_id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Persist a model chosen from a backend's catalog as its default.
    pub(super) fn apply_adapter_model_choice(
        &mut self,
        instance_id: &str,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .harness
            .adapter_for_instance(&hex_harness::HarnessInstanceId::new(instance_id))
            .map(|adapter| adapter.instance().name.clone())
            .unwrap_or_else(|| instance_id.to_string());
        self.preferences
            .harness_defaults
            .entry(instance_id.to_string())
            .or_default()
            .model = Some(model_id.clone());
        if self.harness.active_id().as_str() == instance_id {
            self.update_model_identity(model_id.clone(), name.clone());
        }
        if let Err(err) = self.save_desktop_preferences() {
            self.shell
                .feed
                .add_system_notice(format!("Could not save the model default: {err}"));
        }
        self.populate_agent_settings_rows();
        self.sync_composer_harness_model_state(cx);
        self.shell
            .feed
            .add_system_notice(format!("{name}: `{model_id}` saved for new sessions."));
        cx.notify();
    }

    /// Session switches apply only after backend confirmation; Home picks are draft state.
    pub(super) fn apply_model_choice(
        &mut self,
        model_id: String,
        selected_provider: String,
        cx: &mut Context<Self>,
    ) {
        if let Some((config_id, choices)) = self
            .shell
            .active_session_id
            .as_deref()
            .and_then(|sid| self.session_config_options.get(sid))
            .and_then(crate::ui::modals::settings::model_config_choices)
        {
            if choices.iter().any(|choice| choice.value == model_id) {
                self.execute_set_config_option(config_id, model_id, cx);
                return;
            }
        }
        let agent = self.current_model_agent();
        if agent != HEX_AGENT_ID {
            self.apply_adapter_model_choice(&agent, model_id, cx);
            return;
        }
        let Some(sid) = self.shell.active_session_id.clone() else {
            self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
            self.draft_model_manual = true;
            let provider = self.provider_for_model(&model_id, selected_provider);
            self.update_model_identity(model_id, provider);
            self.home_connection_error = None;
            cx.notify();
            return;
        };
        if !self.bridge.is_connected() {
            self.shell
                .feed
                .add_system_notice("Not connected to the HEX runtime — cannot switch model.");
            cx.notify();
            return;
        }
        let generation = self.model_picker_generation;
        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let spawn_sid = sid.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.set_session_model(&spawn_sid, &model_id).await })
                .await;
            this.update(cx, |view, cx| {
                if view.model_picker_generation != generation
                    || view.shell.active_session_id.as_deref() != Some(sid.as_str())
                {
                    return;
                }
                match res {
                    Ok(Ok(resp)) if resp.is_error != Some(true) => {
                        if let Some(confirmed) = resp.model {
                            let provider = view.provider_for_model(
                                &confirmed,
                                resp.provider.clone().unwrap_or(selected_provider),
                            );
                            view.update_model_identity(confirmed, provider);
                        } else {
                            view.shell.feed.add_system_notice(format!(
                                "Model switch was not confirmed: {}",
                                resp.output
                            ));
                        }
                    }
                    Ok(Ok(resp)) => view
                        .shell
                        .feed
                        .add_system_notice(format!("Model switch failed: {}", resp.output)),
                    Ok(Err(err)) => view
                        .shell
                        .feed
                        .add_system_notice(format!("Model switch failed: {err}")),
                    Err(err) => view
                        .shell
                        .feed
                        .add_system_notice(format!("Model switch task aborted: {err}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn handle_modal_edit_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        self.abort_modal_ime();
        if matches!(
            &self.shell.active_modal,
            ActiveModal::ModelPicker(picker)
                if picker.search_query.is_empty() && matches!(key, "home" | "end")
        ) {
            return false;
        }
        if !self.modal_accepts_text_edit()
            || !matches!(
                key,
                "backspace"
                    | "delete"
                    | "left"
                    | "arrowleft"
                    | "right"
                    | "arrowright"
                    | "shift-left"
                    | "shift-arrowleft"
                    | "shift-right"
                    | "shift-arrowright"
                    | "home"
                    | "end"
                    | "shift-home"
                    | "shift-end"
            )
        {
            return false;
        }
        if matches!(key, "backspace" | "delete") {
            let credential_edit = matches!(
                &self.shell.active_modal,
                ActiveModal::Extensions(modal) if modal.editing_credential() || modal.editing_mcp_server()
            );
            if !credential_edit {
                self.record_modal_edit(TextEditKind::Delete);
            }
        }
        let selecting = key.starts_with("shift-");
        let plain_key = key.trim_start_matches("shift-");
        match &mut self.shell.active_modal {
            ActiveModal::Account(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Palette(palette) => match plain_key {
                "backspace" => palette.backspace(),
                "delete" => palette.delete(),
                "left" | "arrowleft" => palette.move_cursor(-1, selecting),
                "right" | "arrowright" => palette.move_cursor(1, selecting),
                "home" | "end" => palette.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::BranchPicker(picker) => match plain_key {
                "backspace" => picker.backspace(),
                "delete" => picker.delete(),
                "left" | "arrowleft" => picker.move_cursor(-1, selecting),
                "right" | "arrowright" => picker.move_cursor(1, selecting),
                "home" | "end" => picker.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::ProjectPicker(picker) => match plain_key {
                "backspace" => picker.backspace(),
                "delete" => picker.delete(),
                "left" | "arrowleft" => picker.move_cursor(-1, selecting),
                "right" | "arrowright" => picker.move_cursor(1, selecting),
                "home" | "end" => picker.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::CreateProject(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::ModelPicker(picker) => match plain_key {
                "backspace" => picker.backspace_search(),
                "delete" => picker.delete_search(),
                "left" | "arrowleft" => picker.move_search_cursor(-1, selecting),
                "right" | "arrowright" => picker.move_search_cursor(1, selecting),
                "home" | "end" => picker.move_search_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::SessionSearch(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Shortcuts(modal) if plain_key == "backspace" => {
                modal.backspace();
            }
            ActiveModal::SessionAction(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Extensions(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::QuickAsk(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Settings(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => {
                    modal.handle_key(if selecting { "shift-left" } else { "left" });
                }
                "right" | "arrowright" => {
                    modal.handle_key(if selecting { "shift-right" } else { "right" });
                }
                "home" | "end" => {
                    modal.handle_key(if selecting {
                        if plain_key == "end" {
                            "shift-end"
                        } else {
                            "shift-home"
                        }
                    } else {
                        plain_key
                    });
                }
                _ => {}
            },
            _ => {}
        }
        cx.notify();
        true
    }

    pub(super) fn capture_keybind_keystroke(
        &mut self,
        keystroke: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let capturing = matches!(
            &self.shell.active_modal,
            ActiveModal::Settings(modal) if modal.capturing_keybind().is_some()
        );
        if !capturing {
            return false;
        }
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.capture_keystroke(&keystroke.unparse());
        }
        self.autosave_settings(cx);
        cx.notify();
        true
    }

    /// Route a key to the open modal. Returns true when the modal consumed it.
    pub(super) fn cycle_modal_focus(&mut self, window: &mut Window, reverse: bool) {
        let ring: Vec<FocusHandle> = if self.modal_focus_ring.is_empty() {
            vec![self.modal_focus_handle.clone()]
        } else {
            self.modal_focus_ring.clone()
        };
        if ring.is_empty() {
            return;
        }
        let current = ring.iter().position(|h| h.is_focused(window));
        let next = match current {
            Some(i) if reverse => {
                if i == 0 {
                    ring.len() - 1
                } else {
                    i - 1
                }
            }
            Some(i) => (i + 1) % ring.len(),
            None => {
                if reverse {
                    ring.len() - 1
                } else {
                    0
                }
            }
        };
        ring[next].focus(window);
    }

    pub(super) fn handle_modal_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.shell.active_modal.is_open() {
            return false;
        }
        self.abort_modal_ime();
        if matches!(key, "cmd-c" | "cmd-x" | "cmd-v" | "cmd-a") {
            match key {
                "cmd-c" => {
                    if let Some(text) = self.modal_selected_text().filter(|text| !text.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "cmd-x" => {
                    if let Some(text) = self.modal_selected_text().filter(|text| !text.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.handle_modal_edit_key("backspace", cx);
                    }
                }
                "cmd-v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.modal_insert_text(&text, cx);
                    }
                }
                "cmd-a" => self.modal_select_all(cx),
                _ => unreachable!(),
            }
            return true;
        }
        if matches!(key, "cmd-z" | "cmd-shift-z") {
            let busy = match &self.shell.active_modal {
                ActiveModal::Account(modal) => modal.busy,
                ActiveModal::SessionAction(modal) => modal.busy,
                ActiveModal::Extensions(modal) => {
                    modal.busy || modal.editing_credential() || modal.editing_mcp_server()
                }
                ActiveModal::Settings(modal) => modal.busy,
                _ => false,
            };
            if busy {
                return true;
            }
            let restored = if key == "cmd-z" {
                self.undo_modal()
            } else {
                self.redo_modal()
            };
            if restored {
                cx.notify();
            }
            return true;
        }
        if self.handle_modal_edit_key(key, cx) {
            return true;
        }
        if matches!(
            key,
            "up" | "arrowup"
                | "down"
                | "arrowdown"
                | "left"
                | "arrowleft"
                | "right"
                | "arrowright"
                | "home"
                | "end"
                | "enter"
                | "tab"
                | "shift-tab"
        ) {
            self.modal_undo_break = true;
        }

        if key == "enter"
            && matches!(
                &self.shell.active_modal,
                ActiveModal::ModelPicker(picker) if picker.error().is_some()
            )
        {
            self.request_model_picker(cx);
            return true;
        }

        // Live filtering needs `&mut self` (SessionListView::filter_sessions),
        // so resolve the results before the match takes a borrow on the modal.
        let search_results = match &self.shell.active_modal {
            ActiveModal::SessionSearch(modal) => {
                let state = modal.clone();
                Some(self.search_results(&state))
            }
            _ => None,
        };
        let handled = match &mut self.shell.active_modal {
            ActiveModal::Approval(modal) => {
                if modal.is_submitting {
                    return true;
                }
                let result = modal.handle_key(key);
                if let Some(result) = result {
                    modal.is_submitting = true;
                    self.send_approval_result(result, cx);
                    true
                } else if matches!(key, "y" | "a" | "n" | "l" | "1" | "2" | "3") {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::BranchPicker(picker) => {
                if key == "escape" {
                    if picker.create_mode {
                        picker.exit_create_mode();
                    } else {
                        self.shell.dismiss_modal();
                    }
                    cx.notify();
                    return true;
                }
                if let Some(action) = picker.handle_key(key) {
                    self.execute_branch_action(action, cx);
                    return true;
                }
                match key {
                    "up" | "down" | "arrowup" | "arrowdown" | "enter" => {
                        cx.notify();
                        true
                    }
                    "backspace" => {
                        let mut query = picker.query.clone();
                        query.pop();
                        picker.set_query(query);
                        cx.notify();
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::ProjectPicker(picker) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                let action = picker.handle_key(key);
                if let Some(action) = action {
                    self.execute_project_action(action, cx);
                    return true;
                }
                match key {
                    "up" | "down" | "arrowup" | "arrowdown" | "enter" => {
                        cx.notify();
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::CreateProject(modal) => {
                if key == "escape" {
                    if !modal.submitting {
                        self.execute_create_project_action(CreateProjectAction::Cancel, cx);
                    }
                    return true;
                }
                let action = modal.handle_key(key);
                if let Some(action) = action {
                    self.execute_create_project_action(action, cx);
                    return true;
                }
                match key {
                    "up" | "down" | "arrowup" | "arrowdown" | "enter" | "tab" | "shift-tab" => {
                        cx.notify();
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::Checkpoints(modal) => {
                let busy = modal.busy;
                let outcome = modal.handle_key(key);
                match outcome {
                    CheckpointsKey::Dismiss => {
                        if !busy {
                            self.shell.dismiss_modal();
                        } else {
                            self.show_toast(
                                "Busy — wait for the checkpoint operation to finish",
                                cx,
                            );
                        }
                        cx.notify();
                        true
                    }
                    CheckpointsKey::Capture => {
                        self.capture_checkpoint_now(cx);
                        true
                    }
                    CheckpointsKey::Activate => {
                        let commit = match &mut self.shell.active_modal {
                            ActiveModal::Checkpoints(modal) => modal.activate_restore(),
                            _ => None,
                        };
                        match commit {
                            Some(commit) => self.restore_checkpoint(commit, cx),
                            None => cx.notify(),
                        }
                        true
                    }
                    CheckpointsKey::SelectionChanged => {
                        cx.notify();
                        true
                    }
                    CheckpointsKey::Ignored => false,
                }
            }
            ActiveModal::Worktrees(modal) => {
                let busy = modal.busy;
                let outcome = modal.handle_key(key);
                match outcome {
                    crate::ui::modals::WorktreesKey::Dismiss => {
                        if !busy {
                            self.shell.dismiss_modal();
                        } else {
                            self.show_toast("Busy — wait for the worktree operation to finish", cx);
                        }
                        cx.notify();
                        true
                    }
                    crate::ui::modals::WorktreesKey::Activate => {
                        if let ActiveModal::Worktrees(m) = &self.shell.active_modal {
                            if m.can_create() {
                                self.create_worktree_from_modal(cx);
                                return true;
                            }
                        }
                        self.open_selected_worktree(cx);
                        true
                    }
                    crate::ui::modals::WorktreesKey::SelectionChanged => {
                        cx.notify();
                        true
                    }
                    crate::ui::modals::WorktreesKey::Ignored => false,
                }
            }
            ActiveModal::Palette(palette) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if let Some(action) = palette.handle_key(key) {
                    self.shell.dismiss_modal();
                    self.execute_palette_action(action, cx);
                    return true;
                }
                match key {
                    // handle_key already moved the highlight; consume the key so
                    // it never reaches the editor underneath the modal.
                    "up" | "down" | "enter" => {
                        cx.notify();
                        true
                    }
                    "backspace" => {
                        let mut query = palette.query.clone();
                        query.pop();
                        palette.set_query(query);
                        cx.notify();
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::ModelPicker(picker) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if key == "backspace" {
                    picker.backspace_search();
                    self.sync_model_picker_loads(cx);
                    cx.notify();
                    return true;
                }
                match picker.handle_key(key) {
                    Some(effect) => {
                        self.apply_model_picker_effect(effect, cx);
                        self.sync_model_picker_loads(cx);
                        cx.notify();
                        true
                    }
                    None => false,
                }
            }
            ActiveModal::Account(modal) => {
                if key == "escape" && !modal.busy && modal.cancel_confirmation() {
                    cx.notify();
                    return true;
                }
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if modal.busy {
                    return true;
                }
                if key == "backspace" {
                    modal.backspace();
                    cx.notify();
                    return true;
                }
                if let Some(action) = modal.handle_key(key) {
                    self.execute_account_action(action, cx);
                    return true;
                }
                // Consume navigation keys so they never reach the composer.
                if matches!(
                    key,
                    "tab" | "shift-tab" | "up" | "arrowup" | "down" | "arrowdown" | "enter"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::SessionAction(modal) => {
                if key == "escape"
                    && !modal.busy
                    && matches!(modal.mode, SessionActionMode::DeleteConfirm)
                {
                    modal.mode = SessionActionMode::Menu { selected: 4 };
                    cx.notify();
                    return true;
                }
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if modal.busy {
                    return true;
                }
                if key == "backspace" {
                    modal.backspace();
                    cx.notify();
                    return true;
                }
                if let Some(outcome) = modal.handle_key(key) {
                    self.execute_session_action(outcome, cx);
                    return true;
                }
                if matches!(key, "up" | "arrowup" | "down" | "arrowdown" | "enter") {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::SessionSearch(modal) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                let results = search_results
                    .as_ref()
                    .expect("search results precomputed for SessionSearch");
                let count = results.len();
                match key {
                    "up" | "arrowup" => {
                        modal.move_selection(-1, count);
                        cx.notify();
                        true
                    }
                    "down" | "arrowdown" => {
                        modal.move_selection(1, count);
                        cx.notify();
                        true
                    }
                    "enter" => {
                        if let Some(session) =
                            results.get(modal.selected.min(count.saturating_sub(1)))
                        {
                            let id = session.id.clone();
                            self.shell.dismiss_modal();
                            self.switch_session(id, cx);
                        }
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::QuickAsk(modal) => {
                match modal.handle_key(key) {
                    QuickAskKey::Dismiss => {
                        self.dismiss_quick_ask(cx);
                        true
                    }
                    QuickAskKey::Ask => {
                        self.ask_quick_ask(cx);
                        true
                    }
                    QuickAskKey::OpenInChat => {
                        self.open_quick_ask_in_chat(cx);
                        true
                    }
                    QuickAskKey::Ignored => {
                        // Keep navigation out of the composer underneath.
                        if matches!(
                            key,
                            "up" | "arrowup" | "down" | "arrowdown" | "enter" | "backspace"
                        ) {
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    }
                }
            }
            ActiveModal::Processes(modal) => {
                let busy = modal.busy;
                match modal.handle_key(key) {
                    ProcessesKey::Dismiss => {
                        // A stop request keeps running in the background; the
                        // modal can close while it is in flight.
                        self.dismiss_processes_modal(cx);
                        true
                    }
                    ProcessesKey::Refresh => {
                        if !busy {
                            self.reload_processes(cx);
                            cx.notify();
                        }
                        true
                    }
                    ProcessesKey::Activate => {
                        let id = match &mut self.shell.active_modal {
                            ActiveModal::Processes(modal) => modal.activate_kill(),
                            _ => None,
                        };
                        match id {
                            Some(id) => self.kill_background_process(id, cx),
                            None => cx.notify(),
                        }
                        true
                    }
                    ProcessesKey::SelectionChanged => {
                        let selected = match &self.shell.active_modal {
                            ActiveModal::Processes(modal) => {
                                modal.selected_process().map(|entry| entry.id.clone())
                            }
                            _ => None,
                        };
                        if let Some(id) = selected {
                            self.load_process_output(id, cx);
                        } else {
                            cx.notify();
                        }
                        true
                    }
                    ProcessesKey::Ignored => false,
                }
            }
            ActiveModal::About => {
                if matches!(key, "escape" | "enter") {
                    self.shell.dismiss_modal();
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::Shortcuts(modal) => match key {
                "escape" => {
                    if modal.query.is_empty() {
                        self.shell.dismiss_modal();
                    } else {
                        modal.query.clear();
                    }
                    cx.notify();
                    true
                }
                "backspace" => {
                    modal.backspace();
                    cx.notify();
                    true
                }
                _ => false,
            },
            ActiveModal::ConfirmClose(modal) => match key {
                "escape" => {
                    self.shell.dismiss_modal();
                    cx.notify();
                    true
                }
                "left" | "arrowleft" | "right" | "arrowright" | "tab" | "shift-tab" => {
                    modal.selected = if modal.selected == 0 { 1 } else { 0 };
                    cx.notify();
                    true
                }
                "enter" => {
                    let proceed = modal.selected == 1;
                    let target = modal.target;
                    if proceed {
                        self.execute_close_confirm(target, None, cx);
                    } else {
                        self.shell.dismiss_modal();
                        cx.notify();
                    }
                    true
                }
                _ => false,
            },
            ActiveModal::AgentPicker(modal) => match key {
                "escape" => {
                    self.shell.dismiss_modal();
                    cx.notify();
                    true
                }
                "up" | "arrowup" => {
                    modal.move_selection(-1);
                    cx.notify();
                    true
                }
                "down" | "arrowdown" => {
                    modal.move_selection(1);
                    cx.notify();
                    true
                }
                "enter" => {
                    if let Some(id) = modal.selected_id().map(str::to_string) {
                        self.execute_agent_picker_interaction(
                            AgentPickerInteraction::Select(id),
                            cx,
                        );
                    }
                    true
                }
                _ => false,
            },
            ActiveModal::Settings(modal) => {
                if modal.busy {
                    return true;
                }
                if modal.capturing_keybind().is_some() {
                    modal.capture_keystroke(key);
                    self.autosave_settings(cx);
                    cx.notify();
                    return true;
                }
                if key == "escape" {
                    if modal.open_dropdown.is_some() {
                        modal.open_dropdown = None;
                    } else if modal.searching {
                        modal.cancel_search();
                    } else if modal.editing {
                        modal.cancel_edit();
                    } else {
                        self.autosave_settings(cx);
                        self.shell.dismiss_modal();
                    }
                    cx.notify();
                    return true;
                }
                match modal.handle_key(key) {
                    Some(SettingsAction::Save) => {
                        // Enter on the footer retries a failed automatic save.
                        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                            modal.busy = false;
                            modal.clear_autosave_attempt();
                        }
                        self.autosave_settings(cx);
                        return true;
                    }
                    Some(SettingsAction::Activate(key)) => {
                        self.activate_settings_action(key, cx);
                        return true;
                    }
                    Some(SettingsAction::SaveProviderCredential(provider, credential)) => {
                        self.execute_provider_credential_save(provider, credential, cx);
                        return true;
                    }
                    Some(SettingsAction::SaveProviderEndpoint(provider, base_url)) => {
                        self.execute_provider_endpoint_save(provider, base_url, cx);
                        return true;
                    }
                    Some(SettingsAction::SaveToolPolicy(tool, mode)) => {
                        self.execute_tool_policy_save(tool, mode, cx);
                        return true;
                    }
                    Some(SettingsAction::ToggleSkill(skill, enable)) => {
                        self.execute_skill_toggle(skill, enable, cx);
                        return true;
                    }
                    Some(SettingsAction::DeleteProviderCredential(provider)) => {
                        self.execute_provider_credential_delete(provider, cx);
                        return true;
                    }
                    Some(SettingsAction::SetConfigOption(config_id, value)) => {
                        self.execute_set_config_option(config_id, value, cx);
                        return true;
                    }
                    None => self.autosave_settings(cx),
                }
                // Consume navigation keys so they never reach the composer.
                if matches!(
                    key,
                    "up" | "arrowup"
                        | "down"
                        | "arrowdown"
                        | "left"
                        | "arrowleft"
                        | "right"
                        | "arrowright"
                        | "pageup"
                        | "pagedown"
                        | "enter"
                        | "tab"
                        | "shift-tab"
                        | "backspace"
                        | "home"
                        | "end"
                        | "delete"
                        | "/"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::Extensions(_) => {
                let interaction = match &mut self.shell.active_modal {
                    ActiveModal::Extensions(modal) => modal.handle_key(key),
                    _ => unreachable!("extensions modal"),
                };
                if let Some(interaction) = interaction {
                    self.execute_extension_interaction(interaction, cx);
                    return true;
                }
                if matches!(
                    key,
                    "up" | "arrowup"
                        | "down"
                        | "arrowdown"
                        | "left"
                        | "arrowleft"
                        | "right"
                        | "arrowright"
                        | "home"
                        | "end"
                        | "enter"
                        | "tab"
                        | "shift-tab"
                        | "backspace"
                        | "delete"
                        | "/"
                        | "escape"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::None => false,
        };
        if handled {
            true
        } else if self.shell.active_modal.is_open() && matches!(key, "tab" | "shift-tab") {
            // Trap Tab inside the active modal so focus cannot escape behind the scrim.
            // Global key handling may also cycle focus; this keeps direct callers safe.
            true
        } else {
            false
        }
    }

    pub(super) fn open_worktrees_modal(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.shell
                .feed
                .add_system_notice("Open a project before managing worktrees.");
            cx.notify();
            return;
        }
        let current = self.workspace.to_string_lossy().to_string();
        self.shell
            .open_worktrees(crate::ui::modals::WorktreesModal::loading(current));
        self.reload_worktrees(cx);
    }

    pub(super) fn reload_worktrees(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || crate::git_worktrees::list_worktrees(&ws))
                .await;
            this.update(cx, |view, cx| {
                if !matches!(view.shell.active_modal, ActiveModal::Worktrees(_)) {
                    return;
                }
                match res {
                    Ok(Ok(worktrees)) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_worktrees(worktrees);
                        }
                    }
                    Ok(Err(err)) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(err));
                        }
                    }
                    Err(err) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(format!("git task aborted: {err}")));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn execute_worktrees_interaction(
        &mut self,
        interaction: crate::ui::modals::WorktreesInteraction,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::modals::WorktreesInteraction;
        match interaction {
            WorktreesInteraction::Select(index) => {
                if let ActiveModal::Worktrees(modal) = &mut self.shell.active_modal {
                    modal.selected = index.min(modal.worktrees.len().saturating_sub(1));
                    modal.clear_remove_confirmation();
                }
                cx.notify();
            }
            WorktreesInteraction::ToggleCreateMode => {
                let load_branches = match &mut self.shell.active_modal {
                    ActiveModal::Worktrees(modal) => {
                        modal.toggle_create_mode();
                        modal.use_existing_branch
                    }
                    _ => false,
                };
                if load_branches {
                    self.load_worktree_branches(cx);
                }
                cx.notify();
            }
            WorktreesInteraction::PickBranch(branch) => {
                if let ActiveModal::Worktrees(modal) = &mut self.shell.active_modal {
                    modal.select_branch(branch);
                }
                cx.notify();
            }
            WorktreesInteraction::Create => self.create_worktree_from_modal(cx),
            WorktreesInteraction::OpenSelected => self.open_selected_worktree(cx),
            WorktreesInteraction::RemoveSelected => self.remove_selected_worktree(false, cx),
            WorktreesInteraction::ForceRemoveSelected => self.remove_selected_worktree(true, cx),
            WorktreesInteraction::Close => {
                if matches!(&self.shell.active_modal, ActiveModal::Worktrees(m) if m.busy) {
                    return;
                }
                self.shell.dismiss_modal();
                cx.notify();
            }
        }
    }

    /// Refreshes the context rail's worktree list for the active repository.
    pub(super) fn refresh_worktrees(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.worktrees.clear();
            return;
        }
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || crate::git_worktrees::list_worktrees(&ws))
                .await;
            this.update(cx, |view, cx| {
                view.worktrees = res.ok().and_then(Result::ok).unwrap_or_default();
                // The rail cache keys on session/env state, not worktrees.
                view.right_sidebar_cache_key = None;
                view.sync_right_sidebar_data();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Loads local branches for the existing-branch picker.
    fn load_worktree_branches(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || crate::git_worktrees::list_local_branches(&ws))
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(branches)) => modal.set_branch_options(branches),
                        Ok(Err(err)) => modal.error = Some(err),
                        Err(err) => modal.error = Some(format!("git task aborted: {err}")),
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn create_worktree_from_modal(&mut self, cx: &mut Context<Self>) {
        let (branch, use_existing, ok) = match &self.shell.active_modal {
            ActiveModal::Worktrees(modal) => (
                modal.branch_name.trim().to_string(),
                modal.use_existing_branch,
                modal.can_create(),
            ),
            _ => return,
        };
        if !ok {
            return;
        }
        if let ActiveModal::Worktrees(modal) = &mut self.shell.active_modal {
            modal.busy = true;
            modal.error = None;
            modal.status = None;
        }
        cx.notify();
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let branch_for_path = branch.clone();
            let res = rt
                .spawn_blocking(move || {
                    let path =
                        crate::git_worktrees::suggested_worktree_path(&ws, &branch_for_path)?;
                    let created = if use_existing {
                        crate::git_worktrees::create_worktree_for_existing_branch(
                            &ws, &path, &branch,
                        )?
                    } else {
                        crate::git_worktrees::create_worktree(&ws, &path, &branch)?
                    };
                    Ok::<_, String>(created)
                })
                .await;
            this.update(cx, |view, cx| {
                if !matches!(view.shell.active_modal, ActiveModal::Worktrees(_)) {
                    return;
                }
                match res {
                    Ok(Ok(created)) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            modal.status = Some(format!(
                                "Created worktree {} at {}",
                                created.display_branch(),
                                created.path
                            ));
                            modal.branch_name.clear();
                            modal.cursor = 0;
                            modal.anchor = 0;
                        }
                        view.reload_worktrees(cx);
                        view.refresh_worktrees(cx);
                    }
                    Ok(Err(err)) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(err));
                        }
                    }
                    Err(err) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(format!("git task aborted: {err}")));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_selected_worktree(&mut self, cx: &mut Context<Self>) {
        let path = match &self.shell.active_modal {
            ActiveModal::Worktrees(modal) => modal.selected_worktree().map(|wt| wt.path.clone()),
            _ => None,
        };
        let Some(path) = path else {
            return;
        };
        self.shell.dismiss_modal();
        self.switch_project(path, cx);
    }

    fn remove_selected_worktree(&mut self, force: bool, cx: &mut Context<Self>) {
        let (path, ok) = match &self.shell.active_modal {
            ActiveModal::Worktrees(modal) => (
                modal.selected_worktree().map(|wt| wt.path.clone()),
                modal.can_remove_selected(),
            ),
            _ => return,
        };
        let Some(path) = path else {
            return;
        };
        if !ok {
            return;
        }
        if !force {
            // Safety prompt: require explicit confirmation for dirty worktrees.
            let path_buf = std::path::PathBuf::from(&path);
            let dirty = crate::git_worktrees::worktree_is_dirty(&path_buf).unwrap_or(false);
            if dirty {
                if let ActiveModal::Worktrees(modal) = &mut self.shell.active_modal {
                    modal.arm_remove_confirmation(path.clone());
                    modal.error = Some(format!(
                        "Worktree has uncommitted changes: {path}. Click Force remove to confirm."
                    ));
                }
                cx.notify();
                return;
            }
        }
        if let ActiveModal::Worktrees(modal) = &mut self.shell.active_modal {
            modal.busy = true;
            modal.error = None;
            modal.status = None;
        }
        cx.notify();
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let path_buf = std::path::PathBuf::from(&path);
            let res = rt
                .spawn_blocking(move || {
                    crate::git_worktrees::remove_worktree(&ws, &path_buf, force)
                })
                .await;
            this.update(cx, |view, cx| {
                if !matches!(view.shell.active_modal, ActiveModal::Worktrees(_)) {
                    return;
                }
                match res {
                    Ok(Ok(())) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            modal.clear_remove_confirmation();
                            modal.status = Some(format!("Removed worktree {path}"));
                        }
                        view.reload_worktrees(cx);
                        view.refresh_worktrees(cx);
                    }
                    Ok(Err(err)) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(err));
                        }
                    }
                    Err(err) => {
                        if let ActiveModal::Worktrees(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(format!("git task aborted: {err}")));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
