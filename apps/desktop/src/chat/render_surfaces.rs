use super::*;

impl ChatView {
    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    pub(super) fn toggle_reasoning(
        &mut self,
        assistant_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, assistant)) =
            find_assistant_row_mut(&mut self.shell.feed, assistant_id)
        {
            if let Some(reasoning) = &mut assistant.reasoning {
                reasoning.toggle();
                motion::RevealMotion::for_identity(
                    cx.entity().entity_id(),
                    "reasoning_reveal",
                    &format!("reasoning_{assistant_id}"),
                )
                .set(window, cx, reasoning.is_expanded);
                self.feed_pending_splice_row = Some(row_idx);
                self.shell.feed.mark_changed();
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_tool_input(
        &mut self,
        assistant_id: &str,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, tool)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id)
            .and_then(|(row_idx, assistant)| {
                assistant
                    .tool_calls
                    .iter_mut()
                    .find(|tool| tool.call_id == call_id)
                    .map(|tool| (row_idx, tool))
            })
        {
            tool.toggle_input();
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "tool_reveal",
                &format!("{call_id}:input"),
            )
            .set(window, cx, tool.input_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    pub(super) fn toggle_tool_output(
        &mut self,
        assistant_id: &str,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, tool)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id)
            .and_then(|(row_idx, assistant)| {
                assistant
                    .tool_calls
                    .iter_mut()
                    .find(|tool| tool.call_id == call_id)
                    .map(|tool| (row_idx, tool))
            })
        {
            tool.toggle_output();
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "tool_reveal",
                &format!("{call_id}:output"),
            )
            .set(window, cx, tool.output_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    pub(super) fn toggle_work_group(
        &mut self,
        assistant_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, assistant)) =
            find_assistant_row_mut(&mut self.shell.feed, assistant_id)
        {
            assistant.toggle_work_group();
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "work_reveal",
                &format!("work_{assistant_id}"),
            )
            .set(window, cx, assistant.work_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    pub(super) fn toggle_work_step(
        &mut self,
        assistant_id: &str,
        step_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, assistant)) =
            find_assistant_row_mut(&mut self.shell.feed, assistant_id)
        {
            let expanded = assistant.toggle_work_step(step_index);
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "work_step_reveal",
                &format!("{assistant_id}:{step_index}"),
            )
            .set(window, cx, expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    /// Expands or collapses the Changes card on an assistant message (P4).
    pub(super) fn toggle_changes(
        &mut self,
        assistant_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, assistant)) =
            find_assistant_row_mut(&mut self.shell.feed, assistant_id)
        {
            assistant.changes_expanded = !assistant.changes_expanded;
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "changes_reveal",
                &format!("changes_{assistant_id}"),
            )
            .set(window, cx, assistant.changes_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    /// The gauge total for the action bar ("24.5k tokens"), or `None` while
    /// the gauge has not reported anything (the count is then hidden).
    pub(super) fn action_token_count(&self) -> Option<String> {
        let gauge = &self.shell.composer.token_gauge;
        if gauge.current_tokens == 0 {
            None
        } else {
            Some(format!(
                "{} tokens",
                format_token_number(gauge.current_tokens)
            ))
        }
    }

    /// Per-assistant handlers for the session feed: Copy, Retry, Changes,
    /// and the reasoning/tool disclosures. Built per render because they
    /// capture message state and the weak entity handle.
    pub(super) fn show_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.enqueue_toast(
            ToastItem {
                message: message.into(),
                severity: ToastSeverity::Success,
                action: None,
                dwell_ms: 3_200,
            },
            cx,
        );
    }

    #[allow(dead_code)]
    pub(super) fn show_toast_info(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.enqueue_toast(
            ToastItem {
                message: message.into(),
                severity: ToastSeverity::Info,
                action: None,
                dwell_ms: 3_200,
            },
            cx,
        );
    }

    /// Shows an error toast. Errors dwell longer so they can be read.
    pub(super) fn show_toast_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.enqueue_toast(
            ToastItem {
                message: message.into(),
                severity: ToastSeverity::Error,
                action: None,
                dwell_ms: 6_500,
            },
            cx,
        );
    }

    /// Shows a 5-second toast with an interactive Undo/action button.
    pub(super) fn show_undo_toast(
        &mut self,
        message: impl Into<String>,
        label: impl Into<String>,
        handler: Rc<dyn Fn(&mut ChatView, &mut Window, &mut Context<ChatView>)>,
        cx: &mut Context<Self>,
    ) {
        self.enqueue_toast(
            ToastItem {
                message: message.into(),
                severity: ToastSeverity::Info,
                action: Some(ToastAction {
                    label: label.into(),
                    handler,
                }),
                dwell_ms: 5_000,
            },
            cx,
        );
    }

    pub(super) fn dismiss_active_toast(&mut self, cx: &mut Context<Self>) {
        self.toast_generation = self.toast_generation.wrapping_add(1);
        self.toast_paused = false;
        if let Some(next) = self.toast_queue.pop_front() {
            self.activate_toast(next, cx);
        } else {
            self.toast_active = None;
            self.toast_message = None;
            self.toast_is_error = false;
            cx.notify();
        }
    }

    fn enqueue_toast(&mut self, item: ToastItem, cx: &mut Context<Self>) {
        let should_preempt = item.action.is_some()
            || (item.severity == ToastSeverity::Error
                && self.toast_active.as_ref().is_some_and(|active| {
                    active.action.is_none() && active.severity != ToastSeverity::Error
                }));
        if self.toast_active.is_some() && !should_preempt {
            if self.toast_queue.len() >= 6 {
                self.toast_queue.pop_back();
            }
            self.toast_queue.push_back(item);
            return;
        }
        self.activate_toast(item, cx);
    }

    fn activate_toast(&mut self, item: ToastItem, cx: &mut Context<Self>) {
        self.toast_generation = self.toast_generation.wrapping_add(1);
        let gen = self.toast_generation;
        let dwell = item.dwell_ms;
        self.toast_paused = false;
        self.toast_message = Some(item.message.clone());
        self.toast_is_error = item.severity == ToastSeverity::Error;
        self.toast_active = Some(item);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut remaining = dwell;
            loop {
                let slice = remaining.min(400);
                cx.background_executor()
                    .timer(Duration::from_millis(slice))
                    .await;
                let outcome = this
                    .update(cx, |view, cx| {
                        if view.toast_generation != gen {
                            return None;
                        }
                        if view.toast_paused {
                            return Some(remaining.max(400));
                        }
                        remaining = remaining.saturating_sub(slice);
                        if remaining == 0 {
                            view.dismiss_active_toast(cx);
                            return None;
                        }
                        Some(remaining)
                    })
                    .ok()
                    .flatten();
                match outcome {
                    Some(next_remaining) => remaining = next_remaining,
                    None => break,
                }
            }
        })
        .detach();
    }

    pub(super) fn action_bar_handlers_for(
        weak: WeakEntity<Self>,
        assistant_id: &str,
    ) -> ActionBarHandlers {
        let weak_copy = weak.clone();
        let weak_copy_payload = weak.clone();
        let weak_retry = weak.clone();
        let weak_changes = weak.clone();
        let weak_work_group = weak.clone();
        let weak_work_step = weak.clone();
        let weak_reasoning = weak.clone();
        let weak_tool_input = weak.clone();
        let weak_edit = weak.clone();
        let weak_menu = weak.clone();
        let weak_code_menu = weak.clone();
        let weak_open_file = weak.clone();
        let weak_error = weak.clone();
        let weak_tool_output = weak;
        let copy_id = assistant_id.to_string();
        let retry_id = assistant_id.to_string();
        let changes_id = assistant_id.to_string();
        let work_group_id = assistant_id.to_string();
        let work_step_id = assistant_id.to_string();
        let reasoning_id = assistant_id.to_string();
        let tool_input_id = assistant_id.to_string();
        let tool_output_id = assistant_id.to_string();
        let edit_id = assistant_id.to_string();
        let menu_id = assistant_id.to_string();
        ActionBarHandlers {
            copy: Some(Rc::new(move |_, _, cx| {
                let _ = weak_copy.update(cx, |this, cx| {
                    let content = this.shell.feed.iter_items().rev().find_map(|m| match m {
                        MessageItem::Assistant(a) if a.id == copy_id => Some(a.content.clone()),
                        _ => None,
                    });
                    if let Some(content) = content {
                        cx.write_to_clipboard(ClipboardItem::new_string(content));
                        this.show_toast("Copied response to clipboard", cx);
                    }
                });
            })),
            copy_payload: Some(Rc::new(move |text: &str, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                let _ = weak_copy_payload.update(cx, |this, cx| {
                    this.show_toast("Copied to clipboard", cx);
                });
            })),
            retry: Some(Rc::new(move |_, _, cx| {
                weak_retry
                    .update(cx, |this, cx| this.regenerate(&retry_id, cx))
                    .ok();
            })),
            changes: Some(Rc::new(move |_, window, cx| {
                weak_changes
                    .update(cx, |this, cx| this.toggle_changes(&changes_id, window, cx))
                    .ok();
            })),
            work_group: Some(Rc::new(move |_, window, cx| {
                weak_work_group
                    .update(cx, |this, cx| {
                        this.toggle_work_group(&work_group_id, window, cx)
                    })
                    .ok();
            })),
            work_step: Some(Rc::new(move |step_index, _, window, cx| {
                weak_work_step
                    .update(cx, |this, cx| {
                        this.toggle_work_step(&work_step_id, step_index, window, cx)
                    })
                    .ok();
            })),
            reasoning: Some(Rc::new(move |_, window, cx| {
                weak_reasoning
                    .update(cx, |this, cx| {
                        this.toggle_reasoning(&reasoning_id, window, cx)
                    })
                    .ok();
            })),
            tool_input: Some(Rc::new(move |call_id, _, window, cx| {
                weak_tool_input
                    .update(cx, |this, cx| {
                        this.toggle_tool_input(&tool_input_id, call_id, window, cx)
                    })
                    .ok();
            })),
            tool_output: Some(Rc::new(move |call_id, _, window, cx| {
                weak_tool_output
                    .update(cx, |this, cx| {
                        this.toggle_tool_output(&tool_output_id, call_id, window, cx)
                    })
                    .ok();
            })),
            edit_prompt: Some(Rc::new(move |_, _, cx| {
                weak_edit
                    .update(cx, |this, cx| this.begin_edit_resend(&edit_id, cx))
                    .ok();
            })),
            context_menu: Some(Rc::new(move |pos, _, cx| {
                weak_menu
                    .update(cx, |this, cx| {
                        this.open_message_context_menu(&menu_id, pos, cx)
                    })
                    .ok();
            })),
            code_context_menu: Some(Rc::new(move |code, filename, pos, _, cx| {
                weak_code_menu
                    .update(cx, |this, cx| {
                        this.open_code_context_menu(code.clone(), filename.clone(), pos, cx)
                    })
                    .ok();
            })),
            on_error: Some(Rc::new(move |message, _, cx| {
                weak_error
                    .update(cx, |this, cx| {
                        this.show_toast_error(message, cx);
                    })
                    .ok();
            })),
            open_file: Some(Rc::new(move |path, window, cx| {
                let path = path.to_string();
                let _ = weak_open_file.update(cx, |this, cx| {
                    this.open_workbench_path(&path, window, cx);
                });
            })),
        }
    }

    pub(super) fn render_composer(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
        variant: ComposerVariant,
    ) -> Div {
        self.prune_outgoing_attachments(cx);

        if self.mention_query().is_some() {
            self.ensure_mention_files(cx);
        } else if self.mention_scope.is_some() {
            self.mention_scope = None;
        }

        let running = self.active_turn_running();
        let clarification = self.planning.clarification.clone();
        let clarifying = clarification.is_some();
        let can_send = if let Some(state) = &clarification {
            !self.content.trim().is_empty() && state.request.allow_freeform && !state.submitting
        } else {
            (!self.content.trim().is_empty() || !self.attachments.is_empty()) && !running
        };
        let send_btn = SendButton::new(running && !clarifying, can_send);
        let session = variant == ComposerVariant::Session;
        let mode = self.session_mode;
        let placeholder = if let Some(state) = &clarification {
            if state.request.allow_freeform {
                "Type your answer...".to_string()
            } else {
                "Choose a clarification option above".to_string()
            }
        } else if mode == SessionMode::Plan {
            "Describe what to plan...".to_string()
        } else if session {
            SESSION_PLACEHOLDER.to_string()
        } else {
            self.shell.composer.placeholder.clone()
        };

        let mut chips_row = div().w_full().flex().flex_wrap().gap(px(6.0)).pb(px(8.0));
        // A path can land in both lists while an exit animation is still
        // running (fork/edit-restore re-assigns `attachments`); render it once
        // and keep the duplicate element id out of the same row.
        let mut staged_paths = std::collections::HashSet::new();
        for path in self
            .attachments
            .iter()
            .chain(self.outgoing_attachments.iter())
        {
            let path = path.clone();
            if !staged_paths.insert(path.clone()) {
                continue;
            }
            let outgoing = self.outgoing_attachments.contains(&path);
            let reveal = self.attachment_reveal(cx, &path);
            if !outgoing {
                reveal.ensure(window, cx, 1.0);
            }
            let values = reveal.values(cx);
            let selector = SharedString::from(format!(
                "attach_chip_{}",
                motion::slot(&format!("attachment_reveal:{path}"))
            ));
            let name: String = path
                .rsplit(['/', '\\'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&path)
                .to_string();
            let chip_selector = selector.clone();
            let mut chip = div()
                .id(selector.clone())
                .debug_selector(move || chip_selector.to_string())
                .flex()
                .items_center()
                .gap(px(4.0))
                .max_w(px(220.0))
                .pl(px(8.0))
                .pr(px(3.0))
                .py(px(2.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_chip)
                .border_1()
                .border_color(theme.mockup_border)
                .opacity(values.opacity.clamp(0.0, 1.0));
            // Only the ✕ removes: a stray click on the name must not drop
            // the file. The chip shows the full path on hover.
            let mut remove = div()
                .id(SharedString::from(format!("{selector}_remove")))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(16.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child("✕");
            if !outgoing {
                let menu_path = path.clone();
                let remove_path = path.clone();
                remove = remove
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.mockup_hover).text_color(theme.mockup_text))
                    .tooltip(text_tooltip("Remove attachment"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.remove_attachment(&remove_path, window, cx);
                    }));
                chip = chip.tooltip(text_tooltip(path.clone())).on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_attachment_context_menu(menu_path.clone(), event.position, cx);
                    }),
                );
            }
            chips_row = chips_row.child(
                chip.child(
                    div()
                        .font_family(theme.font_sans()[0].clone())
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_muted)
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(name),
                )
                .child(remove),
            );
        }
        let chips_visible = !self.attachments.is_empty() || !self.outgoing_attachments.is_empty();
        let row_reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "attachment_row_reveal",
            "composer",
        );
        if chips_visible {
            row_reveal.enter(window, cx);
        } else if motion::MotionSystem::has(&*cx, row_reveal.spatial) {
            row_reveal.exit(window, cx);
        }
        let row_values = row_reveal.values(cx);
        let attachment_chips = (chips_visible || row_values.is_visible())
            .then(|| row_reveal.collapsible(chips_row, row_values));

        let queued_strip = self
            .shell
            .active_session_id
            .as_ref()
            .and_then(|id| self.queued_prompts.get(id))
            .filter(|queue| !queue.is_empty())
            .map(|queue| {
                let entries: Vec<(u64, String)> = queue
                    .iter()
                    .map(|entry| {
                        let first_line = entry.text.lines().next().unwrap_or_default().trim();
                        let mut preview: String = first_line.chars().take(72).collect();
                        if first_line.chars().count() > 72 {
                            preview.push('…');
                        }
                        if preview.is_empty() && !entry.attachments.is_empty() {
                            preview = format!("{} attachment(s)", entry.attachments.len());
                        }
                        (entry.id, preview)
                    })
                    .collect();
                let count = entries.len();
                let mut strip = div()
                    .debug_selector(|| "prompt_queue_strip".to_string())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .pb(px(6.0))
                    .child(
                        div()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child(if count == 1 {
                                "1 prompt queued".to_string()
                            } else {
                                format!("{count} prompts queued")
                            }),
                    );
                for (id, preview) in entries {
                    let row_id = SharedString::from(format!("queued_row_{id}"));
                    let steer_id = SharedString::from(format!("queued_steer_{id}"));
                    let remove_id = SharedString::from(format!("queued_remove_{id}"));
                    strip = strip.child(
                        div()
                            .id(row_id)
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .py(px(1.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                    .text_color(theme.mockup_text_dim)
                                    .child("↳"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                    .text_color(theme.mockup_text_muted)
                                    .child(preview),
                            )
                            .child(
                                div()
                                    .id(steer_id.clone())
                                    .debug_selector(move || steer_id.to_string())
                                    .tooltip(text_tooltip(
                                        "Send next — stops the current turn to run this",
                                    ))
                                    .cursor_pointer()
                                    .p(px(4.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .hover(|style| style.bg(theme.mockup_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.steer_queued_prompt(id, cx);
                                    }))
                                    .child(
                                        crate::ui::icon_svg("arrow-up", 11.0)
                                            .text_color(theme.mockup_text_dim),
                                    ),
                            )
                            .child(
                                div()
                                    .id(remove_id.clone())
                                    .debug_selector(move || remove_id.to_string())
                                    .tooltip(text_tooltip("Remove from queue"))
                                    .cursor_pointer()
                                    .p(px(4.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .hover(|style| style.bg(theme.mockup_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_queued_prompt(id, cx);
                                    }))
                                    .child(
                                        crate::ui::icon_svg("x", 10.0)
                                            .text_color(theme.mockup_text_dim),
                                    ),
                            ),
                    );
                }
                strip
            });

        // Input row: 16/20 text, the focus target and editor action surface.
        let input_row = div()
            .w_full()
            .min_w_0()
            .text_size(theme.font(16.0))
            .line_height(theme.line_height(20.0))
            .text_color(theme.mockup_text)
            .key_context("Composer")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::on_insert_newline))
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_home))
            .on_action(cx.listener(Self::on_end))
            .on_action(cx.listener(Self::on_select_home))
            .on_action(cx.listener(Self::on_select_end))
            .on_action(cx.listener(Self::on_word_left))
            .on_action(cx.listener(Self::on_word_right))
            .on_action(cx.listener(Self::on_select_word_left))
            .on_action(cx.listener(Self::on_select_word_right))
            .on_action(cx.listener(Self::on_document_start))
            .on_action(cx.listener(Self::on_document_end))
            .on_action(cx.listener(Self::on_select_document_start))
            .on_action(cx.listener(Self::on_select_document_end))
            .on_action(cx.listener(Self::on_delete_word_left))
            .on_action(cx.listener(Self::on_delete_word_right))
            .on_action(cx.listener(Self::on_delete_line_start))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(ComposerElement {
                view: cx.entity(),
                placeholder,
            });

        let owner = cx.entity().entity_id();
        let attach = motion::ControlMotion::for_identity(owner, "composer_control", "attach");
        let mode_motion = motion::ControlMotion::for_identity(owner, "composer_control", "mode");
        let model = motion::ControlMotion::for_identity(owner, "composer_control", "model");
        let send = motion::ControlMotion::for_identity(owner, "composer_control", "send");
        let attach_values = attach.values(cx);
        let mode_values = mode_motion.values(cx);
        let model_values = model.values(cx);
        let send_values = send.values(cx);
        let _ = can_send;
        let send_background: Hsla = if running {
            theme.rose_fg().into()
        } else {
            theme.mockup_track.into()
        };

        // Toolbar (mockup gap 8): attach, model pill, spacer, send. Attach
        // returned in DX4 with a real file picker; Auto/mic stay out — they
        // still do nothing honest.
        let toolbar = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                motion::hover_feedback(
                    motion::press_feedback(
                        div()
                            .id("composer_attach")
                            .debug_selector(|| "composer_attach".into())
                            .tooltip(text_tooltip("Attach files")),
                        attach,
                        cx,
                    ),
                    attach,
                )
                .on_click(cx.listener(Self::open_file_picker))
                .child(mockup_icon_button_motion(
                    theme,
                    "attach",
                    16.0,
                    theme.mockup_text_muted,
                    None,
                    attach_values,
                )),
            )
            .when(!session || mode != SessionMode::Chat, |toolbar| {
                toolbar.child(
                    motion::hover_feedback(
                        motion::press_feedback(
                            div()
                                .id("composer_mode")
                                .debug_selector(|| "composer_mode".into())
                                .when(running, |d| d.opacity(0.55))
                                .tooltip(text_tooltip(if running {
                                    "Session mode — locked while the agent is working"
                                } else {
                                    "Session mode — click or Tab to cycle"
                                })),
                            mode_motion,
                            cx,
                        ),
                        mode_motion,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.active_turn_running() {
                            if this.session_mode == SessionMode::Chat {
                                this.set_session_mode(this.last_project_mode, cx);
                            } else {
                                this.set_session_mode(this.session_mode.next(), cx);
                            }
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .rounded(px(8.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .overflow_hidden()
                            .bg(mode_values
                                .color(theme.transparent().into(), theme.mockup_hover.into()))
                            .text_size(theme.font(12.5))
                            .line_height(px(17.0))
                            .text_color(if mode == SessionMode::Chat {
                                theme.mockup_text_dim
                            } else {
                                theme.mockup_text
                            })
                            .child(if mode == SessionMode::Chat {
                                div()
                                    .whitespace_nowrap()
                                    .child(self.last_project_mode.label())
                            } else {
                                self.render_mode_label(theme, cx)
                            }),
                    ),
                )
            })
            .child(div().flex_1())
            .child({
                let pill_bounds = Rc::clone(&self.model_pill_bounds);
                let picker_open = matches!(&self.shell.active_modal, ActiveModal::ModelPicker(_));
                div()
                    .min_w_0()
                    .max_w(px(360.0))
                    .on_children_prepainted(move |children, _window, _cx| {
                        if let Some(&bounds) = children.first() {
                            pill_bounds.set(Some(bounds));
                        }
                    })
                    .child(
                        motion::hover_feedback(
                            motion::press_feedback(
                                div()
                                    .id("model_pill_button")
                                    .debug_selector(|| "model_pill_button".into())
                                    .tooltip(text_tooltip("Reasoning effort & model"))
                                    .min_w_0()
                                    .max_w(px(360.0)),
                                model,
                                cx,
                            ),
                            model,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_model_picker_effort(cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .min_w_0()
                                .max_w(px(360.0))
                                .rounded(px(8.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .border_1()
                                .border_color(if picker_open {
                                    theme.mockup_accent_border
                                } else {
                                    theme.transparent()
                                })
                                .text_size(theme.font(13.5))
                                .line_height(px(18.0))
                                .text_color(theme.mockup_text)
                                .bg(if picker_open {
                                    theme.mockup_pill.into()
                                } else {
                                    model_values.color(
                                        theme.transparent().into(),
                                        theme.mockup_hover.into(),
                                    )
                                })
                                .child(render_model_brand_icon(
                                    &self.shell.composer.model_pill.provider_name,
                                    &self.shell.composer.model_pill.model_name,
                                    theme,
                                    14.0,
                                ))
                                .child(
                                    div().min_w_0().truncate().child(
                                        self.shell.composer.model_pill.clean_display_label(),
                                    ),
                                )
                                .when_some(
                                    self.shell.composer.model_pill.formatted_effort(),
                                    |row, effort| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .text_size(theme.font(12.5))
                                                .text_color(if picker_open {
                                                    theme.accent_blue()
                                                } else {
                                                    theme.mockup_text_dim
                                                })
                                                .child(effort),
                                        )
                                    },
                                )
                                .child(mockup_pill_chevron()),
                        ),
                    )
            })
            .child(
                motion::hover_feedback(
                    motion::press_feedback(
                        div()
                            .id("composer_send")
                            .debug_selector(|| "composer_send".into())
                            .tooltip(text_tooltip(if running {
                                "Stop turn (Esc)"
                            } else if can_send {
                                "Send message (\u{21b5})"
                            } else {
                                "Type a message to send"
                            })),
                        send,
                        cx,
                    ),
                    send,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.active_turn_running() {
                        this.cancel_turn(cx);
                    } else if can_send {
                        this.submit_prompt(cx);
                    }
                }))
                .child(send_btn.render_with_background(
                    send_values.color(send_background, theme.mockup_pill_hover.into()),
                )),
            );

        let mut input_area = div().w_full().min_w_0().flex().flex_col();
        if let Some(chips) = attachment_chips {
            input_area = input_area.child(chips);
        }
        input_area = input_area.child(input_row);

        let mut column = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.space(COMPOSER_COLUMN_GAP));
        if let Some(strip) = queued_strip {
            column = column.child(strip);
        }
        let column = column.child(input_area).child(toolbar);

        let accent = self.current_mode_glow_accent(theme, cx);
        let focus_key = motion::SpringKey::new(cx.entity().entity_id(), "composer_focus_state");
        let focus_target = f32::from(self.focus_handle.is_focused(window));
        if motion::MotionSystem::is_reduced(cx) || !motion::MotionSystem::has(&*cx, focus_key) {
            motion::MotionSystem::snap(window, cx, focus_key, focus_target, motion::SNAPPY);
        } else {
            motion::MotionSystem::set_target(window, cx, focus_key, focus_target, motion::SNAPPY);
        }
        let composer_focus =
            motion::MotionSystem::value_or(cx, focus_key, focus_target).clamp(0.0, 1.0);
        let glow = glow_card_with_bloom(
            column,
            theme,
            motion::MotionSystem::is_reduced(cx),
            accent,
            self.composer_bloom_gen,
            composer_focus,
        );

        let slash_matches = matching_slash_commands(&self.content);
        let slash_popover = (!slash_matches.is_empty() && !running && !clarifying).then(|| {
            let selected = self.slash_selection();
            let mut popover = div()
                .id("composer_slash_commands_popover")
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .mb(px(8.0))
                .w(px(380.0))
                .max_w_full()
                .max_h(px(220.0))
                .overflow_y_scroll()
                .p_1()
                .rounded(px(crate::theme::RadiusTokens::PANEL))
                .bg(theme.mockup_surface_raised)
                .border_1()
                .border_color(theme.mockup_accent_border)
                .shadow(vec![BoxShadow {
                    color: theme.scrim_shadow().into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                }])
                .debug_selector(|| "composer_slash_commands".into());
            for (index, command) in slash_matches.into_iter().enumerate() {
                let is_selected = index == selected;
                popover = popover.child(
                    div()
                        .id(SharedString::from(format!("slash_{}", command.name)))
                        .debug_selector(move || format!("slash_{}", command.name))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(if is_selected {
                            theme.mockup_accent_chip_bg
                        } else {
                            theme.transparent()
                        })
                        .hover(|this| this.bg(theme.mockup_hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.accept_slash_completion(command.name, window, cx);
                        }))
                        .child(
                            div()
                                .font_family(theme.font_sans()[0].clone())
                                .text_size(theme.font(13.0))
                                .text_color(if is_selected {
                                    theme.accent_blue()
                                } else {
                                    theme.mockup_text
                                })
                                .child(command.name),
                        )
                        .child(
                            div()
                                .text_size(theme.font(11.5))
                                .text_color(theme.mockup_text_dim)
                                .child(command.summary),
                        ),
                );
            }
            popover
        });

        let mention_entries = self.mention_entries();
        let mention_open = self.mention_query().is_some()
            && !running
            && !clarifying
            && (self.mention_scope.is_some() || !mention_entries.is_empty());
        let mention_reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "mention_popover_reveal",
            "composer",
        );
        if mention_open {
            mention_reveal.enter(window, cx);
        } else if motion::MotionSystem::has(&*cx, mention_reveal.spatial) {
            mention_reveal.remove(cx);
        }
        let mention_popover = mention_open.then(|| {
            let selected = if mention_entries.is_empty() {
                0
            } else {
                self.mention_selected.min(mention_entries.len() - 1)
            };
            let reveal_values = mention_reveal.values(cx);
            let mut popover = div()
                .id("composer_mention_files_popover")
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .mb(px(8.0
                    + motion::REVEAL_RISE
                        * (1.0 - reveal_values.spatial.clamp(0.0, 1.0))))
                .opacity(reveal_values.opacity.clamp(0.0, 1.0))
                .w(px(480.0))
                .max_w_full()
                .max_h(px(320.0))
                .overflow_y_scroll()
                .track_scroll(&self.mention_scroll)
                .p_1()
                .rounded(px(crate::theme::RadiusTokens::PANEL))
                .bg(theme.mockup_surface_raised)
                .border_1()
                .border_color(theme.mockup_border_strong)
                .shadow(vec![BoxShadow {
                    color: theme.scrim_shadow().into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                }])
                .debug_selector(|| "composer_mention_files".into());

            let mut popover_children = 0usize;
            if let Some(scope) = self.mention_scope {
                let scope_label = match scope {
                    MentionScope::Files => "Files",
                    MentionScope::Directories => "Directories",
                    MentionScope::Conversations => "Conversation",
                };
                popover = popover.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .border_b_1()
                        .border_color(theme.mockup_border)
                        .child(
                            div()
                                .id("mention_scope_back")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .hover(|s| s.bg(theme.mockup_hover).text_color(theme.mockup_text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mention_scope = None;
                                    this.mention_selected = 0;
                                    cx.notify();
                                }))
                                .child("‹ Browse"),
                        )
                        .child(
                            div()
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child("/"),
                        )
                        .child(
                            div()
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_bright)
                                .child(scope_label),
                        ),
                );
                popover_children += 1;
            }

            if mention_entries.is_empty() {
                popover = popover.child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(14.0))
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_dim)
                        .child("No matching items"),
                );
            } else {
                let mut last_section: Option<&'static str> = None;
                let mut mention_child_indices = Vec::new();
                for (index, entry) in mention_entries.into_iter().enumerate() {
                    if self.mention_scope.is_none() && last_section != Some(entry.section) {
                        last_section = Some(entry.section);
                        popover = popover.child(
                            div()
                                .w_full()
                                .px(px(10.0))
                                .pt(px(6.0))
                                .pb(px(3.0))
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child(entry.section),
                        );
                        popover_children += 1;
                    }
                    let is_selected = index == selected;
                    mention_child_indices.push(popover_children);
                    let row_id = SharedString::from(format!("mention_{index}"));
                    popover = popover.child(
                        div()
                            .id(row_id)
                            .debug_selector(move || format!("mention_row_{index}"))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(crate::theme::RadiusTokens::ROW))
                            .bg(if is_selected {
                                theme.mockup_row_hover
                            } else {
                                theme.transparent()
                            })
                            .hover(|this| this.bg(theme.mockup_hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.mention_selected = index;
                                this.accept_mention(window, cx);
                            }))
                            .child(if let Some((logo_id, logo_category)) = &entry.logo {
                                crate::ui::modals::extensions::render_logo_badge(
                                    theme,
                                    None,
                                    None,
                                    logo_id,
                                    logo_category,
                                    16.0,
                                    false,
                                )
                            } else {
                                div()
                                    .size(px(16.0))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        crate::ui::icon_svg(entry.icon, 14.0)
                                            .text_color(theme.mockup_text_dim),
                                    )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(theme.font(13.0))
                                    .text_color(theme.mockup_text_bright)
                                    .child(entry.label),
                            )
                            .when(!entry.detail.is_empty(), |row| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(theme.font(12.0))
                                        .text_color(theme.mockup_text_dim)
                                        .child(entry.detail),
                                )
                            }),
                    );
                }
                self.mention_child_indices = mention_child_indices;
            }
            popover
        });

        // The context bar only appears once the runtime has reported real
        // usage for this session; before the first turn it would show a
        // fabricated "0% full".
        let clarification_card = clarification.as_ref().map(|state| {
            let weak = cx.entity().downgrade();
            let choose_weak = weak.clone();
            let skip_weak = weak;
            let handlers = ClarificationHandlers {
                choose: Some(Rc::new(move |option, _, _, cx| {
                    choose_weak
                        .update(cx, |this, cx| {
                            this.submit_clarification_choice(option.to_string(), cx)
                        })
                        .ok();
                })),
                skip: Some(Rc::new(move |_, _, cx| {
                    skip_weak
                        .update(cx, |this, cx| this.skip_clarification(cx))
                        .ok();
                })),
            };
            state.render(theme, &handlers)
        });
        let mut composer_card = div().relative().w_full().min_w_0().child(glow);
        if let Some(popover) = slash_popover {
            composer_card = composer_card.child(popover);
        }
        if let Some(popover) = mention_popover {
            composer_card = composer_card.child(popover);
        }
        let composer = if session {
            div()
                .w_full()
                .max_w(px(
                    crate::ui::feed::FEED_COLUMN_WIDTH + 2.0 * crate::ui::feed::FEED_GUTTER
                ))
                .min_w_0()
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(20.0))
                .pb(px(26.0))
                .px(px(crate::ui::feed::FEED_GUTTER))
                .gap(px(10.0))
                .when(self.shell.composer.token_gauge.current_tokens > 0, |c| {
                    c.child(context_bar(
                        self.shell.composer.token_gauge.fraction(),
                        self.shell.composer.token_gauge.threshold(),
                        theme,
                    ))
                })
                .when_some(
                    {
                        let weak = cx.entity().downgrade();
                        let on_toggle: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
                            Rc::new(move |_, _, cx| {
                                weak.update(cx, |this, cx| {
                                    this.todos_expanded = !this.todos_expanded;
                                    cx.notify();
                                })
                                .ok();
                            });
                        let reveal = motion::RevealMotion::for_identity(
                            cx.entity().entity_id(),
                            "todo_stack_reveal",
                            "composer_todos",
                        );
                        render_todo_stack_collapsible(
                            &self.planning.todos,
                            self.todos_expanded,
                            theme,
                            Some(on_toggle),
                            Some((reveal, cx)),
                        )
                    },
                    |c, stack| c.child(stack),
                )
                .when_some(clarification_card, |c, card| c.child(card))
                .child({
                    let card_bounds = Rc::clone(&self.session_composer_card_bounds);
                    let capture_card = self.home_transition_dir.is_none();
                    div()
                        .w_full()
                        .min_w_0()
                        .on_children_prepainted(move |children, _window, _cx| {
                            if capture_card {
                                if let Some(&bounds) = children.first() {
                                    card_bounds.set(Some(bounds));
                                }
                            }
                        })
                        .child(composer_card)
                })
        } else {
            composer_card
        };
        composer
    }

    pub(super) fn render_main_pane(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let workspace_bounds = Rc::clone(&self.home_workspace_bounds);
        let pane = self.render_main_pane_inner(theme, window, cx, true);
        let mut frame = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    workspace_bounds.set(Some(bounds));
                }
            })
            .child(pane);
        if self.find.is_open() {
            let weak = cx.entity().downgrade();
            let on_find_action: FindHandler = {
                let weak = weak.clone();
                Rc::new(move |action, _, _, cx| {
                    weak.update(cx, |this, cx| this.handle_find_action(action, cx))
                        .ok();
                })
            };
            let on_find_key: crate::ui::find::FindKeyHandler = {
                let weak = weak.clone();
                Rc::new(move |event, window, cx| {
                    weak.update(cx, |this, cx| this.handle_find_key_event(event, window, cx))
                        .ok();
                })
            };
            frame = frame.child(self.find.render_bar(
                theme,
                &self.find_focus_handle,
                on_find_action,
                on_find_key,
            ));
        }
        if let Some(minimap) = self.render_turn_minimap(theme, window, cx) {
            frame = frame.child(minimap);
        }
        frame
    }

    pub(super) fn collect_turn_minimap(&self) -> Vec<(usize, String, String)> {
        let messages = &self.shell.feed.messages;
        let mut turns = Vec::new();
        for (ix, item) in messages.iter().enumerate() {
            let MessageItem::User(user) = item.as_ref() else {
                continue;
            };
            let user_preview = truncate_minimap_text(&user.content, 200);
            let mut assistant_preview = String::new();
            for next in messages.iter().skip(ix + 1) {
                match next.as_ref() {
                    MessageItem::User(_) => break,
                    MessageItem::Assistant(asst) if !asst.content.trim().is_empty() => {
                        assistant_preview = truncate_minimap_text(&asst.content, 300);
                        break;
                    }
                    _ => {}
                }
            }
            turns.push((ix, user_preview, assistant_preview));
        }
        turns
    }

    pub(super) fn render_turn_minimap(
        &self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let turns = self.collect_turn_minimap();
        if turns.is_empty() {
            return None;
        }
        let reduced = motion::MotionSystem::is_reduced(cx);
        let hovered = self.hovered_turn_ix.filter(|&ix| ix < turns.len());
        let preview_reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "turn_preview_reveal",
            "minimap",
        );
        if hovered.is_some() {
            preview_reveal.enter(window, cx);
        } else if motion::MotionSystem::has(&*cx, preview_reveal.spatial) {
            preview_reveal.exit(window, cx);
        }
        let preview_values = preview_reveal.values(cx);

        let turn_count = turns.len();
        let rail_bounds_capture = Rc::clone(&self.turn_rail_bounds);
        let rail_bounds_move = Rc::clone(&self.turn_rail_bounds);
        let mut rail = div()
            .id("turn_minimap_rail")
            .debug_selector(|| "turn_minimap_rail".to_string())
            .flex()
            .flex_col()
            .items_end()
            .py(px(6.0))
            .px(px(4.0))
            .cursor_pointer()
            .on_hover(cx.listener(|this, is_hovered: &bool, _window, cx| {
                if !*is_hovered && this.hovered_turn_ix.is_some() {
                    this.hovered_turn_ix = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(
                cx.listener(move |this, event: &MouseMoveEvent, _window, cx| {
                    if let Some(bounds) = rail_bounds_move.get() {
                        let top_pad = 6.0_f32;
                        let h: f32 = f32::from(bounds.size.height) - top_pad * 2.0;
                        if h > 0.0 && turn_count > 0 {
                            let rel_y: f32 =
                                f32::from(event.position.y - bounds.origin.y) - top_pad;
                            let t = (rel_y / h).clamp(0.0, 0.9999);
                            let ix = ((t * turn_count as f32) as usize).min(turn_count - 1);
                            if this.hovered_turn_ix != Some(ix) {
                                this.hovered_turn_ix = Some(ix);
                                this.last_hovered_turn_ix = Some(ix);
                                cx.notify();
                            }
                        }
                    }
                }),
            );

        for (i, (feed_index, _, _)) in turns.iter().enumerate() {
            let dist = hovered.map(|h| i.abs_diff(h));
            let target_w = match dist {
                Some(0) => 18.0_f32,
                Some(1) => 13.0_f32,
                Some(2) => 9.0_f32,
                _ => 6.0_f32,
            };
            let key = motion::SpringKey {
                owner: cx.entity_id(),
                name: "turn_tick",
                slot: i as u64,
            };
            if reduced || !motion::MotionSystem::has(&*cx, key) {
                motion::MotionSystem::snap(window, cx, key, target_w, motion::SNAPPY);
            } else {
                motion::MotionSystem::set_target(window, cx, key, target_w, motion::SNAPPY);
            }
            let tick_w = motion::MotionSystem::value_or(cx, key, target_w).clamp(4.0, 20.0);
            let is_active = dist == Some(0);
            let is_near = matches!(dist, Some(1 | 2));
            let feed_index = *feed_index;
            let row_id = SharedString::from(format!("turn_tick_{i}"));

            rail = rail.child(
                div()
                    .id(row_id)
                    .debug_selector(move || format!("turn_tick_{i}"))
                    .h(px(11.0))
                    .w(px(22.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.feed_list.scroll_to_reveal_item(feed_index);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .h(px(2.0))
                            .w(px(tick_w))
                            .rounded_full()
                            .bg(if is_active {
                                theme.mockup_text_bright
                            } else if is_near {
                                theme.mockup_text_muted
                            } else {
                                theme.mockup_text_dim
                            }),
                    ),
            );
        }

        let rail_zone = div()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    rail_bounds_capture.set(Some(bounds));
                }
            })
            .child(rail);

        let mut container = div()
            .debug_selector(|| "turn_minimap_container".to_string())
            .absolute()
            .right(px(8.0))
            .top(px(64.0))
            .bottom(px(140.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(10.0));

        if preview_values.is_visible() {
            if let Some(preview_ix) = hovered.or(self.last_hovered_turn_ix) {
                if let Some((_, user_preview, assistant_preview)) = turns.get(preview_ix) {
                    let slide = if reduced {
                        0.0
                    } else {
                        (1.0 - preview_values.spatial.clamp(0.0, 1.0)) * 8.0
                    };
                    let mut card = div()
                        .debug_selector(|| "turn_minimap_preview".to_string())
                        .w(px(300.0))
                        .max_h(px(320.0))
                        .overflow_hidden()
                        .p(px(14.0))
                        .mr(px(slide))
                        .opacity(preview_values.opacity.clamp(0.0, 1.0))
                        .rounded(px(crate::theme::RadiusTokens::PANEL))
                        .bg(theme.mockup_surface_raised)
                        .border_1()
                        .border_color(theme.mockup_border_strong)
                        .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(theme.font(13.0))
                                .line_height(px(18.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .child(user_preview.clone()),
                        );
                    if !assistant_preview.is_empty() {
                        card = card.child(
                            div()
                                .text_size(theme.font(12.0))
                                .line_height(px(17.0))
                                .text_color(theme.mockup_text_dim)
                                .child(assistant_preview.clone()),
                        );
                    }
                    container = container.child(card);
                }
            }
        }

        Some(container.child(rail_zone))
    }

    pub(super) fn render_main_pane_inner(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
        include_composer: bool,
    ) -> Div {
        // Structural changes remeasure the list. While a turn appends, streams, or finishes
        // within the same session, splice only the affected tail range so prior row heights stay cached.
        let item_count = self.shell.feed.len();
        let feed_revision = self.shell.feed.revision();
        let streaming_row = self.shell.feed.streaming_row_index();
        // The find bar stores feed row indices; live mutations (streamed
        // deltas, placeholder removal) would otherwise leave it pointing at
        // rows that no longer hold the match.
        if self.find.is_open() && self.find_feed_revision != feed_revision {
            self.find
                .recompute_preserving_active(&self.shell.feed.messages);
            self.find_feed_revision = feed_revision;
        }
        let same_session = self.feed_synced_session_id == self.shell.active_session_id;
        if !same_session {
            // A per-session scroll row restored during the session swap (P1.6)
            // lands after `reset` because reset clears the stored offset.
            let restored_row = self.feed_scroll_target.take();
            self.feed_list.reset(item_count);
            if let Some(row) = restored_row {
                self.feed_list.scroll_to(gpui::ListOffset {
                    item_ix: row.min(item_count.saturating_sub(1)),
                    offset_in_item: px(0.0),
                });
            }
            self.feed_synced_session_id = self.shell.active_session_id.clone();
            self.feed_synced_count = item_count;
            self.feed_synced_revision = feed_revision;
            self.feed_pending_splice_row = None;
        } else if item_count != self.feed_synced_count {
            self.feed_pending_splice_row = None;
            let saved_top = self.feed_list.logical_scroll_top();
            if self.feed_synced_count > 0
                && item_count > self.feed_synced_count
                && feed_revision > self.feed_synced_revision
            {
                let start = self
                    .feed_synced_streaming_row
                    .unwrap_or(self.feed_synced_count)
                    .min(self.feed_synced_count);
                self.feed_list
                    .splice(start..self.feed_synced_count, item_count - start);
                if saved_top.item_ix < item_count {
                    self.feed_list.scroll_to(saved_top);
                }
            } else {
                self.feed_list.reset(item_count);
            }
            self.feed_synced_count = item_count;
            self.feed_synced_revision = feed_revision;
        } else if feed_revision != self.feed_synced_revision {
            let edited_row = self.feed_pending_splice_row.take();
            if let Some(index) = edited_row.filter(|&ix| ix < item_count) {
                let saved_top = self.feed_list.logical_scroll_top();
                self.feed_list.splice(index..index + 1, 1);
                if saved_top.item_ix < item_count {
                    self.feed_list.scroll_to(saved_top);
                }
            } else if let Some(index) = streaming_row.or(self.feed_synced_streaming_row) {
                if index < item_count {
                    let saved_top = self.feed_list.logical_scroll_top();
                    self.feed_list.splice(index..index + 1, 1);
                    if saved_top.item_ix < item_count {
                        self.feed_list.scroll_to(saved_top);
                    }
                } else {
                    self.feed_list.reset(item_count);
                }
            } else {
                self.feed_list.reset(item_count);
            }
            self.feed_synced_revision = feed_revision;
        }
        self.feed_synced_streaming_row = streaming_row;

        // P1.16: edge auto-scroll while drag-selecting text.
        if let Some(sel) = cx.try_global::<crate::ui::TextSelectionGlobal>() {
            if sel.is_dragging() {
                let vp = window.viewport_size();
                let viewport = Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: vp,
                };
                if let Some(delta) = sel.edge_scroll_delta(viewport, px(36.0), 18.0) {
                    let mut top = self.feed_list.logical_scroll_top();
                    let next = (f32::from(top.offset_in_item) + delta).max(0.0);
                    top.offset_in_item = px(next);
                    self.feed_list.scroll_to(top);
                    cx.notify();
                }
            }
        }

        let view_entity = cx.entity().clone();
        let weak = view_entity.downgrade();
        let item_at: Rc<dyn Fn(usize, &App) -> Option<Rc<MessageItem>>> =
            Rc::new(move |ix, cx| view_entity.read(cx).shell.feed.messages.get(ix).cloned());
        let handler_weak = weak.clone();
        let retry_weak = weak.clone();
        let plan_weak = weak;
        let handler_cache = self.action_bar_handlers.clone();
        let handlers_for: Rc<dyn Fn(&str, &App) -> ActionBarHandlers> = Rc::new(move |id, _| {
            let mut cache = handler_cache.borrow_mut();
            if let Some(existing) = cache.get(id) {
                return existing.clone();
            }
            // Message ids are unique per turn, so the memo is bounded rather
            // than tracked against feed lifetime.
            if cache.len() >= ACTION_BAR_HANDLER_CACHE_CAP {
                cache.clear();
            }
            let handlers = ChatView::action_bar_handlers_for(handler_weak.clone(), id);
            cache.insert(id.to_string(), handlers.clone());
            handlers
        });
        let plan_handler: PlanActionHandler = Rc::new(move |path, action, _, window, cx| {
            plan_weak
                .update(cx, |this, cx| {
                    this.handle_plan_action(path, action, window, cx)
                })
                .ok();
        });
        let starter_weak = cx.entity().downgrade();
        let add_proj_weak = starter_weak.clone();
        self.shell.feed.empty_context = crate::ui::EmptyStateContext {
            has_project: self.shell.sidebar.has_active_project,
            project_name: self.shell.sidebar.workspace_name.clone(),
            git_branch: self.shell.sidebar.git_branch.clone(),
            diff_stats: self.git_diff_stats,
        };
        let review_weak = cx.entity().downgrade();
        let empty_actions = crate::ui::EmptyStateActions {
            on_review_approval: Some(Rc::new(move |approval_id, _, _, cx| {
                review_weak
                    .update(cx, |this, cx| this.review_approval(&approval_id, cx))
                    .ok();
            })),
            reviewable_approvals: Rc::new(self.reviewable_approval_ids()),
            on_starter_prompt: Some(Rc::new(move |prompt, _, window, cx| {
                starter_weak
                    .update(cx, |this, cx| {
                        this.set_editor_content(prompt, cx);
                        this.sync_draft(false, cx);
                        this.focus_handle.focus(window);
                        cx.notify();
                    })
                    .ok();
            })),
            on_add_project: Some(Rc::new(move |_, _, cx| {
                add_proj_weak
                    .update(cx, |this, cx| this.add_project_via_picker(cx))
                    .ok();
            })),
            on_retry_connect: if !self.bridge.is_connected() && !self.supervisor_active {
                Some(Rc::new(move |_, _, cx| {
                    retry_weak
                        .update(cx, |this, cx| this.begin_supervision(cx))
                        .ok();
                }))
            } else {
                None
            },
        };
        self.shell.feed.find_highlight =
            if self.find.is_open() && !self.find.query().trim().is_empty() {
                Some(crate::ui::feed::FeedFindHighlight {
                    active_row: self.find.current(),
                    matched_rows: self.find.matched_rows(),
                })
            } else {
                None
            };
        let motion_owner = cx.entity().entity_id();
        let feed = self.shell.feed.render_scrolled_lazy_with_empty(
            theme,
            &self.feed_list,
            item_at,
            handlers_for,
            self.action_token_count(),
            cx,
            motion_owner,
            &self.approval_visuals,
            Some(plan_handler),
            &empty_actions,
        );
        let incoming_values = self
            .session_incoming_motion
            .map(|motion| motion.values(&*cx))
            .unwrap_or(motion::RevealValues {
                spatial: 1.0,
                opacity: 1.0,
                measured_height: None,
            });
        let viewport_cell = self.feed_viewport_bounds.clone();
        let mut layer = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_children_prepainted(move |children, _, _| {
                if let Some(&bounds) = children.first() {
                    viewport_cell.set(Some(bounds));
                }
            });
        layer = layer.child(
            incoming_values.apply(feed.debug_selector(|| "session_feed_incoming".to_string())),
        );
        if let Some(outgoing) = self.outgoing_session_feed.as_mut() {
            let outgoing_values = self
                .session_outgoing_motion
                .expect("outgoing feed has a motion layer")
                .values(&*cx);
            let outgoing_feed = outgoing.render_scrolled(
                theme,
                &self.outgoing_feed_list,
                HashMap::new(),
                None,
                cx,
                motion_owner,
                &HashMap::new(),
                None,
            );
            let rise = motion::REVEAL_RISE * (1.0 - outgoing_values.spatial);
            layer = layer.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(rise))
                    .bottom_0()
                    .opacity(outgoing_values.opacity.clamp(0.0, 1.0))
                    .child(outgoing_feed.debug_selector(|| "session_feed_outgoing".to_string())),
            );
        }
        if self
            .feed_scrolled_up
            .load(std::sync::atomic::Ordering::Relaxed)
            && !self.shell.feed.is_empty()
        {
            layer = layer.child(
                div()
                    .absolute()
                    .bottom(px(10.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("feed_jump_to_latest")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded_full()
                            .bg(theme.mockup_surface_raised)
                            .border_1()
                            .border_color(theme.mockup_border_strong)
                            .shadow_md()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .hover(|s| s.bg(theme.mockup_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_jump_to_latest(window, cx);
                            }))
                            .child(
                                crate::ui::icon_svg("chevron-down", 12.0)
                                    .text_color(theme.accent_blue),
                            )
                            .child("Jump to latest"),
                    ),
            );
        }
        let feed = layer;

        div()
            .debug_selector(|| "session_main_pane".to_string())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(self.render_team_session_header(theme, cx))
            .children(self.render_update_banner(theme, cx))
            .child(feed)
            .child({
                let session_bounds = Rc::clone(&self.session_composer_bounds);
                let placeholder_h: f32 = self
                    .transition_session_height
                    .get()
                    .or_else(|| {
                        self.session_composer_bounds
                            .get()
                            .map(|b| b.size.height.into())
                    })
                    .or_else(|| {
                        self.home_composer_bounds
                            .get()
                            .map(|b| f32::from(b.size.height) + 46.0)
                    })
                    .unwrap_or(162.0);
                if include_composer {
                    div()
                        .w_full()
                        .flex_none()
                        .flex()
                        .justify_center()
                        .on_children_prepainted(move |children, _window, _cx| {
                            if let Some(&bounds) = children.first() {
                                session_bounds.set(Some(bounds));
                            }
                        })
                        .child(self.render_composer(theme, window, cx, ComposerVariant::Session))
                } else {
                    div().w_full().flex_none().h(px(placeholder_h))
                }
            })
    }

    pub(super) fn render_home_transition_stage(
        &mut self,
        dir: HomeTransitionDir,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let reduced = motion::MotionSystem::is_reduced(cx);
        let glide_p = motion::MotionSystem::value_or(
            &*cx,
            Self::home_glide_key(cx),
            if dir == HomeTransitionDir::ToChat {
                1.0
            } else {
                0.0
            },
        )
        .clamp(0.0, 1.0);
        let chrome_p =
            motion::MotionSystem::value_or(&*cx, Self::home_chrome_key(cx), 1.0).clamp(0.0, 1.0);

        let ws_origin_y: f32 = self
            .home_workspace_bounds
            .get()
            .map(|b| b.origin.y.into())
            .unwrap_or(0.0);
        let ws_h: f32 = self
            .home_workspace_bounds
            .get()
            .map(|b| b.size.height.into())
            .unwrap_or(720.0);
        let home_glow_h: f32 = self
            .home_composer_bounds
            .get()
            .map(|b| b.size.height.into())
            .unwrap_or(116.0);
        let session_comp_h: f32 = if dir == HomeTransitionDir::ToChat {
            self.transition_session_height
                .get()
                .unwrap_or(home_glow_h + 46.0)
        } else {
            self.session_composer_bounds
                .get()
                .map(|b| b.size.height.into())
                .unwrap_or(home_glow_h + 46.0)
        };
        let home_y: f32 = self
            .home_composer_bounds
            .get()
            .map(|b| f32::from(b.origin.y) - ws_origin_y)
            .unwrap_or(((ws_h - home_glow_h) * 0.44).max(0.0));
        let dock_y: f32 = if dir == HomeTransitionDir::ToChat {
            (ws_h - session_comp_h).max(0.0)
        } else {
            self.session_composer_bounds
                .get()
                .map(|b| f32::from(b.origin.y) - ws_origin_y)
                .unwrap_or((ws_h - session_comp_h).max(0.0))
        };
        let session_card_y: f32 = self
            .session_composer_card_bounds
            .get()
            .map(|b| f32::from(b.origin.y) - ws_origin_y)
            .unwrap_or(dock_y + 20.0);

        let (start_y, end_y) = if dir == HomeTransitionDir::ToChat {
            // Session variant includes `pt(20.0)` above the composer card, so start 20px higher
            // at `glide_p = 0.0` to align the card top with `home_y`.
            (home_y - 20.0, dock_y)
        } else {
            // Home variant renders the glowing card directly without Session's outer `pt(20.0)`,
            // context bar, or todo stack; anchor end_y to the painted card top.
            (home_y, session_card_y)
        };
        let composer_y = if reduced {
            if dir == HomeTransitionDir::ToChat {
                end_y
            } else {
                start_y
            }
        } else {
            start_y + (end_y - start_y) * glide_p
        };

        let (
            home_logo_opacity,
            home_logo_offset_y,
            home_continue_opacity,
            home_continue_offset_y,
            dock_opacity,
            feed_opacity,
            feed_offset_y,
        ) = match dir {
            HomeTransitionDir::ToChat => {
                let feed_t = if reduced {
                    chrome_p
                } else {
                    ((glide_p - 0.35) / 0.65).clamp(0.0, 1.0)
                };
                (
                    1.0 - chrome_p,
                    if reduced { 0.0 } else { -14.0 * chrome_p },
                    1.0 - chrome_p,
                    if reduced { 0.0 } else { 10.0 * chrome_p },
                    (1.0 - chrome_p * 1.4).clamp(0.0, 1.0),
                    feed_t,
                    if reduced { 0.0 } else { (1.0 - feed_t) * 14.0 },
                )
            }
            HomeTransitionDir::ToHome => {
                let home_t = if reduced {
                    chrome_p
                } else {
                    ((1.0 - glide_p - 0.35) / 0.65).clamp(0.0, 1.0)
                };
                (
                    home_t,
                    if reduced { 0.0 } else { (1.0 - home_t) * 8.0 },
                    home_t,
                    if reduced { 0.0 } else { (1.0 - home_t) * 6.0 },
                    home_t,
                    (1.0 - chrome_p).clamp(0.0, 1.0),
                    0.0,
                )
            }
        };

        let home_layer = self
            .render_home_inner(
                theme,
                window,
                cx,
                false,
                home_logo_opacity,
                home_logo_offset_y,
                home_continue_opacity,
                home_continue_offset_y,
                dock_opacity,
            )
            .bg(gpui::transparent_black());
        let feed_layer = self
            .render_main_pane_inner(theme, window, cx, false)
            .bg(gpui::transparent_black());

        let variant = if dir == HomeTransitionDir::ToChat {
            ComposerVariant::Session
        } else {
            ComposerVariant::Home
        };
        let shared_composer = self.render_composer(theme, window, cx, variant);
        let shared_composer_slot = if variant == ComposerVariant::Home {
            div()
                .w_full()
                .max_w(px(
                    crate::ui::feed::FEED_COLUMN_WIDTH + 2.0 * crate::ui::feed::FEED_GUTTER
                ))
                .min_w_0()
                .px(px(crate::ui::feed::FEED_GUTTER))
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                        .min_w_0()
                        .child(shared_composer),
                )
        } else {
            let transition_h = Rc::clone(&self.transition_session_height);
            div()
                .w_full()
                .flex()
                .justify_center()
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(&bounds) = children.first() {
                        transition_h.set(Some(bounds.size.height.into()));
                    }
                })
                .child(shared_composer)
        };

        let mut stage = div()
            .debug_selector(|| "home_transition_stage".to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden();

        if dir == HomeTransitionDir::ToHome
            || home_logo_opacity > 0.01
            || home_continue_opacity > 0.01
        {
            stage = stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(home_layer),
            );
        }
        if feed_opacity > 0.01
            && !(dir == HomeTransitionDir::ToHome && self.shell.feed.messages.is_empty())
        {
            stage = stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .pt(px(feed_offset_y))
                    .opacity(feed_opacity)
                    .flex()
                    .flex_col()
                    .child(feed_layer),
            );
        }
        stage.child(
            div()
                .absolute()
                .top(px(composer_y))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(shared_composer_slot),
        )
    }
}
