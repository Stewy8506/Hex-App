//! In-conversation find bar (Cmd+F).

use std::rc::Rc;

use gpui::{
    div, px, App, ClickEvent, Div, InteractiveElement, ParentElement, StatefulInteractiveElement,
    Styled, Window,
};

use crate::theme::HermesTheme;
use crate::ui::feed::MessageItem;
use crate::ui::icon_svg;

/// Actions emitted by the find bar buttons; keyboard input is handled by the
/// owning view so the composer keeps platform text editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindAction {
    Previous,
    Next,
    Close,
}

pub type FindHandler = Rc<dyn Fn(FindAction, &ClickEvent, &mut Window, &mut App)>;

/// State for the lightweight in-conversation find overlay. Matches are feed
/// row indices, which line up one-to-one with `MessageFeed::messages`.
#[derive(Default)]
pub struct ConversationFind {
    open: bool,
    query: String,
    matches: Vec<usize>,
    active: usize,
}

impl ConversationFind {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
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
        self.query.push(ch);
        true
    }

    pub fn pop_char(&mut self) -> bool {
        self.query.pop().is_some()
    }

    pub fn recompute(&mut self, messages: &[Rc<MessageItem>]) {
        self.matches.clear();
        self.active = 0;
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        for (index, item) in messages.iter().enumerate() {
            if message_text(item).is_some_and(|text| text.to_lowercase().contains(&needle)) {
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

    fn status(&self) -> String {
        if self.query.trim().is_empty() {
            "Find in conversation".to_string()
        } else if self.matches.is_empty() {
            "No results".to_string()
        } else {
            format!("{} of {}", self.active + 1, self.matches.len())
        }
    }

    pub fn render_bar(&self, theme: &HermesTheme, on_action: FindHandler) -> Div {
        let placeholder = self.query.trim().is_empty();
        let prev = on_action.clone();
        let next = on_action.clone();
        let close = on_action;
        let has_matches = !self.matches.is_empty();

        div()
            .debug_selector(|| "conversation_find_bar".to_string())
            .absolute()
            .top(px(10.0))
            .right(px(14.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow_md()
            .child(icon_svg("search", 12.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .max_w(px(220.0))
                    .min_w(px(90.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.5))
                    .text_color(if placeholder {
                        theme.mockup_text_dim
                    } else {
                        theme.mockup_text
                    })
                    .child(if placeholder {
                        "Find in conversation".to_string()
                    } else {
                        self.query.clone()
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .font_family(theme.font_mono()[0].clone())
                    .text_color(theme.mockup_text_dim)
                    .child(self.status()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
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
            .child(
                div()
                    .id("find_prev")
                    .cursor_pointer()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .p(px(4.0))
                    .opacity(if has_matches { 1.0 } else { 0.35 })
                    .hover(|s| s.bg(theme.mockup_hover))
                    .on_click(move |event, window, cx| {
                        prev(FindAction::Previous, event, window, cx)
                    })
                    .child(icon_svg("chevron-up", 11.0).text_color(theme.mockup_text_dim)),
            )
            .child(
                div()
                    .id("find_next")
                    .cursor_pointer()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .p(px(4.0))
                    .opacity(if has_matches { 1.0 } else { 0.35 })
                    .hover(|s| s.bg(theme.mockup_hover))
                    .on_click(move |event, window, cx| {
                        next(FindAction::Next, event, window, cx)
                    })
                    .child(icon_svg("chevron-down", 11.0).text_color(theme.mockup_text_dim)),
            )
            .child(
                div()
                    .id("find_close")
                    .cursor_pointer()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .p(px(4.0))
                    .hover(|s| s.bg(theme.mockup_hover))
                    .on_click(move |event, window, cx| {
                        close(FindAction::Close, event, window, cx)
                    })
                    .child(icon_svg("x", 10.0).text_color(theme.mockup_text_dim)),
            )
    }
}

fn message_text(item: &MessageItem) -> Option<&str> {
    match item {
        MessageItem::User(card) => Some(card.content.as_str()),
        MessageItem::Assistant(view) => Some(view.content.as_str()),
        MessageItem::SystemNotice(notice) => Some(notice.as_str()),
        _ => None,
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
        let messages = feed(vec![MessageItem::User(UserMessageCard::new(
            "u1", "hello",
        ))]);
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
        let shrunk = feed(vec![MessageItem::User(UserMessageCard::new("u1", "target"))]);
        find.recompute_preserving_active(&shrunk);
        assert_eq!(find.current(), Some(0));
    }
}
