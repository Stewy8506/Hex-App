use super::*;

impl ChatView {
    // ------------------------------------------------------------------
    // Turns
    // ------------------------------------------------------------------

    pub(super) fn trigger_composer_bloom(&mut self) {
        self.composer_bloom_gen = self.composer_bloom_gen.wrapping_add(1).max(1);
    }

    pub(super) fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let text = self.content.trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        self.trigger_composer_bloom();
        self.submit_text(text, cx);
    }

    pub(super) fn prompt_params(
        &self,
        session_id: &str,
        text: &str,
        attachments: Vec<String>,
    ) -> SessionPromptParams {
        let mut params = if attachments.is_empty() {
            SessionPromptParams::new_text(session_id, text)
        } else {
            SessionPromptParams::new_text_with_attachments(session_id, text, attachments)
        };
        params.project_session_id = self
            .team_workspace
            .live_status()
            .map(|status| status.project_session_id.clone());
        params.with_mode(self.session_mode)
    }

    pub(super) fn apply_session_mode(&mut self, session_id: &str, mode: SessionMode) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.session_mode = mode;
            if mode != SessionMode::Chat {
                self.last_project_mode = mode;
            }
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.mode = mode;
        }
    }

    pub(super) fn active_supports_chat_mode(&self) -> bool {
        if !self.show_home {
            if let Some(session_id) = self.shell.active_session_id.as_deref() {
                return self.harness.is_hex_session(session_id);
            }
        }
        self.harness.is_hex_active()
    }

    pub(super) fn toggle_chat_mode(&mut self, cx: &mut Context<Self>) {
        if self.active_turn_running() {
            return;
        }
        if !self.active_supports_chat_mode() {
            if self.session_mode == SessionMode::Chat {
                let fallback = if self.last_project_mode == SessionMode::Chat {
                    SessionMode::Agent
                } else {
                    self.last_project_mode
                };
                self.set_session_mode(fallback, cx);
            }
            return;
        }
        let target = if self.session_mode == SessionMode::Chat {
            self.last_project_mode
        } else {
            self.last_project_mode = self.session_mode;
            SessionMode::Chat
        };
        self.set_session_mode(target, cx);
    }

    /// Canonical composer mode → harness-native mode id. HEX speaks its own wire
    /// modes through the bridge; Claude Code names its permission modes
    /// differently; ACP agents advertise their own ids, where the lowercase
    /// canonical name is the only honest guess; Codex fixes its policy when the
    /// thread starts.
    pub(super) fn harness_mode_id(
        kind: hex_harness::HarnessKind,
        mode: SessionMode,
    ) -> Option<&'static str> {
        match (kind, mode) {
            (hex_harness::HarnessKind::Hex, _) | (hex_harness::HarnessKind::Codex, _) => None,
            (hex_harness::HarnessKind::Claude, SessionMode::Plan) => Some("plan"),
            (hex_harness::HarnessKind::Claude, SessionMode::Agent | SessionMode::Code) => {
                Some("acceptEdits")
            }
            (hex_harness::HarnessKind::Claude, SessionMode::Chat) => Some("default"),
            (hex_harness::HarnessKind::Acp, SessionMode::Plan) => Some("plan"),
            (hex_harness::HarnessKind::Acp, SessionMode::Agent) => Some("agent"),
            (hex_harness::HarnessKind::Acp, SessionMode::Code) => Some("code"),
            (hex_harness::HarnessKind::Acp, SessionMode::Chat) => Some("chat"),
            // Qoder advertises default/acceptEdits/auto/dontAsk/yolo; mirror
            // Claude's mapping. It has no plan mode, so Plan stays on the
            // approval-gated default.
            (hex_harness::HarnessKind::Qoder, SessionMode::Agent | SessionMode::Code) => {
                Some("acceptEdits")
            }
            (hex_harness::HarnessKind::Qoder, _) => Some("default"),
        }
    }

    pub(super) fn set_session_mode(&mut self, mode: SessionMode, cx: &mut Context<Self>) {
        if mode == SessionMode::Chat && !self.active_supports_chat_mode() {
            return;
        }
        if mode != SessionMode::Chat {
            self.last_project_mode = mode;
        }
        self.session_mode = mode;
        self.trigger_composer_bloom();
        if let Some(session_id) = self.shell.active_session_id.clone() {
            let bridge = self.bridge.clone();
            let adapter = self.harness.adapter_for_session(&session_id);
            let harness_kind = adapter.kind();
            // A resumed session can be keyed by a UI id that differs from its
            // native one; the adapter needs the native id.
            let native_id = self
                .harness
                .resume_target(&session_id)
                .map(|entry| entry.native_session_id)
                .unwrap_or_else(|| session_id.clone());
            let rt = self.rt.clone();
            let sid = session_id.clone();
            cx.spawn(async move |this, cx| {
                let result = rt
                    .spawn(async move {
                        if harness_kind == hex_harness::HarnessKind::Hex {
                            return bridge
                                .set_session_mode(&sid, mode)
                                .await
                                .map(|_| ())
                                .map_err(|error| error.to_string());
                        }
                        match Self::harness_mode_id(harness_kind, mode) {
                            Some(native_mode) => {
                                let target = hex_harness::SessionRef::new(
                                    adapter.instance().id.clone(),
                                    native_id,
                                );
                                adapter
                                    .set_mode(&target, native_mode)
                                    .await
                                    .map_err(|error| error.detail())
                            }
                            None => Err(format!(
                                "{} takes its mode when a session starts",
                                adapter.instance().name
                            )),
                        }
                    })
                    .await;
                this.update(cx, |view, cx| {
                    let error = match result {
                        Ok(Ok(())) => None,
                        Ok(Err(error)) => Some(error),
                        Err(error) => Some(error.to_string()),
                    };
                    if let Some(error) = error {
                        if view.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                            view.shell.feed.add_system_notice(format!(
                                "Could not apply {} mode to the runtime: {error}",
                                mode.label()
                            ));
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn route_slash_command(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(dispatch) = parse_slash_dispatch(text) else {
            return false;
        };
        self.reset_editor(cx);
        match dispatch {
            SlashDispatch::SetMode { mode, goal } => {
                if mode == SessionMode::Chat && !self.active_supports_chat_mode() {
                    self.shell.feed.add_system_notice(
                        "Chat mode is only available with the HEX Agent harness.",
                    );
                    cx.notify();
                    return true;
                }
                self.set_session_mode(mode, cx);
                if goal.is_empty() {
                    let detail = match mode {
                        SessionMode::Plan => "Read-only planning enabled.",
                        SessionMode::Agent => "Autonomous agent execution enabled.",
                        SessionMode::Code => "Direct code execution enabled.",
                        SessionMode::Chat => "General chat mode enabled.",
                    };
                    self.shell.feed.add_system_notice(detail);
                    cx.notify();
                } else {
                    self.submit_text(goal, cx);
                }
            }
            SlashDispatch::CycleMode => {
                let mode = self.session_mode.next();
                self.set_session_mode(mode, cx);
                self.shell
                    .feed
                    .add_system_notice(format!("Switched to {} mode.", mode.label()));
                cx.notify();
            }
            SlashDispatch::SetConfigOption { config_id, value } => {
                self.set_active_session_config_option(config_id, value, cx);
            }
            SlashDispatch::InvalidConfigOption(message) => {
                self.shell.feed.add_system_notice(message);
                cx.notify();
            }
            SlashDispatch::InvalidMode(mode) => {
                self.shell.feed.add_system_notice(format!(
                    "Unknown mode \"{mode}\". Choose /plan, /agent, /code, or /chat."
                ));
                cx.notify();
            }
        }
        true
    }

    fn set_active_session_config_option(
        &mut self,
        config_id: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.shell.active_session_id.clone() else {
            self.shell
                .feed
                .add_system_notice("Start a session before setting ACP config options.");
            cx.notify();
            return;
        };
        let adapter = self.harness.adapter_for_session(&session_id);
        let target =
            hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
        let parsed = serde_json::from_str::<serde_json::Value>(&value)
            .unwrap_or_else(|_| serde_json::Value::String(value.clone()));
        // Persist selection across restart.
        self.preferences
            .acp_config_options
            .insert(config_id.clone(), value.clone());
        let _ = self.save_desktop_preferences();
        let rt = self.rt.clone();
        self.shell
            .feed
            .add_system_notice(format!("Setting ACP config option `{config_id}`..."));
        cx.notify();
        let config_id_for_task = config_id.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    adapter
                        .set_config_option(&target, &config_id_for_task, parsed)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(Ok(_)) => view
                        .shell
                        .feed
                        .add_system_notice(format!("ACP config option `{config_id}` updated.")),
                    Ok(Err(err)) => view.shell.feed.add_system_notice(format!(
                        "ACP config option `{config_id}` failed: {err}"
                    )),
                    Err(err) => view.shell.feed.add_system_notice(format!(
                        "ACP config option `{config_id}` task aborted: {err}"
                    )),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn active_session_config_options(&self) -> Option<serde_json::Value> {
        let session_id = self.shell.active_session_id.as_deref()?;
        self.session_config_options.get(session_id).cloned()
    }

    pub(super) fn merge_persisted_config_options(&self, options: &mut serde_json::Value) {
        for (id, value) in &self.preferences.acp_config_options {
            let _ = crate::ui::modals::settings::apply_config_value_to_options(options, id, value);
        }
    }

    pub(super) fn reapply_persisted_config_options(
        &mut self,
        session_id: String,
        options: &serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        if self.preferences.acp_config_options.is_empty()
            || !self.config_reapply_attempted.insert(session_id.clone())
        {
            return;
        }
        let rows = crate::ui::modals::settings::parse_config_option_rows(options);
        let adapter = self.harness.adapter_for_session(&session_id);
        let rt = self.rt.clone();
        for (id, value) in self.preferences.acp_config_options.clone() {
            let current = rows.iter().find(|r| r.id == id).map(|r| r.current.clone());
            if current.as_deref() == Some(value.as_str()) {
                continue;
            }
            let target =
                hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
            let parsed = serde_json::from_str::<serde_json::Value>(&value)
                .unwrap_or_else(|_| serde_json::Value::String(value.clone()));
            let adapter = adapter.clone();
            let id_for_task = id.clone();
            let rt = rt.clone();
            cx.spawn(async move |_this, _cx| {
                let _ = rt
                    .spawn(async move {
                        adapter
                            .set_config_option(&target, &id_for_task, parsed)
                            .await
                    })
                    .await;
            })
            .detach();
        }
    }

    pub(super) fn populate_settings_harness_context(
        &self,
        modal: &mut crate::ui::modals::settings::SettingsModal,
    ) {
        modal.set_model_catalog(self.model_catalog.clone());
        let caps = self.harness.active_capabilities();
        let mut options = self.active_session_config_options();
        if options.is_none() && !self.preferences.acp_config_options.is_empty() {
            let rows: Vec<serde_json::Value> = self
                .preferences
                .acp_config_options
                .iter()
                .map(|(id, value)| serde_json::json!({"id": id, "name": id, "currentValue": value}))
                .collect();
            options = Some(serde_json::json!({ "configOptions": rows }));
        }
        modal.set_harness_capabilities(
            self.harness.active_instance_id().to_string(),
            caps.matrix(),
            options,
        );
    }

    pub(super) fn execute_set_config_option(
        &mut self,
        config_id: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        self.preferences
            .acp_config_options
            .insert(config_id.clone(), value.clone());
        let _ = self.save_desktop_preferences();
        let Some(session_id) = self.shell.active_session_id.clone() else {
            self.shell
                .feed
                .add_system_notice("Start a session before setting ACP config options.");
            cx.notify();
            return;
        };
        // Optimistically reflect selection in stored session config options.
        if let Some(opts) = self.session_config_options.get_mut(&session_id) {
            // best-effort local patch
            fn patch(v: &mut serde_json::Value, config_id: &str, value: &str) -> bool {
                match v {
                    serde_json::Value::Array(items) => {
                        let mut changed = false;
                        for item in items {
                            changed |= patch(item, config_id, value);
                        }
                        changed
                    }
                    serde_json::Value::Object(map) => {
                        let id = map
                            .get("id")
                            .and_then(|v| v.as_str())
                            .or_else(|| map.get("configId").and_then(|v| v.as_str()))
                            .or_else(|| map.get("name").and_then(|v| v.as_str()));
                        let mut changed = false;
                        if id == Some(config_id) {
                            let val = serde_json::Value::String(value.to_string());
                            if map.contains_key("currentValue") {
                                map.insert("currentValue".into(), val);
                                changed = true;
                            } else {
                                map.insert("value".into(), val);
                                changed = true;
                            }
                        }
                        for k in ["configOptions", "config_options", "options", "items"] {
                            if let Some(inner) = map.get_mut(k) {
                                changed |= patch(inner, config_id, value);
                            }
                        }
                        changed
                    }
                    _ => false,
                }
            }
            let _ = patch(opts, &config_id, &value);
        }
        let adapter = self.harness.adapter_for_session(&session_id);
        let target =
            hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
        let parsed = serde_json::from_str::<serde_json::Value>(&value)
            .unwrap_or_else(|_| serde_json::Value::String(value.clone()));
        let rt = self.rt.clone();
        let config_id_for_task = config_id.clone();
        let session_id_for_task = session_id.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    adapter
                        .set_config_option(&target, &config_id_for_task, parsed)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(Ok(resp)) => {
                        // If adapter/harness didn't emit event, store returned options when present.
                        if let Some(options) = resp
                            .get("configOptions")
                            .cloned()
                            .or_else(|| resp.get("options").cloned())
                        {
                            view.session_config_options
                                .insert(session_id_for_task.clone(), options.clone());
                            if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                                modal.set_session_config_options(options);
                            }
                        }
                        view.shell
                            .feed
                            .add_system_notice(format!("ACP config option `{config_id}` updated."));
                    }
                    Ok(Err(err)) => view.shell.feed.add_system_notice(format!(
                        "ACP config option `{config_id}` failed: {err}"
                    )),
                    Err(err) => view.shell.feed.add_system_notice(format!(
                        "ACP config option `{config_id}` task aborted: {err}"
                    )),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn submit_clarification_choice(&mut self, option: String, cx: &mut Context<Self>) {
        self.send_clarification_response(option.clone(), Some(option), false, cx);
    }

    pub(super) fn skip_clarification(&mut self, cx: &mut Context<Self>) {
        self.send_clarification_response(String::new(), None, true, cx);
    }

    pub(super) fn send_clarification_response(
        &mut self,
        answer: String,
        selected_option: Option<String>,
        skipped: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.planning.clarification.as_ref() else {
            return;
        };
        if state.submitting {
            return;
        }
        let request = state.request.clone();
        let answer = answer.trim().to_string();
        if !skipped {
            if answer.chars().count() > 4000 {
                self.shell.feed.add_system_notice(
                    "Clarification answers must be 4,000 characters or fewer.".to_string(),
                );
                cx.notify();
                return;
            }
            if let Some(option) = &selected_option {
                if !request.options.iter().any(|candidate| candidate == option) {
                    self.shell.feed.add_system_notice(
                        "That clarification option is no longer available.".to_string(),
                    );
                    cx.notify();
                    return;
                }
            } else if !request.allow_freeform {
                self.shell.feed.add_system_notice(
                    "Choose one of the clarification options or skip the question.".to_string(),
                );
                cx.notify();
                return;
            }
            if answer.is_empty() && selected_option.is_none() {
                self.shell.feed.add_system_notice(
                    "Type a clarification answer or skip the question.".to_string(),
                );
                cx.notify();
                return;
            }
        }
        if !self.bridge.is_connected() {
            self.close_clarification(
                &request.session_id,
                "Clarification closed because the runtime connection was lost.".to_string(),
            );
            self.sync_transport_state();
            cx.notify();
            return;
        }

        self.planning
            .clarification
            .as_mut()
            .expect("clarification present")
            .submitting = true;
        let session_id = request.session_id.clone();
        let clarify_id = request.clarify_id.clone();
        let freeform = selected_option.is_none() && !skipped;
        let params = ClarifyResponseParams {
            clarify_id: clarify_id.clone(),
            session_id: Some(session_id.clone()),
            answer: answer.clone(),
            selected_option,
            skipped,
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.send_clarify_response(params).await })
                .await;
            this.update(cx, |view, cx| {
                if !view.finish_clarification(&session_id, &clarify_id) {
                    return;
                }
                let outcome = match result {
                    Ok(Ok(response)) if response.applied != Some(false) => {
                        if skipped {
                            ClarifyOutcome::Skipped
                        } else {
                            ClarifyOutcome::Answered(answer.clone())
                        }
                    }
                    Ok(Ok(_)) => ClarifyOutcome::Closed(
                        "Clarification was closed before the response was applied.".to_string(),
                    ),
                    Ok(Err(error)) => {
                        ClarifyOutcome::Closed(format!("Clarification response failed: {error}"))
                    }
                    Err(error) => ClarifyOutcome::Closed(format!(
                        "Clarification response task aborted: {error}"
                    )),
                };
                view.record_clarify_outcome(&session_id, ClarifyCard { request, outcome });
                if view.shell.active_session_id.as_deref() == Some(session_id.as_str())
                    && freeform
                    && view.content.trim() == answer
                {
                    view.reset_editor(cx);
                }
                view.sync_transport_state();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn latest_plan_card(&self, path: &str) -> Option<PlanArtifactCard> {
        self.shell
            .feed
            .messages
            .iter()
            .rev()
            .find_map(|item| match item.as_ref() {
                MessageItem::PlanArtifact(card) if card.plan.path == path => Some(card.clone()),
                _ => None,
            })
    }

    pub(super) fn handle_plan_action(
        &mut self,
        path: &str,
        action: PlanAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.latest_plan_card(path) else {
            self.shell
                .feed
                .add_system_notice("That plan is no longer available in this session.".to_string());
            cx.notify();
            return;
        };
        match action {
            PlanAction::Copy => {
                let Some(markdown) = card.plan.markdown else {
                    self.shell.feed.add_system_notice(
                        "Plan content was not included in the notification.".to_string(),
                    );
                    cx.notify();
                    return;
                };
                cx.write_to_clipboard(ClipboardItem::new_string(markdown));
            }
            PlanAction::Open => {
                let Some(target) = card.confined_workspace_path(&self.workspace) else {
                    self.shell.feed.add_system_notice(
                        "Plan file is missing or outside the workspace's .hex/plans/ directory."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                };
                #[cfg(target_os = "macos")]
                {
                    let rt = self.rt.clone();
                    cx.spawn(async move |this, cx| {
                        let result = rt
                            .spawn(async move {
                                tokio::process::Command::new("open")
                                    .arg(target)
                                    .output()
                                    .await
                            })
                            .await;
                        this.update(cx, |view, cx| {
                            if !matches!(result, Ok(Ok(output)) if output.status.success()) {
                                view.shell.feed.add_system_notice(
                                    "macOS could not open the plan file.".to_string(),
                                );
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = target;
                    self.shell.feed.add_system_notice(
                        "Opening plan files is supported on macOS only.".to_string(),
                    );
                    cx.notify();
                }
            }
            PlanAction::Implement => {
                if self.active_turn_running() || self.planning.clarification.is_some() {
                    self.shell.feed.add_system_notice(
                        "Finish the current turn or clarification before implementing the plan."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                }
                let Some(_) = card.confined_workspace_path(&self.workspace) else {
                    self.shell.feed.add_system_notice(
                        "Plan file is missing or outside the workspace's .hex/plans/ directory."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                };
                let Some(session_id) = self.shell.active_session_id.clone() else {
                    return;
                };
                let prompt = format!(
                    "Implement the plan at {}. Follow it and complete the work.",
                    card.plan.path
                );
                let bridge = self.bridge.clone();
                let rt = self.rt.clone();
                let mode_session_id = session_id.clone();
                cx.spawn(async move |this, cx| {
                    let result = rt
                        .spawn(async move {
                            bridge.set_session_mode(&mode_session_id, SessionMode::Agent).await
                        })
                        .await;
                    this.update(cx, |view, cx| {
                        match result {
                            Ok(Ok(_)) => {
                                view.apply_session_mode(&session_id, SessionMode::Agent);
                                if view.shell.active_session_id.as_deref() == Some(session_id.as_str())
                                    && !view.active_turn_running()
                                    && view.planning.clarification.is_none()
                                {
                                    view.submit_text(prompt, cx);
                                }
                            }
                            Ok(Err(error)) => {
                                if view.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                                    view.shell.feed.add_system_notice(format!(
                                        "Could not switch to Agent mode before implementing the plan: {error}"
                                    ));
                                    cx.notify();
                                }
                            }
                            Err(error) => {
                                if view.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                                    view.shell.feed.add_system_notice(format!(
                                        "Mode-switch task aborted before implementing the plan: {error}"
                                    ));
                                    cx.notify();
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                cx.notify();
            }
            PlanAction::Refine => {
                if self.active_turn_running() || self.planning.clarification.is_some() {
                    self.shell.feed.add_system_notice(
                        "Finish the current turn or clarification before refining the plan."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                }
                if card.confined_workspace_path(&self.workspace).is_none() {
                    self.shell.feed.add_system_notice(
                        "Plan file is missing or outside the workspace's .hex/plans/ directory."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                }
                self.set_session_mode(SessionMode::Plan, cx);
                self.set_editor_content(format!("Refine the plan at {}: ", card.plan.path), cx);
                self.sync_draft(false, cx);
                self.focus_handle.focus(window);
            }
        }
    }

    pub(super) fn submit_text(&mut self, text: String, cx: &mut Context<Self>) {
        if self.planning.clarification.is_some() {
            self.send_clarification_response(text, None, false, cx);
            return;
        }
        if self.active_turn_running() {
            self.queue_prompt(text, cx);
            return;
        }
        if self.route_slash_command(&text, cx) {
            return;
        }
        if let Some(plan) = self.pending_edit_resend.clone() {
            if self.shell.active_session_id.as_deref() == Some(plan.session_id.as_str()) {
                if self.creating_session {
                    self.shell
                        .feed
                        .add_system_notice("Already creating a session — try again in a moment.");
                    cx.notify();
                    return;
                }
                if !self.bridge.is_connected() {
                    self.shell.feed.add_system_notice(
                        "Not connected to the HEX runtime — cannot fork the chat.",
                    );
                    cx.notify();
                    return;
                }
                self.pending_edit_resend = None;
                let attachments = self.take_composer_input(&plan.session_id, cx);
                self.create_fork(
                    plan.items,
                    plan.turns,
                    Some((text, attachments)),
                    plan.title,
                    cx,
                );
                return;
            }
            self.pending_edit_resend = None;
        }
        if self.show_home {
            self.create_session_for_prompt(text, cx);
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            self.shell
                .feed
                .add_system_notice("No active session yet — waiting for the HEX runtime.");
            cx.notify();
            return;
        };

        let attachments = self.take_composer_input(&session_id, cx);
        self.start_turn(session_id, text, attachments, cx);
    }

    /// Clears the composer once its contents head for a turn or the queue.
    pub(super) fn take_composer_input(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        let attachments = std::mem::take(&mut self.attachments);
        for path in &attachments {
            self.attachment_reveal(cx, path).remove(cx);
        }
        self.outgoing_attachments.clear();
        self.reset_editor(cx);
        if self.drafts.remove(session_id) {
            self.flush_drafts();
        }
        attachments
    }

    /// Holds a prompt while the active turn runs; the next one starts
    /// automatically when the turn finishes. Slash commands keep their
    /// existing no-op treatment mid-turn.
    pub(super) fn queue_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim_start().starts_with('/') {
            self.shell.feed.add_system_notice(
                "Slash commands run at the start of a turn — send it when the current turn finishes.",
            );
            cx.notify();
            return;
        }
        if text.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        // A queued send must never silently fork: cancel any armed
        // edit-and-resend so the queued prompt sends as a normal turn.
        if let Some(plan) = &self.pending_edit_resend {
            if plan.session_id == session_id {
                self.pending_edit_resend = None;
                self.shell.feed.add_system_notice(
                    "Edit-and-resend cancelled — the queued prompt will send as a normal turn.",
                );
            }
        }
        let text_chars = text.chars().count();
        if let Some(queue) = self.queued_prompts.get(&session_id) {
            if queue.at_prompt_cap() {
                self.shell.feed.add_system_notice(format!(
                    "Prompt queue is full ({} prompts); send this one after the turn finishes.",
                    crate::prompt_queue::MAX_QUEUED_PROMPTS
                ));
                cx.notify();
                return;
            }
            if queue.at_char_cap(text_chars) {
                self.shell.feed.add_system_notice(format!(
                    "Queued prompts would exceed the {}-character budget; send this one after the turn finishes.",
                    crate::prompt_queue::MAX_QUEUED_CHARS
                ));
                cx.notify();
                return;
            }
        }
        let attachments = self.take_composer_input(&session_id, cx);
        self.queued_prompts
            .entry(session_id)
            .or_default()
            .push(text, attachments);
        cx.notify();
    }

    /// Runs the next queued prompt after a turn ends or its session becomes
    /// active again. Background sessions keep their queue until selected.
    pub(super) fn drain_prompt_queue(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.shell.active_session_id.as_deref() != Some(session_id) {
            return;
        }
        if self.active_turn_running() || self.planning.clarification.is_some() {
            return;
        }
        let next = self
            .queued_prompts
            .get_mut(session_id)
            .and_then(PromptQueue::take_front);
        let Some(next) = next else {
            self.queued_prompts.remove(session_id);
            return;
        };
        if self
            .queued_prompts
            .get(session_id)
            .is_some_and(PromptQueue::is_empty)
        {
            self.queued_prompts.remove(session_id);
        }
        // A queued send must never silently fork over an armed edit.
        if let Some(plan) = &self.pending_edit_resend {
            if plan.session_id == session_id {
                self.pending_edit_resend = None;
                self.shell.feed.add_system_notice(
                    "Edit-and-resend cancelled — the queued prompt sends as a normal turn.",
                );
            }
        }
        self.trigger_composer_bloom();
        self.start_turn(session_id.to_string(), next.text, next.attachments, cx);
    }

    /// Sends a queued prompt now: stops the running turn, then the promoted
    /// entry starts as soon as the turn unwinds.
    pub(super) fn steer_queued_prompt(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        let Some(queue) = self.queued_prompts.get_mut(&session_id) else {
            return;
        };
        if !queue.promote(id) {
            return;
        }
        if self.active_turn_running() {
            self.cancel_turn(cx);
        } else {
            self.drain_prompt_queue(&session_id, cx);
        }
        cx.notify();
    }

    /// Drops a queued prompt, returning its text to the composer when blank.
    pub(super) fn remove_queued_prompt(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        let removed = self
            .queued_prompts
            .get_mut(&session_id)
            .and_then(|queue| queue.remove(id));
        let Some(entry) = removed else {
            return;
        };
        if self.content.trim().is_empty() && self.attachments.is_empty() {
            self.attachments = entry.attachments;
            self.set_editor_content(entry.text, cx);
            self.sync_draft(false, cx);
        }
        if self
            .queued_prompts
            .get(&session_id)
            .is_some_and(PromptQueue::is_empty)
        {
            self.queued_prompts.remove(&session_id);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Workspace @-mentions
    // ------------------------------------------------------------------

    pub(super) fn mention_query(&self) -> Option<(usize, String)> {
        crate::workspace_files::mention_token(&self.content, self.cursor_offset())
    }

    pub(super) fn mention_entries(&self) -> Vec<MentionEntry> {
        let Some((at, query)) = self.mention_query() else {
            return Vec::new();
        };
        if self.mention_dismissed == Some(at) {
            return Vec::new();
        }
        let trimmed = query.trim();
        let browse_categories = [
            MentionEntry {
                section: "Browse",
                icon: "file",
                logo: None,
                label: "Files".to_string(),
                detail: "Search workspace files".to_string(),
                kind: MentionEntryKind::Scope(MentionScope::Files),
            },
            MentionEntry {
                section: "Browse",
                icon: "folder",
                logo: None,
                label: "Directories".to_string(),
                detail: "Search workspace folders".to_string(),
                kind: MentionEntryKind::Scope(MentionScope::Directories),
            },
            MentionEntry {
                section: "Browse",
                icon: "chat",
                logo: None,
                label: "Conversation".to_string(),
                detail: "Search conversations".to_string(),
                kind: MentionEntryKind::Scope(MentionScope::Conversations),
            },
            MentionEntry {
                section: "Browse",
                icon: "terminal",
                logo: None,
                label: "Terminal".to_string(),
                detail: "Reference terminal context".to_string(),
                kind: MentionEntryKind::TerminalContext,
            },
        ];

        let mut entries = Vec::new();
        match self.mention_scope {
            Some(MentionScope::Files) => {
                for relative in crate::workspace_files::rank(&self.mention_files, trimmed, 12) {
                    let (parent, name) = match relative.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), relative.clone()),
                    };
                    entries.push(MentionEntry {
                        section: "Files",
                        icon: "file",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::File(relative),
                    });
                }
            }
            Some(MentionScope::Directories) => {
                for relative in crate::workspace_files::rank(&self.mention_folders, trimmed, 12) {
                    let clean = relative.trim_end_matches('/');
                    let (parent, name) = match clean.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), clean.to_string()),
                    };
                    entries.push(MentionEntry {
                        section: "Directories",
                        icon: "folder",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::Directory(relative),
                    });
                }
            }
            Some(MentionScope::Conversations) => {
                let mut matched: Vec<_> = self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .filter(|s| !s.is_archived)
                    .filter(|s| self.shell.sidebar.session_list.harness_allows(s))
                    .filter_map(|s| {
                        crate::workspace_files::fuzzy_score(&s.title, trimmed)
                            .map(|score| (score, s))
                    })
                    .collect();
                matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                for (_, session) in matched.into_iter().take(10) {
                    let detail = session
                        .project_name()
                        .map(str::to_string)
                        .unwrap_or_default();
                    entries.push(MentionEntry {
                        section: "Conversations",
                        icon: "chat",
                        logo: None,
                        label: session.title.clone(),
                        detail,
                        kind: MentionEntryKind::Conversation {
                            id: session.id.clone(),
                            title: session.title.clone(),
                        },
                    });
                }
            }
            None if trimmed.is_empty() => {
                entries.extend(browse_categories);
                let mut seen_plugins = std::collections::HashSet::new();
                for ext in &self.extensions_page.extensions {
                    if seen_plugins.insert(ext.name.to_lowercase()) {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((ext.id.clone(), ext.category.clone())),
                            label: ext.name.clone(),
                            detail: ext.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: ext.name.clone(),
                            },
                        });
                    }
                }
                for skill in &self.extensions_page.runtime_skills {
                    if seen_plugins.insert(skill.name.to_lowercase()) {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((skill.name.clone(), "skill".to_string())),
                            label: skill.name.clone(),
                            detail: skill.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: skill.name.clone(),
                            },
                        });
                    }
                }
                if seen_plugins.is_empty() {
                    entries.push(MentionEntry {
                        section: "Plugins",
                        icon: "extensions",
                        logo: None,
                        label: "Browse Extensions & Skills".to_string(),
                        detail: "Install or enable plugins in Extensions".to_string(),
                        kind: MentionEntryKind::OpenExtensions,
                    });
                }
            }
            None => {
                for entry in browse_categories {
                    if crate::workspace_files::fuzzy_score(&entry.label, trimmed).is_some() {
                        entries.push(entry);
                    }
                }
                for relative in crate::workspace_files::rank(&self.mention_files, trimmed, 5) {
                    let (parent, name) = match relative.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), relative.clone()),
                    };
                    entries.push(MentionEntry {
                        section: "Files",
                        icon: "file",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::File(relative),
                    });
                }
                for relative in crate::workspace_files::rank(&self.mention_folders, trimmed, 3) {
                    let clean = relative.trim_end_matches('/');
                    let (parent, name) = match clean.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), clean.to_string()),
                    };
                    entries.push(MentionEntry {
                        section: "Directories",
                        icon: "folder",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::Directory(relative),
                    });
                }
                let mut convos: Vec<_> = self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .filter(|s| !s.is_archived)
                    .filter(|s| self.shell.sidebar.session_list.harness_allows(s))
                    .filter_map(|s| {
                        crate::workspace_files::fuzzy_score(&s.title, trimmed)
                            .map(|score| (score, s))
                    })
                    .collect();
                convos.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                for (_, session) in convos.into_iter().take(3) {
                    entries.push(MentionEntry {
                        section: "Conversations",
                        icon: "chat",
                        logo: None,
                        label: session.title.clone(),
                        detail: session
                            .project_name()
                            .map(str::to_string)
                            .unwrap_or_default(),
                        kind: MentionEntryKind::Conversation {
                            id: session.id.clone(),
                            title: session.title.clone(),
                        },
                    });
                }
                for ext in &self.extensions_page.extensions {
                    if crate::workspace_files::fuzzy_score(&ext.name, trimmed).is_some() {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((ext.id.clone(), ext.category.clone())),
                            label: ext.name.clone(),
                            detail: ext.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: ext.name.clone(),
                            },
                        });
                    }
                }
                for skill in &self.extensions_page.runtime_skills {
                    if crate::workspace_files::fuzzy_score(&skill.name, trimmed).is_some() {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((skill.name.clone(), "skill".to_string())),
                            label: skill.name.clone(),
                            detail: skill.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: skill.name.clone(),
                            },
                        });
                    }
                }
            }
        }
        entries
    }

    pub(super) fn mention_popover_open(&self) -> bool {
        self.mention_query().is_some()
            && (self.mention_scope.is_some() || !self.mention_entries().is_empty())
    }

    /// Indexes the workspace on first use, re-indexes after a workspace
    /// switch, and rescans in the background once the index goes stale so
    /// files created mid-session appear in `@`-mentions.
    pub(super) fn ensure_mention_files(&mut self, cx: &mut Context<Self>) {
        if self.mention_scan_started {
            return;
        }
        let same_workspace =
            self.mention_scan_workspace.as_deref() == Some(self.workspace.as_path());
        if same_workspace
            && self
                .mention_scanned_at
                .is_some_and(|scanned| scanned.elapsed() < MENTION_RESCAN_TTL)
        {
            return;
        }
        self.mention_scan_started = true;
        self.mention_scan_workspace = Some(self.workspace.clone());
        if !same_workspace {
            self.mention_files.clear();
            self.mention_folders.clear();
            self.mention_selected = 0;
            self.mention_scanned_at = None;
        }
        let workspace = self.workspace.clone();
        let scanned = workspace.clone();
        cx.spawn(async move |this, cx| {
            let (files, folders) = cx
                .background_executor()
                .spawn(async move {
                    let files = crate::workspace_files::scan(&workspace);
                    let folders = crate::workspace_files::folders_from_files(&files);
                    (files, folders)
                })
                .await;
            this.update(cx, |view, cx| {
                view.mention_scan_started = false;
                // A workspace switch may have started a different scan; only
                // the scan for the current workspace may update the index.
                if view.mention_scan_workspace.as_deref() == Some(scanned.as_path()) {
                    view.mention_files = files;
                    view.mention_folders = folders;
                    view.mention_scanned_at = Some(Instant::now());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn move_mention_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.mention_entries().len();
        if count == 0 {
            return;
        }
        self.mention_selected =
            (self.mention_selected as isize + delta).rem_euclid(count as isize) as usize;
        if let Some(&child) = self.mention_child_indices.get(self.mention_selected) {
            self.mention_scroll.scroll_to_item(child);
        }
        cx.notify();
    }

    /// Replaces the active `@token` with the highlighted entry (or drills into a category).
    pub(super) fn accept_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let entries = self.mention_entries();
        let Some(entry) = entries
            .get(self.mention_selected.min(entries.len().saturating_sub(1)))
            .cloned()
        else {
            return false;
        };
        self.accept_mention_entry(entry, window, cx)
    }

    pub(super) fn accept_mention_entry(
        &mut self,
        entry: MentionEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((start, _)) = self.mention_query() else {
            return false;
        };
        let cursor = self.cursor_offset();
        let replace_token = |this: &mut Self, insert: &str| {
            let mut content = String::with_capacity(this.content.len() + insert.len());
            content.push_str(&this.content[..start]);
            content.push_str(insert);
            content.push_str(&this.content[cursor..]);
            this.content = content;
            let position = start + insert.len();
            this.selected_range = position..position;
            this.selection_reversed = false;
            this.marked_range = None;
            this.mention_selected = 0;
            this.mention_dismissed = None;
            this.composer_undo_break = true;
        };
        match entry.kind {
            MentionEntryKind::Scope(scope) => {
                replace_token(self, "@");
                self.mention_scope = Some(scope);
                cx.notify();
                return true;
            }
            MentionEntryKind::File(relative) => {
                replace_token(self, &format!("@{relative} "));
                self.mention_scope = None;
                let path = self.workspace.join(&relative).to_string_lossy().to_string();
                self.stage_attachment(path, window, cx);
            }
            MentionEntryKind::Directory(relative) => {
                replace_token(self, &format!("@{relative} "));
                self.mention_scope = None;
            }
            MentionEntryKind::Conversation { title, .. } => {
                let token = if title.contains(char::is_whitespace) {
                    format!("@\"{title}\" ")
                } else {
                    format!("@{title} ")
                };
                replace_token(self, &token);
                self.mention_scope = None;
            }
            MentionEntryKind::TerminalContext => {
                replace_token(self, "@terminal ");
                self.mention_scope = None;
            }
            MentionEntryKind::Extension { name } => {
                replace_token(self, &format!("@{name} "));
                self.mention_scope = None;
            }
            MentionEntryKind::OpenExtensions => {
                replace_token(self, "");
                self.mention_scope = None;
                self.open_extensions(cx);
            }
        }
        self.sync_draft(true, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_mention_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control || keystroke.modifiers.alt {
            return false;
        }
        match keystroke.key.as_str() {
            "escape" => {
                self.mention_dismissed = self.mention_query().map(|(at, _)| at);
                self.mention_scope = None;
                cx.notify();
                true
            }
            "backspace"
                if self.mention_scope.is_some()
                    && self
                        .mention_query()
                        .is_some_and(|(_, query)| query.is_empty()) =>
            {
                self.mention_scope = None;
                self.mention_selected = 0;
                cx.notify();
                true
            }
            "up" | "arrowup" => {
                self.move_mention_selection(-1, cx);
                true
            }
            "down" | "arrowdown" => {
                self.move_mention_selection(1, cx);
                true
            }
            "enter" | "tab" => self.accept_mention(window, cx),
            _ => false,
        }
    }

    pub(super) fn start_turn(
        &mut self,
        session_id: String,
        text: String,
        attachments: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.shell
            .feed
            .add_user_message_with_attachments(text.clone(), attachments.clone());
        // Create the turn's assistant message up front so streamed deltas, tool
        // cards, and the authoritative response all reconcile into one message
        // regardless of which path wins the race.
        let assistant_id = self.shell.feed.start_assistant_streaming();
        self.turn_assistants
            .insert(session_id.clone(), assistant_id);

        if self
            .shell
            .sidebar
            .session_list
            .selected_session()
            .map(|session| matches!(session.title.as_str(), "New Chat" | "Untitled chat"))
            .unwrap_or(false)
        {
            let title = session_title_from_prompt(&text);
            self.apply_session_rename(&session_id, &title, cx);
        }
        if let Some(session) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter_mut()
            .find(|session| session.id == session_id)
        {
            session.message_count += 1;
            session.updated_at = Some(chrono::Utc::now());
        }

        self.mark_turn_running(session_id.clone());
        self.turn_started.insert(session_id.clone(), Instant::now());
        {
            let preview: String = text.chars().take(240).collect();
            let mut store = crate::turn_recovery::TurnRecoveryStore::load();
            let _ = store.mark_started(crate::turn_recovery::InFlightTurnSnapshot {
                session_id: session_id.clone(),
                turn_id: None,
                prompt_preview: preview,
                model_id: self.current_model.clone(),
                started_at_ms: crate::turn_recovery::now_ms(),
                last_status: "running".to_string(),
            });
        }
        self.ensure_sidebar_process_poll(cx);
        self.sync_transport_state();
        cx.notify();

        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let workspace = self.workspace.clone();
        // A forked session carries the source transcript as a prompt prefix on
        // its first turn only; the bubble keeps the operator's own text.
        let prompt_text = match self.fork_context.remove(&session_id) {
            Some(seed) => format!("{seed}\n\n{text}"),
            None => text.clone(),
        };
        // A session owned by a non-HEX harness runs its turn on that adapter.
        if !self.harness.is_hex_session(&session_id) {
            let adapter = self.harness.adapter_for_session(&session_id);
            let session =
                hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
            let request = hex_harness::PromptRequest {
                text: prompt_text,
                attachments,
            };
            let rt = self.rt.clone();
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move { adapter.prompt(&session, request).await })
                    .await;
                this.update(cx, |view, cx| {
                    let result = match res {
                        Ok(Ok(())) => Ok(Ok(SessionPromptResponse {
                            session_id: session_id.clone(),
                            status: "completed".to_string(),
                            content: Vec::new(),
                            task_id: None,
                            response_chars: None,
                            turn_index: None,
                        })),
                        Ok(Err(err)) => Ok(Err(AcpError::InvalidResponse(err.detail()))),
                        Err(err) => Err(err),
                    };
                    view.finish_turn(&session_id, result, cx)
                })
                .ok();
            })
            .detach();
            return;
        }
        let params = self.prompt_params(&session_id, &prompt_text, attachments);
        cx.spawn(async move |this, cx| {
            // The snapshot must land before the prompt reaches the agent, or
            // the agent's first file writes race it and rollback is incomplete.
            Self::capture_turn_checkpoint(&session_id, &workspace, rt.clone()).await;
            let result = rt
                .spawn(async move { bridge.send_prompt_params(params).await })
                .await;
            this.update(cx, |view, cx| view.finish_turn(&session_id, result, cx))
                .ok();
        })
        .detach();
    }

    /// Record a running turn locally and in the bridge-wide registry so quit
    /// guards in other windows see it.
    pub(super) fn mark_turn_running(&mut self, session_id: impl Into<String>) {
        let session_id = session_id.into();
        self.bridge.mark_turn_active(&session_id);
        self.running_turns.insert(session_id);
    }

    /// Clear a running-turn marker locally and in the bridge-wide registry,
    /// returning whether this window still had it set.
    pub(super) fn mark_turn_finished(&mut self, session_id: &str) -> bool {
        self.bridge.mark_turn_finished(session_id);
        self.running_turns.remove(session_id)
    }

    pub(super) fn finish_turn(
        &mut self,
        session_id: &str,
        result: Result<Result<SessionPromptResponse, AcpError>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        self.mark_turn_finished(session_id);
        {
            let mut store = crate::turn_recovery::TurnRecoveryStore::load();
            let _ = store.clear_session(session_id);
        }
        self.close_clarification(
            session_id,
            "Turn ended before the clarification was answered.".to_string(),
        );
        self.notify_turn_finished(session_id);
        if let Some(duration_ms) = self
            .turn_started
            .remove(session_id)
            .map(|started| started.elapsed().as_millis() as u64)
        {
            let succeeded = matches!(&result, Ok(Ok(resp)) if resp.is_completed());
            let event = Self::telemetry_event(
                "client_health",
                std::collections::BTreeMap::from([
                    ("duration_ms".to_string(), serde_json::json!(duration_ms)),
                    ("count".to_string(), serde_json::json!(1)),
                    ("success".to_string(), serde_json::json!(succeeded)),
                ]),
            );
            self.record_telemetry(event, cx);
        }
        let is_active = self.shell.active_session_id.as_deref() == Some(session_id);
        if !is_active && self.session_is_tab_open(session_id) {
            self.unread_tabs.insert(session_id.to_string());
        }
        let feed: &mut MessageFeed = if is_active {
            &mut self.shell.feed
        } else {
            match Self::cached_session_mut_parts(
                &mut self.tab_sessions,
                &mut self.sessions,
                session_id,
            ) {
                Some(state) => &mut state.feed,
                None => {
                    self.sync_transport_state();
                    self.drain_prompt_queue(session_id, cx);
                    cx.notify();
                    return;
                }
            }
        };

        feed.finish_streaming();
        let turn_assistant = self.turn_assistants.get(session_id).cloned();
        match result {
            Ok(Ok(resp)) => {
                if resp.is_completed() {
                    let text = resp.text_content();
                    apply_authoritative_final(
                        feed,
                        turn_assistant.as_deref(),
                        &text,
                        &self.current_model,
                    );
                    if resp.turn_index.is_some() && resp.response_chars.is_some() {
                        let bridge = self.bridge.clone();
                        let rt = self.rt.clone();
                        let sid = session_id.to_string();
                        let assistant_id = turn_assistant.clone();
                        cx.spawn(async move |this, cx| {
                            let sid2 = sid.clone();
                            let res = rt
                                .spawn(
                                    async move { bridge.fetch_canonical_final(&sid2, &resp).await },
                                )
                                .await;
                            this.update(cx, |view, cx| {
                                view.reconcile_canonical_final(
                                    &sid,
                                    assistant_id.as_deref(),
                                    res,
                                    cx,
                                );
                            })
                            .ok();
                        })
                        .detach();
                    }
                } else if resp.status.eq_ignore_ascii_case("cancelled") {
                    feed.add_system_notice("Turn cancelled.");
                } else {
                    let detail = resp.text_content();
                    if detail.trim().is_empty() {
                        feed.add_system_notice(format!(
                            "Turn ended with status \"{}\".",
                            resp.status
                        ));
                    } else {
                        feed.add_system_notice(detail);
                    }
                }
            }
            Ok(Err(err)) => {
                feed.add_system_notice(format!("Prompt failed: {err}"));
            }
            Err(err) => {
                feed.add_system_notice(format!("Prompt task aborted: {err}"));
            }
        }
        // Drop the placeholder when the turn produced no content at all.
        if let Some(id) = turn_assistant.as_deref() {
            if let Some(pos) = feed.messages.iter().position(|m| {
                matches!(m.as_ref(), MessageItem::Assistant(a) if a.id == id && a.content.is_empty() && a.tool_calls.is_empty())
            }) {
                feed.remove_message_at(pos);
            }
        }
        self.sync_transport_state();
        self.drain_prompt_queue(session_id, cx);
        cx.notify();
    }

    /// Replace the turn's preview with the authoritative paged final (B31).
    pub(super) fn reconcile_canonical_final(
        &mut self,
        session_id: &str,
        assistant_id: Option<&str>,
        res: Result<Result<String, AcpError>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        let text = match res {
            Ok(Ok(text)) => text,
            Ok(Err(err)) => {
                self.shell.feed.add_system_notice(format!(
                    "Could not fetch the full final answer: {err}. The preview may be incomplete."
                ));
                cx.notify();
                return;
            }
            Err(err) => {
                self.shell.feed.add_system_notice(format!(
                    "Final-answer task aborted: {err}. The preview may be incomplete."
                ));
                cx.notify();
                return;
            }
        };
        if text.is_empty() {
            return;
        }
        let is_active = self.shell.active_session_id.as_deref() == Some(session_id);
        let feed: &mut MessageFeed = if is_active {
            &mut self.shell.feed
        } else {
            match Self::cached_session_mut_parts(
                &mut self.tab_sessions,
                &mut self.sessions,
                session_id,
            ) {
                Some(state) => &mut state.feed,
                None => {
                    cx.notify();
                    return;
                }
            }
        };
        apply_authoritative_final(feed, assistant_id, &text, &self.current_model);
        cx.notify();
    }

    /// Create the first session of a chat on a non-HEX harness.
    pub(super) fn create_harness_session_for_prompt(
        &mut self,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if self.creating_session {
            return;
        }
        self.pending_home_prompt = Some(text);
        self.creating_session = true;
        self.home_connection_error = None;
        let generation = self.begin_session_navigation();
        let adapter = self.harness.active_adapter();
        let instance_id = adapter.instance().id.clone();
        let instance_name = adapter.instance().name.clone();
        let can_resume = adapter.capabilities().session_resume;
        let fallback_adapter = HarnessRegistry::fallback_for_primary(instance_id.as_str())
            .and_then(|fb| {
                self.harness
                    .adapter_for_instance(&hex_harness::HarnessInstanceId::new(fb))
            });
        let workspace = self.workspace.clone();
        let defaults = self
            .preferences
            .harness_defaults
            .get(instance_id.as_str())
            .or_else(|| {
                HarnessRegistry::primary_for_fallback(instance_id.as_str())
                    .and_then(|primary| self.preferences.harness_defaults.get(primary))
            })
            .cloned()
            .unwrap_or_default();
        let is_hex = adapter.kind() == hex_harness::HarnessKind::Hex;
        let model = if is_hex {
            self.model_id.clone()
        } else {
            defaults.model.clone()
        };
        let mode = if is_hex { None } else { defaults.mode.clone() };
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            async fn connect_and_new_session(
                adapter: &dyn hex_harness::HarnessAdapter,
                workspace: &std::path::Path,
                cwd: &str,
                model: Option<String>,
                mode: Option<String>,
            ) -> Result<hex_harness::SessionRef, hex_harness::HarnessError> {
                if !adapter.is_connected() {
                    adapter.connect(workspace).await?;
                }
                adapter
                    .new_session(hex_harness::NewSession {
                        workspace: (!cwd.is_empty()).then(|| cwd.to_string()),
                        model,
                        mode,
                        title: None,
                    })
                    .await
            }

            let cwd = workspace.to_string_lossy().to_string();
            let res = rt
                .spawn(async move {
                    let primary_res = connect_and_new_session(
                        adapter.as_ref(),
                        &workspace,
                        &cwd,
                        model.clone(),
                        mode.clone(),
                    )
                    .await;
                    match (primary_res, fallback_adapter) {
                        (Ok(session), _) => Ok((
                            session,
                            instance_id,
                            instance_name,
                            can_resume,
                            None::<String>,
                            cwd,
                        )),
                        (Err(primary_err), Some(fallback)) => {
                            let fb_id = fallback.instance().id.clone();
                            let fb_name = fallback.instance().name.clone();
                            let fb_resume = fallback.capabilities().session_resume;
                            let fb_session = connect_and_new_session(
                                fallback.as_ref(),
                                &workspace,
                                &cwd,
                                model,
                                mode,
                            )
                            .await?;
                            Ok((
                                fb_session,
                                fb_id,
                                fb_name,
                                fb_resume,
                                Some(primary_err.detail()),
                                cwd,
                            ))
                        }
                        (Err(err), None) => Err(err),
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                view.creating_session = false;
                if view.session_load_generation != generation {
                    view.pending_home_prompt = None;
                    return;
                }
                match res {
                    Ok(Ok((
                        session,
                        used_id,
                        used_name,
                        used_resume,
                        fallback_reason,
                        cwd,
                    ))) => {
                        let native = session.native_session_id.clone();
                        view.harness
                            .record_session_on(&used_id, &native, &native, used_resume);
                        if fallback_reason.is_some() {
                            view.harness.set_active(&used_id);
                            if let Some(BrowserTab::NewTab { harness_id, .. }) =
                                view.tabs.get_mut(view.active_tab_index)
                            {
                                *harness_id = used_id.as_str().to_string();
                            }
                            view.sync_sidebar_agent_pill();
                            view.apply_harness_gating(cx);
                        }
                        let resp = SessionNewResponse {
                            session_id: native,
                            cwd,
                            model: String::new(),
                            mode: None,
                            provider: Some(used_name),
                            tools_count: None,
                            skills_count: None,
                            cow_backend: None,
                            splash_text: None,
                        };
                        view.adopt_session(resp, true, cx);
                        if let Some(reason) = fallback_reason {
                            view.shell.feed.add_system_notice(format!(
                                "Claude Code (native) failed ({reason}); switched to Claude Code (ACP) fallback."
                            ));
                            cx.notify();
                        }
                    }
                    Ok(Err(err)) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error =
                            Some(format!("Could not start the agent: {}", err.detail()));
                        cx.notify();
                    }
                    Err(err) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error =
                            Some(format!("Session task aborted: {err}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Switch the backend new sessions are created on and persist the choice.
    pub(super) fn set_active_harness(&mut self, instance_id: &str, cx: &mut Context<Self>) {
        let id = hex_harness::HarnessInstanceId::new(instance_id);
        let Some(name) = self
            .harness
            .adapter_for_instance(&id)
            .map(|adapter| adapter.instance().name.clone())
        else {
            self.shell
                .feed
                .add_system_notice(format!("No installed agent matches `{instance_id}`."));
            cx.notify();
            return;
        };
        let from_id = self.harness.active_id().as_str().to_string();
        let from_name = self.harness.active_instance_name();
        let from_theme = self
            .harness_transition
            .as_ref()
            .map(|tr| tr.active_theme.clone())
            .unwrap_or_else(|| HermesTheme::get(cx).clone());
        self.harness.set_active(&id);
        self.preferences.harness_instance = instance_id.to_string();
        if let Some(BrowserTab::NewTab { harness_id, .. }) =
            self.tabs.get_mut(self.active_tab_index)
        {
            *harness_id = instance_id.to_string();
        }
        self.sync_sidebar_agent_pill();
        if let Err(err) = self.save_desktop_preferences() {
            self.shell
                .feed
                .add_system_notice(format!("Could not save the agent choice: {err}"));
        }
        self.shell
            .feed
            .add_system_notice(format!("New sessions will use {name}."));
        cx.set_global(self.configured_extension_theme());
        self.begin_harness_transition(from_id, from_name, from_theme);
        if self.harness.is_hex_active() {
            self.shell
                .composer
                .model_pill
                .set_reasoning_effort(self.reasoning_effort.clone());
            self.shell.composer.model_pill.set_loading();
            self.shell.sidebar.provider_status.provider_name = name;
            self.shell.sidebar.provider_status.model_name.clear();
        } else {
            self.sync_composer_harness_model_state(cx);
        }
        self.apply_harness_gating(cx);
        self.start_backend(cx);
        cx.notify();
    }

    pub(super) fn build_agent_picker_rows(&self) -> Vec<AgentPickerRow> {
        let active_id = self.harness.active_instance_id();
        let discovery = self.harness.visible_candidates();
        let mut rows: Vec<AgentPickerRow> = self
            .harness
            .picker_rows()
            .into_iter()
            .map(|(inst, caps)| {
                let id_str = inst.id.as_str().to_string();
                let install_hint = discovery
                    .iter()
                    .find(|candidate| candidate.id == id_str)
                    .map(|candidate| candidate.install_hint.clone())
                    .unwrap_or_default();
                AgentPickerRow {
                    id: id_str,
                    name: inst.name,
                    kind_label: inst.kind.display_name().to_string(),
                    available: true,
                    active: inst.id == active_id,
                    install_hint,
                    capabilities: Some(caps),
                }
            })
            .collect();
        // Put built-in HEX Agent at the top, followed by installed adapters.
        if let Some(hex_pos) = rows.iter().position(|row| row.id == "hex") {
            rows.swap(0, hex_pos);
        }
        let active_str = active_id.as_str();
        for candidate in discovery {
            if !rows.iter().any(|row| row.id == candidate.id) {
                rows.push(AgentPickerRow::from_candidate(&candidate, active_str, None));
            }
        }
        rows
    }

    pub(super) fn open_agent_picker(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::AgentPicker(_)) {
            self.shell.dismiss_modal();
            cx.notify();
            return;
        }
        // Warm Claude's and Qoder's auth status while the operator browses
        // agents so the switch that follows does not pay for a cold CLI probe.
        self.probe_claude_auth(cx);
        self.probe_qoder_auth(cx);
        let modal = AgentPickerModal::new(self.build_agent_picker_rows());
        self.shell.open_agent_picker(modal);
        cx.notify();
    }

    pub(super) fn execute_agent_picker_interaction(
        &mut self,
        interaction: AgentPickerInteraction,
        cx: &mut Context<Self>,
    ) {
        match interaction {
            AgentPickerInteraction::Select(id) => {
                let target_id = if self.harness.contains(&id) {
                    Some(id.clone())
                } else {
                    HarnessRegistry::fallback_for_primary(&id)
                        .filter(|fb| self.harness.contains(fb))
                        .map(str::to_string)
                };
                if let Some(resolved_id) = target_id {
                    self.shell.dismiss_modal();
                    self.set_active_harness(&resolved_id, cx);
                } else {
                    let info = self
                        .harness
                        .discovery()
                        .iter()
                        .find(|candidate| candidate.id == id)
                        .map(|candidate| (candidate.name.clone(), candidate.install_hint.clone()))
                        .or_else(|| {
                            if let ActiveModal::AgentPicker(modal) = &self.shell.active_modal {
                                modal
                                    .rows
                                    .iter()
                                    .find(|row| row.id == id)
                                    .map(|row| (row.name.clone(), row.install_hint.clone()))
                            } else {
                                None
                            }
                        });
                    if let ActiveModal::AgentPicker(modal) = &mut self.shell.active_modal {
                        if let Some(pos) = modal.rows.iter().position(|row| row.id == id) {
                            modal.selected_index = pos;
                        }
                        modal.status_banner = None;
                        modal.install_banner = info;
                    }
                    cx.notify();
                }
            }
            AgentPickerInteraction::Rescan => {
                let installed = self.harness.refresh_discovery();
                let rows = self.build_agent_picker_rows();
                if let ActiveModal::AgentPicker(modal) = &mut self.shell.active_modal {
                    let selected_id = modal.selected_id().map(str::to_string);
                    modal.rows = rows;
                    modal.selected_index = selected_id
                        .and_then(|id| modal.rows.iter().position(|row| row.id == id))
                        .or_else(|| modal.rows.iter().position(|row| row.active))
                        .unwrap_or(0);
                    modal.install_banner = None;
                    modal.status_banner =
                        Some(format!("Rescanned agent backends: {installed} installed."));
                }
                cx.notify();
            }
            AgentPickerInteraction::OpenSettings => {
                self.shell.dismiss_modal();
                self.open_settings_modal(cx);
                if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                    modal.select_group(crate::ui::modals::SettingsNavGroup::Agent);
                    modal.select_section(crate::ui::modals::SettingsSection::Agents);
                }
                self.populate_agent_settings_rows();
                cx.notify();
            }
            AgentPickerInteraction::CopyInstallHint(hint) => {
                cx.write_to_clipboard(ClipboardItem::new_string(hint.clone()));
                if let ActiveModal::AgentPicker(modal) = &mut self.shell.active_modal {
                    modal.status_banner = Some(format!("Copied command: {hint}"));
                }
                cx.notify();
            }
            AgentPickerInteraction::Dismiss => {
                self.shell.dismiss_modal();
                cx.notify();
            }
        }
    }

    /// Hide HEX-only destinations for harnesses that cannot serve them. Views
    /// gate on capabilities, never on the harness name.
    pub(super) fn apply_harness_gating(&mut self, cx: &mut Context<Self>) {
        let caps = self.harness.active_capabilities();
        if !caps.hex_workspaces() {
            self.show_teams = false;
            self.show_extensions = false;
            self.show_tasks = false;
            if matches!(
                self.shell.active_modal,
                ActiveModal::Extensions(_) | ActiveModal::Account(_)
            ) {
                self.shell.dismiss_modal();
            }
        }
        if !caps.modes {
            self.session_mode = SessionMode::Agent;
            self.last_project_mode = SessionMode::Agent;
        } else if !self.harness.is_hex_active() && self.session_mode == SessionMode::Chat {
            self.session_mode = if self.last_project_mode == SessionMode::Chat {
                SessionMode::Agent
            } else {
                self.last_project_mode
            };
        }
        if !caps.model_listing {
            self.model_catalog.clear();
        }
        cx.notify();
    }

    /// Offer every installed harness in the command palette. Selecting one
    /// switches the backend new sessions are created on.
    pub(super) fn inject_harness_palette_items(&mut self) {
        let active = self.harness.active_instance_id();
        let rows: Vec<(String, String, String)> = self
            .harness
            .picker_rows()
            .into_iter()
            .map(|(instance, caps)| {
                let mut surfaces = vec!["streaming".to_string()];
                if caps.approvals {
                    surfaces.push("approvals".to_string());
                }
                if caps.session_resume {
                    surfaces.push("resume".to_string());
                }
                if caps.teams {
                    surfaces.push("teams".to_string());
                }
                if caps.vault {
                    surfaces.push("vault".to_string());
                }
                (
                    instance.id.as_str().to_string(),
                    instance.name,
                    format!(
                        "{} · {}",
                        instance.kind.display_name(),
                        surfaces.join(" · ")
                    ),
                )
            })
            .collect();
        let allow_chat_mode = self.active_supports_chat_mode();
        if let ActiveModal::Palette(palette) = &mut self.shell.active_modal {
            if !allow_chat_mode {
                palette.items.retain(|item| {
                    !matches!(item.action, PaletteAction::SwitchMode(SessionMode::Chat))
                });
            }
            for (id, name, subtitle) in rows {
                let title = if active.as_str() == id {
                    format!("{name} (active)")
                } else {
                    name
                };
                palette.items.push(
                    crate::ui::PaletteItem::new(
                        format!("harness_{id}"),
                        title,
                        crate::ui::modals::palette::PaletteCategory::Actions,
                        "settings",
                        PaletteAction::Custom(format!("harness:{id}")),
                    )
                    .with_subtitle(subtitle),
                );
            }
        }
    }

    /// Fires a best-effort cancel RPC for `session_id` without waiting for UI
    /// updates, used when confirming close/quit while turns are in flight.
    pub(super) fn cancel_session_background(&self, session_id: String) {
        if !self.harness.is_hex_session(&session_id) {
            let adapter = self.harness.adapter_for_session(&session_id);
            let session = hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id);
            self.rt.spawn(async move {
                let _ = adapter.cancel(&session).await;
            });
            return;
        }
        let bridge = self.bridge.clone();
        self.rt.spawn(async move {
            let _ = bridge.cancel_session(&session_id).await;
        });
    }

    pub(super) fn cancel_turn(&mut self, cx: &mut Context<Self>) {
        if !self.active_turn_running() {
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        if !self.harness.is_hex_session(&session_id) {
            let adapter = self.harness.adapter_for_session(&session_id);
            let session =
                hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
            let rt = self.rt.clone();
            let cancel_session_id = session_id.clone();
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move { adapter.cancel(&session).await })
                    .await;
                this.update(cx, |view, cx| {
                    if matches!(res, Ok(Ok(()))) {
                        view.close_clarification(&cancel_session_id, "Turn cancelled.".to_string());
                    } else {
                        view.shell.feed.add_system_notice(
                            "Cancel request failed — the agent did not acknowledge it.",
                        );
                    }
                    view.sync_transport_state();
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let cancel_session_id = session_id.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.cancel_session(&cancel_session_id).await })
                .await;
            this.update(cx, |view, cx| {
                if matches!(res, Ok(Ok(()))) {
                    view.close_clarification(&session_id, "Turn cancelled.".to_string());
                } else {
                    view.shell.feed.add_system_notice(
                        "Cancel request failed — the runtime did not acknowledge it.",
                    );
                }
                view.sync_transport_state();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn regenerate(&mut self, assistant_id: &str, cx: &mut Context<Self>) {
        let messages = &self.shell.feed.messages;
        let Some(pos) = messages
            .iter()
            .position(|m| matches!(m.as_ref(), MessageItem::Assistant(a) if a.id == assistant_id))
        else {
            return;
        };
        let prompt = messages[..pos].iter().rev().find_map(|m| match m.as_ref() {
            MessageItem::User(u) => Some(u.content.clone()),
            _ => None,
        });
        match prompt {
            Some(text) => self.submit_text(text, cx),
            None => {
                self.shell
                    .feed
                    .add_system_notice("Nothing to regenerate — no preceding prompt.");
                cx.notify();
            }
        }
    }

    pub(super) fn last_assistant_content(&self) -> Option<String> {
        self.shell.feed.iter_items().rev().find_map(|m| match m {
            MessageItem::Assistant(a) if !a.content.is_empty() => Some(a.content.clone()),
            _ => None,
        })
    }

    /// Current composer draft text.
    pub fn composer_text(&self) -> &str {
        &self.content
    }

    /// Whether the composer editor currently owns keyboard focus.
    pub fn is_composer_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Whether the modal overlay currently owns keyboard focus.
    pub fn is_modal_focused(&self, window: &Window) -> bool {
        self.modal_focus_handle.is_focused(window)
    }

    /// Logical scroll offset of the active message feed list.
    pub fn feed_scroll_top(&self) -> (usize, Pixels) {
        let top = self.feed_list.logical_scroll_top();
        (top.item_ix, top.offset_in_item)
    }
}
