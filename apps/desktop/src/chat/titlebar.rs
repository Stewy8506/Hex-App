use super::*;

impl ChatView {
    pub(super) fn render_nav_cluster(
        &self,
        theme: &HermesTheme,
        toggle_id: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_back = self.can_go_back();
        let can_forward = self.can_go_forward();
        let sidebar_toggle = div()
            .id(toggle_id)
            .debug_selector(move || toggle_id.to_string())
            .cursor_pointer()
            .tooltip(text_tooltip("Toggle sidebar (\u{2318}B)"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_sidebar_and_save(cx);
            }))
            .child(mockup_icon_button(
                theme,
                "sidebar",
                crate::ui::shell::HEADER_ICON,
                theme.mockup_text_muted,
                None,
            ));

        let mut back_btn = div()
            .id("nav_back")
            .debug_selector(|| "nav_back".to_string())
            .tooltip(text_tooltip("Back"))
            .child(mockup_icon_button(
                theme,
                "arrow-left",
                crate::ui::shell::HEADER_ICON,
                if can_back {
                    theme.mockup_text_muted
                } else {
                    theme.mockup_text_dim
                },
                None,
            ));
        if can_back {
            back_btn = back_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.navigate_back(cx)));
        } else {
            back_btn = back_btn.opacity(0.4);
        }

        let mut forward_btn = div()
            .id("nav_forward")
            .debug_selector(|| "nav_forward".to_string())
            .tooltip(text_tooltip("Forward"))
            .child(mockup_icon_button(
                theme,
                "arrow-right",
                crate::ui::shell::HEADER_ICON,
                if can_forward {
                    theme.mockup_text_muted
                } else {
                    theme.mockup_text_dim
                },
                None,
            ));
        if can_forward {
            forward_btn = forward_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.navigate_forward(cx)));
        } else {
            forward_btn = forward_btn.opacity(0.4);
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

    pub(super) fn render_sidebar_titlebar_cap(
        &self,
        theme: &HermesTheme,
        visible_sidebar: f32,
        sidebar_alpha: f32,
    ) -> Div {
        div()
            .debug_selector(|| "titlebar_sidebar_cap".to_string())
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(visible_sidebar))
            .opacity(sidebar_alpha)
            .bg(theme.mockup_sidebar)
            .border_r_1()
            .border_color(theme.mockup_border)
    }

    pub(super) fn render_window_titlebar(
        &self,
        theme: &HermesTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let sidebar_width = self.effective_sidebar_width(window);
        let (sidebar_width_key, sidebar_opacity) = self.sidebar_motion_keys(cx);
        let sidebar_progress = motion::MotionSystem::value(cx, sidebar_width_key).clamp(0.0, 1.0);
        let sidebar_alpha = motion::MotionSystem::value(cx, sidebar_opacity).clamp(0.0, 1.0);
        let show_sidebar_cap =
            !self.shell.sidebar_collapsed || sidebar_progress > 0.0 || sidebar_alpha > 0.0;
        let visible_sidebar = sidebar_width * sidebar_progress;

        if self.show_home {
            let new_tab_button = div()
                .id("home_new_tab_button")
                .debug_selector(|| "home_new_tab_button".to_string())
                .cursor_pointer()
                .tooltip(text_tooltip("New tab (\u{2318}T)"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_new_tab(cx);
                }))
                .child(mockup_icon_button(
                    theme,
                    "plus",
                    home::TOP_BAR_ICON_SIZE,
                    theme.mockup_text_muted,
                    None,
                ));
            let tab_overview_button = div()
                .id("home_tab_overview_button")
                .debug_selector(|| "home_tab_overview_button".to_string())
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
                    home::TOP_BAR_ICON_SIZE,
                    if self.show_tab_overview {
                        theme.mockup_text
                    } else {
                        theme.mockup_text_muted
                    },
                    None,
                ));

            return div()
                .debug_selector(|| "home_top_bar".to_string())
                .relative()
                .w_full()
                .h(px(home::TOP_BAR_HEIGHT))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pr(px(home::TOP_BAR_PADDING_X))
                .when(show_sidebar_cap, |bar| {
                    bar.child(self.render_sidebar_titlebar_cap(
                        theme,
                        visible_sidebar,
                        sidebar_alpha,
                    ))
                })
                .child(
                    div()
                        .h_full()
                        .flex_none()
                        .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                            left.min_w(px(visible_sidebar))
                        })
                        .flex()
                        .flex_row()
                        .items_center()
                        .child(
                            platform::titlebar_drag_region("home_traffic_gutter")
                                .w(px(crate::ui::shell::TRAFFIC_LIGHT_GUTTER))
                                .flex_none(),
                        )
                        .child(self.render_nav_cluster(theme, "home_sidebar_toggle", cx))
                        .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                            left.child(
                                platform::titlebar_drag_region("home_sidebar_cap_drag")
                                    .flex_1()
                                    .min_w_0(),
                            )
                        }),
                )
                .child(self.render_tab_strip(theme, "home_top_bar_drag", cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(new_tab_button)
                        .child(tab_overview_button),
                );
        }

        div()
            .debug_selector(|| "session_header".to_string())
            .relative()
            .w_full()
            .h(px(crate::ui::shell::HEADER_HEIGHT))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .when(show_sidebar_cap, |bar| {
                bar.child(self.render_sidebar_titlebar_cap(theme, visible_sidebar, sidebar_alpha))
            })
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                        left.min_w(px(visible_sidebar))
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        platform::titlebar_drag_region("header_traffic_gutter")
                            .w(px(crate::ui::shell::TRAFFIC_LIGHT_GUTTER))
                            .flex_none(),
                    )
                    .child(self.render_nav_cluster(theme, "header_toggle", cx))
                    .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                        left.child(
                            platform::titlebar_drag_region("header_sidebar_cap_drag")
                                .flex_1()
                                .min_w_0(),
                        )
                    }),
            )
            .child(
                platform::titlebar_drag_region("header_left_drag_gutter")
                    .w(px(12.0))
                    .flex_none(),
            )
            .child(self.render_tab_strip(theme, "header_drag_region", cx))
            .child(
                div()
                    .w(px(crate::ui::shell::HEADER_ACTIONS_WIDTH))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .pr(px(crate::ui::shell::HEADER_PADDING_X))
                    .child(
                        div()
                            .id("header_new_tab")
                            .debug_selector(|| "header_new_tab".to_string())
                            .cursor_pointer()
                            .tooltip(text_tooltip("New tab (\u{2318}T)"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_new_tab(cx);
                            }))
                            .child(mockup_icon_button(
                                theme,
                                "plus",
                                crate::ui::shell::HEADER_ICON,
                                theme.mockup_text_muted,
                                None,
                            )),
                    )
                    .child(
                        div()
                            .id("header_tab_overview")
                            .debug_selector(|| "header_tab_overview".to_string())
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
                                crate::ui::shell::HEADER_ICON,
                                if self.show_tab_overview {
                                    theme.mockup_text
                                } else {
                                    theme.mockup_text_muted
                                },
                                None,
                            )),
                    )
                    .child(
                        div()
                            .id("header_right_sidebar_toggle")
                            .debug_selector(|| "header_right_sidebar_toggle".to_string())
                            .cursor_pointer()
                            .tooltip(text_tooltip(if self.is_right_sidebar_visible() {
                                "Hide context sidebar (\u{21e7}\u{2318}B)"
                            } else {
                                "Show context sidebar (\u{21e7}\u{2318}B)"
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_right_sidebar_and_save(cx);
                            }))
                            .child(mockup_icon_button(
                                theme,
                                "sidebar-right",
                                crate::ui::shell::HEADER_ICON,
                                if self.is_right_sidebar_visible() {
                                    theme.mockup_text
                                } else {
                                    theme.mockup_text_muted
                                },
                                None,
                            )),
                    ),
            )
    }
}
