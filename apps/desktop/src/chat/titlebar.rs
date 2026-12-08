use super::*;

/// Width of the sidebar toggle + back + forward cluster (3 × 32px, 2px gaps).
pub(super) const NAV_CLUSTER_WIDTH: f32 = 3.0 * 32.0 + 2.0 * 2.0;

impl ChatView {
    pub(super) fn render_nav_cluster(
        &self,
        theme: &HermesTheme,
        toggle_id: &'static str,
        sidebar_progress: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_back = self.can_go_back();
        let can_forward = self.can_go_forward();
        let icon_tint = gpui::Hsla::from(theme.mockup_text_muted)
            .blend(gpui::Hsla::from(theme.mockup_text).opacity(sidebar_progress));
        let sidebar_icon = div()
            .size(px(32.0))
            .rounded(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(theme.mockup_row_hover))
            .child(
                div()
                    .relative()
                    .w(px(15.0))
                    .h(px(12.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(icon_tint)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(px(4.5 * sidebar_progress))
                            .bg(icon_tint)
                            .opacity(0.85 * sidebar_progress),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(4.5))
                            .w(px(1.2))
                            .bg(icon_tint),
                    ),
            );
        let sidebar_toggle = div()
            .id(toggle_id)
            .debug_selector(move || toggle_id.to_string())
            .cursor_pointer()
            .tooltip(text_tooltip(crate::shortcuts::with_hint(
                if self.shell.sidebar_collapsed {
                    "Show sidebar"
                } else {
                    "Hide sidebar"
                },
                &self.preferences,
                crate::shortcuts::ShortcutId::ToggleSidebar,
            )))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_sidebar_and_save(cx);
            }))
            .child(sidebar_icon);

        let mut back_btn = div()
            .id("nav_back")
            .debug_selector(|| "nav_back".to_string())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .tooltip(text_tooltip(crate::shortcuts::with_fixed_hint(
                "Back",
                "secondary-[",
            )))
            .child(mockup_icon_button(
                theme,
                "arrow-left",
                crate::ui::shell::HEADER_ICON,
                theme.mockup_text_muted,
                None,
            ));
        if can_back {
            back_btn = back_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.navigate_back(cx)));
        } else {
            back_btn = back_btn.opacity(0.45);
        }

        let mut forward_btn = div()
            .id("nav_forward")
            .debug_selector(|| "nav_forward".to_string())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .tooltip(text_tooltip(crate::shortcuts::with_fixed_hint(
                "Forward",
                "secondary-]",
            )))
            .child(mockup_icon_button(
                theme,
                "arrow-right",
                crate::ui::shell::HEADER_ICON,
                theme.mockup_text_muted,
                None,
            ));
        if can_forward {
            forward_btn = forward_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.navigate_forward(cx)));
        } else {
            forward_btn = forward_btn.opacity(0.45);
        }

        div()
            .h_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(sidebar_toggle)
            .child(back_btn)
            .child(forward_btn)
    }

    /// Window-level titlebar: navigation, session tabs, and chrome actions.
    /// It sits above the workspace cards, never inside them.
    ///
    /// `card_left` is the x of the workspace card's left edge: the tab strip
    /// starts there so the active tab can merge into the card below it.
    /// `shell_bg` is the titlebar fill the active tab's flared corners cut into.
    pub(super) fn render_app_titlebar(
        &self,
        theme: &HermesTheme,
        sidebar_progress: f32,
        card_left: f32,
        shell_bg: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut bar = div()
            .debug_selector(|| {
                if self.show_home {
                    "home_top_bar"
                } else {
                    "session_header"
                }
                .to_string()
            })
            .relative()
            .w_full()
            .h(px(crate::ui::shell::HEADER_HEIGHT))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pr(px(14.0));

        // Native traffic lights occupy this gutter.
        bar = bar.child(
            platform::titlebar_drag_region("app_titlebar_gutter")
                .w(px(crate::ui::shell::TRAFFIC_LIGHT_GUTTER))
                .flex_none(),
        );
        bar = bar.child(self.render_nav_cluster(theme, "sidebar_toggle", sidebar_progress, cx));
        // Push the tab strip right so it begins over the card, never over the
        // sidebar: the active tab is drawn as the top of that card.
        let nav_end = crate::ui::shell::TRAFFIC_LIGHT_GUTTER + NAV_CLUSTER_WIDTH;
        let tab_lead = (card_left - nav_end).max(0.0);
        if tab_lead > 0.0 {
            bar = bar.child(
                platform::titlebar_drag_region("app_titlebar_tab_lead")
                    .w(px(tab_lead))
                    .h_full()
                    .flex_none(),
            );
        }

        const TITLEBAR_ACTION_ICON: f32 = 17.5;
        let new_tab_button = div()
            .id(if self.show_home {
                "home_new_tab_button"
            } else {
                "header_new_tab"
            })
            .debug_selector(move || {
                if self.show_home {
                    "home_new_tab_button"
                } else {
                    "header_new_tab"
                }
                .to_string()
            })
            .cursor_pointer()
            .tooltip(text_tooltip(crate::shortcuts::with_fixed_hint(
                "New tab",
                "secondary-t",
            )))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_new_tab(cx);
            }))
            .child(mockup_icon_button(
                theme,
                "plus",
                TITLEBAR_ACTION_ICON,
                theme.mockup_text_muted,
                None,
            ));

        let tab_overview_button = div()
            .id(if self.show_home {
                "home_tab_overview_button"
            } else {
                "header_tab_overview"
            })
            .debug_selector(move || {
                if self.show_home {
                    "home_tab_overview_button"
                } else {
                    "header_tab_overview"
                }
                .to_string()
            })
            .cursor_pointer()
            .tooltip(text_tooltip(if self.show_tab_overview {
                "Hide tab overview"
            } else {
                "Show tab overview"
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_tab_overview(cx);
            }))
            .child(mockup_icon_button(
                theme,
                "tabs",
                TITLEBAR_ACTION_ICON,
                if self.show_tab_overview {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text_muted
                },
                None,
            ));

        let mut actions = div()
            .h_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if self.active_supports_chat_mode()
            && (self.show_home || self.session_mode == SessionMode::Chat)
        {
            let chat_active = self.session_mode == SessionMode::Chat;
            // The mode is fixed once a session has started (and while a turn
            // runs): say so instead of ignoring the click.
            let chat_toggle_enabled = self.show_home && !self.active_turn_running();
            let chat_btn_bg = if chat_active {
                Some(theme.mockup_seg_active)
            } else {
                None
            };
            let chat_btn_inner = mockup_icon_button(
                theme,
                "chat",
                TITLEBAR_ACTION_ICON,
                if chat_active {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text_muted
                },
                chat_btn_bg,
            );
            let chat_btn_visual: AnyElement = if motion::MotionSystem::is_reduced(cx) {
                chat_btn_inner.into_any_element()
            } else {
                chat_btn_inner
                    .with_animation(
                        ("header_chat_mode_anim", u64::from(chat_active)),
                        Animation::new(Duration::from_millis(240)),
                        move |el, phase| {
                            // Crisp neutral nudge + settle on toggle.
                            let bump = (std::f32::consts::PI * phase).sin();
                            el.mt(px(if chat_active { -1.5 * bump } else { 1.5 * bump }))
                                .opacity(if chat_active {
                                    0.72 + 0.28 * phase
                                } else {
                                    0.85 + 0.15 * phase
                                })
                        },
                    )
                    .into_any_element()
            };
            actions = actions.child(
                div()
                    .id("header_chat_mode")
                    .debug_selector(|| "header_chat_mode".to_string())
                    .when(chat_toggle_enabled, |d| d.cursor_pointer())
                    .when(!chat_toggle_enabled && !chat_active, |d| d.opacity(0.45))
                    .tooltip(text_tooltip(match (chat_active, chat_toggle_enabled) {
                        (true, true) => {
                            "General chat (no project) — click to switch back to project mode"
                        }
                        (false, true) => "Switch to projectless Chat mode",
                        (true, false) if self.show_home => {
                            "General chat (no project) — wait for the turn to finish to switch"
                        }
                        (true, false) => {
                            "General chat (no project) — start a new chat to use a project"
                        }
                        (false, false) => "Wait for the turn to finish to switch to Chat mode",
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.show_home && !this.active_turn_running() {
                            this.toggle_chat_mode(cx);
                        }
                    }))
                    .child(chat_btn_visual),
            );
        }

        if !self.show_home {
            actions = actions.child(
                div()
                    .id("header_right_sidebar_toggle")
                    .debug_selector(|| "header_right_sidebar_toggle".to_string())
                    .cursor_pointer()
                    .tooltip(text_tooltip(crate::shortcuts::with_hint(
                        if self.is_right_sidebar_visible() {
                            "Hide context sidebar"
                        } else {
                            "Show context sidebar"
                        },
                        &self.preferences,
                        crate::shortcuts::ShortcutId::ToggleRightSidebar,
                    )))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_right_sidebar_and_save(cx);
                    }))
                    .child(mockup_icon_button(
                        theme,
                        "sidebar-right",
                        TITLEBAR_ACTION_ICON,
                        if self.is_right_sidebar_visible() {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text_muted
                        },
                        None,
                    )),
            );

            actions = actions.child(
                div()
                    .id("header_workbench_toggle")
                    .debug_selector(|| "header_workbench_toggle".to_string())
                    .cursor_pointer()
                    .tooltip(text_tooltip(crate::shortcuts::with_fixed_hint(
                        if self.workbench.open {
                            "Hide workbench panel"
                        } else {
                            "Show workbench panel"
                        },
                        "secondary-shift-r",
                    )))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_workbench(window, cx);
                    }))
                    .child(mockup_icon_button(
                        theme,
                        "panel-right",
                        TITLEBAR_ACTION_ICON,
                        if self.workbench.open {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text_muted
                        },
                        None,
                    )),
            );
        }

        bar.child(self.render_tab_strip(theme, "card_top_bar_drag", shell_bg, cx))
            .child(new_tab_button)
            .child(tab_overview_button)
            .child(actions)
    }
}
