//! Floating settings panel: page navigation on the left, a header with the
//! breadcrumb and page actions, and the active page's cards in one scrolling
//! column.

use gpui::prelude::FluentBuilder;
use gpui::*;

use super::*;
use crate::theme::RadiusTokens;

/// Navigation column width of the floating panel.
pub(super) const SETTINGS_NAV_WIDTH: f32 = 236.0;
/// Navigation width when the panel is too narrow for labels.
const SETTINGS_NAV_COMPACT_WIDTH: f32 = 52.0;
/// Below this panel width the navigation collapses to icons.
const SETTINGS_COMPACT_BREAKPOINT: f32 = 720.0;
/// Widest the card column grows.
pub(super) const SETTINGS_CONTENT_MAX_WIDTH: f32 = 760.0;
/// Header bar height.
const SETTINGS_HEADER_HEIGHT: f32 = 52.0;
/// Corner radius of a settings card.
const SETTINGS_CARD_RADIUS: f32 = RadiusTokens::CARD;

/// Small mono keycap, used for the search shortcut hint.
fn keycap(theme: &HermesTheme, label: &'static str) -> Div {
    div()
        .px(theme.space(5.0))
        .py(theme.space(1.0))
        .rounded(px(RadiusTokens::SM))
        .bg(theme.mockup_pill)
        .border_1()
        .border_color(theme.mockup_border)
        .font_family(theme.font_mono()[0].clone())
        .text_size(theme.font(11.0))
        .text_color(theme.mockup_text_dim)
        .child(label)
}

/// Heading above a card: its title and a short note.
fn card_heading(theme: &HermesTheme, title: &str, note: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.space(8.0))
        .px(theme.space(4.0))
        .pb(theme.space(10.0))
        .child(
            div()
                .text_size(theme.font(MockupTypeScale::BASE_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.mockup_text_bright)
                .child(title.to_string()),
        )
        .when(!note.is_empty(), |this| {
            this.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child(note.to_string()),
            )
        })
}

/// A whole card with free-form body (capabilities, ACP options, About).
fn standalone_card(theme: &HermesTheme, title: &str, note: &str, body: Div) -> Div {
    div()
        .w_full()
        .max_w(px(SETTINGS_CONTENT_MAX_WIDTH))
        .flex()
        .flex_col()
        .pb(theme.space(28.0))
        .child(card_heading(theme, title, note))
        .child(
            div()
                .px(theme.space(16.0))
                .py(theme.space(12.0))
                .rounded(px(SETTINGS_CARD_RADIUS))
                .bg(theme.mockup_surface)
                .border_1()
                .border_color(theme.mockup_border)
                .flex()
                .flex_col()
                .gap(theme.space(8.0))
                .child(body),
        )
}

impl SettingsModal {
    fn render_navigation(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: SettingsHandler,
        compact: bool,
    ) -> Stateful<Div> {
        let filtering = !self.search_query.trim().is_empty();
        let active_page = self.active_group();

        let search_handler = settings_click_handler(&on_action, SettingsInteraction::FocusSearch);
        let search = div()
            .id("settings_search")
            .debug_selector(|| "settings_search".to_string())
            .w_full()
            .h(px(32.0))
            .flex()
            .items_center()
            .gap(theme.space(8.0))
            .px(theme.space(10.0))
            .rounded(px(RadiusTokens::ROW))
            .bg(theme.mockup_canvas)
            .border_1()
            .border_color(if self.searching {
                theme.accent_blue
            } else {
                theme.mockup_border
            })
            .when(!self.busy, |this| {
                this.cursor_pointer()
                    .on_click(move |event, window, cx| search_handler(event, window, cx))
            })
            .when(compact, |this| this.justify_center().px_0())
            .child(crate::ui::icon_svg("search", 12.0).text_color(theme.mockup_text_dim))
            .when(!compact, |this| {
                this.child(
                    crate::ui::modals::text_input::input_content(
                        &self.search_query,
                        self.search_cursor,
                        self.search_anchor,
                        "Search settings",
                        false,
                        self.searching && !self.busy,
                        theme,
                    )
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(MockupTypeScale::BASE_SIZE)),
                )
                .child(keycap(theme, "/"))
            });

        let mut nav = div()
            .id("settings_navigation")
            .debug_selector(|| "settings_navigation".to_string())
            .w(px(if compact {
                SETTINGS_NAV_COMPACT_WIDTH
            } else {
                SETTINGS_NAV_WIDTH
            }))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(theme.space(1.0))
            .p(theme.space(8.0))
            .bg(theme.mockup_sidebar)
            .border_r_1()
            .border_color(theme.mockup_border)
            .child(search)
            .child(div().h(theme.space(10.0)));

        let page_row = |page: SettingsPage| {
            let selected = !filtering && active_page == page;
            let dirty = self.fields.iter().any(|field| {
                setting_descriptor(field.key()).section.page() == page && self.is_dirty(field)
            });
            let handler =
                settings_click_handler(&on_action, SettingsInteraction::SelectGroup(page));
            let selector = format!("settings_group_{}", page.id());
            let debug_selector = selector.clone();
            let mut row = div()
                .id(SharedString::from(selector))
                .debug_selector(move || debug_selector.clone())
                .h(px(32.0))
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(theme.space(10.0))
                .px(theme.space(10.0))
                .rounded(px(RadiusTokens::ROW))
                .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                .when(selected, |this| {
                    this.bg(theme.mockup_seg_active)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.mockup_text_bright)
                })
                .when(!selected, |this| {
                    this.text_color(theme.mockup_text_muted)
                        .when(!self.busy, |this| {
                            this.hover(|s| {
                                s.bg(theme.mockup_row_hover).text_color(theme.mockup_text)
                            })
                        })
                })
                .when(!self.busy, |this| {
                    this.cursor_pointer()
                        .on_click(move |event, window, cx| handler(event, window, cx))
                })
                .when(compact, |this| {
                    this.justify_center()
                        .px_0()
                        .tooltip(crate::ui::pill::text_tooltip(page.title().to_string()))
                })
                .child(
                    crate::ui::icon_svg(page.icon(), 14.0).text_color(if selected {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_dim
                    }),
                );
            if !compact {
                row = row.child(div().flex_1().min_w_0().child(page.title()));
                if dirty {
                    row = row.child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(theme.accent_blue),
                    );
                }
            }
            if selected {
                row = modal_press(row, page.id(), motion);
            }
            row
        };

        let mut heading = None;
        for page in SettingsPage::ALL {
            if page == SettingsPage::About {
                continue;
            }
            if page.heading() != heading {
                heading = page.heading();
                if let Some(heading) = heading {
                    nav = nav.child(if compact {
                        div()
                            .mx(theme.space(8.0))
                            .my(theme.space(8.0))
                            .h(px(1.0))
                            .bg(theme.mockup_border)
                    } else {
                        div()
                            .pt(theme.space(14.0))
                            .pb(theme.space(4.0))
                            .px(theme.space(10.0))
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text_dim)
                            .child(heading.title())
                    });
                }
            }
            nav = nav.child(page_row(page));
        }
        nav.child(div().flex_1().min_h(theme.space(12.0)))
            .child(page_row(SettingsPage::About))
    }

    fn render_header(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: &SettingsHandler,
        close_focus_handle: Option<&gpui::FocusHandle>,
    ) -> Div {
        let filtering = !self.search_query.trim().is_empty();
        let page_title = if filtering {
            let count = self.visible_indices().len();
            format!(
                "Search · {count} result{}",
                if count == 1 { "" } else { "s" }
            )
        } else {
            self.active_group().title().to_string()
        };

        // Settings apply as soon as they change; the header only reports
        // progress, and offers Retry / Revert when a save did not go through.
        let dirty = self.dirty_count();
        let validation_error = self.validation_error();
        let stuck = dirty > 0
            && !self.busy
            && !self.editing
            && self.capturing_keybind.is_none()
            && (self.error.is_some() || validation_error.is_some());
        let status = if let Some(err) = &validation_error {
            Some((err.clone(), theme.rose_fg()))
        } else if let Some(err) = self.error.as_ref().filter(|_| !self.load_failed) {
            Some((err.clone(), theme.rose_fg()))
        } else if self.busy {
            Some(("Saving…".to_string(), theme.mockup_text_muted))
        } else if self.editing && dirty > 0 {
            Some((
                "Enter to apply · Esc to cancel".to_string(),
                theme.mockup_text_muted,
            ))
        } else {
            // Routine confirmations ("saved", scan results) stay out of the
            // header: the rows already show the new values.
            None
        };

        let button = |id: &'static str, label: &'static str, enabled: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h(px(28.0))
                .px(theme.space(10.0))
                .flex_shrink_0()
                .rounded(px(RadiusTokens::CONTROL))
                .border_1()
                .border_color(theme.mockup_border_strong)
                .bg(theme.mockup_pill)
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if enabled {
                    theme.mockup_text
                } else {
                    theme.mockup_text_dim
                })
                .when(enabled, |this| {
                    this.cursor_pointer().hover(|s| {
                        s.bg(theme.mockup_pill_hover)
                            .text_color(theme.mockup_text_bright)
                    })
                })
                .when(!enabled, |this| this.opacity(0.6))
                .child(label)
        };

        let mut actions = div()
            .flex()
            .items_center()
            .gap(theme.space(8.0))
            .flex_shrink_0();
        if stuck {
            let discard_handler = settings_click_handler(on_action, SettingsInteraction::Discard);
            actions = actions.child(modal_press(
                button("settings_discard_button", "Revert", true)
                    .on_click(move |event, window, cx| discard_handler(event, window, cx)),
                "settings_discard_press",
                motion,
            ));
            if validation_error.is_none() {
                let save_handler = settings_click_handler(on_action, SettingsInteraction::Save);
                actions = actions.child(modal_press(
                    button("settings_save_row", "Retry", true)
                        .bg(theme.accent_blue)
                        .border_color(theme.accent_blue)
                        .text_color(theme.accent_contrast_fg())
                        .on_click(move |event, window, cx| save_handler(event, window, cx)),
                    "settings_save_press",
                    motion,
                ));
            }
        } else if !filtering && self.page_has_device_settings() {
            let can_restore = self.can_restore_defaults();
            let restore_handler =
                settings_click_handler(on_action, SettingsInteraction::RestoreDefaults);
            actions = actions.child(
                button("settings_restore_defaults", "Restore defaults", can_restore).when(
                    can_restore,
                    |this| {
                        this.on_click(move |event, window, cx| restore_handler(event, window, cx))
                    },
                ),
            );
        }

        let close_handler = settings_click_handler(on_action, SettingsInteraction::Close);
        let mut close = div()
            .id("settings_close_button")
            .debug_selector(|| "settings_close_button".to_string())
            .size(px(28.0))
            .flex_shrink_0()
            .rounded(px(RadiusTokens::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme.mockup_text_muted)
            .hover(|s| {
                s.bg(theme.mockup_row_hover)
                    .text_color(theme.mockup_text_bright)
            })
            .cursor_pointer()
            .tooltip(crate::ui::pill::text_tooltip("Close (Esc)".to_string()))
            .on_click(move |event, window, cx| close_handler(event, window, cx))
            .child(crate::ui::icon_svg("x", 14.0));
        if let Some(handle) = close_focus_handle {
            close = close.track_focus(handle);
        }

        div()
            .debug_selector(|| "settings_header".to_string())
            .h(px(SETTINGS_HEADER_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(theme.space(12.0))
            .pl(theme.space(20.0))
            .pr(theme.space(12.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(theme.space(6.0))
                    .text_size(theme.font(MockupTypeScale::BASE_SIZE))
                    .child(div().text_color(theme.mockup_text_dim).child("Settings"))
                    .child(div().text_color(theme.mockup_text_dim).child("/"))
                    .child(
                        div()
                            .debug_selector(|| "settings_title".to_string())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text_bright)
                            .child(page_title),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "settings_status".to_string())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .when_some(status, |this, (note, color)| {
                        this.text_color(color).child(note)
                    }),
            )
            .child(actions)
            .child(close)
    }

    /// "Rescan" in the Backends card heading.
    fn render_rescan_button(
        &self,
        theme: &HermesTheme,
        on_action: &SettingsHandler,
    ) -> Stateful<Div> {
        let handler = settings_click_handler(
            on_action,
            SettingsInteraction::Activate("desktop.action.agent.refresh"),
        );
        div()
            .id("settings_rescan_agents")
            .debug_selector(|| "settings_rescan_agents".to_string())
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(theme.space(4.0))
            .px(theme.space(8.0))
            .py(theme.space(2.0))
            .rounded(px(RadiusTokens::CONTROL))
            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
            .text_color(theme.mockup_text_muted)
            .when(!self.busy, |this| {
                this.cursor_pointer()
                    .hover(|s| {
                        s.bg(theme.mockup_row_hover)
                            .text_color(theme.mockup_text_bright)
                    })
                    .on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(crate::ui::icon_svg("refresh", 12.0))
            .child("Rescan")
    }

    fn render_capabilities_card(&self, theme: &HermesTheme) -> Div {
        let section = SettingsSection::Capabilities;
        let body = if self.harness_capabilities.is_empty() {
            div()
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child("No active harness capabilities reported yet.")
        } else {
            let mut chips = div().flex().flex_wrap().gap(theme.space(6.0));
            for (name, supported) in &self.harness_capabilities {
                chips = chips.child(
                    div()
                        .px(theme.space(8.0))
                        .py(theme.space(2.0))
                        .rounded(px(RadiusTokens::CHIP))
                        .border_1()
                        .border_color(theme.mockup_border)
                        .bg(if *supported {
                            theme.mockup_pill
                        } else {
                            theme.transparent()
                        })
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(if *supported {
                            theme.sage_fg()
                        } else {
                            theme.mockup_text_dim
                        })
                        .child(name.clone()),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(theme.space(8.0))
                .when(!self.harness_name.is_empty(), |this| {
                    this.child(
                        div()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child(self.harness_name.clone()),
                    )
                })
                .child(chips)
        };
        standalone_card(theme, section.title(), section.description(), body)
            .debug_selector(|| "settings_capabilities".to_string())
    }

    fn render_config_options_card(&self, theme: &HermesTheme, on_action: &SettingsHandler) -> Div {
        let config_rows = self.parse_session_config_options();
        let mut body = div().flex().flex_col().gap(theme.space(12.0));
        if config_rows.is_empty() {
            let pretty = serde_json::to_string_pretty(&self.session_config_options)
                .unwrap_or_else(|_| self.session_config_options.to_string());
            body = body.child(
                div()
                    .text_size(theme.font(11.0))
                    .font_family(theme.font_mono()[0].clone())
                    .text_color(theme.mockup_text_dim)
                    .child(pretty),
            );
        }
        for row in &config_rows {
            let choices: Vec<(String, String)> = if row.is_boolean() {
                vec![
                    ("true".to_string(), "On".to_string()),
                    ("false".to_string(), "Off".to_string()),
                ]
            } else {
                row.choices
                    .iter()
                    .map(|choice| (choice.value.clone(), choice.label.clone()))
                    .collect()
            };
            let mut choices_row = div().flex().flex_wrap().gap(theme.space(SpaceTokens::SM));
            for (value, label) in choices {
                let selected = value == row.current;
                let handler = settings_click_handler(
                    on_action,
                    SettingsInteraction::SetConfigOption(row.id.clone(), value.clone()),
                );
                let selector = format!(
                    "config_opt_{}_{}",
                    row.id.replace(['.', ':', '/', ' '], "_"),
                    value.replace(['.', ':', '/', ' '], "_")
                );
                let debug_selector = selector.clone();
                let description = row
                    .choices
                    .iter()
                    .find(|choice| choice.value == value)
                    .and_then(|choice| choice.description.clone());
                let mut chip = div()
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug_selector.clone())
                    .px(theme.space(SpaceTokens::MD))
                    .py(theme.space(SpaceTokens::XS))
                    .rounded(px(RadiusTokens::CONTROL))
                    .border_1()
                    .border_color(if selected {
                        theme.accent_blue
                    } else {
                        theme.mockup_border
                    })
                    .bg(if selected {
                        theme.mockup_seg_active
                    } else {
                        theme.transparent()
                    })
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(if selected {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| handler(event, window, cx))
                    .child(label);
                if let Some(description) = description {
                    chip = chip.tooltip(crate::ui::pill::text_tooltip(description));
                }
                choices_row = choices_row.child(chip);
            }
            let role = match row.role {
                Some(ConfigOptionRole::Reasoning) => Some("reasoning"),
                Some(ConfigOptionRole::Mode) => Some("mode"),
                None => None,
            };
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space(SpaceTokens::XS))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.space(SpaceTokens::MD))
                            .child(
                                div()
                                    .text_size(theme.font(MockupTypeScale::BASE_SIZE))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text)
                                    .child(row.label.clone()),
                            )
                            .when_some(role, |line, role| {
                                line.child(
                                    div()
                                        .px(theme.space(SpaceTokens::SM))
                                        .rounded(px(RadiusTokens::CHIP))
                                        .bg(theme.mockup_pill)
                                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                        .text_color(theme.accent_blue())
                                        .child(role),
                                )
                            }),
                    )
                    .when_some(row.description.clone(), |card, description| {
                        card.child(
                            div()
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child(description),
                        )
                    })
                    .child(choices_row),
            );
        }
        standalone_card(
            theme,
            "Session options",
            "Applied to the active session",
            body,
        )
        .debug_selector(|| "settings_session_options".to_string())
    }

    fn render_about_card(&self, theme: &HermesTheme) -> Div {
        let line = |label: &'static str, value: String| {
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(theme.space(16.0))
                .child(
                    div()
                        .w(px(120.0))
                        .flex_shrink_0()
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text)
                        .child(if value.is_empty() {
                            "—".to_string()
                        } else {
                            value
                        }),
                )
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(line("Version", env!("CARGO_PKG_VERSION").to_string()))
            .child(line("Config file", self.path.clone()))
            .child(line("Workspace", self.workspace.clone()))
            .child(line("Data directory", self.data_dir.clone()));
        let section = SettingsSection::About;
        standalone_card(theme, section.title(), section.description(), body)
            .debug_selector(|| "settings_about".to_string())
    }

    /// Renders the floating settings panel. `compact` collapses the
    /// navigation to icons for narrow windows.
    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: SettingsHandler,
        close_focus_handle: Option<&gpui::FocusHandle>,
        panel_width: Pixels,
    ) -> Div {
        let filtering = !self.search_query.trim().is_empty();
        let active_page = self.active_group();
        let compact = panel_width < px(SETTINGS_COMPACT_BREAKPOINT);

        let mut main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas)
            .child(self.render_header(theme, motion, &on_action, close_focus_handle));

        if self.load_failed {
            main = main.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(theme.space(20.0))
                    .py(theme.space(8.0))
                    .bg(theme.mockup_dock)
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_col()
                    .gap(theme.space(2.0))
                    .child(
                        div()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Runtime offline — showing local device settings only."),
                    )
                    .when_some(self.error.clone(), |this, error| {
                        this.child(
                            div()
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.rose_fg())
                                .child(error),
                        )
                    }),
            );
        }

        // The result of an action (a scan, a cleanup, a key saved) shows on
        // the page it was started from.
        if let Some(notice) = self
            .status
            .clone()
            .filter(|_| !filtering && self.status_page == Some(active_page) && self.error.is_none())
        {
            main = main.child(
                div()
                    .debug_selector(|| "settings_notice".to_string())
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .px(theme.space(20.0))
                    .py(theme.space(8.0))
                    .bg(theme.mockup_dock)
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .child(crate::ui::icon_svg("info", 12.0).text_color(theme.mockup_text_dim))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .text_color(theme.mockup_text_muted)
                            .child(notice),
                    ),
            );
        }

        let visible_indices = self.visible_indices();
        let query = self.search_query.to_lowercase();
        let show_caps = (!filtering && active_page == SettingsPage::Agents)
            || (filtering
                && !self.harness_capabilities.is_empty()
                && ["capab", "harness", "support"]
                    .iter()
                    .any(|needle| query.contains(needle)));
        let show_config = !self.session_config_options.is_null()
            && ((!filtering && active_page == SettingsPage::Models)
                || (filtering
                    && ["config", "option", "acp", "session"]
                        .iter()
                        .any(|needle| query.contains(needle))));
        let show_about = !filtering && active_page == SettingsPage::About;
        let extra_cards = show_caps || show_config || show_about;

        let waiting_for_runtime = !active_page.has_local_settings()
            && self
                .fields
                .iter()
                .all(|field| is_desktop_setting(field.key()))
            && !self.load_failed;
        let has_visible_runtime_row = visible_indices.iter().any(|index| {
            self.fields[*index].is_action()
                || matches!(self.fields[*index], SettingField::Info { .. })
        });
        let can_show_rows = !self.fields.is_empty()
            && (!self.load_failed
                || active_page.has_local_settings()
                || filtering
                || has_visible_runtime_row);

        let empty_message = if waiting_for_runtime && visible_indices.is_empty() {
            Some("Loading settings…".to_string())
        } else if visible_indices.is_empty() && !extra_cards {
            Some(if filtering {
                format!("No settings match “{}”", self.search_query.trim())
            } else if self.load_failed {
                "Connect to the runtime to change these settings.".to_string()
            } else {
                "No items are available on this page.".to_string()
            })
        } else {
            None
        };

        if let Some(message) = empty_message {
            main = main.child(
                div()
                    .debug_selector(|| "settings_no_results".to_string())
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme.font(MockupTypeScale::BASE_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child(message),
            );
        } else {
            // Every setting row is a direct child of the scroll container so
            // `scroll_to_item` indexes line up with `visible_indices`; card
            // headings and edges are drawn by the rows themselves.
            let mut list = div()
                .id("settings_list")
                .debug_selector(|| "settings_list".to_string())
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll_handle)
                .flex()
                .flex_col()
                .items_center()
                .px(theme.space(24.0))
                .pt(theme.space(20.0))
                .pb(theme.space(8.0));

            let selected_provider = self.fields.iter().find_map(|field| match field {
                SettingField::Text { key, value, .. } if *key == "model.cloudProvider" => {
                    Some(value.as_str())
                }
                _ => None,
            });

            let rows = if can_show_rows {
                visible_indices.as_slice()
            } else {
                &[]
            };
            // A card is a run of rows sharing a section (or, in search, a
            // page).
            let group_of = |index: usize| {
                let field = &self.fields[index];
                let section = setting_descriptor(field.key()).section;
                if filtering {
                    (
                        section.page().title().to_string(),
                        section.page().description(),
                    )
                } else if section == SettingsSection::Keyboard {
                    let group = ShortcutId::from_setting_key(field.key())
                        .map_or("Shortcuts", ShortcutId::group);
                    let note = if group == "Chat" {
                        section.description()
                    } else {
                        ""
                    };
                    (group.to_string(), note)
                } else if section == SettingsSection::AgentDefaults {
                    // One card per installed agent ("Codex — default model").
                    let agent = field
                        .label()
                        .split_once(" — ")
                        .map_or(field.label(), |(agent, _)| agent);
                    (agent.to_string(), "What new chats on this agent start with")
                } else {
                    (section.title().to_string(), section.description())
                }
            };
            for (position, &index) in rows.iter().enumerate() {
                let field = &self.fields[index];
                let group = group_of(index);
                let first = position == 0 || group_of(rows[position - 1]) != group;
                let last = position + 1 == rows.len() || group_of(rows[position + 1]) != group;
                let row_el = render_setting_row(
                    field,
                    index,
                    index == self.selected,
                    self.editing && !self.searching,
                    self.capturing_keybind,
                    self.selection_anchor,
                    self.busy,
                    filtering,
                    self.open_dropdown.as_deref() == Some(field.key()),
                    &self.dropdown_scroll_handle,
                    &self.model_catalog,
                    &self.providers,
                    selected_provider,
                    &self.originals,
                    &self.provider_drafts,
                    &self.tool_policy_drafts,
                    &self.skill_drafts,
                    self.provider_delete_confirmation.as_deref(),
                    RowPlacement {
                        first,
                        last,
                        focus_visible: self.focus_visible,
                        resettable: self.can_reset(index),
                        error: self.row_error(index),
                        highlight: filtering.then(|| self.search_query.clone()),
                    },
                    self.motion_preview_run,
                    self.storage_breakdown.as_ref(),
                    theme,
                    motion,
                    on_action.clone(),
                );
                let piece_selector = format!("settings_card_piece_{index}");
                // Width comes from flex stretch, not `w_full`: a percentage
                // under the column's `max_w` would resolve against the
                // unclamped list width and spill past the card.
                let piece = div()
                    .debug_selector(move || piece_selector.clone())
                    .flex()
                    .flex_col()
                    .bg(theme.mockup_surface)
                    .border_color(theme.mockup_border)
                    .border_l_1()
                    .border_r_1()
                    .border_b_1()
                    .when(first, |this| {
                        this.border_t_1().rounded_t(px(SETTINGS_CARD_RADIUS))
                    })
                    .when(last, |this| this.rounded_b(px(SETTINGS_CARD_RADIUS)))
                    .child(row_el);
                list = list.child(
                    div()
                        .w_full()
                        .max_w(px(SETTINGS_CONTENT_MAX_WIDTH))
                        .flex()
                        .flex_col()
                        .when(first, |this| {
                            let mut heading = card_heading(theme, &group.0, group.1);
                            let section = setting_descriptor(field.key()).section;
                            if !filtering && section == SettingsSection::Agents {
                                heading = heading
                                    .child(div().flex_1())
                                    .child(self.render_rescan_button(theme, &on_action));
                            }
                            this.child(heading)
                        })
                        .child(piece)
                        .when(last, |this| this.pb(theme.space(28.0))),
                );
            }

            if show_config {
                list = list.child(self.render_config_options_card(theme, &on_action));
            }
            if show_caps {
                list = list.child(self.render_capabilities_card(theme));
            }
            if show_about {
                list = list.child(self.render_about_card(theme));
            }
            main = main.child(list);
        }

        div()
            .debug_selector(|| "settings_content".to_string())
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(self.render_navigation(theme, motion, on_action.clone(), compact))
            .child(main)
    }
}
