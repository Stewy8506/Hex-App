use super::*;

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
            .tooltip(text_tooltip(if self.shell.sidebar_collapsed {
                "Show sidebar (\u{2318}B)"
            } else {
                "Hide sidebar (\u{2318}B)"
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_sidebar_and_save(cx);
            }))
            .child(sidebar_icon);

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

    pub(super) fn render_sidebar_top_bar(&self) -> Div {
        div()
            .debug_selector(|| "sidebar_top_bar".to_string())
            .w_full()
            .h(px(crate::ui::shell::HEADER_HEIGHT))
            .flex_none()
            .child(platform::titlebar_drag_region("sidebar_top_drag").size_full())
    }

    pub(super) fn render_card_titlebar(
        &self,
        theme: &HermesTheme,
        collapsed_progress: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut bar = div()
            .debug_selector(|| if self.show_home { "home_top_bar" } else { "session_header" }.to_string())
            .relative()
            .w_full()
            .h(px(38.0))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .pl(px(8.0))
            .pr(px(12.0));

        if collapsed_progress > 0.01 {
            let gutter_w = (crate::ui::shell::TRAFFIC_LIGHT_GUTTER
                - crate::ui::sidebar::SIDEBAR_RAIL_WIDTH)
                .max(0.0);
            let nav_cluster_w = gutter_w + 100.0;
            bar = bar.child(
                platform::titlebar_drag_region("card_nav_spacer")
                    .h_full()
                    .w(px(nav_cluster_w * collapsed_progress))
                    .flex_none(),
            );
        }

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
                crate::ui::shell::HEADER_ICON,
                if self.show_tab_overview {
                    theme.mockup_text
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
            .gap(px(2.0))
            .child(new_tab_button)
            .child(tab_overview_button);

        if !self.show_home {
            actions = actions.child(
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
            );
        }

        bar.child(self.render_tab_strip(theme, "card_top_bar_drag", cx))
            .child(actions)
    }
}
