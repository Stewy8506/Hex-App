//! Agent / Harness picker modal opened from the sidebar Agent pill.
//!
//! Lists every built-in, discovered, and registry-backed coding agent harness
//! (`HEX Agent`, `Claude Code`, `Codex`, `Gemini CLI`, `Kiro`, `OpenCode`, …),
//! shows capability badges, activates installed agents for new tabs/sessions,
//! and surfaces inline install instructions for missing backends.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use hex_harness::HarnessCapabilities;

use crate::harness::launch::HarnessCandidate;
use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::{modal_press, ModalMotion};

pub const AGENT_PICKER_WIDTH: f32 = 468.0;

#[derive(Debug, Clone, PartialEq)]
pub struct AgentPickerRow {
    pub id: String,
    pub name: String,
    pub kind_label: String,
    pub available: bool,
    pub active: bool,
    pub install_hint: String,
    pub capabilities: Option<HarnessCapabilities>,
}

impl AgentPickerRow {
    pub fn from_candidate(
        candidate: &HarnessCandidate,
        active_id: &str,
        capabilities: Option<HarnessCapabilities>,
    ) -> Self {
        Self {
            id: candidate.id.clone(),
            name: candidate.name.clone(),
            kind_label: candidate.kind.display_name().to_string(),
            available: candidate.available,
            active: candidate.id == active_id,
            install_hint: candidate.install_hint.clone(),
            capabilities,
        }
    }

    pub fn capability_summary(&self) -> String {
        let Some(caps) = self.capabilities else {
            return format!("{} · not installed", self.kind_label);
        };
        let mut items = vec![self.kind_label.as_str(), "streaming"];
        if caps.approvals {
            items.push("approvals");
        }
        if caps.modes {
            items.push("modes");
        }
        if caps.session_resume {
            items.push("resume");
        }
        if caps.session_fork {
            items.push("fork");
        }
        if caps.teams {
            items.push("teams");
        }
        items.join(" · ")
    }
}

#[derive(Debug, Clone)]
pub enum AgentPickerInteraction {
    Select(String),
    Rescan,
    OpenSettings,
    CopyInstallHint(String),
    Dismiss,
}

pub type AgentPickerHandler =
    Rc<dyn Fn(AgentPickerInteraction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, PartialEq)]
pub struct AgentPickerModal {
    pub rows: Vec<AgentPickerRow>,
    pub selected_index: usize,
    pub status_banner: Option<String>,
    pub install_banner: Option<(String, String)>,
}

impl AgentPickerModal {
    pub fn new(rows: Vec<AgentPickerRow>) -> Self {
        let selected_index = rows.iter().position(|row| row.active).unwrap_or(0);
        Self {
            rows,
            selected_index,
            status_banner: None,
            install_banner: None,
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            self.selected_index = 0;
            return;
        }
        let len = self.rows.len() as isize;
        let current = self.selected_index.min(self.rows.len() - 1) as isize;
        self.selected_index = (current + delta).rem_euclid(len) as usize;
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.rows
            .get(self.selected_index)
            .map(|row| row.id.as_str())
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: &AgentPickerHandler,
    ) -> Stateful<Div> {
        let close_handler = on_action.clone();
        let rescan_handler = on_action.clone();
        let settings_handler = on_action.clone();

        let mut card = div()
            .id("agent_picker_modal")
            .debug_selector(|| "agent_picker_modal".to_string())
            .w(px(AGENT_PICKER_WIDTH))
            .max_w(px(520.0))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon_svg("hex", 16.0).text_color(theme.accent_blue))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(theme.font(14.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.mockup_text_bright)
                                            .child("Switch agent"),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme.font(11.5))
                                            .text_color(theme.mockup_text_dim)
                                            .child("Choose which coding agent new tabs and chats use."),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("agent_picker_close")
                            .cursor_pointer()
                            .size(px(24.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme.mockup_row_hover))
                            .on_click(move |event, window, cx| {
                                close_handler(AgentPickerInteraction::Dismiss, event, window, cx)
                            })
                            .child(icon_svg("x", 13.0).text_color(theme.mockup_text_muted)),
                    ),
            );

        if let Some(status) = &self.status_banner {
            card = card.child(
                div()
                    .mx(px(12.0))
                    .mt(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_border_strong)
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text)
                    .child(status.clone()),
            );
        }

        if let Some((name, hint)) = &self.install_banner {
            let copy_hint = hint.clone();
            let copy_handler = on_action.clone();
            card = card.child(
                div()
                    .mx(px(12.0))
                    .mt(px(10.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(8.0))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_accent_border)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(theme.font(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text_bright)
                                    .child(format!("{name} is not installed")),
                            )
                            .child(
                                div()
                                    .id("agent_picker_copy_hint")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .bg(theme.mockup_pill)
                                    .hover(|s| s.bg(theme.mockup_pill_hover))
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.accent_blue)
                                    .on_click(move |event, window, cx| {
                                        copy_handler(
                                            AgentPickerInteraction::CopyInstallHint(
                                                copy_hint.clone(),
                                            ),
                                            event,
                                            window,
                                            cx,
                                        )
                                    })
                                    .child("Copy command"),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme.font_mono()[0].clone())
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text_muted)
                            .child(hint.clone()),
                    ),
            );
        }

        let mut list = div()
            .id("agent_picker_list")
            .max_h(px(360.0))
            .overflow_y_scroll()
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0));

        for (index, row) in self.rows.iter().enumerate() {
            let selected = index == self.selected_index;
            let row_id = row.id.clone();
            let select_handler = on_action.clone();
            let icon_name = match row.id.as_str() {
                "hex" => "hex",
                "claude-native" | "claude-acp" => "sparkles",
                "codex" => "terminal",
                _ => "chat",
            };
            let badge_label = if row.active {
                "Active"
            } else if row.available {
                "Use"
            } else {
                "Install"
            };

            let item = div()
                .id(SharedString::from(format!("agent_row_{}", row.id)))
                .debug_selector({
                    let id = row.id.clone();
                    move || format!("agent_row_{id}")
                })
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .when(row.active || selected, |d| {
                    d.bg(if row.active {
                        theme.mockup_seg_active
                    } else {
                        theme.mockup_row_hover
                    })
                })
                .when(!row.active && !selected, |d| {
                    d.hover(|s| s.bg(theme.mockup_row_hover))
                })
                .when(selected, |d| d.border_1().border_color(theme.focus_ring()))
                .on_click(move |event, window, cx| {
                    select_handler(
                        AgentPickerInteraction::Select(row_id.clone()),
                        event,
                        window,
                        cx,
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .size(px(28.0))
                                .rounded(px(7.0))
                                .bg(theme.mockup_dock)
                                .border_1()
                                .border_color(theme.mockup_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_svg(icon_name, 14.0).text_color(if row.active {
                                    theme.accent_blue
                                } else if row.available {
                                    theme.mockup_text
                                } else {
                                    theme.mockup_text_dim
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(theme.font(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if row.available {
                                            theme.mockup_text_bright
                                        } else {
                                            theme.mockup_text_muted
                                        })
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(row.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(theme.font(11.5))
                                        .text_color(theme.mockup_text_dim)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(row.capability_summary()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(9.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(if row.active {
                            theme.mockup_accent_chip_bg
                        } else {
                            theme.mockup_pill
                        })
                        .border_1()
                        .border_color(if row.active {
                            theme.mockup_accent_border
                        } else {
                            theme.mockup_border_strong
                        })
                        .text_size(theme.font(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if row.active {
                            theme.accent_blue
                        } else if row.available {
                            theme.mockup_text
                        } else {
                            theme.mockup_text_dim
                        })
                        .child(badge_label),
                );
            list = list.child(item);
        }

        card = card.child(list).child(
            div()
                .px(px(14.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(theme.mockup_border)
                .flex()
                .items_center()
                .justify_between()
                .child(modal_press(
                    div()
                        .id("agent_picker_rescan")
                        .debug_selector(|| "agent_picker_rescan".to_string())
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(theme.mockup_pill)
                        .hover(|s| s.bg(theme.mockup_pill_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text)
                        .on_click(move |event, window, cx| {
                            rescan_handler(AgentPickerInteraction::Rescan, event, window, cx)
                        })
                        .child(icon_svg("refresh", 12.0).text_color(theme.mockup_text_muted))
                        .child("Rescan"),
                    "agent_picker_rescan_press",
                    motion,
                ))
                .child(modal_press(
                    div()
                        .id("agent_picker_settings")
                        .debug_selector(|| "agent_picker_settings".to_string())
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(theme.mockup_pill)
                        .hover(|s| s.bg(theme.mockup_pill_hover))
                        .cursor_pointer()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .on_click(move |event, window, cx| {
                            settings_handler(
                                AgentPickerInteraction::OpenSettings,
                                event,
                                window,
                                cx,
                            )
                        })
                        .child("Agent settings"),
                    "agent_picker_settings_press",
                    motion,
                )),
        );

        card
    }
}
