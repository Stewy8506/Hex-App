//! Git branch picker modal matching the Cmd+K Command Palette UI.
//!
//! Opens from the Home dock branch button and provides:
//! - Real-time search across local git branches
//! - Keyboard navigation (`Up`/`Down` to select, `Enter` to checkout, `Esc` to dismiss)
//! - Inline `+ New branch` button and `Create branch "<query>"` action

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchAction {
    Checkout(String),
    Create(String),
    ToggleCreateMode,
}

pub type BranchActionHandler =
    std::rc::Rc<dyn Fn(BranchAction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone)]
pub struct BranchPickerModal {
    pub branches: Vec<String>,
    pub current_branch: String,
    pub query: String,
    pub cursor: usize,
    pub anchor: usize,
    pub selected_index: usize,
    pub create_mode: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub scroll_handle: UniformListScrollHandle,
}

impl PartialEq for BranchPickerModal {
    fn eq(&self, other: &Self) -> bool {
        self.branches == other.branches
            && self.current_branch == other.current_branch
            && self.query == other.query
            && self.cursor == other.cursor
            && self.anchor == other.anchor
            && self.selected_index == other.selected_index
            && self.create_mode == other.create_mode
            && self.loading == other.loading
            && self.error == other.error
    }
}

impl Default for BranchPickerModal {
    fn default() -> Self {
        Self::new(Vec::new(), String::new())
    }
}

impl BranchPickerModal {
    pub fn new(branches: Vec<String>, current_branch: impl Into<String>) -> Self {
        Self {
            branches,
            current_branch: current_branch.into(),
            query: String::new(),
            cursor: 0,
            anchor: 0,
            selected_index: 0,
            create_mode: false,
            loading: false,
            error: None,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    pub fn loading(current_branch: impl Into<String>) -> Self {
        let mut modal = Self::new(Vec::new(), current_branch);
        modal.loading = true;
        modal
    }

    pub fn set_branches(&mut self, branches: Vec<String>, current_branch: impl Into<String>) {
        self.branches = branches;
        self.current_branch = current_branch.into();
        self.loading = false;
        self.clamp_selection();
    }

    pub fn filtered_branches(&self) -> Vec<String> {
        if self.create_mode {
            return Vec::new();
        }
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return self.branches.clone();
        }
        self.branches
            .iter()
            .filter(|b| b.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    /// Returns the proposed new branch name if the user typed one that doesn't exist yet
    /// (or is in explicit `create_mode`).
    pub fn creatable_branch_name(&self) -> Option<String> {
        let trimmed = self.query.trim();
        if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
            return None;
        }
        if self.branches.iter().any(|b| b == trimmed) {
            return None;
        }
        Some(trimmed.to_string())
    }

    fn total_selectable_rows(&self) -> usize {
        if self.create_mode {
            return usize::from(self.creatable_branch_name().is_some());
        }
        let filtered = self.filtered_branches();
        filtered.len() + usize::from(self.creatable_branch_name().is_some())
    }

    fn clamp_selection(&mut self) {
        let count = self.total_selectable_rows();
        if count == 0 {
            self.selected_index = 0;
        } else {
            self.selected_index = self.selected_index.min(count - 1);
        }
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        let end = self.query.len();
        self.cursor = end;
        self.anchor = end;
        self.selected_index = 0;
        self.error = None;
        self.clamp_selection();
    }

    pub fn push_char(&mut self, text: &str) {
        insert_text(&mut self.query, &mut self.cursor, &mut self.anchor, text);
        self.selected_index = 0;
        self.error = None;
        self.clamp_selection();
    }

    pub fn backspace(&mut self) {
        text_backspace(&mut self.query, &mut self.cursor, &mut self.anchor);
        self.selected_index = 0;
        self.error = None;
        self.clamp_selection();
    }

    pub fn delete(&mut self) {
        text_delete(&mut self.query, &mut self.cursor, &mut self.anchor);
        self.selected_index = 0;
        self.error = None;
        self.clamp_selection();
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        move_horizontal(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            delta,
            selecting,
        );
    }

    pub fn move_cursor_to_edge(&mut self, to_end: bool, selecting: bool) {
        move_to_edge(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            to_end,
            selecting,
        );
    }

    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        text_move_to(
            &self.query,
            &mut self.cursor,
            &mut self.anchor,
            offset,
            selecting,
        );
    }

    pub fn select_all_text(&mut self) {
        select_all(&self.query, &mut self.cursor, &mut self.anchor);
    }

    pub fn selected_text(&self) -> String {
        selected_text(&self.query, self.cursor, self.anchor).to_string()
    }

    pub fn enter_create_mode(&mut self) {
        self.create_mode = true;
        self.selected_index = 0;
        self.error = None;
    }

    pub fn exit_create_mode(&mut self) {
        self.create_mode = false;
        self.query.clear();
        self.cursor = 0;
        self.anchor = 0;
        self.selected_index = 0;
        self.error = None;
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.total_selectable_rows();
        if count == 0 {
            self.selected_index = 0;
            return;
        }
        let next = (self.selected_index as isize + delta).rem_euclid(count as isize) as usize;
        self.selected_index = next;
        let scroll_row = if self.create_mode { next } else { next + 1 };
        self.scroll_handle
            .scroll_to_item(scroll_row, ScrollStrategy::Top);
    }

    pub fn selected_action(&self) -> Option<BranchAction> {
        if self.create_mode {
            return self.creatable_branch_name().map(BranchAction::Create);
        }
        let filtered = self.filtered_branches();
        if let Some(branch) = filtered.get(self.selected_index) {
            return Some(BranchAction::Checkout(branch.clone()));
        }
        if self.selected_index == filtered.len() {
            return self.creatable_branch_name().map(BranchAction::Create);
        }
        None
    }

    pub fn handle_key(&mut self, key: &str) -> Option<BranchAction> {
        match key {
            "up" | "arrowup" => {
                self.move_selection(-1);
                None
            }
            "down" | "arrowdown" => {
                self.move_selection(1);
                None
            }
            "enter" => self.selected_action(),
            _ => None,
        }
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: BranchActionHandler,
        input_focus_handle: Option<&gpui::FocusHandle>,
    ) -> Div {
        let placeholder = if self.create_mode {
            "Enter new branch name..."
        } else {
            "Search branches..."
        };

        let mut search = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2p5()
            .px_4()
            .py(theme.space(13.0))
            .border_b_1()
            .border_color(theme.mockup_border);
        if let Some(handle) = input_focus_handle {
            search = search.track_focus(handle);
        }
        let search = search
            .child(
                icon_svg(
                    if self.create_mode {
                        "git-branch"
                    } else {
                        "search"
                    },
                    16.0,
                )
                .text_color(theme.mockup_text_dim),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(14.5))
                    .child(input_content(
                        &self.query,
                        self.cursor,
                        self.anchor,
                        placeholder,
                        false,
                        true,
                        theme,
                    )),
            )
            .child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(crate::theme::RadiusTokens::XS))
                    .bg(theme.mockup_pill)
                    .text_size(theme.font(11.0))
                    .font_family(theme.typography.font_mono[0].clone())
                    .text_color(theme.mockup_text_dim)
                    .child("Esc"),
            );

        let toggle_action = on_action.clone();
        let new_branch_btn = modal_press(
            div()
                .id("branch_picker_new_btn")
                .debug_selector(|| "branch_picker_new_btn".to_string())
                .cursor_pointer()
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space(8.0))
                .px(theme.space(12.0))
                .py(theme.space(8.0))
                .rounded(px(crate::theme::RadiusTokens::CHIP))
                .bg(if self.create_mode {
                    theme.mockup_accent_chip_bg
                } else {
                    theme.transparent()
                })
                .hover(|s| s.bg(theme.mockup_row_hover))
                .text_size(theme.font(13.0))
                .text_color(if self.create_mode {
                    theme.accent_blue()
                } else {
                    theme.mockup_text
                })
                .on_click(move |event, window, cx| {
                    toggle_action(BranchAction::ToggleCreateMode, event, window, cx);
                })
                .child(
                    icon_svg(if self.create_mode { "x" } else { "plus" }, 14.0)
                        .text_color(theme.accent_blue()),
                )
                .child(if self.create_mode {
                    "Cancel new branch"
                } else {
                    "New branch"
                }),
            "branch_picker_new_btn",
            motion,
        );

        let footer = div()
            .w_full()
            .p_1p5()
            .border_t_1()
            .border_color(theme.mockup_border)
            .child(new_branch_btn);

        let error_banner = self.error.as_ref().map(|err| {
            div()
                .w_full()
                .px_4()
                .py(theme.space(8.0))
                .border_b_1()
                .border_color(theme.mockup_border)
                .bg(theme.rose_bg)
                .text_size(theme.font(12.0))
                .text_color(theme.rose_fg)
                .child(err.clone())
        });

        let filtered = self.filtered_branches();
        let creatable = self.creatable_branch_name();

        let body = if self.loading {
            div()
                .h(px(240.0))
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(13.0))
                .text_color(theme.mockup_text_dim)
                .child("Loading local branches…")
        } else if self.create_mode {
            let mut panel = div()
                .w_full()
                .p_2()
                .flex()
                .flex_col()
                .gap(theme.space(6.0))
                .child(render_section_header("CREATE BRANCH", theme));
            if let Some(name) = creatable {
                panel = panel.child(render_create_row(
                    &name,
                    true,
                    theme,
                    motion,
                    on_action.clone(),
                ));
            } else {
                panel = panel.child(
                    div()
                        .px_3()
                        .py(theme.space(18.0))
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_dim)
                        .child("Type a valid branch name without spaces and press Enter."),
                );
            }
            panel
        } else if filtered.is_empty() && creatable.is_none() {
            div()
                .h(px(240.0))
                .p_4()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_dim)
                        .child("No matching branches found"),
                )
        } else {
            #[derive(Clone)]
            enum BranchRow {
                Header(&'static str),
                Branch(String),
                Create(String),
            }

            let mut rows = Vec::new();
            if !filtered.is_empty() {
                rows.push(BranchRow::Header("LOCAL BRANCHES"));
                for b in &filtered {
                    rows.push(BranchRow::Branch(b.clone()));
                }
            }
            if let Some(name) = creatable {
                rows.push(BranchRow::Create(name));
            }
            let current_branch = self.current_branch.clone();
            let selected_index = self.selected_index;
            let scroll_handle = self.scroll_handle.clone();
            let theme_clone = theme.clone();
            let filtered_len = filtered.len();
            let row_count = rows.len();
            let list = uniform_list(
                "branch_picker_rows",
                row_count,
                move |range, _window, cx| {
                    let motion = ModalMotion {
                        owner: motion.owner,
                        cx,
                    };
                    range
                        .map(|row_ix| match &rows[row_ix] {
                            BranchRow::Header(title) => {
                                render_section_header(title, &theme_clone).into_any_element()
                            }
                            BranchRow::Branch(name) => {
                                let item_ix = if filtered_len > 0 { row_ix - 1 } else { row_ix };
                                render_branch_row(
                                    name,
                                    name == &current_branch,
                                    item_ix == selected_index,
                                    &theme_clone,
                                    motion,
                                    on_action.clone(),
                                )
                                .into_any_element()
                            }
                            BranchRow::Create(name) => render_create_row(
                                name,
                                filtered_len == selected_index,
                                &theme_clone,
                                motion,
                                on_action.clone(),
                            )
                            .into_any_element(),
                        })
                        .collect::<Vec<_>>()
                },
            )
            .track_scroll(scroll_handle)
            .w_full()
            .h_full();

            let list_height = (row_count as f32 * 44.0).clamp(88.0, 308.0);
            div()
                .debug_selector(|| "branch_picker_list".to_string())
                .h(px(list_height))
                .w_full()
                .p_1()
                .overflow_hidden()
                .child(list)
        };

        div()
            .w(px(560.0))
            .max_w_full()
            .max_h(px(480.0))
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .child(search)
            .children(error_banner)
            .child(body)
            .child(footer)
    }
}

fn render_section_header(title: &'static str, theme: &HermesTheme) -> Div {
    div()
        .h(px(36.0))
        .w_full()
        .flex()
        .items_center()
        .px_3()
        .text_size(theme.font(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.mockup_text_dim)
        .child(title)
}

fn render_branch_row(
    branch: &str,
    is_current: bool,
    selected: bool,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: BranchActionHandler,
) -> Stateful<Div> {
    let branch_owned = branch.to_string();
    let debug_id = format!("branch_row_{branch_owned}");
    let row = div()
        .id(SharedString::from(debug_id.clone()))
        .debug_selector(move || debug_id.clone())
        .h(px(44.0))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px(theme.space(12.0))
        .rounded(px(crate::theme::RadiusTokens::CHIP))
        .border_1()
        .border_color(if selected {
            theme.mockup_accent_border
        } else {
            theme.transparent()
        })
        .bg(if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.transparent()
        })
        .hover(|this| this.bg(theme.mockup_row_hover))
        .cursor_pointer()
        .on_click(move |event, window, cx| {
            on_action(
                BranchAction::Checkout(branch_owned.clone()),
                event,
                window,
                cx,
            );
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
                .child(
                    icon_svg("git-branch", 14.0).text_color(if selected || is_current {
                        theme.accent_blue()
                    } else {
                        theme.mockup_text_dim
                    }),
                )
                .child(
                    div()
                        .font_family(theme.typography.font_mono[0].clone())
                        .text_size(theme.font(13.0))
                        .text_color(if selected || is_current {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text
                        })
                        .truncate()
                        .child(branch.to_string()),
                ),
        )
        .when(is_current, |r| {
            r.child(icon_svg("check", 14.0).text_color(theme.accent_blue()))
        });
    modal_press(row, "branch_row", motion)
}

fn render_create_row(
    name: &str,
    selected: bool,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: BranchActionHandler,
) -> Stateful<Div> {
    let branch_owned = name.to_string();
    let row = div()
        .id("branch_create_row")
        .debug_selector(|| "branch_create_row".to_string())
        .h(px(44.0))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px(theme.space(12.0))
        .rounded(px(crate::theme::RadiusTokens::CHIP))
        .border_1()
        .border_color(if selected {
            theme.mockup_accent_border
        } else {
            theme.transparent()
        })
        .bg(if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.transparent()
        })
        .hover(|this| this.bg(theme.mockup_row_hover))
        .cursor_pointer()
        .on_click(move |event, window, cx| {
            on_action(
                BranchAction::Create(branch_owned.clone()),
                event,
                window,
                cx,
            );
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
                .child(icon_svg("plus", 14.0).text_color(theme.accent_blue()))
                .child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_bright)
                        .truncate()
                        .child(format!("Create branch \"{name}\"")),
                ),
        )
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded(px(crate::theme::RadiusTokens::XS))
                .bg(theme.mockup_pill)
                .text_size(theme.font(11.0))
                .font_family(theme.typography.font_mono[0].clone())
                .text_color(theme.mockup_text_dim)
                .child("Enter"),
        );
    modal_press(row, "branch_create_row", motion)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn filters_branches_and_proposes_new_branch_when_unmatched() {
        let mut modal = BranchPickerModal::new(
            vec!["main".into(), "dev".into(), "feature/ui".into()],
            "main",
        );
        assert_eq!(modal.filtered_branches().len(), 3);
        assert_eq!(modal.creatable_branch_name(), None);

        modal.set_query("feat");
        assert_eq!(modal.filtered_branches(), vec!["feature/ui".to_string()]);
        assert_eq!(modal.creatable_branch_name(), Some("feat".to_string()));

        // Selecting down moves onto the Create row.
        assert_eq!(
            modal.handle_key("enter"),
            Some(BranchAction::Checkout("feature/ui".into()))
        );
        modal.handle_key("down");
        assert_eq!(
            modal.handle_key("enter"),
            Some(BranchAction::Create("feat".into()))
        );
    }

    #[test]
    fn create_mode_toggles_and_requires_valid_branch_name() {
        let mut modal = BranchPickerModal::new(vec!["main".into()], "main");
        modal.enter_create_mode();
        assert!(modal.create_mode);
        assert_eq!(modal.handle_key("enter"), None);

        modal.set_query("has space");
        assert_eq!(modal.handle_key("enter"), None);

        modal.set_query("fix/branch-picker");
        assert_eq!(
            modal.handle_key("enter"),
            Some(BranchAction::Create("fix/branch-picker".into()))
        );

        modal.exit_create_mode();
        assert!(!modal.create_mode);
        assert!(modal.query.is_empty());
    }
}
