//! The workbench's Review surface: every changed file stacked in one
//! scrolling page under its own header, unchanged stretches folded into
//! "N unmodified lines" rows, and a commit bar along the bottom. It lives in
//! the workbench pane like Files or the terminal, so the chat keeps its width.

use gpui::prelude::FluentBuilder;
use gpui::*;

use hex_protocol::diff::DiffLineType;

use super::workbench::{field_text, kbd, wb_icon_button, CodePalette};
use super::ChatView;
use crate::git_review::ChangeKind;
use crate::review::{read_context, split_path, PreparedDiff, ViewRow};
use crate::syntax_highlight::LineTokens;
use crate::theme::{HermesTheme, IconSizeTokens, MockupTypeScale, RadiusTokens, SpaceTokens};
use crate::ui::icon_svg;
use crate::workbench::{WorkbenchInput, WorkbenchTab};

const TOOLBAR_HEIGHT: f32 = 40.0;
const FILE_HEADER_HEIGHT: f32 = 40.0;
const GAP_ROW_HEIGHT: f32 = 32.0;
const LIST_ROW_HEIGHT: f32 = 28.0;
const LINE_HEIGHT: f32 = 20.0;
const FILE_LIST_WIDTH: f32 = 240.0;
/// Width of one digit in the gutter at the diff font size.
const DIGIT_WIDTH: f32 = 7.6;

impl ChatView {
    // ------------------------------------------------------------------
    // Opening and loading
    // ------------------------------------------------------------------

    /// Opens Review in the workbench and reads the working tree.
    pub(super) fn open_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.show_toast("Open a project before reviewing changes", cx);
            return;
        }
        // The workbench only shows beside the chat, so leave Home and the
        // other full-page views.
        if self.show_notebooks {
            self.close_notebooks(cx);
        }
        if self.show_teams {
            self.close_teams(cx);
        }
        if self.show_extensions {
            self.show_extensions = false;
            self.shell.sidebar.extensions_active = false;
        }
        if self.show_tasks {
            self.show_tasks = false;
            self.shell.sidebar.tasks_active = false;
        }
        self.show_tab_overview = false;
        self.show_home = false;
        self.workbench.open_tab(WorkbenchTab::Review);
        self.shell.set_sidebar_collapsed(true);
        self.workbench_focus_handle.focus(window);
        self.sync_workbench_motion(window, cx);
        self.reload_review(cx);
        cx.notify();
    }

    /// Re-reads `git status` and every file's diff, keeping ticks, folds
    /// and the message.
    pub(super) fn reload_review(&mut self, cx: &mut Context<Self>) {
        let branch = self.shell.sidebar.git_branch.clone();
        let branch = if branch == "no git" {
            String::new()
        } else {
            branch
        };
        let generation = self.workbench.review.begin_load(branch);
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || crate::git_review::load_changes(&workspace))
                .await
                .unwrap_or_else(|err| Err(format!("git task failed: {err}")));
            this.update(cx, |view, cx| {
                let review = &mut view.workbench.review;
                if review.generation != generation {
                    return;
                }
                match result {
                    Ok(entries) => {
                        review.set_entries(entries);
                        view.load_review_diffs(generation, cx);
                    }
                    Err(err) => review.set_error(err),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Loads every file's diff in order, each one appearing as it lands.
    fn load_review_diffs(&mut self, generation: u64, cx: &mut Context<Self>) {
        let entries = self.workbench.review.entries.clone();
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let repo =
                crate::git_checkpoints::repo_root(&workspace).unwrap_or_else(|_| workspace.clone());
            for entry in entries {
                let workspace = workspace.clone();
                let repo = repo.clone();
                let path = entry.path.clone();
                let result = rt
                    .spawn_blocking(move || {
                        let raw = crate::git_review::file_diff(&workspace, &entry)?;
                        let text = read_context(&repo, &entry);
                        Ok(PreparedDiff::build(&entry.path, &raw, text))
                    })
                    .await
                    .unwrap_or_else(|err| Err(format!("git task failed: {err}")));
                let current = this
                    .update(cx, |view, cx| {
                        let review = &mut view.workbench.review;
                        if review.generation != generation {
                            return false;
                        }
                        review.set_file_diff(&path, result);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !current {
                    break;
                }
            }
        })
        .detach();
    }

    /// Commits the ticked files with the typed message.
    pub(super) fn commit_review(&mut self, cx: &mut Context<Self>) {
        let review = &mut self.workbench.review;
        if let Some(blocker) = review.commit_blocker() {
            if !review.busy {
                review.error = Some(format!("{blocker} first."));
            }
            cx.notify();
            return;
        }
        review.busy = true;
        review.error = None;
        review.notice = None;
        let message = review.message.trim().to_string();
        let paths = review.included_paths();
        let count = paths.len();
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let subject = message.lines().next().unwrap_or_default().to_string();
            let result = rt
                .spawn_blocking(move || crate::git_review::commit(&workspace, &message, &paths))
                .await
                .unwrap_or_else(|err| Err(format!("git task failed: {err}")));
            this.update(cx, |view, cx| {
                match result {
                    Ok(hash) => {
                        let files = if count == 1 {
                            "1 file".to_string()
                        } else {
                            format!("{count} files")
                        };
                        view.workbench
                            .review
                            .committed(format!("Committed {hash} · {files} · {subject}"));
                        if view.workbench.input == WorkbenchInput::CommitMessage {
                            view.workbench.field.set("", false);
                        }
                        view.start_git_branch_lookup(cx);
                        view.reload_review(cx);
                    }
                    Err(err) => {
                        let review = &mut view.workbench.review;
                        review.busy = false;
                        review.error = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows a changed file in the Files viewer when it lies inside the
    /// workspace, else hands it to the system.
    fn open_review_file(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .workbench
            .review
            .entries
            .get(index)
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let repo = crate::git_checkpoints::repo_root(&self.workspace)
            .unwrap_or_else(|_| self.workspace.clone());
        let full = repo.join(&path);
        let workspace = self
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| self.workspace.clone());
        let inside = full
            .canonicalize()
            .ok()
            .and_then(|full| {
                full.strip_prefix(&workspace)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
            })
            .filter(|_| full.is_file());
        match inside {
            Some(relative) => self.open_workbench_path(&relative, window, cx),
            None => {
                if let Err(err) = open_with_system(&full) {
                    self.show_toast(format!("Could not open {path}: {err}"), cx);
                }
            }
        }
    }

    /// Keys while Review has focus and the message field is not edited.
    pub(super) fn handle_review_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let review = &mut self.workbench.review;
        let selected = review.selected;
        match key {
            "up" | "k" => review.move_selection(-1),
            "down" | "j" => review.move_selection(1),
            "space" => review.toggle_included(selected),
            "a" => review.toggle_all(),
            "x" | "left" | "right" => review.toggle_collapsed(selected),
            "l" => review.show_list = !review.show_list,
            "o" => {
                self.open_review_file(selected, window, cx);
                return true;
            }
            "r" => self.reload_review(cx),
            "enter" | "c" => self.workbench.begin_edit(WorkbenchInput::CommitMessage),
            _ => return false,
        }
        cx.notify();
        true
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    pub(super) fn render_review_surface(
        &mut self,
        theme: &HermesTheme,
        _panel_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let review = &self.workbench.review;
        let editing = self.workbench_focus_handle.is_focused(window)
            && self.workbench.input == WorkbenchInput::CommitMessage;

        let body: AnyElement = if review.loading && review.entries.is_empty() {
            review_note(theme, "refresh", "Reading the working tree…").into_any_element()
        } else if review.entries.is_empty() {
            match review.error.as_ref() {
                Some(error) => review_note(theme, "info", error).into_any_element(),
                None => review_note(theme, "check", "Working tree clean — nothing to commit.")
                    .into_any_element(),
            }
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(review.show_list, |body| {
                    body.child(self.render_review_file_list(theme, cx))
                })
                .child(self.render_review_page(cx))
                .into_any_element()
        };

        div()
            .id("workbench_review")
            .debug_selector(|| "workbench_review".to_string())
            .track_focus(&self.workbench_focus_handle)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, _cx| {
                    this.workbench_focus_handle.focus(window);
                }),
            )
            .child(self.render_review_toolbar(theme, cx))
            .child(body)
            .when(!self.workbench.review.entries.is_empty(), |surface| {
                surface.child(self.render_review_commit_bar(theme, editing, cx))
            })
    }

    /// `master → working tree`, totals, and the list and refresh buttons.
    fn render_review_toolbar(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let review = &self.workbench.review;
        let (adds, dels) = review.totals();
        let files = review.entries.len();
        div()
            .h(px(TOOLBAR_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::MD))
            .pl(theme.space(SpaceTokens::XL))
            .pr(theme.space(SpaceTokens::MD))
            .border_b_1()
            .border_color(theme.mockup_border)
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .child(
                div()
                    .flex_none()
                    .text_color(theme.mockup_text_bright)
                    .child(if review.branch.is_empty() {
                        "HEAD".to_string()
                    } else {
                        review.branch.clone()
                    }),
            )
            .child(icon_svg("arrow-right", IconSizeTokens::SM).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .flex_none()
                    .text_color(theme.mockup_text_bright)
                    .child("working tree"),
            )
            .child(div().flex_1())
            .when(review.loading, |row| {
                row.child(
                    div()
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child("Refreshing…"),
                )
            })
            .when(files > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(if files == 1 {
                            "1 file".to_string()
                        } else {
                            format!("{files} files")
                        }),
                )
                .child(diff_stats(theme, adds, dels))
            })
            .child(
                wb_icon_button(
                    theme,
                    "review_toggle_list",
                    "sidebar",
                    review.show_list,
                    true,
                )
                .tooltip(crate::ui::pill::text_tooltip("File list (L)"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let review = &mut this.workbench.review;
                    review.show_list = !review.show_list;
                    cx.notify();
                })),
            )
            .child(
                wb_icon_button(theme, "review_refresh", "refresh", false, !review.busy)
                    .tooltip(crate::ui::pill::text_tooltip("Refresh (R)"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.workbench.review.busy {
                            this.reload_review(cx);
                        }
                    })),
            )
    }

    /// The optional list of files: tick them, or jump to one.
    fn render_review_file_list(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let review = &self.workbench.review;
        let count = review.entries.len();
        let all = review.all_included();
        let some = review.included_count() > 0;
        let header = div()
            .id("review_toggle_all")
            .debug_selector(|| "review_toggle_all".to_string())
            .h(px(LIST_ROW_HEIGHT + 4.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::MD))
            .px(theme.space(SpaceTokens::LG))
            .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
            .text_color(theme.mockup_text_dim)
            .cursor_pointer()
            .tooltip(crate::ui::pill::text_tooltip(
                "Tick or clear every file (A)",
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.workbench.review.toggle_all();
                cx.notify();
            }))
            .child(include_mark(theme, all, some && !all))
            .child(format!(
                "{} of {} in commit",
                review.included_count(),
                count
            ));

        let entries = review.entries.clone();
        let included = review.included.clone();
        let stats: Vec<Option<(usize, usize)>> = review
            .files
            .iter()
            .map(|slot| slot.diff.as_ref().map(|d| (d.additions, d.deletions)))
            .collect();
        let selected = review.selected;
        let row_theme = theme.clone();
        let rows = uniform_list(
            "review_file_rows",
            count,
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .filter(|index| *index < entries.len())
                    .map(|index| {
                        list_row(
                            &row_theme,
                            index,
                            &entries[index],
                            included[index],
                            index == selected,
                            stats[index],
                            cx,
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(review.list_scroll.clone())
        .size_full();

        div()
            .debug_selector(|| "review_file_list".to_string())
            .w(px(FILE_LIST_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.mockup_border)
            .child(header)
            .child(div().flex_1().min_h_0().child(rows))
    }

    /// Every file's diff, one after another, only visible rows built.
    fn render_review_page(&self, cx: &mut Context<Self>) -> Div {
        let page = list(
            self.workbench.review.page.clone(),
            cx.processor(|this, index: usize, _window, cx| {
                let theme = HermesTheme::get(cx).clone();
                this.render_review_row(&theme, index, cx)
            }),
        )
        .size_full();
        div()
            .debug_selector(|| "review_page".to_string())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(page)
    }

    fn render_review_row(
        &self,
        theme: &HermesTheme,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let review = &self.workbench.review;
        let Some(row) = review.rows.get(index).copied() else {
            return div().into_any_element();
        };
        match row {
            ViewRow::Header(file) => self.render_file_header(theme, file, cx).into_any_element(),
            ViewRow::Note(file) => {
                let slot = &review.files[file];
                let (text, color) = match (&slot.error, slot.diff.as_ref()) {
                    (Some(error), _) => (error.clone(), theme.rose_fg()),
                    (None, Some(diff)) if diff.binary => {
                        ("Binary file not shown".to_string(), theme.mockup_text_dim)
                    }
                    (None, Some(_)) => (
                        "No content changes (mode or rename only)".to_string(),
                        theme.mockup_text_dim,
                    ),
                    (None, None) => ("Loading diff…".to_string(), theme.mockup_text_dim),
                };
                div()
                    .px(theme.space(SpaceTokens::XL))
                    .py(theme.space(SpaceTokens::LG))
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(color)
                    .child(text)
                    .into_any_element()
            }
            ViewRow::Line(file, line) => {
                let Some(diff) = review.files[file].diff.as_ref() else {
                    return div().into_any_element();
                };
                let view = &diff.lines[line];
                let tokens = diff
                    .highlights
                    .as_ref()
                    .and_then(|all| all.get(line))
                    .filter(|tokens| !tokens.is_empty());
                code_row(
                    theme,
                    Columns::for_kind(review.entries[file].kind),
                    diff.gutter_digits(),
                    view.kind,
                    view.old,
                    view.new,
                    &view.text,
                    tokens,
                    view.emphasis.clone(),
                )
                .into_any_element()
            }
            ViewRow::Context(file, new, old) => {
                let Some(diff) = review.files[file].diff.as_ref() else {
                    return div().into_any_element();
                };
                let text = diff
                    .file_lines
                    .as_ref()
                    .and_then(|lines| lines.get(new - 1))
                    .cloned()
                    .unwrap_or_default();
                let tokens = diff
                    .file_highlights
                    .as_ref()
                    .and_then(|all| all.get(new - 1))
                    .filter(|tokens| !tokens.is_empty());
                code_row(
                    theme,
                    Columns::for_kind(review.entries[file].kind),
                    diff.gutter_digits(),
                    DiffLineType::Context,
                    Some(old),
                    Some(new),
                    &text,
                    tokens,
                    None,
                )
                .into_any_element()
            }
            ViewRow::Gap(file, gap_index) => self
                .render_gap_row(theme, file, gap_index, cx)
                .into_any_element(),
            ViewRow::End(file) => {
                let truncated = review.files[file]
                    .diff
                    .as_ref()
                    .is_some_and(|diff| diff.truncated)
                    && !review.collapsed.contains(&review.entries[file].path);
                div()
                    .pb(theme.space(SpaceTokens::LG))
                    .when(truncated, |end| {
                        end.child(
                            div()
                                .px(theme.space(SpaceTokens::XL))
                                .py(theme.space(SpaceTokens::SM))
                                .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child("Diff cut short: too large to show in full."),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    /// `⌄ <> name folder        +12 −3  ○  ↗`
    fn render_file_header(
        &self,
        theme: &HermesTheme,
        file: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let review = &self.workbench.review;
        let entry = &review.entries[file];
        let (name, folder) = split_path(&entry.path);
        let collapsed = review.collapsed.contains(&entry.path);
        let included = review.included[file];
        let conflicted = matches!(entry.kind, ChangeKind::Conflict);
        let selected = file == review.selected;
        let stats = review.files[file]
            .diff
            .as_ref()
            .map(|diff| (diff.additions, diff.deletions));
        let name_color = match entry.kind {
            ChangeKind::Added | ChangeKind::Untracked => theme.sage_fg(),
            ChangeKind::Deleted | ChangeKind::Conflict => theme.rose_fg(),
            ChangeKind::Modified | ChangeKind::Renamed => theme.mockup_text_bright,
        };
        let selector = format!("review_file_{}", entry.path);

        let include = div()
            .id(("review_include", file))
            .debug_selector(move || format!("review_include_{file}"))
            .flex_none()
            .p(theme.space(SpaceTokens::XS))
            .rounded_full()
            .when(!conflicted, |mark| {
                mark.cursor_pointer()
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .tooltip(crate::ui::pill::text_tooltip(if included {
                        "In the commit — click to leave out"
                    } else {
                        "Left out — click to include in the commit"
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.workbench.review.toggle_included(file);
                        cx.notify();
                    }))
            })
            .when(conflicted, |mark| {
                mark.opacity(0.4)
                    .tooltip(crate::ui::pill::text_tooltip("Resolve the conflict first"))
            })
            .child(include_mark(theme, included && !conflicted, false));

        div()
            .id(("review_file", file))
            .debug_selector(move || selector.clone())
            .h(px(FILE_HEADER_HEIGHT))
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::MD))
            .pl(theme.space(SpaceTokens::LG))
            .pr(theme.space(SpaceTokens::MD))
            .bg(theme.mockup_surface)
            .border_t_1()
            .border_b_1()
            .border_color(if selected {
                theme.mockup_border_strong
            } else {
                theme.mockup_border
            })
            .cursor_pointer()
            .hover(|row| row.bg(theme.mockup_row_hover))
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .on_click(cx.listener(move |this, _, _, cx| {
                let review = &mut this.workbench.review;
                review.selected = file;
                review.toggle_collapsed(file);
                cx.notify();
            }))
            .child(
                icon_svg(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    IconSizeTokens::SM,
                )
                .text_color(theme.mockup_text_muted),
            )
            .child(icon_svg("file", IconSizeTokens::SM).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(theme.space(SpaceTokens::MD))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .text_color(name_color)
                            .child(name.to_string()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child(folder.to_string()),
                    ),
            )
            .when_some(stats, |row, (adds, dels)| {
                row.child(diff_stats(theme, adds, dels))
            })
            .child(include)
            .child(
                wb_icon_button(theme, "review_open_file", "external", false, true)
                    .id(("review_open", file))
                    .tooltip(crate::ui::pill::text_tooltip("Open file"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_review_file(file, window, cx);
                    })),
            )
    }

    /// `⌃ 30 unmodified lines   fn enclosing() {`
    fn render_gap_row(
        &self,
        theme: &HermesTheme,
        file: usize,
        gap_index: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let review = &self.workbench.review;
        let gap = review.files[file]
            .diff
            .as_ref()
            .and_then(|diff| diff.gaps().into_iter().nth(gap_index).flatten());
        let Some(gap) = gap else {
            return div().id(("review_gap", file * 10_000 + gap_index));
        };
        let unfold = review.can_unfold(file, &gap);
        let label = if gap.count == 1 {
            "1 unmodified line".to_string()
        } else {
            format!("{} unmodified lines", gap.count)
        };
        div()
            .id(("review_gap", file * 10_000 + gap_index))
            .h(px(GAP_ROW_HEIGHT))
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::MD))
            .pl(theme.space(SpaceTokens::XL))
            .pr(theme.space(SpaceTokens::XL))
            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
            .text_color(theme.mockup_text_dim)
            .whitespace_nowrap()
            .overflow_hidden()
            .when(unfold, |row| {
                row.cursor_pointer()
                    .hover(|style| {
                        style
                            .bg(theme.mockup_row_hover)
                            .text_color(theme.mockup_text)
                    })
                    .tooltip(crate::ui::pill::text_tooltip("Show these lines"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.workbench.review.expand_gap(file, gap_index);
                        cx.notify();
                    }))
                    .child(icon_svg("chevron-up", IconSizeTokens::SM))
            })
            .child(div().flex_none().child(label))
            .when_some(gap.heading, |row, heading| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.font_code()[0].clone())
                        .text_color(theme.mockup_text_muted)
                        .child(heading),
                )
            })
    }

    fn render_review_commit_bar(
        &self,
        theme: &HermesTheme,
        editing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let review = &self.workbench.review;
        let ready = review.can_commit();
        let count = review.included_count();
        let label = match (review.busy, count) {
            (true, _) => "Committing…".to_string(),
            (false, 1) => "Commit 1 file".to_string(),
            (false, n) => format!("Commit {n} files"),
        };

        let message: AnyElement = if editing {
            field_text(
                theme,
                &self.workbench.field,
                &self.workbench.field_scroll,
                "Commit message",
            )
            .into_any_element()
        } else {
            let text = review
                .message
                .lines()
                .next()
                .unwrap_or_default()
                .to_string();
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if text.is_empty() {
                    theme.mockup_text_dim
                } else {
                    theme.mockup_text
                })
                .child(if text.is_empty() {
                    "Commit message".to_string()
                } else {
                    text
                })
                .into_any_element()
        };
        let field = div()
            .id("review_message")
            .debug_selector(|| "review_message".to_string())
            .flex_1()
            .min_w_0()
            .h(px(32.0))
            .flex()
            .items_center()
            .px(theme.space(SpaceTokens::LG))
            .rounded(px(RadiusTokens::CONTROL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(if editing {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                if this.workbench.input != WorkbenchInput::CommitMessage {
                    this.workbench.begin_edit(WorkbenchInput::CommitMessage);
                }
                this.workbench_focus_handle.focus(window);
                cx.notify();
            }))
            .child(message);

        let button = div()
            .id("review_commit")
            .debug_selector(|| "review_commit".to_string())
            .flex_none()
            .h(px(32.0))
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::SM))
            .px(theme.space(SpaceTokens::LG))
            .rounded(px(RadiusTokens::CONTROL))
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .child(icon_svg("check", IconSizeTokens::SM))
            .child(label)
            .when(ready, |button| {
                button
                    .bg(theme.accent_blue())
                    .text_color(theme.mockup_canvas)
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| this.commit_review(cx)))
            })
            .when(!ready, |button| {
                let reason = review.commit_blocker().unwrap_or("Not ready");
                button
                    .bg(theme.mockup_pill)
                    .text_color(theme.mockup_text_dim)
                    .tooltip(crate::ui::pill::text_tooltip(reason))
            });

        let status: Div = if let Some(error) = review.error.as_ref() {
            status_line(theme, "info", error.clone(), theme.rose_fg())
        } else if let Some(notice) = review.notice.as_ref() {
            status_line(theme, "check", notice.clone(), theme.sage_fg())
        } else {
            div()
                .flex()
                .items_center()
                .gap(theme.space(SpaceTokens::SM))
                .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                .text_color(theme.mockup_text_dim)
                .child(kbd(theme, "↑↓"))
                .child("files")
                .child(kbd(theme, "Space"))
                .child("include")
                .child(kbd(theme, "X"))
                .child("fold")
                .child(kbd(theme, "⏎"))
                .child(if editing { "commit" } else { "message" })
        };

        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(theme.space(SpaceTokens::SM))
            .px(theme.space(SpaceTokens::LG))
            .pt(theme.space(SpaceTokens::MD))
            .pb(theme.space(SpaceTokens::MD))
            .border_t_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_canvas)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space(SpaceTokens::MD))
                    .child(field)
                    .child(button),
            )
            .child(status)
    }
}

// ----------------------------------------------------------------------
// Pieces
// ----------------------------------------------------------------------

/// Which line numbers a file's rows show: a new or deleted file has only
/// one side worth numbering.
#[derive(Clone, Copy)]
enum Columns {
    Both,
    NewOnly,
    OldOnly,
}

impl Columns {
    fn for_kind(kind: ChangeKind) -> Self {
        match kind {
            ChangeKind::Added | ChangeKind::Untracked => Self::NewOnly,
            ChangeKind::Deleted => Self::OldOnly,
            _ => Self::Both,
        }
    }
}

/// One code line: a colored edge for changes, line numbers, then the code,
/// wrapped to the pane. Changed words in an edited line get a stronger tint.
#[allow(clippy::too_many_arguments)]
fn code_row(
    theme: &HermesTheme,
    columns: Columns,
    digits: usize,
    kind: DiffLineType,
    old: Option<usize>,
    new: Option<usize>,
    text: &str,
    tokens: Option<&LineTokens>,
    emphasis: Option<std::ops::Range<usize>>,
) -> Div {
    let (edge, tint, strong) = match kind {
        DiffLineType::Added => (
            Some(theme.sage_fg()),
            Some(theme.mockup_diff_add_bg),
            Hsla::from(theme.sage_fg()).opacity(0.3),
        ),
        DiffLineType::Deleted => (
            Some(theme.rose_fg()),
            Some(theme.mockup_diff_del_bg),
            Hsla::from(theme.rose_fg()).opacity(0.3),
        ),
        _ => (None, None, Hsla::transparent_black()),
    };
    let number_width = px(digits.max(2) as f32 * DIGIT_WIDTH + 20.0);
    let number = |value: Option<usize>| {
        div()
            .flex_none()
            .w(number_width)
            .pr(theme.space(SpaceTokens::MD))
            .text_right()
            .child(value.map(|n| n.to_string()).unwrap_or_default())
    };
    let palette = CodePalette::new(theme);
    let code: AnyElement = if text.is_empty() {
        " ".into_any_element()
    } else {
        let highlights = merge_highlights(text, tokens, emphasis.as_ref(), &palette, strong);
        StyledText::new(text.to_string())
            .with_highlights(highlights)
            .into_any_element()
    };
    div()
        .w_full()
        .flex()
        .font_family(theme.font_code()[0].clone())
        .text_size(theme.font(MockupTypeScale::DIFF_SIZE))
        .line_height(px(LINE_HEIGHT))
        .when_some(tint, |row, tint| row.bg(tint))
        .child(
            div()
                .flex_none()
                .w(px(3.0))
                .when_some(edge, |bar, color| bar.bg(color)),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .text_color(theme.mockup_text_dim)
                .when(!matches!(columns, Columns::NewOnly), |gutter| {
                    gutter.child(number(old))
                })
                .when(!matches!(columns, Columns::OldOnly), |gutter| {
                    gutter.child(number(new))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl(theme.space(SpaceTokens::LG))
                .pr(theme.space(SpaceTokens::XL))
                .whitespace_normal()
                .text_color(theme.mockup_text)
                .child(code),
        )
}

/// Syntax colors plus a background over the changed words, as the sorted,
/// non-overlapping spans `StyledText` wants.
fn merge_highlights(
    text: &str,
    tokens: Option<&LineTokens>,
    emphasis: Option<&std::ops::Range<usize>>,
    palette: &CodePalette,
    strong: Hsla,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let clamp = |range: &std::ops::Range<usize>| {
        let start = range.start.min(text.len());
        let end = range.end.min(text.len());
        let fix = |mut at: usize| {
            while at > 0 && !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        fix(start)..fix(end)
    };
    let tokens: Vec<(std::ops::Range<usize>, HighlightStyle)> = tokens
        .map(|tokens| {
            tokens
                .iter()
                .map(|(range, kind)| (clamp(range), palette.style(*kind)))
                .filter(|(range, _)| !range.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let Some(emphasis) = emphasis.map(clamp).filter(|range| !range.is_empty()) else {
        return tokens;
    };
    let mut cuts: Vec<usize> = vec![0, text.len(), emphasis.start, emphasis.end];
    for (range, _) in &tokens {
        cuts.push(range.start);
        cuts.push(range.end);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut spans = Vec::new();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let mut style = tokens
            .iter()
            .find(|(range, _)| range.start <= start && end <= range.end)
            .map(|(_, style)| *style)
            .unwrap_or_default();
        if emphasis.start <= start && end <= emphasis.end {
            style.background_color = Some(strong);
        }
        if style != HighlightStyle::default() {
            spans.push((start..end, style));
        }
    }
    spans
}

fn list_row(
    theme: &HermesTheme,
    index: usize,
    entry: &crate::git_review::FileChange,
    included: bool,
    selected: bool,
    stats: Option<(usize, usize)>,
    cx: &mut Context<ChatView>,
) -> Stateful<Div> {
    let (name, _) = split_path(&entry.path);
    let conflicted = matches!(entry.kind, ChangeKind::Conflict);
    let selector = format!("review_list_row_{}", entry.path);
    let mark = div()
        .id(("review_list_include", index))
        .flex_none()
        .when(!conflicted, |mark| {
            mark.cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.workbench.review.toggle_included(index);
                    cx.notify();
                }))
        })
        .when(conflicted, |mark| mark.opacity(0.4))
        .child(include_mark(theme, included && !conflicted, false));
    div()
        .id(("review_list_row", index))
        .debug_selector(move || selector.clone())
        .h(px(LIST_ROW_HEIGHT))
        .mx(theme.space(SpaceTokens::XS))
        .flex()
        .items_center()
        .gap(theme.space(SpaceTokens::MD))
        .px(theme.space(SpaceTokens::MD))
        .rounded(px(RadiusTokens::ROW))
        .when(selected, |row| row.bg(theme.mockup_row_hover))
        .hover(|row| row.bg(theme.mockup_row_hover))
        .cursor_pointer()
        .tooltip(crate::ui::pill::text_tooltip(entry.path.clone()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.workbench.review.select(index);
            cx.notify();
        }))
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if included || selected {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text_muted
                })
                .child(name.to_string()),
        )
        .when_some(stats, |row, (adds, dels)| {
            row.child(diff_stats(theme, adds, dels))
        })
}

/// A round mark: filled with a check when the file is in the commit.
fn include_mark(theme: &HermesTheme, checked: bool, mixed: bool) -> Div {
    let on = checked || mixed;
    div()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if on {
            theme.accent_blue()
        } else {
            theme.mockup_text_muted
        })
        .when(on, |mark| mark.bg(theme.accent_blue()))
        .when(checked, |mark| {
            mark.child(icon_svg("check", 10.0).text_color(theme.mockup_canvas))
        })
        .when(mixed && !checked, |mark| {
            mark.child(div().w(px(7.0)).h(px(1.5)).bg(theme.mockup_canvas))
        })
}

fn diff_stats(theme: &HermesTheme, adds: usize, dels: usize) -> Div {
    div()
        .flex_none()
        .flex()
        .gap(theme.space(SpaceTokens::XS))
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .when(adds > 0 || dels == 0, |row| {
            row.child(div().text_color(theme.sage_fg()).child(format!("+{adds}")))
        })
        .when(dels > 0, |row| {
            row.child(div().text_color(theme.rose_fg()).child(format!("−{dels}")))
        })
}

fn status_line(theme: &HermesTheme, icon: &'static str, text: String, color: Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.space(SpaceTokens::SM))
        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
        .text_color(color)
        .child(icon_svg(icon, IconSizeTokens::SM))
        .child(div().min_w_0().truncate().child(text))
}

fn review_note(theme: &HermesTheme, icon: &'static str, text: &str) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme.space(SpaceTokens::MD))
        .p(theme.space(SpaceTokens::SECTION))
        .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
        .text_color(theme.mockup_text_dim)
        .child(icon_svg(icon, IconSizeTokens::LG))
        .child(div().text_center().child(text.to_string()))
}

/// Hands a file to the system's default app.
fn open_with_system(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    result.map(|_| ())
}
