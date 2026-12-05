//! In-conversation find bar (Cmd+F).

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, ClickEvent, CursorStyle, FocusHandle, InteractiveElement, KeyDownEvent,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::theme::HermesTheme;
use crate::ui::feed::MessageItem;
use crate::ui::icon_svg;
use crate::ui::message::WorkStep;
use crate::ui::planning::ClarifyOutcome;

/// Actions emitted by the find bar buttons; keyboard input is handled by the
/// owning view so the composer keeps platform text editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindAction {
    Previous,
    Next,
    Close,
}

pub type FindHandler = Rc<dyn Fn(FindAction, &ClickEvent, &mut Window, &mut App)>;
pub type FindKeyHandler = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;

/// State for the lightweight in-conversation find overlay. Matches are feed
/// row indices, which line up one-to-one with `MessageFeed::messages`.
#[derive(Default)]
pub struct ConversationFind {
    open: bool,
    query: String,
    cursor: usize,
    anchor: usize,
    matches: Vec<usize>,
    active: usize,
}

impl ConversationFind {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        // Select all on open so typing replaces the previous query.
        self.cursor = self.query.len();
        self.anchor = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Dismisses the bar and forgets the query, e.g. after a session switch.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn push_char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        crate::ui::modals::text_input::insert_text(
            &mut self.query,
            &mut self.cursor,
            &mut self.anchor,
            &ch.to_string(),
        );
        true
    }

    pub fn insert_text(&mut self, text: &str) -> bool {
        let text = text.replace(['\n', '\r', '\t'], " ");
        if text.is_empty() {
            return false;
        }
        crate::ui::modals::text_input::insert_text(
            &mut self.query,
            &mut self.cursor,
            &mut self.anchor,
            &text,
        );
        true
    }

    pub fn pop_char(&mut self) -> bool {
        crate::ui::modals::text_input::backspace(
            &mut self.query,
            &mut self.cursor,
            &mut self.anchor,
        )
    }

    pub fn delete_forward(&mut self) -> bool {
        crate::ui::modals::text_input::delete(&mut self.query, &mut self.cursor, &mut self.anchor)
    }

    pub fn move_left(&mut self, selecting: bool) {
        crate::ui::modals::text_input::move_horizontal(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            -1,
            selecting,
        );
    }

    pub fn move_right(&mut self, selecting: bool) {
        crate::ui::modals::text_input::move_horizontal(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            1,
            selecting,
        );
    }

    pub fn move_home(&mut self, selecting: bool) {
        crate::ui::modals::text_input::move_to(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            0,
            selecting,
        );
    }

    pub fn move_end(&mut self, selecting: bool) {
        let end = self.query.len();
        crate::ui::modals::text_input::move_to(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            end,
            selecting,
        );
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.query.len();
    }

    pub fn selected_text(&self) -> String {
        crate::ui::modals::text_input::selected_text(&self.query, self.cursor, self.anchor)
    }

    pub fn cursor(&self) -> usize {
        crate::ui::modals::text_input::boundary(&self.query, self.cursor)
    }

    pub fn anchor(&self) -> usize {
        crate::ui::modals::text_input::boundary(&self.query, self.anchor)
    }

    pub fn recompute(&mut self, messages: &[Rc<MessageItem>]) {
        self.matches.clear();
        self.active = 0;
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        for (index, item) in messages.iter().enumerate() {
            if item_matches_query(item, &needle) {
                self.matches.push(index);
            }
        }
    }

    /// Recomputes matches after a feed mutation while keeping the user's
    /// position in the result set, clamped to the new result count.
    pub fn recompute_preserving_active(&mut self, messages: &[Rc<MessageItem>]) {
        let active = self.active;
        self.recompute(messages);
        if !self.matches.is_empty() {
            self.active = active.min(self.matches.len() - 1);
        }
    }

    /// Moves the active match by `delta`, wrapping around the match set.
    pub fn step(&mut self, delta: isize) -> Option<usize> {
        if self.matches.is_empty() {
            return None;
        }
        let len = self.matches.len() as isize;
        self.active = (self.active as isize + delta).rem_euclid(len) as usize;
        self.current()
    }

    pub fn current(&self) -> Option<usize> {
        self.matches.get(self.active).copied()
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub fn matched_rows(&self) -> HashSet<usize> {
        self.matches.iter().copied().collect()
    }

    fn status(&self) -> String {
        if self.query.trim().is_empty() {
            "Find in conversation".to_string()
        } else if self.matches.is_empty() {
            "No results".to_string()
        } else {
            format!("{} of {}", self.active + 1, self.matches.len())
        }
    }

    pub fn render_bar(
        &self,
        theme: &HermesTheme,
        focus_handle: &FocusHandle,
        on_action: FindHandler,
        on_key_down: FindKeyHandler,
    ) -> Stateful<gpui::Div> {
        let placeholder = self.query.trim().is_empty();
        let prev = on_action.clone();
        let next = on_action.clone();
        let close = on_action;
        let has_matches = !self.matches.is_empty();

        let accent = theme.accent_blue();
        let caret = || {
            div()
                .debug_selector(|| "find_input_caret".to_string())
                .w(px(1.5))
                .h(px(14.0))
                .flex_none()
                .rounded(px(crate::theme::RadiusTokens::HAIRLINE))
                .bg(accent)
        };
        let range =
            crate::ui::modals::text_input::selected_range(&self.query, self.cursor, self.anchor);
        let (before, selected, after) = if self.query.is_empty() {
            (String::new(), String::new(), String::new())
        } else {
            (
                self.query[..range.start].to_string(),
                self.query[range.clone()].to_string(),
                self.query[range.end..].to_string(),
            )
        };

        let prev_btn = div()
            .id("find_prev")
            .debug_selector(|| "find_prev".to_string())
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .p(theme.space(4.0))
            .when(has_matches, move |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(theme.mockup_hover))
                    .tooltip(crate::ui::pill::text_tooltip("Previous match (↑)"))
                    .on_click(move |event, window, cx| {
                        prev(FindAction::Previous, event, window, cx)
                    })
            })
            .when(!has_matches, |el| {
                el.cursor(CursorStyle::OperationNotAllowed)
                    .opacity(0.35)
                    .tooltip(crate::ui::pill::text_tooltip("No matching results"))
            })
            .child(icon_svg("chevron-up", 12.0).text_color(theme.mockup_text_dim));

        let next_btn = div()
            .id("find_next")
            .debug_selector(|| "find_next".to_string())
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .p(theme.space(4.0))
            .when(has_matches, move |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(theme.mockup_hover))
                    .tooltip(crate::ui::pill::text_tooltip("Next match (↓)"))
                    .on_click(move |event, window, cx| next(FindAction::Next, event, window, cx))
            })
            .when(!has_matches, |el| {
                el.cursor(CursorStyle::OperationNotAllowed)
                    .opacity(0.35)
                    .tooltip(crate::ui::pill::text_tooltip("No matching results"))
            })
            .child(icon_svg("chevron-down", 12.0).text_color(theme.mockup_text_dim));

        let focus_for_click = focus_handle.clone();
        div()
            .id("conversation_find_bar")
            .track_focus(focus_handle)
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, _| {
                window.focus(&focus_for_click);
            })
            .on_key_down(move |event, window, cx| on_key_down(event, window, cx))
            .debug_selector(|| "conversation_find_bar".to_string())
            .absolute()
            .top(px(10.0))
            .right(px(14.0))
            .flex()
            .items_center()
            .gap(theme.space(6.0))
            .px(theme.space(10.0))
            .py(theme.space(6.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.accent_blue())
            .shadow_md()
            .child(icon_svg("search", 12.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .max_w(px(220.0))
                    .min_w(px(90.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .flex_row()
                    .items_center()
                    .text_size(theme.font(12.5))
                    .text_color(if placeholder {
                        theme.mockup_text_dim
                    } else {
                        theme.mockup_text
                    })
                    .when(placeholder, |el| {
                        el.child(caret()).child("Find in conversation")
                    })
                    .when(!placeholder && selected.is_empty(), |el| {
                        el.child(before.clone()).child(caret()).child(after.clone())
                    })
                    .when(!placeholder && !selected.is_empty(), |el| {
                        el.child(before.clone())
                            .child(
                                div()
                                    .bg(theme.selection_tint())
                                    .text_color(theme.mockup_text_bright)
                                    .child(selected.clone()),
                            )
                            .child(caret())
                            .child(after.clone())
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(theme.font(11.0))
                    .font_family(theme.font_mono()[0].clone())
                    .text_color(theme.mockup_text_dim)
                    .child(self.status()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child("Esc closes"),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .flex_none()
                    .bg(theme.mockup_border),
            )
            .child(prev_btn)
            .child(next_btn)
            .child(
                div()
                    .id("find_close")
                    .cursor_pointer()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .p(theme.space(4.0))
                    .tooltip(crate::ui::pill::text_tooltip("Close find (Esc)"))
                    .hover(|s| s.bg(theme.mockup_hover))
                    .on_click(move |event, window, cx| close(FindAction::Close, event, window, cx))
                    .child(icon_svg("x", 12.0).text_color(theme.mockup_text_dim)),
            )
    }
}

fn contains_ignore_case(text: &str, needle_lower: &str) -> bool {
    !text.is_empty() && text.to_lowercase().contains(needle_lower)
}

fn item_matches_query(item: &MessageItem, needle_lower: &str) -> bool {
    match item {
        MessageItem::User(card) => contains_ignore_case(&card.content, needle_lower),
        MessageItem::SystemNotice(notice) => contains_ignore_case(notice, needle_lower),
        MessageItem::Approval(card) => {
            contains_ignore_case(&card.tool_name, needle_lower)
                || contains_ignore_case(&card.summary, needle_lower)
                || contains_ignore_case(&card.risk_level, needle_lower)
                || contains_ignore_case(card.state.label(), needle_lower)
        }
        MessageItem::Clarify(card) => {
            contains_ignore_case(&card.request.question, needle_lower)
                || contains_ignore_case(&card.request.context, needle_lower)
                || card
                    .request
                    .options
                    .iter()
                    .any(|option| contains_ignore_case(option, needle_lower))
                || match &card.outcome {
                    ClarifyOutcome::Answered(answer) => contains_ignore_case(answer, needle_lower),
                    ClarifyOutcome::Closed(reason) => contains_ignore_case(reason, needle_lower),
                    ClarifyOutcome::Skipped => false,
                }
        }
        MessageItem::PlanArtifact(card) => {
            contains_ignore_case(&card.plan.title, needle_lower)
                || contains_ignore_case(&card.plan.path, needle_lower)
                || card
                    .plan
                    .markdown
                    .as_deref()
                    .is_some_and(|md| contains_ignore_case(md, needle_lower))
        }
        MessageItem::Assistant(view) => {
            if contains_ignore_case(&view.content, needle_lower)
                || contains_ignore_case(&view.model_name, needle_lower)
                || view
                    .reasoning
                    .as_ref()
                    .is_some_and(|r| contains_ignore_case(&r.thought_text, needle_lower))
            {
                return true;
            }
            if view.work_steps.iter().any(|step| match step {
                WorkStep::Thought(disclosure) => {
                    contains_ignore_case(&disclosure.thought_text, needle_lower)
                }
                WorkStep::Tool { .. } => false,
            }) {
                return true;
            }
            view.tool_calls.iter().any(|tool| {
                contains_ignore_case(&tool.tool_name, needle_lower)
                    || contains_ignore_case(&tool.arguments_json, needle_lower)
                    || contains_ignore_case(tool.summary_preview(), needle_lower)
                    || tool
                        .output_text
                        .as_deref()
                        .is_some_and(|out| contains_ignore_case(out, needle_lower))
                    || tool
                        .diff
                        .as_ref()
                        .is_some_and(|diff| contains_ignore_case(&diff.patch_text(), needle_lower))
                    || tool
                        .presentation
                        .as_ref()
                        .is_some_and(|pres| contains_ignore_case(&pres.title, needle_lower))
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::message::{AssistantMessageView, UserMessageCard};
    use core::prelude::v1::test;

    fn feed(items: Vec<MessageItem>) -> Vec<Rc<MessageItem>> {
        items.into_iter().map(Rc::new).collect()
    }

    #[test]
    fn matches_are_case_insensitive_and_wrap() {
        let messages = feed(vec![
            MessageItem::User(UserMessageCard::new("u1", "Fix the parser bug")),
            MessageItem::Assistant(AssistantMessageView::new("a1", "Parser tests pass.")),
            MessageItem::User(UserMessageCard::new("u2", "Unrelated")),
        ]);
        let mut find = ConversationFind::default();
        find.open();
        find.query.push_str("parser");
        find.recompute(&messages);
        assert_eq!(find.status(), "1 of 2");
        assert_eq!(find.current(), Some(0));
        assert_eq!(find.step(1), Some(1));
        assert_eq!(find.step(1), Some(0));
        assert_eq!(find.step(-1), Some(1));
    }

    #[test]
    fn blank_queries_match_nothing() {
        let messages = feed(vec![MessageItem::User(UserMessageCard::new("u1", "hello"))]);
        let mut find = ConversationFind::default();
        find.query.push_str("   ");
        find.recompute(&messages);
        assert_eq!(find.current(), None);
        assert_eq!(find.status(), "Find in conversation");
    }

    #[test]
    fn feed_changes_keep_the_active_match_position() {
        let messages = feed(vec![
            MessageItem::User(UserMessageCard::new("u1", "alpha target")),
            MessageItem::User(UserMessageCard::new("u2", "bravo target")),
            MessageItem::User(UserMessageCard::new("u3", "charlie target")),
        ]);
        let mut find = ConversationFind::default();
        find.query.push_str("target");
        find.recompute(&messages);
        assert_eq!(find.step(1), Some(1));

        // A new notice shifts row indices; the active match must stay second.
        let mut grown = vec![MessageItem::SystemNotice("hi".to_string())];
        grown.extend(messages.iter().map(|item| (**item).clone()));
        let grown_refs: Vec<Rc<MessageItem>> =
            grown.iter().map(|item| Rc::new(item.clone())).collect();
        find.recompute_preserving_active(&grown_refs);
        assert_eq!(find.current(), Some(2));

        // Removing matches clamps instead of panicking.
        let shrunk = feed(vec![MessageItem::User(UserMessageCard::new(
            "u1", "target",
        ))]);
        find.recompute_preserving_active(&shrunk);
        assert_eq!(find.current(), Some(0));
    }

    #[test]
    fn searches_tools_diffs_reasoning_approvals_clarify_and_plans() {
        use crate::ui::diff_view::DiffView;
        use crate::ui::feed::ApprovalCard;
        use crate::ui::planning::{ClarifyCard, ClarifyOutcome, PlanArtifactCard};
        use crate::ui::reasoning::ThinkingDisclosure;
        use crate::ui::tool_card::ToolCallCard;
        use hex_protocol::models::{ClarifyRequestNotification, PlanArtifact};

        let mut tool = ToolCallCard::new("tc1", "run_shell", r#"{"cmd":"cargo test"}"#);
        tool.set_output("all green in auth_module", false);
        tool = tool.with_diff(DiffView::from_patch(
            "--- a/src/auth.rs\n+++ b/src/auth.rs\n@@ -1 +1 @@\n-old_token\n+fresh_token\n",
        ));

        let assistant_with_work = AssistantMessageView::new("a1", "Done.")
            .with_reasoning(ThinkingDisclosure::new("Checking edge_case_matrix"))
            .with_tool_call(tool);

        let approval = ApprovalCard::new("ap1", "write_file", "Updating Cargo.lock", "medium");
        let clarify = ClarifyCard {
            request: ClarifyRequestNotification {
                session_id: "s1".into(),
                clarify_id: "c1".into(),
                question: "Pick database backend?".into(),
                context: "Migrations differ".into(),
                options: vec!["sqlite".into(), "postgres".into()],
                allow_freeform: true,
            },
            outcome: ClarifyOutcome::Answered("postgres".into()),
        };
        let plan = PlanArtifactCard::new(PlanArtifact {
            path: ".hex/plans/cache-layer.md".into(),
            title: "Cache Rollout".into(),
            markdown: Some("Add LRU eviction".into()),
        });

        let messages = feed(vec![
            MessageItem::Assistant(assistant_with_work),
            MessageItem::Approval(approval),
            MessageItem::Clarify(clarify),
            MessageItem::PlanArtifact(plan),
        ]);

        let mut find = ConversationFind::default();
        for (needle, expected_row) in [
            ("edge_case_matrix", 0),
            ("auth_module", 0),
            ("fresh_token", 0),
            ("cargo.lock", 1),
            ("postgres", 2),
            ("cache rollout", 3),
            ("lru eviction", 3),
        ] {
            find.query = needle.to_string();
            find.recompute(&messages);
            assert_eq!(find.current(), Some(expected_row), "needle={needle}");
        }
    }
}
