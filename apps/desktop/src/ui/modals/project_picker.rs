//! Codex-style project switcher popover opened from the Home dock and sidebar.
//!
//! Anchored above the dock button, it offers:
//! - Real-time search across known HEX projects
//! - Keyboard navigation (`Up`/`Down` to select, `Enter` to open, `Esc` to dismiss)
//! - `New project` (create-project form) and `Open folder…` escape hatches

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_hover, modal_press, ModalMotion};

/// Popover card width (Codex's project menu is a narrow anchored sheet).
pub const PROJECT_PICKER_WIDTH: f32 = 320.0;

/// One selectable project in the picker list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPickerRow {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_cloud: bool,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectAction {
    Select { id: String, path: String },
    NewProject,
    OpenFolder,
}

pub type ProjectActionHandler =
    std::rc::Rc<dyn Fn(ProjectAction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone)]
pub struct ProjectPickerModal {
    pub projects: Vec<ProjectPickerRow>,
    pub query: String,
    pub cursor: usize,
    pub anchor: usize,
    pub selected_index: usize,
    pub scroll_handle: UniformListScrollHandle,
}

impl PartialEq for ProjectPickerModal {
    fn eq(&self, other: &Self) -> bool {
        self.projects == other.projects
            && self.query == other.query
            && self.cursor == other.cursor
            && self.anchor == other.anchor
            && self.selected_index == other.selected_index
    }
}

impl Default for ProjectPickerModal {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

/// Local list row model; only `Select`-space rows participate in keyboard nav.
enum PickerRow {
    NewProject,
    Header(&'static str),
    Project(ProjectPickerRow),
    Empty,
    OpenFolder,
}

impl ProjectPickerModal {
    pub fn new(projects: Vec<ProjectPickerRow>) -> Self {
        Self {
            projects,
            query: String::new(),
            cursor: 0,
            anchor: 0,
            selected_index: 0,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    pub fn set_projects(&mut self, projects: Vec<ProjectPickerRow>) {
        self.projects = projects;
        self.clamp_selection();
    }

    pub fn filtered_projects(&self) -> Vec<&ProjectPickerRow> {
        let q = self.query.trim().to_lowercase();
        self.projects
            .iter()
            .filter(|project| {
                q.is_empty()
                    || project.name.to_lowercase().contains(&q)
                    || project.path.to_lowercase().contains(&q)
            })
            .collect()
    }

    /// Selectable rows: `New project`, each filtered project, `Open folder…`.
    fn total_selectable_rows(&self) -> usize {
        self.filtered_projects().len() + 2
    }

    fn clamp_selection(&mut self) {
        let count = self.total_selectable_rows();
        self.selected_index = self.selected_index.min(count.saturating_sub(1));
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        let end = self.query.len();
        self.cursor = end;
        self.anchor = end;
        self.selected_index = 0;
        self.clamp_selection();
    }

    pub fn push_char(&mut self, text: &str) {
        insert_text(&mut self.query, &mut self.cursor, &mut self.anchor, text);
        self.selected_index = 0;
        self.clamp_selection();
    }

    pub fn backspace(&mut self) {
        text_backspace(&mut self.query, &mut self.cursor, &mut self.anchor);
        self.selected_index = 0;
        self.clamp_selection();
    }

    pub fn delete(&mut self) {
        text_delete(&mut self.query, &mut self.cursor, &mut self.anchor);
        self.selected_index = 0;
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

    /// Scrolls the uniform list so the selected row is visible.
    pub fn reveal_selection(&mut self) {
        let filtered_len = self.filtered_projects().len();
        let list_row = if self.selected_index == 0 {
            0
        } else if self.selected_index <= filtered_len {
            2 + (self.selected_index - 1)
        } else {
            3 + filtered_len
        };
        self.scroll_handle
            .scroll_to_item(list_row, ScrollStrategy::Top);
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.total_selectable_rows();
        let next = (self.selected_index as isize + delta).rem_euclid(count as isize) as usize;
        self.selected_index = next;
        self.reveal_selection();
    }

    pub fn selected_action(&self) -> Option<ProjectAction> {
        let filtered = self.filtered_projects();
        if self.selected_index == 0 {
            return Some(ProjectAction::NewProject);
        }
        if let Some(project) = filtered.get(self.selected_index - 1) {
            return Some(ProjectAction::Select {
                id: project.id.clone(),
                path: project.path.clone(),
            });
        }
        if self.selected_index == filtered.len() + 1 {
            return Some(ProjectAction::OpenFolder);
        }
        None
    }

    pub fn handle_key(&mut self, key: &str) -> Option<ProjectAction> {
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
        on_action: &ProjectActionHandler,
        input_focus_handle: Option<&gpui::FocusHandle>,
    ) -> Div {
        let mut search = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2p5()
            .px(theme.space(12.0))
            .py(theme.space(10.0))
            .border_b_1()
            .border_color(theme.mockup_border);
        if let Some(handle) = input_focus_handle {
            search = search.track_focus(handle);
        }
        let search = search
            .child(icon_svg("search", 14.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(13.0))
                    .child(input_content(
                        &self.query,
                        self.cursor,
                        self.anchor,
                        "Search projects…",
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

        let filtered = self.filtered_projects();
        let filtered_len = filtered.len();
        let empty_message: SharedString = if self.query.trim().is_empty() {
            "No projects yet — press Enter to open a folder…".into()
        } else {
            "No matching projects".into()
        };

        let mut rows: Vec<PickerRow> = Vec::new();
        rows.push(PickerRow::NewProject);
        if !filtered.is_empty() {
            rows.push(PickerRow::Header("PROJECTS"));
            for project in &filtered {
                rows.push(PickerRow::Project((*project).clone()));
            }
        } else {
            rows.push(PickerRow::Empty);
        }
        rows.push(PickerRow::OpenFolder);

        let row_count = rows.len();
        let selected_index = self.selected_index;
        let scroll_handle = self.scroll_handle.clone();
        let theme_clone = theme.clone();
        let on_action = on_action.clone();

        let list = uniform_list(
            "project_picker_rows",
            row_count,
            move |range, _window, cx| {
                let motion = ModalMotion {
                    owner: motion.owner,
                    cx,
                };
                range
                    .map(|list_row| match &rows[list_row] {
                        PickerRow::NewProject => render_new_project_row(
                            selected_index == 0,
                            &theme_clone,
                            motion,
                            on_action.clone(),
                        )
                        .into_any_element(),
                        PickerRow::Header(title) => {
                            render_section_header(title, &theme_clone).into_any_element()
                        }
                        PickerRow::Project(project) => {
                            let selectable_ix = 1 + list_row.saturating_sub(2);
                            render_project_row(
                                project,
                                selectable_ix == selected_index,
                                list_row as u64,
                                &theme_clone,
                                motion,
                                on_action.clone(),
                            )
                            .into_any_element()
                        }
                        PickerRow::Empty => div()
                            .h(px(44.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .px(theme_clone.space(12.0))
                            .text_size(theme_clone.font(12.5))
                            .text_color(theme_clone.mockup_text_dim)
                            .child(empty_message.clone())
                            .into_any_element(),
                        PickerRow::OpenFolder => render_open_folder_row(
                            selected_index == filtered_len + 1,
                            (row_count - 1) as u64,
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

        let list_height = (row_count as f32 * 44.0).clamp(140.0, 380.0);
        let body = div()
            .debug_selector(|| "project_picker_list".to_string())
            .h(px(list_height))
            .w_full()
            .p_1()
            .overflow_hidden()
            .child(list);

        div()
            .w(px(PROJECT_PICKER_WIDTH))
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .rounded(px(crate::theme::RadiusTokens::SHELL))
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .overflow_hidden()
            .child(search)
            .child(body)
    }
}

fn render_section_header(title: &'static str, theme: &HermesTheme) -> Div {
    div()
        .h(px(32.0))
        .w_full()
        .flex()
        .items_center()
        .px_3()
        .text_size(theme.font(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.mockup_text_dim)
        .child(title)
}

fn row_shell(id: String, selected: bool, theme: &HermesTheme) -> Stateful<Div> {
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id.clone())
        .h(px(44.0))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px(theme.space(10.0))
        .rounded(px(crate::theme::RadiusTokens::CHIP))
        .border_1()
        .border_color(if selected {
            theme.mockup_accent_border
        } else {
            theme.transparent()
        })
        .cursor_pointer()
}

fn render_new_project_row(
    selected: bool,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: ProjectActionHandler,
) -> Stateful<Div> {
    let row = row_shell("project_picker_new".to_string(), selected, theme)
        .on_click(move |event, window, cx| {
            on_action(ProjectAction::NewProject, event, window, cx);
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.mockup_text_bright)
                        .child("New project"),
                ),
        );
    let row = modal_hover(
        row,
        "project_picker_row",
        0,
        motion,
        if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.transparent()
        },
        if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.mockup_row_hover
        },
    );
    modal_press(row, "project_picker_row_press", motion)
}

fn render_project_row(
    project: &ProjectPickerRow,
    selected: bool,
    slot: u64,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: ProjectActionHandler,
) -> Stateful<Div> {
    let id = project.id.clone();
    let path = project.path.clone();
    let debug_id = format!("project_picker_row_{id}");
    let row = row_shell(debug_id, selected, theme)
        .on_click(move |event, window, cx| {
            on_action(
                ProjectAction::Select {
                    id: id.clone(),
                    path: path.clone(),
                },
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
                .flex_1()
                .child(
                    icon_svg(if project.is_cloud { "cloud" } else { "folder" }, 14.0).text_color(
                        if selected || project.active {
                            theme.accent_blue()
                        } else {
                            theme.mockup_text_dim
                        },
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.space(1.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_size(theme.font(13.0))
                                .text_color(if selected || project.active {
                                    theme.mockup_text_bright
                                } else {
                                    theme.mockup_text
                                })
                                .truncate()
                                .child(project.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(theme.font(11.0))
                                .font_family(theme.typography.font_mono[0].clone())
                                .text_color(theme.mockup_text_dim)
                                .truncate()
                                .child(project.path.clone()),
                        ),
                ),
        )
        .when(project.active, |row| {
            row.child(icon_svg("check", 14.0).text_color(theme.accent_blue()))
        });
    let row = modal_hover(
        row,
        "project_picker_row",
        slot,
        motion,
        if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.transparent()
        },
        if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.mockup_row_hover
        },
    );
    modal_press(row, "project_picker_row_press", motion)
}

fn render_open_folder_row(
    selected: bool,
    slot: u64,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: ProjectActionHandler,
) -> Stateful<Div> {
    let row = row_shell("project_picker_open_folder".to_string(), selected, theme)
        .on_click(move |event, window, cx| {
            on_action(ProjectAction::OpenFolder, event, window, cx);
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
                .child(icon_svg("folder", 14.0).text_color(theme.mockup_text_dim))
                .child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(if selected {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text
                        })
                        .child("Open folder…"),
                ),
        );
    let row = modal_hover(
        row,
        "project_picker_row",
        slot,
        motion,
        if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.transparent()
        },
        if selected {
            theme.mockup_accent_chip_bg
        } else {
            theme.mockup_row_hover
        },
    );
    modal_press(row, "project_picker_row_press", motion)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn project(id: &str, name: &str, path: &str, active: bool) -> ProjectPickerRow {
        ProjectPickerRow {
            id: id.into(),
            name: name.into(),
            path: path.into(),
            is_cloud: false,
            active,
        }
    }

    #[test]
    fn filters_projects_by_name_and_path() {
        let mut modal = ProjectPickerModal::new(vec![
            project("1", "hex-app", "/Users/dev/Hex-App", true),
            project("2", "notes", "/Users/dev/notes", false),
        ]);
        assert_eq!(modal.filtered_projects().len(), 2);

        modal.set_query("hex");
        assert_eq!(modal.filtered_projects().len(), 1);
        assert_eq!(modal.filtered_projects()[0].id, "1");

        modal.set_query("dev/notes");
        assert_eq!(modal.filtered_projects().len(), 1);
        assert_eq!(modal.filtered_projects()[0].id, "2");
    }

    #[test]
    fn keyboard_selection_wraps_across_actions() {
        let mut modal = ProjectPickerModal::new(vec![
            project("1", "alpha", "/a", true),
            project("2", "beta", "/b", false),
        ]);
        assert_eq!(modal.total_selectable_rows(), 4);

        assert_eq!(modal.handle_key("enter"), Some(ProjectAction::NewProject));
        modal.handle_key("down");
        assert_eq!(
            modal.handle_key("enter"),
            Some(ProjectAction::Select {
                id: "1".into(),
                path: "/a".into()
            })
        );
        modal.handle_key("down");
        assert_eq!(
            modal.handle_key("enter"),
            Some(ProjectAction::Select {
                id: "2".into(),
                path: "/b".into()
            })
        );
        modal.handle_key("down");
        assert_eq!(modal.handle_key("enter"), Some(ProjectAction::OpenFolder));
        modal.handle_key("down");
        assert_eq!(modal.selected_index, 0);
    }

    #[test]
    fn filtered_search_keeps_new_and_open_folder_reachable() {
        let mut modal = ProjectPickerModal::new(vec![
            project("1", "alpha", "/a", true),
            project("2", "beta", "/b", false),
        ]);
        modal.set_query("nomatch");
        assert!(modal.filtered_projects().is_empty());
        assert_eq!(modal.total_selectable_rows(), 2);
        modal.handle_key("down");
        assert_eq!(modal.handle_key("enter"), Some(ProjectAction::OpenFolder));
    }
}
