use super::*;

impl ChatView {
    // ------------------------------------------------------------------
    // Action handlers
    // ------------------------------------------------------------------

    fn active_work_counts_for_window(&self) -> (usize, usize) {
        (self.running_turns.len(), self.pending_approval_count())
    }

    /// Work counts across every window sharing this bridge. Quit is
    /// process-wide, so the guard must not depend on which window has focus.
    pub(super) fn active_work_counts_for_app(&self) -> (usize, usize) {
        let mut sessions: HashSet<&str> = self.running_turns.iter().map(String::as_str).collect();
        let shared = self.bridge.active_turn_ids();
        sessions.extend(shared.iter().map(String::as_str));
        (sessions.len(), self.pending_approval_count())
    }

    pub(super) fn pending_approvals_for_session(&self, session_id: &str) -> usize {
        let active = matches!(
            &self.shell.active_modal,
            ActiveModal::Approval(modal) if modal.session_id.as_deref() == Some(session_id)
        ) as usize;
        let queued = self
            .shell
            .modal_queue
            .iter()
            .filter(|modal| {
                matches!(
                    modal,
                    ActiveModal::Approval(approval)
                        if approval.session_id.as_deref() == Some(session_id)
                )
            })
            .count();
        active + queued
    }

    pub(super) fn execute_close_confirm(
        &mut self,
        target: CloseConfirmTarget,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.shell.dismiss_modal();
        match target {
            CloseConfirmTarget::CloseTab(index) => {
                if let Some(BrowserTab::Session { session_id }) = self.tabs.get(index).cloned() {
                    if self.running_turns.remove(&session_id) {
                        self.cancel_session_background(session_id.clone());
                    }
                    self.shell.dismiss_approvals_for_session(&session_id);
                }
                self.close_tab(index, cx);
            }
            CloseConfirmTarget::CloseWindow => {
                let running: Vec<String> = self.running_turns.drain().collect();
                for session_id in &running {
                    self.bridge.mark_turn_finished(session_id);
                }
                for session_id in running {
                    self.cancel_session_background(session_id);
                }
                self.fold_queues_into_drafts();
                self.flush_drafts();
                let _ = self.flush_desktop_preferences_sync();
                if let Some(window) = window {
                    window.remove_window();
                } else {
                    self.pending_close_window = true;
                    cx.notify();
                }
            }
            CloseConfirmTarget::Quit => {
                // Quit is process-wide: cancel turns running in every window,
                // then clear this window's local mirror.
                let mut running = self.bridge.clear_active_turns();
                for session_id in self.running_turns.drain() {
                    if !running.contains(&session_id) {
                        running.push(session_id);
                    }
                }
                for session_id in running {
                    self.cancel_session_background(session_id);
                }
                self.fold_queues_into_drafts();
                self.flush_drafts();
                let _ = self.flush_desktop_preferences_sync();
                cx.quit();
            }
        }
    }

    pub(super) fn on_close_window(
        &mut self,
        _: &CloseWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (running_count, pending_approvals) = self.active_work_counts_for_window();
        if running_count > 0 || pending_approvals > 0 {
            self.shell.open_confirm_close(CloseConfirmModal::new(
                CloseConfirmTarget::CloseWindow,
                running_count,
                pending_approvals,
            ));
            cx.notify();
            return;
        }
        self.fold_queues_into_drafts();
        self.flush_drafts();
        let _ = self.flush_desktop_preferences_sync();
        window.remove_window();
    }

    pub(super) fn on_quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        let (running_count, pending_approvals) = self.active_work_counts_for_app();
        if running_count > 0 || pending_approvals > 0 {
            self.shell.open_confirm_close(CloseConfirmModal::new(
                CloseConfirmTarget::Quit,
                running_count,
                pending_approvals,
            ));
            cx.notify();
            return;
        }
        self.fold_queues_into_drafts();
        self.flush_drafts();
        let _ = self.flush_desktop_preferences_sync();
        cx.quit();
    }

    pub(super) fn on_about(&mut self, _: &About, _: &mut Window, cx: &mut Context<Self>) {
        self.shell.open_about();
        cx.notify();
    }

    pub(super) fn on_show_shortcuts(
        &mut self,
        _: &shortcuts::ShowShortcuts,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.shell.active_modal, ActiveModal::Shortcuts(_)) {
            self.shell.dismiss_modal();
        } else {
            let rows = shortcuts::shortcut_catalog(&self.preferences);
            self.shell.open_shortcuts(rows);
        }
        cx.notify();
    }

    pub(super) fn on_reveal_logs(
        &mut self,
        _: &shortcuts::RevealLogs,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match crate::diagnostics::reveal_logs() {
            Ok(dir) => {
                self.show_toast(format!("Opened logs folder: {}", dir.display()), cx);
            }
            Err(error) => {
                self.show_toast_error(error, cx);
            }
        }
    }

    pub(super) fn on_open_documentation(
        &mut self,
        _: &shortcuts::OpenDocumentation,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.open_url("https://github.com/Stewy8506/Hex-App#readme");
    }

    pub(super) fn on_report_issue(
        &mut self,
        _: &shortcuts::ReportIssue,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.open_url("https://github.com/Stewy8506/Hex-App/issues/new");
    }

    pub(super) fn on_check_for_updates(
        &mut self,
        _: &shortcuts::CheckForUpdates,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let channel = self.preferences.update_channel.clone();
        let version = env!("CARGO_PKG_VERSION");
        if !self.bridge.is_connected() {
            self.show_toast_error(
                format!("Cannot check for updates while offline (v{version}, {channel} channel)."),
                cx,
            );
            return;
        }
        self.show_toast(format!("Checking for updates ({channel} channel)…"), cx);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let channel_param = channel.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::CloudUpdateCheckParams {
                installed_versions: std::collections::BTreeMap::from([(
                    "hex-desktop".to_string(),
                    version.to_string(),
                )]),
                channel: Some(channel_param),
                platform: Some(platform_tag()),
            };
            let res = rt
                .spawn(async move { bridge.cloud_update_check_with(params).await })
                .await;
            this.update(cx, |view, cx| match res {
                Ok(Ok(plan)) => {
                    view.cloud_update = Some(plan);
                    view.update_banner_dismissed = None;
                    if let Some((line, _)) = view.update_notification_line() {
                        view.show_toast(
                            format!("Update available ({channel}): {line}. Apply via `hex update`."),
                            cx,
                        );
                    } else {
                        view.show_toast(
                            format!("HEX Desktop v{version} is up to date ({channel} channel)."),
                            cx,
                        );
                    }
                }
                Ok(Err(error)) => {
                    let detail = error.to_string();
                    let lower = detail.to_ascii_lowercase();
                    if lower.contains("sign in")
                        || lower.contains("auth")
                        || lower.contains("unauthorized")
                        || lower.contains("401")
                    {
                        view.show_toast_error(
                            format!(
                                "Sign in via Account to check for updates (v{version}, {channel} channel)."
                            ),
                            cx,
                        );
                    } else {
                        view.show_toast_error(
                            format!("Update check failed (v{version}, {channel}): {detail}"),
                            cx,
                        );
                    }
                }
                Err(join_error) => {
                    view.show_toast_error(
                        format!("Update check failed (v{version}, {channel}): {join_error}"),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn on_submit(
        &mut self,
        _: &shortcuts::SubmitPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.show_teams {
            self.run_team_action("start", cx);
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if let Some(task_id) = self.cloud_tasks.confirm_cancel.clone() {
                self.cancel_cloud_task(task_id, cx);
                return;
            }
            self.submit_cloud_task(cx);
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            self.handle_notebook_enter(cx);
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if let Some(interaction) = self.extensions_page.handle_key("enter") {
                self.execute_extension_interaction(interaction, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.handle_modal_key("enter", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if let Some(index) = self.find.step(1) {
                self.feed_list.scroll_to_reveal_item(index);
            }
            cx.notify();
            return;
        }
        if self.mention_popover_open() && self.accept_mention(window, cx) {
            return;
        }
        self.submit_prompt(cx);
    }

    pub(super) fn on_cycle_session_mode(
        &mut self,
        _: &CycleSessionMode,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_turn_running()
            || self.shell.active_modal.is_open()
            || self.find.is_open()
            || self.show_teams
            || self.show_notebooks
            || self.show_extensions
            || self.show_tasks
            || self.show_tab_overview
        {
            return;
        }
        if self.session_mode == SessionMode::Chat {
            return;
        }
        self.set_session_mode(self.session_mode.next(), cx);
    }

    pub(super) fn on_new_chat(
        &mut self,
        _: &shortcuts::NewChat,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_new_chat(cx);
    }

    pub(super) fn on_new_tab(
        &mut self,
        _: &shortcuts::NewTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_tab_shortcut(super::workbench::WorkbenchShortcut::NewTab, window, cx) {
            return;
        }
        self.open_new_tab(cx);
    }

    pub(super) fn on_next_tab(
        &mut self,
        _: &shortcuts::NextTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(1, cx);
    }

    pub(super) fn on_prev_tab(
        &mut self,
        _: &shortcuts::PrevTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(-1, cx);
    }

    pub(super) fn on_reopen_closed_tab(
        &mut self,
        _: &shortcuts::ReopenClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_tab_shortcut(super::workbench::WorkbenchShortcut::ReopenTab, window, cx) {
            return;
        }
        self.reopen_closed_tab(cx);
    }

    pub(super) fn on_select_tab_1(
        &mut self,
        _: &shortcuts::SelectTab1,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let surface =
            super::workbench::WorkbenchShortcut::Surface(crate::workbench::WorkbenchTab::Files);
        if self.workbench_tab_shortcut(surface, window, cx) {
            return;
        }
        self.select_tab_slot(0, cx);
    }

    pub(super) fn on_select_tab_2(
        &mut self,
        _: &shortcuts::SelectTab2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let surface =
            super::workbench::WorkbenchShortcut::Surface(crate::workbench::WorkbenchTab::Terminal);
        if self.workbench_tab_shortcut(surface, window, cx) {
            return;
        }
        self.select_tab_slot(1, cx);
    }

    pub(super) fn on_select_tab_3(
        &mut self,
        _: &shortcuts::SelectTab3,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let surface =
            super::workbench::WorkbenchShortcut::Surface(crate::workbench::WorkbenchTab::Browser);
        if self.workbench_tab_shortcut(surface, window, cx) {
            return;
        }
        self.select_tab_slot(2, cx);
    }

    pub(super) fn on_select_tab_4(
        &mut self,
        _: &shortcuts::SelectTab4,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab_slot(3, cx);
    }

    pub(super) fn on_select_tab_5(
        &mut self,
        _: &shortcuts::SelectTab5,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab_slot(4, cx);
    }

    pub(super) fn on_select_tab_6(
        &mut self,
        _: &shortcuts::SelectTab6,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab_slot(5, cx);
    }

    pub(super) fn on_select_tab_7(
        &mut self,
        _: &shortcuts::SelectTab7,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab_slot(6, cx);
    }

    pub(super) fn on_select_tab_8(
        &mut self,
        _: &shortcuts::SelectTab8,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab_slot(7, cx);
    }

    pub(super) fn on_select_tab_9(
        &mut self,
        _: &shortcuts::SelectTab9,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab_slot(8, cx);
    }

    pub(super) fn on_close_tab(
        &mut self,
        _: &shortcuts::CloseTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_tab_shortcut(super::workbench::WorkbenchShortcut::Close, window, cx) {
            return;
        }
        if self.tabs.len() <= 1 {
            self.on_close_window(&CloseWindow, window, cx);
            return;
        }
        self.request_close_tab(self.active_tab_index, cx);
    }

    pub(super) fn on_toggle_palette(
        &mut self,
        _: &shortcuts::ToggleCommandPalette,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.shell.active_modal, ActiveModal::Palette(_)) {
            self.shell.dismiss_modal();
        } else {
            self.shell.open_command_palette();
            if let ActiveModal::Palette(palette) = &mut self.shell.active_modal {
                palette.apply_shortcut_hints(&self.preferences);
            }
            self.inject_harness_palette_items();
        }
        cx.notify();
    }

    pub(super) fn on_navigate_back(
        &mut self,
        _: &shortcuts::NavigateBack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_back(cx);
    }

    pub(super) fn on_navigate_forward(
        &mut self,
        _: &shortcuts::NavigateForward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_forward(cx);
    }

    pub(super) fn on_toggle_sidebar(
        &mut self,
        _: &shortcuts::ToggleSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_sidebar_and_save(cx);
    }

    pub(super) fn on_toggle_right_sidebar(
        &mut self,
        _: &shortcuts::ToggleRightSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right_sidebar_and_save(cx);
    }

    pub(super) fn on_open_settings(
        &mut self,
        _: &shortcuts::OpenSettings,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_modal(cx);
    }

    pub(super) fn on_find_in_conversation(
        &mut self,
        _: &shortcuts::FindInConversation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_field_action("cmd-f", window, cx) {
            return;
        }
        if self.show_home
            || self.show_teams
            || self.show_notebooks
            || self.show_extensions
            || self.shell.active_modal.is_open()
        {
            return;
        }
        self.find.open();
        self.find_focus_handle.focus(window);
        self.refresh_find(cx);
    }

    pub(super) fn refresh_find(&mut self, cx: &mut Context<Self>) {
        self.find.recompute(&self.shell.feed.messages);
        self.find_feed_revision = self.shell.feed.revision();
        if let Some(index) = self.find.current() {
            self.feed_list.scroll_to_reveal_item(index);
        }
        cx.notify();
    }

    pub(super) fn handle_find_action(&mut self, action: FindAction, cx: &mut Context<Self>) {
        match action {
            FindAction::Close => self.find.reset(),
            FindAction::Next | FindAction::Previous => {
                let delta = if matches!(action, FindAction::Next) {
                    1
                } else {
                    -1
                };
                if let Some(index) = self.find.step(delta) {
                    self.feed_list.scroll_to_reveal_item(index);
                }
            }
        }
        cx.notify();
    }

    /// Routes printable keys into the find query while the bar is open.
    /// Returns false for modifier chords so global shortcuts still dispatch.
    pub(super) fn handle_find_key_event(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.find.is_open();
        let handled = self.handle_find_key(event, cx);
        if was_open && !self.find.is_open() {
            self.focus_handle.focus(window);
        }
        if handled {
            cx.stop_propagation();
        }
    }

    pub(super) fn handle_find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        let cmd = keystroke.modifiers.platform || keystroke.modifiers.control;
        let shift = keystroke.modifiers.shift;
        let key = keystroke.key.as_str();

        if cmd {
            match key {
                "a" => {
                    self.find.select_all();
                    cx.notify();
                    return true;
                }
                "c" => {
                    let text = self.find.selected_text();
                    if !text.is_empty() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    }
                    return true;
                }
                "x" => {
                    let text = self.find.selected_text();
                    if !text.is_empty() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        if self.find.pop_char() {
                            self.refresh_find(cx);
                        } else {
                            cx.notify();
                        }
                    }
                    return true;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard() {
                        if let Some(text) = item.text() {
                            if self.find.insert_text(&text) {
                                self.refresh_find(cx);
                            }
                        }
                    }
                    return true;
                }
                _ => return false,
            }
        }

        match key {
            "escape" => {
                self.find.reset();
                cx.notify();
                true
            }
            "up" | "arrowup" | "down" | "arrowdown" | "enter" => {
                let forward = (key == "enter" && !shift) || key == "down" || key == "arrowdown";
                if let Some(index) = self.find.step(if forward { 1 } else { -1 }) {
                    self.feed_list.scroll_to_reveal_item(index);
                }
                cx.notify();
                true
            }
            "left" | "arrowleft" => {
                self.find.move_left(shift);
                cx.notify();
                true
            }
            "right" | "arrowright" => {
                self.find.move_right(shift);
                cx.notify();
                true
            }
            "home" => {
                self.find.move_home(shift);
                cx.notify();
                true
            }
            "end" => {
                self.find.move_end(shift);
                cx.notify();
                true
            }
            "backspace" => {
                if self.find.pop_char() {
                    self.refresh_find(cx);
                } else {
                    cx.notify();
                }
                true
            }
            "delete" => {
                if self.find.delete_forward() {
                    self.refresh_find(cx);
                } else {
                    cx.notify();
                }
                true
            }
            "tab" => false,
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return false;
                };
                let mut changed = false;
                for ch in text.chars() {
                    if self.find.push_char(ch) {
                        changed = true;
                    }
                }
                if changed {
                    self.refresh_find(cx);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Inserts the feed's current selection into the composer as a quote so the
    /// next prompt carries the referenced passage.
    pub(super) fn on_quote_selection(
        &mut self,
        _: &shortcuts::QuoteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open()
            || self.show_teams
            || self.show_notebooks
            || self.show_extensions
            || self.show_tasks
            || self.show_tab_overview
        {
            return;
        }
        // Drop registrations that no longer repaint so a stale block from an
        // old session or layout cannot be swept into the quote.
        if cx.has_global::<crate::ui::TextSelectionGlobal>() {
            cx.global_mut::<crate::ui::TextSelectionGlobal>()
                .prune_stale_blocks(std::time::Duration::from_secs(60));
        }
        let Some(selected) = cx
            .try_global::<crate::ui::TextSelectionGlobal>()
            .and_then(|global| global.selected_text())
            .filter(|text| !text.trim().is_empty())
        else {
            self.shell.feed.add_system_notice(
                "Nothing is selected — highlight text in the conversation, then quote it.",
            );
            cx.notify();
            return;
        };
        let quoted = selected
            .lines()
            .map(|line| {
                if line.trim().is_empty() {
                    ">".to_string()
                } else {
                    format!("> {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let insert_at = self.cursor_offset();
        let separator = if insert_at > 0 && !self.content[..insert_at].ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let insertion = format!("{separator}{quoted}\n\n");
        self.content.insert_str(insert_at, &insertion);
        let position = insert_at + insertion.len();
        self.selected_range = position..position;
        self.selection_reversed = false;
        self.composer_undo_break = true;
        self.sync_draft(true, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub(super) fn on_review_changes(
        &mut self,
        _: &shortcuts::ReviewChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            return;
        }
        self.open_review(window, cx);
    }

    pub(super) fn on_open_checkpoints(
        &mut self,
        _: &shortcuts::OpenCheckpoints,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            return;
        }
        self.open_checkpoints_modal(cx);
    }

    pub(super) fn on_cancel_or_dismiss(
        &mut self,
        _: &shortcuts::CancelOrDismiss,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_field_action("escape", window, cx) {
            return;
        }
        if self.shell.sidebar.search_open
            && !self.shell.active_modal.is_open()
            && self.sidebar_search_focus_handle.is_focused(window)
        {
            self.close_sidebar_search(window, cx);
            return;
        }
        if self.context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.show_teams {
            self.close_teams(cx);
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if !self.cloud_tasks.dismiss_confirm() && !self.cloud_tasks.close_draft() {
                self.close_tasks(cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            self.handle_notebook_escape(cx);
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            match self.extensions_page.handle_key("escape") {
                Some(ExtensionsInteraction::Close) => self.close_extensions(cx),
                Some(interaction) => self.execute_extension_interaction(interaction, cx),
                None => cx.notify(),
            }
            return;
        }
        if self.show_tab_overview && !self.shell.active_modal.is_open() {
            self.close_tab_overview(cx);
            return;
        }
        if self.handle_modal_key("escape", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.pending_edit_resend.is_some() {
            self.pending_edit_resend = None;
            self.shell
                .feed
                .add_system_notice("Edit-and-resend cancelled.");
            cx.notify();
            return;
        }
        if self.find.is_open() {
            self.find.reset();
            cx.notify();
            return;
        }
        self.cancel_turn(cx);
    }

    pub(super) fn on_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.workbench_field_action("cmd-z", window, cx) {
            return;
        }
        if self.handle_modal_key("cmd-z", cx) || self.shell.active_modal.is_open() {
            return;
        }
        self.undo_composer(cx);
    }

    pub(super) fn on_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.workbench_field_action("cmd-shift-z", window, cx) {
            return;
        }
        if self.handle_modal_key("cmd-shift-z", cx) || self.shell.active_modal.is_open() {
            return;
        }
        self.redo_composer(cx);
    }

    pub(super) fn on_copy(
        &mut self,
        _: &shortcuts::Copy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_field_action("cmd-c", window, cx) {
            return;
        }
        if self.handle_modal_key("cmd-c", cx) {
            return;
        }
        if self.shell.sidebar.search_open
            && !self.shell.active_modal.is_open()
            && self.sidebar_search_focus_handle.is_focused(window)
        {
            let text = crate::ui::modals::text_input::selected_text(
                &self.shell.sidebar.search_query,
                self.shell.sidebar.search_cursor,
                self.shell.sidebar.search_anchor,
            );
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if let Some(draft) = &self.cloud_tasks.draft {
                if !draft.payload_ref.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(draft.payload_ref.clone()));
                }
            }
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            let selected = self.notebooks_workspace.selected_text();
            if !selected.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if let Some(selected) = self.extensions_page.selected_text() {
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                }
            }
            return;
        }
        if self.focus_handle.is_focused(window) && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        } else {
            let selected = if cx.has_global::<crate::ui::TextSelectionGlobal>() {
                let global = cx.global_mut::<crate::ui::TextSelectionGlobal>();
                global.prune_stale_blocks(std::time::Duration::from_secs(60));
                global
                    .selected_text()
                    .filter(|text| !text.trim().is_empty())
            } else {
                None
            };
            if let Some(selected) = selected {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            } else if let Some(text) = self.last_assistant_content() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    pub(super) fn on_cut(
        &mut self,
        _: &shortcuts::Cut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_field_action("cmd-x", window, cx) {
            return;
        }
        if self.handle_modal_key("cmd-x", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.shell.sidebar.search_open && self.sidebar_search_focus_handle.is_focused(window) {
            let text = crate::ui::modals::text_input::selected_text(
                &self.shell.sidebar.search_query,
                self.shell.sidebar.search_cursor,
                self.shell.sidebar.search_anchor,
            );
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if self.sidebar_search_backspace() {
                    cx.notify();
                }
            }
            return;
        }
        if self.show_tasks {
            return;
        }
        if self.show_notebooks {
            let cut = self.notebooks_workspace.cut_selected_text();
            if !cut.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(cut));
                cx.notify();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if let Some(selected) = self.extensions_page.selected_text() {
                if !selected.is_empty() && self.extensions_page.accepts_text_edit() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    self.extensions_page.backspace();
                    cx.notify();
                }
            }
            return;
        }
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    pub(super) fn on_paste(
        &mut self,
        _: &shortcuts::Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_field_action("cmd-v", window, cx) {
            return;
        }
        if self.handle_modal_key("cmd-v", cx) {
            return;
        }
        if self.shell.sidebar.search_open
            && !self.shell.active_modal.is_open()
            && self.sidebar_search_focus_handle.is_focused(window)
        {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let text = text.replace(['\n', '\r', '\t'], " ");
                if !text.is_empty() {
                    self.sidebar_search_insert(&text);
                    cx.notify();
                }
            }
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.cloud_tasks.insert_text(&text);
                cx.notify();
            }
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.notebooks_workspace.insert_text(&text);
                cx.notify();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if self.extensions_page.accepts_text_edit() {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.extensions_page.push_char(&text);
                    cx.notify();
                }
            }
            return;
        }
        if self.find.is_open() && !self.shell.active_modal.is_open() {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                for ch in text.chars() {
                    self.find.push_char(ch);
                }
                self.refresh_find(cx);
            }
            return;
        }
        if let Some(item) = cx.read_from_clipboard() {
            if let Some(text) = item.text() {
                self.replace_text_in_range(None, &text, window, cx);
                return;
            }
            let image = item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some((image.bytes.clone(), image.format)),
                ClipboardEntry::String(_) => None,
            });
            if let Some((bytes, format)) = image {
                self.attach_pasted_image(bytes, format, window, cx);
            }
        }
    }

    pub(super) fn on_select_all(
        &mut self,
        _: &shortcuts::SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workbench_field_action("cmd-a", window, cx) {
            return;
        }
        if self.handle_modal_key("cmd-a", cx) {
            return;
        }
        if self.shell.sidebar.search_open
            && !self.shell.active_modal.is_open()
            && self.sidebar_search_focus_handle.is_focused(window)
        {
            self.sidebar_search_select_all();
            cx.notify();
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            self.notebooks_workspace.select_all_text();
            cx.notify();
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            self.extensions_page.select_all_text();
            cx.notify();
            return;
        }
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }

    pub(super) fn on_insert_newline(
        &mut self,
        _: &InsertNewline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_modal_key("shift-enter", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            if self.notebooks_workspace.is_multiline_focus() {
                self.notebooks_workspace.insert_text("\n");
                cx.notify();
            }
            return;
        }
        self.replace_text_in_range(None, "\n", window, cx);
    }

    pub(super) fn on_backspace(
        &mut self,
        _: &Backspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_modal_key("backspace", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if self.find.pop_char() {
                self.refresh_find(cx);
            }
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.backspace();
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    pub(super) fn on_delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("delete", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            // The find query has no cursor; delete-forward is a no-op.
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.delete();
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    pub(super) fn on_left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("left", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            // The find query has no cursor; arrows would only move the
            // composer's off-screen caret.
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(-1, false);
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    pub(super) fn on_right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("right", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(1, false);
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    pub(super) fn on_select_left(
        &mut self,
        _: &SelectLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_modal_key("shift-left", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(-1, true);
            cx.notify();
            return;
        }
        if self.selected_range.is_empty()
            && self.content.is_empty()
            && cx
                .try_global::<crate::ui::TextSelectionGlobal>()
                .is_some_and(|g| g.active_id.is_some())
            && cx
                .global_mut::<crate::ui::TextSelectionGlobal>()
                .extend_horizontal(false)
        {
            cx.notify();
            return;
        }
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    pub(super) fn on_select_right(
        &mut self,
        _: &SelectRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_modal_key("shift-right", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(1, true);
            cx.notify();
            return;
        }
        if self.selected_range.is_empty()
            && self.content.is_empty()
            && cx
                .try_global::<crate::ui::TextSelectionGlobal>()
                .is_some_and(|g| g.active_id.is_some())
            && cx
                .global_mut::<crate::ui::TextSelectionGlobal>()
                .extend_horizontal(true)
        {
            cx.notify();
            return;
        }
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    pub(super) fn on_home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("home", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor_edge(false, false);
            cx.notify();
            return;
        }
        let (line, _) = self.line_col(self.cursor_offset());
        self.move_to(self.line_starts()[line], cx);
    }

    pub(super) fn on_end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("end", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor_edge(true, false);
            cx.notify();
            return;
        }
        let (line, _) = self.line_col(self.cursor_offset());
        let starts = self.line_starts();
        self.move_to(starts[line] + self.line_len(line), cx);
    }

    pub(super) fn slash_selection(&self) -> usize {
        let count = matching_slash_commands(&self.content).len();
        if count == 0 {
            0
        } else {
            self.slash_selected % count
        }
    }

    pub(super) fn move_slash_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = matching_slash_commands(&self.content).len();
        if count == 0 {
            return;
        }
        self.slash_selected =
            (self.slash_selection() as isize + delta).rem_euclid(count as isize) as usize;
        cx.notify();
    }

    pub(super) fn accept_slash_completion(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_editor_content(format!("{command} "), cx);
        self.sync_draft(false, cx);
        self.focus_handle.focus(window);
    }

    pub(super) fn on_up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("up", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if let Some(index) = self.find.step(-1) {
                self.feed_list.scroll_to_reveal_item(index);
            }
            cx.notify();
            return;
        }
        if !matching_slash_commands(&self.content).is_empty() {
            self.move_slash_selection(-1, cx);
            return;
        }
        self.move_vertically(true, cx);
    }

    pub(super) fn on_down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("down", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if let Some(index) = self.find.step(1) {
                self.feed_list.scroll_to_reveal_item(index);
            }
            cx.notify();
            return;
        }
        if !matching_slash_commands(&self.content).is_empty() {
            self.move_slash_selection(1, cx);
            return;
        }
        self.move_vertically(false, cx);
    }

    pub(super) fn on_select_home(
        &mut self,
        _: &SelectHome,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Line, false, true, cx);
    }

    pub(super) fn on_select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Line, true, true, cx);
    }

    pub(super) fn on_word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Word, false, false, cx);
    }

    pub(super) fn on_word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Word, true, false, cx);
    }

    pub(super) fn on_select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Word, false, true, cx);
    }

    pub(super) fn on_select_word_right(
        &mut self,
        _: &SelectWordRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Word, true, true, cx);
    }

    pub(super) fn on_document_start(
        &mut self,
        _: &DocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Document, false, false, cx);
    }

    pub(super) fn on_document_end(
        &mut self,
        _: &DocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Document, true, false, cx);
    }

    pub(super) fn on_select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Document, false, true, cx);
    }

    pub(super) fn on_select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Document, true, true, cx);
    }

    pub(super) fn on_delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_delete(TextUnit::Word, false, window, cx);
    }

    pub(super) fn on_delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_delete(TextUnit::Word, true, window, cx);
    }

    pub(super) fn on_delete_line_start(
        &mut self,
        _: &DeleteLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_delete(TextUnit::Line, false, window, cx);
    }

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if self.workbench.open
            && keystroke.key == "l"
            && keystroke.modifiers.platform
            && !keystroke.modifiers.shift
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.control
            && !self.shell.active_modal.is_open()
        {
            self.focus_workbench_address(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.workbench.open
            && self.workbench_focus_handle.is_focused(window)
            && self.handle_workbench_key(event, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.shell.active_modal.is_open() && event.keystroke.key.as_str() == "tab" {
            let key = if event.keystroke.modifiers.shift {
                "shift-tab"
            } else {
                "tab"
            };
            // Extensions modal owns Tab for tab/field navigation; other modals use
            // Tab for focus cycling within the modal focus ring.
            if matches!(
                self.shell.active_modal,
                crate::ui::modals::ActiveModal::Extensions(_)
                    | crate::ui::modals::ActiveModal::ModelPicker(_)
            ) {
                self.handle_modal_key(key, cx);
            } else {
                self.cycle_modal_focus(window, event.keystroke.modifiers.shift);
            }
            cx.stop_propagation();
            return;
        }
        // ⌘1–⌘9 (Ctrl elsewhere) pick the Nth model in the open picker.
        if matches!(
            self.shell.active_modal,
            crate::ui::modals::ActiveModal::ModelPicker(_)
        ) && event.keystroke.modifiers.secondary()
            && !event.keystroke.modifiers.shift
            && !event.keystroke.modifiers.alt
        {
            if let Some(digit) = event
                .keystroke
                .key
                .parse::<u8>()
                .ok()
                .filter(|d| (1..=9).contains(d))
            {
                self.handle_modal_key(&format!("cmd-{digit}"), cx);
                cx.stop_propagation();
                return;
            }
        }
        if self.shell.sidebar.search_open
            && !self.shell.active_modal.is_open()
            && self.sidebar_search_focus_handle.is_focused(window)
        {
            if self.handle_sidebar_search_key_event(event, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.find.is_open()
            && !self.show_home
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_extensions
            && !self.show_tasks
            && !self.shell.active_modal.is_open()
        {
            // When the find bar itself is focused, its own key handler processes input.
            if self.find_focus_handle.is_focused(window) {
                return;
            }
            if self.handle_find_key(event, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.focus_handle.is_focused(window)
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_extensions
            && !self.show_tasks
            && !self.shell.active_modal.is_open()
            && self.mention_popover_open()
            && self.handle_mention_key(event, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.show_teams && !self.shell.active_modal.is_open() {
            let key = event.keystroke.key.as_str();
            let text = event.keystroke.key_char.clone();
            if key == "escape" {
                self.close_teams(cx);
            } else if key == "enter" {
                let action = self.team_workspace.enter_action();
                self.run_team_command(action, cx);
            } else if self.team_workspace.handle_key(key, text.as_deref()) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            let key = event.keystroke.key.as_str();
            let text = event.keystroke.key_char.clone();
            if key == "escape" {
                if !self.cloud_tasks.dismiss_confirm() && !self.cloud_tasks.close_draft() {
                    self.close_tasks(cx);
                } else {
                    cx.notify();
                }
            } else if key == "enter" {
                if let Some(task_id) = self.cloud_tasks.confirm_cancel.clone() {
                    self.cancel_cloud_task(task_id, cx);
                } else {
                    self.submit_cloud_task(cx);
                }
            } else if self.cloud_tasks.handle_key_with_modifiers(
                key,
                text.as_deref(),
                event.keystroke.modifiers.shift,
                event.keystroke.modifiers.platform,
            ) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            let key = event.keystroke.key.as_str();
            let shift = event.keystroke.modifiers.shift;
            if key == "escape" {
                self.handle_notebook_escape(cx);
                cx.stop_propagation();
                return;
            }
            if !event.keystroke.modifiers.platform
                && !event.keystroke.modifiers.control
                && self.notebooks_workspace.handle_key(
                    key,
                    event.keystroke.key_char.as_deref(),
                    shift,
                )
            {
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            let keystroke = &event.keystroke;
            if keystroke.modifiers.platform || keystroke.modifiers.control {
                return;
            }
            let raw_key = if keystroke.key == "tab" && keystroke.modifiers.shift {
                "shift-tab"
            } else if matches!(keystroke.key.as_str(), "home" | "end") && keystroke.modifiers.shift
            {
                if keystroke.key == "home" {
                    "shift-home"
                } else {
                    "shift-end"
                }
            } else if keystroke.modifiers.shift
                && matches!(
                    keystroke.key.as_str(),
                    "left" | "arrowleft" | "right" | "arrowright"
                )
            {
                match keystroke.key.as_str() {
                    "left" => "shift-left",
                    "arrowleft" => "shift-arrowleft",
                    "right" => "shift-right",
                    _ => "shift-arrowright",
                }
            } else {
                keystroke.key.as_str()
            };
            let selecting = raw_key.starts_with("shift-");
            let plain_key = raw_key.trim_start_matches("shift-");
            if self.extensions_page.accepts_text_edit() {
                let handled = match plain_key {
                    "backspace" => {
                        self.extensions_page.backspace();
                        true
                    }
                    "delete" => {
                        self.extensions_page.delete();
                        true
                    }
                    "left" | "arrowleft" => {
                        self.extensions_page.move_cursor(-1, selecting);
                        true
                    }
                    "right" | "arrowright" => {
                        self.extensions_page.move_cursor(1, selecting);
                        true
                    }
                    "home" | "end" => {
                        self.extensions_page
                            .move_cursor_to_edge(plain_key == "end", selecting);
                        true
                    }
                    _ => false,
                };
                if handled {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
            }
            if let Some(interaction) = self.extensions_page.handle_key(raw_key) {
                match interaction {
                    ExtensionsInteraction::Close => self.close_extensions(cx),
                    other => self.execute_extension_interaction(other, cx),
                }
                cx.stop_propagation();
                return;
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if !self.shell.active_modal.is_open() {
            return;
        }
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control {
            return;
        }
        let key = if keystroke.key == "tab" && keystroke.modifiers.shift {
            "shift-tab"
        } else if matches!(keystroke.key.as_str(), "home" | "end") && keystroke.modifiers.shift {
            if keystroke.key == "home" {
                "shift-home"
            } else {
                "shift-end"
            }
        } else {
            keystroke.key.as_str()
        };
        let is_edit_key = matches!(
            key,
            "backspace"
                | "delete"
                | "left"
                | "arrowleft"
                | "right"
                | "arrowright"
                | "home"
                | "end"
                | "up"
                | "arrowup"
                | "down"
                | "arrowdown"
                | "enter"
                | "tab"
                | "shift-tab"
                | "escape"
        );
        if !is_edit_key && self.modal_accepts_text_edit() {
            if let Some(text) = keystroke
                .key_char
                .clone()
                .or_else(|| (keystroke.key.chars().count() == 1).then(|| keystroke.key.clone()))
            {
                self.modal_insert_text(&text, cx);
                cx.stop_propagation();
                return;
            }
        }
        if self.handle_modal_key(key, cx) {
            cx.stop_propagation();
        }
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            return;
        }
        if !self.focus_handle.is_focused(window) {
            self.trigger_composer_bloom();
        }
        self.focus_handle.focus(window);
        self.is_selecting = true;
        let index = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = false;
        cx.notify();
    }

    pub(super) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    // ------------------------------------------------------------------
    // Editor state helpers (gpui examples/input.rs pattern)
    // ------------------------------------------------------------------

    pub(super) fn set_editor_content(&mut self, text: String, cx: &mut Context<Self>) {
        self.composer_undo.clear();
        self.composer_redo.clear();
        self.composer_edit_group = None;
        self.composer_undo_break = false;
        self.slash_selected = 0;
        self.content = text;
        let len = self.content.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    /// Mirrors the composer into the durable draft store. `allow_clear` is only
    /// true for real user edits so navigation resets cannot wipe another
    /// session's stored draft before the new session is selected.
    pub(super) fn sync_draft(&mut self, allow_clear: bool, cx: &mut Context<Self>) {
        if !self.persist_preferences {
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        if !allow_clear && self.content.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        let oversize = self.content.len() > crate::drafts::persist_limit();
        if !self
            .drafts
            .set_with_attachments(&session_id, &self.content, &self.attachments)
        {
            if oversize && !self.draft_oversize_warned {
                self.draft_oversize_warned = true;
                self.shell.feed.add_system_notice(format!(
                    "This draft is larger than the {} that can be saved across restarts — it will be lost if the app closes. Copy it somewhere safe if you need it.",
                    crate::drafts::persist_limit_display()
                ));
                cx.notify();
            }
        } else {
            self.draft_oversize_warned = false;
        }
        self.sync_session_list_metadata();
        // Oversize drafts are skipped without touching the last persisted
        // revision; only flush when the store actually changed.
        if self.drafts.is_dirty() && !self.draft_flush_pending {
            self.draft_flush_pending = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                let pending = this
                    .update(cx, |view, _cx| {
                        view.draft_flush_pending = false;
                        if !view.persist_preferences {
                            return None;
                        }
                        let rt = view.rt.clone();
                        match view.drafts.snapshot_for_flush() {
                            Ok(Some((path, bytes))) => Some((rt, path, bytes)),
                            Ok(None) => None,
                            Err(error) => {
                                log::warn!("failed to serialize drafts: {error}");
                                None
                            }
                        }
                    })
                    .ok()
                    .flatten();
                if let Some((rt, path, bytes)) = pending {
                    let res = rt
                        .spawn_blocking(move || {
                            crate::drafts::DraftStore::write_snapshot(&path, &bytes)
                        })
                        .await;
                    if let Ok(Err(error)) = res {
                        log::warn!("failed to persist drafts: {error}");
                    } else if let Err(error) = res {
                        log::warn!("draft persistence task aborted: {error}");
                    }
                }
            })
            .detach();
        }
    }

    pub(super) fn flush_drafts(&mut self) {
        if !self.persist_preferences {
            return;
        }
        if let Err(error) = self.drafts.flush() {
            log::warn!("failed to persist drafts: {error}");
        }
    }

    /// Folds queued prompts into their sessions' drafts ahead of a window
    /// close or quit. Queues live only in memory, so without this a held
    /// prompt dies with the window.
    pub(super) fn fold_queues_into_drafts(&mut self) {
        if !self.persist_preferences {
            return;
        }
        let queues: Vec<(String, Vec<String>, Vec<String>)> = self
            .queued_prompts
            .iter()
            .map(|(session, queue)| {
                let mut texts = Vec::new();
                let mut attachments = Vec::new();
                for prompt in queue.iter() {
                    if !prompt.text.trim().is_empty() {
                        texts.push(prompt.text.clone());
                    }
                    for path in &prompt.attachments {
                        if !attachments.contains(path) {
                            attachments.push(path.clone());
                        }
                    }
                }
                (session.clone(), texts, attachments)
            })
            .collect();
        for (session, texts, queued_attachments) in queues {
            if texts.is_empty() && queued_attachments.is_empty() {
                continue;
            }
            let queued = texts.join("\n\n");
            let merged = match self.drafts.get(&session) {
                Some(existing) if !existing.trim().is_empty() && !queued.is_empty() => {
                    format!("{queued}\n\n{existing}")
                }
                Some(existing) if !existing.trim().is_empty() => existing.to_string(),
                _ => queued,
            };
            let mut merged_attachments = queued_attachments;
            for path in self.drafts.get_attachments(&session) {
                if !merged_attachments.contains(path) {
                    merged_attachments.push(path.clone());
                }
            }
            self.drafts
                .set_with_attachments(&session, &merged, &merged_attachments);
        }
    }

    /// Restores a persisted draft when the composer is blank for `session_id`.
    pub(super) fn restore_draft(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !self.content.trim().is_empty() || !self.attachments.is_empty() {
            return;
        }
        let text = self.drafts.get(session_id).unwrap_or("").to_string();
        let attachments = self.drafts.get_attachments(session_id).to_vec();
        if text.is_empty() && attachments.is_empty() {
            return;
        }
        self.attachments = attachments;
        self.set_editor_content(text, cx);
    }

    pub(super) fn reset_editor(&mut self, cx: &mut Context<Self>) {
        self.set_editor_content(String::new(), cx);
        self.clear_attachment_motion(cx);
    }

    pub(super) fn attachment_reveal(&self, cx: &Context<Self>, path: &str) -> motion::RevealMotion {
        motion::RevealMotion::for_identity(cx.entity().entity_id(), "attachment_reveal", path)
    }

    pub(super) fn approval_spring(
        &self,
        cx: &Context<Self>,
        approval_id: &str,
    ) -> motion::SpringKey {
        motion::SpringKey::for_slot(
            cx.entity().entity_id(),
            "approval_state",
            motion::slot(approval_id),
        )
    }

    pub(super) fn sync_approval_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut current = HashSet::new();
        for item in self.shell.feed.iter_items() {
            let MessageItem::Approval(card) = item else {
                continue;
            };
            current.insert(card.approval_id.clone());
            let key = self.approval_spring(cx, &card.approval_id);
            match self.approval_visuals.get(&card.approval_id).copied() {
                None => {
                    self.approval_visuals.insert(
                        card.approval_id.clone(),
                        ApprovalVisual {
                            from_state: card.state,
                            state: card.state,
                            from_color: card.state.color(HermesTheme::get(cx)),
                        },
                    );
                    motion::MotionSystem::snap(window, cx, key, 1.0, motion::SNAPPY);
                }
                Some(visual) if visual.state != card.state => {
                    let progress = motion::MotionSystem::value(cx, key);
                    let theme = HermesTheme::get(cx);
                    let from_color = visual.color(theme, progress);
                    self.approval_visuals.insert(
                        card.approval_id.clone(),
                        ApprovalVisual {
                            from_state: visual.state,
                            state: card.state,
                            from_color,
                        },
                    );
                    motion::MotionSystem::snap(window, cx, key, 0.0, motion::SNAPPY);
                    motion::MotionSystem::set_opacity_target(window, cx, key, 1.0, motion::SNAPPY);
                }
                Some(_) => {}
            }
        }

        let stale: Vec<String> = self
            .approval_visuals
            .keys()
            .filter(|approval_id| !current.contains(*approval_id))
            .cloned()
            .collect();
        for approval_id in stale {
            let key = self.approval_spring(cx, &approval_id);
            motion::MotionSystem::remove(cx, key);
            self.approval_visuals.remove(&approval_id);
        }
    }

    pub(super) fn prune_outgoing_attachments(&mut self, cx: &mut Context<Self>) {
        let settled: Vec<String> = self
            .outgoing_attachments
            .iter()
            .filter(|path| {
                let reveal = self.attachment_reveal(cx, path);
                motion::MotionSystem::is_settled(cx, reveal.spatial)
                    && motion::MotionSystem::is_settled(cx, reveal.opacity)
            })
            .cloned()
            .collect();
        for path in &settled {
            self.attachment_reveal(cx, path).remove(cx);
        }
        self.outgoing_attachments
            .retain(|path| !settled.contains(path));
    }

    pub(super) fn clear_attachment_motion(&mut self, cx: &mut Context<Self>) {
        for path in self
            .attachments
            .iter()
            .chain(self.outgoing_attachments.iter())
        {
            self.attachment_reveal(cx, path).remove(cx);
        }
        self.attachments.clear();
        self.outgoing_attachments.clear();
    }

    pub(super) fn composer_snapshot(&self) -> ComposerSnapshot {
        ComposerSnapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
            selection_reversed: self.selection_reversed,
            marked_range: self.marked_range.clone(),
        }
    }

    pub(super) fn record_composer_edit(&mut self, range: &Range<usize>, new_text: &str) {
        let kind = if new_text.is_empty() {
            TextEditKind::Delete
        } else if range.is_empty() {
            TextEditKind::Insert
        } else {
            TextEditKind::Replace
        };
        let continues = !self.composer_undo_break
            && new_text.chars().count() <= 1
            && self.composer_edit_group.is_some_and(|(previous, at)| {
                previous == kind && at.elapsed() < Duration::from_millis(750)
            });
        if !continues {
            self.composer_undo.push(self.composer_snapshot());
            if self.composer_undo.len() > MAX_UNDO_HISTORY {
                self.composer_undo.remove(0);
            }
        }
        self.composer_redo.clear();
        self.composer_edit_group = Some((kind, Instant::now()));
        self.composer_undo_break =
            !continues && (kind == TextEditKind::Replace || new_text.chars().count() > 1);
    }

    pub(super) fn restore_composer_snapshot(
        &mut self,
        snapshot: ComposerSnapshot,
        cx: &mut Context<Self>,
    ) {
        self.content = snapshot.content;
        self.selected_range = snapshot.selected_range;
        self.selection_reversed = snapshot.selection_reversed;
        self.marked_range = snapshot.marked_range;
        self.sync_draft(true, cx);
        cx.notify();
    }

    pub(super) fn undo_composer(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.composer_undo.pop() {
            self.composer_redo.push(self.composer_snapshot());
            self.composer_edit_group = None;
            self.composer_undo_break = true;
            self.restore_composer_snapshot(previous, cx);
        }
    }

    pub(super) fn redo_composer(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.composer_redo.pop() {
            self.composer_undo.push(self.composer_snapshot());
            if self.composer_undo.len() > MAX_UNDO_HISTORY {
                self.composer_undo.remove(0);
            }
            self.composer_edit_group = None;
            self.composer_undo_break = true;
            self.restore_composer_snapshot(next, cx);
        }
    }

    pub(super) fn modal_accepts_text_edit(&self) -> bool {
        match &self.shell.active_modal {
            ActiveModal::ModelPicker(_) => true,
            ActiveModal::Palette(_)
            | ActiveModal::BranchPicker(_)
            | ActiveModal::SessionSearch(_) => true,
            ActiveModal::ProjectPicker(_) | ActiveModal::CreateProject(_) => true,
            ActiveModal::Shortcuts(_) => true,
            ActiveModal::Account(modal) => modal.accepts_text_edit(),
            ActiveModal::SessionAction(modal) => modal.accepts_text_edit(),
            ActiveModal::Extensions(modal) => modal.accepts_text_edit(),
            ActiveModal::Settings(modal) => modal.accepts_text_edit(),
            ActiveModal::QuickAsk(modal) => modal.accepts_text_edit(),
            _ => false,
        }
    }

    pub(super) fn modal_selected_text(&self) -> Option<String> {
        match &self.shell.active_modal {
            ActiveModal::Palette(modal) => Some(modal.selected_text()),
            ActiveModal::BranchPicker(modal) => Some(modal.selected_text()),
            ActiveModal::ProjectPicker(modal) => Some(modal.selected_text()),
            ActiveModal::CreateProject(modal) => Some(modal.selected_text()),
            ActiveModal::ModelPicker(modal) => Some(modal.selected_search_text()),
            ActiveModal::SessionSearch(modal) => Some(modal.selected_text()),
            ActiveModal::Worktrees(modal) => Some(modal.selected_text()),
            ActiveModal::Account(modal) => modal.selected_text(),
            ActiveModal::SessionAction(modal) => modal.selected_text(),
            ActiveModal::Extensions(modal) => modal.selected_text(),
            ActiveModal::Settings(modal) => modal.selected_text(),
            ActiveModal::QuickAsk(modal) => Some(modal.selected_text()),
            _ => None,
        }
    }

    pub(super) fn modal_range_to_utf16(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let (value, _, _) = self.modal_text_state()?;
        let convert = |offset: usize| value[..offset].chars().map(char::len_utf16).sum();
        Some(convert(range.start)..convert(range.end))
    }

    pub(super) fn modal_range_from_utf16(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let (value, _, _) = self.modal_text_state()?;
        let convert = |offset: usize| {
            let mut utf8_offset = 0;
            let mut utf16_offset = 0;
            for ch in value.chars() {
                if utf16_offset >= offset {
                    break;
                }
                utf16_offset += ch.len_utf16();
                utf8_offset += ch.len_utf8();
            }
            utf8_offset
        };
        Some(convert(range.start)..convert(range.end))
    }

    pub(super) fn modal_text_state(&self) -> Option<(Zeroizing<String>, usize, usize)> {
        match &self.shell.active_modal {
            ActiveModal::Palette(modal) => {
                Some((modal.query.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::BranchPicker(modal) => {
                Some((modal.query.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::ProjectPicker(modal) => {
                Some((modal.query.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::CreateProject(modal) => {
                Some((modal.name.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::ModelPicker(modal) => Some((
                modal.search_query.clone().into(),
                modal.search_cursor,
                modal.search_anchor,
            )),
            ActiveModal::SessionSearch(modal) => {
                Some((modal.query.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::Account(modal) => {
                if modal.focus_password() {
                    Some((
                        modal.password.clone().into(),
                        modal.password_cursor,
                        modal.password_anchor,
                    ))
                } else {
                    Some((
                        modal.email.clone().into(),
                        modal.email_cursor,
                        modal.email_anchor,
                    ))
                }
            }
            ActiveModal::SessionAction(modal) => Some((
                modal.draft.clone().into(),
                modal.draft_cursor,
                modal.draft_anchor,
            )),
            ActiveModal::Extensions(modal) => modal.text_selection(),
            ActiveModal::Settings(modal) => modal
                .text_selection()
                .map(|(value, cursor, anchor)| (value.into(), cursor, anchor)),
            ActiveModal::QuickAsk(modal) => {
                Some((modal.input.clone().into(), modal.cursor, modal.anchor))
            }
            _ => None,
        }
    }

    pub(super) fn modal_replace_range(&mut self, range: Range<usize>, text: &str) -> bool {
        let Some((value, _, _)) = self.modal_text_state() else {
            return false;
        };
        let start = crate::ui::modals::text_input::boundary(&value, range.start);
        let end = crate::ui::modals::text_input::boundary(&value, range.end);
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::BranchPicker(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::ProjectPicker(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::CreateProject(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::ModelPicker(modal) => {
                modal.move_search_cursor_to(start, false);
                modal.move_search_cursor_to(end, true);
                modal.push_search_char(text);
            }
            ActiveModal::SessionSearch(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::Account(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::SessionAction(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::Extensions(modal) => {
                modal.replace_text_range(start..end, text);
            }
            ActiveModal::Settings(modal) => {
                modal.replace_text_range(start..end, text);
            }
            ActiveModal::QuickAsk(modal) => {
                if !modal.accepts_text_edit() {
                    return false;
                }
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn modal_select_range(&mut self, range: Range<usize>) {
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::ProjectPicker(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::CreateProject(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::ModelPicker(modal) => {
                modal.move_search_cursor_to(range.start, false);
                modal.move_search_cursor_to(range.end, true);
            }
            ActiveModal::SessionSearch(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::Account(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::SessionAction(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::Extensions(modal) => modal.select_text_range(range),
            ActiveModal::Settings(modal) => modal.select_text_range(range),
            ActiveModal::QuickAsk(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            _ => {}
        }
    }

    pub(super) fn modal_move_cursor_to(&mut self, offset: usize, selecting: bool) {
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::ProjectPicker(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::CreateProject(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::ModelPicker(modal) => modal.move_search_cursor_to(offset, selecting),
            ActiveModal::SessionSearch(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Worktrees(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Account(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::SessionAction(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Extensions(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Settings(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::QuickAsk(modal) => modal.move_cursor_to(offset, selecting),
            _ => {}
        }
    }

    pub(super) fn apply_editor_motion(
        &mut self,
        unit: TextUnit,
        forward: bool,
        selecting: bool,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            self.abort_modal_ime();
            let Some((value, cursor, _)) = self.modal_text_state() else {
                return;
            };
            let target = move_target(&value, cursor, unit, forward);
            self.modal_move_cursor_to(target, selecting);
            self.modal_undo_break = true;
            cx.notify();
            return;
        }
        let target = move_target(&self.content, self.cursor_offset(), unit, forward);
        if selecting {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
    }

    pub(super) fn apply_editor_delete(
        &mut self,
        unit: TextUnit,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            self.abort_modal_ime();
            let Some((value, cursor, anchor)) = self.modal_text_state() else {
                return;
            };
            let range = delete_target(&value, cursor, anchor, unit, forward);
            self.record_modal_edit(TextEditKind::Delete);
            self.modal_replace_range(range, "");
            self.sync_model_picker_loads(cx);
            cx.notify();
            return;
        }
        let anchor = if self.selection_reversed {
            self.selected_range.end
        } else {
            self.selected_range.start
        };
        let range = delete_target(&self.content, self.cursor_offset(), anchor, unit, forward);
        self.replace_text_in_range(Some(range), "", window, cx);
    }

    pub(super) fn abort_modal_ime(&mut self) {
        if let Some(snapshot) = self.modal_ime_snapshot.take() {
            self.shell.active_modal = snapshot;
        }
        self.modal_marked_range = None;
    }

    pub(super) fn modal_insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.abort_modal_ime();
        if !self.modal_accepts_text_edit() {
            return;
        }
        let replacing = self
            .modal_selected_text()
            .is_some_and(|text| !text.is_empty());
        let kind = if replacing || text.chars().count() > 1 {
            TextEditKind::Replace
        } else {
            TextEditKind::Insert
        };
        self.record_modal_edit(kind);
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => modal.push_char(text),
            ActiveModal::ProjectPicker(modal) => modal.push_char(text),
            ActiveModal::CreateProject(modal) => modal.push_char(text),
            ActiveModal::BranchPicker(modal) => modal.push_char(text),
            ActiveModal::ModelPicker(modal) => modal.push_search_char(text),
            ActiveModal::SessionSearch(modal) => modal.push_char(text),
            ActiveModal::Worktrees(modal) => modal.push_char(text),
            ActiveModal::Account(modal) => modal.push_char(text),
            ActiveModal::SessionAction(modal) => modal.push_char(text),
            ActiveModal::Extensions(modal) => modal.push_char(text),
            ActiveModal::Settings(modal) => modal.push_char(text),
            ActiveModal::QuickAsk(modal) => modal.push_char(text),
            ActiveModal::Shortcuts(modal) => modal.push_char(text),
            _ => {}
        }
        self.sync_model_picker_loads(cx);
        cx.notify();
    }

    pub(super) fn modal_select_all(&mut self, cx: &mut Context<Self>) {
        self.abort_modal_ime();
        self.modal_undo_break = true;
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => modal.select_all_text(),
            ActiveModal::ProjectPicker(modal) => modal.select_all_text(),
            ActiveModal::CreateProject(modal) => modal.select_all_text(),
            ActiveModal::BranchPicker(modal) => modal.select_all_text(),
            ActiveModal::ModelPicker(modal) => modal.select_all_search(),
            ActiveModal::SessionSearch(modal) => modal.select_all_text(),
            ActiveModal::Worktrees(modal) => modal.select_all_text(),
            ActiveModal::Account(modal) => modal.select_all_text(),
            ActiveModal::SessionAction(modal) => modal.select_all_text(),
            ActiveModal::Extensions(modal) => modal.select_all_text(),
            ActiveModal::Settings(modal) => modal.select_all_text(),
            ActiveModal::QuickAsk(modal) => modal.select_all_text(),
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn clear_modal_history(&mut self) {
        self.modal_undo.clear();
        self.modal_redo.clear();
        self.modal_edit_group = None;
        self.modal_undo_break = true;
        self.modal_marked_range = None;
        self.modal_ime_snapshot = None;
    }

    pub(super) fn record_modal_edit(&mut self, kind: TextEditKind) {
        if matches!(
            &self.shell.active_modal,
            ActiveModal::Settings(modal) if modal.is_editing_provider()
        ) || matches!(
            &self.shell.active_modal,
            ActiveModal::Extensions(modal) if modal.editing_credential() || modal.editing_mcp_server()
        ) {
            return;
        }
        if self.modal_undo.last().is_some_and(|previous| {
            std::mem::discriminant(previous) != std::mem::discriminant(&self.shell.active_modal)
        }) {
            self.clear_modal_history();
        }
        let continues = !self.modal_undo_break
            && self.modal_edit_group.is_some_and(|(previous, at)| {
                previous == kind && at.elapsed() < Duration::from_millis(750)
            });
        if !continues {
            self.modal_undo.push(self.shell.active_modal.clone());
            if self.modal_undo.len() > MAX_UNDO_HISTORY {
                self.modal_undo.remove(0);
            }
        }
        self.modal_redo.clear();
        self.modal_edit_group = Some((kind, Instant::now()));
        self.modal_undo_break = false;
    }

    pub(super) fn undo_modal(&mut self) -> bool {
        if self.modal_undo.last().is_some_and(|previous| {
            std::mem::discriminant(previous) != std::mem::discriminant(&self.shell.active_modal)
        }) {
            self.clear_modal_history();
            return false;
        }
        let Some(previous) = self.modal_undo.pop() else {
            return false;
        };
        self.modal_redo.push(self.shell.active_modal.clone());
        self.modal_edit_group = None;
        self.modal_undo_break = true;
        self.shell.active_modal = previous;
        true
    }

    pub(super) fn redo_modal(&mut self) -> bool {
        if self.modal_redo.last().is_some_and(|next| {
            std::mem::discriminant(next) != std::mem::discriminant(&self.shell.active_modal)
        }) {
            self.clear_modal_history();
            return false;
        }
        let Some(next) = self.modal_redo.pop() else {
            return false;
        };
        self.modal_undo.push(self.shell.active_modal.clone());
        if self.modal_undo.len() > MAX_UNDO_HISTORY {
            self.modal_undo.remove(0);
        }
        self.modal_edit_group = None;
        self.modal_undo_break = true;
        self.shell.active_modal = next;
        true
    }

    /// Opens the native file picker and stages the picked files as prompt
    /// attachments (deduped; the runtime enforces its own count/size budget).
    pub(super) fn open_file_picker(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A synchronous modal nests the macOS run loop while GPUI holds AppCell.
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Attach files")
            .set_parent(window)
            .pick_files();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(paths) = dialog.await {
                let _ = cx.update(|window, cx| {
                    let _ = this.update(cx, |view, cx| {
                        let selected: Vec<std::path::PathBuf> =
                            paths.into_iter().map(|p| p.path().to_path_buf()).collect();
                        view.stage_dropped_attachments(&selected, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    pub(super) fn stage_dropped_attachments(
        &mut self,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let batch = classify_attachment_paths(paths, &self.attachments, MAX_ATTACHMENT_BYTES);
        let added = batch.accepted.len();
        for path in batch.accepted {
            self.stage_attachment(path, window, cx);
        }
        if added > 0 {
            let mut summary = format!("Attached {added} file{}", if added == 1 { "" } else { "s" });
            if batch.duplicates > 0 {
                summary.push_str(&format!(
                    " ({} duplicate{} skipped)",
                    batch.duplicates,
                    if batch.duplicates == 1 { "" } else { "s" }
                ));
            }
            if let Some(first_reason) = batch.rejected.first() {
                if batch.rejected.len() == 1 {
                    summary.push_str(&format!("; skipped {first_reason}"));
                } else {
                    summary.push_str(&format!(
                        "; skipped {} (+{} more)",
                        first_reason,
                        batch.rejected.len() - 1
                    ));
                }
            }
            self.show_toast(summary, cx);
        } else if let Some(first_reason) = batch.rejected.first() {
            let msg = if batch.rejected.len() == 1 {
                format!("Could not attach {first_reason}")
            } else {
                format!(
                    "Could not attach {first_reason} (+{} more)",
                    batch.rejected.len() - 1
                )
            };
            self.show_toast_error(msg, cx);
        } else if batch.duplicates > 0 {
            self.show_toast(
                format!(
                    "Already attached ({} duplicate{} skipped)",
                    batch.duplicates,
                    if batch.duplicates == 1 { "" } else { "s" }
                ),
                cx,
            );
        }
    }

    pub(super) fn stage_attachment(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.attachments.contains(&path) {
            return;
        }
        self.outgoing_attachments
            .retain(|outgoing| outgoing != &path);
        self.attachments.push(path.clone());
        self.attachment_reveal(cx, &path).enter(window, cx);
        cx.notify();
    }

    /// Saves a pasted clipboard image beside the app config and stages it as an
    /// attachment, since the runtime reads attachment paths rather than bitmap
    /// payloads.
    pub(super) fn attach_pasted_image(
        &mut self,
        bytes: Vec<u8>,
        format: gpui::ImageFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extension = match format {
            gpui::ImageFormat::Png => "png",
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            gpui::ImageFormat::Svg => "svg",
            gpui::ImageFormat::Bmp => "bmp",
            gpui::ImageFormat::Tiff => "tiff",
        };
        let dir = crate::preferences::default_config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("attachments");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.shell
                .feed
                .add_system_notice(format!("Could not create the pasted-image folder: {error}"));
            cx.notify();
            return;
        }
        let stamp = chrono::Utc::now().timestamp_millis();
        let mut path = dir.join(format!("pasted-{stamp}.{extension}"));
        let mut bump = 1;
        while path.exists() {
            bump += 1;
            path = dir.join(format!("pasted-{stamp}-{bump}.{extension}"));
        }
        if let Err(error) = std::fs::write(&path, bytes) {
            self.shell
                .feed
                .add_system_notice(format!("Could not save the pasted image: {error}"));
            cx.notify();
            return;
        }
        Self::prune_stale_pasted_images(&dir, 30);
        self.stage_attachment(path.to_string_lossy().to_string(), window, cx);
    }

    /// Removes pasted-image spool files older than the retention window so
    /// the attachments folder does not grow without bound. Best-effort: any
    /// failure just leaves the file for the next paste.
    pub(super) fn prune_stale_pasted_images(dir: &std::path::Path, keep_days: u64) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let cutoff = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|age| age.saturating_sub(std::time::Duration::from_secs(keep_days * 24 * 3600)))
            .unwrap_or_default();
        for entry in entries.flatten() {
            if !entry.file_name().to_string_lossy().starts_with("pasted-") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                continue;
            }
            if meta
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|age| age < cutoff)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    pub(super) fn remove_attachment(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .attachments
            .iter()
            .position(|attached| attached == path)
        else {
            return;
        };
        self.attachments.remove(index);
        if let Ok(relative) = std::path::Path::new(path).strip_prefix(&self.workspace) {
            let rel = relative.to_string_lossy().replace('\\', "/");
            if !rel.is_empty() {
                let with_space = format!("@{rel} ");
                let bare = format!("@{rel}");
                let next = if self.content.contains(&with_space) {
                    self.content.replacen(&with_space, "", 1)
                } else if self.content.contains(&bare) {
                    self.content.replacen(&bare, "", 1)
                } else {
                    self.content.clone()
                };
                if next != self.content {
                    self.content = next;
                    let len = self.content.len();
                    let start = self.selected_range.start.min(len);
                    let end = self.selected_range.end.min(len);
                    self.selected_range = start..end;
                    self.marked_range = None;
                    self.composer_undo_break = true;
                }
            }
        }
        if !self
            .outgoing_attachments
            .iter()
            .any(|outgoing| outgoing == path)
        {
            self.outgoing_attachments.push(path.to_string());
        }
        self.attachment_reveal(cx, path).exit(window, cx);
        self.sync_draft(true, cx);
        cx.notify();
    }

    pub(super) fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.composer_undo_break = true;
        self.selected_range = offset..offset;
        cx.notify();
    }

    pub(super) fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub(super) fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.composer_undo_break = true;
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    pub(super) fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    pub(super) fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    pub(super) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub(super) fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    pub(super) fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    pub(super) fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    pub(super) fn line_starts(&self) -> Vec<usize> {
        let mut starts = vec![0];
        for (i, byte) in self.content.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(i + 1);
            }
        }
        starts
    }

    pub(super) fn line_len(&self, line: usize) -> usize {
        let starts = self.line_starts();
        let start = starts[line];
        let end = starts
            .get(line + 1)
            .map(|s| s - 1)
            .unwrap_or(self.content.len());
        end - start
    }

    pub(super) fn line_col(&self, offset: usize) -> (usize, usize) {
        let starts = self.line_starts();
        let line = starts.partition_point(|&s| s <= offset).saturating_sub(1);
        (line, offset - starts[line])
    }

    pub(super) fn wrapped_index_for_local(
        &self,
        local: Point<Pixels>,
        lines: &[WrappedLine],
    ) -> usize {
        if lines.is_empty() {
            return self.content.len();
        }
        let target_y = local.y + self.last_scroll_y;
        if target_y < px(0.0) {
            return 0;
        }
        let starts = self.line_starts();
        let line_height = self.last_line_height;
        let mut para_y = px(0.0);
        for (i, w) in lines.iter().enumerate() {
            let para_h = line_height * (w.wrap_boundaries.len() + 1) as f32;
            if target_y < para_y + para_h || i + 1 == lines.len() {
                let rel_y = (target_y - para_y).clamp(px(0.0), (para_h - px(0.5)).max(px(0.0)));
                let col = match w
                    .closest_index_for_position(point(local.x.max(px(0.0)), rel_y), line_height)
                {
                    Ok(idx) | Err(idx) => idx,
                };
                return (starts.get(i).copied().unwrap_or(0) + col).min(self.content.len());
            }
            para_y += para_h;
        }
        self.content.len()
    }

    pub(super) fn move_vertically(&mut self, up: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let (line, col) = self.line_col(cursor);
        if let Some(lines) = self.last_layout.as_ref() {
            if let Some(w) = lines.get(line) {
                let line_height = self.last_line_height;
                let para_top: Pixels = lines[..line]
                    .iter()
                    .map(|p| line_height * (p.wrap_boundaries.len() + 1) as f32)
                    .fold(px(0.0), |a, b| a + b);
                let total_h: Pixels = lines
                    .iter()
                    .map(|p| line_height * (p.wrap_boundaries.len() + 1) as f32)
                    .fold(px(0.0), |a, b| a + b);
                let pos = w
                    .position_for_index(col.min(w.len()), line_height)
                    .unwrap_or(point(px(0.0), px(0.0)));
                let target_abs_y = para_top
                    + pos.y
                    + line_height * 0.5
                    + if up { -line_height } else { line_height };
                if target_abs_y < px(0.0) || target_abs_y >= total_h {
                    return;
                }
                let local = point(pos.x, target_abs_y - self.last_scroll_y);
                let mut offset = self.wrapped_index_for_local(local, lines);
                while offset > 0 && !self.content.is_char_boundary(offset) {
                    offset -= 1;
                }
                self.move_to(offset, cx);
                return;
            }
        }
        let starts = self.line_starts();
        let target = if up {
            line.saturating_sub(1)
        } else {
            (line + 1).min(starts.len() - 1)
        };
        if target == line {
            return;
        }
        let mut offset = starts[target] + col.min(self.line_len(target));
        while offset > 0 && !self.content.is_char_boundary(offset) {
            offset -= 1;
        }
        self.move_to(offset, cx);
    }

    pub(super) fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(lines)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return self.content.len();
        };
        let Some(local) = bounds.localize(&position) else {
            return self.content.len();
        };
        self.wrapped_index_for_local(local, lines)
    }
}

impl EntityInputHandler for ChatView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.shell.active_modal.is_open() {
            let (value, _, _) = self.modal_text_state()?;
            let range = self.modal_range_from_utf16(&range_utf16)?;
            actual_range.replace(self.modal_range_to_utf16(&range)?);
            return value.get(range).map(str::to_string);
        }
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self.shell.active_modal.is_open() {
            let (value, cursor, anchor) = self.modal_text_state()?;
            let range = crate::ui::modals::text_input::selected_range(&value, cursor, anchor);
            let range = self.modal_range_to_utf16(&range)?;
            return Some(UTF16Selection {
                range,
                reversed: cursor < anchor,
            });
        }
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        if self.shell.active_modal.is_open() {
            return self
                .modal_marked_range
                .as_ref()
                .and_then(|range| self.modal_range_to_utf16(range));
        }
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        if self.shell.active_modal.is_open() {
            self.abort_modal_ime();
        }
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            let Some((value, cursor, anchor)) = self.modal_text_state() else {
                return;
            };
            let range = self
                .modal_marked_range
                .clone()
                .or_else(|| {
                    range_utf16
                        .as_ref()
                        .and_then(|range| self.modal_range_from_utf16(range))
                })
                .unwrap_or_else(|| {
                    crate::ui::modals::text_input::selected_range(&value, cursor, anchor)
                });
            let composing = self.modal_ime_snapshot.is_some();
            if !composing && value.get(range.clone()) != Some(new_text) {
                self.record_modal_edit(if range.is_empty() {
                    TextEditKind::Insert
                } else {
                    TextEditKind::Replace
                });
            }
            self.modal_replace_range(range, new_text);
            self.modal_marked_range = None;
            self.modal_ime_snapshot = None;
            self.sync_model_picker_loads(cx);
            cx.notify();
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            if !new_text.is_empty() {
                self.notebooks_workspace.insert_text(new_text);
                cx.notify();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if self.extensions_page.accepts_text_edit() {
                self.extensions_page.push_char(new_text);
                cx.notify();
            }
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if !new_text.is_empty() {
                self.cloud_tasks.insert_text(new_text);
                cx.notify();
            }
            return;
        }
        if self.find.is_open() {
            // IME composition and programmatic edits bypass keydown routing;
            // send their text into the find query instead of the composer.
            for ch in new_text.chars() {
                self.find.push_char(ch);
            }
            self.refresh_find(cx);
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if self.content.get(range.clone()) != Some(new_text) {
            self.record_composer_edit(&range, new_text);
        }
        self.content =
            self.content[0..range.start].to_owned() + new_text + &self.content[range.end..];
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.slash_selected = 0;
        self.marked_range.take();
        self.sync_draft(true, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            let Some((value, cursor, anchor)) = self.modal_text_state() else {
                return;
            };
            let credential_edit = matches!(
                &self.shell.active_modal,
                ActiveModal::Extensions(modal) if modal.editing_credential() || modal.editing_mcp_server()
            );
            if self.modal_ime_snapshot.is_none() {
                self.record_modal_edit(TextEditKind::Replace);
                if !credential_edit {
                    self.modal_ime_snapshot = Some(self.shell.active_modal.clone());
                    self.modal_undo_break = true;
                }
            }
            let range = self
                .modal_marked_range
                .clone()
                .or_else(|| {
                    range_utf16
                        .as_ref()
                        .and_then(|range| self.modal_range_from_utf16(range))
                })
                .unwrap_or_else(|| {
                    crate::ui::modals::text_input::selected_range(&value, cursor, anchor)
                });
            if !self.modal_replace_range(range.clone(), new_text) {
                self.abort_modal_ime();
                return;
            }
            self.modal_marked_range =
                (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
            let selected = new_selected_range_utf16
                .as_ref()
                .map(|selection| {
                    let convert = |offset: usize| {
                        let mut utf8_offset = 0;
                        let mut utf16_offset = 0;
                        for ch in new_text.chars() {
                            if utf16_offset >= offset {
                                break;
                            }
                            utf16_offset += ch.len_utf16();
                            utf8_offset += ch.len_utf8();
                        }
                        utf8_offset
                    };
                    range.start + convert(selection.start)..range.start + convert(selection.end)
                })
                .unwrap_or_else(|| {
                    self.modal_marked_range
                        .clone()
                        .unwrap_or(range.start..range.start)
                });
            self.modal_select_range(selected);
            cx.notify();
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if self.content.get(range.clone()) != Some(new_text) {
            self.record_composer_edit(&range, new_text);
        }
        self.content =
            self.content[0..range.start].to_owned() + new_text + &self.content[range.end..];
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .map(|new_range| new_range.start + range.start..new_range.end + range.end)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.sync_draft(true, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let lines = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (line, col) = self.line_col(range.start);
        let shaped = lines.get(line)?;
        let para_top: Pixels = lines[..line]
            .iter()
            .map(|w| self.last_line_height * (w.wrap_boundaries.len() + 1) as f32)
            .fold(px(0.0), |a, b| a + b);
        let pos = shaped
            .position_for_index(col.min(shaped.len()), self.last_line_height)
            .unwrap_or(point(px(0.0), px(0.0)));
        Some(Bounds::new(
            point(
                bounds.left() + pos.x,
                bounds.top() + para_top + pos.y - self.last_scroll_y,
            ),
            size(px(1.0), self.last_line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let lines = self.last_layout.as_ref()?;
        let local = bounds.localize(&point)?;
        let utf8_index = self.wrapped_index_for_local(local, lines);
        Some(self.offset_to_utf16(utf8_index))
    }
}

// ----------------------------------------------------------------------
// Multiline composer element (registers the platform input handler on paint)
// ----------------------------------------------------------------------

/// Composer variants: the Start screen glow card (640px, no context bar) and
/// the Session footer (560px card over the context bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ComposerVariant {
    Home,
    Session,
}

pub(super) struct ComposerElement {
    pub(super) view: Entity<ChatView>,
    /// Placeholder shown while the buffer is empty (Start vs Session wording).
    pub(super) placeholder: String,
}

pub(super) struct ComposerPrepaint {
    lines: Vec<WrappedLine>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    line_height: Pixels,
    scroll_y: Pixels,
}

fn shape_composer_lines(
    display_text: &str,
    marked_range: Option<&Range<usize>>,
    font: &Font,
    font_size: Pixels,
    text_color: Hsla,
    wrap_width: Pixels,
    window: &mut Window,
) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    for line_text in display_text.split('\n') {
        let runs = if line_text.is_empty() {
            Vec::new()
        } else {
            let base = TextRun {
                len: line_text.len(),
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            line_runs(line_text.len(), line_start, marked_range, &base)
        };
        let shaped = window
            .text_system()
            .shape_text(
                line_text.to_string().into(),
                font_size,
                &runs,
                Some(wrap_width),
                None,
            )
            .ok()
            .and_then(|mut v| (!v.is_empty()).then(|| v.swap_remove(0)))
            .unwrap_or_default();
        lines.push(shaped);
        line_start += line_text.len() + 1;
    }
    lines
}

impl IntoElement for ComposerElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

fn line_runs(
    line_len: usize,
    line_start: usize,
    marked: Option<&Range<usize>>,
    base: &TextRun,
) -> Vec<TextRun> {
    let Some(marked) = marked else {
        return vec![TextRun {
            len: line_len,
            ..base.clone()
        }];
    };
    let line_end = line_start + line_len;
    let start = marked.start.max(line_start);
    let end = marked.end.min(line_end);
    if start >= end {
        return vec![TextRun {
            len: line_len,
            ..base.clone()
        }];
    }
    vec![
        TextRun {
            len: start - line_start,
            ..base.clone()
        },
        TextRun {
            len: end - start,
            underline: Some(UnderlineStyle {
                color: Some(base.color),
                thickness: px(1.0),
                wavy: false,
            }),
            ..base.clone()
        },
        TextRun {
            len: line_end - end,
            ..base.clone()
        },
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect()
}

impl Element for ComposerElement {
    type RequestLayoutState = ();
    type PrepaintState = ComposerPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: Size {
                width: relative(1.).into(),
                height: Length::Auto,
            },
            ..Default::default()
        };
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let font = text_style.font();
        let text_color = text_style.color;
        let view = self.view.clone();
        let placeholder = self.placeholder.clone();
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, cx| {
                let (content, marked, last_w) = {
                    let view_ref = view.read(cx);
                    (
                        view_ref.content.clone(),
                        view_ref.marked_range.clone(),
                        view_ref
                            .last_bounds
                            .map(|b| b.size.width)
                            .filter(|w| *w > px(10.0)),
                    )
                };
                let default_inner_w =
                    px(crate::ui::feed::FEED_COLUMN_WIDTH
                        - 2.0 * crate::ui::composer::CARD_PADDING_X);
                let avail_w = known_dimensions
                    .width
                    .or(match available_space.width {
                        AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .or(last_w)
                    .filter(|w| *w > px(10.0))
                    .unwrap_or(default_inner_w);
                let wrap_width = (avail_w - px(2.0)).max(px(40.0));
                let display_text = if content.is_empty() {
                    placeholder.clone()
                } else {
                    content
                };
                let lines = shape_composer_lines(
                    &display_text,
                    marked.as_ref(),
                    &font,
                    font_size,
                    text_color,
                    wrap_width,
                    window,
                );
                let total_lines: usize = lines
                    .iter()
                    .map(|w| w.wrap_boundaries.len() + 1)
                    .sum::<usize>()
                    .clamp(1, 5);
                // `style.size.width = relative(1.)` already sizes this element to its
                // parent's width; returning `avail_w` here would feed transient or
                // fallback widths back into Taffy as a minimum intrinsic width.
                size(
                    known_dimensions.width.unwrap_or(px(0.0)),
                    line_height * total_lines as f32,
                )
            },
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let view = self.view.read(cx);
        let content = view.content.clone();
        let selected_range = view.selected_range.clone();
        let cursor = view.cursor_offset();
        let marked_range = view.marked_range.clone();
        let placeholder = self.placeholder.clone();
        let theme = HermesTheme::get(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let wrap_width = (bounds.size.width - px(2.0)).max(px(40.0));

        let (display_text, text_color) = if content.is_empty() {
            // Mockup placeholder tone (#858585).
            (placeholder, theme.mockup_text_dim.into())
        } else {
            (content.clone(), style.color)
        };

        let font = style.font();
        let lines = shape_composer_lines(
            &display_text,
            marked_range.as_ref(),
            &font,
            font_size,
            text_color,
            wrap_width,
            window,
        );

        let mut selections = Vec::new();
        let mut cursor_pos: Option<Point<Pixels>> = None;
        let mut cursor_rel_y = px(0.0);
        let mut start = 0usize;
        let mut para_top = px(0.0);
        for shaped in &lines {
            let line_end = start + shaped.len();
            let para_h = line_height * (shaped.wrap_boundaries.len() + 1) as f32;
            if selected_range.is_empty() {
                if cursor >= start && cursor <= line_end {
                    let pos = shaped
                        .position_for_index(cursor - start, line_height)
                        .unwrap_or(point(px(0.0), px(0.0)));
                    cursor_rel_y = para_top + pos.y;
                    cursor_pos = Some(point(bounds.left() + pos.x, bounds.top() + cursor_rel_y));
                }
            } else {
                let sel_start = selected_range.start.max(start);
                let sel_end = selected_range.end.min(line_end);
                if sel_start < sel_end {
                    let local_s0 = sel_start - start;
                    let local_s1 = sel_end - start;
                    let mut boundaries = Vec::with_capacity(shaped.wrap_boundaries.len() + 2);
                    boundaries.push(0usize);
                    for b in &shaped.wrap_boundaries {
                        let glyph_ix =
                            shaped.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index;
                        boundaries.push(glyph_ix);
                    }
                    boundaries.push(shaped.len());
                    for (sub_ix, win) in boundaries.windows(2).enumerate() {
                        let sub_start = win[0];
                        let sub_end = win[1];
                        if local_s0 < sub_end && local_s1 > sub_start {
                            let s0 = local_s0.max(sub_start);
                            let s1 = local_s1.min(sub_end);
                            let base_x = shaped.unwrapped_layout.x_for_index(sub_start);
                            let x0 = shaped.unwrapped_layout.x_for_index(s0) - base_x;
                            let x1 = shaped.unwrapped_layout.x_for_index(s1) - base_x;
                            let y = bounds.top() + para_top + line_height * sub_ix as f32;
                            selections.push(fill(
                                Bounds::from_corners(
                                    point(bounds.left() + x0, y),
                                    point(bounds.left() + x1, y + line_height),
                                ),
                                theme.selection_tint(),
                            ));
                        }
                    }
                }
            }
            start = line_end + 1;
            para_top += para_h;
        }

        let scroll_y = if bounds.size.height > px(0.0) {
            (cursor_rel_y + line_height - bounds.size.height).max(px(0.0))
        } else {
            px(0.0)
        };

        let cursor_quad = cursor_pos.map(|p| {
            fill(
                Bounds::new(point(p.x, p.y - scroll_y), size(px(2.0), line_height)),
                theme.accent_blue(),
            )
        });
        if scroll_y > px(0.0) {
            for sel in &mut selections {
                sel.bounds.origin.y -= scroll_y;
            }
        }

        ComposerPrepaint {
            lines,
            cursor: cursor_quad,
            selections,
            line_height,
            scroll_y,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );

        let scroll_y = prepaint.scroll_y;
        let line_height = prepaint.line_height;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in prepaint.selections.drain(..) {
                window.paint_quad(selection);
            }
            let mut para_top = px(0.0);
            for line in &prepaint.lines {
                let para_h = line_height * (line.wrap_boundaries.len() + 1) as f32;
                let _ = line.paint(
                    point(bounds.left(), bounds.top() + para_top - scroll_y),
                    line_height,
                    TextAlign::Left,
                    Some(bounds),
                    window,
                    cx,
                );
                para_top += para_h;
            }
            if focus_handle.is_focused(window) {
                if let Some(cursor) = prepaint.cursor.take() {
                    window.paint_quad(cursor);
                }
            }
        });

        let lines = std::mem::take(&mut prepaint.lines);
        self.view.update(cx, |view, _cx| {
            view.last_layout = Some(lines);
            view.last_bounds = Some(bounds);
            view.last_line_height = line_height;
            view.last_scroll_y = scroll_y;
        });
    }
}

pub(super) const MAX_ATTACHMENT_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AttachmentBatchResult {
    pub(super) accepted: Vec<String>,
    pub(super) duplicates: usize,
    pub(super) rejected: Vec<String>,
}

fn canonical_or_raw(path: &std::path::Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

pub(super) fn classify_attachment_paths(
    paths: &[std::path::PathBuf],
    existing: &[String],
    max_bytes: u64,
) -> AttachmentBatchResult {
    let mut seen: std::collections::HashSet<String> = existing
        .iter()
        .map(|raw| canonical_or_raw(std::path::Path::new(raw)))
        .collect();
    let mut out = AttachmentBatchResult::default();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(_) => {
                out.rejected
                    .push(format!("{name} (file not found or unreadable)"));
                continue;
            }
        };
        if meta.is_dir() {
            out.rejected
                .push(format!("{name} (folders cannot be attached)"));
            continue;
        }
        if !meta.is_file() {
            out.rejected.push(format!("{name} (unsupported item type)"));
            continue;
        }
        if meta.len() > max_bytes {
            let max_mib = (max_bytes / (1024 * 1024)).max(1);
            out.rejected
                .push(format!("{name} (exceeds {max_mib} MiB limit)"));
            continue;
        }
        let key = canonical_or_raw(path);
        if !seen.insert(key) {
            out.duplicates += 1;
            continue;
        }
        out.accepted.push(path.to_string_lossy().to_string());
    }
    out
}

#[cfg(test)]
mod attachment_validation_tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn validates_dedupes_and_reports_specific_rejection_reasons() {
        let dir = tempfile::tempdir().unwrap();
        let subdir = dir.path().join("folder");
        std::fs::create_dir_all(&subdir).unwrap();
        let small = dir.path().join("notes.txt");
        std::fs::write(&small, b"hello").unwrap();
        let large = dir.path().join("huge.bin");
        std::fs::write(&large, vec![b'x'; 2048]).unwrap();
        let missing = dir.path().join("ghost.txt");

        let batch = classify_attachment_paths(
            &[small.clone(), small.clone(), subdir, large, missing],
            &[],
            1024,
        );
        assert_eq!(batch.accepted, vec![small.to_string_lossy().to_string()]);
        assert_eq!(batch.duplicates, 1);
        assert_eq!(batch.rejected.len(), 3);
        assert!(batch.rejected[0].contains("folders cannot be attached"));
        assert!(batch.rejected[1].contains("exceeds"));
        assert!(batch.rejected[2].contains("not found or unreadable"));
    }
}
