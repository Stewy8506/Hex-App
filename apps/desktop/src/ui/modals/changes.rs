//! "Review changes" modal: per-file unified diff review with an explicit
//! commit-message field. File rows toggle whether a path is included in the
//! commit; the diff pane previews the highlighted file.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::git_review::{ChangeKind, FileChange};
use crate::theme::HermesTheme;
use crate::ui::diff_view::DiffView;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};

const ROW_HEIGHT: f32 = 40.0;
const LIST_WIDTH: f32 = 300.0;
const BODY_HEIGHT: f32 = 360.0;

/// Default width of the docked Changes panel in logical pixels.
pub const DOCK_WIDTH_DEFAULT: f32 = 620.0;
/// Narrowest the docked Changes panel may be resized to.
pub const DOCK_WIDTH_MIN: f32 = 420.0;
/// Widest the docked Changes panel may be resized to.
pub const DOCK_WIDTH_MAX: f32 = 900.0;
/// Pointer travel that still counts as a click, not a dock resize.
const DOCK_RESIZE_SLOP: f32 = 2.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesInteraction {
    /// Highlight a file (and refresh its diff); clicking the already-loaded
    /// row flips its inclusion instead.
    Select(usize),
    /// Toggles whether a path is included in the commit. Conflicted files
    /// ignore this.
    Toggle(usize),
    /// Stage the currently selected path in the git index.
    StageSelected,
    /// Unstage the currently selected path from the git index.
    UnstageSelected,
    /// Stage the currently selected diff hunk.
    StageHunk,
    /// Unstage the currently selected diff hunk.
    UnstageHunk,
    /// Move hunk selection.
    NextHunk,
    PrevHunk,
    /// Open the currently selected file with the OS default handler.
    OpenSelected,
    Commit,
    /// Keep the panel docked when it would otherwise dismiss.
    TogglePin,
    /// Collapse the panel to its header (or expand it again).
    ToggleCollapse,
    Close,
}

pub type ChangesHandler =
    std::rc::Rc<dyn Fn(ChangesInteraction, &ClickEvent, &mut Window, &mut App)>;

/// Key outcomes the owning view must act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesKey {
    Ignored,
    SelectionChanged,
    Commit,
    Dismiss,
}

#[derive(Debug, Clone)]
pub struct ChangesModal {
    pub entries: Vec<FileChange>,
    pub included: Vec<bool>,
    pub selected: usize,
    /// Raw unified diff for [`Self::diff_for`], if loaded.
    pub diff: Option<String>,
    pub diff_for: Option<String>,
    pub diff_loading: bool,
    pub selected_hunk: usize,
    pub message: String,
    pub cursor: usize,
    pub anchor: usize,
    pub branch: String,
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// Keep the panel docked when it would otherwise dismiss.
    pub pinned: bool,
    /// Show only the header while the panel stays docked.
    pub collapsed: bool,
    /// Live dock width while the user drags the panel divider.
    pub dock_width: Option<f32>,
    /// Pointer x and width captured when a dock resize starts.
    dock_resize: Option<(f32, f32)>,
    scroll_handle: UniformListScrollHandle,
}

impl PartialEq for ChangesModal {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
            && self.included == other.included
            && self.selected == other.selected
            && self.diff == other.diff
            && self.diff_for == other.diff_for
            && self.diff_loading == other.diff_loading
            && self.selected_hunk == other.selected_hunk
            && self.message == other.message
            && self.cursor == other.cursor
            && self.anchor == other.anchor
            && self.branch == other.branch
            && self.loading == other.loading
            && self.busy == other.busy
            && self.error == other.error
            && self.dock_width == other.dock_width
            && self.pinned == other.pinned
            && self.collapsed == other.collapsed
    }
}

impl Default for ChangesModal {
    fn default() -> Self {
        Self::loading(String::new())
    }
}

impl ChangesModal {
    pub fn loading(branch: impl Into<String>) -> Self {
        Self {
            entries: Vec::new(),
            included: Vec::new(),
            selected: 0,
            diff: None,
            diff_for: None,
            diff_loading: false,
            selected_hunk: 0,
            message: String::new(),
            cursor: 0,
            anchor: 0,
            branch: branch.into(),
            loading: true,
            busy: false,
            error: None,
            pinned: false,
            collapsed: false,
            dock_width: None,
            dock_resize: None,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    /// Replaces the change list, preserving inclusion choices for paths that
    /// are still present, and highlights the previous selection when possible.
    pub fn set_entries(&mut self, entries: Vec<FileChange>) {
        let previous_path = self
            .entries
            .get(self.selected)
            .map(|entry| entry.path.clone());
        let previous_included: HashMap<&str, bool> = self
            .entries
            .iter()
            .zip(self.included.iter().copied())
            .map(|(entry, included)| (entry.path.as_str(), included))
            .collect();
        self.included = entries
            .iter()
            .map(|entry| {
                previous_included
                    .get(entry.path.as_str())
                    .copied()
                    .unwrap_or(!matches!(entry.kind, ChangeKind::Conflict))
            })
            .collect();
        self.selected = previous_path
            .and_then(|path| entries.iter().position(|entry| entry.path == path))
            .unwrap_or(0);
        self.entries = entries;
        self.loading = false;
        self.diff = None;
        self.diff_for = None;
        self.diff_loading = false;
        self.clamp_selection();
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
        self.loading = false;
    }

    pub fn selected_entry(&self) -> Option<&FileChange> {
        self.entries.get(self.selected)
    }

    pub fn selected_path(&self) -> Option<String> {
        self.selected_entry().map(|entry| entry.path.clone())
    }

    /// Paths that will be handed to the commit. Conflicted files cannot be
    /// committed with explicit paths, so they never appear here.
    pub fn included_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .zip(self.included.iter())
            .filter(|(entry, included)| **included && !matches!(entry.kind, ChangeKind::Conflict))
            .map(|(entry, _)| entry.path.clone())
            .collect()
    }

    pub fn can_commit(&self) -> bool {
        !self.busy && !self.message.trim().is_empty() && !self.included_paths().is_empty()
    }

    pub fn can_stage_selected(&self) -> bool {
        !self.busy && !self.loading && self.selected_entry().is_some()
    }

    pub fn can_unstage_selected(&self) -> bool {
        !self.busy && !self.loading && self.selected_entry().is_some_and(|entry| entry.staged)
    }

    pub fn can_stage_hunk(&self) -> bool {
        !self.busy && !self.loading && self.selected_hunk_patch().is_some()
    }

    pub fn can_unstage_hunk(&self) -> bool {
        !self.busy && !self.loading && self.selected_hunk_patch().is_some()
    }

    pub fn can_open_selected(&self) -> bool {
        !self.busy && !self.loading && self.selected_entry().is_some()
    }

    pub fn toggle_included(&mut self, index: usize) {
        if let Some(included) = self.included.get_mut(index) {
            *included = !*included;
        }
    }

    /// Highlights `index` and requests a fresh diff. Returns true when the
    /// diff for the highlight must be reloaded. Inclusion is untouched —
    /// inspecting a file must never silently re-include it.
    pub fn select(&mut self, index: usize) -> bool {
        self.preview(index)
    }

    /// Highlights `index` without touching its inclusion.
    fn preview(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        if self.selected == index
            && !self.diff_loading
            && self.diff_for.as_deref() == Some(self.entries[index].path.as_str())
        {
            return false;
        }
        self.selected = index;
        self.scroll_handle
            .scroll_to_item(index, ScrollStrategy::Center);
        self.diff = None;
        self.diff_for = None;
        self.diff_loading = true;
        self.selected_hunk = 0;
        true
    }

    /// Row click behavior: preview a freshly clicked file, or flip inclusion
    /// when the file is already highlighted and previewed.
    pub fn activate(&mut self, index: usize) -> bool {
        if index == self.selected && self.diff_for.is_some() {
            self.toggle_included(index);
            false
        } else {
            self.select(index)
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.entries.len();
        if count == 0 {
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        self.preview(next);
    }

    fn clamp_selection(&mut self) {
        if self.entries.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.entries.len() - 1);
        }
    }

    pub fn set_diff(&mut self, path: String, diff: String) {
        if self.selected_path().as_deref() == Some(path.as_str()) {
            self.diff = Some(diff);
            self.diff_for = Some(path);
            self.diff_loading = false;
            self.clamp_hunk();
        }
    }

    pub fn hunk_count(&self) -> usize {
        self.diff
            .as_deref()
            .map(|d| crate::git_review::split_unified_hunks(d).len())
            .unwrap_or(0)
    }

    pub fn selected_hunk_patch(&self) -> Option<String> {
        let diff = self.diff.as_deref()?;
        let hunks = crate::git_review::split_unified_hunks(diff);
        hunks.get(self.selected_hunk).cloned()
    }

    pub fn select_next_hunk(&mut self) {
        let count = self.hunk_count();
        if count == 0 {
            self.selected_hunk = 0;
            return;
        }
        self.selected_hunk = (self.selected_hunk + 1).min(count - 1);
    }

    pub fn select_prev_hunk(&mut self) {
        if self.selected_hunk > 0 {
            self.selected_hunk -= 1;
        }
    }

    fn clamp_hunk(&mut self) {
        let count = self.hunk_count();
        if count == 0 {
            self.selected_hunk = 0;
        } else {
            self.selected_hunk = self.selected_hunk.min(count - 1);
        }
    }

    pub fn toggle_pinned(&mut self) -> bool {
        self.pinned = !self.pinned;
        self.pinned
    }

    pub fn toggle_collapsed(&mut self) -> bool {
        self.collapsed = !self.collapsed;
        self.collapsed
    }

    /// Width used by the docked panel, falling back to the persisted preference.
    pub fn effective_dock_width(&self, persisted: Option<u32>) -> f32 {
        self.dock_width
            .or_else(|| persisted.map(|width| width as f32))
            .unwrap_or(DOCK_WIDTH_DEFAULT)
            .clamp(DOCK_WIDTH_MIN, DOCK_WIDTH_MAX)
    }

    pub fn begin_dock_resize(&mut self, pointer_x: f32, width: f32) {
        self.dock_resize = Some((pointer_x, width));
    }

    pub fn drag_dock_resize(&mut self, pointer_x: f32) -> bool {
        let Some((start_x, start_width)) = self.dock_resize else {
            return false;
        };
        if (pointer_x - start_x).abs() < DOCK_RESIZE_SLOP {
            return false;
        }
        self.dock_width =
            Some((start_width - (pointer_x - start_x)).clamp(DOCK_WIDTH_MIN, DOCK_WIDTH_MAX));
        true
    }

    pub fn end_dock_resize(&mut self) -> Option<f32> {
        self.dock_resize.take()?;
        self.dock_width
    }

    pub fn dock_resizing(&self) -> bool {
        self.dock_resize.is_some()
    }

    pub fn handle_key(&mut self, key: &str) -> ChangesKey {
        match key {
            "escape" => ChangesKey::Dismiss,
            "up" | "arrowup" => {
                self.move_selection(-1);
                ChangesKey::SelectionChanged
            }
            "down" | "arrowdown" => {
                self.move_selection(1);
                ChangesKey::SelectionChanged
            }
            "enter" => ChangesKey::Commit,
            _ => ChangesKey::Ignored,
        }
    }

    pub fn push_char(&mut self, text: &str) {
        insert_text(&mut self.message, &mut self.cursor, &mut self.anchor, text);
        self.error = None;
    }

    pub fn backspace(&mut self) {
        text_backspace(&mut self.message, &mut self.cursor, &mut self.anchor);
        self.error = None;
    }

    pub fn delete(&mut self) {
        text_delete(&mut self.message, &mut self.cursor, &mut self.anchor);
        self.error = None;
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        move_horizontal(
            &self.message,
            &mut self.cursor,
            &mut self.anchor,
            delta,
            selecting,
        );
    }

    pub fn move_cursor_to_edge(&mut self, to_end: bool, selecting: bool) {
        move_to_edge(
            &self.message,
            &mut self.cursor,
            &mut self.anchor,
            to_end,
            selecting,
        );
    }

    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        text_move_to(
            &self.message,
            &mut self.cursor,
            &mut self.anchor,
            offset,
            selecting,
        );
    }

    pub fn select_all_text(&mut self) {
        select_all(&self.message, &mut self.cursor, &mut self.anchor);
    }

    pub fn selected_text(&self) -> String {
        selected_text(&self.message, self.cursor, self.anchor).to_string()
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: ChangesHandler,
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
                    .child("Review changes"),
            )
            .when(!self.branch.trim().is_empty(), |row| {
                let branch = self.branch.trim();
                row.child(
                    div()
                        .px(theme.space(7.0))
                        .py(theme.space(2.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.mockup_pill)
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child(branch.to_string()),
                )
            })
            .child(div().flex_1())
            .child({
                let pin = on_action.clone();
                header_icon_button(
                    theme,
                    "changes_toggle_pin",
                    "star",
                    self.pinned,
                    "Pin panel",
                )
                .on_click(move |event, window, cx| {
                    pin(ChangesInteraction::TogglePin, event, window, cx);
                })
            })
            .child({
                let collapse = on_action.clone();
                header_icon_button(
                    theme,
                    "changes_toggle_collapse",
                    if self.collapsed {
                        "chevron-down"
                    } else {
                        "chevron-up"
                    },
                    self.collapsed,
                    "Collapse panel",
                )
                .on_click(move |event, window, cx| {
                    collapse(ChangesInteraction::ToggleCollapse, event, window, cx);
                })
            })
            .child({
                let close = on_action.clone();
                let mut button = div()
                    .id("changes_close")
                    .debug_selector(|| "changes_close".to_string())
                    .tooltip(crate::ui::pill::text_tooltip("Close"))
                    .cursor_pointer()
                    .p(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| {
                        close(ChangesInteraction::Close, event, window, cx);
                    });
                if let Some(handle) = close_focus_handle {
                    button = button.track_focus(handle);
                }
                let button = button.child(icon_svg("x", 14.0).text_color(theme.mockup_text_dim));
                modal_press(button, "changes_close", motion)
            });

        if self.collapsed {
            return div()
                .w_full()
                .max_w_full()
                .flex()
                .flex_col()
                .bg(theme.mockup_surface)
                .child(header);
        }

        let body = if self.loading {
            centered_note(theme, "Reading working tree…")
        } else if self.entries.is_empty() {
            centered_note(theme, "No changes in this workspace.")
        } else {
            self.render_body(theme, motion, on_action.clone())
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

        let included_count = self.included.iter().filter(|included| **included).count();
        let placeholder = if self.busy {
            "Committing…"
        } else {
            "Commit message…"
        };
        let input = div()
            .flex_1()
            .min_w_0()
            .h(px(36.0))
            .flex()
            .items_center()
            .px(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .border_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_canvas)
            .text_size(theme.font(13.0))
            .child(input_content(
                &self.message,
                self.cursor,
                self.anchor,
                placeholder,
                false,
                !self.busy,
                theme,
            ));

        let commit_ready = self.can_commit();
        let commit_label = if included_count == 1 {
            "Commit 1 file".to_string()
        } else {
            format!("Commit {included_count} files")
        };
        let commit_button = {
            let commit = on_action.clone();
            let button = div()
                .id("changes_commit")
                .debug_selector(|| "changes_commit".to_string())
                .flex_none()
                .flex()
                .items_center()
                .gap(theme.space(6.0))
                .h(px(36.0))
                .px(theme.space(14.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(if commit_ready {
                    theme.mockup_accent_chip_bg
                } else {
                    theme.mockup_pill
                })
                .text_size(theme.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if commit_ready {
                    theme.accent_blue()
                } else {
                    theme.mockup_text_dim
                })
                .when(commit_ready, |button| button.cursor_pointer())
                .on_click(move |event, window, cx| {
                    commit(ChangesInteraction::Commit, event, window, cx);
                })
                .child(icon_svg("check", 14.0).text_color(if commit_ready {
                    theme.accent_blue()
                } else {
                    theme.mockup_text_dim
                }))
                .child(commit_label);
            modal_press(button, "changes_commit", motion)
        };

        let action_button = |id: &'static str,
                             label: &'static str,
                             icon: &'static str,
                             enabled: bool,
                             interaction: ChangesInteraction,
                             on_action: ChangesHandler| {
            let color = if enabled {
                theme.mockup_text
            } else {
                theme.mockup_text_dim
            };
            let mut button = div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .flex()
                .items_center()
                .gap(theme.space(6.0))
                .h(px(32.0))
                .px(theme.space(10.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_pill)
                .text_size(theme.font(12.0))
                .text_color(color)
                .child(icon_svg(icon, 14.0).text_color(color))
                .child(label);
            if enabled {
                button = button
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| {
                        on_action(interaction.clone(), event, window, cx)
                    });
            } else {
                button = button.opacity(0.5);
            }
            modal_press(button, id, motion)
        };

        let open_button = action_button(
            "changes_open_file",
            "Open",
            "file",
            self.can_open_selected(),
            ChangesInteraction::OpenSelected,
            on_action.clone(),
        );
        let stage_button = action_button(
            "changes_stage_file",
            "Stage",
            "plus",
            self.can_stage_selected(),
            ChangesInteraction::StageSelected,
            on_action.clone(),
        );
        let unstage_button = action_button(
            "changes_unstage_file",
            "Unstage",
            "x",
            self.can_unstage_selected(),
            ChangesInteraction::UnstageSelected,
            on_action.clone(),
        );

        let hunk_label = if self.hunk_count() == 0 {
            "No hunks".to_string()
        } else {
            format!("Hunk {}/{}", self.selected_hunk + 1, self.hunk_count())
        };
        let prev_hunk = action_button(
            "changes_prev_hunk",
            "Prev hunk",
            "chevron-left",
            self.hunk_count() > 1,
            ChangesInteraction::PrevHunk,
            on_action.clone(),
        );
        let next_hunk = action_button(
            "changes_next_hunk",
            "Next hunk",
            "chevron-right",
            self.hunk_count() > 1,
            ChangesInteraction::NextHunk,
            on_action.clone(),
        );
        let stage_hunk = action_button(
            "changes_stage_hunk",
            "Stage hunk",
            "plus",
            self.can_stage_hunk(),
            ChangesInteraction::StageHunk,
            on_action.clone(),
        );
        let unstage_hunk = action_button(
            "changes_unstage_hunk",
            "Unstage hunk",
            "x",
            self.can_unstage_hunk(),
            ChangesInteraction::UnstageHunk,
            on_action.clone(),
        );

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
                    .child(open_button)
                    .child(stage_button)
                    .child(unstage_button)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child("Stage/unstage updates the git index"),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(prev_hunk)
                    .child(next_hunk)
                    .child(stage_hunk)
                    .child(unstage_hunk)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(hunk_label),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(input)
                    .child(commit_button),
            );

        div()
            .w_full()
            .max_w_full()
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .child(header)
            .child(body)
            .children(error_banner)
            .child(footer)
    }

    fn render_body(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: ChangesHandler,
    ) -> Div {
        let entries = self.entries.clone();
        let included = self.included.clone();
        let selected = self.selected;
        let row_count = entries.len();
        let theme_rows = theme.clone();
        let list_action = on_action.clone();
        let scroll_handle = self.scroll_handle.clone();
        let list = uniform_list("changes_file_rows", row_count, move |range, _window, cx| {
            let motion = ModalMotion {
                owner: motion.owner,
                cx,
            };
            range
                .map(|index| {
                    let entry = &entries[index];
                    render_file_row(
                        index,
                        entry,
                        included[index],
                        index == selected,
                        &theme_rows,
                        motion,
                        list_action.clone(),
                    )
                    .into_any_element()
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(scroll_handle)
        .w_full()
        .h_full();

        let left = div()
            .debug_selector(|| "changes_file_list".to_string())
            .w(px(LIST_WIDTH))
            .h_full()
            .flex_none()
            .p(theme.space(8.0))
            .border_r_1()
            .border_color(theme.mockup_border)
            .overflow_hidden()
            .child(list);

        let entry = &self.entries[self.selected];
        let parsed_diff = self
            .diff
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .map(DiffView::from_patch);
        let (adds, dels) = parsed_diff
            .as_ref()
            .map(|d| (d.total_additions(), d.total_deletions()))
            .unwrap_or((0, 0));

        let diff_header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(8.0))
            .px(theme.space(14.0))
            .py(theme.space(10.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex_none()
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(theme.font(11.0))
                    .text_color(kind_color(entry.kind, theme))
                    .child(entry.kind.label()),
            )
            .when(entry.staged, |row| {
                row.child(
                    div()
                        .flex_none()
                        .px(theme.space(6.0))
                        .py(theme.space(1.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.mockup_pill)
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child("staged"),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(theme.font(12.5))
                    .text_color(theme.mockup_text)
                    .child(entry.path.clone()),
            )
            .when(adds > 0 || dels > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme.space(6.0))
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(theme.font(11.5))
                        .child(div().text_color(theme.sage_fg()).child(format!("+{adds}")))
                        .child(div().text_color(theme.rose_fg()).child(format!("-{dels}"))),
                )
            });

        let diff_body = if self.diff_loading {
            div()
                .p(theme.space(16.0))
                .text_size(theme.font(12.5))
                .text_color(theme.mockup_text_dim)
                .child("Loading diff…")
        } else if let Some(diff_view) = parsed_diff {
            let selected = (self.hunk_count() > 0).then_some(self.selected_hunk);
            diff_view.render_flush_with_hunk(theme, selected)
        } else {
            div()
                .p(theme.space(16.0))
                .text_size(theme.font(12.5))
                .text_color(theme.mockup_text_dim)
                .child("No textual changes (binary file or empty diff).")
        };

        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(theme.mockup_canvas)
            .flex()
            .flex_col()
            .child(diff_header)
            .child(
                div()
                    .id("changes_diff_scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .child(diff_body),
            );

        div()
            .w_full()
            .h(px(320.0))
            .max_h(px(BODY_HEIGHT))
            .flex()
            .flex_row()
            .child(left)
            .child(right)
    }
}

fn header_icon_button(
    theme: &HermesTheme,
    id: &'static str,
    icon: &'static str,
    active: bool,
    tooltip: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .tooltip(crate::ui::pill::text_tooltip(tooltip))
        .cursor_pointer()
        .p(theme.space(crate::theme::SpaceTokens::XS))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .hover(|style| style.bg(theme.mockup_row_hover))
        .child(
            icon_svg(icon, crate::theme::IconSizeTokens::MD).text_color(if active {
                theme.accent_blue()
            } else {
                theme.mockup_text_dim
            }),
        )
}

fn centered_note(theme: &HermesTheme, text: &str) -> Div {
    div()
        .w_full()
        .min_h(px(200.0))
        .max_h(px(BODY_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .text_size(theme.font(13.0))
        .text_color(theme.mockup_text_dim)
        .child(text.to_string())
}

fn kind_color(kind: ChangeKind, theme: &HermesTheme) -> Rgba {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => theme.sage_fg(),
        ChangeKind::Deleted | ChangeKind::Conflict => theme.rose_fg(),
        ChangeKind::Modified => theme.accent_blue(),
        ChangeKind::Renamed => theme.mockup_text_muted,
    }
}

fn render_file_row(
    index: usize,
    entry: &FileChange,
    included: bool,
    selected: bool,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: ChangesHandler,
) -> Stateful<Div> {
    let theme_row = theme.clone();
    let path = entry.path.clone();
    let path_for_log = path.clone();
    let status = entry.kind.badge();
    let status_color = kind_color(entry.kind, theme);
    let conflicted = matches!(entry.kind, ChangeKind::Conflict);
    let toggle_action = on_action.clone();
    let checkbox = div()
        .id(SharedString::from(format!("changes_toggle_{index}_{path}")))
        .flex_none()
        .w(px(15.0))
        .h(px(15.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::theme::RadiusTokens::XS))
        .border_1()
        .border_color(if included {
            theme.accent_blue()
        } else {
            theme.mockup_border_strong
        })
        .when(included, |box_| box_.bg(theme.mockup_accent_chip_bg))
        .when(conflicted, |box_| box_.opacity(0.4))
        .when(!conflicted, |box_| {
            box_.cursor_pointer()
                .hover(|style| style.bg(theme.mockup_row_hover))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    toggle_action(ChangesInteraction::Toggle(index), event, window, cx);
                })
        })
        .child(if included {
            icon_svg("check", 12.0)
                .text_color(theme.accent_blue())
                .into_any_element()
        } else {
            div().into_any_element()
        });
    let row = div()
        .id(SharedString::from(format!("changes_row_{path}")))
        .debug_selector(move || format!("changes_row_{path_for_log}"))
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(theme.space(8.0))
        .px(theme.space(10.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(if selected {
            theme_row.mockup_row_hover
        } else {
            theme_row.transparent()
        })
        .hover(|style| style.bg(theme_row.mockup_row_hover))
        .cursor_pointer()
        .child(checkbox)
        .child(
            div()
                .flex_none()
                .w(px(14.0))
                .font_family(theme.font_mono()[0].clone())
                .text_size(theme.font(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(status_color)
                .child(status),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme.font_mono()[0].clone())
                .text_size(theme.font(12.0))
                .text_color(if included {
                    theme.mockup_text
                } else {
                    theme.mockup_text_dim
                })
                .child(path.clone()),
        );

    modal_press(row, "changes_row", motion).on_click(move |event, window, cx| {
        on_action(ChangesInteraction::Select(index), event, window, cx);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn change(path: &str, kind: ChangeKind) -> FileChange {
        FileChange {
            path: path.into(),
            kind,
            staged: false,
        }
    }

    fn two_files() -> ChangesModal {
        let mut modal = ChangesModal::loading("main");
        modal.set_entries(vec![
            change("src/a.rs", ChangeKind::Modified),
            change("src/b.rs", ChangeKind::Added),
        ]);
        modal
    }

    #[test]
    fn includes_all_entries_by_default_and_requires_a_message() {
        let mut modal = two_files();
        assert_eq!(modal.included_paths(), vec!["src/a.rs", "src/b.rs"]);
        assert!(!modal.can_commit());

        modal.push_char("tidy");
        assert!(modal.can_commit());

        modal.toggle_included(1);
        assert_eq!(modal.included_paths(), vec!["src/a.rs"]);
        modal.toggle_included(1);
        assert!(modal.can_commit());
    }

    #[test]
    fn clicking_a_previewed_row_toggles_its_inclusion() {
        let mut modal = two_files();
        modal.set_diff("src/a.rs".into(), "+x".into());
        assert!(!modal.diff_loading);

        assert!(!modal.activate(0));
        assert_eq!(modal.included_paths(), vec!["src/b.rs"]);

        assert!(modal.activate(1));
        assert!(modal.diff_loading);
        assert_eq!(modal.included_paths(), vec!["src/b.rs"]);
    }

    #[test]
    fn set_entries_preserves_inclusion_and_highlight_by_path() {
        let mut modal = two_files();
        modal.toggle_included(1);
        modal.move_selection(1);
        assert_eq!(modal.selected_path().as_deref(), Some("src/b.rs"));
        assert_eq!(modal.included_paths(), vec!["src/a.rs"]);

        modal.set_entries(vec![
            change("src/b.rs", ChangeKind::Added),
            change("src/c.rs", ChangeKind::Deleted),
        ]);
        assert_eq!(modal.selected_path().as_deref(), Some("src/b.rs"));
        assert_eq!(modal.included_paths(), vec!["src/c.rs"]);
    }

    #[test]
    fn key_navigation_previews_without_changing_inclusion() {
        let mut modal = two_files();
        modal.toggle_included(1);
        assert_eq!(modal.handle_key("down"), ChangesKey::SelectionChanged);
        assert_eq!(modal.selected, 1);
        assert_eq!(modal.included_paths(), vec!["src/a.rs"]);
        assert_eq!(modal.handle_key("enter"), ChangesKey::Commit);
        assert_eq!(modal.handle_key("escape"), ChangesKey::Dismiss);
    }

    #[test]
    fn selecting_an_excluded_row_does_not_reinclude_it() {
        let mut modal = two_files();
        modal.toggle_included(0);
        assert_eq!(modal.included_paths(), vec!["src/b.rs"]);

        // Inspecting the excluded file's diff leaves it excluded.
        modal.move_selection(1);
        assert!(modal.select(0));
        assert_eq!(modal.selected_path().as_deref(), Some("src/a.rs"));
        assert_eq!(modal.included_paths(), vec!["src/b.rs"]);
    }

    #[test]
    fn conflicted_files_are_never_committable() {
        let mut modal = ChangesModal::loading("main");
        modal.message = "msg".into();
        modal.set_entries(vec![
            change("src/stuck.rs", ChangeKind::Conflict),
            change("src/fine.rs", ChangeKind::Modified),
        ]);
        assert_eq!(modal.included_paths(), vec!["src/fine.rs"]);
        assert!(modal.can_commit());

        modal.toggle_included(1);
        assert!(modal.included_paths().is_empty());
        assert!(!modal.can_commit());
    }

    #[test]
    fn stage_unstage_and_open_affordances_follow_selection() {
        let mut modal = two_files();
        assert_eq!(modal.selected_path().as_deref(), Some("src/a.rs"));
        assert!(modal.can_stage_selected());
        assert!(!modal.can_unstage_selected());
        assert!(modal.can_open_selected());

        modal.entries[0].staged = true;
        assert!(modal.can_unstage_selected());

        modal.set_entries(vec![]);
        assert!(!modal.can_stage_selected());
        assert!(!modal.can_open_selected());
    }

    #[test]
    fn hunk_selection_tracks_diff_and_exposes_patch() {
        let mut modal = two_files();
        let diff = "\
diff --git a/src/a.rs b/src/a.rs
index 1111111..2222222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,1 +1,1 @@
-old
+new
@@ -10,1 +10,1 @@
-old2
+new2
"
        .to_string();
        modal.set_diff("src/a.rs".into(), diff);
        assert_eq!(modal.hunk_count(), 2);
        assert_eq!(modal.selected_hunk, 0);
        assert!(modal
            .selected_hunk_patch()
            .unwrap()
            .contains("-old\n+new\n"));
        modal.select_next_hunk();
        assert_eq!(modal.selected_hunk, 1);
        assert!(modal
            .selected_hunk_patch()
            .unwrap()
            .contains("-old2\n+new2\n"));
        modal.select_next_hunk();
        assert_eq!(modal.selected_hunk, 1);
        modal.select_prev_hunk();
        assert_eq!(modal.selected_hunk, 0);
        assert!(modal.can_stage_hunk());
    }

    #[test]
    fn dock_width_resizes_clamps_and_resets() {
        let mut modal = two_files();
        assert_eq!(modal.effective_dock_width(None), DOCK_WIDTH_DEFAULT);
        assert_eq!(modal.effective_dock_width(Some(700)), 700.0);

        modal.begin_dock_resize(1200.0, DOCK_WIDTH_DEFAULT);
        assert!(modal.dock_resizing());
        assert!(!modal.drag_dock_resize(1200.5));
        assert!(modal.drag_dock_resize(1100.0));
        assert_eq!(modal.dock_width, Some(DOCK_WIDTH_DEFAULT + 100.0));
        assert_eq!(modal.end_dock_resize(), Some(DOCK_WIDTH_DEFAULT + 100.0));
        assert!(!modal.dock_resizing());

        modal.begin_dock_resize(0.0, DOCK_WIDTH_DEFAULT);
        assert!(modal.drag_dock_resize(-1000.0));
        assert_eq!(modal.dock_width, Some(DOCK_WIDTH_MAX));
        modal.begin_dock_resize(0.0, DOCK_WIDTH_DEFAULT);
        assert!(modal.drag_dock_resize(10_000.0));
        assert_eq!(modal.dock_width, Some(DOCK_WIDTH_MIN));

        modal.dock_width = None;
        assert_eq!(modal.effective_dock_width(Some(700)), 700.0);
    }

    #[test]
    fn pin_and_collapse_toggle_state() {
        let mut modal = two_files();
        assert!(!modal.pinned);
        assert!(!modal.collapsed);
        assert!(modal.toggle_pinned());
        assert!(modal.pinned);
        assert!(modal.toggle_collapsed());
        assert!(modal.collapsed);
        assert!(!modal.toggle_collapsed());
        assert!(!modal.collapsed);
    }
}
