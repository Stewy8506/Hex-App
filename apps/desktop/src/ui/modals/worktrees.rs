//! Git worktree manager for parallel agent sessions.
//!
//! Lists worktrees for the active repository and lets the user create, open,
//! or remove them. Opening a worktree switches the desktop workspace to that
//! directory so a new session can run in parallel.

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::git_worktrees::WorktreeInfo;
use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};

const ROW_HEIGHT: f32 = 52.0;
const LIST_HEIGHT: f32 = 280.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreesInteraction {
    Select(usize),
    Create,
    OpenSelected,
    RemoveSelected,
    ForceRemoveSelected,
    ToggleCreateMode,
    Close,
}

pub type WorktreesHandler =
    std::rc::Rc<dyn Fn(WorktreesInteraction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreesKey {
    Ignored,
    Dismiss,
    SelectionChanged,
    Activate,
}

#[derive(Debug, Clone)]
pub struct WorktreesModal {
    pub worktrees: Vec<WorktreeInfo>,
    pub selected: usize,
    pub current_workspace: String,
    pub branch_name: String,
    pub cursor: usize,
    pub anchor: usize,
    pub use_existing_branch: bool,
    pub remove_confirm_path: Option<String>,
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    scroll_handle: UniformListScrollHandle,
}

impl PartialEq for WorktreesModal {
    fn eq(&self, other: &Self) -> bool {
        self.worktrees == other.worktrees
            && self.selected == other.selected
            && self.current_workspace == other.current_workspace
            && self.branch_name == other.branch_name
            && self.cursor == other.cursor
            && self.anchor == other.anchor
            && self.loading == other.loading
            && self.busy == other.busy
            && self.error == other.error
            && self.status == other.status
    }
}

impl Default for WorktreesModal {
    fn default() -> Self {
        Self::loading(String::new())
    }
}

impl WorktreesModal {
    pub fn loading(current_workspace: impl Into<String>) -> Self {
        Self {
            worktrees: Vec::new(),
            selected: 0,
            current_workspace: current_workspace.into(),
            branch_name: String::new(),
            cursor: 0,
            anchor: 0,
            use_existing_branch: false,
            remove_confirm_path: None,
            loading: true,
            busy: false,
            error: None,
            status: None,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    pub fn set_worktrees(&mut self, worktrees: Vec<WorktreeInfo>) {
        self.worktrees = worktrees;
        self.loading = false;
        if self.worktrees.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.worktrees.len() - 1);
        }
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
        self.loading = false;
        self.busy = false;
    }

    pub fn set_status(&mut self, status: Option<String>) {
        self.status = status;
        self.error = None;
        self.busy = false;
        self.loading = false;
    }

    pub fn selected_worktree(&self) -> Option<&WorktreeInfo> {
        self.worktrees.get(self.selected)
    }

    pub fn can_create(&self) -> bool {
        !self.busy && !self.loading && !self.branch_name.trim().is_empty()
    }

    pub fn toggle_create_mode(&mut self) {
        self.use_existing_branch = !self.use_existing_branch;
        self.error = None;
        self.status = None;
    }

    pub fn create_mode_label(&self) -> &'static str {
        if self.use_existing_branch {
            "Use existing branch"
        } else {
            "Create new branch"
        }
    }

    pub fn create_placeholder(&self) -> &'static str {
        if self.use_existing_branch {
            "Existing branch name…"
        } else {
            "New branch name…"
        }
    }

    pub fn create_button_label(&self) -> &'static str {
        if self.use_existing_branch {
            "Add worktree"
        } else {
            "Create"
        }
    }

    pub fn arm_remove_confirmation(&mut self, path: String) {
        self.remove_confirm_path = Some(path);
    }

    pub fn clear_remove_confirmation(&mut self) {
        self.remove_confirm_path = None;
    }

    pub fn remove_confirmation_for_selected(&self) -> bool {
        self.selected_worktree()
            .map(|wt| wt.path.as_str())
            .zip(self.remove_confirm_path.as_deref())
            .is_some_and(|(p, armed)| p == armed)
    }

    pub fn can_open_selected(&self) -> bool {
        !self.busy && !self.loading && self.selected_worktree().is_some()
    }

    pub fn can_remove_selected(&self) -> bool {
        if self.busy || self.loading {
            return false;
        }
        let Some(wt) = self.selected_worktree() else {
            return false;
        };
        !wt.is_current(std::path::Path::new(&self.current_workspace))
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.worktrees.len();
        if count == 0 {
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        if next != self.selected {
            self.selected = next;
            self.scroll_handle
                .scroll_to_item(next, ScrollStrategy::Center);
        }
    }

    pub fn handle_key(&mut self, key: &str) -> WorktreesKey {
        match key {
            "escape" => WorktreesKey::Dismiss,
            "up" | "arrowup" => {
                self.move_selection(-1);
                WorktreesKey::SelectionChanged
            }
            "down" | "arrowdown" => {
                self.move_selection(1);
                WorktreesKey::SelectionChanged
            }
            "enter" => WorktreesKey::Activate,
            _ => WorktreesKey::Ignored,
        }
    }

    pub fn push_char(&mut self, text: &str) {
        insert_text(
            &mut self.branch_name,
            &mut self.cursor,
            &mut self.anchor,
            text,
        );
        self.error = None;
    }
    pub fn backspace(&mut self) {
        text_backspace(&mut self.branch_name, &mut self.cursor, &mut self.anchor);
    }
    pub fn delete(&mut self) {
        text_delete(&mut self.branch_name, &mut self.cursor, &mut self.anchor);
    }
    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        move_horizontal(
            &self.branch_name,
            &mut self.cursor,
            &mut self.anchor,
            delta,
            selecting,
        );
    }
    pub fn move_cursor_to_edge(&mut self, to_end: bool, selecting: bool) {
        move_to_edge(
            &self.branch_name,
            &mut self.cursor,
            &mut self.anchor,
            to_end,
            selecting,
        );
    }
    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        text_move_to(
            &self.branch_name,
            &mut self.cursor,
            &mut self.anchor,
            offset,
            selecting,
        );
    }
    pub fn select_all_text(&mut self) {
        select_all(&self.branch_name, &mut self.cursor, &mut self.anchor);
    }
    pub fn selected_text(&self) -> String {
        selected_text(&self.branch_name, self.cursor, self.anchor).to_string()
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: WorktreesHandler,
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
            .child(icon_svg("git-branch", 16.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .text_size(theme.font(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Worktrees"),
            )
            .child(
                div()
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_dim)
                    .child("Parallel session workspaces"),
            )
            .child(div().flex_1())
            .child({
                let close = on_action.clone();
                let mut button = div()
                    .id("worktrees_close")
                    .debug_selector(|| "worktrees_close".to_string())
                    .cursor_pointer()
                    .p(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .hover(|s| s.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| {
                        close(WorktreesInteraction::Close, event, window, cx)
                    })
                    .child(icon_svg("x", 14.0).text_color(theme.mockup_text_dim));
                if let Some(handle) = close_focus_handle {
                    button = button.track_focus(handle);
                }
                modal_press(button, "worktrees_close", motion)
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
                .child("Loading worktrees…")
        } else if self.worktrees.is_empty() {
            div()
                .w_full()
                .h(px(LIST_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(13.0))
                .text_color(theme.mockup_text_dim)
                .child("No git worktrees found.")
        } else {
            let rows = self.worktrees.clone();
            let selected = self.selected;
            let current = self.current_workspace.clone();
            let handler = on_action.clone();
            let row_hover = theme.mockup_row_hover;
            let transparent = theme.transparent();
            let text_dim = theme.mockup_text_dim;
            let text_bright = theme.mockup_text_bright;
            let sage = theme.sage_fg();
            let font_name = theme.font(13.0);
            let font_small = theme.font(11.0);
            let space16 = theme.space(16.0);
            let space10 = theme.space(10.0);
            let space2 = theme.space(2.0);
            div().w_full().h(px(LIST_HEIGHT)).child(
                uniform_list("worktrees_list", rows.len(), move |range, _window, _cx| {
                    range
                        .map(|ix| {
                            let wt = rows[ix].clone();
                            let is_selected = ix == selected;
                            let is_current = wt.is_current(std::path::Path::new(&current));
                            let mut row = div()
                                .id(("worktree_row", ix))
                                .debug_selector(move || format!("worktree_row_{ix}"))
                                .w_full()
                                .h(px(ROW_HEIGHT))
                                .px(space16)
                                .flex()
                                .items_center()
                                .gap(space10)
                                .bg(if is_selected { row_hover } else { transparent })
                                .hover(move |s| s.bg(row_hover))
                                .cursor_pointer();
                            let handler = handler.clone();
                            row = row.on_click(move |event, window, cx| {
                                handler(WorktreesInteraction::Select(ix), event, window, cx)
                            });
                            row.child(icon_svg("git-branch", 14.0).text_color(text_dim))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(space2)
                                        .child(
                                            div()
                                                .text_size(font_name)
                                                .text_color(text_bright)
                                                .child(wt.display_branch().to_string()),
                                        )
                                        .child(
                                            div()
                                                .text_size(font_small)
                                                .text_color(text_dim)
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .child(wt.path.clone()),
                                        ),
                                )
                                .when(is_current, |r| {
                                    r.child(
                                        div()
                                            .text_size(font_small)
                                            .text_color(sage)
                                            .child("current"),
                                    )
                                })
                        })
                        .collect()
                })
                .track_scroll(self.scroll_handle.clone())
                .h_full(),
            )
        };

        let input = div()
            .flex_1()
            .min_w_0()
            .h(px(34.0))
            .flex()
            .items_center()
            .px(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .border_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_canvas)
            .text_size(theme.font(13.0))
            .child(input_content(
                &self.branch_name,
                self.cursor,
                self.anchor,
                self.create_placeholder(),
                false,
                !self.busy,
                theme,
            ));

        let mk_btn = |id: &'static str,
                      label: String,
                      enabled: bool,
                      action: WorktreesInteraction,
                      handler: WorktreesHandler| {
            let mut b = div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h(px(32.0))
                .px(theme.space(10.0))
                .flex()
                .items_center()
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_pill)
                .text_size(theme.font(12.0))
                .text_color(if enabled {
                    theme.mockup_text
                } else {
                    theme.mockup_text_dim
                })
                .child(label);
            if enabled {
                b = b
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| handler(action.clone(), event, window, cx));
            } else {
                b = b.opacity(0.5);
            }
            modal_press(b, id, motion)
        };

        let remove_label = if self.remove_confirmation_for_selected() {
            "Force remove".to_string()
        } else {
            "Remove".to_string()
        };
        let remove_action = if self.remove_confirmation_for_selected() {
            WorktreesInteraction::ForceRemoveSelected
        } else {
            WorktreesInteraction::RemoveSelected
        };

        let footer = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .px(theme.space(16.0))
            .py(theme.space(12.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(input)
                    .child(mk_btn(
                        "worktrees_toggle_mode",
                        self.create_mode_label().to_string(),
                        !self.busy && !self.loading,
                        WorktreesInteraction::ToggleCreateMode,
                        on_action.clone(),
                    ))
                    .child(mk_btn(
                        "worktrees_create",
                        self.create_button_label().to_string(),
                        self.can_create(),
                        WorktreesInteraction::Create,
                        on_action.clone(),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(mk_btn(
                        "worktrees_open",
                        "Open".to_string(),
                        self.can_open_selected(),
                        WorktreesInteraction::OpenSelected,
                        on_action.clone(),
                    ))
                    .child(mk_btn(
                        "worktrees_remove",
                        remove_label,
                        self.can_remove_selected(),
                        remove_action,
                        on_action.clone(),
                    ))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(if self.remove_confirmation_for_selected() {
                                "Dirty worktree: click Force remove to confirm"
                            } else {
                                "Open switches workspace for a parallel session"
                            }),
                    ),
            );

        let mut modal = div()
            .w(px(760.0))
            .max_w_full()
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(body);
        if let Some(err) = &self.error {
            modal = modal.child(
                div()
                    .px(theme.space(16.0))
                    .py(theme.space(8.0))
                    .bg(theme.rose_bg())
                    .text_size(theme.font(12.0))
                    .text_color(theme.rose_fg())
                    .child(err.clone()),
            );
        }
        if let Some(status) = &self.status {
            modal = modal.child(
                div()
                    .px(theme.space(16.0))
                    .py(theme.space(8.0))
                    .text_size(theme.font(12.0))
                    .text_color(theme.sage_fg())
                    .child(status.clone()),
            );
        }
        modal.child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample() -> WorktreesModal {
        let mut m = WorktreesModal::loading("/repo");
        m.set_worktrees(vec![
            WorktreeInfo {
                path: "/repo".into(),
                head: "abc".into(),
                branch: "main".into(),
                bare: false,
                detached: false,
                locked: false,
                prunable: false,
            },
            WorktreeInfo {
                path: "/repo-feature".into(),
                head: "def".into(),
                branch: "feature/x".into(),
                bare: false,
                detached: false,
                locked: false,
                prunable: false,
            },
        ]);
        m
    }

    #[test]
    fn selection_and_actions_follow_current_worktree() {
        let mut m = sample();
        assert_eq!(m.selected_worktree().unwrap().branch, "main");
        assert!(
            !m.can_remove_selected(),
            "current worktree should not be removable"
        );
        assert!(m.can_open_selected());
        m.move_selection(1);
        assert_eq!(m.selected_worktree().unwrap().branch, "feature/x");
        assert!(m.can_remove_selected());
    }

    #[test]
    fn create_requires_branch_name() {
        let mut m = sample();
        assert!(!m.can_create());
        m.push_char("feature/new");
        assert!(m.can_create());
        m.branch_name.clear();
        m.branch_name.push_str("   ");
        assert!(!m.can_create());
    }

    #[test]
    fn existing_branch_mode_and_remove_confirmation() {
        let mut m = sample();
        assert!(!m.use_existing_branch);
        assert_eq!(m.create_button_label(), "Create");
        m.toggle_create_mode();
        assert!(m.use_existing_branch);
        assert_eq!(m.create_button_label(), "Add worktree");
        assert_eq!(m.create_placeholder(), "Existing branch name…");

        m.selected = 1;
        assert!(!m.remove_confirmation_for_selected());
        m.arm_remove_confirmation("/repo-feature".to_string());
        assert!(m.remove_confirmation_for_selected());
        m.clear_remove_confirmation();
        assert!(!m.remove_confirmation_for_selected());
    }
}
