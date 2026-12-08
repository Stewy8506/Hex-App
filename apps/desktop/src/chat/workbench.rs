//! Workbench panel: Files / Terminal / Browser / Mobile surfaces rendered in
//! the right dock, plus their local backends (file scan/read, PTY, webview).

use super::*;
use crate::theme::{IconSizeTokens, RadiusTokens, SpaceTokens};
use crate::ui::icon_svg;
use crate::workbench::{WorkbenchInput, WorkbenchTab, MAX_VIEW_BYTES};

/// Default width of the file tree inside the Files surface.
const FILES_TREE_WIDTH: f32 = 220.0;
/// Narrowest the tree may be dragged before the viewer takes over.
const FILES_TREE_MIN_WIDTH: f32 = 140.0;
/// Panel header holding the surface tabs.
const WORKBENCH_HEADER_HEIGHT: f32 = 44.0;
const WORKBENCH_TAB_HEIGHT: f32 = 28.0;
const WORKBENCH_TAB_MAX_WIDTH: f32 = 176.0;
const WORKBENCH_TAB_MIN_WIDTH: f32 = 64.0;
/// Per-surface toolbar (breadcrumbs, terminal status).
const WORKBENCH_SUBHEADER_HEIGHT: f32 = 36.0;
const WORKBENCH_FOOTER_HEIGHT: f32 = 26.0;
const WORKBENCH_BROWSER_CHROME_HEIGHT: f32 = 40.0;
const WORKBENCH_CODE_LINE_HEIGHT: f32 = 20.0;
/// Uniform file-tree row height.
const WORKBENCH_ROW_HEIGHT: f32 = 26.0;
/// Gitignored entries stay listed but recede.
const IGNORED_OPACITY: f32 = 0.6;
/// Content column on the browser new-tab page.
const NEW_TAB_MAX_WIDTH: f32 = 440.0;
/// How often a loading page is polled for title, URL and progress.
const BROWSER_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(150);
/// How often the Files surface re-reads expanded folders and the open file.
const FILES_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1500);
/// Poll rate once a page has settled; catches link clicks and in-page
/// (pushState) navigation.
const BROWSER_IDLE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);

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
            // The workbench owns the right side; give it the width by folding
            // the left navigation away.
            self.shell.set_sidebar_collapsed(true);
            self.ensure_workbench_surface(cx);
        } else {
            self.workbench.browser.visible.set(false);
            self.workbench.browser.host.borrow_mut().set_visible(false);
        }
        self.sync_workbench_motion(window, cx);
        cx.notify();
    }

    pub(super) fn workbench_panel_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "workbench_panel")
    }

    fn workbench_surface_key(&self, cx: &Context<Self>, tab: WorkbenchTab) -> motion::SpringKey {
        motion::SpringKey::new(
            cx.entity().entity_id(),
            match tab {
                WorkbenchTab::Files => "workbench_surface_files",
                WorkbenchTab::Terminal => "workbench_surface_terminal",
                WorkbenchTab::Browser => "workbench_surface_browser",
                WorkbenchTab::Review => "workbench_surface_review",
                WorkbenchTab::Mobile => "workbench_surface_mobile",
            },
        )
    }

    /// Retargets the existing spring engine for the dock and the active surface.
    pub(super) fn sync_workbench_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        match self.workbench.active_surface() {
            Some(WorkbenchTab::Files) => self.ensure_workbench_files(cx),
            Some(WorkbenchTab::Terminal) => self.ensure_workbench_terminal(cx),
            Some(WorkbenchTab::Browser) => self.watch_browser_load(cx),
            Some(WorkbenchTab::Review) => {
                // Read the tree the first time the surface shows; after that
                // only on open, refresh, or a commit.
                let review = &self.workbench.review;
                if !review.loaded && !review.loading {
                    self.reload_review(cx);
                }
            }
            Some(WorkbenchTab::Mobile) | None => {}
        }
    }

    /// Saves the workbench layout when it differs from what is on disk.
    fn persist_workbench(&mut self) {
        if !self.persist_preferences {
            return;
        }
        let workspace = self.workspace.to_string_lossy().to_string();
        let mut saved = self.preferences.workbench.clone();
        self.workbench.save_into(&mut saved, &workspace);
        if saved != self.preferences.workbench {
            self.preferences.workbench = saved;
            if let Err(error) = self.save_desktop_preferences() {
                log::warn!("failed to save the workbench layout: {error}");
            }
        }
    }

    fn ensure_workbench_files(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let key = workspace.to_string_lossy().to_string();
        if self.workbench.files.loaded_workspace.as_deref() != Some(key.as_str()) {
            self.workbench.files = crate::workbench::FilesPane::default();
            let folders = self
                .workbench
                .files
                .restore_layout(&self.preferences.workbench, &key);
            self.workbench.files.loaded_workspace = Some(key);
            for folder in folders {
                // A remembered folder that no longer lists is dropped quietly.
                self.list_workbench_dir(folder, true, cx);
            }
        }
        self.load_workbench_dir(String::new(), cx);
        // Ensure the selected file's parent dirs are expanded/loaded.
        if let Some(selected) = self.workbench.files.selected.clone() {
            self.expand_ancestors_for_path(&selected, cx);
        }
        self.watch_workbench_files(cx);
    }

    /// While Files is on screen, re-reads the expanded folders and the open
    /// file so edits made by the agent, a build or another editor show up.
    fn watch_workbench_files(&mut self, cx: &mut Context<Self>) {
        let files = &mut self.workbench.files;
        if files.watching {
            return;
        }
        files.watching = true;
        let workspace_key = files.loaded_workspace.clone();
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        self.refresh_workbench_git(cx);
        let mut tick: u32 = 0;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FILES_REFRESH_INTERVAL).await;
            tick = tick.wrapping_add(1);
            let request = this
                .update(cx, |view, _| {
                    let on_screen = view.workbench.open
                        && view.workbench.active_surface() == Some(WorkbenchTab::Files);
                    let files = &mut view.workbench.files;
                    if files.loaded_workspace != workspace_key {
                        return None;
                    }
                    if !on_screen {
                        files.watching = false;
                        return None;
                    }
                    let open = files
                        .open
                        .as_ref()
                        .map(|open| (open.path.clone(), open.stamp));
                    Some((files.dirs_to_refresh(), open))
                })
                .ok()
                .flatten();
            let Some((dirs, open)) = request else {
                break;
            };
            let workspace = workspace.clone();
            let scanned = rt
                .spawn_blocking(move || {
                    let listings: Vec<_> = dirs
                        .into_iter()
                        .map(|dir| {
                            let listing = crate::workspace_files::list_dir(&workspace, &dir);
                            (dir, listing)
                        })
                        .collect();
                    // Re-read the open file only when its stamp moved.
                    let reread = open.and_then(|(path, stamp)| {
                        let now = crate::workbench::file_stamp(&workspace, &path);
                        (now != stamp).then(|| match now {
                            Some(_) => crate::workbench::read_workspace_file(&workspace, &path),
                            None => Err(format!("{path} was deleted or moved.")),
                        })
                    });
                    // `git status` walks the whole repository: every other tick.
                    let git = tick
                        .is_multiple_of(2)
                        .then(|| crate::workbench::workspace_git_status(&workspace));
                    (listings, reread, git)
                })
                .await;
            let Ok((listings, reread, git)) = scanned else {
                continue;
            };
            let alive = this.update(cx, |view, cx| {
                let files = &mut view.workbench.files;
                let mut changed = files.apply_refresh(listings);
                if let Some(git) = git {
                    let (prefix, changes) = git.unwrap_or_default();
                    changed |= files.apply_git_status(&prefix, changes);
                }
                match reread {
                    Some(Ok(open)) => {
                        files.open = Some(open);
                        files.error = None;
                        changed = true;
                        view.highlight_workbench_file(cx);
                    }
                    Some(Err(error)) => {
                        if let Some(open) = files.open.as_mut() {
                            open.stamp = None;
                        }
                        files.error = Some(error);
                        changed = true;
                    }
                    None => {}
                }
                if changed {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
    }

    fn load_workbench_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        self.list_workbench_dir(dir, false, cx);
    }

    fn list_workbench_dir(&mut self, dir: String, quiet: bool, cx: &mut Context<Self>) {
        if self.workbench.files.dir_loaded(&dir) || self.workbench.files.is_dir_loading(&dir) {
            return;
        }
        self.workbench.files.mark_dir_loading(&dir);
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        let dir_for_task = dir.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || crate::workspace_files::list_dir(&workspace, &dir_for_task))
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(Ok(entries)) => view.workbench.files.set_dir_entries(dir, entries),
                    Ok(Err(_)) if quiet => {
                        view.workbench.files.loading_dirs.remove(&dir);
                        view.workbench.files.expanded.remove(&dir);
                    }
                    Ok(Err(error)) => {
                        view.workbench.files.loading_dirs.remove(&dir);
                        view.workbench.files.error = Some(error);
                    }
                    Err(error) => {
                        view.workbench.files.loading_dirs.remove(&dir);
                        view.workbench.files.error = Some(format!("File scan aborted: {error}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Re-lists a folder already shown (after a create, rename or trash).
    fn refresh_workbench_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        if !self.workbench.files.dir_loaded(&dir) {
            self.load_workbench_dir(dir, cx);
            return;
        }
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let listing = rt
                .spawn_blocking({
                    let dir = dir.clone();
                    move || crate::workspace_files::list_dir(&workspace, &dir)
                })
                .await;
            this.update(cx, |view, cx| {
                if let Ok(listing) = listing {
                    view.workbench.files.apply_refresh(vec![(dir, listing)]);
                    view.workbench.files.index = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.refresh_workbench_git(cx);
    }

    fn refresh_workbench_git(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let status = rt
                .spawn_blocking(move || crate::workbench::workspace_git_status(&workspace))
                .await;
            this.update(cx, |view, cx| {
                if let Ok(status) = status {
                    let (prefix, changes) = status.unwrap_or_default();
                    if view.workbench.files.apply_git_status(&prefix, changes) {
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Colors the open file in the background; the text is already shown.
    fn highlight_workbench_file(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.workbench.files.open.as_ref() else {
            return;
        };
        if open.binary || open.highlights.is_some() {
            return;
        }
        let path = open.path.clone();
        let stamp = open.stamp;
        let lines = open.lines.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let highlighted = rt
                .spawn_blocking({
                    let path = path.clone();
                    move || crate::syntax_highlight::highlight(&path, &lines)
                })
                .await;
            let Ok(Some(highlighted)) = highlighted else {
                return;
            };
            this.update(cx, |view, cx| {
                if let Some(open) = view.workbench.files.open.as_mut() {
                    if open.path == path && open.stamp == stamp {
                        open.highlights = Some(std::sync::Arc::new(highlighted));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn expand_ancestors_for_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut parent = std::path::Path::new(path).parent();
        let mut ancestors = Vec::new();
        while let Some(p) = parent {
            let text = p.to_string_lossy().to_string();
            if text.is_empty() {
                break;
            }
            ancestors.push(text);
            parent = p.parent();
        }
        for dir in ancestors.into_iter().rev() {
            if !self.workbench.files.expanded.contains(&dir) {
                self.workbench.files.expanded.insert(dir.clone());
            }
            self.load_workbench_dir(dir, cx);
        }
    }

    /// Opens a file path coming from a chat link in the Files surface.
    pub(super) fn open_workbench_path(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workbench.open_tab(WorkbenchTab::Files);
        self.shell.set_sidebar_collapsed(true);
        self.sync_workbench_motion(window, cx);
        self.ensure_workbench_files(cx);
        self.expand_ancestors_for_path(path, cx);
        self.workbench.files.reveal = Some(path.to_string());
        self.open_workbench_file(path.to_string(), cx);
        cx.notify();
    }

    pub(super) fn open_workbench_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.workbench.files.selected = Some(path.clone());
        if !self.workbench.files.recent_files.contains(&path) {
            self.workbench.files.recent_files.insert(0, path.clone());
            self.workbench.files.recent_files.truncate(6);
        }
        // Default markdown files to rendered preview when opening a new file.
        self.workbench.files.markdown_view_raw = false;
        if self.workbench.files.open.as_ref().map(|open| &open.path) != Some(&path) {
            self.workbench.files.target_line = None;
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
                        view.highlight_workbench_file(cx);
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
                                let alive = this.update(cx, |_view, cx| cx.notify());
                                if alive.is_err() {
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

    /// Routes keys while the workbench owns focus: launcher letters, the
    /// terminal prompt, the browser address bar and the Files filter.
    pub(super) fn handle_workbench_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let typed = event.keystroke.key_char.clone();
        let command = event.keystroke.modifiers.platform || event.keystroke.modifiers.alt;
        let terminal_keys = self.workbench.active_surface() == Some(WorkbenchTab::Terminal)
            && !self.workbench.editing_field();
        let tree_keys = self.workbench.active_surface() == Some(WorkbenchTab::Files)
            && !self.workbench.editing_field();
        if tree_keys {
            let modifiers = &event.keystroke.modifiers;
            let mut combo = String::new();
            for (on, name) in [
                (modifiers.platform, "cmd-"),
                (modifiers.control, "ctrl-"),
                (modifiers.alt, "alt-"),
                (modifiers.shift, "shift-"),
            ] {
                if on {
                    combo.push_str(name);
                }
            }
            combo.push_str(key);
            return self.handle_workbench_tree_key(&combo, typed.as_deref(), window, cx);
        }
        let browser_page = self.workbench.active_surface() == Some(WorkbenchTab::Browser)
            && !self.workbench.editing_field();
        if browser_page && event.keystroke.modifiers.platform {
            let zoom = match key {
                "=" | "+" => Some(Some(true)),
                "-" => Some(Some(false)),
                "0" => Some(None),
                _ => None,
            };
            if let Some(zoom) = zoom {
                self.workbench.browser.zoom(zoom);
                cx.notify();
                return true;
            }
        }
        if command && !self.workbench.editing_field() && !terminal_keys {
            return false;
        }
        match self.workbench.active_surface() {
            None => {
                let tab = match key {
                    "f" => WorkbenchTab::Files,
                    "t" => WorkbenchTab::Terminal,
                    "b" => WorkbenchTab::Browser,
                    "r" => {
                        self.open_review(window, cx);
                        return true;
                    }
                    _ => return false,
                };
                self.open_workbench_surface(tab, window, cx);
                true
            }
            Some(WorkbenchTab::Terminal) => {
                // ⌘ shortcuts stay with the app; everything else is the
                // program's, byte for byte.
                if event.keystroke.modifiers.platform {
                    return false;
                }
                let terminal = &mut self.workbench.terminal;
                let Some(session) = terminal.session.as_mut() else {
                    return false;
                };
                let modifiers = &event.keystroke.modifiers;
                let mods = crate::terminal::KeyMods {
                    shift: modifiers.shift,
                    ctrl: modifiers.control,
                    alt: modifiers.alt,
                };
                let app_cursor = session.modes().app_cursor;
                let Some(bytes) =
                    crate::terminal::encode_key(key, typed.as_deref(), mods, app_cursor)
                else {
                    return false;
                };
                session.clear_selection();
                if let Err(error) = session.write_bytes(&bytes) {
                    terminal.error = Some(error);
                }
                cx.notify();
                true
            }
            Some(WorkbenchTab::Review) if !self.workbench.editing_field() => {
                if event.keystroke.modifiers.platform
                    || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.alt
                {
                    return false;
                }
                self.handle_review_key(key, window, cx)
            }
            Some(WorkbenchTab::Browser | WorkbenchTab::Files | WorkbenchTab::Review) => {
                if !self.workbench.editing_field() {
                    return false;
                }
                let modifiers = &event.keystroke.modifiers;
                let mut combo = String::new();
                if modifiers.platform {
                    combo.push_str("cmd-");
                }
                if modifiers.alt {
                    combo.push_str("alt-");
                }
                if modifiers.shift {
                    combo.push_str("shift-");
                }
                combo.push_str(key);
                let typed = typed.filter(|_| !modifiers.platform && !modifiers.control);
                self.handle_workbench_field_key(&combo, typed.as_deref(), cx)
            }
            Some(WorkbenchTab::Mobile) => false,
        }
    }

    /// Routes a global edit shortcut (copy, paste, select all, undo,
    /// Escape) to the workbench field when it has focus.
    pub(super) fn workbench_field_action(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workbench_focus_handle.is_focused(window) {
            return false;
        }
        if self.workbench.active_surface() == Some(WorkbenchTab::Terminal)
            && !self.workbench.editing_field()
        {
            return self.workbench_terminal_action(key, cx);
        }
        if key == "cmd-f" {
            match self.workbench.active_surface() {
                Some(WorkbenchTab::Browser) => {
                    self.open_workbench_find(window, cx);
                    return true;
                }
                Some(WorkbenchTab::Files) => {
                    self.workbench.begin_edit(WorkbenchInput::Filter);
                    self.ensure_workbench_index(cx);
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }
        self.workbench.editing_field() && self.handle_workbench_field_key(key, None, cx)
    }

    /// App shortcuts that reach the focused terminal as actions: Escape
    /// belongs to the program, ⌘C/⌘V/⌘A work on the selection and clipboard.
    fn workbench_terminal_action(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let terminal = &mut self.workbench.terminal;
        if key == "escape" && terminal.confirm.take().is_some() {
            cx.notify();
            return true;
        }
        let Some(session) = terminal.session.as_mut() else {
            return false;
        };
        let result = match key {
            "escape" => {
                session.clear_selection();
                session.write_bytes(b"\x1b")
            }
            "cmd-c" | "cmd-x" => {
                if let Some(text) = session.selection_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                Ok(())
            }
            "cmd-v" => match cx.read_from_clipboard().and_then(|item| item.text()) {
                Some(text) => {
                    session.clear_selection();
                    session.paste(&text)
                }
                None => Ok(()),
            },
            "cmd-a" => {
                session.select_all();
                Ok(())
            }
            // Undo/redo mean nothing to a shell; keep them from the chat.
            _ => Ok(()),
        };
        if let Err(error) = result {
            terminal.error = Some(error);
        }
        cx.notify();
        true
    }

    /// Keys while the Files tree (not a text field) has focus: arrows move
    /// and fold, Enter opens, F2 renames, ⌘⌫ trashes, ⌃G goes to a line.
    fn handle_workbench_tree_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let files = &mut self.workbench.files;
        let selected = files.selected.clone();
        let selected_row = selected.as_ref().and_then(|selected| {
            files
                .visible_rows()
                .into_iter()
                .find(|row| &row.path == selected)
        });
        let moved = match key {
            "up" => files.move_selection(-1),
            "down" => files.move_selection(1),
            "home" | "cmd-up" => files.move_selection(isize::MIN / 2),
            "end" | "cmd-down" => files.move_selection(isize::MAX / 2),
            "pageup" => files.move_selection(-12),
            "pagedown" => files.move_selection(12),
            "left" => files.collapse_or_select_parent(),
            "right" => match &selected_row {
                Some(row) if row.is_dir && !row.expanded => {
                    let path = row.path.clone();
                    if files.toggle_directory(&path) {
                        self.load_workbench_dir(path, cx);
                    }
                    None
                }
                Some(row) if row.is_dir => files.move_selection(1),
                _ => None,
            },
            "enter" => {
                match selected_row {
                    Some(row) if row.is_dir => {
                        if files.toggle_directory(&row.path) {
                            self.load_workbench_dir(row.path, cx);
                        }
                    }
                    Some(row) => self.open_workbench_file(row.path, cx),
                    None => return false,
                }
                None
            }
            "f2" => {
                let Some(row) = selected_row else {
                    return false;
                };
                self.begin_workbench_tree_edit(
                    crate::workbench::TreeEdit::Rename(row.path),
                    window,
                    cx,
                );
                return true;
            }
            "cmd-backspace" | "cmd-delete" => {
                let Some(row) = selected_row else {
                    return false;
                };
                self.trash_workbench_entry(row.path, cx);
                return true;
            }
            "ctrl-g" => return self.begin_workbench_goto(window, cx),
            "/" | "cmd-f" => {
                self.workbench.begin_edit(WorkbenchInput::Filter);
                self.ensure_workbench_index(cx);
                cx.notify();
                return true;
            }
            _ => {
                // Launcher-style typing lands in the filter.
                let printable = typed.is_some_and(|text| {
                    !text.is_empty() && text.chars().all(|c| !c.is_control()) && !key.contains('-')
                });
                if !printable {
                    return false;
                }
                self.workbench.begin_edit(WorkbenchInput::Filter);
                self.workbench.field.set("", false);
                self.workbench.field.insert(typed.unwrap_or_default());
                self.workbench.commit_field();
                self.ensure_workbench_index(cx);
                cx.notify();
                return true;
            }
        };
        if let Some(index) = moved {
            self.workbench
                .files
                .tree_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
        cx.notify();
        true
    }

    /// Opens the browser's find bar with its text selected.
    fn open_workbench_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self
            .workbench
            .browser
            .active_tab()
            .is_some_and(|tab| !tab.url.is_empty());
        if !page {
            return;
        }
        self.workbench.begin_edit(WorkbenchInput::Find);
        self.workbench_focus_handle.focus(window);
        cx.notify();
    }

    /// Opens the viewer's "go to line" box for the open text file.
    fn begin_workbench_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text_file = self
            .workbench
            .files
            .open
            .as_ref()
            .is_some_and(|open| !open.binary && !open.lines.is_empty());
        if !text_file {
            return false;
        }
        self.workbench.begin_edit(WorkbenchInput::GoToLine);
        self.workbench_focus_handle.focus(window);
        cx.notify();
        true
    }

    /// Scrolls the viewer to a 1-based line typed as `N` or `N:column`.
    fn go_to_workbench_line(&mut self, text: &str, cx: &mut Context<Self>) {
        let number = text
            .trim()
            .split(':')
            .next()
            .and_then(|line| line.trim().parse::<usize>().ok());
        let files = &mut self.workbench.files;
        let Some(open) = files.open.as_ref() else {
            return;
        };
        let Some(number) = number.filter(|number| *number >= 1) else {
            self.show_toast_error("Type a line number.".to_string(), cx);
            return;
        };
        let index = number.min(open.lines.len()).saturating_sub(1);
        files.target_line = Some(index);
        // Rendered markdown has no lines to jump to.
        files.markdown_view_raw = true;
        if files.wrap {
            if let Some(wrapped) = files.wrapped.as_ref() {
                wrapped.state.scroll_to_reveal_item(index);
            }
        } else {
            files
                .code_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
        self.workbench.input = WorkbenchInput::Terminal;
        cx.notify();
    }

    /// Edits the address bar or the filter box. `key` names the key with
    /// its modifiers (`alt-shift-left`, `cmd-v`); `typed` is text to insert.
    fn handle_workbench_field_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::workbench::EditUnit::{Char, Line, Word};
        let input = self.workbench.input;
        let address = input == WorkbenchInput::Address;
        match (input, key) {
            (WorkbenchInput::TreeEdit, "enter") => {
                self.commit_workbench_tree_edit(cx);
                return true;
            }
            (WorkbenchInput::TreeEdit | WorkbenchInput::GoToLine, "escape") => {
                self.workbench.begin_edit(WorkbenchInput::Terminal);
                cx.notify();
                return true;
            }
            (WorkbenchInput::Find, "enter" | "shift-enter") => {
                self.workbench.browser.find_step(key == "shift-enter");
                cx.notify();
                return true;
            }
            (WorkbenchInput::Find, "escape") => {
                self.workbench.browser.close_find();
                self.workbench.begin_edit(WorkbenchInput::Terminal);
                cx.notify();
                return true;
            }
            (WorkbenchInput::CommitMessage, "enter" | "cmd-enter") => {
                self.commit_review(cx);
                return true;
            }
            (WorkbenchInput::CommitMessage, "escape") => {
                self.workbench.begin_edit(WorkbenchInput::Terminal);
                cx.notify();
                return true;
            }
            (WorkbenchInput::GoToLine, "enter") => {
                let text = self.workbench.field.text.clone();
                self.go_to_workbench_line(&text, cx);
                return true;
            }
            (WorkbenchInput::Filter, "up" | "down") => {
                if let Some(index) =
                    self.workbench
                        .files
                        .move_selection(if key == "up" { -1 } else { 1 })
                {
                    self.workbench
                        .files
                        .tree_scroll
                        .scroll_to_item(index, ScrollStrategy::Center);
                }
                cx.notify();
                return true;
            }
            _ => {}
        }
        let field = &mut self.workbench.field;
        match key {
            "enter" => {
                if address {
                    let text = field.text.clone();
                    self.navigate_workbench_browser(&text, cx);
                } else {
                    // The highlighted match, else the best one.
                    let rows = self.workbench.files.filtered_rows();
                    let selected = self.workbench.files.selected.clone();
                    let first = rows
                        .iter()
                        .find(|row| Some(&row.path) == selected.as_ref())
                        .or_else(|| rows.iter().find(|row| !row.is_dir))
                        .cloned();
                    if let Some(row) = first {
                        self.expand_ancestors_for_path(&row.path, cx);
                        self.workbench.files.reveal = Some(row.path.clone());
                        self.open_workbench_file(row.path, cx);
                    }
                }
                cx.notify();
                return true;
            }
            "escape" => {
                if address {
                    let browser = &mut self.workbench.browser;
                    browser.address = browser
                        .active_tab()
                        .map(|tab| tab.url.clone())
                        .unwrap_or_default();
                    self.workbench.begin_edit(WorkbenchInput::Terminal);
                } else if field.text.is_empty() {
                    self.workbench.begin_edit(WorkbenchInput::Terminal);
                } else {
                    field.set("", false);
                    self.workbench.commit_field();
                }
                cx.notify();
                return true;
            }
            "cmd-c" | "cmd-x" => {
                let selected = field.selected_text().to_string();
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    if key == "cmd-x" {
                        field.delete(Char, false);
                    }
                }
            }
            "cmd-v" => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    field.insert(&text);
                }
            }
            "cmd-a" => field.select_all(),
            "backspace" | "shift-backspace" => field.delete(Char, false),
            "alt-backspace" => field.delete(Word, false),
            "cmd-backspace" => field.delete(Line, false),
            "delete" => field.delete(Char, true),
            "alt-delete" => field.delete(Word, true),
            "left" | "right" => field.move_by(Char, key == "right", false),
            "shift-left" | "shift-right" => field.move_by(Char, key.ends_with("right"), true),
            "alt-left" | "alt-right" => field.move_by(Word, key.ends_with("right"), false),
            "alt-shift-left" | "alt-shift-right" => {
                field.move_by(Word, key.ends_with("right"), true)
            }
            "home" | "end" | "cmd-left" | "cmd-right" | "up" | "down" => {
                let forward = matches!(key, "end" | "cmd-right" | "down");
                field.move_by(Line, forward, false)
            }
            "shift-home" | "shift-end" | "cmd-shift-left" | "cmd-shift-right" => {
                field.move_by(Line, key.ends_with("end") || key.ends_with("right"), true)
            }
            // No history in these fields; keep the keys from reaching the chat.
            "cmd-z" | "cmd-shift-z" | "tab" | "shift-tab" => return true,
            _ => match typed {
                Some(text) if !text.is_empty() => field.insert(text),
                _ => return false,
            },
        }
        self.workbench.commit_field();
        if input == WorkbenchInput::Filter {
            self.ensure_workbench_index(cx);
        }
        cx.notify();
        true
    }

    // ------------------------------------------------------------------
    // Surfaces: open, select, close
    // ------------------------------------------------------------------

    /// The tab shortcuts (⌘1–3, ⌘T, ⌘⇧T, ⌘W) act on the workbench while it
    /// has focus; elsewhere they keep acting on chat tabs.
    pub(super) fn workbench_tab_shortcut(
        &mut self,
        shortcut: WorkbenchShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workbench.open || !self.workbench_focus_handle.is_focused(window) {
            return false;
        }
        match shortcut {
            WorkbenchShortcut::Surface(tab) => {
                if tab == WorkbenchTab::Browser && !self.workbench.browser.tabs.is_empty() {
                    let active = self.workbench.browser.active;
                    self.select_workbench_surface(tab, Some(active), window, cx);
                } else if self.workbench.active_surface() != Some(tab) {
                    self.open_workbench_surface(tab, window, cx);
                }
                self.workbench_focus_handle.focus(window);
            }
            WorkbenchShortcut::NewTab => {
                self.open_workbench_surface(WorkbenchTab::Browser, window, cx);
            }
            WorkbenchShortcut::ReopenTab => {
                let closed = self.workbench.browser.closed_tabs.len();
                if closed > 0 {
                    self.workbench.browser.restore_closed_tab(closed - 1);
                    self.workbench.open_tab(WorkbenchTab::Browser);
                    self.ensure_workbench_surface(cx);
                    self.sync_workbench_motion(window, cx);
                    cx.notify();
                }
            }
            WorkbenchShortcut::Close => match self.workbench.active_surface() {
                Some(WorkbenchTab::Browser) => {
                    let active = self.workbench.browser.active;
                    self.close_workbench_surface(WorkbenchTab::Browser, Some(active), window, cx);
                }
                Some(tab) => self.close_workbench_surface(tab, None, window, cx),
                // Nothing left to close: fold the panel away.
                None => self.toggle_workbench(window, cx),
            },
        }
        true
    }

    /// ⌘L: the browser's address bar, opening the browser if needed.
    pub(super) fn focus_workbench_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workbench.browser.tabs.is_empty() {
            self.open_workbench_surface(WorkbenchTab::Browser, window, cx);
        } else {
            let active = self.workbench.browser.active;
            self.select_workbench_surface(WorkbenchTab::Browser, Some(active), window, cx);
        }
        let url = self
            .workbench
            .browser
            .active_tab()
            .map(|tab| tab.url.clone())
            .unwrap_or_default();
        self.workbench.browser.address = url;
        self.workbench.begin_edit(WorkbenchInput::Address);
        self.workbench_focus_handle.focus(window);
        cx.notify();
    }

    /// Opens a surface from the "+" menu or the launcher. Browser always
    /// starts a fresh tab.
    pub(super) fn open_workbench_surface(
        &mut self,
        tab: WorkbenchTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !tab.enabled() {
            return;
        }
        if tab == WorkbenchTab::Browser {
            self.workbench.browser.new_tab();
        }
        self.workbench.open_tab(tab);
        self.ensure_workbench_surface(cx);
        if matches!(tab, WorkbenchTab::Terminal | WorkbenchTab::Browser) {
            self.workbench_focus_handle.focus(window);
        }
        self.sync_workbench_motion(window, cx);
        cx.notify();
    }

    fn select_workbench_surface(
        &mut self,
        tab: WorkbenchTab,
        browser_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = browser_index {
            if index != self.workbench.browser.active || self.workbench.tab != tab {
                self.workbench.browser.select_tab(index);
                self.watch_browser_load(cx);
            }
        }
        self.workbench.open_tab(tab);
        self.ensure_workbench_surface(cx);
        self.sync_workbench_motion(window, cx);
        cx.notify();
    }

    fn close_workbench_surface(
        &mut self,
        tab: WorkbenchTab,
        browser_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab == WorkbenchTab::Terminal && browser_index.is_none() {
            let running = self
                .workbench
                .terminal
                .session
                .as_ref()
                .and_then(|session| session.foreground_process());
            if let Some(process) = running {
                self.workbench.tab = WorkbenchTab::Terminal;
                self.workbench.terminal.confirm = Some(crate::workbench::TerminalConfirm {
                    action: crate::workbench::TerminalAction::Close,
                    process,
                });
                cx.notify();
                return;
            }
        }
        match browser_index {
            Some(index) => self.workbench.close_browser_tab(index),
            None => self.workbench.close_surface(tab),
        }
        self.workbench.menu_open = false;
        if self.workbench.active_surface().is_none() {
            // The launcher answers single letters, so it takes focus.
            self.workbench_focus_handle.focus(window);
        }
        self.ensure_workbench_surface(cx);
        self.sync_workbench_motion(window, cx);
        cx.notify();
    }

    /// Scans every visible workspace file once so the tree filter can find
    /// files in folders that were never expanded.
    fn ensure_workbench_index(&mut self, cx: &mut Context<Self>) {
        if self.workbench.files.index.is_some() || self.workbench.files.indexing {
            return;
        }
        self.workbench.files.indexing = true;
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || crate::workspace_files::scan_visible(&workspace))
                .await;
            this.update(cx, |view, cx| {
                view.workbench.files.indexing = false;
                if let Ok(paths) = result {
                    view.workbench.files.index = Some(paths);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Keeps the browser tab in step with the web view while the browser
    /// surface is on screen: title, URL after redirects and link clicks, and
    /// loading progress. Polls quickly while a page loads, slowly otherwise,
    /// and stops when the surface is hidden.
    pub(super) fn watch_browser_load(&mut self, cx: &mut Context<Self>) {
        let browser = &mut self.workbench.browser;
        if browser.syncing || browser.tabs.is_empty() || !browser.host.borrow().available() {
            return;
        }
        browser.syncing = true;
        cx.spawn(async move |this, cx| loop {
            let loading = this
                .update(cx, |view, cx| {
                    let on_screen = view.workbench.open
                        && view.workbench.active_surface() == Some(WorkbenchTab::Browser);
                    if !on_screen {
                        view.workbench.browser.syncing = false;
                        return None;
                    }
                    let editing = view.workbench.input == WorkbenchInput::Address;
                    if view.workbench.browser.sync_from_host(editing) {
                        cx.notify();
                    }
                    Some(
                        view.workbench
                            .browser
                            .active_tab()
                            .is_some_and(|tab| tab.loading),
                    )
                })
                .ok()
                .flatten();
            let Some(loading) = loading else {
                break;
            };
            let interval = if loading {
                BROWSER_POLL_INTERVAL
            } else {
                BROWSER_IDLE_POLL_INTERVAL
            };
            cx.background_executor().timer(interval).await;
        })
        .detach();
    }

    /// Whether an overlay the native web view would paint over is up: menus,
    /// modals (settings, palette, review…), context menus, the connection
    /// popup, or a toast while the page fills the window.
    fn browser_covered(&self) -> bool {
        self.workbench.menu_open
            || self.workbench.resizing()
            || self.shell.active_modal.is_open()
            || self.context_menu.is_some()
            || self.connection_popup_mounted
            || (self.toast_message.is_some() && self.workbench.covers_chat())
    }

    /// Toasts move left of a visible web page instead of hiding under it.
    pub(super) fn toast_right_inset(&self) -> f32 {
        if self.workbench.covers_chat() {
            0.0
        } else {
            self.workbench.browser.covered_right.get()
        }
    }

    fn navigate_workbench_browser(&mut self, address: &str, cx: &mut Context<Self>) {
        if self.workbench.browser.host.borrow().available() {
            self.workbench.browser.navigate(address);
            self.workbench.input = WorkbenchInput::Terminal;
            self.watch_browser_load(cx);
        } else {
            let url = crate::workbench::normalize_address(address);
            if !url.is_empty() {
                cx.open_url(&url);
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Panel chrome
    // ------------------------------------------------------------------

    pub(super) fn render_workbench_panel(
        &mut self,
        theme: &HermesTheme,
        shell_bg: gpui::Hsla,
        reserved_left: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.workbench.reserved_left = reserved_left;
        let workspace_view = !self.show_home
            && !self.show_extensions
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_tasks
            && !self.show_tab_overview;
        self.persist_workbench();
        if !workspace_view {
            self.workbench.hide_browser();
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
            self.workbench.hide_browser();
            return None;
        }
        let maximized = self.workbench.maximized && self.workbench.open;
        let viewport_width = f32::from(window.viewport_size().width);
        let target_width = self
            .workbench
            .effective_width(viewport_width, self.preferences.workbench_share);
        let width = target_width * panel_progress;
        let surface = self.workbench.active_surface();
        let surface_progress = match surface {
            Some(tab) => {
                let key = self.workbench_surface_key(cx, tab);
                motion::MotionSystem::value_or(cx, key, 1.0).clamp(0.0, 1.0)
            }
            None => 1.0,
        };
        if surface != Some(WorkbenchTab::Browser) {
            self.workbench.hide_browser();
        }
        let dragging = self.workbench.resizing();
        let divider = theme.mockup_accent_border;

        let header = self.render_workbench_header(theme, cx);
        let body = match surface {
            Some(WorkbenchTab::Files) => {
                let panel_width = if maximized {
                    viewport_width
                } else {
                    target_width
                };
                self.render_files_surface(theme, panel_width, window, cx)
                    .into_any_element()
            }
            Some(WorkbenchTab::Terminal) => self
                .render_terminal_surface(theme, window, cx)
                .into_any_element(),
            Some(WorkbenchTab::Browser) => self
                .render_browser_surface(theme, window, cx)
                .into_any_element(),
            Some(WorkbenchTab::Review) => {
                let panel_width = if maximized {
                    viewport_width
                } else {
                    target_width
                };
                self.render_review_surface(theme, panel_width, window, cx)
                    .into_any_element()
            }
            Some(WorkbenchTab::Mobile) | None => {
                self.render_workbench_launcher(theme, cx).into_any_element()
            }
        };
        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .opacity(surface_progress)
            .child(body);

        Some(
            div()
                .relative()
                .opacity(panel_progress)
                .when(maximized, |panel| panel.flex_1().min_w_0())
                .when(!maximized, |panel| panel.w(px(width)).flex_shrink_0())
                .h_full()
                .min_h_0()
                // The chat card contributes the shared gap on the left unless
                // the panel has the row to itself.
                .when(maximized, |panel| panel.pl(theme.space(SpaceTokens::MD)))
                // No top inset, like the chat card: the titlebar already
                // spaces both, so their top edges line up.
                .pr(theme.space(SpaceTokens::MD))
                .pb(theme.space(SpaceTokens::MD))
                .flex()
                .flex_col()
                .when(dragging, |panel| {
                    panel.child(self.workbench_drag_tracker(cx))
                })
                .when(!maximized, |panel| {
                    panel.child(
                        div()
                            .id("workbench_resize_handle")
                            .debug_selector(|| "workbench_resize_handle".to_string())
                            // Centered on the gap between the chat card and the
                            // panel, reaching a little into each for an easy grab.
                            .absolute()
                            .left(-theme.space(SpaceTokens::MD + SpaceTokens::XS))
                            .top_0()
                            .bottom_0()
                            .w(theme.space(SpaceTokens::MD + 2.0 * SpaceTokens::XS))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .flex()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                    let viewport = f32::from(window.viewport_size().width);
                                    if event.click_count >= 2 {
                                        this.workbench.reset_width();
                                        this.preferences.workbench_share = None;
                                        let _ = this.save_desktop_preferences();
                                    } else {
                                        let width = this.workbench.effective_width(
                                            viewport,
                                            this.preferences.workbench_share,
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
                })
                .child(
                    div()
                        .id("workbench_panel")
                        .debug_selector(|| "workbench_panel".to_string())
                        .w_full()
                        .h_full()
                        .min_h_0()
                        // Same frame as the chat card beside it.
                        .rounded(px(RadiusTokens::CARD))
                        .border_1()
                        .border_color(gpui::Hsla::from(theme.mockup_text).opacity(0.055))
                        .shadow(crate::theme::ElevationTokens::dock_shadow(theme))
                        .bg(theme.mockup_canvas)
                        .relative()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(content)
                        .children(super::tabs::rounded_corner_masks(
                            RadiusTokens::CARD,
                            shell_bg,
                        )),
                ),
        )
    }

    /// While a divider is dragged, follows the pointer anywhere in the window:
    /// over the chat, past the window edge, until the button comes up. The
    /// listeners live for one frame and are re-registered while dragging.
    fn workbench_drag_tracker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moving = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let x = f32::from(event.position.x);
                    let viewport = f32::from(window.viewport_size().width);
                    let _ = moving.update(cx, |this, cx| {
                        if !event.dragging() {
                            // The button came up outside the window.
                            this.finish_workbench_resize(cx);
                        } else if this.workbench.drag_resize(x, viewport)
                            || this.workbench.drag_tree(x)
                        {
                            cx.notify();
                        }
                    });
                });
                let releasing = view.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = releasing.update(cx, |this, cx| this.finish_workbench_resize(cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn finish_workbench_resize(&mut self, cx: &mut Context<Self>) {
        self.workbench.end_tree_resize();
        if let Some(share) = self.workbench.end_resize() {
            self.preferences.workbench_share = Some(share);
            let _ = self.save_desktop_preferences();
        }
        cx.notify();
    }

    /// One row: Files, the terminal, then each browser tab; "+" menu; expand
    /// and close on the right.
    fn render_workbench_header(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let active = self.workbench.active_surface();
        let mut strip = div()
            .id("workbench_tabs")
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS / 2.0))
            .min_w_0()
            .flex_shrink()
            .overflow_x_hidden();

        if self.workbench.files_open {
            strip = strip.child(self.render_surface_tab(
                theme,
                "files",
                WorkbenchTab::Files,
                None,
                TabGlyph::Icon("folder"),
                "Files".into(),
                active == Some(WorkbenchTab::Files),
                cx,
            ));
        }
        if self.workbench.terminal_open {
            strip = strip.child(self.render_surface_tab(
                theme,
                "terminal",
                WorkbenchTab::Terminal,
                None,
                TabGlyph::Icon("terminal"),
                shell_name().into(),
                active == Some(WorkbenchTab::Terminal),
                cx,
            ));
        }
        if self.workbench.review_open {
            let count = self.workbench.review.entries.len();
            let title = if count == 0 {
                "Changes".to_string()
            } else {
                format!("Changes · {count}")
            };
            strip = strip.child(self.render_surface_tab(
                theme,
                "review",
                WorkbenchTab::Review,
                None,
                TabGlyph::Icon("git-branch"),
                title.into(),
                active == Some(WorkbenchTab::Review),
                cx,
            ));
        }
        for (index, tab) in self.workbench.browser.tabs.iter().enumerate() {
            let (glyph, title) = if tab.url.is_empty() {
                (TabGlyph::Icon("browser"), "New tab".to_string())
            } else {
                let (host, _) = split_url(&tab.url);
                let title = if tab.title.is_empty() || tab.title == "New tab" {
                    host.clone()
                } else {
                    tab.title.clone()
                };
                (TabGlyph::Favicon(host), title)
            };
            let selected =
                active == Some(WorkbenchTab::Browser) && index == self.workbench.browser.active;
            strip = strip.child(self.render_surface_tab(
                theme,
                &format!("browser_{index}"),
                WorkbenchTab::Browser,
                Some(index),
                glyph,
                title.into(),
                selected,
                cx,
            ));
        }

        let menu_open = self.workbench.menu_open;
        let plus = div()
            .relative()
            .flex_none()
            .child(
                wb_icon_button(theme, "workbench_new_surface", "plus", menu_open, true)
                    .tooltip(crate::ui::pill::text_tooltip("Open a surface"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workbench.menu_open = !this.workbench.menu_open;
                        cx.notify();
                    })),
            )
            .when(menu_open, |plus| {
                plus.child(deferred(self.render_surface_menu(theme, cx)).with_priority(1))
            });

        let maximized = self.workbench.maximized;
        div()
            .w_full()
            .h(px(WORKBENCH_HEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS / 2.0))
            .px(theme.space(SpaceTokens::MD))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(strip)
            .child(plus)
            .child(div().flex_1())
            .child(
                wb_icon_button(
                    theme,
                    "workbench_maximize",
                    if maximized { "minimize" } else { "maximize" },
                    maximized,
                    true,
                )
                .tooltip(crate::ui::pill::text_tooltip(if maximized {
                    "Restore size"
                } else {
                    "Expand"
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.workbench.maximized = !this.workbench.maximized;
                    cx.notify();
                })),
            )
            .child(
                wb_icon_button(theme, "workbench_close", "x", false, true)
                    .tooltip(crate::ui::pill::text_tooltip("Close workbench"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.workbench.open = false;
                        this.workbench.menu_open = false;
                        this.workbench.maximized = false;
                        this.workbench.hide_browser();
                        this.sync_workbench_motion(window, cx);
                        cx.notify();
                    })),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_surface_tab(
        &self,
        theme: &HermesTheme,
        key: &str,
        tab: WorkbenchTab,
        browser_index: Option<usize>,
        glyph: TabGlyph,
        title: SharedString,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let group: SharedString = format!("workbench_tab_group_{key}").into();
        let selector = format!("workbench_tab_{key}");
        let close_selector = format!("workbench_tab_close_{key}");
        let glyph = match glyph {
            TabGlyph::Icon(name) => icon_svg(name, IconSizeTokens::MD).into_any_element(),
            TabGlyph::Favicon(host) => favicon_tile(theme, &host, 14.0).into_any_element(),
        };
        let close_label = format!("Close {title}");
        div()
            .id(SharedString::from(format!("{selector}_frame")))
            .group(group.clone())
            .h(px(WORKBENCH_TAB_HEIGHT))
            .max_w(px(WORKBENCH_TAB_MAX_WIDTH))
            .min_w(px(WORKBENCH_TAB_MIN_WIDTH))
            .flex_shrink()
            .flex()
            .items_center()
            .rounded(px(RadiusTokens::CONTROL))
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .text_color(if selected {
                theme.mockup_text_bright
            } else {
                theme.mockup_text_muted
            })
            .when(selected, |frame| frame.bg(theme.mockup_pill))
            .hover(|style| {
                style
                    .bg(theme.mockup_row_hover)
                    .text_color(theme.mockup_text)
            })
            .child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(theme.space(SpaceTokens::SM))
                    .pl(theme.space(SpaceTokens::MD))
                    .pr(theme.space(SpaceTokens::XS / 2.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.workbench.menu_open = false;
                        this.select_workbench_surface(tab, browser_index, window, cx);
                    }))
                    .child(glyph)
                    .child(div().min_w_0().truncate().child(title)),
            )
            .child(
                div()
                    .id(SharedString::from(close_selector.clone()))
                    .debug_selector(move || close_selector.clone())
                    .flex_none()
                    .size(px(20.0))
                    .mr(theme.space(SpaceTokens::XS))
                    .rounded(px(RadiusTokens::XS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(theme.mockup_text_muted)
                    .when(!selected, |close| {
                        close
                            .opacity(0.0)
                            .group_hover(group, |style| style.opacity(1.0))
                    })
                    .hover(|style| style.bg(theme.mockup_pill_hover))
                    .tooltip(crate::ui::pill::text_tooltip(close_label))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_workbench_surface(tab, browser_index, window, cx);
                    }))
                    .child(icon_svg("x", IconSizeTokens::SM)),
            )
    }

    fn render_surface_menu(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = |id: &'static str, tab: WorkbenchTab, label: &'static str, key: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h(px(32.0))
                .flex()
                .items_center()
                .gap(theme.space(SpaceTokens::LG))
                .px(theme.space(SpaceTokens::MD))
                .rounded(px(RadiusTokens::CONTROL))
                .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                .text_color(theme.mockup_text)
                .cursor_pointer()
                .hover(|style| style.bg(theme.mockup_row_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.workbench.menu_open = false;
                    this.open_workbench_surface(tab, window, cx);
                }))
                .child(icon_svg(tab.icon(), IconSizeTokens::MD).text_color(theme.mockup_text_muted))
                .child(div().flex_1().child(label))
                .child(
                    div()
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(key),
                )
        };
        div()
            .id("workbench_surface_menu")
            .debug_selector(|| "workbench_surface_menu".to_string())
            .absolute()
            .top(px(WORKBENCH_TAB_HEIGHT + 2.0))
            .left_0()
            .w(px(236.0))
            .p(theme.space(SpaceTokens::XS))
            .rounded(px(RadiusTokens::ROW))
            .bg(theme.mockup_surface_raised)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .flex()
            .flex_col()
            .gap(theme.space(SpaceTokens::XS / 4.0))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.workbench.menu_open = false;
                cx.notify();
            }))
            .child(row(
                "workbench_menu_files",
                WorkbenchTab::Files,
                "Files",
                "F",
            ))
            .child(row(
                "workbench_menu_terminal",
                WorkbenchTab::Terminal,
                "Terminal",
                "T",
            ))
            .child(row(
                "workbench_menu_browser",
                WorkbenchTab::Browser,
                "Browser",
                "B",
            ))
            .child(row(
                "workbench_menu_review",
                WorkbenchTab::Review,
                "Review changes",
                "R",
            ))
            .child(
                div()
                    .id("workbench_tab_mobile")
                    .debug_selector(|| "workbench_tab_mobile".to_string())
                    .mt(theme.space(SpaceTokens::XS))
                    .pt(theme.space(SpaceTokens::SM))
                    .px(theme.space(SpaceTokens::MD))
                    .pb(theme.space(SpaceTokens::XS))
                    .border_t_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .gap(theme.space(SpaceTokens::LG))
                    .text_color(theme.mockup_text_dim)
                    .child(icon_svg("device", IconSizeTokens::MD))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                                    .child("Mobile"),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                                    .child("No emulator installed"),
                            ),
                    ),
            )
    }

    /// Shown when every surface is closed; single letters open one.
    fn render_workbench_launcher(
        &self,
        theme: &HermesTheme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = |id: &'static str,
                   icon: &'static str,
                   label: &'static str,
                   key: SharedString,
                   action: LauncherAction| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h(px(34.0))
                .flex()
                .items_center()
                .gap(theme.space(SpaceTokens::LG))
                .px(theme.space(SpaceTokens::LG))
                .rounded(px(RadiusTokens::CHIP))
                .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                .text_color(theme.mockup_text)
                .cursor_pointer()
                .hover(|style| style.bg(theme.mockup_row_hover))
                .on_click(cx.listener(move |this, _, window, cx| match action {
                    LauncherAction::Open(tab) => this.open_workbench_surface(tab, window, cx),
                    LauncherAction::Review => this.open_review(window, cx),
                }))
                .child(icon_svg(icon, IconSizeTokens::LG).text_color(theme.mockup_text_muted))
                .child(div().flex_1().child(label))
                .child(kbd(theme, key))
        };
        div()
            .id("workbench_launcher")
            .debug_selector(|| "workbench_launcher".to_string())
            .track_focus(&self.workbench_focus_handle)
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p(theme.space(SpaceTokens::SECTION))
            .child(
                div()
                    .w_full()
                    .max_w(px(300.0))
                    .flex()
                    .flex_col()
                    .gap(theme.space(SpaceTokens::XS / 2.0))
                    .child(
                        div()
                            .pb(theme.space(SpaceTokens::XL))
                            .text_center()
                            .text_size(theme.font(MockupTypeScale::CHANGES_SIZE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.mockup_text_bright)
                            .child("Open a surface"),
                    )
                    .child(row(
                        "workbench_launch_files",
                        "folder",
                        "Files",
                        "F".into(),
                        LauncherAction::Open(WorkbenchTab::Files),
                    ))
                    .child(row(
                        "workbench_launch_terminal",
                        "terminal",
                        "Terminal",
                        "T".into(),
                        LauncherAction::Open(WorkbenchTab::Terminal),
                    ))
                    .child(row(
                        "workbench_launch_browser",
                        "browser",
                        "Browser",
                        "B".into(),
                        LauncherAction::Open(WorkbenchTab::Browser),
                    ))
                    .child(row(
                        "workbench_launch_review",
                        "git-branch",
                        "Review changes",
                        "R".into(),
                        LauncherAction::Review,
                    ))
                    .child(
                        div()
                            .min_h(px(34.0))
                            .flex()
                            .items_center()
                            .gap(theme.space(SpaceTokens::LG))
                            .px(theme.space(SpaceTokens::LG))
                            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child(icon_svg("device", IconSizeTokens::LG))
                            .child(div().flex_1().child("Mobile"))
                            .child(
                                div()
                                    .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                                    .child("No emulator installed"),
                            ),
                    )
                    .child(
                        div()
                            .pt(theme.space(SpaceTokens::XL))
                            .text_center()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child("Press a letter while this list is focused."),
                    ),
            )
    }

    // ------------------------------------------------------------------
    // Files
    // ------------------------------------------------------------------

    fn render_md_toggle(
        &self,
        label: &'static str,
        active: bool,
        theme: &HermesTheme,
        cx: &mut Context<Self>,
        raw: bool,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("workbench_md_toggle_{label}")))
            .debug_selector(move || format!("workbench_md_toggle_{label}"))
            .h(px(22.0))
            .px(theme.space(SpaceTokens::MD))
            .flex()
            .items_center()
            .rounded(px(RadiusTokens::SM))
            .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
            .text_color(if active {
                theme.mockup_text_bright
            } else {
                theme.mockup_text_muted
            })
            .when(active, |d| d.bg(theme.mockup_seg_active))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.workbench.files.markdown_view_raw = raw;
                cx.notify();
            }))
            .child(label)
    }

    fn render_files_surface(
        &mut self,
        theme: &HermesTheme,
        panel_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let files = &self.workbench.files;
        let tree_width = files.tree_width.unwrap_or(FILES_TREE_WIDTH).clamp(
            FILES_TREE_MIN_WIDTH,
            (panel_width * 0.5).max(FILES_TREE_MIN_WIDTH),
        );
        let filtering = !files.filter.trim().is_empty();
        let rows = if filtering {
            files.filtered_rows()
        } else {
            files.rows()
        };
        let filter_focused = self.workbench_focus_handle.is_focused(window)
            && self.workbench.input == WorkbenchInput::Filter;

        let mut tree = div()
            .w(px(tree_width))
            .h_full()
            .flex_none()
            .relative()
            .border_r_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_canvas)
            .flex()
            .flex_col();

        let filter_text = if filter_focused {
            field_text(
                theme,
                &self.workbench.field,
                &self.workbench.field_scroll,
                "Filter files",
            )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(if files.filter.is_empty() {
                    "Filter files".to_string()
                } else {
                    files.filter.clone()
                })
        };
        tree = tree.child(
            div()
                .flex()
                .items_center()
                .gap(theme.space(SpaceTokens::XS))
                .px(theme.space(SpaceTokens::MD))
                .pt(theme.space(SpaceTokens::MD))
                .pb(theme.space(SpaceTokens::XS))
                .child(
                    div()
                        .id("workbench_file_filter")
                        .debug_selector(|| "workbench_file_filter".to_string())
                        .track_focus(&self.workbench_focus_handle)
                        .flex_1()
                        .min_w_0()
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .gap(theme.space(SpaceTokens::SM))
                        .px(theme.space(SpaceTokens::MD))
                        .rounded(px(RadiusTokens::CONTROL))
                        .bg(theme.mockup_surface)
                        .border_1()
                        .border_color(if filter_focused {
                            theme.mockup_accent_border
                        } else {
                            theme.mockup_border
                        })
                        .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                        .text_color(if files.filter.is_empty() {
                            theme.mockup_text_dim
                        } else {
                            theme.mockup_text
                        })
                        .cursor_text()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.workbench.input != WorkbenchInput::Filter {
                                this.workbench.begin_edit(WorkbenchInput::Filter);
                            }
                            this.workbench_focus_handle.focus(window);
                            this.ensure_workbench_index(cx);
                            cx.notify();
                        }))
                        .child(
                            icon_svg("search", IconSizeTokens::SM)
                                .text_color(theme.mockup_text_dim),
                        )
                        .child(filter_text),
                )
                .child(
                    wb_icon_button(theme, "workbench_tree_hide", "sidebar", false, true)
                        .tooltip(crate::ui::pill::text_tooltip("Hide file tree"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.workbench.files.tree_hidden = true;
                            cx.notify();
                        })),
                ),
        );

        let label = if filtering {
            match rows.len() {
                1 => "1 match".to_string(),
                count => format!("{count} matches"),
            }
        } else {
            self.workspace
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "Workspace".to_string())
        };
        tree = tree.child(
            div()
                .px(theme.space(SpaceTokens::XL))
                .pt(theme.space(SpaceTokens::SM))
                .pb(theme.space(SpaceTokens::XS))
                .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                .text_color(theme.mockup_text_dim)
                .truncate()
                .child(label),
        );

        if !filtering && files.is_dir_loading("") && !files.dir_loaded("") {
            tree = tree.child(hint_line(theme, "Scanning workspace…"));
        }
        if filtering && rows.is_empty() {
            tree = tree.child(hint_line(
                theme,
                if files.indexing {
                    "Searching…"
                } else {
                    "No files match."
                },
            ));
        }
        // Scroll a path opened from chat into view once its row exists.
        if let Some(reveal) = files.reveal.clone() {
            if let Some(index) = rows.iter().position(|row| row.path == reveal) {
                files
                    .tree_scroll
                    .scroll_to_item(index, ScrollStrategy::Center);
                self.workbench.files.reveal = None;
            }
        }
        // Only the rows on screen are built, so huge folders stay smooth.
        let rows = std::rc::Rc::new(rows);
        let row_theme = theme.clone();
        let list = uniform_list(
            "workbench_file_list",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                rows[range]
                    .iter()
                    .map(|row| this.render_tree_row(&row_theme, row.clone(), cx))
                    .collect::<Vec<_>>()
            }),
        )
        .debug_selector(|| "workbench_file_list".to_string())
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.open_workbench_file_menu(None, true, event.position, cx);
            }),
        )
        .track_scroll(self.workbench.files.tree_scroll.clone())
        .flex_1()
        .min_h_0()
        .px(theme.space(SpaceTokens::SM))
        .pb(theme.space(SpaceTokens::MD));
        tree = tree.child(list).child(
            div()
                .id("workbench_tree_resize")
                .absolute()
                .top_0()
                .bottom_0()
                .right(px(-4.0))
                .w(theme.space(SpaceTokens::MD))
                .cursor(CursorStyle::ResizeLeftRight)
                .flex()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        if event.click_count >= 2 {
                            this.workbench.files.tree_width = None;
                        } else {
                            this.workbench
                                .begin_tree_resize(f32::from(event.position.x), tree_width);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(crate::theme::BorderTokens::EMPHASIS))
                        .h_full()
                        .hover(|line| line.bg(theme.mockup_accent_border)),
                ),
        );

        let viewer = self.render_file_viewer(theme, cx);
        let tree_hidden = self.workbench.files.tree_hidden;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .when(!tree_hidden, |surface| surface.child(tree))
            .child(viewer)
    }

    fn render_tree_row(
        &self,
        theme: &HermesTheme,
        row: crate::workbench::FileTreeRow,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let path = row.path.clone();
        let is_dir = row.is_dir;
        let selector = format!("workbench_row_{}", row.path.replace(['/', '.', ' '], "_"));
        let debug_selector = selector.clone();
        let selected = self.workbench.files.selected.as_deref() == Some(row.path.as_str());
        let chevron = is_dir.then(|| {
            icon_svg(
                if row.loading {
                    "more"
                } else if row.expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                IconSizeTokens::SM,
            )
            .text_color(theme.mockup_text_dim)
        });
        let icon = if is_dir {
            icon_svg(
                if row.expanded {
                    "folder-open"
                } else {
                    "folder"
                },
                IconSizeTokens::MD,
            )
            .text_color(theme.mockup_text_muted)
        } else {
            icon_svg("file", IconSizeTokens::MD).text_color(file_tint(theme, &row.name))
        };
        let mark = self.workbench.files.git_marks.get(&row.path).copied();
        let mark_color = mark.map(|kind| git_mark_color(theme, kind));
        let name_cell = if row.editing {
            div()
                .id("workbench_tree_edit")
                .debug_selector(|| "workbench_tree_edit".to_string())
                .flex_1()
                .min_w_0()
                .h(px(WORKBENCH_ROW_HEIGHT - 4.0))
                .flex()
                .items_center()
                .px(theme.space(SpaceTokens::XS))
                .rounded(px(RadiusTokens::CONTROL))
                .bg(theme.mockup_surface)
                .border_1()
                .border_color(theme.mockup_accent_border)
                .text_color(theme.mockup_text_bright)
                .child(field_text(
                    theme,
                    &self.workbench.field,
                    &self.workbench.field_scroll,
                    if is_dir { "Folder name" } else { "File name" },
                ))
        } else {
            div()
                .id(SharedString::from(format!("{selector}_name")))
                .min_w_0()
                .truncate()
                .when_some(mark_color, |name, color| name.text_color(color))
                .child(row.name.clone())
        };
        let menu_path = row.path.clone();
        let editing = row.editing;
        div()
            .id(SharedString::from(selector))
            .debug_selector(move || debug_selector.clone())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::SM))
            .h(px(WORKBENCH_ROW_HEIGHT))
            .pl(theme.space(SpaceTokens::SM + row.depth as f32 * SpaceTokens::XXL))
            .pr(theme.space(SpaceTokens::MD))
            .rounded(px(RadiusTokens::CONTROL))
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .text_color(if selected {
                theme.mockup_text_bright
            } else {
                theme.mockup_text
            })
            .when(row.ignored, |entry| entry.opacity(IGNORED_OPACITY))
            .when(selected, |entry| entry.bg(theme.mockup_pill))
            .cursor_pointer()
            .hover(|style| style.bg(theme.mockup_row_hover))
            .when(row.ignored, |entry| {
                entry.tooltip(crate::ui::pill::text_tooltip("Ignored by git"))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if editing {
                        return;
                    }
                    this.workbench.files.selected = Some(menu_path.clone());
                    this.workbench.begin_edit(WorkbenchInput::Terminal);
                    this.workbench_focus_handle.focus(window);
                    this.open_workbench_file_menu(
                        Some(menu_path.clone()),
                        is_dir,
                        event.position,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if editing {
                    return;
                }
                // The tree takes the keys: arrows, Enter, F2, ⌘⌫.
                this.workbench.begin_edit(WorkbenchInput::Terminal);
                this.workbench_focus_handle.focus(window);
                this.workbench.files.selected = Some(path.clone());
                if is_dir {
                    if this.workbench.files.toggle_directory(&path) {
                        this.load_workbench_dir(path.clone(), cx);
                    }
                    cx.notify();
                } else {
                    this.open_workbench_file(path.clone(), cx);
                }
            }))
            .child(
                div()
                    .w(px(IconSizeTokens::SM))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .children(chevron),
            )
            .child(icon.flex_none())
            .child(name_cell)
            .when_some(mark.zip(mark_color), |entry, (kind, color)| {
                entry.child(
                    div()
                        .ml_auto()
                        .pl(theme.space(SpaceTokens::SM))
                        .flex_none()
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .text_color(color)
                        .child(if is_dir { "•" } else { kind.badge() }),
                )
            })
            .when_some(row.parent.filter(|_| mark.is_none()), |entry, parent| {
                entry.child(
                    div()
                        .ml_auto()
                        .pl(theme.space(SpaceTokens::SM))
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(parent),
                )
            })
    }

    fn render_file_viewer(&mut self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        // Raw text is built first: its virtualized list needs `&mut self`.
        let raw_view = self.workbench.files.open.as_ref().is_some_and(|open| {
            let name = open.path.rsplit('/').next().unwrap_or(&open.path);
            let previewable = matches!(
                extension_of(name).as_str(),
                "md" | "markdown" | "mdx" | "svg"
            );
            !open.binary && (!previewable || self.workbench.files.markdown_view_raw)
        });
        let wrap_lines = self.workbench.files.wrap;
        let code_lines = raw_view.then(|| self.render_code_lines(theme, wrap_lines, cx));
        let files = &self.workbench.files;
        let tree_hidden = files.tree_hidden;
        let open = files.open.as_ref();

        let mut header = div()
            .w_full()
            .h(px(WORKBENCH_SUBHEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS))
            .pl(theme.space(SpaceTokens::LG))
            .pr(theme.space(SpaceTokens::MD))
            .border_b_1()
            .border_color(theme.mockup_border)
            .when(tree_hidden, |header| {
                header.child(
                    wb_icon_button(theme, "workbench_tree_show", "sidebar", false, true)
                        .tooltip(crate::ui::pill::text_tooltip("Show file tree"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.workbench.files.tree_hidden = false;
                            cx.notify();
                        })),
                )
            });

        let Some(open) = open else {
            return div()
                .debug_selector(|| "workbench_file_empty".to_string())
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(header.child(div().flex_1()))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(theme.space(SpaceTokens::SM))
                        .child(
                            icon_svg("file", IconSizeTokens::LG).text_color(theme.mockup_text_dim),
                        )
                        .child(hint_line(
                            theme,
                            if files.loading_file {
                                "Opening file…"
                            } else {
                                "Select a file to preview"
                            },
                        )),
                )
                .when_some(files.error.clone(), |viewer, error| {
                    viewer.child(error_strip(theme, error))
                });
        };

        let name = open
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&open.path)
            .to_string();
        let is_markdown = matches!(extension_of(&name).as_str(), "md" | "markdown" | "mdx");
        let is_image = is_image_name(&name);
        let is_svg = extension_of(&name) == "svg";
        let can_preview = (is_markdown || is_svg) && !open.binary;
        let show_raw = !can_preview || files.markdown_view_raw;
        let wrap = files.wrap;

        // Breadcrumbs: folders muted, the file bright.
        let parts: Vec<&str> = open.path.split('/').collect();
        let last = parts.len().saturating_sub(1);
        let mut crumbs = div()
            .id("workbench_breadcrumbs")
            .debug_selector(|| "workbench_breadcrumbs".to_string())
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS / 2.0))
            .overflow_x_hidden()
            .whitespace_nowrap()
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE));
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                crumbs = crumbs.child(
                    icon_svg("chevron-right", IconSizeTokens::SM)
                        .flex_none()
                        .text_color(theme.mockup_text_dim),
                );
            }
            crumbs = crumbs.child(
                div()
                    .px(theme.space(SpaceTokens::XS / 2.0))
                    .when(index == last, |crumb| crumb.flex_none())
                    .when(index != last, |crumb| crumb.min_w_0().truncate())
                    .text_color(if index == last {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_muted
                    })
                    .child(part.to_string()),
            );
        }
        header = header.child(crumbs);
        if can_preview {
            let raw_active = files.markdown_view_raw;
            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .p(theme.space(SpaceTokens::XS / 2.0))
                    .mr(theme.space(SpaceTokens::XS))
                    .rounded(px(RadiusTokens::CONTROL))
                    .bg(theme.mockup_track)
                    .child(self.render_md_toggle("Preview", !raw_active, theme, cx, false))
                    .child(self.render_md_toggle("Raw", raw_active, theme, cx, true)),
            );
        }
        if show_raw && !open.binary {
            header = header.child(
                wb_icon_button(theme, "workbench_wrap", "wrap", wrap, true)
                    .tooltip(crate::ui::pill::text_tooltip(if wrap {
                        "Don't wrap lines"
                    } else {
                        "Wrap lines"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workbench.files.wrap = !this.workbench.files.wrap;
                        cx.notify();
                    })),
            );
        }
        let copy_path = open.path.clone();
        let open_path = self.workspace.join(&open.path);
        header = header
            .child(
                wb_icon_button(theme, "workbench_copy_path", "copy", false, true)
                    .tooltip(crate::ui::pill::text_tooltip("Copy path"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                        this.show_toast_info("Path copied", cx);
                    })),
            )
            .child(
                wb_icon_button(theme, "workbench_open_external", "external", false, true)
                    .tooltip(crate::ui::pill::text_tooltip("Open with default app"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = crate::platform::open_path(&open_path) {
                            this.show_toast_error(format!("Could not open file: {error}"), cx);
                        }
                    })),
            );

        let mut body = div()
            .id("workbench_file_viewer")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_scroll()
            .flex()
            .flex_col();
        let image_preview = (open.binary && is_image) || (is_svg && !show_raw);
        if image_preview {
            body = body.child(
                div()
                    .id("workbench_image_preview")
                    .debug_selector(|| "workbench_image_preview".to_string())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(theme.space(SpaceTokens::XXL))
                    .bg(theme.mockup_canvas)
                    .child(
                        img(self.workspace.join(&open.path))
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::ScaleDown),
                    ),
            );
        } else if open.binary {
            body = body.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(theme.space(SpaceTokens::SECTION))
                    .child(hint_line(theme, "Binary file: no text preview.")),
            );
        } else if !show_raw {
            body = body.child(self.render_markdown_preview(theme, open, cx));
        }

        let lang = language_label(&name);
        let line_count = match (files.target_line, open.lines.len()) {
            (Some(target), count) => format!("Ln {} of {count}", target + 1),
            (None, 1) => "1 line".to_string(),
            (None, count) => format!("{count} lines"),
        };
        let goto_open = self.workbench.input == WorkbenchInput::GoToLine;
        let goto = if goto_open {
            div()
                .id("workbench_goto")
                .debug_selector(|| "workbench_goto".to_string())
                .w(px(150.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .px(theme.space(SpaceTokens::SM))
                .rounded(px(RadiusTokens::CONTROL))
                .bg(theme.mockup_surface)
                .border_1()
                .border_color(theme.mockup_accent_border)
                .text_color(theme.mockup_text)
                .child(field_text(
                    theme,
                    &self.workbench.field,
                    &self.workbench.field_scroll,
                    "Go to line",
                ))
        } else {
            div()
                .id("workbench_goto")
                .debug_selector(|| "workbench_goto".to_string())
                .cursor_pointer()
                .hover(|label| label.text_color(theme.mockup_text))
                .tooltip(crate::ui::pill::text_tooltip("Go to line (⌃G)"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.begin_workbench_goto(window, cx);
                }))
                .child(line_count)
        };
        let footer = div()
            .h(px(WORKBENCH_FOOTER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XXL))
            .px(theme.space(SpaceTokens::XL))
            .border_t_1()
            .border_color(theme.mockup_border)
            .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
            .text_color(theme.mockup_text_dim)
            .child(lang)
            .when(!open.binary, |footer| footer.child(goto));

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .when(open.truncated, |viewer| {
                viewer.child(
                    div()
                        .id("workbench_truncated_banner")
                        .debug_selector(|| "workbench_truncated_banner".to_string())
                        .flex_none()
                        .px(theme.space(SpaceTokens::XL))
                        .py(theme.space(SpaceTokens::SM))
                        .bg(theme.warning_bg())
                        .border_b_1()
                        .border_color(theme.warning_border())
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.warning_amber())
                        .child(format!(
                            "Large file: showing the first {} MB.",
                            MAX_VIEW_BYTES / (1024 * 1024)
                        )),
                )
            })
            .when_some(files.error.clone(), |viewer, error| {
                viewer.child(error_strip(theme, error))
            })
            .map(|viewer| match code_lines {
                Some(lines) => viewer.child(lines),
                None => viewer.child(body),
            })
            .child(footer)
    }

    /// The raw viewer: only visible lines are built. Unwrapped lines share
    /// one height and scroll sideways together; wrapped lines vary in height.
    fn render_code_lines(
        &mut self,
        theme: &HermesTheme,
        wrap: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(open) = self.workbench.files.open.as_ref() else {
            return div().into_any_element();
        };
        let count = open.lines.len();
        let path = open.path.clone();
        let longest = open.longest_line;
        let gutter_digits = count.max(1).to_string().len().max(3);
        let line_theme = theme.clone();
        let palette = CodePalette::new(theme);
        let target = self.workbench.files.target_line;
        let render_line = move |open: &crate::workbench::OpenFile, index: usize| {
            code_line(
                &line_theme,
                &palette,
                open,
                index,
                gutter_digits,
                wrap,
                target == Some(index),
            )
        };
        let styled = |el: Div| {
            el.font_family(theme.font_code()[0].clone())
                .text_size(theme.font(MockupTypeScale::DIFF_SIZE))
                .line_height(px(WORKBENCH_CODE_LINE_HEIGHT))
        };
        if wrap {
            let files = &mut self.workbench.files;
            let state = match files.wrapped.as_ref() {
                Some(wrapped) if wrapped.path == path && wrapped.count == count => {
                    wrapped.state.clone()
                }
                _ => {
                    let state = ListState::new(count, ListAlignment::Top, px(400.0));
                    files.wrapped = Some(crate::workbench::WrappedLines {
                        path,
                        count,
                        state: state.clone(),
                    });
                    state
                }
            };
            let lines = list(
                state,
                cx.processor(move |this, index: usize, _window, _cx| {
                    match this.workbench.files.open.as_ref() {
                        Some(open) if index < open.lines.len() => {
                            render_line(open, index).into_any_element()
                        }
                        _ => div().into_any_element(),
                    }
                }),
            )
            .size_full();
            return styled(
                div()
                    .debug_selector(|| "workbench_code_lines".to_string())
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .py(theme.space(SpaceTokens::SM)),
            )
            .child(lines)
            .into_any_element();
        }
        let lines = uniform_list(
            "workbench_code_lines",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, _cx| {
                let Some(open) = this.workbench.files.open.as_ref() else {
                    return Vec::new();
                };
                range
                    .filter(|index| *index < open.lines.len())
                    .map(|index| render_line(open, index))
                    .collect::<Vec<_>>()
            }),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(longest))
        .track_scroll(self.workbench.files.code_scroll.clone())
        .size_full();
        styled(
            div()
                .debug_selector(|| "workbench_code_lines".to_string())
                .flex_1()
                .min_h_0()
                .min_w_0()
                .py(theme.space(SpaceTokens::SM)),
        )
        .child(lines)
        .into_any_element()
    }

    fn render_markdown_preview(
        &self,
        theme: &HermesTheme,
        open: &crate::workbench::OpenFile,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let content = open.lines.join("\n");
        let base_dir = std::path::Path::new(&open.path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let on_file: crate::ui::message::FileClickHandler = {
            let weak = cx.entity().downgrade();
            let base_dir_for_link = base_dir.clone();
            std::rc::Rc::new(move |path: &str, window: &mut Window, cx: &mut gpui::App| {
                let resolved = crate::workbench::resolve_relative_path(&base_dir_for_link, path);
                let _ = weak.update(cx, |this, cx| {
                    this.open_workbench_path(&resolved, window, cx);
                });
            })
        };
        let on_code_menu: crate::ui::message::CodeContextMenuHandler = {
            let weak = cx.entity().downgrade();
            std::rc::Rc::new(move |code, filename, pos, _window, cx: &mut gpui::App| {
                weak.update(cx, |this, cx| {
                    this.open_code_context_menu(code.clone(), filename.clone(), pos, cx);
                })
                .ok();
            })
        };
        let on_error: crate::ui::message::ActionErrorHandler = {
            let weak = cx.entity().downgrade();
            std::rc::Rc::new(move |message, _window, cx: &mut gpui::App| {
                weak.update(cx, |this, cx| this.show_toast_error(message, cx))
                    .ok();
            })
        };
        div()
            .id("workbench_markdown_preview")
            .debug_selector(|| "workbench_markdown_preview".to_string())
            .w_full()
            .min_w_0()
            .px(theme.space(SpaceTokens::SECTION))
            .py(theme.space(SpaceTokens::XXL))
            .child(
                crate::ui::message::render_markdown_with_code_menu_and_images(
                    &content,
                    theme,
                    "workbench_md_preview",
                    None,
                    Some(&on_file),
                    Some(&on_code_menu),
                    Some(&on_error),
                    Some(self.workspace.as_path()),
                    Some(&base_dir),
                ),
            )
    }

    // ------------------------------------------------------------------
    // Files: context menu and file actions
    // ------------------------------------------------------------------

    /// Right-click menu for a tree row, or for the tree's empty space when
    /// `path` is `None` (acting on the workspace root).
    fn open_workbench_file_menu(
        &mut self,
        path: Option<String>,
        is_dir: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        use super::{ContextMenuAction, ContextMenuState};
        let item =
            |label: String,
             handler: Rc<dyn Fn(&mut ChatView, &mut Window, &mut Context<ChatView>)>| {
                ContextMenuAction {
                    label,
                    enabled: true,
                    handler,
                }
            };
        let rel = path.clone().unwrap_or_default();
        let absolute = self.workspace.join(&rel);
        // New entries go inside a folder, or beside a file.
        let target_dir = if is_dir || path.is_none() {
            rel.clone()
        } else {
            rel.rsplit_once('/')
                .map_or(String::new(), |(parent, _)| parent.to_string())
        };
        let mut items = Vec::new();
        if let Some(path) = path.clone().filter(|_| !is_dir) {
            items.push(item(
                "Open".to_string(),
                Rc::new(move |view, _, cx| view.open_workbench_file(path.clone(), cx)),
            ));
        }
        {
            let absolute = absolute.clone();
            items.push(item(
                crate::platform::reveal_label().to_string(),
                Rc::new(move |view, _, cx| {
                    if let Err(error) = crate::platform::reveal_path(&absolute) {
                        view.show_toast_error(format!("Could not reveal: {error}"), cx);
                    }
                }),
            ));
        }
        if let Some(editor) = crate::platform::code_editor() {
            let absolute = absolute.clone();
            items.push(item(
                format!("Open in {}", editor.name),
                Rc::new(move |view, _, cx| {
                    if let Err(error) = crate::platform::open_in_editor(editor, &absolute) {
                        view.show_toast_error(
                            format!("Could not open {}: {error}", editor.name),
                            cx,
                        );
                    }
                }),
            ));
        }
        if path.is_some() && !is_dir {
            let absolute = absolute.clone();
            items.push(item(
                "Open with Default App".to_string(),
                Rc::new(move |view, _, cx| {
                    if let Err(error) = crate::platform::open_path(&absolute) {
                        view.show_toast_error(format!("Could not open file: {error}"), cx);
                    }
                }),
            ));
        }
        if let Some(path) = path.clone() {
            let copy = path.clone();
            items.push(item(
                "Add to Chat".to_string(),
                Rc::new(move |view, window, cx| {
                    view.add_workbench_path_to_chat(&path, is_dir, window, cx)
                }),
            ));
            items.push(item(
                "Copy Path".to_string(),
                Rc::new(move |view, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    view.show_toast_info("Path copied", cx);
                }),
            ));
        }
        {
            let copy = absolute.to_string_lossy().to_string();
            items.push(item(
                "Copy Absolute Path".to_string(),
                Rc::new(move |view, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    view.show_toast_info("Path copied", cx);
                }),
            ));
        }
        for (label, folder) in [("New File…", false), ("New Folder…", true)] {
            let dir = target_dir.clone();
            items.push(item(
                label.to_string(),
                Rc::new(move |view, window, cx| {
                    let edit = if folder {
                        crate::workbench::TreeEdit::NewFolder(dir.clone())
                    } else {
                        crate::workbench::TreeEdit::NewFile(dir.clone())
                    };
                    view.begin_workbench_tree_edit(edit, window, cx);
                }),
            ));
        }
        if let Some(path) = path {
            let rename = path.clone();
            items.push(item(
                "Rename…".to_string(),
                Rc::new(move |view, window, cx| {
                    view.begin_workbench_tree_edit(
                        crate::workbench::TreeEdit::Rename(rename.clone()),
                        window,
                        cx,
                    );
                }),
            ));
            items.push(item(
                "Move to Trash".to_string(),
                Rc::new(move |view, _, cx| view.trash_workbench_entry(path.clone(), cx)),
            ));
        }
        self.context_menu = Some(ContextMenuState { position, items });
        cx.notify();
    }

    pub(super) fn begin_workbench_tree_edit(
        &mut self,
        edit: crate::workbench::TreeEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = edit.parent().to_string();
        let filtering = !self.workbench.files.filter.trim().is_empty();
        if filtering {
            // The inline editor lives in the tree, not the match list.
            self.workbench.files.filter.clear();
        }
        if let crate::workbench::TreeEdit::Rename(path) = &edit {
            self.expand_ancestors_for_path(path, cx);
            self.workbench.files.reveal = Some(path.clone());
        } else {
            self.expand_ancestors_for_path(&crate::workbench::join_rel(&dir, "x"), cx);
            self.load_workbench_dir(dir.clone(), cx);
            self.workbench.files.reveal = Some(crate::workbench::join_rel(&dir, "\u{0}new"));
        }
        self.workbench.files.tree_hidden = false;
        self.workbench.begin_tree_edit(edit);
        self.workbench_focus_handle.focus(window);
        cx.notify();
    }

    /// Enter in the inline tree editor: create or rename on disk.
    fn commit_workbench_tree_edit(&mut self, cx: &mut Context<Self>) {
        use crate::workbench::TreeEdit;
        let Some(edit) = self.workbench.files.tree_edit.clone() else {
            return;
        };
        let name = self.workbench.field.text.trim().to_string();
        if let Err(error) = crate::workbench::validate_entry_name(&name) {
            self.show_toast_error(error, cx);
            return;
        }
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        let task_edit = edit.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || match &task_edit {
                    TreeEdit::Rename(path) => {
                        crate::workbench::rename_entry(&workspace, path, &name)
                    }
                    TreeEdit::NewFile(dir) | TreeEdit::NewFolder(dir) => {
                        let path = crate::workbench::join_rel(dir, &name);
                        let folder = matches!(task_edit, TreeEdit::NewFolder(_));
                        crate::workbench::create_entry(&workspace, &path, folder).map(|_| path)
                    }
                })
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            this.update(cx, |view, cx| {
                match result {
                    Ok(path) => view.finish_workbench_tree_edit(edit, path, cx),
                    Err(error) => view.show_toast_error(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn finish_workbench_tree_edit(
        &mut self,
        edit: crate::workbench::TreeEdit,
        path: String,
        cx: &mut Context<Self>,
    ) {
        use crate::workbench::TreeEdit;
        let files = &mut self.workbench.files;
        files.tree_edit = None;
        self.workbench.input = WorkbenchInput::Terminal;
        let files = &mut self.workbench.files;
        match &edit {
            TreeEdit::Rename(old) => {
                // Carry selection, open file and expanded folders along.
                let moved = |item: &str| -> Option<String> {
                    if item == old {
                        Some(path.clone())
                    } else {
                        item.strip_prefix(&format!("{old}/"))
                            .map(|rest| format!("{path}/{rest}"))
                    }
                };
                files.expanded = files
                    .expanded
                    .iter()
                    .map(|dir| moved(dir).unwrap_or_else(|| dir.clone()))
                    .collect();
                files.dirs.retain(|dir, _| moved(dir).is_none());
                if let Some(selected) = files.selected.as_deref().and_then(moved) {
                    files.selected = Some(selected);
                }
                let reopen = files.open.as_ref().and_then(|open| moved(&open.path));
                files.reveal = Some(path.clone());
                if let Some(reopen) = reopen {
                    self.open_workbench_file(reopen, cx);
                }
            }
            TreeEdit::NewFile(_) => {
                files.reveal = Some(path.clone());
                self.open_workbench_file(path.clone(), cx);
            }
            TreeEdit::NewFolder(_) => {
                files.expanded.insert(path.clone());
                files.selected = Some(path.clone());
                files.reveal = Some(path.clone());
            }
        }
        self.refresh_workbench_dir(edit.parent().to_string(), cx);
    }

    fn trash_workbench_entry(&mut self, path: String, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let rt = self.rt.clone();
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking({
                    let path = path.clone();
                    move || crate::workbench::trash_entry(&workspace, &path)
                })
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            this.update(cx, |view, cx| {
                match result {
                    Ok(()) => {
                        let inside =
                            |item: &str| item == path || item.starts_with(&format!("{path}/"));
                        let files = &mut view.workbench.files;
                        files.expanded.retain(|dir| !inside(dir));
                        files.dirs.retain(|dir, _| !inside(dir));
                        if files.selected.as_deref().is_some_and(inside) {
                            files.selected = None;
                        }
                        if files.open.as_ref().is_some_and(|open| inside(&open.path)) {
                            files.open = None;
                        }
                        let parent = path
                            .rsplit_once('/')
                            .map_or("", |(parent, _)| parent)
                            .to_string();
                        view.refresh_workbench_dir(parent, cx);
                        view.show_toast_info(format!("Moved “{name}” to the Trash"), cx);
                    }
                    Err(error) => view.show_toast_error(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Mentions a file or folder in the message being written; files are
    /// attached too, as picking them from the @ menu does.
    pub(super) fn add_workbench_path_to_chat(
        &mut self,
        path: &str,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let token = if is_dir {
            format!("@{}/ ", path.trim_end_matches('/'))
        } else {
            format!("@{path} ")
        };
        let cursor = self.cursor_offset().min(self.content.len());
        let spaced = cursor > 0 && !self.content[..cursor].ends_with(char::is_whitespace);
        let insert = if spaced { format!(" {token}") } else { token };
        self.content.insert_str(cursor, &insert);
        let position = cursor + insert.len();
        self.selected_range = position..position;
        self.selection_reversed = false;
        self.marked_range = None;
        self.composer_undo_break = true;
        if !is_dir {
            let absolute = self.workspace.join(path).to_string_lossy().to_string();
            self.stage_attachment(absolute, window, cx);
        }
        if self.workbench.covers_chat() {
            self.show_toast_info(format!("Added @{path} to your message"), cx);
        } else {
            self.focus_handle.focus(window);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Terminal
    // ------------------------------------------------------------------

    fn render_terminal_surface(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let font_size = theme.font(MockupTypeScale::DIFF_SIZE);
        let line_height = px(WORKBENCH_CODE_LINE_HEIGHT);
        let mono = theme.font_mono()[0].clone();
        let cell_width = {
            let font_id = window.text_system().resolve_font(&gpui::font(mono.clone()));
            window
                .text_system()
                .advance(font_id, font_size, 'm')
                .map(|size| size.width)
                .unwrap_or(px(7.5))
        };

        // Fit the PTY to the space the grid had last frame.
        let terminal = &mut self.workbench.terminal;
        let grid_bounds = terminal.grid_bounds.get();
        if let Some(session) = terminal.session.as_mut() {
            let width = f32::from(grid_bounds.size.width);
            let height = f32::from(grid_bounds.size.height);
            if width > 0.0 && height > 0.0 {
                let cols = (width / f32::from(cell_width)).floor() as u16;
                let rows = (height / WORKBENCH_CODE_LINE_HEIGHT).floor() as u16;
                session.resize(rows, cols);
            }
        }
        let terminal = &self.workbench.terminal;
        let exited = terminal
            .session
            .as_ref()
            .is_some_and(crate::terminal::TerminalSession::exited);
        let (status, dot) = if terminal.error.is_some() {
            ("Stopped", theme.rose_fg())
        } else if exited {
            ("Exited", theme.mockup_text_dim)
        } else if terminal.session.is_some() {
            ("Ready", theme.sage_fg())
        } else {
            ("Starting…", theme.warning_amber())
        };
        let title = terminal
            .session
            .as_ref()
            .and_then(crate::terminal::TerminalSession::title)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(shell_name);
        let cwd = tilde_path(&self.workspace);
        let header = div()
            .w_full()
            .h(px(WORKBENCH_SUBHEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::MD))
            .pl(theme.space(SpaceTokens::XL))
            .pr(theme.space(SpaceTokens::MD))
            .border_b_1()
            .border_color(theme.mockup_border)
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .child(icon_svg("terminal", IconSizeTokens::MD).text_color(theme.mockup_text_muted))
            .child(
                div()
                    .id("workbench_terminal_title")
                    .debug_selector(|| "workbench_terminal_title".to_string())
                    .flex_none()
                    .max_w(px(260.0))
                    .truncate()
                    .text_color(theme.mockup_text)
                    .child(title),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono.clone())
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child(cwd),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("workbench_terminal_status")
                    .debug_selector(|| "workbench_terminal_status".to_string())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.space(SpaceTokens::SM))
                    .mr(theme.space(SpaceTokens::XS))
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_muted)
                    .child(div().size(px(7.0)).rounded_full().bg(dot))
                    .child(status),
            )
            .child(
                text_button(theme, "workbench_terminal_clear", "eraser", "Clear").on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(session) = this.workbench.terminal.session.as_mut() {
                            // Ctrl-L: the shell clears and redraws its prompt;
                            // the scrollback goes too.
                            session.clear_history();
                            if let Err(error) = session.write("\u{c}") {
                                this.workbench.terminal.error = Some(error);
                            }
                        }
                        cx.notify();
                    }),
                ),
            )
            .child(
                text_button(theme, "workbench_terminal_restart", "retry", "Restart").on_click(
                    cx.listener(|this, _, window, cx| {
                        let running = this
                            .workbench
                            .terminal
                            .session
                            .as_ref()
                            .and_then(|session| session.foreground_process());
                        match running {
                            Some(process) => {
                                this.workbench.terminal.confirm =
                                    Some(crate::workbench::TerminalConfirm {
                                        action: crate::workbench::TerminalAction::Restart,
                                        process,
                                    });
                            }
                            None => this.restart_workbench_terminal(window, cx),
                        }
                        cx.notify();
                    }),
                ),
            );

        let focused = self.workbench_focus_handle.is_focused(window)
            && self.workbench.input == WorkbenchInput::Terminal;
        let snapshot = terminal
            .session
            .as_ref()
            .map(crate::terminal::TerminalSession::snapshot);
        let palette = TerminalPalette::new(theme);

        // The cell grid: rows of absolutely placed runs so every column
        // lines up whatever the font does with wide or missing glyphs.
        let mut grid = div().size_full().relative().overflow_hidden();
        let bounds_cell = terminal.grid_bounds.clone();
        grid = grid.child(
            canvas(
                move |bounds, window, _| {
                    if bounds_cell.get() != bounds {
                        bounds_cell.set(bounds);
                        // Re-render so the PTY takes the new size.
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        match &snapshot {
            Some(snapshot) => {
                for (row_index, runs) in snapshot.rows.iter().enumerate() {
                    let top = line_height * row_index as f32;
                    for run in runs {
                        grid = grid.child(terminal_run(
                            theme,
                            &palette,
                            run,
                            top,
                            cell_width,
                            line_height,
                        ));
                    }
                }
                if let Some(cursor) = snapshot.cursor.filter(|_| snapshot.display_offset == 0) {
                    grid = grid.child(terminal_cursor(
                        theme,
                        cursor,
                        focused,
                        cell_width,
                        line_height,
                    ));
                }
            }
            None => {
                let message = if terminal.starting {
                    "Starting shell…"
                } else {
                    ""
                };
                grid = grid.child(div().text_color(theme.mockup_text_muted).child(message));
            }
        }
        let scrolled_back = snapshot
            .as_ref()
            .map(|snapshot| snapshot.display_offset)
            .unwrap_or(0);

        let output = div()
            .id("workbench_terminal_output")
            .debug_selector(|| "workbench_terminal_output".to_string())
            .track_focus(&self.workbench_focus_handle)
            .flex_1()
            .min_h_0()
            .relative()
            .px(theme.space(SpaceTokens::XL))
            .py(theme.space(SpaceTokens::LG))
            .font_family(mono)
            .text_size(font_size)
            .line_height(line_height)
            .text_color(theme.mockup_text)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.workbench.input = WorkbenchInput::Terminal;
                    this.workbench_focus_handle.focus(window);
                    let terminal = &mut this.workbench.terminal;
                    let origin = terminal.grid_bounds.get().origin;
                    let (row, column, right) =
                        terminal_cell_at(event.position - origin, cell_width, line_height);
                    if let Some(session) = terminal.session.as_mut() {
                        if event.modifiers.shift {
                            session.update_selection(row, column, right);
                        } else {
                            let kind = match event.click_count {
                                2 => crate::terminal::SelectKind::Word,
                                n if n >= 3 => crate::terminal::SelectKind::Line,
                                _ => crate::terminal::SelectKind::Simple,
                            };
                            session.start_selection(row, column, right, kind);
                        }
                        terminal.selecting = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let terminal = &mut this.workbench.terminal;
                if !terminal.selecting || event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let origin = terminal.grid_bounds.get().origin;
                let (row, column, right) =
                    terminal_cell_at(event.position - origin, cell_width, line_height);
                if let Some(session) = terminal.session.as_mut() {
                    session.update_selection(row, column, right);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    let terminal = &mut this.workbench.terminal;
                    terminal.selecting = false;
                    if let Some(session) = terminal.session.as_mut() {
                        // A plain click leaves an empty selection behind.
                        if session.selection_text().is_none() {
                            session.clear_selection();
                        }
                    }
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(move |this, event: &ScrollWheelEvent, _, cx| {
                let terminal = &mut this.workbench.terminal;
                let Some(session) = terminal.session.as_mut() else {
                    return;
                };
                let delta = f32::from(event.delta.pixel_delta(line_height).y);
                terminal.scroll_remainder += delta;
                let lines = (terminal.scroll_remainder / WORKBENCH_CODE_LINE_HEIGHT).trunc();
                terminal.scroll_remainder -= lines * WORKBENCH_CODE_LINE_HEIGHT;
                let lines = lines as i32;
                if lines == 0 {
                    return;
                }
                let modes = session.modes();
                if modes.alt_screen && modes.alternate_scroll {
                    // Full-screen programs (less, vim) scroll by arrow keys.
                    let arrow = match (lines > 0, modes.app_cursor) {
                        (true, true) => "\u{1b}OA",
                        (true, false) => "\u{1b}[A",
                        (false, true) => "\u{1b}OB",
                        (false, false) => "\u{1b}[B",
                    };
                    let bytes = arrow.repeat(lines.unsigned_abs().min(50) as usize);
                    if let Err(error) = session.write(&bytes) {
                        terminal.error = Some(error);
                    }
                } else {
                    session.scroll(lines);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(grid)
            .when(scrolled_back > 0, |output| {
                output.child(
                    div()
                        .id("workbench_terminal_jump")
                        .debug_selector(|| "workbench_terminal_jump".to_string())
                        .absolute()
                        .bottom(theme.space(SpaceTokens::LG))
                        .right(theme.space(SpaceTokens::XL))
                        .px(theme.space(SpaceTokens::MD))
                        .py(theme.space(SpaceTokens::XS))
                        .rounded(px(RadiusTokens::CONTROL))
                        .bg(theme.mockup_surface)
                        .border_1()
                        .border_color(theme.mockup_border)
                        .font_family(theme.font_sans()[0].clone())
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_muted)
                        .cursor_pointer()
                        .child(format!("↓ {scrolled_back} lines below"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(session) = this.workbench.terminal.session.as_mut() {
                                session.scroll_to_bottom();
                            }
                            cx.notify();
                        })),
                )
            });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas)
            .child(header)
            .when_some(terminal.confirm.clone(), |surface, confirm| {
                surface.child(self.render_terminal_confirm(theme, confirm, cx))
            })
            .when_some(terminal.error.clone(), |surface, error| {
                surface.child(error_strip(theme, error))
            })
            .child(output)
    }

    /// "`cargo` is still running" bar shown before Restart or Close kills it.
    fn render_terminal_confirm(
        &self,
        theme: &HermesTheme,
        confirm: crate::workbench::TerminalConfirm,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let verb = match confirm.action {
            crate::workbench::TerminalAction::Restart => "Restart",
            crate::workbench::TerminalAction::Close => "Close",
        };
        div()
            .id("workbench_terminal_confirm")
            .debug_selector(|| "workbench_terminal_confirm".to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::MD))
            .px(theme.space(SpaceTokens::XL))
            .py(theme.space(SpaceTokens::SM))
            .bg(Rgba {
                a: 0.14,
                ..theme.warning_amber()
            })
            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
            .text_color(theme.mockup_text)
            .child(div().flex_1().min_w_0().truncate().child(format!(
                "“{}” is still running. {verb} anyway?",
                confirm.process
            )))
            .child(
                text_button(theme, "workbench_terminal_confirm_cancel", "x", "Cancel").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.workbench.terminal.confirm = None;
                        cx.notify();
                    }),
                ),
            )
            .child(
                text_button(theme, "workbench_terminal_confirm_ok", "retry", verb).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let confirm = this.workbench.terminal.confirm.take();
                        match confirm.map(|confirm| confirm.action) {
                            Some(crate::workbench::TerminalAction::Restart) => {
                                this.restart_workbench_terminal(window, cx)
                            }
                            Some(crate::workbench::TerminalAction::Close) => {
                                if let Some(session) = this.workbench.terminal.session.as_mut() {
                                    session.kill();
                                }
                                this.workbench.terminal.session = None;
                                this.close_workbench_surface(
                                    WorkbenchTab::Terminal,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                            None => {}
                        }
                        cx.notify();
                    }),
                ),
            )
    }

    fn restart_workbench_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grid_bounds = self.workbench.terminal.grid_bounds.clone();
        self.workbench.terminal = crate::workbench::TerminalPane {
            grid_bounds,
            ..Default::default()
        };
        self.ensure_workbench_terminal(cx);
        self.workbench.input = WorkbenchInput::Terminal;
        self.workbench_focus_handle.focus(window);
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Browser
    // ------------------------------------------------------------------

    fn render_browser_surface(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tab = self
            .workbench
            .browser
            .active_tab()
            .cloned()
            .unwrap_or_default();
        let has_url = !tab.url.trim().is_empty();
        let can_back = tab.can_back();
        let can_forward = tab.can_forward();
        let available = self.workbench.browser.host.borrow().available();
        let editing = self.workbench_focus_handle.is_focused(window)
            && self.workbench.input == WorkbenchInput::Address;
        let (host, path) = split_url(&tab.url);
        let address_icon = if !has_url {
            "search"
        } else if host.starts_with("localhost") || host.starts_with("127.") {
            "info"
        } else {
            "browser"
        };

        let address_body = if editing {
            field_text(
                theme,
                &self.workbench.field,
                &self.workbench.field_scroll,
                "Search or enter address",
            )
        } else if !has_url {
            let text = &self.workbench.browser.address;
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
                    "Search or enter address".to_string()
                } else {
                    text.clone()
                })
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .overflow_x_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.mockup_text_bright)
                        .child(host),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.mockup_text_dim)
                        .child(path),
                )
        };

        let external_url = tab.url.clone();
        let chrome = div()
            .relative()
            .w_full()
            .h(px(WORKBENCH_BROWSER_CHROME_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::XS))
            .px(theme.space(SpaceTokens::MD))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex()
                    .gap(theme.space(SpaceTokens::XS / 4.0))
                    .child(
                        wb_icon_button(
                            theme,
                            "workbench_browser_back",
                            "arrow-left",
                            false,
                            can_back,
                        )
                        .tooltip(crate::ui::pill::text_tooltip("Back"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_back {
                                this.workbench.browser.go_back();
                                this.watch_browser_load(cx);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        wb_icon_button(
                            theme,
                            "workbench_browser_forward",
                            "arrow-right",
                            false,
                            can_forward,
                        )
                        .tooltip(crate::ui::pill::text_tooltip("Forward"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_forward {
                                this.workbench.browser.go_forward();
                                this.watch_browser_load(cx);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        wb_icon_button(
                            theme,
                            "workbench_browser_reload",
                            "refresh",
                            false,
                            has_url,
                        )
                        .tooltip(crate::ui::pill::text_tooltip("Reload"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if has_url {
                                this.workbench.browser.reload();
                                this.watch_browser_load(cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .id("workbench_browser_address")
                    .debug_selector(|| "workbench_browser_address".to_string())
                    .track_focus(&self.workbench_focus_handle)
                    .flex_1()
                    .min_w_0()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .gap(theme.space(SpaceTokens::SM))
                    .px(theme.space(SpaceTokens::LG))
                    .rounded(px(RadiusTokens::CONTROL))
                    // One step up from the panel's canvas fill.
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(if editing {
                        theme.mockup_accent_border
                    } else {
                        theme.transparent()
                    })
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                    .cursor_text()
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.workbench.input != WorkbenchInput::Address {
                            let url = this
                                .workbench
                                .browser
                                .active_tab()
                                .map(|tab| tab.url.clone())
                                .unwrap_or_default();
                            this.workbench.browser.address = url;
                            this.workbench.begin_edit(WorkbenchInput::Address);
                        }
                        this.workbench_focus_handle.focus(window);
                        cx.notify();
                    }))
                    .child(
                        icon_svg(address_icon, IconSizeTokens::SM)
                            .text_color(theme.mockup_text_dim),
                    )
                    .child(address_body),
            )
            .when(tab.zoom != 100 && has_url, |chrome| {
                chrome.child(
                    div()
                        .id("workbench_browser_zoom")
                        .debug_selector(|| "workbench_browser_zoom".to_string())
                        .flex_none()
                        .px(theme.space(SpaceTokens::SM))
                        .py(theme.space(SpaceTokens::XS / 2.0))
                        .rounded(px(RadiusTokens::CONTROL))
                        .bg(theme.mockup_pill)
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .text_color(theme.mockup_text_muted)
                        .cursor_pointer()
                        .hover(|pill| pill.text_color(theme.mockup_text))
                        .tooltip(crate::ui::pill::text_tooltip(
                            crate::shortcuts::with_fixed_hint("Reset zoom", "secondary-0"),
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.workbench.browser.zoom(None);
                            cx.notify();
                        }))
                        .child(format!("{}%", tab.zoom)),
                )
            })
            .child(
                wb_icon_button(
                    theme,
                    "workbench_browser_find",
                    "search",
                    self.workbench.browser.find.is_some(),
                    has_url,
                )
                .tooltip(crate::ui::pill::text_tooltip(
                    crate::shortcuts::with_fixed_hint("Find in page", "secondary-f"),
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.workbench.browser.find.is_some() {
                        this.workbench.browser.close_find();
                        this.workbench.begin_edit(WorkbenchInput::Terminal);
                        cx.notify();
                    } else {
                        this.open_workbench_find(window, cx);
                    }
                })),
            )
            .child(
                wb_icon_button(
                    theme,
                    "workbench_browser_external",
                    "external",
                    false,
                    has_url,
                )
                .tooltip(crate::ui::pill::text_tooltip("Open in system browser"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    if !external_url.is_empty() {
                        cx.open_url(&external_url);
                    }
                })),
            )
            .when(tab.loading && has_url, |chrome| {
                chrome.child(
                    div()
                        .id("workbench_browser_progress")
                        .debug_selector(|| "workbench_browser_progress".to_string())
                        .absolute()
                        .left_0()
                        .bottom(px(-1.0))
                        .h(px(2.0))
                        .w(relative(f32::from(tab.progress) / 100.0))
                        .rounded_r(px(RadiusTokens::INDICATOR))
                        .bg(theme.accent_blue()),
                )
            });

        let find_bar = self
            .workbench
            .browser
            .find
            .clone()
            .filter(|_| has_url)
            .map(|find| self.render_find_bar(theme, find, window, cx));
        let host_view = std::rc::Rc::clone(&self.workbench.browser.host);
        let visible_flag = std::rc::Rc::clone(&self.workbench.browser.visible);
        let covered_right = std::rc::Rc::clone(&self.workbench.browser.covered_right);
        // A native view paints above GPUI, so it steps aside for overlays.
        let failed = tab.load_error.clone().filter(|_| has_url);
        let show_page = has_url && failed.is_none() && !self.browser_covered();
        let placeholder = div()
            .debug_selector(|| "workbench_browser_content".to_string())
            .flex_1()
            .min_h_0()
            .w_full()
            .on_children_prepainted(move |children, window, _cx| {
                let Some(bounds) = children.first().copied() else {
                    return;
                };
                let mut host = host_view.borrow_mut();
                if host.available() {
                    let _ = host.show(window);
                    host.set_bounds(bounds);
                    host.set_visible(show_page);
                    let inset = f32::from(window.viewport_size().width - bounds.origin.x);
                    covered_right.set(if show_page { inset } else { 0.0 });
                }
                visible_flag.set(true);
            })
            .child(match (has_url, failed) {
                (true, None) => div().size_full(),
                (true, Some(error)) => self.render_load_error(theme, &tab.url, error, cx),
                (false, _) => self.render_new_tab_page(theme, cx),
            });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(chrome)
            .when_some(find_bar, |surface, bar| surface.child(bar))
            .when(!available, |surface| {
                surface.child(
                    div()
                        .id("workbench_browser_unavailable")
                        .debug_selector(|| "workbench_browser_unavailable".to_string())
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme.space(SpaceTokens::MD))
                        .px(theme.space(SpaceTokens::XL))
                        .py(theme.space(SpaceTokens::SM))
                        .bg(theme.accent_tint_subtle())
                        .border_b_1()
                        .border_color(theme.mockup_border)
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.accent_blue())
                        .child(icon_svg("info", IconSizeTokens::SM))
                        .child(
                            "The embedded browser isn't available on this system. Pages open in your default browser.",
                        ),
                )
            })
            .when_some(self.workbench.browser.error.clone(), |surface, error| {
                surface.child(error_strip(theme, error))
            })
            .child(placeholder)
    }

    /// Shown in place of the page when it could not be loaded.
    /// Find-in-page: query, "2 of 7", previous/next, close.
    fn render_find_bar(
        &self,
        theme: &HermesTheme,
        find: crate::workbench::FindState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = self.workbench_focus_handle.is_focused(window)
            && self.workbench.input == WorkbenchInput::Find;
        let text = if focused {
            field_text(
                theme,
                &self.workbench.field,
                &self.workbench.field_scroll,
                "Find in page",
            )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if find.query.is_empty() {
                    theme.mockup_text_dim
                } else {
                    theme.mockup_text
                })
                .child(if find.query.is_empty() {
                    "Find in page".to_string()
                } else {
                    find.query.clone()
                })
        };
        let status = match (find.query.is_empty(), find.total, find.found) {
            (true, _, _) => String::new(),
            (false, Some(0), _) | (false, None, Some(false)) => "No matches".to_string(),
            (false, Some(total), _) => format!("{} of {total}", find.index.max(1)),
            (false, None, _) => "…".to_string(),
        };
        let missing = status == "No matches";
        let has_query = !find.query.is_empty();
        div()
            .id("workbench_find_bar")
            .debug_selector(|| "workbench_find_bar".to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space(SpaceTokens::SM))
            .px(theme.space(SpaceTokens::LG))
            .py(theme.space(SpaceTokens::XS))
            .border_b_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_canvas)
            .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
            .child(
                div()
                    .id("workbench_find_field")
                    .debug_selector(|| "workbench_find_field".to_string())
                    .track_focus(&self.workbench_focus_handle)
                    .flex_1()
                    .min_w_0()
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .gap(theme.space(SpaceTokens::SM))
                    .px(theme.space(SpaceTokens::MD))
                    .rounded(px(RadiusTokens::CONTROL))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(if missing {
                        theme.rose_fg()
                    } else if focused {
                        theme.mockup_accent_border
                    } else {
                        theme.mockup_border
                    })
                    .cursor_text()
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.workbench.input != WorkbenchInput::Find {
                            this.workbench.begin_edit(WorkbenchInput::Find);
                        }
                        this.workbench_focus_handle.focus(window);
                        cx.notify();
                    }))
                    .child(icon_svg("search", IconSizeTokens::SM).text_color(theme.mockup_text_dim))
                    .child(text),
            )
            .child(
                div()
                    .id("workbench_find_status")
                    .debug_selector(|| "workbench_find_status".to_string())
                    .flex_none()
                    .min_w(px(64.0))
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(if missing {
                        theme.rose_fg()
                    } else {
                        theme.mockup_text_dim
                    })
                    .child(status),
            )
            .child(
                wb_icon_button(theme, "workbench_find_prev", "chevron-up", false, has_query)
                    .tooltip(crate::ui::pill::text_tooltip("Previous match (⇧↩)"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workbench.browser.find_step(true);
                        cx.notify();
                    })),
            )
            .child(
                wb_icon_button(
                    theme,
                    "workbench_find_next",
                    "chevron-down",
                    false,
                    has_query,
                )
                .tooltip(crate::ui::pill::text_tooltip("Next match (↩)"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.workbench.browser.find_step(false);
                    cx.notify();
                })),
            )
            .child(
                wb_icon_button(theme, "workbench_find_close", "x", false, true)
                    .tooltip(crate::ui::pill::text_tooltip("Close (esc)"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.workbench.browser.close_find();
                        this.workbench.begin_edit(WorkbenchInput::Terminal);
                        cx.notify();
                    })),
            )
    }

    fn render_load_error(
        &self,
        theme: &HermesTheme,
        url: &str,
        error: String,
        cx: &mut Context<Self>,
    ) -> Div {
        let (host, _) = split_url(url);
        let external_url = url.to_string();
        div()
            .debug_selector(|| "workbench_browser_load_error".to_string())
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme.space(SpaceTokens::MD))
            .px(theme.space(SpaceTokens::SECTION))
            .child(icon_svg("info", IconSizeTokens::LG).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                    .text_color(theme.mockup_text)
                    .child(format!("Couldn't open {host}")),
            )
            .child(
                div()
                    .max_w(px(NEW_TAB_MAX_WIDTH))
                    .text_center()
                    .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                    .text_color(theme.mockup_text_muted)
                    .child(error),
            )
            .child(
                div()
                    .mt(theme.space(SpaceTokens::SM))
                    .flex()
                    .gap(theme.space(SpaceTokens::MD))
                    .child(
                        text_button(theme, "workbench_browser_retry", "refresh", "Try again")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.workbench.browser.reload();
                                this.watch_browser_load(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        text_button(
                            theme,
                            "workbench_browser_error_external",
                            "external",
                            "Open in browser",
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.open_url(&external_url);
                        })),
                    ),
            )
    }

    /// New tabs list what was closed and what was visited this session.
    fn render_new_tab_page(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let browser = &self.workbench.browser;
        let closed: Vec<(usize, String, String)> = browser
            .closed_tabs
            .iter()
            .enumerate()
            .rev()
            .map(|(index, tab)| (index, tab.title.clone(), tab.url.clone()))
            .collect();
        let visited: Vec<(usize, String, String)> = browser
            .visited
            .iter()
            .enumerate()
            .map(|(index, (url, title))| (index, title.clone(), url.clone()))
            .collect();

        let section = |id: &'static str,
                       title: &'static str,
                       icon: &'static str,
                       empty: &'static str,
                       items: Vec<(usize, String, String)>,
                       closed_list: bool| {
            let mut list = div()
                .rounded(px(RadiusTokens::ROW))
                .border_1()
                .border_color(theme.mockup_border)
                .bg(theme.mockup_canvas)
                .overflow_hidden()
                .flex()
                .flex_col();
            let count = items.len();
            for (position, (index, title, url)) in items.into_iter().enumerate() {
                let (host, path) = split_url(&url);
                let label = if title.trim().is_empty() || title == "New tab" {
                    host.clone()
                } else {
                    title
                };
                let group: SharedString = format!("{id}_{index}").into();
                let open_url = url.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("{id}_{index}")))
                        .debug_selector({
                            let selector = format!("{id}_{index}");
                            move || selector.clone()
                        })
                        .group(group.clone())
                        .flex()
                        .items_center()
                        .gap(theme.space(SpaceTokens::XL))
                        .px(theme.space(SpaceTokens::XL))
                        .py(theme.space(SpaceTokens::LG))
                        .when(position > 0, |row| {
                            row.border_t_1().border_color(theme.mockup_border)
                        })
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.mockup_row_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if closed_list {
                                this.workbench.browser.restore_closed_tab(index);
                            } else {
                                this.workbench.browser.open_in_active(&open_url);
                            }
                            this.workbench.input = WorkbenchInput::Terminal;
                            this.watch_browser_load(cx);
                            cx.notify();
                        }))
                        .child(favicon_tile(theme, &host, 22.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                                        .text_color(theme.mockup_text)
                                        .child(label.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                                        .text_color(theme.mockup_text_dim)
                                        .child(format!("{host}{path}")),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}_{index}_forget")))
                                .flex_none()
                                .size(px(22.0))
                                .rounded(px(RadiusTokens::XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme.mockup_text_muted)
                                .opacity(0.0)
                                .group_hover(group, |style| style.opacity(1.0))
                                .hover(|style| style.bg(theme.mockup_pill_hover))
                                .tooltip(crate::ui::pill::text_tooltip(format!("Remove {label}")))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if closed_list {
                                        this.workbench.browser.forget_closed(index);
                                    } else if index < this.workbench.browser.visited.len() {
                                        this.workbench.browser.visited.remove(index);
                                    }
                                    cx.notify();
                                }))
                                .child(icon_svg("x", IconSizeTokens::SM)),
                        ),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(theme.space(SpaceTokens::LG))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.space(SpaceTokens::MD))
                        .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.mockup_text_muted)
                        .child(icon_svg(icon, IconSizeTokens::MD))
                        .child(title),
                )
                .child(if count == 0 {
                    hint_line(theme, empty)
                } else {
                    list
                })
        };

        div()
            .size_full()
            .flex()
            .justify_center()
            .py(theme.space(SpaceTokens::SECTION * 1.5))
            .px(theme.space(SpaceTokens::SECTION))
            .child(
                div()
                    .id("workbench_browser_landing")
                    .debug_selector(|| "workbench_browser_landing".to_string())
                    .w_full()
                    .max_w(px(NEW_TAB_MAX_WIDTH))
                    .max_h_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(theme.space(SpaceTokens::SECTION))
                    .child(section(
                        "workbench_closed",
                        "Recently closed",
                        "x",
                        "Tabs you close show up here.",
                        closed,
                        true,
                    ))
                    .child(section(
                        "workbench_visited",
                        "Recently visited",
                        "history",
                        "Pages you open show up here.",
                        visited,
                        false,
                    )),
            )
    }
}

#[derive(Clone, Copy)]
enum LauncherAction {
    Open(WorkbenchTab),
    Review,
}

enum TabGlyph {
    Icon(&'static str),
    Favicon(String),
}

pub(super) fn wb_icon_button(
    theme: &HermesTheme,
    id: &'static str,
    icon: &'static str,
    pressed: bool,
    enabled: bool,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_none()
        .size(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RadiusTokens::CONTROL))
        .text_color(if pressed {
            theme.mockup_text_bright
        } else {
            theme.mockup_text_muted
        })
        .when(pressed, |button| button.bg(theme.mockup_pill))
        .child(icon_svg(icon, IconSizeTokens::MD));
    if enabled {
        button.cursor_pointer().hover(|style| {
            style
                .bg(theme.mockup_row_hover)
                .text_color(theme.mockup_text)
        })
    } else {
        button.opacity(0.35).cursor_default()
    }
}

fn text_button(
    theme: &HermesTheme,
    id: &'static str,
    icon: &'static str,
    label: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_none()
        .h(px(26.0))
        .flex()
        .items_center()
        .gap(theme.space(SpaceTokens::SM))
        .px(theme.space(SpaceTokens::MD))
        .rounded(px(RadiusTokens::CONTROL))
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .text_color(theme.mockup_text_muted)
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(theme.mockup_row_hover)
                .text_color(theme.mockup_text)
        })
        .child(icon_svg(icon, IconSizeTokens::SM))
        .child(label)
}

pub(super) fn kbd(theme: &HermesTheme, key: impl Into<SharedString>) -> Div {
    let key: SharedString = key.into();
    div()
        .flex_none()
        .px(theme.space(SpaceTokens::SM))
        .rounded(px(RadiusTokens::SM))
        .border_1()
        .border_color(theme.mockup_border_strong)
        .bg(theme.mockup_chip)
        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
        .text_color(theme.mockup_text_muted)
        .child(key)
}

fn hint_line(theme: &HermesTheme, text: &'static str) -> Div {
    div()
        .px(theme.space(SpaceTokens::MD))
        .py(theme.space(SpaceTokens::XS))
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .text_color(theme.mockup_text_dim)
        .child(text)
}

/// Tree color for a git change, like editors show them.
fn git_mark_color(theme: &HermesTheme, kind: crate::git_review::ChangeKind) -> Rgba {
    use crate::git_review::ChangeKind::*;
    match kind {
        Modified | Renamed => theme.warning_amber(),
        Added | Untracked => theme.sage_fg(),
        Deleted | Conflict => theme.rose_fg(),
    }
}

/// The 16 ANSI colors for the current theme, plus the xterm 256-color cube.
struct TerminalPalette {
    ansi: [Rgba; 16],
    foreground: Rgba,
    background: Rgba,
}

impl TerminalPalette {
    fn new(theme: &HermesTheme) -> Self {
        let canvas = theme.mockup_canvas;
        let dark = canvas.r * 0.299 + canvas.g * 0.587 + canvas.b * 0.114 < 0.5;
        let hex = |value: u32| gpui::rgb(value);
        let ansi = if dark {
            [
                0x1d1f21, 0xe06c75, 0x98c379, 0xd7ba7d, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4,
                0x5c6370, 0xff7b86, 0xb5e890, 0xf0d58a, 0x7cc4ff, 0xdc9aef, 0x71d3df, 0xffffff,
            ]
        } else {
            [
                0x2e3436, 0xc0392b, 0x2e7d32, 0x9a6b00, 0x1f5fbf, 0x8e3fa8, 0x00838f, 0xb8bcc2,
                0x6b7178, 0xe0443a, 0x3d9a41, 0xb88100, 0x2f74d8, 0xa452c0, 0x0f9aa6, 0x1d1f21,
            ]
        }
        .map(hex);
        Self {
            ansi,
            foreground: theme.mockup_text,
            background: canvas,
        }
    }

    fn resolve(&self, paint: crate::terminal::Paint) -> Rgba {
        use crate::terminal::Paint;
        match paint {
            Paint::Foreground => self.foreground,
            Paint::Background => self.background,
            Paint::Rgb(r, g, b) => gpui::rgb(u32::from_be_bytes([0, r, g, b])),
            Paint::Indexed(index @ 0..=15) => self.ansi[index as usize],
            Paint::Indexed(index @ 16..=231) => {
                let index = index - 16;
                let level = |value: u8| if value == 0 { 0 } else { 55 + value * 40 };
                let (r, g, b) = (level(index / 36), level(index / 6 % 6), level(index % 6));
                gpui::rgb(u32::from_be_bytes([0, r, g, b]))
            }
            Paint::Indexed(index) => {
                let gray = 8 + (index - 232) * 10;
                gpui::rgb(u32::from_be_bytes([0, gray, gray, gray]))
            }
        }
    }
}

/// One styled run of terminal cells, placed on the cell grid.
fn terminal_run(
    theme: &HermesTheme,
    palette: &TerminalPalette,
    run: &crate::terminal::Run,
    top: Pixels,
    cell_width: Pixels,
    line_height: Pixels,
) -> Div {
    let mut fg = palette.resolve(run.fg);
    if run.dim {
        fg.a *= 0.6;
    }
    let bg = match run.bg {
        crate::terminal::Paint::Background => None,
        paint => Some(palette.resolve(paint)),
    };
    div()
        .absolute()
        .top(top)
        .left(cell_width * run.column as f32)
        .w(cell_width * run.width as f32)
        .h(line_height)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_color(fg)
        .when_some(bg, |run, bg| run.bg(bg))
        .when(run.selected, |run| run.bg(theme.selection_tint()))
        .when(run.bold, |run| run.font_weight(FontWeight::BOLD))
        .when(run.italic, |run| run.italic())
        .when(run.underline, |run| run.underline())
        .when(run.strikeout, |run| run.line_through())
        .child(run.text.clone())
}

fn terminal_cursor(
    theme: &HermesTheme,
    cursor: crate::terminal::CursorPos,
    focused: bool,
    cell_width: Pixels,
    line_height: Pixels,
) -> Div {
    use crate::terminal::CursorKind;
    let color = theme.accent_blue();
    let base = div()
        .absolute()
        .top(line_height * cursor.row as f32)
        .left(cell_width * cursor.column as f32);
    if !focused || cursor.kind == CursorKind::HollowBlock {
        return base
            .w(cell_width)
            .h(line_height)
            .border_1()
            .border_color(color);
    }
    match cursor.kind {
        CursorKind::Beam => base.w(px(2.0)).h(line_height).bg(color),
        CursorKind::Underline => base
            .top(line_height * (cursor.row + 1) as f32 - px(2.0))
            .w(cell_width)
            .h(px(2.0))
            .bg(color),
        _ => base
            .w(cell_width)
            .h(line_height)
            .bg(Rgba { a: 0.55, ..color }),
    }
}

/// Cell under a point relative to the grid's origin, and whether it fell
/// in the cell's right half (selection sides follow it).
fn terminal_cell_at(
    position: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
) -> (usize, usize, bool) {
    let x = f32::from(position.x).max(0.0);
    let y = f32::from(position.y).max(0.0);
    let cell = f32::from(cell_width).max(1.0);
    let column = (x / cell).floor();
    let right = x - column * cell > cell / 2.0;
    let row = (y / f32::from(line_height).max(1.0)).floor();
    (row as usize, column as usize, right)
}

fn error_strip(theme: &HermesTheme, error: String) -> Div {
    div()
        .flex_none()
        .px(theme.space(SpaceTokens::XL))
        .py(theme.space(SpaceTokens::SM))
        .bg(theme.rose_bg)
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .text_color(theme.rose_fg())
        .child(error)
}

/// Letter tile standing in for a site's favicon.
fn favicon_tile(theme: &HermesTheme, host: &str, size: f32) -> Div {
    let palette = [
        theme.accent_blue(),
        theme.sage_fg(),
        theme.warning_amber(),
        theme.rose_fg(),
    ];
    let hash = host
        .bytes()
        .fold(0usize, |acc, byte| acc.wrapping_add(byte as usize));
    let letter = host
        .trim_start_matches("www.")
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('•');
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(if size > 16.0 {
            RadiusTokens::CONTROL
        } else {
            RadiusTokens::XS
        }))
        .bg(palette[hash % palette.len()])
        .flex()
        .items_center()
        .justify_center()
        .text_size(theme.font(size * 0.6))
        .font_weight(FontWeight::BOLD)
        .text_color(theme.mockup_canvas)
        .child(letter.to_string())
}

/// `https://host/path?q` → (`host`, `/path?q`), dropping a bare `/`.
fn split_url(url: &str) -> (String, String) {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    match rest.find('/') {
        Some(slash) => {
            let path = &rest[slash..];
            (
                rest[..slash].to_string(),
                if path == "/" {
                    String::new()
                } else {
                    path.to_string()
                },
            )
        }
        None => (rest.to_string(), String::new()),
    }
}

fn extension_of(name: &str) -> String {
    name.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn file_tint(theme: &HermesTheme, name: &str) -> Rgba {
    match extension_of(name).as_str() {
        "rs" => theme.warning_amber(),
        "md" | "mdx" | "markdown" => theme.accent_blue(),
        "ts" | "tsx" | "js" | "jsx" | "json" => theme.accent_blue(),
        "py" | "sh" | "zsh" => theme.sage_fg(),
        "yml" | "yaml" | "lock" => theme.mockup_text_dim,
        _ => theme.mockup_text_muted,
    }
}

fn language_label(name: &str) -> &'static str {
    match extension_of(name).as_str() {
        "rs" => "Rust",
        "md" | "mdx" | "markdown" => "Markdown",
        "toml" | "lock" => "TOML",
        "json" => "JSON",
        "yml" | "yaml" => "YAML",
        "ts" | "tsx" => "TypeScript",
        "js" | "jsx" => "JavaScript",
        "py" => "Python",
        "sh" | "zsh" | "bash" => "Shell",
        "svg" | "html" | "xml" => "Markup",
        "css" => "CSS",
        _ => "Plain text",
    }
}

/// A focused single-line field: the text with a caret, or the selection
/// highlighted. Text starts at the left edge; only when it overflows does the
/// field scroll, just far enough to keep the caret in view.
pub(super) fn field_text(
    theme: &HermesTheme,
    field: &crate::workbench::LineEdit,
    scroll: &gpui::ScrollHandle,
    placeholder: &'static str,
) -> Div {
    let range = field.selection();
    let caret = || {
        div()
            .flex_none()
            .w(px(crate::theme::BorderTokens::EMPHASIS))
            .h(px(WORKBENCH_CODE_LINE_HEIGHT - 4.0))
            .bg(theme.accent_blue())
    };
    // Zero-width stand-in for the caret while a selection is showing.
    let marker = || div().flex_none().w(px(0.0)).h(px(1.0));
    let piece = |text: &str| div().flex_none().child(text.to_string());
    let row = div()
        .id("workbench_field_scroll")
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .overflow_x_scroll()
        .track_scroll(scroll)
        .whitespace_nowrap()
        .text_color(theme.mockup_text);
    // The child index of the caret (or marker), scrolled into view in
    // prepaint. When everything fits this is a no-op.
    let row = if field.text.is_empty() {
        row.child(caret()).child(
            div()
                .flex_none()
                .text_color(theme.mockup_text_dim)
                .child(placeholder),
        )
    } else {
        let before = &field.text[..range.start];
        let selected = &field.text[range.clone()];
        let after = &field.text[range.end..];
        if selected.is_empty() {
            scroll.scroll_to_item(1);
            row.child(piece(before)).child(caret()).child(piece(after))
        } else {
            let selection = piece(selected)
                .bg(theme.selection_tint())
                .rounded(px(RadiusTokens::XS));
            if field.cursor == range.start {
                scroll.scroll_to_item(1);
                row.child(piece(before))
                    .child(marker())
                    .child(selection)
                    .child(piece(after))
            } else {
                scroll.scroll_to_item(2);
                row.child(piece(before))
                    .child(selection)
                    .child(marker())
                    .child(piece(after))
            }
        }
    };
    div()
        .debug_selector(|| "workbench_field_text".to_string())
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .child(row)
}

/// One viewer line: right-aligned number in the gutter, then the text.
fn code_line(
    theme: &HermesTheme,
    palette: &CodePalette,
    open: &crate::workbench::OpenFile,
    index: usize,
    gutter_digits: usize,
    wrap: bool,
    target: bool,
) -> Div {
    let line = &open.lines[index];
    let tokens = open
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.get(index))
        .filter(|tokens| !tokens.is_empty());
    let text: AnyElement = match tokens {
        Some(tokens) if !line.is_empty() => StyledText::new(line.clone())
            .with_highlights(tokens.iter().filter_map(|(range, kind)| {
                let range = range.start.min(line.len())..range.end.min(line.len());
                (!range.is_empty()).then(|| (range, palette.style(*kind)))
            }))
            .into_any_element(),
        _ => if line.is_empty() {
            " ".to_string()
        } else {
            line.clone()
        }
        .into_any_element(),
    };
    div()
        .flex()
        .when(target, |row| row.bg(theme.selection_tint()))
        .child(
            div()
                .flex_none()
                .pl(theme.space(SpaceTokens::LG))
                .pr(theme.space(SpaceTokens::XL))
                .text_color(if target {
                    theme.mockup_text
                } else {
                    theme.mockup_text_dim
                })
                .child(format!("{:>gutter_digits$}", index + 1)),
        )
        .child(
            div()
                .pr(theme.space(SpaceTokens::XXL))
                .text_color(theme.mockup_text)
                .when(wrap, |text| text.flex_1().min_w_0().whitespace_normal())
                .when(!wrap, |text| text.flex_none().whitespace_nowrap())
                .child(text),
        )
}

/// Syntax colors for the file viewer, tuned for light and dark themes.
#[derive(Clone, Copy)]
pub(super) struct CodePalette {
    comment: Rgba,
    string: Rgba,
    number: Rgba,
    keyword: Rgba,
    function: Rgba,
    kind: Rgba,
    tag: Rgba,
    attribute: Rgba,
}

impl CodePalette {
    pub(super) fn new(theme: &HermesTheme) -> Self {
        let canvas = theme.mockup_canvas;
        let dark = canvas.r * 0.299 + canvas.g * 0.587 + canvas.b * 0.114 < 0.5;
        let hex = gpui::rgb;
        if dark {
            Self {
                comment: theme.mockup_text_dim,
                string: hex(0x98c379),
                number: hex(0xd19a66),
                keyword: hex(0xc678dd),
                function: hex(0x61afef),
                kind: hex(0xe5c07b),
                tag: hex(0xe06c75),
                attribute: hex(0xd19a66),
            }
        } else {
            Self {
                comment: theme.mockup_text_dim,
                string: hex(0x2e7d32),
                number: hex(0xb35c00),
                keyword: hex(0x8e3fa8),
                function: hex(0x1f5fbf),
                kind: hex(0x9a6b00),
                tag: hex(0xc0392b),
                attribute: hex(0xb35c00),
            }
        }
    }

    pub(super) fn style(&self, kind: crate::syntax_highlight::TokenKind) -> HighlightStyle {
        use crate::syntax_highlight::TokenKind;
        let color = match kind {
            TokenKind::Comment => self.comment,
            TokenKind::String => self.string,
            TokenKind::Number | TokenKind::Constant => self.number,
            TokenKind::Keyword => self.keyword,
            TokenKind::Function => self.function,
            TokenKind::Type => self.kind,
            TokenKind::Tag => self.tag,
            TokenKind::Attribute => self.attribute,
        };
        HighlightStyle {
            color: Some(color.into()),
            font_style: (kind == TokenKind::Comment).then_some(FontStyle::Italic),
            ..Default::default()
        }
    }
}

/// Images the viewer can show (GPUI decodes these).
fn is_image_name(name: &str) -> bool {
    matches!(
        extension_of(name).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "svg"
    )
}

fn shell_name() -> String {
    std::env::var("SHELL")
        .ok()
        .and_then(|shell| shell.rsplit('/').next().map(str::to_string))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Terminal".to_string())
}

fn tilde_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && text.starts_with(&home) => {
            format!("~{}", &text[home.len()..])
        }
        _ => text,
    }
}

#[cfg(test)]
mod view_tests {
    use super::{extension_of, language_label, split_url};

    #[test]
    fn urls_split_into_host_and_path() {
        assert_eq!(
            split_url("http://localhost:5173/settings/billing"),
            (
                "localhost:5173".to_string(),
                "/settings/billing".to_string()
            )
        );
        assert_eq!(
            split_url("https://docs.rs/"),
            ("docs.rs".to_string(), String::new())
        );
        assert_eq!(
            split_url("example.com"),
            ("example.com".to_string(), String::new())
        );
    }

    #[test]
    fn languages_and_extensions_come_from_the_name() {
        assert_eq!(language_label("workbench.rs"), "Rust");
        assert_eq!(language_label("Cargo.lock"), "TOML");
        assert_eq!(language_label("LICENSE"), "Plain text");
        assert_eq!(extension_of(".gitignore"), "");
    }
}

/// A chat-tab shortcut the workbench answers while it has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkbenchShortcut {
    Surface(WorkbenchTab),
    NewTab,
    ReopenTab,
    Close,
}
