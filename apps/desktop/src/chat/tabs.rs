use super::*;

#[derive(Clone)]
struct DraggedTab {
    index: usize,
    title: String,
    bg: Rgba,
    border: Rgba,
    text: Rgba,
}

struct DraggedTabPreview {
    title: String,
    bg: Rgba,
    border: Rgba,
    text: Rgba,
}

impl Render for DraggedTabPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = HermesTheme::get(cx);
        div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(7.0))
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .shadow_md()
            .text_size(theme.font(12.0))
            .text_color(self.text)
            .child(self.title.clone())
    }
}

impl ChatView {
    pub(super) fn open_new_tab(&mut self, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        self.clear_feature_overlays(cx);
        self.begin_session_navigation();
        self.clear_session_transition(cx);
        self.save_active_session();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let insert_at = if self.tabs.is_empty() {
            0
        } else {
            (self.active_tab_index + 1).min(self.tabs.len())
        };
        self.tabs.insert(
            insert_at,
            BrowserTab::NewTab {
                id,
                harness_id: self.harness.active_id().as_str().to_string(),
            },
        );
        self.active_tab_index = insert_at;
        self.sync_tab_preferences();
        self.reset_home_surface(cx);
    }

    pub(super) fn sync_tab_preferences(&mut self) {
        self.preferences.open_tabs = self
            .tabs
            .iter()
            .map(|tab| match tab {
                BrowserTab::Session { session_id } => crate::preferences::SavedTab::Session {
                    session_id: session_id.clone(),
                },
                BrowserTab::NewTab { harness_id, .. } => crate::preferences::SavedTab::NewTab {
                    harness_id: harness_id.clone(),
                },
            })
            .collect();
        self.preferences.active_tab = self.active_tab_index;
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save open tab state: {error}");
        }
    }

    pub(super) fn reorder_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if self.active_tab_index == from {
            self.active_tab_index = to;
        } else if from < self.active_tab_index && to >= self.active_tab_index {
            self.active_tab_index -= 1;
        } else if from > self.active_tab_index && to <= self.active_tab_index {
            self.active_tab_index += 1;
        }
        self.sync_tab_preferences();
        cx.notify();
    }

    pub(super) fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() || self.creating_session {
            return;
        }
        self.clear_feature_overlays(cx);
        match self.tabs[index].clone() {
            BrowserTab::Session { session_id } => {
                self.active_tab_index = index;
                self.unread_tabs.remove(&session_id);
                self.sync_tab_preferences();
                if self.shell.active_session_id.as_deref() == Some(session_id.as_str())
                    && self.show_home
                {
                    self.show_home = false;
                    cx.notify();
                } else {
                    self.switch_session(session_id, cx);
                }
            }
            BrowserTab::NewTab { harness_id, .. } => {
                if index == self.active_tab_index
                    && self.show_home
                    && self.shell.active_session_id.is_none()
                {
                    cx.notify();
                    return;
                }
                self.begin_session_navigation();
                self.clear_session_transition(cx);
                self.save_active_session();
                self.active_tab_index = index;
                self.sync_tab_preferences();
                self.activate_tab_harness(&harness_id, cx);
                self.reset_home_surface(cx);
            }
        }
        self.sync_tab_preferences();
    }

    pub(super) fn tab_has_active_work(&self, session_id: &str) -> bool {
        self.running_turns.contains(session_id)
            || self.pending_approvals_for_session(session_id) > 0
    }

    pub(super) fn close_other_tabs(&mut self, keep_index: usize, cx: &mut Context<Self>) {
        if keep_index >= self.tabs.len() || self.creating_session || self.tabs.len() <= 1 {
            return;
        }
        let busy = self.tabs.iter().enumerate().any(|(idx, tab)| {
            idx != keep_index
                && matches!(tab, BrowserTab::Session { session_id } if self.tab_has_active_work(session_id))
        });
        if busy {
            self.show_toast_info(
                "Finish or cancel running work before closing other tabs.",
                cx,
            );
            return;
        }
        let kept = self.tabs[keep_index].clone();
        let active_was_kept = keep_index == self.active_tab_index;
        if !active_was_kept {
            self.save_active_session();
        }
        let previous = std::mem::take(&mut self.tabs);
        for (idx, tab) in previous.into_iter().enumerate() {
            if idx != keep_index {
                self.closed_tabs.push(tab.clone());
                if let BrowserTab::Session { session_id } = tab {
                    self.unread_tabs.remove(&session_id);
                    // The old active session was snapshotted into `tab_sessions`
                    // above; move every closed session back to the LRU so no
                    // state is retained for a tab that no longer exists.
                    if let Some(state) = self.tab_sessions.remove(&session_id) {
                        self.sessions.put(session_id, state);
                    }
                }
            }
        }
        if self.closed_tabs.len() > 20 {
            let overflow = self.closed_tabs.len() - 20;
            self.closed_tabs.drain(..overflow);
        }
        self.tabs = vec![kept];
        self.active_tab_index = 0;
        self.sync_tab_preferences();
        if !active_was_kept {
            self.select_tab(0, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn close_tabs_to_right(&mut self, index: usize, cx: &mut Context<Self>) {
        if index + 1 >= self.tabs.len() || self.creating_session {
            return;
        }
        let busy = self.tabs[index + 1..].iter().any(|tab| {
            matches!(tab, BrowserTab::Session { session_id } if self.tab_has_active_work(session_id))
        });
        if busy {
            self.show_toast_info(
                "Finish or cancel running work before closing tabs to the right.",
                cx,
            );
            return;
        }
        let active_closed = self.active_tab_index > index;
        if active_closed {
            self.save_active_session();
        }
        let drained: Vec<BrowserTab> = self.tabs.drain((index + 1)..).collect();
        for tab in drained {
            self.closed_tabs.push(tab.clone());
            if let BrowserTab::Session { ref session_id } = tab {
                self.unread_tabs.remove(session_id);
                if let Some(state) = self.tab_sessions.remove(session_id) {
                    self.sessions.put(session_id.clone(), state);
                }
            }
        }
        if self.closed_tabs.len() > 20 {
            let overflow = self.closed_tabs.len() - 20;
            self.closed_tabs.drain(..overflow);
        }
        if active_closed {
            self.active_tab_index = index;
            self.sync_tab_preferences();
            self.select_tab(index, cx);
        } else {
            self.sync_tab_preferences();
            cx.notify();
        }
    }

    pub(super) fn request_close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(BrowserTab::Session { session_id }) = self.tabs.get(index) {
            let running_count = usize::from(self.running_turns.contains(session_id));
            let pending_approvals = self.pending_approvals_for_session(session_id);
            if running_count > 0 || pending_approvals > 0 {
                self.shell.open_confirm_close(CloseConfirmModal::new(
                    CloseConfirmTarget::CloseTab(index),
                    running_count,
                    pending_approvals,
                ));
                cx.notify();
                return;
            }
        }
        self.close_tab(index, cx);
    }

    pub(super) fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() || self.creating_session {
            return;
        }
        let was_active = index == self.active_tab_index;
        let removed = self.tabs.remove(index);
        self.closed_tabs.push(removed.clone());
        if self.closed_tabs.len() > 20 {
            let overflow = self.closed_tabs.len() - 20;
            self.closed_tabs.drain(..overflow);
        }
        if let BrowserTab::Session { ref session_id } = removed {
            self.unread_tabs.remove(session_id);
            if was_active {
                self.save_active_session();
            } else if let Some(state) = self.tab_sessions.remove(session_id) {
                self.sessions.put(session_id.clone(), state);
            }
        }
        if self.tabs.is_empty() {
            if !was_active {
                self.save_active_session();
            }
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(BrowserTab::NewTab {
                id,
                harness_id: self.harness.active_id().as_str().to_string(),
            });
            self.active_tab_index = 0;
            self.sync_tab_preferences();
            self.reset_home_surface(cx);
            return;
        }
        if index < self.active_tab_index {
            self.active_tab_index -= 1;
            self.sync_tab_preferences();
            cx.notify();
            return;
        }
        if !was_active {
            self.sync_tab_preferences();
            cx.notify();
            return;
        }
        let next_index = index.min(self.tabs.len() - 1);
        match self.tabs[next_index].clone() {
            BrowserTab::Session { session_id } => {
                self.active_tab_index = next_index;
                self.unread_tabs.remove(&session_id);
                self.switch_session(session_id, cx);
            }
            BrowserTab::NewTab { harness_id, .. } => {
                self.begin_session_navigation();
                self.clear_session_transition(cx);
                self.active_tab_index = next_index;
                self.activate_tab_harness(&harness_id, cx);
                self.reset_home_surface(cx);
            }
        }
    }

    pub(super) fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 {
            return;
        }
        let len = self.tabs.len() as isize;
        let target = (self.active_tab_index as isize + delta).rem_euclid(len) as usize;
        self.select_tab(target, cx);
    }

    pub(super) fn select_tab_slot(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let target = if slot >= 8 {
            self.tabs.len() - 1
        } else if slot < self.tabs.len() {
            slot
        } else {
            return;
        };
        self.select_tab(target, cx);
    }

    pub(super) fn reopen_closed_tab(&mut self, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        let Some(tab) = self.closed_tabs.pop() else {
            return;
        };
        self.clear_feature_overlays(cx);
        match tab {
            BrowserTab::Session { session_id } => {
                self.switch_session_tab(session_id, true, cx);
            }
            BrowserTab::NewTab { harness_id, .. } => {
                self.begin_session_navigation();
                self.clear_session_transition(cx);
                self.save_active_session();
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                let insert_at = if self.tabs.is_empty() {
                    0
                } else {
                    (self.active_tab_index + 1).min(self.tabs.len())
                };
                self.tabs.insert(
                    insert_at,
                    BrowserTab::NewTab {
                        id,
                        harness_id: harness_id.clone(),
                    },
                );
                self.active_tab_index = insert_at;
                self.sync_tab_preferences();
                self.activate_tab_harness(&harness_id, cx);
                self.reset_home_surface(cx);
            }
        }
    }

    pub(super) fn tab_has_unsaved_draft(&self, tab: &BrowserTab, is_active: bool) -> bool {
        match tab {
            BrowserTab::Session { session_id } => {
                if is_active && self.shell.active_session_id.as_deref() == Some(session_id) {
                    !self.content.trim().is_empty() || self.drafts.get(session_id).is_some()
                } else {
                    self.tab_sessions
                        .get(session_id)
                        .is_some_and(|state| !state.draft.trim().is_empty())
                        || self.drafts.get(session_id).is_some()
                }
            }
            BrowserTab::NewTab { .. } => {
                is_active && self.show_home && !self.content.trim().is_empty()
            }
        }
    }

    pub(super) fn session_has_pending_approval(&self, session_id: &str) -> bool {
        let matches_modal = |modal: &ActiveModal| match modal {
            ActiveModal::Approval(approval) => approval.session_id.as_deref() == Some(session_id),
            _ => false,
        };
        matches_modal(&self.shell.active_modal) || self.shell.modal_queue.iter().any(matches_modal)
    }

    pub(super) fn short_agent_label(name: &str) -> &str {
        if name.len() <= 8 {
            name
        } else {
            name.split_whitespace().next().unwrap_or(name)
        }
    }

    pub(super) fn toggle_tab_overview(&mut self, cx: &mut Context<Self>) {
        if self.show_tab_overview {
            self.show_tab_overview = false;
        } else {
            self.clear_feature_overlays(cx);
            self.show_tab_overview = true;
        }
        cx.notify();
    }

    pub(super) fn close_tab_overview(&mut self, cx: &mut Context<Self>) {
        if self.show_tab_overview {
            self.show_tab_overview = false;
            cx.notify();
        }
    }

    pub(super) fn tab_preview_text(&self, session_id: &str) -> (String, String) {
        let (feed, draft, model) = if self.shell.active_session_id.as_deref() == Some(session_id) {
            (
                &self.shell.feed,
                self.content.as_str(),
                self.current_model.as_str(),
            )
        } else if let Some(state) = self
            .tab_sessions
            .get(session_id)
            .or_else(|| self.sessions.peek(session_id))
        {
            (
                &state.feed,
                state.draft.as_str(),
                state.current_model.as_str(),
            )
        } else {
            return ("Click to open conversation".to_string(), String::new());
        };
        let preview = if !draft.trim().is_empty() {
            format!("Draft: {}", draft.trim())
        } else if let Some(last) = feed.messages.iter().rev().find_map(|m| match m.as_ref() {
            crate::ui::feed::MessageItem::User(card) if !card.content.trim().is_empty() => {
                Some(card.content.trim())
            }
            crate::ui::feed::MessageItem::Assistant(view) if !view.content.trim().is_empty() => {
                Some(view.content.trim())
            }
            crate::ui::feed::MessageItem::SystemNotice(text) if !text.trim().is_empty() => {
                Some(text.trim())
            }
            _ => None,
        }) {
            last.to_string()
        } else {
            "Empty conversation".to_string()
        };
        let snippet: String = preview.chars().take(160).collect();
        let snippet = if preview.chars().count() > 160 {
            format!("{snippet}…")
        } else {
            snippet
        };
        (snippet, model.to_string())
    }

    pub(super) fn render_tab_overview(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let show_close =
            self.tabs.len() > 1 || matches!(self.tabs.first(), Some(BrowserTab::Session { .. }));
        let reduced_motion = motion::MotionSystem::is_reduced(cx);
        let tab_count_label = if self.tabs.len() == 1 {
            "1 tab".to_string()
        } else {
            format!("{} tabs", self.tabs.len())
        };

        let mut grid = div().w_full().flex().flex_row().flex_wrap().gap(px(16.0));

        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab_index;
            let (
                title,
                agent_id,
                agent_name,
                subtitle,
                preview_text,
                running,
                needs_approval,
                unread,
            ) = match tab {
                BrowserTab::Session { session_id } => {
                    let title = self
                        .shell
                        .sidebar
                        .session_list
                        .sessions
                        .iter()
                        .find(|s| s.id == *session_id)
                        .map(|s| s.title.clone())
                        .unwrap_or_else(|| "New thread".to_string());
                    let adapter = self.harness.adapter_for_session(session_id);
                    let inst = adapter.instance();
                    let (preview, model) = self.tab_preview_text(session_id);
                    let subtitle = if model.is_empty() {
                        inst.name.clone()
                    } else {
                        format!("{} · {}", inst.name, model)
                    };
                    (
                        title,
                        inst.id.as_str().to_string(),
                        inst.name.clone(),
                        subtitle,
                        preview,
                        self.running_turns.contains(session_id),
                        self.session_has_pending_approval(session_id),
                        self.unread_tabs.contains(session_id),
                    )
                }
                BrowserTab::NewTab { harness_id, .. } => {
                    let inst = self
                        .harness
                        .adapter_for_instance(&hex_harness::HarnessInstanceId::new(harness_id))
                        .map(|a| a.instance().clone());
                    let (kind, id_str, name) = inst
                        .map(|i| (i.kind, i.id.as_str().to_string(), i.name))
                        .unwrap_or((
                            hex_harness::HarnessKind::Hex,
                            "hex".to_string(),
                            "HEX Agent".to_string(),
                        ));
                    let title = if kind == hex_harness::HarnessKind::Hex {
                        "New chat".to_string()
                    } else {
                        format!("New · {}", Self::short_agent_label(&name))
                    };
                    (
                        title,
                        id_str,
                        name.clone(),
                        name,
                        "Start a new conversation".to_string(),
                        false,
                        false,
                        false,
                    )
                }
            };

            let status_indicator: AnyElement = if running {
                if reduced_motion {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font(11.0))
                        .text_color(theme.accent_blue)
                        .child(motion::spinner_frame(Duration::ZERO).to_string())
                        .into_any_element()
                } else {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font(11.0))
                        .text_color(theme.accent_blue)
                        .with_animation(
                            SharedString::from(format!("overview_spin_{idx}")),
                            Animation::new(motion::SPIN_PERIOD).repeat(),
                            |el, phase| {
                                let elapsed = Duration::from_secs_f32(
                                    phase * motion::SPIN_PERIOD.as_secs_f32(),
                                );
                                el.child(motion::spinner_frame(elapsed).to_string())
                            },
                        )
                        .into_any_element()
                }
            } else if needs_approval {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.5)).rounded_full().bg(theme.warning_amber))
                    .into_any_element()
            } else if unread {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.5)).rounded_full().bg(theme.accent_blue))
                    .into_any_element()
            } else {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::render_agent_brand_icon(
                        &agent_id,
                        &agent_name,
                        theme,
                        13.0,
                        !is_active,
                    ))
                    .into_any_element()
            };

            let mut header_row = div()
                .h(px(34.0))
                .px(px(10.0))
                .border_b_1()
                .border_color(theme.mockup_border)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0));

            if show_close {
                header_row = header_row.child(
                    div()
                        .id(SharedString::from(format!("tab_overview_close_{idx}")))
                        .debug_selector(move || format!("tab_overview_close_{idx}"))
                        .flex_none()
                        .size(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme.mockup_text_dim)
                        .hover(|s| {
                            s.bg(theme.mockup_pill_hover)
                                .text_color(theme.mockup_text_bright)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.request_close_tab(idx, cx);
                        }))
                        .child(crate::ui::icon_svg("x", 11.0)),
                );
            }

            header_row = header_row.child(status_indicator).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_active {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text
                    })
                    .child(title),
            );

            let card = div()
                .id(SharedString::from(format!("tab_overview_card_{idx}")))
                .debug_selector(move || format!("tab_overview_card_{idx}"))
                .w(px(272.0))
                .h(px(168.0))
                .rounded(px(12.0))
                .border_1()
                .flex()
                .flex_col()
                .overflow_hidden()
                .cursor_pointer()
                .when(is_active, |el| {
                    el.bg(theme.mockup_surface)
                        .border_color(theme.mockup_accent_border)
                })
                .when(!is_active, |el| {
                    el.bg(theme.mockup_sidebar)
                        .border_color(theme.mockup_border)
                        .hover(|s| {
                            s.bg(theme.mockup_surface)
                                .border_color(theme.mockup_border_strong)
                        })
                })
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.request_close_tab(idx, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_tab_context_menu(idx, event.position, cx);
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_tab(idx, cx);
                }))
                .child(header_row)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .p(px(12.0))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .overflow_hidden()
                                .text_size(theme.font(12.0))
                                .line_height(px(17.0))
                                .text_color(theme.mockup_text_muted)
                                .child(preview_text),
                        )
                        .child(
                            div()
                                .pt(px(8.0))
                                .truncate()
                                .text_size(theme.font(11.0))
                                .text_color(theme.mockup_text_dim)
                                .child(subtitle),
                        ),
                );

            grid = grid.child(card);
        }

        let new_tab_card = div()
            .id("tab_overview_new_tab")
            .debug_selector(|| "tab_overview_new_tab".to_string())
            .w(px(272.0))
            .h(px(168.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_sidebar)
            .hover(|s| {
                s.bg(theme.mockup_surface)
                    .border_color(theme.mockup_border_strong)
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(text_tooltip(crate::shortcuts::with_fixed_hint(
                "New tab",
                "secondary-t",
            )))
            .on_click(cx.listener(|this, _, _, cx| this.open_new_tab(cx)))
            .child(crate::ui::icon_svg("plus", 28.0).text_color(theme.mockup_text_muted));
        grid = grid.child(new_tab_card);

        div()
            .debug_selector(|| "tab_overview_view".to_string())
            .flex_1()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.mockup_body)
            .track_focus(&self.focus_handle)
            .child(
                div()
                    .w_full()
                    .px(px(28.0))
                    .pt(px(20.0))
                    .pb(px(16.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(theme.font(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .child("Tab Overview"),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(theme.mockup_pill)
                                    .text_size(theme.font(11.5))
                                    .text_color(theme.mockup_text_dim)
                                    .child(tab_count_label),
                            ),
                    )
                    .child(
                        div()
                            .id("tab_overview_done")
                            .debug_selector(|| "tab_overview_done".to_string())
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme.mockup_border)
                            .bg(theme.mockup_surface)
                            .hover(|s| {
                                s.bg(theme.mockup_pill_hover)
                                    .border_color(theme.mockup_border_strong)
                            })
                            .cursor_pointer()
                            .text_size(theme.font(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_tab_overview(cx);
                            }))
                            .child("Done"),
                    ),
            )
            .child(
                div()
                    .id("tab_overview_grid")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(28.0))
                    .pb(px(28.0))
                    .child(grid),
            )
    }

    pub(super) fn render_tab_strip(
        &self,
        theme: &HermesTheme,
        drag_selector: &'static str,
        shell_bg: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let progress =
            motion::MotionSystem::value(cx, self.tab_strip_motion_key(cx)).clamp(0.0, 1.0);
        let should_show = self.tabs.len() > 1 && !self.show_tab_overview;
        if !should_show && progress <= 0.01 {
            return div()
                .id("browser_tab_strip_empty")
                .debug_selector(|| "browser_tab_strip".to_string())
                .flex_1()
                .h_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .child(
                    platform::titlebar_drag_region(drag_selector)
                        .flex_1()
                        .h_full(),
                );
        }
        let show_close =
            self.tabs.len() > 1 || matches!(self.tabs.first(), Some(BrowserTab::Session { .. }));
        let reduced_motion = motion::MotionSystem::is_reduced(cx);
        let mut row = div()
            .id("browser_tab_strip")
            .debug_selector(|| "browser_tab_strip".to_string())
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_end()
            .gap(px(2.0))
            .pl(px(TAB_FLARE + 2.0))
            .pr(px(4.0))
            .overflow_hidden()
            .opacity(progress)
            .mt(px((1.0 - progress) * -6.0))
            .overflow_scroll();

        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab_index
                && !self.show_teams
                && !self.show_notebooks
                && !self.show_extensions
                && !self.show_tasks;
            let has_draft = self.tab_has_unsaved_draft(tab, is_active);
            let (
                title,
                agent_id,
                agent_name,
                agent_tag,
                running,
                needs_approval,
                unread,
                tooltip_text,
            ) = match tab {
                BrowserTab::Session { session_id } => {
                    let title = self
                        .shell
                        .sidebar
                        .session_list
                        .sessions
                        .iter()
                        .find(|s| s.id == *session_id)
                        .map(|s| s.title.clone())
                        .unwrap_or_else(|| "New thread".to_string());
                    let adapter = self.harness.adapter_for_session(session_id);
                    let inst = adapter.instance();
                    let tag = (inst.kind != hex_harness::HarnessKind::Hex)
                        .then(|| Self::short_agent_label(&inst.name).to_string());
                    let tip = format!("{} · {}", title, inst.name);
                    (
                        title,
                        inst.id.as_str().to_string(),
                        inst.name.clone(),
                        tag,
                        self.running_turns.contains(session_id),
                        self.session_has_pending_approval(session_id),
                        self.unread_tabs.contains(session_id),
                        tip,
                    )
                }
                BrowserTab::NewTab { harness_id, .. } => {
                    let inst = self
                        .harness
                        .adapter_for_instance(&hex_harness::HarnessInstanceId::new(harness_id))
                        .map(|a| a.instance().clone());
                    let (kind, id_str, name) = inst
                        .map(|i| (i.kind, i.id.as_str().to_string(), i.name))
                        .unwrap_or((
                            hex_harness::HarnessKind::Hex,
                            "hex".to_string(),
                            "HEX Agent".to_string(),
                        ));
                    let title = if kind == hex_harness::HarnessKind::Hex {
                        "New chat".to_string()
                    } else {
                        format!("New · {}", Self::short_agent_label(&name))
                    };
                    (
                        title,
                        id_str,
                        name.clone(),
                        None,
                        false,
                        false,
                        false,
                        format!("New tab · {name}"),
                    )
                }
            };

            let status_indicator: AnyElement = if running {
                if reduced_motion {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font(11.0))
                        .text_color(theme.accent_blue)
                        .child(motion::spinner_frame(Duration::ZERO).to_string())
                        .into_any_element()
                } else {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font(11.0))
                        .text_color(theme.accent_blue)
                        .with_animation(
                            SharedString::from(format!("tab_spin_{idx}")),
                            Animation::new(motion::SPIN_PERIOD).repeat(),
                            |el, phase| {
                                let elapsed = Duration::from_secs_f32(
                                    phase * motion::SPIN_PERIOD.as_secs_f32(),
                                );
                                el.child(motion::spinner_frame(elapsed).to_string())
                            },
                        )
                        .into_any_element()
                }
            } else if needs_approval {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.5)).rounded_full().bg(theme.warning_amber))
                    .into_any_element()
            } else if unread {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.5)).rounded_full().bg(theme.accent_blue))
                    .into_any_element()
            } else {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::render_agent_brand_icon(
                        &agent_id,
                        &agent_name,
                        theme,
                        12.5,
                        !is_active,
                    ))
                    .into_any_element()
            };

            let drag_title = title.clone();
            let drag_accent = theme.accent_blue;
            let mut tab_el = div()
                .id(SharedString::from(format!("browser_tab_{idx}")))
                .debug_selector(move || format!("browser_tab_{idx}"))
                .size_full()
                .px(px(12.0))
                .rounded_t(px(TAB_RADIUS))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .overflow_hidden()
                .tooltip(text_tooltip(tooltip_text))
                .on_drag(
                    DraggedTab {
                        index: idx,
                        title: drag_title,
                        bg: theme.mockup_surface,
                        border: theme.mockup_border_strong,
                        text: theme.mockup_text_bright,
                    },
                    |dragged, _offset, _window, cx| {
                        cx.new(|_| DraggedTabPreview {
                            title: dragged.title.clone(),
                            bg: dragged.bg,
                            border: dragged.border,
                            text: dragged.text,
                        })
                    },
                )
                .drag_over::<DraggedTab>(move |style, _, _, _| style.border_color(drag_accent))
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                    this.reorder_tab(dragged.index, idx, cx);
                }))
                .when(is_active, |el| {
                    // Same fill as the workspace card: the tab is the card's top.
                    el.bg(theme.mockup_canvas)
                        .text_color(theme.mockup_text_bright)
                })
                .when(!is_active, |el| {
                    el.text_color(theme.mockup_text_muted)
                        .hover(|s| s.bg(theme.mockup_row_hover).text_color(theme.mockup_text))
                })
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.request_close_tab(idx, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_tab_context_menu(idx, event.position, cx);
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_tab(idx, cx);
                }))
                .child(status_indicator)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(12.0))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(title),
                )
                .when(has_draft, |el| {
                    el.child(
                        div()
                            .debug_selector(move || format!("browser_tab_draft_{idx}"))
                            .flex_none()
                            .size(px(5.0))
                            .rounded_full()
                            .bg(theme.mockup_text_dim),
                    )
                });

            if let Some(tag) = agent_tag {
                tab_el = tab_el.child(
                    div()
                        .flex_none()
                        .px(px(4.5))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme.mockup_pill)
                        .text_size(theme.font(9.5))
                        .text_color(theme.mockup_text_dim)
                        .child(tag),
                );
            }

            if show_close {
                tab_el = tab_el.child(
                    div()
                        .id(SharedString::from(format!("browser_tab_close_{idx}")))
                        .debug_selector(move || format!("browser_tab_close_{idx}"))
                        .flex_none()
                        .size(px(16.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme.mockup_text_dim)
                        .hover(|s| {
                            s.bg(theme.mockup_pill_hover)
                                .text_color(theme.mockup_text_bright)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.request_close_tab(idx, cx);
                        }))
                        .child(crate::ui::icon_svg("x", 10.5)),
                );
            }

            let mut slot = div()
                .relative()
                .flex_1()
                .min_w(px(72.0))
                .max_w(px(200.0))
                .h(px(TAB_HEIGHT))
                .child(tab_el);
            if is_active {
                slot = slot
                    .child(tab_flare(theme.mockup_canvas, shell_bg, true))
                    .child(tab_flare(theme.mockup_canvas, shell_bg, false));
            }
            row = row.child(slot);
        }

        if self.tabs.len() > 6 {
            row = row.child(
                div()
                    .id("browser_tab_overflow")
                    .debug_selector(|| "browser_tab_overflow".to_string())
                    .flex_none()
                    .size(px(26.0))
                    .rounded(px(7.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.mockup_text_muted)
                    .cursor_pointer()
                    .tooltip(text_tooltip("Show all tabs"))
                    .hover(|s| {
                        s.bg(theme.mockup_row_hover)
                            .text_color(theme.mockup_text_bright)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_tab_overview(cx);
                    }))
                    .child(crate::ui::icon_svg("chevron-down", 13.0)),
            );
        }

        row.child(
            platform::titlebar_drag_region(drag_selector)
                .flex_1()
                .h_full()
                .min_w(px(28.0)),
        )
    }
}

/// Active-tab height; the titlebar is `HEADER_HEIGHT` tall and tabs sit on its
/// bottom edge so the active one runs straight into the card below.
const TAB_HEIGHT: f32 = 36.0;
/// Top-corner radius of a tab.
const TAB_RADIUS: f32 = 10.0;
/// Size of the concave flare joining the active tab to the card's top edge.
const TAB_FLARE: f32 = 10.0;

/// One inverted corner at the active tab's foot: a `card`-filled square with a
/// `shell`-filled quarter-round cut out, so the tab flares into the card the
/// way browser tabs do.
fn tab_flare(card: Rgba, shell: gpui::Hsla, left: bool) -> Div {
    let notch = div().size_full().bg(shell);
    let notch = if left {
        notch.rounded_br(px(TAB_FLARE))
    } else {
        notch.rounded_bl(px(TAB_FLARE))
    };
    let piece = div()
        .absolute()
        .bottom_0()
        .size(px(TAB_FLARE))
        .bg(card)
        .child(notch);
    if left {
        piece.left(px(-TAB_FLARE))
    } else {
        piece.right(px(-TAB_FLARE))
    }
}

/// Masks the four corners of a rounded card so content can't poke past them.
///
/// GPUI clips `overflow_hidden` children to a *rectangle*, and paints a div's
/// border after its children. A child with its own fill (a header bar, a
/// full-bleed surface) therefore paints square corners over the card's rounded
/// background, and the border arc then lands on top of that fill: the corners
/// look notched. Add these as the card's last children (the card must be
/// `relative`) to repaint `shell` outside each arc, after the content and
/// before the border.
pub(super) fn rounded_corner_masks(radius: f32, shell: gpui::Hsla) -> Vec<Div> {
    if radius < 0.5 {
        return Vec::new();
    }
    // A ring centred on the corner arc's centre: inner radius == `radius`, and
    // wide enough (>= radius * (sqrt2 - 1)) to reach the box corner.
    let ring = radius;
    let size = 2.0 * (radius + ring);
    [(false, false), (true, false), (false, true), (true, true)]
        .into_iter()
        .map(|(right, bottom)| {
            let mut cutout = div()
                .absolute()
                .size(px(size))
                .rounded(px(radius + ring))
                .border(px(ring))
                .border_color(shell);
            cutout = if right {
                cutout.right(px(-ring))
            } else {
                cutout.left(px(-ring))
            };
            cutout = if bottom {
                cutout.bottom(px(-ring))
            } else {
                cutout.top(px(-ring))
            };
            let mut corner = div()
                .absolute()
                .size(px(radius))
                .overflow_hidden()
                .child(cutout);
            corner = if right {
                corner.right_0()
            } else {
                corner.left_0()
            };
            if bottom {
                corner.bottom_0()
            } else {
                corner.top_0()
            }
        })
        .collect()
}
