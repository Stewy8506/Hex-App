//! Workbench panel: Files / Terminal / Browser / Mobile surfaces rendered in
//! the right dock, plus their local backends (file scan/read, PTY, webview).

use super::*;
use crate::theme::{IconSizeTokens, RadiusTokens, SpaceTokens};
use crate::ui::icon_svg;
use crate::workbench::{WorkbenchInput, WorkbenchTab, MAX_VIEW_BYTES};

/// Rows of parsed terminal output rendered at once.
const TERMINAL_RENDER_LINES: usize = 400;
/// Width of the file tree inside the Files surface.
const FILES_TREE_WIDTH: f32 = 260.0;

impl ChatView {
    // ------------------------------------------------------------------
    // Open / close and backend lifecycle
    // ------------------------------------------------------------------

    pub(super) fn on_toggle_workbench(
        &mut self,
        _: &shortcuts::ToggleWorkbench,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_workbench(window, cx);
    }

    pub(super) fn toggle_workbench(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workbench.toggle();
        if self.workbench.open {
            if matches!(self.shell.active_modal, ActiveModal::Changes(_)) {
                self.shell.dismiss_modal();
            }
            self.ensure_workbench_surface(cx);
        } else {
            self.workbench.browser.visible.set(false);
            self.workbench.browser.host.borrow_mut().set_visible(false);
        }
        self.sync_workbench_motion(window, cx);
        cx.notify();
    }

    fn workbench_panel_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "workbench_panel")
    }

    fn workbench_surface_key(&self, cx: &Context<Self>, tab: WorkbenchTab) -> motion::SpringKey {
        motion::SpringKey::new(
            cx.entity().entity_id(),
            match tab {
                WorkbenchTab::Files => "workbench_surface_files",
                WorkbenchTab::Terminal => "workbench_surface_terminal",
                WorkbenchTab::Browser => "workbench_surface_browser",
                WorkbenchTab::Mobile => "workbench_surface_mobile",
            },
        )
    }

    /// Retargets the existing spring engine for the dock and the active surface.
    fn sync_workbench_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.workbench_panel_key(cx);
        if !motion::MotionSystem::has(&*cx, panel) {
            motion::MotionSystem::snap(window, cx, panel, 0.0, motion::SMOOTH);
        }
        motion::MotionSystem::set_target(
            window,
            cx,
            panel,
            f32::from(self.workbench.open),
            motion::SMOOTH,
        );
        for tab in WorkbenchTab::ALL {
            let key = self.workbench_surface_key(cx, tab);
            if !motion::MotionSystem::has(&*cx, key) {
                motion::MotionSystem::snap(window, cx, key, 0.0, motion::SNAPPY);
            }
            motion::MotionSystem::set_target(
                window,
                cx,
                key,
                f32::from(self.workbench.open && self.workbench.tab == tab),
                motion::SNAPPY,
            );
        }
    }

    fn ensure_workbench_surface(&mut self, cx: &mut Context<Self>) {
        match self.workbench.tab {
            WorkbenchTab::Files => self.ensure_workbench_files(cx),
            WorkbenchTab::Terminal => self.ensure_workbench_terminal(cx),
            WorkbenchTab::Browser | WorkbenchTab::Mobile => {}
        }
    }

    fn ensure_workbench_files(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let key = workspace.to_string_lossy().to_string();
        if self.workbench.files.loading_list
            || self.workbench.files.loaded_workspace.as_deref() == Some(key.as_str())
        {
            return;
        }
        self.workbench.files.loading_list = true;
        self.workbench.files.loaded_workspace = Some(key);
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || crate::workspace_files::scan(&workspace))
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(files) => view.workbench.files.set_files(files),
                    Err(error) => {
                        view.workbench.files.loading_list = false;
                        view.workbench.files.error = Some(format!("File scan aborted: {error}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_workbench_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.workbench.files.selected = Some(path.clone());
        if !self.workbench.files.recent_files.contains(&path) {
            self.workbench.files.recent_files.insert(0, path.clone());
            self.workbench.files.recent_files.truncate(6);
        }
        self.workbench.files.loading_file = true;
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || crate::workbench::read_workspace_file(&workspace, &path))
                .await;
            this.update(cx, |view, cx| {
                view.workbench.files.loading_file = false;
                match result {
                    Ok(Ok(open)) => {
                        view.workbench.files.open = Some(open);
                        view.workbench.files.error = None;
                    }
                    Ok(Err(error)) => view.workbench.files.error = Some(error),
                    Err(error) => {
                        view.workbench.files.error = Some(format!("File task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn ensure_workbench_terminal(&mut self, cx: &mut Context<Self>) {
        if self.workbench.terminal.session.is_some() || self.workbench.terminal.starting {
            return;
        }
        self.workbench.terminal.starting = true;
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || crate::terminal::TerminalSession::spawn(&shell, &workspace))
                .await;
            this.update(cx, |view, cx| {
                view.workbench.terminal.starting = false;
                match result {
                    Ok(Ok(spawned)) => {
                        let mut output = spawned.output;
                        view.workbench.terminal.session = Some(spawned.session);
                        cx.spawn(async move |this, cx| {
                            while output.recv().await.is_some() {
                                if this.update(cx, |_, cx| cx.notify()).is_err() {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    Ok(Err(error)) => view.workbench.terminal.error = Some(error),
                    Err(error) => {
                        view.workbench.terminal.error =
                            Some(format!("Terminal task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Routes keys while a workbench text field owns focus.
    pub(super) fn handle_workbench_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.platform || event.keystroke.modifiers.alt {
            return false;
        }
        match self.workbench.tab {
            WorkbenchTab::Terminal => {
                let Some(session) = self.workbench.terminal.session.as_mut() else {
                    return false;
                };
                let ctrl = event.keystroke.modifiers.control;
                let sequence: Option<String> = match key {
                    "enter" => {
                        let line = std::mem::take(&mut self.workbench.terminal.input);
                        Some(format!("{line}\n"))
                    }
                    "escape" => Some("\u{1b}".to_string()),
                    "backspace" => {
                        self.workbench.terminal.input.pop();
                        None
                    }
                    "c" if ctrl => {
                        self.workbench.terminal.input.clear();
                        Some("\u{3}".to_string())
                    }
                    _ => {
                        if let Some(text) = &event.keystroke.key_char {
                            self.workbench.terminal.input.push_str(text);
                        }
                        None
                    }
                };
                if let Some(sequence) = sequence {
                    if let Err(error) = session.write(&sequence) {
                        self.workbench.terminal.error = Some(error);
                    }
                }
                cx.notify();
                true
            }
            WorkbenchTab::Browser => match key {
                "enter" => {
                    let address = self.workbench.browser.address.clone();
                    if self.workbench.browser.host.borrow().available() {
                        self.workbench.browser.navigate(&address);
                    } else {
                        let url = crate::workbench::normalize_address(&address);
                        if !url.is_empty() {
                            cx.open_url(&url);
                        }
                    }
                    cx.notify();
                    true
                }
                "backspace" => {
                    self.workbench.browser.address.pop();
                    cx.notify();
                    true
                }
                _ => {
                    if let Some(text) = &event.keystroke.key_char {
                        self.workbench.browser.address.push_str(text);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                }
            },
            WorkbenchTab::Files | WorkbenchTab::Mobile => false,
        }
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    pub(super) fn render_workbench_panel(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let workspace_view = !self.show_home
            && !self.show_extensions
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_tasks
            && !self.show_tab_overview;
        if !workspace_view {
            self.workbench.browser.host.borrow_mut().set_visible(false);
            return None;
        }
        if self.workbench.open {
            self.ensure_workbench_surface(cx);
        }

        let panel_key = self.workbench_panel_key(cx);
        let panel_progress =
            motion::MotionSystem::value_or(cx, panel_key, f32::from(self.workbench.open))
                .clamp(0.0, 1.0);
        if !self.workbench.open && panel_progress <= 0.01 {
            self.workbench.browser.host.borrow_mut().set_visible(false);
            return None;
        }
        let viewport_width = f32::from(window.viewport_size().width);
        let target_width = self
            .workbench
            .effective_width(viewport_width, self.preferences.workbench_width);
        let width = target_width * panel_progress;
        let surface_key = self.workbench_surface_key(cx, self.workbench.tab);
        let surface_progress = motion::MotionSystem::value_or(cx, surface_key, 1.0).clamp(0.0, 1.0);
        let dragging = self.workbench.resizing();
        let divider = theme.mockup_accent_border;

        let mut tabs = div()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS));
        for tab in WorkbenchTab::ALL {
            let active = tab == self.workbench.tab;
            let enabled = tab.enabled();
            let selector = format!("workbench_tab_{}", tab.label().to_lowercase());
            let mut button = div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .flex()
                .items_center()
                .gap(theme.space(SpaceTokens::XS))
                .px(theme.space(SpaceTokens::SM))
                .py(theme.space(SpaceTokens::XS))
                .rounded(px(RadiusTokens::CONTROL))
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(if active {
                    theme.mockup_text_bright
                } else if enabled {
                    theme.mockup_text_muted
                } else {
                    theme.mockup_text_dim
                })
                .when(active, |button| button.bg(theme.mockup_pill))
                .child(icon_svg(tab.icon(), IconSizeTokens::SM))
                .child(tab.label());
            if enabled {
                button = button.cursor_pointer().hover(|style| {
                    style
                        .bg(theme.mockup_row_hover)
                        .text_color(theme.mockup_text)
                });
                button = button.on_click(cx.listener(move |this, _, window, cx| {
                    this.workbench.open_tab(tab);
                    this.workbench.input = match tab {
                        WorkbenchTab::Browser => WorkbenchInput::Address,
                        _ => WorkbenchInput::Terminal,
                    };
                    this.ensure_workbench_surface(cx);
                    this.sync_workbench_motion(window, cx);
                    cx.notify();
                }));
            } else {
                button = button.tooltip(crate::ui::pill::text_tooltip(
                    "Mobile emulator is not available yet",
                ));
            }
            tabs = tabs.child(button);
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::SM))
            .px(theme.space(SpaceTokens::MD))
            .py(theme.space(SpaceTokens::SM))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(tabs)
            .child(div().flex_1())
            .child(
                div()
                    .id("workbench_close")
                    .debug_selector(|| "workbench_close".to_string())
                    .cursor_pointer()
                    .p(theme.space(SpaceTokens::XS))
                    .rounded(px(RadiusTokens::CONTROL))
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .tooltip(crate::ui::pill::text_tooltip("Close workbench"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workbench.open = false;
                        this.workbench.browser.visible.set(false);
                        this.workbench.browser.host.borrow_mut().set_visible(false);
                        cx.notify();
                    }))
                    .child(icon_svg("x", IconSizeTokens::MD).text_color(theme.mockup_text_dim)),
            );

        let surface = match self.workbench.tab {
            WorkbenchTab::Files => self.render_files_surface(theme, cx),
            WorkbenchTab::Terminal => self.render_terminal_surface(theme, cx),
            WorkbenchTab::Browser => self.render_browser_surface(theme, cx),
            WorkbenchTab::Mobile => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child("Mobile emulator is not available yet."),
        };
        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .opacity(surface_progress)
            .child(surface);

        Some(
            div()
                .relative()
                .opacity(panel_progress)
                .w(px(width))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .border_l_1()
                .border_color(theme.mockup_border)
                .bg(theme.mockup_surface)
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    let viewport = f32::from(window.viewport_size().width);
                    if this
                        .workbench
                        .drag_resize(f32::from(event.position.x), viewport)
                    {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _window, cx| {
                        this.finish_workbench_resize(cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _window, cx| {
                        this.finish_workbench_resize(cx);
                    }),
                )
                .child(
                    div()
                        .id("workbench_resize_handle")
                        .debug_selector(|| "workbench_resize_handle".to_string())
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(theme.space(SpaceTokens::MD))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .flex()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                let viewport = f32::from(window.viewport_size().width);
                                if event.click_count >= 2 {
                                    this.workbench.reset_width();
                                    this.preferences.workbench_width = None;
                                    let _ = this.save_desktop_preferences();
                                } else {
                                    let width = this.workbench.effective_width(
                                        viewport,
                                        this.preferences.workbench_width,
                                    );
                                    this.workbench
                                        .begin_resize(f32::from(event.position.x), width);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .w(px(crate::theme::BorderTokens::EMPHASIS))
                                .h_full()
                                .when(dragging, |line| line.bg(divider))
                                .hover(move |line| line.bg(divider)),
                        ),
                )
                .child(header)
                .child(content),
        )
    }

    fn finish_workbench_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(width) = self.workbench.end_resize() {
            self.preferences.workbench_width = Some(width.round() as u32);
            let _ = self.save_desktop_preferences();
        }
        cx.notify();
    }

    fn render_files_surface(&mut self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let rows = self.workbench.files.rows();
        let mut tree = div()
            .id("workbench_file_list")
            .debug_selector(|| "workbench_file_list".to_string())
            .w(px(FILES_TREE_WIDTH))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.mockup_border)
            .p(theme.space(SpaceTokens::XS))
            .flex()
            .flex_col()
            .gap(theme.space(SpaceTokens::XS));

        if self.workbench.files.loading_list {
            tree = tree.child(
                div()
                    .p(theme.space(SpaceTokens::SM))
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("Scanning workspace…"),
            );
        }
        for row in rows {
            let path = row.path.clone();
            let is_dir = row.is_dir;
            let selector = format!("workbench_row_{}", row.path.replace(['/', ' '], "_"));
            let debug_selector = selector.clone();
            let selected = self.workbench.files.selected.as_deref() == Some(row.path.as_str());
            let mut entry = div()
                .id(SharedString::from(selector))
                .debug_selector(move || debug_selector.clone())
                .flex()
                .items_center()
                .gap(theme.space(SpaceTokens::XS))
                .pl(theme.space(SpaceTokens::XS + row.depth as f32 * SpaceTokens::MD))
                .pr(theme.space(SpaceTokens::XS))
                .py(theme.space(SpaceTokens::XS))
                .rounded(px(RadiusTokens::XS))
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(if selected {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text
                })
                .when(selected, |entry| entry.bg(theme.mockup_row_hover))
                .cursor_pointer()
                .hover(|style| style.bg(theme.mockup_row_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_dir {
                        this.workbench.files.toggle_directory(&path);
                        cx.notify();
                    } else {
                        this.open_workbench_file(path.clone(), cx);
                    }
                }))
                .child(
                    icon_svg(
                        if is_dir {
                            if row.expanded {
                                "folder-open"
                            } else {
                                "folder"
                            }
                        } else {
                            "file"
                        },
                        IconSizeTokens::SM,
                    )
                    .text_color(if is_dir {
                        theme.accent_blue()
                    } else {
                        theme.mockup_text_dim
                    }),
                )
                .child(div().min_w_0().truncate().child(row.name));
            entry = entry.when(is_dir, |entry| {
                entry.child(div().flex_1()).child(icon_svg(
                    if row.expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    IconSizeTokens::SM,
                ))
            });
            tree = tree.child(entry);
        }

        let viewer = if let Some(open) = &self.workbench.files.open {
            let mut body = div()
                .id("workbench_file_viewer")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_scroll()
                .p(theme.space(SpaceTokens::MD))
                .flex()
                .flex_col()
                .gap(theme.space(SpaceTokens::XS));
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space(SpaceTokens::SM))
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_muted)
                    .child(open.path.clone())
                    .when(open.truncated, |row| {
                        row.child(format!("(truncated at {} KB)", MAX_VIEW_BYTES / 1024))
                    }),
            );
            if open.binary {
                body = body.child(
                    div()
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child("Binary file — no text preview."),
                );
            } else {
                for (index, line) in open.lines.iter().enumerate() {
                    body = body.child(
                        div()
                            .flex()
                            .gap(theme.space(SpaceTokens::SM))
                            .font_family(theme.font_mono()[0].clone())
                            .text_size(theme.font(MockupTypeScale::DIFF_SIZE))
                            .line_height(px(MockupTypeScale::DIFF_LINE_HEIGHT))
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme.mockup_text_dim)
                                    .child(format!("{:>4}", index + 1)),
                            )
                            .child(div().text_color(theme.mockup_text).child(line.clone())),
                    );
                }
            }
            body
        } else {
            div()
                .id("workbench_file_empty")
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child(if self.workbench.files.loading_file {
                    "Opening file…"
                } else {
                    "Select a file to preview"
                })
        };

        let mut surface = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .child(tree)
            .child(viewer);
        if let Some(error) = &self.workbench.files.error {
            surface = surface.child(
                div()
                    .absolute()
                    .bottom(theme.space(SpaceTokens::MD))
                    .left(theme.space(SpaceTokens::MD))
                    .right(theme.space(SpaceTokens::MD))
                    .px(theme.space(SpaceTokens::SM))
                    .py(theme.space(SpaceTokens::XS))
                    .rounded(px(RadiusTokens::CONTROL))
                    .bg(theme.rose_bg)
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.rose_fg())
                    .child(error.clone()),
            );
        }
        surface.relative()
    }

    fn render_terminal_surface(&mut self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let mut output = div()
            .id("workbench_terminal_output")
            .debug_selector(|| "workbench_terminal_output".to_string())
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .p(theme.space(SpaceTokens::SM))
            .flex()
            .flex_col()
            .font_family(theme.font_mono()[0].clone())
            .text_size(theme.font(MockupTypeScale::DIFF_SIZE))
            .line_height(px(MockupTypeScale::DIFF_LINE_HEIGHT))
            .text_color(theme.mockup_text);

        if let Some(session) = &self.workbench.terminal.session {
            let screen = session.screen();
            let lines = screen
                .lock()
                .map(|screen| {
                    let all = screen.text_lines();
                    let start = all.len().saturating_sub(TERMINAL_RENDER_LINES);
                    all[start..].to_vec()
                })
                .unwrap_or_default();
            for line in lines {
                output = output.child(div().w_full().whitespace_nowrap().child(
                    if line.is_empty() {
                        " ".to_string()
                    } else {
                        line
                    },
                ));
            }
        } else if self.workbench.terminal.starting {
            output = output.child("Starting shell…");
        }

        let input_text = if self.workbench.terminal.input.is_empty() {
            "Type a command…".to_string()
        } else {
            format!("{}▌", self.workbench.terminal.input)
        };
        let input = div()
            .id("workbench_terminal_input")
            .debug_selector(|| "workbench_terminal_input".to_string())
            .track_focus(&self.workbench_focus_handle)
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::SM))
            .px(theme.space(SpaceTokens::SM))
            .py(theme.space(SpaceTokens::XS))
            .border_t_1()
            .border_color(theme.mockup_border)
            .font_family(theme.font_mono()[0].clone())
            .text_size(theme.font(MockupTypeScale::DIFF_SIZE))
            .text_color(if self.workbench.terminal.input.is_empty() {
                theme.mockup_text_dim
            } else {
                theme.mockup_text
            })
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                this.workbench.input = WorkbenchInput::Terminal;
                this.workbench_focus_handle.focus(window);
                cx.notify();
            }))
            .child(div().text_color(theme.sage_fg()).child("$"))
            .child(div().flex_1().min_w_0().truncate().child(input_text));

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(output)
            .child(input)
    }

    fn render_browser_surface(&mut self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let tab = self
            .workbench
            .browser
            .active_tab()
            .cloned()
            .unwrap_or_default();
        let can_back = tab.can_back();
        let can_forward = tab.can_forward();
        let has_url = !tab.url.trim().is_empty();

        let nav_button = |id: &'static str, icon: &'static str, enabled: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .p(theme.space(SpaceTokens::XS))
                .rounded(px(RadiusTokens::CONTROL))
                .text_color(if enabled {
                    theme.mockup_text
                } else {
                    theme.mockup_text_dim
                })
                .when(enabled, |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.mockup_row_hover))
                })
                .child(icon_svg(icon, IconSizeTokens::SM))
        };

        let back = nav_button("workbench_browser_back", "arrow-left", can_back).on_click(
            cx.listener(|this, _, _, cx| {
                this.workbench.browser.go_back();
                cx.notify();
            }),
        );
        let forward = nav_button("workbench_browser_forward", "arrow-right", can_forward).on_click(
            cx.listener(|this, _, _, cx| {
                this.workbench.browser.go_forward();
                cx.notify();
            }),
        );
        let reload = nav_button("workbench_browser_reload", "refresh", has_url).on_click(
            cx.listener(|this, _, _, cx| {
                this.workbench.browser.reload();
                cx.notify();
            }),
        );
        let new_tab = nav_button("workbench_browser_new_tab", "plus", true).on_click(cx.listener(
            |this, _, _, cx| {
                this.workbench.browser.new_tab();
                cx.notify();
            },
        ));
        let close_tab = nav_button("workbench_browser_close_tab", "x", true).on_click(cx.listener(
            |this, _, _, cx| {
                this.workbench.browser.close_active_tab();
                cx.notify();
            },
        ));

        let address = self.workbench.browser.address.clone();
        let address_row = div()
            .id("workbench_browser_address")
            .debug_selector(|| "workbench_browser_address".to_string())
            .track_focus(&self.workbench_focus_handle)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS))
            .px(theme.space(SpaceTokens::SM))
            .py(theme.space(SpaceTokens::XS))
            .rounded(px(RadiusTokens::CONTROL))
            .border_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_canvas)
            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
            .text_color(if address.is_empty() {
                theme.mockup_text_dim
            } else {
                theme.mockup_text
            })
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                this.workbench.input = WorkbenchInput::Address;
                this.workbench_focus_handle.focus(window);
                cx.notify();
            }))
            .child(icon_svg("browser", IconSizeTokens::SM).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(if address.is_empty() {
                        "Search or enter address".to_string()
                    } else {
                        format!("{address}▌")
                    }),
            );

        let toolbar = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS))
            .px(theme.space(SpaceTokens::SM))
            .py(theme.space(SpaceTokens::XS))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(back)
            .child(forward)
            .child(reload)
            .child(address_row)
            .child(new_tab)
            .child(close_tab);

        let host = std::rc::Rc::clone(&self.workbench.browser.host);
        let visible_flag = std::rc::Rc::clone(&self.workbench.browser.visible);
        let tab_url = tab.url.clone();
        let placeholder = div()
            .debug_selector(|| "workbench_browser_content".to_string())
            .flex_1()
            .min_h_0()
            .w_full()
            .on_children_prepainted(move |children, window, _cx| {
                let Some(bounds) = children.first().copied() else {
                    return;
                };
                let mut host = host.borrow_mut();
                if host.available() {
                    let _ = host.show(window);
                    host.set_bounds(bounds);
                    host.set_visible(!tab_url.trim().is_empty());
                }
                visible_flag.set(true);
            })
            .child(if has_url {
                div().size_full()
            } else {
                let recent = self.workbench.files.recent_files.clone();
                let mut landing = div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(theme.space(SpaceTokens::XS))
                    .p(theme.space(SpaceTokens::XXL))
                    .child(
                        div()
                            .w_full()
                            .max_w_full()
                            .flex()
                            .flex_col()
                            .gap(theme.space(SpaceTokens::XS))
                            .child(quick_action(
                                theme,
                                "workbench_action_terminal",
                                "Terminal",
                                "terminal",
                                cx.listener(|this, _, _, cx| {
                                    this.workbench.open_tab(WorkbenchTab::Terminal);
                                    this.ensure_workbench_surface(cx);
                                    cx.notify();
                                }),
                            ))
                            .child(quick_action(
                                theme,
                                "workbench_action_files",
                                "Open file",
                                "files",
                                cx.listener(|this, _, _, cx| {
                                    this.workbench.open_tab(WorkbenchTab::Files);
                                    this.ensure_workbench_surface(cx);
                                    cx.notify();
                                }),
                            ))
                            .when(!recent.is_empty(), |panel| {
                                panel.child(
                                    div()
                                        .pt(theme.space(SpaceTokens::SM))
                                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                        .text_color(theme.mockup_text_dim)
                                        .child("Recent"),
                                )
                            })
                            .children(recent.into_iter().enumerate().map(|(index, path)| {
                                let path_for_click = path.clone();
                                div()
                                    .id(SharedString::from(format!("workbench_recent_{index}")))
                                    .flex()
                                    .items_center()
                                    .gap(theme.space(SpaceTokens::SM))
                                    .px(theme.space(SpaceTokens::SM))
                                    .py(theme.space(SpaceTokens::XS))
                                    .rounded(px(RadiusTokens::CONTROL))
                                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                    .text_color(theme.mockup_text)
                                    .cursor_pointer()
                                    .hover(|style| style.bg(theme.mockup_row_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.workbench.open_tab(WorkbenchTab::Files);
                                        this.open_workbench_file(path_for_click.clone(), cx);
                                    }))
                                    .child(icon_svg("file", IconSizeTokens::SM))
                                    .child(div().min_w_0().truncate().child(path))
                            })),
                    );
                if !self.workbench.browser.host.borrow().available() {
                    landing = landing.child(
                        div()
                            .pt(theme.space(SpaceTokens::SM))
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child("Embedded browser unavailable on this platform; addresses open in the system browser."),
                    );
                }
                landing
            });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(placeholder)
    }
}

fn quick_action(
    theme: &HermesTheme,
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .w_full()
        .flex()
        .items_center()
        .gap(theme.space(SpaceTokens::SM))
        .px(theme.space(SpaceTokens::SM))
        .py(theme.space(SpaceTokens::XS))
        .rounded(px(RadiusTokens::CONTROL))
        .border_1()
        .border_color(theme.mockup_border)
        .bg(theme.mockup_canvas)
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .text_color(theme.mockup_text)
        .cursor_pointer()
        .hover(|style| style.bg(theme.mockup_row_hover))
        .on_click(listener)
        .child(icon_svg(icon, IconSizeTokens::SM).text_color(theme.mockup_text_dim))
        .child(label)
}
