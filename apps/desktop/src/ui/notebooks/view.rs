//! Responsive 3-pane GPUI view for Hex Notebooks (Sources | Grounded Chat | Studio & Cells).

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::{FluentBuilder, InteractiveElement, StatefulInteractiveElement};
use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::message::{render_markdown_with_links, LinkClickHandler};
use crate::ui::modals::text_input::{input_content, selected_range};
use crate::ui::payload::{ScrollablePayload, TextCopyHandler};

use super::model::{
    AddSourceMode, CellLanguage, CellRunStatus, CitationRef, CodeCell, Notebook, NotebookAction,
    NotebookFocusField, NotebookPaneTab, NotebookSource, NotebookTurn, NotebookWorkspace,
    SourceInspection, StudioGeneratorKind, StudioNote, TurnRole,
};
use super::retrieval::linkify_citations;

pub type NotebookActionHandler = Rc<dyn Fn(NotebookAction, &ClickEvent, &mut Window, &mut App)>;

const SOURCES_PANE_WIDTH: f32 = 280.0;
const STUDIO_PANE_WIDTH: f32 = 368.0;

fn action_pill(
    id: impl Into<SharedString>,
    label: &str,
    icon: Option<&str>,
    active: bool,
    enabled: bool,
    theme: &HermesTheme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let key: SharedString = id.into();
    let debug_id = key.to_string();
    let mut pill = div()
        .id(key)
        .debug_selector(move || debug_id)
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(5.0))
        .px(theme.space(9.0))
        .py(theme.space(5.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .border_1()
        .border_color(if active {
            theme.mockup_accent_border
        } else {
            theme.mockup_border
        })
        .bg(if active {
            theme.mockup_accent_chip_bg
        } else {
            theme.mockup_pill
        })
        .text_size(theme.font(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active {
            theme.accent_blue()
        } else {
            theme.mockup_text
        });

    if let Some(icon_name) = icon {
        pill = pill.child(icon_svg(icon_name, 14.0).text_color(if active {
            theme.accent_blue()
        } else {
            theme.mockup_text_muted
        }));
    }
    pill = pill.child(label.to_string());

    if enabled {
        pill = pill
            .cursor_pointer()
            .hover(|s| s.bg(theme.mockup_pill_hover))
            .on_click(on_click);
    } else {
        pill = pill.opacity(0.45);
    }
    pill
}

fn multiline_input_content(
    value: &str,
    cursor: usize,
    anchor: usize,
    placeholder: &str,
    focused: bool,
    theme: &HermesTheme,
) -> Div {
    let container = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(theme.space(2.0));
    if value.is_empty() {
        return container.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .text_color(theme.mockup_text_dim)
                .when(focused, |c| {
                    c.child(
                        div()
                            .w(px(1.5))
                            .h(px(15.0))
                            .bg(theme.accent_blue())
                            .mr(theme.space(2.0)),
                    )
                })
                .child(placeholder.to_string()),
        );
    }

    let sel = selected_range(value, cursor, anchor);
    let caret_pos = cursor.min(value.len());
    let mut out = container.text_color(theme.mockup_text);
    let mut offset = 0usize;

    for raw_line in value.split('\n') {
        let line_start = offset;
        let line_end = line_start + raw_line.len();
        offset = line_end + 1;

        let mut row = div()
            .w_full()
            .min_w_0()
            .min_h(px(18.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center();

        if !sel.is_empty() && sel.start < line_end && sel.end > line_start {
            let s_start = sel.start.saturating_sub(line_start).min(raw_line.len());
            let s_end = sel.end.saturating_sub(line_start).min(raw_line.len());
            row = row
                .child(raw_line[..s_start].to_string())
                .child(
                    div()
                        .bg(theme.selection_tint())
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .child(raw_line[s_start..s_end].to_string()),
                )
                .child(raw_line[s_end..].to_string());
        } else if focused && caret_pos >= line_start && caret_pos <= line_end {
            let local = (caret_pos - line_start).min(raw_line.len());
            let split = if raw_line.is_char_boundary(local) {
                local
            } else {
                raw_line.len()
            };
            row = row
                .child(raw_line[..split].to_string())
                .child(div().w(px(1.5)).h(px(15.0)).bg(theme.accent_blue()))
                .child(raw_line[split..].to_string());
        } else if raw_line.is_empty() {
            row = row.child(" ");
        } else {
            row = row.child(raw_line.to_string());
        }

        out = out.child(row);
    }

    out
}

impl NotebookWorkspace {
    /// Render the complete Notebooks destination pane (`Sources | Chat | Studio`).
    pub fn render(
        &self,
        theme: &HermesTheme,
        compact_mode: bool,
        on_action: &NotebookActionHandler,
        on_copy: Option<&TextCopyHandler>,
    ) -> Div {
        if self.storage_root.is_none() {
            return self.render_storage_unavailable_state(theme);
        }

        let mut root = div()
            .debug_selector(|| "notebooks_workspace".to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas)
            .overflow_hidden()
            .child(self.render_top_bar(theme, compact_mode, on_action));

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .mx(theme.space(16.0))
                    .mt(theme.space(8.0))
                    .px(theme.space(12.0))
                    .py(theme.space(7.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.rose_bg)
                    .border_1()
                    .border_color(theme.rose_fg)
                    .text_size(theme.font(12.5))
                    .text_color(theme.rose_fg)
                    .child(err.clone()),
            );
        } else if let Some(status) = &self.status_message {
            root = root.child(
                div()
                    .mx(theme.space(16.0))
                    .mt(theme.space(8.0))
                    .px(theme.space(12.0))
                    .py(theme.space(6.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_muted)
                    .child(status.clone()),
            );
        }

        let Some(notebook) = &self.active_notebook else {
            return root.child(self.render_no_notebook_state(theme, on_action));
        };

        if compact_mode {
            let body = match self.compact_tab {
                NotebookPaneTab::Sources => {
                    self.render_sources_pane(notebook, theme, true, on_action)
                }
                NotebookPaneTab::Chat => self.render_chat_pane(notebook, theme, on_action, on_copy),
                NotebookPaneTab::Studio => {
                    self.render_studio_pane(notebook, theme, true, on_action, on_copy)
                }
            };
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(body),
            );
        } else {
            let mut columns = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_row()
                .overflow_hidden();

            if !self.sources_collapsed {
                columns =
                    columns.child(self.render_sources_pane(notebook, theme, false, on_action));
            }
            columns = columns.child(self.render_chat_pane(notebook, theme, on_action, on_copy));
            if !self.studio_collapsed {
                columns = columns
                    .child(self.render_studio_pane(notebook, theme, false, on_action, on_copy));
            }
            root = root.child(columns);
        }

        if self.switcher_open {
            root = root.child(self.render_switcher_dropdown(notebook, theme, on_action));
        }

        root
    }

    fn render_storage_unavailable_state(&self, theme: &HermesTheme) -> Div {
        div()
            .debug_selector(|| "notebooks_storage_unavailable".to_string())
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .p(theme.space(24.0))
            .bg(theme.mockup_canvas)
            .child(
                div()
                    .max_w(px(420.0))
                    .p(theme.space(20.0))
                    .rounded(px(crate::theme::RadiusTokens::PANEL))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(8.0))
                            .child(icon_svg("notebooks", 16.0).text_color(theme.accent_blue()))
                            .child(
                                div()
                                    .text_size(theme.font(16.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .child("Notebooks directory unavailable"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .line_height(px(19.0))
                            .text_color(theme.mockup_text_muted)
                            .child("Could not resolve ~/.hex/notebooks/ storage on this system."),
                    ),
            )
    }

    fn render_no_notebook_state(
        &self,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
    ) -> Div {
        let on_create = on_action.clone();
        let quick_start =
            |id: &'static str, icon: &'static str, label: &'static str, next: NotebookAction| {
                let on_action = on_action.clone();
                action_pill(
                    id,
                    label,
                    Some(icon),
                    false,
                    true,
                    theme,
                    move |ev, w, cx| {
                        on_action(
                            NotebookAction::CreateNotebookThen(Box::new(next.clone())),
                            ev,
                            w,
                            cx,
                        )
                    },
                )
            };
        let storage = self
            .storage_root
            .as_deref()
            .map(display_storage_path)
            .unwrap_or_else(|| "~/.hex/notebooks".into());

        div().flex_1().min_h_0().flex().flex_col().child(
            div()
                .id("nb_empty_scroll")
                .size_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p(theme.space(32.0))
                .child(
                    div()
                        .w_full()
                        .max_w(px(640.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(theme.space(20.0))
                        .child(render_workflow_strip(theme))
                        .child(
                            div()
                                .pt(theme.space(8.0))
                                .text_size(theme.font(24.0))
                                .font_weight(theme.title_weight())
                                .text_color(theme.mockup_text_bright)
                                .text_center()
                                .child("Research anything, with answers you can check"),
                        )
                        .child(
                            div()
                                .max_w(px(520.0))
                                .text_size(theme.font(14.0))
                                .line_height(relative(1.5))
                                .text_color(theme.mockup_text_muted)
                                .text_center()
                                .child(
                                    "Collect files, PDFs, and web pages in one notebook. Every \
                                 answer cites the exact passage it came from, and Studio \
                                 turns them into docs you keep.",
                                ),
                        )
                        .child(
                            div()
                                .id("nb_empty_create")
                                .debug_selector(|| "nb_empty_create".into())
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(theme.space(6.0))
                                .px(theme.space(16.0))
                                .py(theme.space(8.0))
                                .rounded(px(crate::theme::RadiusTokens::ROW))
                                .bg(theme.accent_blue())
                                .text_color(theme.accent_contrast_fg())
                                .text_size(theme.font(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|style| style.opacity(0.9))
                                .child(
                                    icon_svg("plus", 14.0).text_color(theme.accent_contrast_fg()),
                                )
                                .child("New notebook")
                                .on_click(move |ev, w, cx| {
                                    on_create(NotebookAction::CreateNotebook, ev, w, cx)
                                }),
                        )
                        .child(
                            div()
                                .pt(theme.space(8.0))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(theme.space(10.0))
                                .child(
                                    div()
                                        .text_size(theme.font(12.0))
                                        .text_color(theme.mockup_text_dim)
                                        .child("Or start from a source"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .justify_center()
                                        .gap(theme.space(8.0))
                                        .child(quick_start(
                                            "nb_empty_files",
                                            "folder",
                                            "Repo files",
                                            NotebookAction::PickWorkspaceFiles,
                                        ))
                                        .child(quick_start(
                                            "nb_empty_pdf",
                                            "file",
                                            "A PDF",
                                            NotebookAction::PickPdfFile,
                                        ))
                                        .child(quick_start(
                                            "nb_empty_url",
                                            "browser",
                                            "A web page",
                                            NotebookAction::OpenAddSource(AddSourceMode::Url),
                                        ))
                                        .child(quick_start(
                                            "nb_empty_search",
                                            "search",
                                            "Web search",
                                            NotebookAction::OpenAddSource(AddSourceMode::WebSearch),
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .pt(theme.space(12.0))
                                .text_size(theme.font(11.0))
                                .text_color(theme.mockup_text_dim)
                                .child(format!("Saved on this device in {storage}")),
                        ),
                ),
        )
    }

    fn render_top_bar(
        &self,
        theme: &HermesTheme,
        compact_mode: bool,
        on_action: &NotebookActionHandler,
    ) -> Div {
        let nb_title = self
            .active_notebook
            .as_ref()
            .map(|n| n.title.clone())
            .unwrap_or_else(|| "Notebooks".to_string());
        let active_id = self
            .active_notebook
            .as_ref()
            .map(|n| n.id.clone())
            .unwrap_or_default();
        let src_count = self
            .active_notebook
            .as_ref()
            .map(|n| n.sources.len())
            .unwrap_or(0);
        let studio_count = self
            .active_notebook
            .as_ref()
            .map(|n| n.notes.len() + n.cells.len())
            .unwrap_or(0);

        let mut left = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(8.0))
            .min_w_0();

        if self.renaming_notebook {
            let is_focused = matches!(self.focused_field, NotebookFocusField::NotebookRename);
            let on_focus = on_action.clone();
            let on_save = on_action.clone();
            let on_cancel = on_action.clone();
            left = left
                .child(
                    div()
                        .id("nb_rename_input")
                        .min_w(px(180.0))
                        .px(theme.space(10.0))
                        .py(theme.space(5.0))
                        .rounded(px(crate::theme::RadiusTokens::ROW))
                        .bg(theme.mockup_surface)
                        .border_1()
                        .border_color(if is_focused {
                            theme.accent_blue
                        } else {
                            theme.mockup_border_strong
                        })
                        .text_size(theme.font(13.0))
                        .cursor_pointer()
                        .on_click(move |ev, w, cx| {
                            on_focus(
                                NotebookAction::FocusField(NotebookFocusField::NotebookRename),
                                ev,
                                w,
                                cx,
                            );
                        })
                        .child(input_content(
                            &self.rename_draft,
                            self.text_state.cursor,
                            self.text_state.anchor,
                            "Notebook title...",
                            false,
                            is_focused,
                            theme,
                        )),
                )
                .child(action_pill(
                    "nb_rename_save",
                    "Save",
                    None,
                    true,
                    true,
                    theme,
                    move |ev, w, cx| on_save(NotebookAction::CommitRenameNotebook, ev, w, cx),
                ))
                .child(action_pill(
                    "nb_rename_cancel",
                    "Cancel",
                    None,
                    false,
                    true,
                    theme,
                    move |ev, w, cx| on_cancel(NotebookAction::CancelRenameNotebook, ev, w, cx),
                ));
        } else {
            let on_toggle_sw = on_action.clone();
            let on_new = on_action.clone();
            let on_rename = on_action.clone();
            let on_dup = on_action.clone();
            let on_del = on_action.clone();
            let on_export = on_action.clone();
            let dup_id = active_id.clone();
            let del_id = active_id.clone();
            let has_nb = self.active_notebook.is_some();

            left = left
                .child(
                    div()
                        .id("nb_switcher_btn")
                        .debug_selector(|| "nb_switcher_btn".to_string())
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(theme.space(7.0))
                        .px(theme.space(10.0))
                        .py(theme.space(5.0))
                        .rounded(px(crate::theme::RadiusTokens::ROW))
                        .bg(theme.mockup_dock)
                        .border_1()
                        .border_color(theme.mockup_dock_border)
                        .hover(|s| s.bg(theme.mockup_hover))
                        .on_click(move |ev, w, cx| {
                            on_toggle_sw(NotebookAction::ToggleSwitcher, ev, w, cx)
                        })
                        .child(icon_svg("notebooks", 14.0).text_color(theme.accent_blue()))
                        .child(
                            div()
                                .max_w(px(220.0))
                                .truncate()
                                .text_size(theme.font(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .child(nb_title),
                        )
                        .child(icon_svg("chevron-down", 12.0).text_color(theme.mockup_text_dim)),
                )
                .child(action_pill(
                    "nb_new_btn",
                    "+ New",
                    None,
                    false,
                    true,
                    theme,
                    move |ev, w, cx| on_new(NotebookAction::CreateNotebook, ev, w, cx),
                ))
                .when(has_nb && !compact_mode, |row| {
                    row.child(action_pill(
                        "nb_rename_btn",
                        "Rename",
                        None,
                        false,
                        true,
                        theme,
                        move |ev, w, cx| on_rename(NotebookAction::StartRenameNotebook, ev, w, cx),
                    ))
                    .child(action_pill(
                        "nb_dup_btn",
                        "Duplicate",
                        None,
                        false,
                        true,
                        theme,
                        move |ev, w, cx| {
                            on_dup(NotebookAction::DuplicateNotebook(dup_id.clone()), ev, w, cx)
                        },
                    ))
                    .child(action_pill(
                        "nb_export_btn",
                        "Export .md",
                        None,
                        false,
                        true,
                        theme,
                        move |ev, w, cx| on_export(NotebookAction::ExportMarkdown, ev, w, cx),
                    ))
                    .child(action_pill(
                        "nb_delete_btn",
                        "Delete",
                        None,
                        false,
                        self.index.notebooks.len() > 1,
                        theme,
                        move |ev, w, cx| {
                            on_del(NotebookAction::DeleteNotebook(del_id.clone()), ev, w, cx)
                        },
                    ))
                });
        }

        let mut right = div().flex().flex_row().items_center().gap(theme.space(6.0));
        if compact_mode {
            let on_src_tab = on_action.clone();
            let on_chat_tab = on_action.clone();
            let on_studio_tab = on_action.clone();
            right = right
                .child(action_pill(
                    "nb_tab_sources",
                    &format!("Sources ({src_count})"),
                    None,
                    self.compact_tab == NotebookPaneTab::Sources,
                    true,
                    theme,
                    move |ev, w, cx| {
                        on_src_tab(
                            NotebookAction::SetCompactTab(NotebookPaneTab::Sources),
                            ev,
                            w,
                            cx,
                        )
                    },
                ))
                .child(action_pill(
                    "nb_tab_chat",
                    "Chat",
                    None,
                    self.compact_tab == NotebookPaneTab::Chat,
                    true,
                    theme,
                    move |ev, w, cx| {
                        on_chat_tab(
                            NotebookAction::SetCompactTab(NotebookPaneTab::Chat),
                            ev,
                            w,
                            cx,
                        )
                    },
                ))
                .child(action_pill(
                    "nb_tab_studio",
                    &format!("Studio ({studio_count})"),
                    None,
                    self.compact_tab == NotebookPaneTab::Studio,
                    true,
                    theme,
                    move |ev, w, cx| {
                        on_studio_tab(
                            NotebookAction::SetCompactTab(NotebookPaneTab::Studio),
                            ev,
                            w,
                            cx,
                        )
                    },
                ));
        } else {
            let on_src_toggle = on_action.clone();
            let on_studio_toggle = on_action.clone();
            right = right
                .child(action_pill(
                    "nb_toggle_sources",
                    "Sources",
                    Some("files"),
                    !self.sources_collapsed,
                    true,
                    theme,
                    move |ev, w, cx| on_src_toggle(NotebookAction::ToggleSourcesPane, ev, w, cx),
                ))
                .child(action_pill(
                    "nb_toggle_studio",
                    "Studio",
                    Some("sparkles"),
                    !self.studio_collapsed,
                    true,
                    theme,
                    move |ev, w, cx| on_studio_toggle(NotebookAction::ToggleStudioPane, ev, w, cx),
                ));
        }

        div()
            .debug_selector(|| "nb_top_bar".to_string())
            .w_full()
            .flex_none()
            .px(theme.space(16.0))
            .py(theme.space(10.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(theme.space(10.0))
            .child(left)
            .child(right)
    }

    fn render_switcher_dropdown(
        &self,
        active: &Notebook,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
    ) -> Stateful<Div> {
        let mut menu = div()
            .debug_selector(|| "nb_switcher_dropdown".to_string())
            .absolute()
            .top(px(48.0))
            .left(px(16.0))
            .w(px(300.0))
            .max_h(px(340.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .p(theme.space(6.0))
            .flex()
            .flex_col()
            .gap(theme.space(2.0))
            .scroll_y("nb_switcher_scroll");

        for meta in &self.index.notebooks {
            let is_current = meta.id == active.id;
            let select_id = meta.id.clone();
            let on_sel = on_action.clone();
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("nb_switch_item_{}", meta.id)))
                    .cursor_pointer()
                    .px(theme.space(10.0))
                    .py(theme.space(8.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .when(is_current, |c| c.bg(theme.mockup_seg_active))
                    .hover(|s| s.bg(theme.mockup_hover))
                    .on_click(move |ev, w, cx| {
                        on_sel(NotebookAction::SelectNotebook(select_id.clone()), ev, w, cx);
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme.font(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text)
                                    .child(meta.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .child(format!(
                                        "{} sources · {} notes · {} cells",
                                        meta.source_count, meta.note_count, meta.cell_count
                                    )),
                            ),
                    )
                    .when(is_current, |c| {
                        c.child(icon_svg("check", 14.0).text_color(theme.accent_blue()))
                    }),
            );
        }

        menu
    }

    fn render_sources_pane(
        &self,
        notebook: &Notebook,
        theme: &HermesTheme,
        full_width: bool,
        on_action: &NotebookActionHandler,
    ) -> Div {
        let on_file = on_action.clone();
        let on_pdf = on_action.clone();
        let on_url = on_action.clone();
        let on_web = on_action.clone();
        let on_ast = on_action.clone();
        let on_paste = on_action.clone();
        let on_all = on_action.clone();
        let on_none = on_action.clone();
        let on_filter_focus = on_action.clone();

        let included_count = notebook.included_sources_count();
        let total_count = notebook.sources.len();
        let tokens_est = notebook.included_tokens_estimate();

        let add_buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(theme.space(5.0))
            .child(action_pill(
                "nb_add_file",
                "+ File",
                None,
                false,
                !self.add_source_busy,
                theme,
                move |ev, w, cx| on_file(NotebookAction::PickWorkspaceFiles, ev, w, cx),
            ))
            .child(action_pill(
                "nb_add_pdf",
                "+ PDF",
                None,
                false,
                !self.add_source_busy,
                theme,
                move |ev, w, cx| on_pdf(NotebookAction::PickPdfFile, ev, w, cx),
            ))
            .child(action_pill(
                "nb_add_url",
                "+ URL",
                None,
                self.add_source_mode == Some(AddSourceMode::Url),
                !self.add_source_busy,
                theme,
                move |ev, w, cx| {
                    on_url(NotebookAction::OpenAddSource(AddSourceMode::Url), ev, w, cx)
                },
            ))
            .child(action_pill(
                "nb_add_web",
                "+ Web",
                None,
                self.add_source_mode == Some(AddSourceMode::WebSearch),
                !self.add_source_busy,
                theme,
                move |ev, w, cx| {
                    on_web(
                        NotebookAction::OpenAddSource(AddSourceMode::WebSearch),
                        ev,
                        w,
                        cx,
                    )
                },
            ))
            .child(action_pill(
                "nb_add_ast",
                "+ AST",
                None,
                self.add_source_mode == Some(AddSourceMode::Graphify),
                !self.add_source_busy,
                theme,
                move |ev, w, cx| {
                    on_ast(
                        NotebookAction::OpenAddSource(AddSourceMode::Graphify),
                        ev,
                        w,
                        cx,
                    )
                },
            ))
            .child(action_pill(
                "nb_add_paste",
                "+ Text",
                None,
                self.add_source_mode == Some(AddSourceMode::PasteText),
                !self.add_source_busy,
                theme,
                move |ev, w, cx| {
                    on_paste(
                        NotebookAction::OpenAddSource(AddSourceMode::PasteText),
                        ev,
                        w,
                        cx,
                    )
                },
            ));

        let filter_q = self.source_filter.trim().to_lowercase();
        let filtered_sources: Vec<&NotebookSource> = notebook
            .sources
            .iter()
            .filter(|s| {
                filter_q.is_empty()
                    || s.title.to_lowercase().contains(&filter_q)
                    || s.kind.subtitle().to_lowercase().contains(&filter_q)
            })
            .collect();

        let mut list = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .scroll_y("nb_sources_list_scroll")
            .flex()
            .flex_col()
            .gap(theme.space(6.0))
            .pr(theme.space(2.0));

        if filtered_sources.is_empty() {
            list = list.child(
                div()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(12.5))
                    .line_height(px(18.0))
                    .text_color(theme.mockup_text_muted)
                    .child(if notebook.sources.is_empty() {
                        "No sources yet. Add repo files, Graphify symbols, URLs, PDFs, or pasted text to ground this notebook."
                    } else {
                        "No sources match the filter."
                    }),
            );
        } else {
            for src in filtered_sources {
                list = list.child(self.render_source_row(src, theme, on_action));
            }
        }

        let mut pane = div()
            .debug_selector(|| "nb_sources_pane".to_string())
            .when(full_width, |d| d.flex_1().w_full())
            .when(!full_width, |d| {
                d.w(px(SOURCES_PANE_WIDTH))
                    .flex_none()
                    .border_r_1()
                    .border_color(theme.mockup_border)
            })
            .h_full()
            .min_h_0()
            .bg(theme.mockup_sidebar)
            .p(theme.space(12.0))
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text_bright)
                            .child(format!("Sources ({included_count}/{total_count})")),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(format!("~{tokens_est} tok")),
                    ),
            )
            .child(add_buttons);

        if let Some(mode) = self.add_source_mode {
            pane = pane.child(self.render_add_source_drawer(mode, theme, on_action));
        }

        let filter_focused = matches!(self.focused_field, NotebookFocusField::SourceFilter);
        pane = pane
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .id("nb_source_filter_input")
                            .flex_1()
                            .min_w_0()
                            .px(theme.space(8.0))
                            .py(theme.space(5.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_surface)
                            .border_1()
                            .border_color(if filter_focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .text_size(theme.font(12.0))
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_filter_focus(
                                    NotebookAction::FocusField(NotebookFocusField::SourceFilter),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(input_content(
                                &self.source_filter,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Filter sources...",
                                false,
                                filter_focused,
                                theme,
                            )),
                    )
                    .child(action_pill(
                        "nb_sel_all",
                        "All",
                        None,
                        false,
                        !notebook.sources.is_empty(),
                        theme,
                        move |ev, w, cx| on_all(NotebookAction::SelectAllSources(true), ev, w, cx),
                    ))
                    .child(action_pill(
                        "nb_sel_none",
                        "None",
                        None,
                        false,
                        !notebook.sources.is_empty(),
                        theme,
                        move |ev, w, cx| {
                            on_none(NotebookAction::SelectAllSources(false), ev, w, cx)
                        },
                    )),
            )
            .child(list);

        if let Some(inspection) = &self.inspector {
            if let Some(src) = notebook
                .sources
                .iter()
                .find(|s| s.id == inspection.source_id)
            {
                pane = pane.child(self.render_source_inspector(src, inspection, theme, on_action));
            }
        }

        pane
    }

    fn render_add_source_drawer(
        &self,
        mode: AddSourceMode,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
    ) -> Div {
        let on_close = on_action.clone();
        let mut drawer = div()
            .debug_selector(|| "nb_add_source_drawer".to_string())
            .p(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .flex()
            .flex_col()
            .gap(theme.space(8.0));

        let heading = match mode {
            AddSourceMode::Url => "Add Web URL (web_extract)",
            AddSourceMode::WebSearch => "Discover Web Sources (web_search)",
            AddSourceMode::Graphify => "Add AST Slice (query_graphify)",
            AddSourceMode::PasteText => "Paste Note or Excerpt",
        };
        drawer = drawer.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text)
                        .child(heading),
                )
                .child(
                    div()
                        .id("nb_add_drawer_close")
                        .cursor_pointer()
                        .p(theme.space(3.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .hover(|s| s.bg(theme.mockup_hover))
                        .on_click(move |ev, w, cx| {
                            on_close(NotebookAction::CloseAddSource, ev, w, cx)
                        })
                        .child(icon_svg("x", 12.0).text_color(theme.mockup_text_dim)),
                ),
        );

        match mode {
            AddSourceMode::Url => {
                let focused = matches!(self.focused_field, NotebookFocusField::UrlInput);
                let on_focus = on_action.clone();
                let on_submit = on_action.clone();
                drawer = drawer
                    .child(
                        div()
                            .id("nb_url_input")
                            .px(theme.space(8.0))
                            .py(theme.space(6.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_sidebar)
                            .border_1()
                            .border_color(if focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .text_size(theme.font(12.5))
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_focus(
                                    NotebookAction::FocusField(NotebookFocusField::UrlInput),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(input_content(
                                &self.url_draft,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "https://...",
                                false,
                                focused,
                                theme,
                            )),
                    )
                    .child(action_pill(
                        "nb_submit_url",
                        if self.add_source_busy {
                            "Fetching..."
                        } else {
                            "Fetch URL"
                        },
                        None,
                        true,
                        !self.add_source_busy && !self.url_draft.trim().is_empty(),
                        theme,
                        move |ev, w, cx| on_submit(NotebookAction::SubmitUrlSource, ev, w, cx),
                    ));
            }
            AddSourceMode::WebSearch => {
                let focused = matches!(self.focused_field, NotebookFocusField::WebSearchQuery);
                let on_focus = on_action.clone();
                let on_submit = on_action.clone();
                drawer = drawer
                    .child(
                        div()
                            .id("nb_websearch_input")
                            .px(theme.space(8.0))
                            .py(theme.space(6.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_sidebar)
                            .border_1()
                            .border_color(if focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .text_size(theme.font(12.5))
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_focus(
                                    NotebookAction::FocusField(NotebookFocusField::WebSearchQuery),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(input_content(
                                &self.web_search_query,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Search docs or topics...",
                                false,
                                focused,
                                theme,
                            )),
                    )
                    .child(action_pill(
                        "nb_submit_websearch",
                        if self.add_source_busy {
                            "Searching..."
                        } else {
                            "Search Web"
                        },
                        None,
                        true,
                        !self.add_source_busy && !self.web_search_query.trim().is_empty(),
                        theme,
                        move |ev, w, cx| on_submit(NotebookAction::SubmitWebSearch, ev, w, cx),
                    ));

                if !self.web_search_hits.is_empty() {
                    let mut hits_col = div()
                        .max_h(px(160.0))
                        .scroll_y("nb_websearch_hits")
                        .flex()
                        .flex_col()
                        .gap(theme.space(5.0));
                    for (ix, hit) in self.web_search_hits.iter().enumerate() {
                        let on_import = on_action.clone();
                        hits_col = hits_col.child(
                            div()
                                .p(theme.space(7.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .bg(theme.mockup_sidebar)
                                .border_1()
                                .border_color(theme.mockup_border)
                                .flex()
                                .flex_col()
                                .gap(theme.space(4.0))
                                .child(
                                    div()
                                        .text_size(theme.font(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.mockup_text)
                                        .truncate()
                                        .child(hit.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(theme.font(11.0))
                                        .text_color(theme.mockup_text_dim)
                                        .truncate()
                                        .child(hit.url.clone()),
                                )
                                .child(action_pill(
                                    format!("nb_import_hit_{ix}"),
                                    if hit.importing {
                                        "Importing..."
                                    } else {
                                        "+ Import Source"
                                    },
                                    None,
                                    false,
                                    !hit.importing,
                                    theme,
                                    move |ev, w, cx| {
                                        on_import(NotebookAction::ImportWebSearchHit(ix), ev, w, cx)
                                    },
                                )),
                        );
                    }
                    drawer = drawer.child(hits_col);
                }
            }
            AddSourceMode::Graphify => {
                let focused = matches!(self.focused_field, NotebookFocusField::GraphifyQuery);
                let on_focus = on_action.clone();
                let on_submit = on_action.clone();
                drawer = drawer
                    .child(
                        div()
                            .id("nb_graphify_input")
                            .px(theme.space(8.0))
                            .py(theme.space(6.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_sidebar)
                            .border_1()
                            .border_color(if focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .text_size(theme.font(12.5))
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_focus(
                                    NotebookAction::FocusField(NotebookFocusField::GraphifyQuery),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(input_content(
                                &self.graphify_query,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Symbol or function name...",
                                false,
                                focused,
                                theme,
                            )),
                    )
                    .child(action_pill(
                        "nb_submit_graphify",
                        if self.add_source_busy {
                            "Indexing..."
                        } else {
                            "Add AST Slice"
                        },
                        None,
                        true,
                        !self.add_source_busy && !self.graphify_query.trim().is_empty(),
                        theme,
                        move |ev, w, cx| on_submit(NotebookAction::SubmitGraphifyQuery, ev, w, cx),
                    ));
            }
            AddSourceMode::PasteText => {
                let title_focused = matches!(self.focused_field, NotebookFocusField::PasteTitle);
                let body_focused = matches!(self.focused_field, NotebookFocusField::PasteBody);
                let on_tf = on_action.clone();
                let on_bf = on_action.clone();
                let on_submit = on_action.clone();
                drawer = drawer
                    .child(
                        div()
                            .id("nb_paste_title")
                            .px(theme.space(8.0))
                            .py(theme.space(6.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_sidebar)
                            .border_1()
                            .border_color(if title_focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .text_size(theme.font(12.5))
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_tf(
                                    NotebookAction::FocusField(NotebookFocusField::PasteTitle),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(input_content(
                                &self.paste_title,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Source title...",
                                false,
                                title_focused,
                                theme,
                            )),
                    )
                    .child(
                        div()
                            .id("nb_paste_body")
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_sidebar)
                            .border_1()
                            .border_color(if body_focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_bf(
                                    NotebookAction::FocusField(NotebookFocusField::PasteBody),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(
                                div()
                                    .min_h(px(72.0))
                                    .max_h(px(140.0))
                                    .scroll_y("nb_paste_body_scroll")
                                    .px(theme.space(8.0))
                                    .py(theme.space(6.0))
                                    .text_size(theme.font(12.0))
                                    .child(multiline_input_content(
                                        &self.paste_body,
                                        self.text_state.cursor,
                                        self.text_state.anchor,
                                        "Paste text, specs, or logs...",
                                        body_focused,
                                        theme,
                                    )),
                            ),
                    )
                    .child(action_pill(
                        "nb_submit_paste",
                        "Add Source",
                        None,
                        true,
                        !self.paste_body.trim().is_empty(),
                        theme,
                        move |ev, w, cx| on_submit(NotebookAction::SubmitPasteSource, ev, w, cx),
                    ));
            }
        }

        drawer
    }

    fn render_source_row(
        &self,
        src: &NotebookSource,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
    ) -> Stateful<Div> {
        let is_inspected = self
            .inspector
            .as_ref()
            .is_some_and(|ins| ins.source_id == src.id);
        let toggle_id = src.id.clone();
        let inspect_id = src.id.clone();
        let refresh_id = src.id.clone();
        let remove_id = src.id.clone();
        let on_toggle = on_action.clone();
        let on_inspect = on_action.clone();
        let on_refresh = on_action.clone();
        let on_remove = on_action.clone();

        div()
            .id(SharedString::from(format!("nb_src_row_{}", src.id)))
            .p(theme.space(9.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(if is_inspected {
                theme.mockup_seg_active
            } else {
                theme.mockup_surface
            })
            .border_1()
            .border_color(if is_inspected {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(theme.space(5.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(7.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("nb_src_check_{}", src.id)))
                            .size(px(16.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .border_1()
                            .border_color(if src.included {
                                theme.accent_blue
                            } else {
                                theme.mockup_border_strong
                            })
                            .bg(if src.included {
                                theme.accent_blue
                            } else {
                                theme.mockup_sidebar
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_toggle(
                                    NotebookAction::ToggleSourceIncluded(toggle_id.clone()),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .when(src.included, |c| {
                                c.child(
                                    icon_svg("check", 12.0).text_color(theme.accent_contrast_fg()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("nb_src_open_{}", src.id)))
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_inspect(
                                    NotebookAction::InspectSource {
                                        source_id: inspect_id.clone(),
                                        start_line: None,
                                        end_line: None,
                                        citation_number: None,
                                    },
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme.font(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if src.included {
                                        theme.mockup_text
                                    } else {
                                        theme.mockup_text_dim
                                    })
                                    .child(src.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("nb_src_del_{}", src.id)))
                            .cursor_pointer()
                            .p(theme.space(2.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .hover(|s| s.bg(theme.mockup_hover))
                            .on_click(move |ev, w, cx| {
                                on_remove(
                                    NotebookAction::RemoveSource(remove_id.clone()),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(icon_svg("x", 12.0).text_color(theme.mockup_text_dim)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(5.0))
                            .child(
                                div()
                                    .px(theme.space(5.0))
                                    .py(theme.space(1.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .bg(theme.mockup_chip)
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_muted)
                                    .child(src.kind.badge_label()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .child(src.kind.subtitle()),
                            ),
                    )
                    .when(src.stale, |c| {
                        c.child(
                            div()
                                .id(SharedString::from(format!("nb_src_refresh_{}", src.id)))
                                .cursor_pointer()
                                .px(theme.space(6.0))
                                .py(theme.space(1.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .bg(theme.mockup_accent_chip_bg)
                                .text_size(theme.font(11.0))
                                .text_color(theme.warning_amber())
                                .on_click(move |ev, w, cx| {
                                    on_refresh(
                                        NotebookAction::RefreshSource(refresh_id.clone()),
                                        ev,
                                        w,
                                        cx,
                                    )
                                })
                                .child("Stale · Refresh"),
                        )
                    }),
            )
    }

    fn render_source_inspector(
        &self,
        src: &NotebookSource,
        inspection: &SourceInspection,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
    ) -> Div {
        let on_close = on_action.clone();
        let text = self
            .source_texts
            .get(&src.id)
            .map(String::as_str)
            .unwrap_or("");

        let header_meta = match (
            inspection.citation_number,
            inspection.highlight_start_line,
            inspection.highlight_end_line,
        ) {
            (Some(num), Some(s), Some(e)) => format!("Citation [{num}] · L{s}–L{e}"),
            (_, Some(s), Some(e)) => format!("Lines {s}–{e}"),
            _ => src.kind.subtitle(),
        };

        let mut lines_box = div()
            .flex_1()
            .min_h_0()
            .max_h(px(230.0))
            .scroll_both("nb_inspector_lines_scroll")
            .p(theme.space(8.0))
            .flex()
            .flex_col()
            .gap(theme.space(1.0))
            .font_family(theme.font_mono()[0].clone())
            .text_size(theme.font(11.5))
            .line_height(px(17.0));

        // Keep rendering responsive on huge files by centering window around highlighted range
        let total_lines = text.lines().count();
        let (window_start, window_end) = if let Some(hl_start) = inspection.highlight_start_line {
            let start = hl_start.saturating_sub(30).max(1);
            let end = (inspection.highlight_end_line.unwrap_or(hl_start) + 60).min(total_lines);
            (start, end)
        } else {
            (1, total_lines.min(180))
        };

        for (idx, line_str) in text.lines().enumerate() {
            let line_no = idx + 1;
            if line_no < window_start || line_no > window_end {
                continue;
            }
            let highlighted = match (
                inspection.highlight_start_line,
                inspection.highlight_end_line,
            ) {
                (Some(s), Some(e)) => line_no >= s && line_no <= e,
                (Some(s), None) => line_no == s,
                _ => false,
            };
            lines_box = lines_box.child(
                div()
                    .w_full()
                    .px(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .when(highlighted, |row| {
                        row.bg(theme.mockup_accent_chip_bg)
                            .border_l_2()
                            .border_color(theme.accent_blue)
                    })
                    .flex()
                    .flex_row()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .w(px(34.0))
                            .flex_none()
                            .text_color(theme.mockup_text_dim)
                            .child(format!("{line_no:>3}")),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_color(if highlighted {
                                theme.mockup_text_bright
                            } else {
                                theme.mockup_text_base
                            })
                            .child(if line_str.is_empty() {
                                " ".to_string()
                            } else {
                                line_str.to_string()
                            }),
                    ),
            );
        }

        div()
            .debug_selector(|| "nb_source_inspector".to_string())
            .flex_none()
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .px(theme.space(10.0))
                    .py(theme.space(7.0))
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme.font(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text)
                                    .child(src.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.accent_blue())
                                    .child(header_meta),
                            ),
                    )
                    .child(
                        div()
                            .id("nb_inspector_close")
                            .cursor_pointer()
                            .p(theme.space(3.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .hover(|s| s.bg(theme.mockup_hover))
                            .on_click(move |ev, w, cx| {
                                on_close(NotebookAction::CloseInspector, ev, w, cx)
                            })
                            .child(icon_svg("x", 12.0).text_color(theme.mockup_text_dim)),
                    ),
            )
            .child(lines_box)
    }

    fn render_chat_pane(
        &self,
        notebook: &Notebook,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
        on_copy: Option<&TextCopyHandler>,
    ) -> Div {
        let mut feed_inner = div()
            .w_full()
            .max_w(px(740.0))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(theme.space(18.0))
            .py(theme.space(18.0))
            .px(theme.space(20.0));

        if notebook.turns.is_empty() {
            feed_inner = feed_inner.child(
                div()
                    .p(theme.space(18.0))
                    .rounded(px(crate::theme::RadiusTokens::PANEL))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .text_size(theme.font(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text_bright)
                            .child(format!("Ask anything about {}", notebook.title)),
                    )
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .line_height(px(20.0))
                            .text_color(theme.mockup_text_muted)
                            .child(if notebook.included_sources_count() == 0 {
                                "Check or add sources in the left panel, then ask questions grounded with clickable [n] citations."
                            } else {
                                "Answers cite matching passages inline with clickable [n] badges and can be saved straight into Studio notes."
                            }),
                    ),
            );
        } else {
            for turn in &notebook.turns {
                feed_inner =
                    feed_inner.child(self.render_chat_turn(turn, theme, on_action, on_copy));
            }
        }

        let feed_scroll = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .scroll_y("nb_chat_feed_scroll")
            .child(feed_inner);

        let included = notebook.included_sources_count();
        let total = notebook.sources.len();
        let tokens = notebook.included_tokens_estimate();
        let chat_focused = matches!(self.focused_field, NotebookFocusField::ChatInput);
        let on_focus_chat = on_action.clone();
        let on_send = on_action.clone();
        let on_stop = on_action.clone();
        let on_clear = on_action.clone();

        let composer = div()
            .w_full()
            .flex_none()
            .px(theme.space(20.0))
            .pb(theme.space(18.0))
            .pt(theme.space(8.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space(8.0))
            .child(
                div()
                    .w_full()
                    .max_w(px(740.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(theme.space(6.0))
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_dim)
                    .child(if included > 0 {
                        format!("Grounded in {included}/{total} checked sources · ~{tokens} tokens")
                    } else {
                        "No sources checked — select sources on the left".to_string()
                    })
                    .when(!notebook.turns.is_empty() && !self.is_generating(), |c| {
                        c.child(action_pill(
                            "nb_clear_chat",
                            "Clear chat",
                            None,
                            false,
                            true,
                            theme,
                            move |ev, w, cx| on_clear(NotebookAction::ClearChat, ev, w, cx),
                        ))
                    }),
            )
            .child(
                div()
                    .id("nb_chat_composer_card")
                    .debug_selector(|| "nb_chat_composer_card".to_string())
                    .w_full()
                    .max_w(px(740.0))
                    .rounded(px(crate::theme::RadiusTokens::COMPOSER))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(if chat_focused {
                        theme.mockup_accent_border
                    } else {
                        theme.mockup_border_strong
                    })
                    .p(theme.space(14.0))
                    .flex()
                    .flex_col()
                    .gap(theme.space(12.0))
                    .cursor_pointer()
                    .on_click(move |ev, w, cx| {
                        on_focus_chat(
                            NotebookAction::FocusField(NotebookFocusField::ChatInput),
                            ev,
                            w,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .min_h(px(36.0))
                            .max_h(px(140.0))
                            .scroll_y("nb_chat_input_scroll")
                            .text_size(theme.font(14.5))
                            .line_height(px(21.0))
                            .child(multiline_input_content(
                                &self.chat_draft,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Ask a source-grounded question...",
                                chat_focused,
                                theme,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(theme.font(11.5))
                                    .text_color(theme.mockup_text_dim)
                                    .child("Enter to send · Shift+Enter newline · Click [n] to verify source"),
                            )
                            .child(if self.active_chat_turn_id.is_some() {
                                action_pill(
                                    "nb_chat_stop_btn",
                                    "Stop",
                                    None,
                                    false,
                                    true,
                                    theme,
                                    move |ev, w, cx| {
                                        on_stop(NotebookAction::StopGeneration, ev, w, cx)
                                    },
                                )
                            } else {
                                action_pill(
                                    "nb_chat_send_btn",
                                    "Ask",
                                    Some("arrow-up"),
                                    true,
                                    !self.chat_draft.trim().is_empty(),
                                    theme,
                                    move |ev, w, cx| on_send(NotebookAction::SendPrompt, ev, w, cx),
                                )
                            }),
                    ),
            );

        div()
            .debug_selector(|| "nb_chat_pane".to_string())
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas)
            .child(feed_scroll)
            .child(composer)
    }

    fn render_chat_turn(
        &self,
        turn: &NotebookTurn,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
        on_copy: Option<&TextCopyHandler>,
    ) -> Div {
        match turn.role {
            TurnRole::User => div().w_full().flex().justify_end().child(
                div()
                    .max_w(px(480.0))
                    .px(theme.space(16.0))
                    .py(theme.space(10.0))
                    .rounded(px(crate::theme::RadiusTokens::COMPOSER))
                    .bg(theme.mockup_hover)
                    .text_size(theme.font(14.5))
                    .line_height(px(22.0))
                    .text_color(theme.mockup_text)
                    .child(turn.content.clone()),
            ),
            TurnRole::Assistant => {
                let valid_nums: HashSet<usize> = turn.citations.iter().map(|c| c.number).collect();
                let linked_md = linkify_citations(&turn.content, &valid_nums);
                let on_link = make_citation_link_handler(&turn.citations, on_action);

                let turn_id_copy = turn.id.clone();
                let turn_id_save = turn.id.clone();
                let turn_id_retry = turn.id.clone();
                let on_copy_btn = on_action.clone();
                let on_save_btn = on_action.clone();
                let on_retry_btn = on_action.clone();

                let mut box_div = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme.space(10.0));

                if let Some(thought) = &turn.thought {
                    if !thought.trim().is_empty() {
                        box_div = box_div.child(
                            div()
                                .px(theme.space(10.0))
                                .py(theme.space(6.0))
                                .rounded(px(crate::theme::RadiusTokens::ROW))
                                .bg(theme.mockup_sidebar)
                                .border_1()
                                .border_color(theme.mockup_border)
                                .text_size(theme.font(12.0))
                                .text_color(theme.mockup_text_dim)
                                .child(format!("Reasoning ({} chars)", thought.chars().count())),
                        );
                    }
                }

                if turn.content.is_empty() && turn.streaming {
                    box_div = box_div.child(
                        div()
                            .text_size(theme.font(13.5))
                            .text_color(theme.mockup_text_muted)
                            .child("Synthesizing grounded answer..."),
                    );
                } else {
                    box_div = box_div.child(render_markdown_with_links(
                        &linked_md,
                        theme,
                        &format!("nb_turn_{}", turn.id),
                        on_copy,
                        Some(&on_link),
                    ));
                }

                if let Some(err) = &turn.error {
                    box_div = box_div.child(
                        div()
                            .px(theme.space(10.0))
                            .py(theme.space(6.0))
                            .rounded(px(crate::theme::RadiusTokens::ROW))
                            .bg(theme.rose_bg)
                            .text_size(theme.font(12.5))
                            .text_color(theme.rose_fg)
                            .child(err.clone()),
                    );
                }

                if !turn.citations.is_empty() {
                    let mut chips = div().flex().flex_row().flex_wrap().gap(theme.space(6.0));
                    for cite in &turn.citations {
                        let on_cite = on_action.clone();
                        let src_id = cite.source_id.clone();
                        let start_line = cite.start_line;
                        let end_line = cite.end_line;
                        let num = cite.number;
                        let cite_sel = format!("nb_cite_{}_{}", turn.id, num);
                        chips = chips.child(
                            div()
                                .id(SharedString::from(cite_sel.clone()))
                                .debug_selector(move || cite_sel)
                                .cursor_pointer()
                                .px(theme.space(8.0))
                                .py(theme.space(3.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .bg(theme.mockup_accent_chip_bg)
                                .hover(|s| s.bg(theme.mockup_hover))
                                .text_size(theme.font(11.5))
                                .text_color(theme.accent_blue())
                                .on_click(move |ev, w, cx| {
                                    on_cite(
                                        NotebookAction::InspectSource {
                                            source_id: src_id.clone(),
                                            start_line: Some(start_line),
                                            end_line: Some(end_line),
                                            citation_number: Some(num),
                                        },
                                        ev,
                                        w,
                                        cx,
                                    )
                                })
                                .child(format!(
                                    "[{num}] {} L{start_line}–{end_line}",
                                    cite.source_title
                                )),
                        );
                    }
                    box_div = box_div.child(chips);
                }

                if !turn.streaming {
                    box_div = box_div.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(8.0))
                            .child(action_pill(
                                format!("nb_copy_turn_{}", turn.id),
                                "Copy",
                                None,
                                false,
                                !turn.content.is_empty(),
                                theme,
                                move |ev, w, cx| {
                                    on_copy_btn(
                                        NotebookAction::CopyTurn(turn_id_copy.clone()),
                                        ev,
                                        w,
                                        cx,
                                    )
                                },
                            ))
                            .child(action_pill(
                                format!("nb_save_note_{}", turn.id),
                                "Save to Note",
                                Some("notebooks"),
                                false,
                                !turn.content.is_empty(),
                                theme,
                                move |ev, w, cx| {
                                    on_save_btn(
                                        NotebookAction::SaveTurnToNote(turn_id_save.clone()),
                                        ev,
                                        w,
                                        cx,
                                    )
                                },
                            ))
                            .child(action_pill(
                                format!("nb_retry_turn_{}", turn.id),
                                "Retry",
                                Some("retry"),
                                false,
                                !self.is_generating(),
                                theme,
                                move |ev, w, cx| {
                                    on_retry_btn(
                                        NotebookAction::RetryTurn(turn_id_retry.clone()),
                                        ev,
                                        w,
                                        cx,
                                    )
                                },
                            )),
                    );
                }

                box_div
            }
        }
    }

    fn render_studio_pane(
        &self,
        notebook: &Notebook,
        theme: &HermesTheme,
        full_width: bool,
        on_action: &NotebookActionHandler,
        on_copy: Option<&TextCopyHandler>,
    ) -> Div {
        let mut gen_grid = div().flex().flex_row().flex_wrap().gap(theme.space(6.0));
        for kind in StudioGeneratorKind::ALL {
            let is_running = self
                .active_studio_job
                .as_ref()
                .is_some_and(|(k, _)| *k == kind);
            let on_gen = on_action.clone();
            gen_grid = gen_grid.child(
                div()
                    .id(SharedString::from(format!("nb_studio_gen_{:?}", kind)))
                    .w(px(164.0))
                    .p(theme.space(9.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(if is_running {
                        theme.accent_blue
                    } else {
                        theme.mockup_border
                    })
                    .when(!self.is_generating(), |d| {
                        d.cursor_pointer().hover(|s| s.bg(theme.mockup_hover))
                    })
                    .when(self.is_generating() && !is_running, |d| d.opacity(0.5))
                    .on_click(move |ev, w, cx| {
                        on_gen(NotebookAction::GenerateStudio(kind), ev, w, cx);
                    })
                    .flex()
                    .flex_col()
                    .gap(theme.space(3.0))
                    .child(
                        div()
                            .text_size(theme.font(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_running {
                                theme.accent_blue()
                            } else {
                                theme.mockup_text
                            })
                            .child(if is_running {
                                format!("{}...", kind.label())
                            } else {
                                kind.label().to_string()
                            }),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(kind.short_description()),
                    ),
            );
        }

        let on_add_note = on_action.clone();
        let on_add_sh = on_action.clone();
        let on_add_py = on_action.clone();

        let create_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(theme.space(6.0))
            .child(action_pill(
                "nb_add_blank_note",
                "+ Note",
                None,
                false,
                true,
                theme,
                move |ev, w, cx| on_add_note(NotebookAction::AddBlankNote, ev, w, cx),
            ))
            .child(action_pill(
                "nb_add_sh_cell",
                "+ Shell Cell",
                None,
                false,
                true,
                theme,
                move |ev, w, cx| {
                    on_add_sh(NotebookAction::AddCodeCell(CellLanguage::Shell), ev, w, cx)
                },
            ))
            .child(action_pill(
                "nb_add_py_cell",
                "+ Python Cell",
                None,
                false,
                true,
                theme,
                move |ev, w, cx| {
                    on_add_py(NotebookAction::AddCodeCell(CellLanguage::Python), ev, w, cx)
                },
            ));

        let mut stack = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .scroll_y("nb_studio_stack_scroll")
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .pr(theme.space(2.0));

        for note in &notebook.notes {
            stack = stack.child(self.render_studio_note(note, theme, on_action, on_copy));
        }

        for cell in &notebook.cells {
            stack = stack.child(self.render_code_cell(cell, theme, on_action));
        }

        if notebook.notes.is_empty() && notebook.cells.is_empty() {
            stack = stack.child(
                div()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(12.5))
                    .line_height(px(18.0))
                    .text_color(theme.mockup_text_muted)
                    .child("Generate a Briefing Doc, Study Guide, FAQ, or Timeline—or add editable Markdown notes and executable Python/Shell cells."),
            );
        }

        div()
            .debug_selector(|| "nb_studio_pane".to_string())
            .when(full_width, |d| d.flex_1().w_full())
            .when(!full_width, |d| {
                d.w(px(STUDIO_PANE_WIDTH))
                    .flex_none()
                    .border_l_1()
                    .border_color(theme.mockup_border)
            })
            .h_full()
            .min_h_0()
            .bg(theme.mockup_sidebar)
            .p(theme.space(12.0))
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Studio & Notes"),
            )
            .child(gen_grid)
            .child(create_row)
            .child(stack)
    }

    fn render_studio_note(
        &self,
        note: &StudioNote,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
        on_copy: Option<&TextCopyHandler>,
    ) -> Div {
        let is_editing = self.editing_note_ids.contains(&note.id);
        let id_pin = note.id.clone();
        let id_edit = note.id.clone();
        let id_del = note.id.clone();
        let id_title_focus = note.id.clone();
        let id_body_focus = note.id.clone();
        let on_pin = on_action.clone();
        let on_edit = on_action.clone();
        let on_del = on_action.clone();
        let on_tf = on_action.clone();
        let on_bf = on_action.clone();

        let title_focused = matches!(
            &self.focused_field,
            NotebookFocusField::NoteTitle(id) if id == &note.id
        );
        let body_focused = matches!(
            &self.focused_field,
            NotebookFocusField::NoteBody(id) if id == &note.id
        );

        let mut card = div()
            .p(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(if note.pinned {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(6.0))
                    .child(if is_editing {
                        div()
                            .id(SharedString::from(format!("nb_note_title_in_{}", note.id)))
                            .flex_1()
                            .min_w_0()
                            .px(theme.space(6.0))
                            .py(theme.space(3.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_sidebar)
                            .border_1()
                            .border_color(if title_focused {
                                theme.accent_blue
                            } else {
                                theme.mockup_border
                            })
                            .text_size(theme.font(12.5))
                            .cursor_pointer()
                            .on_click(move |ev, w, cx| {
                                on_tf(
                                    NotebookAction::FocusField(NotebookFocusField::NoteTitle(
                                        id_title_focus.clone(),
                                    )),
                                    ev,
                                    w,
                                    cx,
                                )
                            })
                            .child(input_content(
                                &note.title,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Note title...",
                                false,
                                title_focused,
                                theme,
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(6.0))
                            .when_some(note.generator, |d, kind| {
                                d.child(
                                    div()
                                        .px(theme.space(5.0))
                                        .py(theme.space(1.0))
                                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                        .bg(theme.mockup_accent_chip_bg)
                                        .text_size(theme.font(11.0))
                                        .text_color(theme.accent_blue())
                                        .child(kind.label()),
                                )
                            })
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme.font(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text)
                                    .child(note.title.clone()),
                            )
                            .into_any_element()
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(4.0))
                            .child(action_pill(
                                format!("nb_note_pin_{}", note.id),
                                if note.pinned { "Pinned" } else { "Pin" },
                                None,
                                note.pinned,
                                true,
                                theme,
                                move |ev, w, cx| {
                                    on_pin(NotebookAction::ToggleNotePin(id_pin.clone()), ev, w, cx)
                                },
                            ))
                            .child(action_pill(
                                format!("nb_note_edit_{}", note.id),
                                if is_editing { "Done" } else { "Edit" },
                                None,
                                is_editing,
                                true,
                                theme,
                                move |ev, w, cx| {
                                    on_edit(
                                        NotebookAction::ToggleNoteEdit(id_edit.clone()),
                                        ev,
                                        w,
                                        cx,
                                    )
                                },
                            ))
                            .child(
                                div()
                                    .id(SharedString::from(format!("nb_note_del_{}", note.id)))
                                    .cursor_pointer()
                                    .p(theme.space(3.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .hover(|s| s.bg(theme.mockup_hover))
                                    .on_click(move |ev, w, cx| {
                                        on_del(
                                            NotebookAction::DeleteNote(id_del.clone()),
                                            ev,
                                            w,
                                            cx,
                                        )
                                    })
                                    .child(icon_svg("x", 12.0).text_color(theme.mockup_text_dim)),
                            ),
                    ),
            );

        if is_editing {
            card = card.child(
                div()
                    .id(SharedString::from(format!("nb_note_body_in_{}", note.id)))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_sidebar)
                    .border_1()
                    .border_color(if body_focused {
                        theme.accent_blue
                    } else {
                        theme.mockup_border
                    })
                    .cursor_pointer()
                    .on_click(move |ev, w, cx| {
                        on_bf(
                            NotebookAction::FocusField(NotebookFocusField::NoteBody(
                                id_body_focus.clone(),
                            )),
                            ev,
                            w,
                            cx,
                        )
                    })
                    .child(
                        div()
                            .min_h(px(90.0))
                            .max_h(px(260.0))
                            .scroll_y(&format!("nb_note_edit_scroll_{}", note.id))
                            .p(theme.space(8.0))
                            .font_family(theme.font_sans()[0].clone())
                            .text_size(theme.font(12.0))
                            .child(multiline_input_content(
                                &note.markdown,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                "Write Markdown note...",
                                body_focused,
                                theme,
                            )),
                    ),
            );
        } else {
            let valid: HashSet<usize> = note.citations.iter().map(|c| c.number).collect();
            let linked = linkify_citations(&note.markdown, &valid);
            let on_link = make_citation_link_handler(&note.citations, on_action);
            card = card.child(render_markdown_with_links(
                &linked,
                theme,
                &format!("nb_note_{}", note.id),
                on_copy,
                Some(&on_link),
            ));
        }

        card
    }

    fn render_code_cell(
        &self,
        cell: &CodeCell,
        theme: &HermesTheme,
        on_action: &NotebookActionHandler,
    ) -> Div {
        let is_running = cell.status == CellRunStatus::Running
            || self.running_cell_id.as_deref() == Some(&cell.id);
        let code_focused = matches!(
            &self.focused_field,
            NotebookFocusField::CellCode(id) if id == &cell.id
        );
        let id_lang = cell.id.clone();
        let id_run = cell.id.clone();
        let id_stop = cell.id.clone();
        let id_del = cell.id.clone();
        let id_focus = cell.id.clone();
        let id_clear = cell.id.clone();
        let id_save_src = cell.id.clone();
        let id_fix = cell.id.clone();

        let on_lang = on_action.clone();
        let on_run = on_action.clone();
        let on_stop = on_action.clone();
        let on_del = on_action.clone();
        let on_focus = on_action.clone();
        let on_clear = on_action.clone();
        let on_save_src = on_action.clone();
        let on_fix = on_action.clone();

        let mut card = div()
            .p(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(if code_focused {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(6.0))
                            .child(action_pill(
                                format!("nb_cell_lang_{}", cell.id),
                                cell.language.label(),
                                None,
                                false,
                                !is_running,
                                theme,
                                move |ev, w, cx| {
                                    on_lang(
                                        NotebookAction::ToggleCellLanguage(id_lang.clone()),
                                        ev,
                                        w,
                                        cx,
                                    )
                                },
                            ))
                            .child(
                                div()
                                    .text_size(theme.font(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text)
                                    .child(cell.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(5.0))
                            .child(if is_running {
                                action_pill(
                                    format!("nb_cell_stop_{}", cell.id),
                                    "Stop",
                                    None,
                                    false,
                                    true,
                                    theme,
                                    move |ev, w, cx| {
                                        on_stop(
                                            NotebookAction::StopCell(id_stop.clone()),
                                            ev,
                                            w,
                                            cx,
                                        )
                                    },
                                )
                            } else {
                                action_pill(
                                    format!("nb_cell_run_{}", cell.id),
                                    "Run",
                                    Some("bolt"),
                                    true,
                                    !cell.code.trim().is_empty(),
                                    theme,
                                    move |ev, w, cx| {
                                        on_run(NotebookAction::RunCell(id_run.clone()), ev, w, cx)
                                    },
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("nb_cell_del_{}", cell.id)))
                                    .cursor_pointer()
                                    .p(theme.space(3.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .hover(|s| s.bg(theme.mockup_hover))
                                    .on_click(move |ev, w, cx| {
                                        on_del(
                                            NotebookAction::DeleteCell(id_del.clone()),
                                            ev,
                                            w,
                                            cx,
                                        )
                                    })
                                    .child(icon_svg("x", 12.0).text_color(theme.mockup_text_dim)),
                            ),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("nb_cell_code_{}", cell.id)))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_sidebar)
                    .border_1()
                    .border_color(if code_focused {
                        theme.accent_blue
                    } else {
                        theme.mockup_border
                    })
                    .cursor_pointer()
                    .on_click(move |ev, w, cx| {
                        on_focus(
                            NotebookAction::FocusField(NotebookFocusField::CellCode(
                                id_focus.clone(),
                            )),
                            ev,
                            w,
                            cx,
                        )
                    })
                    .child(
                        div()
                            .min_h(px(54.0))
                            .max_h(px(180.0))
                            .scroll_both(&format!("nb_cell_code_scroll_{}", cell.id))
                            .p(theme.space(8.0))
                            .font_family(theme.font_mono()[0].clone())
                            .text_size(theme.font(12.0))
                            .line_height(px(18.0))
                            .child(multiline_input_content(
                                &cell.code,
                                self.text_state.cursor,
                                self.text_state.anchor,
                                match cell.language {
                                    CellLanguage::Shell => "# shell command...",
                                    CellLanguage::Python => "# python code...",
                                },
                                code_focused,
                                theme,
                            )),
                    ),
            );

        let has_output = !cell.stdout.is_empty()
            || !cell.stderr.is_empty()
            || cell.status != CellRunStatus::Idle;
        if has_output {
            let status_color = match cell.status {
                CellRunStatus::Succeeded => theme.sage_fg,
                CellRunStatus::Failed | CellRunStatus::TimedOut => theme.rose_fg,
                CellRunStatus::Running => theme.accent_blue,
                CellRunStatus::Canceled => theme.warning_amber,
                CellRunStatus::Idle => theme.mockup_text_dim,
            };
            let meta_text = format!(
                "{}{}{}",
                cell.status.label(),
                cell.runner_label
                    .as_deref()
                    .map(|l| format!(" · {l}"))
                    .unwrap_or_default(),
                cell.duration_ms
                    .map(|ms| format!(" · {ms}ms"))
                    .unwrap_or_default()
            );

            let mut out_box = div()
                .rounded(px(crate::theme::RadiusTokens::ROW))
                .bg(theme.mockup_body)
                .border_1()
                .border_color(theme.mockup_border)
                .p(theme.space(8.0))
                .flex()
                .flex_col()
                .gap(theme.space(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(theme.font(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(status_color)
                                .child(meta_text),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(theme.space(5.0))
                                .when(!cell.stdout.is_empty() || !cell.stderr.is_empty(), |c| {
                                    c.child(action_pill(
                                        format!("nb_cell_savesrc_{}", cell.id),
                                        "Save as Source",
                                        None,
                                        false,
                                        true,
                                        theme,
                                        move |ev, w, cx| {
                                            on_save_src(
                                                NotebookAction::SaveCellOutputAsSource(
                                                    id_save_src.clone(),
                                                ),
                                                ev,
                                                w,
                                                cx,
                                            )
                                        },
                                    ))
                                })
                                .when(
                                    matches!(
                                        cell.status,
                                        CellRunStatus::Failed | CellRunStatus::TimedOut
                                    ) || !cell.stderr.is_empty(),
                                    |c| {
                                        c.child(action_pill(
                                            format!("nb_cell_fix_{}", cell.id),
                                            "Ask AI to fix",
                                            None,
                                            false,
                                            !self.is_generating(),
                                            theme,
                                            move |ev, w, cx| {
                                                on_fix(
                                                    NotebookAction::AskAiToFixCell(id_fix.clone()),
                                                    ev,
                                                    w,
                                                    cx,
                                                )
                                            },
                                        ))
                                    },
                                )
                                .child(action_pill(
                                    format!("nb_cell_clr_{}", cell.id),
                                    "Clear",
                                    None,
                                    false,
                                    true,
                                    theme,
                                    move |ev, w, cx| {
                                        on_clear(
                                            NotebookAction::ClearCellOutput(id_clear.clone()),
                                            ev,
                                            w,
                                            cx,
                                        )
                                    },
                                )),
                        ),
                );

            if !cell.stdout.is_empty() {
                out_box = out_box.child(
                    div()
                        .max_h(px(150.0))
                        .scroll_both(&format!("nb_cell_stdout_{}", cell.id))
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(theme.font(11.5))
                        .line_height(px(17.0))
                        .text_color(theme.mockup_text_base)
                        .whitespace_nowrap()
                        .child(cell.stdout.clone()),
                );
            }
            if !cell.stderr.is_empty() {
                out_box = out_box.child(
                    div()
                        .max_h(px(120.0))
                        .scroll_both(&format!("nb_cell_stderr_{}", cell.id))
                        .p(theme.space(6.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.rose_bg)
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(theme.font(11.5))
                        .line_height(px(17.0))
                        .text_color(theme.rose_fg)
                        .whitespace_nowrap()
                        .child(cell.stderr.clone()),
                );
            }
            card = card.child(out_box);
        }

        card
    }
}

fn make_citation_link_handler(
    citations: &[CitationRef],
    on_action: &NotebookActionHandler,
) -> LinkClickHandler {
    let citations = citations.to_vec();
    let on_action = on_action.clone();
    Rc::new(move |url: &str, window: &mut Window, cx: &mut App| {
        if let Some(num_str) = url.strip_prefix("hex-cite://") {
            if let Ok(num) = num_str.parse::<usize>() {
                if let Some(cite) = citations.iter().find(|c| c.number == num) {
                    let event = ClickEvent::default();
                    on_action(
                        NotebookAction::InspectSource {
                            source_id: cite.source_id.clone(),
                            start_line: Some(cite.start_line),
                            end_line: Some(cite.end_line),
                            citation_number: Some(cite.number),
                        },
                        &event,
                        window,
                        cx,
                    );
                }
            }
            return;
        }
        cx.open_url(url);
    })
}

/// The storage folder with the home directory shortened to `~`.
fn display_storage_path(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match home.and_then(|home| path.strip_prefix(home).ok().map(|rest| rest.to_owned())) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Sources → Ask → Studio: a small picture of how a notebook works.
fn render_workflow_strip(theme: &HermesTheme) -> Div {
    let card = |icon: &'static str, title: &'static str, body: Div| {
        div()
            .flex_1()
            .min_w(px(150.0))
            .p(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(6.0))
                    .child(icon_svg(icon, 12.0).text_color(theme.mockup_text_muted))
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text_muted)
                            .child(title),
                    ),
            )
            .child(body)
    };
    let line = |icon: &'static str, label: &'static str| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(6.0))
            .child(icon_svg(icon, 12.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text)
                    .truncate()
                    .child(label),
            )
    };
    let cite = |n: &'static str| {
        div()
            .px(theme.space(4.0))
            .rounded(px(crate::theme::RadiusTokens::XS))
            .bg(theme.mockup_accent_chip_bg)
            .text_size(theme.font(11.0))
            .text_color(theme.accent_blue())
            .child(n)
    };
    let arrow = || {
        div()
            .flex_none()
            .child(icon_svg("arrow-right", 12.0).text_color(theme.mockup_text_dim))
    };
    let column = || div().flex().flex_col().gap(theme.space(6.0));

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(8.0))
        .child(card(
            "files",
            "Sources",
            column()
                .child(line("file", "auth.rs"))
                .child(line("file", "design-spec.pdf"))
                .child(line("browser", "docs.rs/tokio")),
        ))
        .child(arrow())
        .child(card(
            "chat",
            "Ask",
            column()
                .child(
                    div()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_muted)
                        .child("How are sessions refreshed?"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space(4.0))
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text)
                        .child("A timer renews the token")
                        .child(cite("1"))
                        .child(cite("2")),
                ),
        ))
        .child(arrow())
        .child(card(
            "sparkles",
            "Studio",
            column()
                .child(line("file", "Briefing doc"))
                .child(line("info", "FAQ"))
                .child(line("terminal", "Python cell")),
        ))
}
