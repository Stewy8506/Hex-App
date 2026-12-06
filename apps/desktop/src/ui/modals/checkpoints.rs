//! Workspace checkpoint browser: capture a snapshot of the working tree on
//! demand and restore an earlier one with an explicit two-step confirmation.

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::git_checkpoints::Checkpoint;
use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::{modal_press, ModalMotion};

const ROW_HEIGHT: f32 = 52.0;
const LIST_HEIGHT: f32 = 320.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointsInteraction {
    Capture,
    /// Highlights a row; a second activation arms the restore confirmation.
    Select(usize),
    /// Confirms and performs the restore of the given commit.
    Restore(String),
    Close,
}

pub type CheckpointsHandler =
    std::rc::Rc<dyn Fn(CheckpointsInteraction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointsKey {
    Ignored,
    Dismiss,
    SelectionChanged,
    Capture,
    /// Enter was pressed on the highlighted row; the caller should either
    /// arm the confirmation or perform the restore via [`CheckpointsModal::activate_restore`].
    Activate,
}

#[derive(Debug, Clone)]
pub struct CheckpointsModal {
    pub checkpoints: Vec<Checkpoint>,
    pub session: String,
    pub selected: usize,
    /// Commit currently armed for deletion-by-restore.
    pub confirm: Option<String>,
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    scroll_handle: UniformListScrollHandle,
}

impl PartialEq for CheckpointsModal {
    fn eq(&self, other: &Self) -> bool {
        self.checkpoints == other.checkpoints
            && self.session == other.session
            && self.selected == other.selected
            && self.confirm == other.confirm
            && self.loading == other.loading
            && self.busy == other.busy
            && self.error == other.error
    }
}

impl Default for CheckpointsModal {
    fn default() -> Self {
        Self::loading(String::new())
    }
}

impl CheckpointsModal {
    pub fn loading(session: impl Into<String>) -> Self {
        Self {
            checkpoints: Vec::new(),
            session: session.into(),
            selected: 0,
            confirm: None,
            loading: true,
            busy: false,
            error: None,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    pub fn set_checkpoints(&mut self, checkpoints: Vec<Checkpoint>) {
        self.checkpoints = checkpoints;
        self.loading = false;
        self.confirm = None;
        if self.checkpoints.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.checkpoints.len() - 1);
        }
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
        self.loading = false;
        self.busy = false;
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.loading = false;
        if busy {
            self.error = None;
        }
    }

    pub fn selected_checkpoint(&self) -> Option<&Checkpoint> {
        self.checkpoints.get(self.selected)
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.checkpoints.len();
        if count == 0 {
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        if next != self.selected {
            self.selected = next;
            self.confirm = None;
            self.scroll_handle
                .scroll_to_item(next, ScrollStrategy::Center);
        }
    }

    /// Highlight a row. Arms nothing; confirmation is separate.
    pub fn select(&mut self, index: usize) {
        if index < self.checkpoints.len() {
            self.selected = index;
            self.confirm = None;
        }
    }

    /// First activation arms the restore confirmation for the highlighted
    /// checkpoint; the second activation returns the commit to restore.
    pub fn activate_restore(&mut self) -> Option<String> {
        if self.busy {
            return None;
        }
        let commit = self.selected_checkpoint()?.commit.clone();
        if self.confirm.as_deref() == Some(commit.as_str()) {
            self.confirm = None;
            Some(commit)
        } else {
            self.confirm = Some(commit);
            None
        }
    }

    pub fn handle_key(&mut self, key: &str) -> CheckpointsKey {
        match key {
            "escape" => CheckpointsKey::Dismiss,
            "up" | "arrowup" => {
                self.move_selection(-1);
                CheckpointsKey::SelectionChanged
            }
            "down" | "arrowdown" => {
                self.move_selection(1);
                CheckpointsKey::SelectionChanged
            }
            "enter" => CheckpointsKey::Activate,
            "c" => CheckpointsKey::Capture,
            _ => CheckpointsKey::Ignored,
        }
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: CheckpointsHandler,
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
            .child(icon_svg("refresh", 16.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .text_size(theme.font(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Checkpoints"),
            )
            .child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("Workspace snapshots you can roll back to"),
            )
            .child(div().flex_1())
            .child({
                let close = on_action.clone();
                let mut close_btn = div()
                    .id("checkpoints_close")
                    .debug_selector(|| "checkpoints_close".to_string())
                    .tooltip(crate::ui::pill::text_tooltip("Close"))
                    .cursor_pointer()
                    .p(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| {
                        close(CheckpointsInteraction::Close, event, window, cx);
                    });
                if let Some(handle) = close_focus_handle {
                    close_btn = close_btn.track_focus(handle);
                }
                modal_press(
                    close_btn.child(icon_svg("x", 14.0).text_color(theme.mockup_text_dim)),
                    "checkpoints_close",
                    motion,
                )
            });

        let body = if self.loading {
            div()
                .w_full()
                .h(px(LIST_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(13.0))
                .text_color(theme.mockup_text_dim)
                .child("Loading checkpoints…")
        } else if self.checkpoints.is_empty() {
            div()
                .w_full()
                .h(px(LIST_HEIGHT))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme.space(4.0))
                .child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_dim)
                        .child("No checkpoints yet"),
                )
                .child(
                    div()
                        .text_size(theme.font(11.5))
                        .text_color(theme.mockup_text_dim)
                        .child("A snapshot is captured automatically before each turn."),
                )
        } else {
            let checkpoints = self.checkpoints.clone();
            let selected = self.selected;
            let confirm = self.confirm.clone();
            let busy = self.busy;
            let theme_rows = theme.clone();
            let rows_action = on_action.clone();
            let scroll_handle = self.scroll_handle.clone();
            let row_count = checkpoints.len();
            let list = uniform_list("checkpoints_rows", row_count, move |range, _window, cx| {
                let motion = ModalMotion {
                    owner: motion.owner,
                    cx,
                };
                range
                    .map(|index| {
                        let checkpoint = &checkpoints[index];
                        render_checkpoint_row(
                            index,
                            checkpoint,
                            index == selected,
                            confirm.as_deref() == Some(checkpoint.commit.as_str()),
                            busy,
                            &theme_rows,
                            motion,
                            rows_action.clone(),
                        )
                        .into_any_element()
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(scroll_handle)
            .w_full()
            .h_full();
            let height = (row_count as f32 * ROW_HEIGHT).clamp(ROW_HEIGHT, LIST_HEIGHT);
            div()
                .debug_selector(|| "checkpoints_list".to_string())
                .w_full()
                .max_h(px(LIST_HEIGHT))
                .h(px(height))
                .overflow_hidden()
                .child(list)
        };

        let error_banner = self.error.as_ref().map(|error| {
            div()
                .w_full()
                .px(theme.space(18.0))
                .py(theme.space(8.0))
                .border_t_1()
                .border_color(theme.mockup_border)
                .bg(theme.rose_bg)
                .text_size(theme.font(12.0))
                .text_color(theme.rose_fg)
                .child(error.clone())
        });

        let capture_ready = !self.busy;
        let capture_button = {
            let capture = on_action;
            modal_press(
                div()
                    .id("checkpoints_capture")
                    .debug_selector(|| "checkpoints_capture".to_string())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.space(6.0))
                    .h(px(34.0))
                    .px(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(if capture_ready {
                        theme.mockup_accent_chip_bg
                    } else {
                        theme.mockup_pill
                    })
                    .text_size(theme.font(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if capture_ready {
                        theme.accent_blue()
                    } else {
                        theme.mockup_text_dim
                    })
                    .when(capture_ready, |button| button.cursor_pointer())
                    .on_click(move |event, window, cx| {
                        capture(CheckpointsInteraction::Capture, event, window, cx);
                    })
                    .child(icon_svg("plus", 14.0).text_color(if capture_ready {
                        theme.accent_blue()
                    } else {
                        theme.mockup_text_dim
                    }))
                    .child(if self.busy {
                        "Working…"
                    } else {
                        "Capture now"
                    }),
                "checkpoints_capture",
                motion,
            )
        };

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
                    .child("Enter restores the highlighted snapshot: tracked files return to it (edits made after it are lost), untracked files are kept, and a safety checkpoint preserves the current state."),
            )
            .child(capture_button);

        div()
            .w(px(640.0))
            .max_w_full()
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .child(header)
            .child(body)
            .children(error_banner)
            .child(footer)
    }
}

fn render_checkpoint_row(
    index: usize,
    checkpoint: &Checkpoint,
    selected: bool,
    confirming: bool,
    busy: bool,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: CheckpointsHandler,
) -> Stateful<Div> {
    let commit = checkpoint.commit.clone();
    let short: String = commit.chars().take(7).collect();
    let when = chrono::DateTime::from_timestamp(checkpoint.created_at, 0)
        .map(|time| crate::ui::format_relative_time(time, chrono::Utc::now()))
        .unwrap_or_default();
    let theme_row = theme.clone();
    let row = div()
        .id(SharedString::from(format!("checkpoint_row_{index}")))
        .debug_selector(move || format!("checkpoint_row_{index}"))
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(theme.space(10.0))
        .px(theme.space(14.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(if selected {
            theme_row.mockup_accent_chip_bg
        } else {
            theme_row.transparent()
        })
        .hover(|style| style.bg(theme_row.mockup_row_hover))
        .when(!busy, |row| row.cursor_pointer())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space(2.0))
                .child(
                    div()
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(if confirming {
                            theme.rose_fg()
                        } else {
                            theme.mockup_text
                        })
                        .child(if confirming {
                            format!(
                                "Restore “{}”? Tracked files return to this snapshot — edits made after it are overwritten. A safety checkpoint keeps the current state. Press Enter again to confirm",
                                checkpoint.label
                            )
                        } else {
                            checkpoint.label.clone()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.space(8.0))
                        .font_family(theme.font_sans()[0].clone())
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child(when)
                        .child(short),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(theme.font(11.0))
                .text_color(if confirming {
                    theme.rose_fg()
                } else {
                    theme.mockup_text_dim
                })
                .child(if confirming { "Confirm" } else { "Restore" }),
        );

    let select = on_action.clone();
    let restore = on_action;
    let commit_for_click = commit.clone();
    modal_press(row, "checkpoint_row", motion).on_click(move |event, window, cx| {
        if busy {
            return;
        }
        if confirming {
            restore(
                CheckpointsInteraction::Restore(commit_for_click.clone()),
                event,
                window,
                cx,
            );
        } else {
            select(CheckpointsInteraction::Select(index), event, window, cx);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn checkpoint(label: &str) -> Checkpoint {
        Checkpoint {
            commit: format!("{label:0>12}").replace(' ', "a"),
            label: label.to_string(),
            created_at: 0,
        }
    }

    #[test]
    fn restore_requires_two_activations() {
        let mut modal = CheckpointsModal::loading("sess");
        modal.set_checkpoints(vec![checkpoint("one"), checkpoint("two")]);
        assert_eq!(modal.activate_restore(), None);
        assert!(modal.confirm.is_some());
        assert_eq!(
            modal.activate_restore(),
            Some(modal.checkpoints[0].commit.clone())
        );
        assert_eq!(modal.confirm, None);
    }

    #[test]
    fn moving_the_highlight_disarms_confirmation() {
        let mut modal = CheckpointsModal::loading("sess");
        modal.set_checkpoints(vec![checkpoint("one"), checkpoint("two")]);
        assert_eq!(modal.activate_restore(), None);
        assert_eq!(modal.handle_key("down"), CheckpointsKey::SelectionChanged);
        assert_eq!(modal.selected, 1);
        assert_eq!(modal.confirm, None);
        assert_eq!(modal.handle_key("escape"), CheckpointsKey::Dismiss);
        assert_eq!(modal.handle_key("c"), CheckpointsKey::Capture);
    }

    #[test]
    fn empty_list_is_not_activatable() {
        let mut modal = CheckpointsModal::loading("sess");
        modal.set_checkpoints(Vec::new());
        assert_eq!(modal.activate_restore(), None);
        modal.set_busy(true);
        assert_eq!(modal.activate_restore(), None);
    }
}
