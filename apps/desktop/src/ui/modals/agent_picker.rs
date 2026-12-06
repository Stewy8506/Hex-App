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

pub const AGENT_PICKER_WIDTH: f32 = 288.0;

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

    /// Clean, human-readable title shown in the switcher dropdown.
    pub fn display_name(&self) -> &str {
        match self.id.as_str() {
            "hex" => "HEX",
            "claude-native" => "Claude Code",
            "claude-acp" => "Claude Code (ACP)",
            "codex" => "Codex",
            "gemini" => "Gemini CLI",
            "qoder" => "Qoder",
            _ => self.name.as_str(),
        }
    }

    /// Concise 3–5 word tagline mirroring ChatGPT's switcher rows.
    pub fn subtitle(&self) -> &'static str {
        if !self.available {
            return "Not installed · click for setup";
        }
        match self.id.as_str() {
            "hex" => "Create, code, and coordinate",
            "claude-native" => "Anthropic agentic coding",
            "claude-acp" => "ACP fallback via npx",
            "codex" => "Build, debug, and ship",
            "gemini" => "Reason and edit with Gemini",
            "qoder" => "Agentic coding with Qoder",
            "kiro" => "Specs and code with Kiro",
            "opencode" => "Open terminal coding agent",
            "uvx-agent" => "Python ACP coding agent",
            _ => "External coding harness",
        }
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
        focus_handle: Option<&gpui::FocusHandle>,
    ) -> Stateful<Div> {
        let rescan_handler = on_action.clone();
        let settings_handler = on_action.clone();

        let mut card = div()
            .id("agent_picker_modal")
            .debug_selector(|| "agent_picker_modal".to_string())
            .w(px(AGENT_PICKER_WIDTH))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .rounded(px(crate::theme::RadiusTokens::SHELL))
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .overflow_hidden()
            .flex()
            .flex_col();
        if let Some(handle) = focus_handle {
            card = card.track_focus(handle);
        }

        let mut list = div()
            .id("agent_picker_list")
            .max_h(px(340.0))
            .overflow_y_scroll()
            .p(theme.space(6.0))
            .flex()
            .flex_col()
            .gap(theme.space(2.0));

        for (index, row) in self.rows.iter().enumerate() {
            let selected = index == self.selected_index;
            let row_id = row.id.clone();
            let select_handler = on_action.clone();

            let item = div()
                .id(SharedString::from(format!("agent_row_{}", row.id)))
                .debug_selector({
                    let id = row.id.clone();
                    move || format!("agent_row_{id}")
                })
                .w_full()
                .px(theme.space(10.0))
                .py(theme.space(8.0))
                .rounded(px(crate::theme::RadiusTokens::CARD))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.space(10.0))
                .when(selected, |d| d.bg(theme.mockup_row_hover))
                .when(!selected, |d| d.hover(|s| s.bg(theme.mockup_row_hover)))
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
                        .gap(theme.space(10.0))
                        .child(
                            div()
                                .flex_none()
                                .size(px(22.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::ui::render_agent_brand_icon(
                                    &row.id,
                                    &row.name,
                                    theme,
                                    18.0,
                                    !row.available,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(theme.space(1.0))
                                .child({
                                    let label = row.display_name().to_string();
                                    let is_claude = row.id.to_ascii_lowercase().contains("claude")
                                        || label.to_ascii_lowercase().contains("claude");
                                    div()
                                        .text_size(theme.font(if is_claude { 14.5 } else { 13.5 }))
                                        .font_weight(FontWeight::MEDIUM)
                                        .when(is_claude, |d| {
                                            d.font_family(theme.font_serif()[0].clone())
                                        })
                                        .text_color(if row.available {
                                            theme.mockup_text_bright
                                        } else {
                                            theme.mockup_text_muted
                                        })
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(label)
                                })
                                .child(
                                    div()
                                        .text_size(theme.font(12.0))
                                        .text_color(theme.mockup_text_dim)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(row.subtitle()),
                                ),
                        ),
                )
                .when(row.active, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .pr(theme.space(2.0))
                            .child(icon_svg("check", 14.0).text_color(theme.mockup_text_bright)),
                    )
                });
            list = list.child(item);
        }

        card = card.child(list);

        if let Some((name, hint)) = &self.install_banner {
            let copy_hint = hint.clone();
            let copy_handler = on_action.clone();
            card = card.child(
                div()
                    .mx(theme.space(8.0))
                    .mb(theme.space(8.0))
                    .px(theme.space(10.0))
                    .py(theme.space(8.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_accent_border)
                    .flex()
                    .flex_col()
                    .gap(theme.space(5.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(theme.space(6.0))
                            .child(
                                div()
                                    .text_size(theme.font(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text_bright)
                                    .child(format!("{name} not installed")),
                            )
                            .child(
                                div()
                                    .id("agent_picker_copy_hint")
                                    .cursor_pointer()
                                    .px(theme.space(7.0))
                                    .py(theme.space(2.0))
                                    .rounded(px(crate::theme::RadiusTokens::SM))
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
                                    .child("Copy"),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme.font_sans()[0].clone())
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child(hint.clone()),
                    ),
            );
        }

        if let Some(status) = &self.status_banner {
            card = card.child(
                div()
                    .mx(theme.space(8.0))
                    .mb(theme.space(8.0))
                    .px(theme.space(10.0))
                    .py(theme.space(6.0))
                    .rounded(px(crate::theme::RadiusTokens::CHIP))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child(status.clone()),
            );
        }

        card.child(
            div()
                .px(theme.space(12.0))
                .py(theme.space(8.0))
                .border_t_1()
                .border_color(theme.mockup_border)
                .flex()
                .items_center()
                .justify_between()
                .child(modal_press(
                    div()
                        .id("agent_picker_rescan")
                        .debug_selector(|| "agent_picker_rescan".to_string())
                        .px(theme.space(6.0))
                        .py(theme.space(3.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .hover(|s| s.bg(theme.mockup_row_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(theme.space(5.0))
                        .text_size(theme.font(11.5))
                        .text_color(theme.mockup_text_muted)
                        .on_click(move |event, window, cx| {
                            rescan_handler(AgentPickerInteraction::Rescan, event, window, cx)
                        })
                        .child(icon_svg("refresh", 12.0).text_color(theme.mockup_text_dim))
                        .child("Rescan"),
                    "agent_picker_rescan_press",
                    motion,
                ))
                .child(modal_press(
                    div()
                        .id("agent_picker_settings")
                        .debug_selector(|| "agent_picker_settings".to_string())
                        .px(theme.space(6.0))
                        .py(theme.space(3.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .hover(|s| s.bg(theme.mockup_row_hover))
                        .cursor_pointer()
                        .text_size(theme.font(11.5))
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
        )
    }
}
