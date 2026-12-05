//! Spotlight-style quick ask overlay: a one-line prompt against the workspace
//! whose answer streams in place, with an option to promote the exchange into
//! a full chat session.

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::message::render_markdown;
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};

const ANSWER_MIN_HEIGHT: f32 = 72.0;
const ANSWER_MAX_HEIGHT: f32 = 320.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAskPhase {
    /// Waiting for the prompt.
    Idle,
    /// Creating the throwaway runtime session.
    Starting,
    /// Session live; the answer is streaming or finished.
    Live,
    /// Session creation or prompt submission failed.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAskInteraction {
    Ask,
    /// Promote the quick exchange into the main chat view.
    OpenInChat,
    Close,
}

pub type QuickAskHandler =
    std::rc::Rc<dyn Fn(QuickAskInteraction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAskKey {
    Ignored,
    Dismiss,
    Ask,
    OpenInChat,
}

/// Answer text and liveness resolved by the view for the active quick session.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickAskAnswer<'a> {
    pub text: &'a str,
    pub streaming: bool,
    /// Terminal notice when the turn produced no answer (failure or cancel).
    pub notice: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuickAskModal {
    pub input: String,
    pub cursor: usize,
    pub anchor: usize,
    pub phase: QuickAskPhase,
    pub session_id: Option<String>,
    pub prompt: Option<String>,
    pub error: Option<String>,
}

impl Default for QuickAskModal {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickAskModal {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            cursor: 0,
            anchor: 0,
            phase: QuickAskPhase::Idle,
            session_id: None,
            prompt: None,
            error: None,
        }
    }

    pub fn accepts_text_edit(&self) -> bool {
        matches!(self.phase, QuickAskPhase::Idle | QuickAskPhase::Failed)
    }

    pub fn can_submit(&self) -> bool {
        self.accepts_text_edit() && !self.input.trim().is_empty()
    }

    pub fn set_ask_started(&mut self) {
        self.phase = QuickAskPhase::Starting;
        self.prompt = Some(self.input.trim().to_string());
        self.error = None;
        self.session_id = None;
    }

    pub fn set_live(&mut self, session_id: impl Into<String>) {
        self.phase = QuickAskPhase::Live;
        self.session_id = Some(session_id.into());
        self.error = None;
    }

    pub fn set_failed(&mut self, error: impl Into<String>) {
        self.phase = QuickAskPhase::Failed;
        self.error = Some(error.into());
    }

    pub fn push_char(&mut self, text: &str) {
        insert_text(&mut self.input, &mut self.cursor, &mut self.anchor, text);
    }

    pub fn backspace(&mut self) {
        text_backspace(&mut self.input, &mut self.cursor, &mut self.anchor);
    }

    pub fn delete(&mut self) {
        text_delete(&mut self.input, &mut self.cursor, &mut self.anchor);
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        move_horizontal(
            &self.input,
            &mut self.cursor,
            &mut self.anchor,
            delta,
            selecting,
        );
    }

    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        text_move_to(
            &self.input,
            &mut self.cursor,
            &mut self.anchor,
            offset,
            selecting,
        );
    }

    pub fn move_cursor_to_edge(&mut self, end: bool, selecting: bool) {
        move_to_edge(
            &self.input,
            &mut self.cursor,
            &mut self.anchor,
            end,
            selecting,
        );
    }

    pub fn select_all_text(&mut self) {
        select_all(&self.input, &mut self.cursor, &mut self.anchor);
    }

    pub fn selected_text(&self) -> String {
        selected_text(&self.input, self.cursor, self.anchor)
    }

    pub fn handle_key(&mut self, key: &str) -> QuickAskKey {
        match key {
            "escape" => QuickAskKey::Dismiss,
            "enter" => match self.phase {
                QuickAskPhase::Idle | QuickAskPhase::Failed if self.can_submit() => {
                    QuickAskKey::Ask
                }
                QuickAskPhase::Live => QuickAskKey::OpenInChat,
                _ => QuickAskKey::Ignored,
            },
            _ => QuickAskKey::Ignored,
        }
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        answer: QuickAskAnswer<'_>,
        on_action: QuickAskHandler,
        close_focus_handle: Option<&gpui::FocusHandle>,
    ) -> Div {
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(10.0))
            .px(theme.space(18.0))
            .py(theme.space(14.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(icon_svg("sparkles", 16.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .text_size(theme.font(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Quick Ask"),
            )
            .child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("Answers without opening a chat"),
            )
            .child(div().flex_1())
            .child({
                let close = on_action.clone();
                let mut close_btn = div()
                    .id("quick_ask_close")
                    .debug_selector(|| "quick_ask_close".to_string())
                    .tooltip(crate::ui::pill::text_tooltip("Close"))
                    .cursor_pointer()
                    .p(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| {
                        close(QuickAskInteraction::Close, event, window, cx);
                    });
                if let Some(handle) = close_focus_handle {
                    close_btn = close_btn.track_focus(handle);
                }
                modal_press(
                    close_btn.child(icon_svg("x", 14.0).text_color(theme.mockup_text_dim)),
                    "quick_ask_close",
                    motion,
                )
            });

        let editable = self.accepts_text_edit();
        let input_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(10.0))
            .px(theme.space(18.0))
            .py(theme.space(12.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(
                input_content(
                    &self.input,
                    self.cursor,
                    self.anchor,
                    "Ask anything about this workspace…",
                    false,
                    editable,
                    theme,
                )
                .flex_1()
                .min_w_0()
                .text_size(theme.font(13.5)),
            )
            .child({
                let ask = on_action.clone();
                let ready = self.can_submit();
                modal_press(
                    div()
                        .id("quick_ask_ask")
                        .debug_selector(|| "quick_ask_ask".to_string())
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme.space(6.0))
                        .h(px(30.0))
                        .px(theme.space(11.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(if ready {
                            theme.mockup_accent_chip_bg
                        } else {
                            theme.mockup_pill
                        })
                        .text_size(theme.font(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if ready {
                            theme.accent_blue()
                        } else {
                            theme.mockup_text_dim
                        })
                        .when(ready, |button| button.cursor_pointer())
                        .on_click(move |event, window, cx| {
                            if ready {
                                ask(QuickAskInteraction::Ask, event, window, cx);
                            }
                        })
                        .child(if self.phase == QuickAskPhase::Starting {
                            "Starting…"
                        } else {
                            "Ask"
                        }),
                    "quick_ask_ask",
                    motion,
                )
            });

        let body = match self.phase {
            QuickAskPhase::Idle | QuickAskPhase::Starting => div()
                .w_full()
                .h(px(ANSWER_MIN_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(12.5))
                .text_color(theme.mockup_text_dim)
                .child(if self.phase == QuickAskPhase::Starting {
                    "Starting a quick session…"
                } else {
                    "Answers stay here unless you open them in chat."
                }),
            QuickAskPhase::Failed => div()
                .w_full()
                .px(theme.space(18.0))
                .py(theme.space(14.0))
                .flex()
                .flex_col()
                .gap(theme.space(6.0))
                .child(
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.rose_fg())
                        .child(
                            self.error
                                .clone()
                                .unwrap_or_else(|| "Quick ask failed.".to_string()),
                        ),
                )
                .child(
                    div()
                        .text_size(theme.font(11.5))
                        .text_color(theme.mockup_text_dim)
                        .child("Edit the prompt and press Enter to retry."),
                ),
            QuickAskPhase::Live => {
                let answer_box = if !answer.text.is_empty() {
                    render_markdown(answer.text, theme, "quick_ask_answer", None)
                } else if let Some(notice) = answer.notice {
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_dim)
                        .child(notice.to_string())
                } else {
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_dim)
                        .child("Thinking…")
                };
                div()
                    .debug_selector(|| "quick_ask_body".to_string())
                    .w_full()
                    .child(
                        div()
                            .id("quick_ask_answer")
                            .w_full()
                            .max_h(px(ANSWER_MAX_HEIGHT))
                            .overflow_y_scroll()
                            .px(theme.space(18.0))
                            .py(theme.space(14.0))
                            .child(answer_box),
                    )
            }
        };

        let live = self.phase == QuickAskPhase::Live;
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(10.0))
            .px(theme.space(18.0))
            .py(theme.space(12.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(if answer.streaming {
                        "Streaming… Enter opens this exchange in chat · Esc closes the overlay."
                    } else if live {
                        "Enter opens this exchange in chat."
                    } else {
                        "Enter asks · Esc dismisses"
                    }),
            )
            .when(live, |footer| {
                let open = on_action;
                footer.child(modal_press(
                    div()
                        .id("quick_ask_open")
                        .debug_selector(|| "quick_ask_open".to_string())
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme.space(6.0))
                        .h(px(30.0))
                        .px(theme.space(11.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.mockup_accent_chip_bg)
                        .text_size(theme.font(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent_blue())
                        .cursor_pointer()
                        .on_click(move |event, window, cx| {
                            open(QuickAskInteraction::OpenInChat, event, window, cx);
                        })
                        .child(icon_svg("chat", 14.0).text_color(theme.accent_blue()))
                        .child("Open in chat"),
                    "quick_ask_open",
                    motion,
                ))
            });

        div()
            .debug_selector(|| "quick_ask_root".to_string())
            .w(px(560.0))
            .max_w_full()
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .child(header)
            .child(input_row)
            .child(body)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn enter_only_asks_with_text_and_opens_once_live() {
        let mut modal = QuickAskModal::new();
        assert_eq!(modal.handle_key("enter"), QuickAskKey::Ignored);
        modal.push_char("why is the build slow?");
        assert!(modal.can_submit());
        assert_eq!(modal.handle_key("enter"), QuickAskKey::Ask);

        modal.set_ask_started();
        assert!(!modal.accepts_text_edit());
        assert_eq!(modal.handle_key("enter"), QuickAskKey::Ignored);

        modal.set_live("sess_quick");
        assert_eq!(modal.handle_key("enter"), QuickAskKey::OpenInChat);
        assert_eq!(modal.handle_key("escape"), QuickAskKey::Dismiss);
    }

    #[test]
    fn failure_reopens_the_input_for_a_retry() {
        let mut modal = QuickAskModal::new();
        modal.push_char("hello");
        modal.set_ask_started();
        modal.set_failed("Not connected");
        assert_eq!(modal.phase, QuickAskPhase::Failed);
        assert!(modal.accepts_text_edit());
        assert_eq!(modal.handle_key("enter"), QuickAskKey::Ask);
        modal.set_ask_started();
        assert_eq!(modal.error, None);
        assert_eq!(modal.session_id, None);
    }

    #[test]
    fn text_editing_matches_a_single_line_input() {
        let mut modal = QuickAskModal::new();
        modal.push_char("abc");
        modal.move_cursor_to_edge(false, false);
        modal.push_char("X");
        assert_eq!(modal.input, "Xabc");
        modal.move_cursor_to_edge(true, false);
        modal.backspace();
        assert_eq!(modal.input, "Xab");
        modal.select_all_text();
        assert_eq!(modal.selected_text(), "Xab");
    }
}
