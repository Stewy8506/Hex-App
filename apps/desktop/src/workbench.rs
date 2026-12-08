//! Right-side workbench state: tabbed Files / Terminal / Browser / Mobile
//! surfaces opened from the sidebar. Rendering and backend wiring live in
//! `chat::workbench`; this module is pure state so it stays testable.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use crate::browser_host::{new_host, BrowserHost};
use crate::terminal::TerminalSession;

/// Narrowest the workbench panel may become.
pub const MIN_WIDTH: f32 = 360.0;
/// Chat keeps at least this much room when the panel is open.
pub const MIN_CHAT_WIDTH: f32 = 360.0;
/// Default share of the viewport used until the divider is dragged once.
pub const DEFAULT_FRACTION: f32 = 0.46;
/// Pages kept on the new-tab page's "Recently visited" list.
pub const MAX_VISITED: usize = 8;
/// File viewer refuses larger files instead of freezing the UI.
pub const MAX_VIEW_BYTES: usize = 1024 * 1024;
/// Closed browser tabs offered on the landing page.
pub const MAX_CLOSED_TABS: usize = 8;
/// Bounds for a dragged file-tree column.
const TREE_MIN_WIDTH: f32 = 140.0;
const TREE_MAX_WIDTH: f32 = 520.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkbenchTab {
    Files,
    Terminal,
    Browser,
    /// Changed files, their diffs, and committing them.
    Review,
    Mobile,
}

impl WorkbenchTab {
    pub const ALL: [Self; 5] = [
        Self::Files,
        Self::Terminal,
        Self::Browser,
        Self::Review,
        Self::Mobile,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Terminal => "Terminal",
            Self::Browser => "Browser",
            Self::Review => "Changes",
            Self::Mobile => "Mobile",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Terminal => "terminal",
            Self::Browser => "browser",
            Self::Review => "git-branch",
            Self::Mobile => "device",
        }
    }

    /// Mobile is listed but disabled until the emulator backend lands.
    pub fn enabled(self) -> bool {
        !matches!(self, Self::Mobile)
    }
}

/// Which workbench text field owns typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkbenchInput {
    Terminal,
    Address,
    /// The Files tree's filter box.
    Filter,
    /// Naming a new or renamed entry inline in the tree.
    TreeEdit,
    /// The viewer's "go to line" box.
    GoToLine,
    /// The browser's find-in-page bar.
    Find,
    /// The Review surface's commit message.
    CommitMessage,
}

/// How far a cursor move or delete reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditUnit {
    Char,
    Word,
    /// To the start or end of the field.
    Line,
}

/// A single-line text field: text, a caret, and an optional selection
/// anchor. Offsets are byte indices on grapheme boundaries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEdit {
    pub text: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
}

impl LineEdit {
    /// Replaces the text with the caret at the end, optionally all selected.
    pub fn set(&mut self, text: &str, select_all: bool) {
        self.text = text.to_string();
        self.cursor = self.text.len();
        self.anchor = select_all.then_some(0).filter(|_| !self.text.is_empty());
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        match self.anchor {
            Some(anchor) if anchor != self.cursor => {
                anchor.min(self.cursor)..anchor.max(self.cursor)
            }
            _ => self.cursor..self.cursor,
        }
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    /// Types or pastes over the selection; line breaks become spaces.
    pub fn insert(&mut self, text: &str) {
        let clean: String = text
            .chars()
            .map(|ch| {
                if ch == '\n' || ch == '\r' || ch == '\t' {
                    ' '
                } else {
                    ch
                }
            })
            .filter(|ch| !ch.is_control())
            .collect();
        let range = self.selection();
        self.text.replace_range(range.clone(), &clean);
        self.cursor = range.start + clean.len();
        self.anchor = None;
    }

    /// Moves the caret; with `select` the selection grows from where it was.
    pub fn move_by(&mut self, unit: EditUnit, forward: bool, select: bool) {
        let range = self.selection();
        let target = if !select && !range.is_empty() && unit == EditUnit::Char {
            // Arrow keys collapse a selection to its edge first.
            if forward {
                range.end
            } else {
                range.start
            }
        } else {
            self.boundary(self.cursor, unit, forward)
        };
        if select {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = target;
    }

    /// Backspace (`forward == false`) or Delete; removes the selection when
    /// there is one.
    pub fn delete(&mut self, unit: EditUnit, forward: bool) {
        let mut range = self.selection();
        if range.is_empty() {
            let other = self.boundary(self.cursor, unit, forward);
            range = self.cursor.min(other)..self.cursor.max(other);
        }
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = None;
    }

    fn boundary(&self, from: usize, unit: EditUnit, forward: bool) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        match unit {
            EditUnit::Line => {
                if forward {
                    self.text.len()
                } else {
                    0
                }
            }
            EditUnit::Char => {
                if forward {
                    self.text[from..]
                        .graphemes(true)
                        .next()
                        .map_or(from, |g| from + g.len())
                } else {
                    self.text[..from]
                        .graphemes(true)
                        .next_back()
                        .map_or(from, |g| from - g.len())
                }
            }
            EditUnit::Word => {
                // Skip separators, then the word (letters, digits, `_`).
                let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
                if forward {
                    let rest = &self.text[from..];
                    let start = rest.find(is_word).unwrap_or(rest.len());
                    let end = rest[start..]
                        .find(|ch: char| !is_word(ch))
                        .map_or(rest.len(), |offset| start + offset);
                    from + end
                } else {
                    let before = &self.text[..from];
                    let end = before.rfind(is_word).map_or(0, |index| {
                        index + before[index..].chars().next().map_or(1, char::len_utf8)
                    });
                    before[..end]
                        .rfind(|ch: char| !is_word(ch))
                        .map_or(0, |index| {
                            index + before[index..].chars().next().map_or(1, char::len_utf8)
                        })
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    pub loading: bool,
    /// Gitignored itself or inside a gitignored directory.
    pub ignored: bool,
    /// Parent folder, shown beside filter matches.
    pub parent: Option<String>,
    /// Being named inline (a rename, or the placeholder for a new entry).
    pub editing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub path: String,
    pub lines: Vec<String>,
    pub truncated: bool,
    pub binary: bool,
    /// What the file looked like on disk when read, to notice later edits.
    pub stamp: Option<FileStamp>,
    /// Index of the longest line, which sizes the unwrapped viewer's width.
    pub longest_line: usize,
    /// Syntax colors per line, filled in after the text first shows.
    pub highlights: Option<std::sync::Arc<Vec<crate::syntax_highlight::LineTokens>>>,
}

/// Variable-height list state for the wrapped code viewer, rebuilt when the
/// open file or its line count changes.
#[derive(Clone)]
pub struct WrappedLines {
    pub path: String,
    pub count: usize,
    pub state: gpui::ListState,
}

impl std::fmt::Debug for WrappedLines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WrappedLines")
            .field("path", &self.path)
            .field("count", &self.count)
            .finish()
    }
}

/// Modified time and size: enough to notice an edit on disk.
pub type FileStamp = (std::time::SystemTime, u64);

/// The file's current stamp, `None` when it is gone or unreadable.
pub fn file_stamp(workspace: &Path, relative: &str) -> Option<FileStamp> {
    let metadata = std::fs::metadata(workspace.join(relative)).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// Resolves a workspace-relative path whose parent folder must already
/// exist inside the workspace (the entry itself may not exist yet).
fn resolve_in_workspace(workspace: &Path, relative: &str) -> Result<std::path::PathBuf, String> {
    let root = workspace
        .canonicalize()
        .map_err(|error| format!("Workspace unavailable: {error}"))?;
    let (parent, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    validate_entry_name(name)?;
    let parent = root
        .join(parent)
        .canonicalize()
        .map_err(|error| format!("Folder unavailable: {error}"))?;
    if !parent.starts_with(&root) {
        return Err("Refusing to touch files outside the workspace.".to_string());
    }
    Ok(parent.join(name))
}

/// Creates an empty file or folder; never replaces an existing entry.
pub fn create_entry(workspace: &Path, relative: &str, is_dir: bool) -> Result<(), String> {
    let target = resolve_in_workspace(workspace, relative)?;
    if target.symlink_metadata().is_ok() {
        return Err(format!("“{relative}” already exists."));
    }
    let result = if is_dir {
        std::fs::create_dir(&target)
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map(|_| ())
    };
    result.map_err(|error| format!("Could not create {relative}: {error}"))
}

/// Renames an entry within its folder and returns its new relative path.
pub fn rename_entry(workspace: &Path, relative: &str, new_name: &str) -> Result<String, String> {
    let new_name = validate_entry_name(new_name)?;
    let from = resolve_in_workspace(workspace, relative)?;
    let parent = relative.rsplit_once('/').map_or("", |(parent, _)| parent);
    let renamed = join_rel(parent, new_name);
    if renamed == relative {
        return Ok(renamed);
    }
    let to = resolve_in_workspace(workspace, &renamed)?;
    // A case-only rename on a case-insensitive disk finds the entry itself.
    let same_entry = renamed.eq_ignore_ascii_case(relative);
    if to.symlink_metadata().is_ok() && !same_entry {
        return Err(format!("“{new_name}” already exists."));
    }
    std::fs::rename(&from, &to).map_err(|error| format!("Could not rename {relative}: {error}"))?;
    Ok(renamed)
}

/// Moves an entry to the system Trash (recoverable, unlike deleting).
pub fn trash_entry(workspace: &Path, relative: &str) -> Result<(), String> {
    let target = resolve_in_workspace(workspace, relative)?;
    trash::delete(&target)
        .map_err(|error| format!("Could not move {relative} to the Trash: {error}"))
}

/// `git status` for the workspace: the workspace's path inside its
/// repository and the changes git reports. `None` outside a repository.
pub fn workspace_git_status(
    workspace: &Path,
) -> Option<(String, Vec<crate::git_review::FileChange>)> {
    let repo = crate::git_checkpoints::repo_root(workspace).ok()?;
    let repo = repo.canonicalize().ok()?;
    let root = workspace.canonicalize().ok()?;
    let prefix = root
        .strip_prefix(&repo)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    let changes = crate::git_review::load_changes(&root).ok()?;
    Some((prefix, changes))
}

#[derive(Debug, Default)]
pub struct FilesPane {
    /// Directory entries keyed by parent path (`""` = workspace root).
    pub dirs: std::collections::HashMap<String, Vec<crate::workspace_files::WorkspaceEntry>>,
    pub expanded: HashSet<String>,
    pub loading_dirs: HashSet<String>,
    pub selected: Option<String>,
    pub recent_files: Vec<String>,
    pub open: Option<OpenFile>,
    pub loading_file: bool,
    pub loaded_workspace: Option<String>,
    pub error: Option<String>,
    /// "preview" or "raw" for markdown files.
    pub markdown_view_raw: bool,
    /// Tree column folded away so the viewer gets the width.
    pub tree_hidden: bool,
    /// Filter typed above the tree.
    pub filter: String,
    /// Every visible workspace file, scanned once the filter is first used.
    pub index: Option<Vec<String>>,
    pub indexing: bool,
    /// Soft-wrap long lines in the raw viewer.
    pub wrap: bool,
    /// Tree column width after a drag; `None` keeps the default.
    pub tree_width: Option<f32>,
    /// Whether the disk refresh loop is running.
    pub watching: bool,
    /// Scroll position of the virtualized tree.
    pub tree_scroll: gpui::UniformListScrollHandle,
    /// Scroll position of the unwrapped code viewer.
    pub code_scroll: gpui::UniformListScrollHandle,
    /// State for the wrapped code viewer.
    pub wrapped: Option<WrappedLines>,
    /// A path to scroll into view in the tree once its row exists.
    pub reveal: Option<String>,
    /// Inline naming in the tree (new file, new folder, rename).
    pub tree_edit: Option<TreeEdit>,
    /// Git status of changed files and of the folders that contain them.
    pub git_marks: std::collections::HashMap<String, crate::git_review::ChangeKind>,
    /// Line picked with "go to line", highlighted in the viewer.
    pub target_line: Option<usize>,
}

/// What the inline tree editor is naming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeEdit {
    Rename(String),
    NewFile(String),
    NewFolder(String),
}

impl TreeEdit {
    /// Folder the new or renamed entry lives in (`""` = workspace root).
    pub fn parent(&self) -> &str {
        match self {
            Self::Rename(path) => path.rsplit_once('/').map_or("", |(parent, _)| parent),
            Self::NewFile(dir) | Self::NewFolder(dir) => dir,
        }
    }
}

/// Joins a folder and a name into a workspace-relative path.
pub fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Checks a name typed in the tree: one path segment, nothing special.
pub fn validate_entry_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Type a name.".to_string());
    }
    if name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(format!("“{name}” isn't a valid name."));
    }
    Ok(name)
}

/// Ranks a git change so folders show their most important child.
fn mark_rank(kind: crate::git_review::ChangeKind) -> u8 {
    use crate::git_review::ChangeKind::*;
    match kind {
        Conflict => 5,
        Modified | Renamed => 4,
        Deleted => 3,
        Added => 2,
        Untracked => 1,
    }
}

impl FilesPane {
    pub fn set_dir_entries(
        &mut self,
        dir: String,
        entries: Vec<crate::workspace_files::WorkspaceEntry>,
    ) {
        self.loading_dirs.remove(&dir);
        self.dirs.insert(dir, entries);
        self.error = None;
    }

    /// The root plus every expanded folder already listed: what the refresh
    /// loop re-reads.
    pub fn dirs_to_refresh(&self) -> Vec<String> {
        let mut dirs: Vec<String> = std::iter::once(String::new())
            .chain(self.expanded.iter().cloned())
            .filter(|dir| self.dirs.contains_key(dir))
            .collect();
        dirs.sort();
        dirs
    }

    /// Applies fresh listings; folders that vanished are dropped. Returns
    /// whether the tree changed (which also invalidates the filter index).
    pub fn apply_refresh(
        &mut self,
        listings: Vec<(
            String,
            Result<Vec<crate::workspace_files::WorkspaceEntry>, String>,
        )>,
    ) -> bool {
        let mut changed = false;
        for (dir, listing) in listings {
            match listing {
                Ok(entries) => {
                    if self.dirs.get(&dir) != Some(&entries) {
                        self.dirs.insert(dir, entries);
                        changed = true;
                    }
                }
                Err(_) if !dir.is_empty() => {
                    self.dirs.remove(&dir);
                    self.expanded.remove(&dir);
                    changed = true;
                }
                Err(_) => {}
            }
        }
        if changed {
            self.index = None;
        }
        changed
    }

    pub fn mark_dir_loading(&mut self, dir: &str) {
        self.loading_dirs.insert(dir.to_string());
    }

    pub fn dir_loaded(&self, dir: &str) -> bool {
        self.dirs.contains_key(dir)
    }

    pub fn is_dir_loading(&self, dir: &str) -> bool {
        self.loading_dirs.contains(dir)
    }

    /// Depth-first visible rows honoring expanded directories.
    pub fn rows(&self) -> Vec<FileTreeRow> {
        let mut rows = Vec::new();
        self.push_rows("", 0, false, &mut rows);
        rows
    }

    fn push_rows(
        &self,
        parent: &str,
        depth: usize,
        parent_ignored: bool,
        rows: &mut Vec<FileTreeRow>,
    ) {
        if let Some(TreeEdit::NewFile(dir) | TreeEdit::NewFolder(dir)) = &self.tree_edit {
            if dir == parent {
                rows.push(FileTreeRow {
                    path: join_rel(parent, "\u{0}new"),
                    name: String::new(),
                    depth,
                    is_dir: matches!(self.tree_edit, Some(TreeEdit::NewFolder(_))),
                    expanded: false,
                    loading: false,
                    ignored: parent_ignored,
                    parent: None,
                    editing: true,
                });
            }
        }
        let Some(children) = self.dirs.get(parent) else {
            return;
        };
        for entry in children {
            let expanded = entry.is_dir && self.expanded.contains(&entry.path);
            let loading = entry.is_dir && self.loading_dirs.contains(&entry.path);
            let ignored = parent_ignored || entry.ignored;
            rows.push(FileTreeRow {
                path: entry.path.clone(),
                name: entry.name.clone(),
                depth,
                is_dir: entry.is_dir,
                expanded,
                loading,
                ignored,
                parent: None,
                editing: self.tree_edit == Some(TreeEdit::Rename(entry.path.clone())),
            });
            if expanded {
                self.push_rows(&entry.path, depth + 1, ignored, rows);
            }
        }
    }

    /// Files fuzzy-matching the filter, best first, as a flat list: the
    /// workspace index (gitignored folders are not indexed) plus every
    /// loaded folder, so files inside an opened ignored folder are found too.
    pub fn filtered_rows(&self) -> Vec<FileTreeRow> {
        const LIMIT: usize = 200;
        let query = self.filter.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let mut paths: std::collections::BTreeSet<&String> = self
            .dirs
            .values()
            .flatten()
            .filter(|entry| !entry.is_dir)
            .map(|entry| &entry.path)
            .collect();
        paths.extend(self.index.iter().flatten());
        let paths: Vec<String> = paths.into_iter().cloned().collect();
        crate::workspace_files::rank(&paths, query, LIMIT)
            .into_iter()
            .map(|path| {
                let (parent, name) = match path.rsplit_once('/') {
                    Some((parent, name)) => (Some(parent.to_string()), name.to_string()),
                    None => (None, path.clone()),
                };
                FileTreeRow {
                    ignored: self.path_ignored(&path),
                    path,
                    name,
                    depth: 0,
                    is_dir: false,
                    expanded: false,
                    loading: false,
                    parent,
                    editing: false,
                }
            })
            .collect()
    }

    /// What the tree shows now: filter matches, or the expanded tree.
    pub fn visible_rows(&self) -> Vec<FileTreeRow> {
        if self.filter.trim().is_empty() {
            self.rows()
        } else {
            self.filtered_rows()
        }
    }

    /// Moves the selection by `delta` rows (clamped). Returns its new index.
    pub fn move_selection(&mut self, delta: isize) -> Option<usize> {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return None;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|selected| rows.iter().position(|row| &row.path == selected));
        let index = match current {
            Some(index) => (index as isize + delta).clamp(0, rows.len() as isize - 1) as usize,
            None if delta < 0 => rows.len() - 1,
            None => 0,
        };
        self.selected = Some(rows[index].path.clone());
        Some(index)
    }

    /// Left arrow: collapse the selected folder, else select its parent.
    pub fn collapse_or_select_parent(&mut self) -> Option<usize> {
        let selected = self.selected.clone()?;
        if self.expanded.remove(&selected) {
            return self
                .visible_rows()
                .iter()
                .position(|row| row.path == selected);
        }
        let (parent, _) = selected.rsplit_once('/')?;
        let parent = parent.to_string();
        let index = self
            .visible_rows()
            .iter()
            .position(|row| row.path == parent)?;
        self.selected = Some(parent);
        Some(index)
    }

    /// Records `git status` for the tree. `changes` are relative to the
    /// repository root; `prefix` is the workspace's path inside it.
    pub fn apply_git_status(
        &mut self,
        prefix: &str,
        changes: Vec<crate::git_review::FileChange>,
    ) -> bool {
        let mut marks = std::collections::HashMap::new();
        for change in changes {
            let path = change.path.trim_end_matches('/');
            let relative = if prefix.is_empty() {
                path
            } else {
                match path
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_prefix('/'))
                {
                    Some(rest) => rest,
                    None => continue,
                }
            };
            let mut upsert = |key: &str| {
                let slot = marks.entry(key.to_string()).or_insert(change.kind);
                if mark_rank(change.kind) > mark_rank(*slot) {
                    *slot = change.kind;
                }
            };
            upsert(relative);
            let mut folder = relative;
            while let Some((parent, _)) = folder.rsplit_once('/') {
                upsert(parent);
                folder = parent;
            }
        }
        let changed = marks != self.git_marks;
        self.git_marks = marks;
        changed
    }

    /// Whether a loaded entry on the path is gitignored.
    pub fn path_ignored(&self, path: &str) -> bool {
        let mut prefix = String::new();
        for part in path.split('/') {
            let parent = prefix.clone();
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let ignored = self
                .dirs
                .get(&parent)
                .and_then(|entries| entries.iter().find(|entry| entry.path == prefix))
                .is_some_and(|entry| entry.ignored);
            if ignored {
                return true;
            }
        }
        false
    }

    /// Returns true when the directory was just expanded and needs loading.
    /// Applies the saved tree layout for `workspace`; returns the folders to
    /// list again.
    pub fn restore_layout(
        &mut self,
        saved: &crate::preferences::SavedWorkbench,
        workspace: &str,
    ) -> Vec<String> {
        self.tree_width = saved
            .tree_width
            .map(|width| (width as f32).clamp(140.0, 520.0));
        self.tree_hidden = saved.tree_hidden;
        self.wrap = saved.wrap;
        let folders = saved.expanded.get(workspace).cloned().unwrap_or_default();
        self.expanded.extend(folders.iter().cloned());
        folders
    }

    pub fn toggle_directory(&mut self, path: &str) -> bool {
        if self.expanded.remove(path) {
            return false;
        }
        self.expanded.insert(path.to_string());
        !self.dir_loaded(path)
    }

    pub fn is_expanded(&self, path: &str) -> bool {
        self.expanded.contains(path)
    }
}

/// Resolve a file link relative to an open file's directory.
pub fn resolve_relative_path(base_dir: &str, target: &str) -> String {
    let target = target.trim();
    if target.is_empty() {
        return target.to_string();
    }
    // absolute-ish or workspace-root links: keep as-is when they don't start with ./
    if target.starts_with('/') {
        return target.trim_start_matches('/').to_string();
    }
    let base = std::path::Path::new(base_dir);
    let joined = if base.as_os_str().is_empty() {
        std::path::PathBuf::from(target)
    } else {
        base.join(target)
    };
    // normalize . and ..
    let mut parts: Vec<std::path::Component<'_>> = Vec::new();
    for comp in joined.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    let mut out = std::path::PathBuf::new();
    for p in parts {
        out.push(p.as_os_str());
    }
    out.to_string_lossy().replace('\\', "/")
}

/// Reads a workspace file for the viewer, enforcing path and size limits.
pub fn read_workspace_file(workspace: &Path, relative: &str) -> Result<OpenFile, String> {
    let root = workspace
        .canonicalize()
        .map_err(|error| format!("Workspace unavailable: {error}"))?;
    let target = root
        .join(relative)
        .canonicalize()
        .map_err(|error| format!("Could not open {relative}: {error}"))?;
    if !target.starts_with(&root) {
        return Err("Refusing to read outside the workspace.".to_string());
    }
    let metadata = std::fs::metadata(&target)
        .map_err(|error| format!("Could not read {relative}: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{relative} is not a file."));
    }
    let bytes =
        std::fs::read(&target).map_err(|error| format!("Could not read {relative}: {error}"))?;
    let truncated = bytes.len() > MAX_VIEW_BYTES;
    let bytes = &bytes[..bytes.len().min(MAX_VIEW_BYTES)];
    let binary = bytes.contains(&0);
    let lines = if binary {
        Vec::new()
    } else {
        String::from_utf8_lossy(bytes)
            .lines()
            .map(str::to_string)
            .collect()
    };
    let longest_line = lines
        .iter()
        .enumerate()
        .max_by_key(|(_, line)| line.chars().count())
        .map_or(0, |(index, _)| index);
    Ok(OpenFile {
        path: relative.to_string(),
        lines,
        truncated,
        binary,
        stamp: metadata.modified().ok().map(|time| (time, metadata.len())),
        longest_line,
        highlights: None,
    })
}

/// What a confirm bar is asking before it kills a running program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalAction {
    Restart,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalConfirm {
    pub action: TerminalAction,
    /// The foreground program that would be killed.
    pub process: String,
}

#[derive(Default)]
pub struct TerminalPane {
    pub session: Option<TerminalSession>,
    pub starting: bool,
    pub error: Option<String>,
    /// Screen bounds of the cell grid in the last frame; sizes the PTY and
    /// maps mouse positions to cells.
    pub grid_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// Sub-line remainder of trackpad scrolling.
    pub scroll_remainder: f32,
    /// A mouse drag is extending the selection.
    pub selecting: bool,
    /// Restart/Close is waiting for the user because a program is running.
    pub confirm: Option<TerminalConfirm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserTabState {
    pub url: String,
    pub title: String,
    pub history: Vec<String>,
    pub index: usize,
    pub loading: bool,
    /// Load progress in percent while `loading`.
    pub progress: u8,
    /// Why the page failed to load; the error page replaces the web view.
    pub load_error: Option<String>,
    /// Which native web view shows this tab (see `BrowserHost::activate`).
    pub id: u64,
    /// Page zoom in percent.
    pub zoom: u16,
}

impl Default for BrowserTabState {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: "New tab".to_string(),
            history: Vec::new(),
            index: 0,
            loading: false,
            progress: 0,
            load_error: None,
            id: 0,
            zoom: 100,
        }
    }
}

/// Zoom steps, as browsers offer them.
pub const ZOOM_STEPS: [u16; 13] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];

/// The next zoom step up or down from `zoom`.
pub fn step_zoom(zoom: u16, larger: bool) -> u16 {
    if larger {
        ZOOM_STEPS
            .into_iter()
            .find(|step| *step > zoom)
            .unwrap_or(zoom)
    } else {
        ZOOM_STEPS
            .into_iter()
            .rev()
            .find(|step| *step < zoom)
            .unwrap_or(zoom)
    }
}

/// Find-in-page state for the active tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindState {
    pub query: String,
    /// Matches in the page, once counted.
    pub total: Option<usize>,
    /// 1-based position of the selected match (0 when none).
    pub index: usize,
    /// Whether WebKit found the last step's match.
    pub found: Option<bool>,
}

impl BrowserTabState {
    pub fn navigate_to(&mut self, url: String) {
        if url.is_empty() {
            return;
        }
        self.history.truncate(self.index + 1);
        if self.history.last() != Some(&url) {
            self.history.push(url.clone());
        }
        self.index = self.history.len().saturating_sub(1);
        self.url = url;
        self.loading = true;
    }

    /// Records a URL the web view reached on its own. Matching the previous or
    /// next history entry means the view went back or forward (swipe, page
    /// script); during a load it is a redirect and replaces the entry;
    /// anything else is a new page.
    pub fn adopt_url(&mut self, url: String) {
        if self.loading && !self.history.is_empty() {
            self.history[self.index] = url.clone();
            self.history.truncate(self.index + 1);
            self.url = url;
        } else if self.index > 0 && self.history.get(self.index - 1) == Some(&url) {
            self.index -= 1;
            self.url = url;
        } else if self.history.get(self.index + 1) == Some(&url) {
            self.index += 1;
            self.url = url;
        } else {
            self.navigate_to(url);
        }
    }

    pub fn back(&mut self) -> Option<String> {
        if self.index == 0 {
            return None;
        }
        self.index -= 1;
        self.url = self.history[self.index].clone();
        Some(self.url.clone())
    }

    pub fn forward(&mut self) -> Option<String> {
        if self.index + 1 >= self.history.len() {
            return None;
        }
        self.index += 1;
        self.url = self.history[self.index].clone();
        Some(self.url.clone())
    }

    pub fn can_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.history.len()
    }
}

/// Shared browser model plus the platform webview host.
pub struct BrowserPane {
    pub tabs: Vec<BrowserTabState>,
    pub active: usize,
    pub address: String,
    pub error: Option<String>,
    pub host: Rc<RefCell<Box<dyn BrowserHost>>>,
    /// Set by the prepaint listener so render-time code knows the surface is visible.
    pub visible: Rc<Cell<bool>>,
    /// Recently closed tabs, newest last, offered on the new-tab landing page.
    pub closed_tabs: Vec<BrowserTabState>,
    /// Pages opened this session, newest first, for the new-tab page.
    pub visited: Vec<(String, String)>,
    /// Bumped on every navigation the app starts.
    pub load_generation: u64,
    /// Whether the host sync loop is running.
    pub syncing: bool,
    /// Width of the window's right edge the native page covers (0 when
    /// hidden), so toasts can sit beside it instead of underneath.
    pub covered_right: Rc<Cell<f32>>,
    /// The web view's URL just before the app asked it to load another page,
    /// with the polls since. Until the view moves on, reports of this URL are
    /// stale and must not be recorded as a link click.
    stale_url: Option<(String, u8)>,
    /// Hands out tab ids (0 is never used).
    next_tab_id: u64,
    /// The find bar, when open.
    pub find: Option<FindState>,
}

/// Polls a stale URL is ignored for before it is trusted again.
const STALE_URL_POLLS: u8 = 12;

impl BrowserPane {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            address: String::new(),
            error: None,
            host: Rc::new(RefCell::new(new_host())),
            visible: Rc::new(Cell::new(false)),
            closed_tabs: Vec::new(),
            visited: Vec::new(),
            load_generation: 0,
            next_tab_id: 0,
            find: None,
            syncing: false,
            covered_right: Rc::new(Cell::new(0.0)),
            stale_url: None,
        }
    }

    pub fn active_tab(&self) -> Option<&BrowserTabState> {
        self.tabs.get(self.active)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut BrowserTabState> {
        self.tabs.get_mut(self.active)
    }

    pub fn new_tab(&mut self) {
        let tab = BrowserTabState {
            id: self.issue_tab_id(),
            ..BrowserTabState::default()
        };
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.address.clear();
        self.show_active();
    }

    fn issue_tab_id(&mut self) -> u64 {
        self.next_tab_id += 1;
        self.next_tab_id
    }

    pub fn close_active_tab(&mut self) {
        self.close_tab(self.active);
    }

    /// Closes one tab; the last one leaves the list empty.
    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let closed = self.tabs.remove(index);
        self.host.borrow_mut().discard(closed.id);
        if !closed.url.is_empty() {
            self.remember_closed(closed);
        }
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.address = self
            .active_tab()
            .map(|tab| tab.url.clone())
            .unwrap_or_default();
        self.show_active();
    }

    /// Makes a tab current and points the shared web view at it.
    pub fn select_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = index;
        self.address = self.tabs[index].url.clone();
        self.show_active();
    }

    /// Shows the active tab's own web view; a tab without a live one (new,
    /// restored, or evicted for memory) loads its page again.
    fn show_active(&mut self) {
        self.close_find();
        let Some((id, url, zoom)) = self
            .active_tab()
            .map(|tab| (tab.id, tab.url.clone(), tab.zoom))
        else {
            return;
        };
        let warm = self.host.borrow_mut().activate(id);
        self.host.borrow_mut().set_zoom(f32::from(zoom) / 100.0);
        if warm {
            self.stale_url = None;
        } else if !url.is_empty() {
            let _ = self.load_in_host(&url);
        }
    }

    /// Zooms the active page a step in (`Some(true)`), out, or back to 100%.
    pub fn zoom(&mut self, larger: Option<bool>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        tab.zoom = match larger {
            Some(larger) => step_zoom(tab.zoom, larger),
            None => 100,
        };
        let zoom = f32::from(tab.zoom) / 100.0;
        self.host.borrow_mut().set_zoom(zoom);
    }

    pub fn open_find(&mut self) {
        if self.find.is_none() {
            self.find = Some(FindState::default());
        }
    }

    /// Searches the page as the query is typed; the first match is selected.
    pub fn set_find_query(&mut self, query: &str) {
        let find = self.find.get_or_insert_with(FindState::default);
        if find.query == query {
            return;
        }
        *find = FindState {
            query: query.to_string(),
            ..FindState::default()
        };
        self.host.borrow_mut().find(query, false, true);
    }

    /// Enter / ⇧Enter in the find bar: the next or previous match.
    pub fn find_step(&mut self, backwards: bool) {
        let Some(find) = self.find.as_mut().filter(|find| !find.query.is_empty()) else {
            return;
        };
        if let Some(total) = find.total.filter(|total| *total > 0) {
            find.index = match (backwards, find.index) {
                (false, index) => index % total + 1,
                (true, 0 | 1) => total,
                (true, index) => index - 1,
            };
        }
        let query = find.query.clone();
        self.host.borrow_mut().find(&query, backwards, false);
    }

    pub fn close_find(&mut self) {
        if self.find.take().is_some() {
            self.host.borrow_mut().find("", false, false);
        }
    }

    /// Reopens saved tabs; only the active one loads now, the rest when picked.
    pub fn restore_tabs(&mut self, saved: &[crate::preferences::SavedBrowserTab], active: usize) {
        for tab in saved.iter().filter(|tab| !tab.url.trim().is_empty()) {
            let restored = BrowserTabState {
                url: tab.url.clone(),
                title: if tab.title.trim().is_empty() {
                    tab.url.clone()
                } else {
                    tab.title.clone()
                },
                history: vec![tab.url.clone()],
                index: 0,
                id: self.issue_tab_id(),
                zoom: if ZOOM_STEPS.contains(&tab.zoom) {
                    tab.zoom
                } else {
                    100
                },
                ..BrowserTabState::default()
            };
            self.tabs.push(restored);
        }
        if self.tabs.is_empty() {
            return;
        }
        self.active = active.min(self.tabs.len() - 1);
        self.address = self.tabs[self.active].url.clone();
        self.show_active();
    }

    /// Records a finished page load for the new-tab page.
    pub fn remember_visit(&mut self, url: &str, title: &str) {
        if url.is_empty() {
            return;
        }
        self.visited.retain(|(seen, _)| seen != url);
        self.visited.insert(0, (url.to_string(), title.to_string()));
        self.visited.truncate(MAX_VISITED);
    }

    /// Forgets one entry on the new-tab page.
    pub fn forget_closed(&mut self, index: usize) {
        if index < self.closed_tabs.len() {
            self.closed_tabs.remove(index);
        }
    }

    fn remember_closed(&mut self, tab: BrowserTabState) {
        self.closed_tabs.push(tab);
        if self.closed_tabs.len() > MAX_CLOSED_TABS {
            self.closed_tabs.remove(0);
        }
    }

    /// Reopens a tab from the recently-closed list.
    pub fn restore_closed_tab(&mut self, index: usize) {
        if index >= self.closed_tabs.len() {
            return;
        }
        let tab = self.closed_tabs.remove(index);
        self.address = tab.url.clone();
        // Reuse an empty "New tab" in place, like a browser does.
        if self
            .active_tab()
            .is_some_and(|active| active.url.is_empty())
        {
            let blank = self.tabs[self.active].id;
            self.host.borrow_mut().discard(blank);
            self.tabs[self.active] = tab;
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.show_active();
    }

    /// Opens a visited page from the new-tab page in the current tab.
    pub fn open_in_active(&mut self, url: &str) {
        if self.tabs.is_empty() {
            self.new_tab();
        }
        self.navigate(url);
    }

    /// Normalizes the address box and navigates the shared model + host.
    pub fn navigate(&mut self, input: &str) {
        let url = normalize_address(input);
        if url.is_empty() {
            return;
        }
        self.error = None;
        self.address = url.clone();
        self.load_generation += 1;
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.navigate_to(url.clone());
        }
        if let Err(error) = self.load_in_host(&url) {
            self.error = Some(error);
        }
    }

    /// Loads `url` in the shared web view, remembering what it showed before so
    /// the sync loop does not mistake the old page for a link click.
    fn load_in_host(&mut self, url: &str) -> Result<(), String> {
        let previous = self.host.borrow().current_url();
        self.stale_url = previous.filter(|previous| previous != url).map(|p| (p, 0));
        self.host.borrow_mut().navigate(url)
    }

    /// Pulls title, URL and loading state from the web view so link clicks,
    /// redirects, in-page navigation and the view's own back/forward show up
    /// in the tab and the address bar. Returns whether anything changed.
    pub fn sync_from_host(&mut self, editing: bool) -> bool {
        // Links that asked for a new window open as tabs, newest in front.
        let new_tabs = self.host.borrow_mut().take_new_tab_urls();
        let mut opened = !new_tabs.is_empty();
        let find_update = self.host.borrow_mut().take_find_update();
        if let (Some(update), Some(find)) = (find_update, self.find.as_mut()) {
            if let Some(total) = update.total {
                find.total = Some(total);
                if find.index == 0 && total > 0 {
                    find.index = 1;
                }
            }
            if update.found.is_some() {
                find.found = update.found;
            }
            opened = true;
        }
        for url in new_tabs {
            self.new_tab();
            self.navigate(&url);
        }
        let (loading, title, url, progress, load_error) = {
            let host = self.host.borrow();
            (
                host.is_loading(),
                host.page_title(),
                host.current_url(),
                host.progress(),
                host.load_error(),
            )
        };
        let url = url.filter(|url| !url.is_empty() && url != "about:blank");
        if load_error.is_none() {
            if let Some((stale, polls)) = self.stale_url.as_mut() {
                *polls += 1;
                let still_stale = url.as_ref().is_none_or(|url| url == stale);
                if still_stale && *polls < STALE_URL_POLLS {
                    return opened;
                }
            }
        }
        self.stale_url = None;
        // A blank tab shows the new-tab page over whatever the view last held.
        let Some(tab) = self
            .tabs
            .get_mut(self.active)
            .filter(|tab| !tab.url.is_empty())
        else {
            return opened;
        };
        let before = (
            tab.url.clone(),
            tab.title.clone(),
            tab.loading,
            tab.load_error.clone(),
            tab.progress,
        );
        // A failed load leaves the view on the previous page; the tab keeps
        // the address that failed so "Try again" retries it.
        if load_error.is_none() {
            if let Some(url) = url.filter(|url| *url != tab.url) {
                tab.adopt_url(url);
            }
            if let Some(title) = title {
                tab.title = title;
            }
        }
        let finished = tab.loading && !loading && load_error.is_none();
        tab.loading = loading && load_error.is_none();
        tab.progress = if tab.loading {
            (progress.clamp(0.05, 1.0) * 100.0).round() as u8
        } else {
            0
        };
        tab.load_error = load_error;
        let after = (
            tab.url.clone(),
            tab.title.clone(),
            tab.loading,
            tab.load_error.clone(),
            tab.progress,
        );
        let changed = before != after;
        let (url, title) = (tab.url.clone(), tab.title.clone());
        if !editing && self.address != url {
            self.address = url.clone();
        }
        if finished {
            self.remember_visit(&url, &title);
        }
        opened || changed || finished
    }

    pub fn go_back(&mut self) {
        if let Some(url) = self
            .tabs
            .get_mut(self.active)
            .and_then(BrowserTabState::back)
        {
            self.address = url.clone();
            let _ = self.load_in_host(&url);
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(url) = self
            .tabs
            .get_mut(self.active)
            .and_then(BrowserTabState::forward)
        {
            self.address = url.clone();
            let _ = self.load_in_host(&url);
        }
    }

    /// Reloads the page; after a failed load the view still shows the
    /// previous page, so the failed address is requested again instead.
    pub fn reload(&mut self) {
        self.load_generation += 1;
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        tab.loading = true;
        if tab.load_error.take().is_some() {
            let url = tab.url.clone();
            if let Err(error) = self.load_in_host(&url) {
                self.error = Some(error);
            }
        } else {
            self.host.borrow_mut().reload();
        }
    }
}

impl Default for BrowserPane {
    fn default() -> Self {
        Self::new()
    }
}

/// Turns a typed address into an http(s) URL.
pub fn normalize_address(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((scheme, _)) = trimmed.split_once("://") {
        return match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => trimmed.to_string(),
            _ => String::new(),
        };
    }
    if trimmed.starts_with("localhost")
        || trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    }
}

/// Right-side workbench panel state.
pub struct WorkbenchState {
    pub open: bool,
    /// Last surface shown. With no surfaces open the panel shows the launcher.
    pub tab: WorkbenchTab,
    pub files_open: bool,
    pub terminal_open: bool,
    /// Panel takes the whole row and the chat card hides.
    pub maximized: bool,
    /// The "+" surface menu is showing.
    pub menu_open: bool,
    pub input: WorkbenchInput,
    /// The address bar or filter box being edited (see `input`).
    pub field: LineEdit,
    /// Horizontal scroll of `field`: it stays at the start until the text
    /// overflows, then follows the caret.
    pub field_scroll: gpui::ScrollHandle,
    /// The Review surface is open (it has a tab).
    pub review_open: bool,
    pub review: crate::review::ReviewState,
    /// Live share of the window width after a resize; `None` until the
    /// divider is dragged, then it scales with the window.
    pub share: Option<f32>,
    /// Width left of the chat (rail and navigation drawer) at the last render,
    /// so the chat keeps its minimum beside both side panels.
    pub reserved_left: f32,
    resize: Option<(f32, f32)>,
    /// Pointer x and tree width when a tree-divider drag began.
    tree_resize: Option<(f32, f32)>,
    pub files: FilesPane,
    pub terminal: TerminalPane,
    pub browser: BrowserPane,
}

impl Default for WorkbenchState {
    fn default() -> Self {
        Self {
            open: false,
            tab: WorkbenchTab::Files,
            files_open: true,
            terminal_open: false,
            maximized: false,
            menu_open: false,
            input: WorkbenchInput::Terminal,
            field: LineEdit::default(),
            field_scroll: gpui::ScrollHandle::new(),
            review_open: false,
            review: crate::review::ReviewState::default(),
            share: None,
            reserved_left: 0.0,
            resize: None,
            tree_resize: None,
            files: FilesPane::default(),
            terminal: TerminalPane::default(),
            browser: BrowserPane::default(),
        }
    }
}

/// Folders remembered per workspace, and workspaces remembered.
const MAX_SAVED_FOLDERS: usize = 200;
const MAX_SAVED_WORKSPACES: usize = 24;

impl WorkbenchState {
    /// Writes what should survive a relaunch into `saved`. The Files layout
    /// is only taken once the tree for `workspace` has loaded, so a session
    /// that never opened Files keeps the saved one.
    pub fn save_into(&self, saved: &mut crate::preferences::SavedWorkbench, workspace: &str) {
        saved.surface = Some(
            match self.tab {
                WorkbenchTab::Files | WorkbenchTab::Review => "files",
                WorkbenchTab::Terminal => "terminal",
                WorkbenchTab::Browser | WorkbenchTab::Mobile => "browser",
            }
            .to_string(),
        );
        saved.files_open = self.files_open;
        saved.terminal_open = self.terminal_open;
        saved.maximized = self.maximized;
        saved.browser_tabs = self
            .browser
            .tabs
            .iter()
            .filter(|tab| !tab.url.is_empty())
            .map(|tab| crate::preferences::SavedBrowserTab {
                url: tab.url.clone(),
                title: tab.title.clone(),
                zoom: tab.zoom,
            })
            .collect();
        let blanks_before = self
            .browser
            .tabs
            .iter()
            .take(self.browser.active)
            .filter(|tab| tab.url.is_empty())
            .count();
        saved.browser_active = self
            .browser
            .active
            .saturating_sub(blanks_before)
            .min(saved.browser_tabs.len().saturating_sub(1));
        if self.files.loaded_workspace.as_deref() == Some(workspace) {
            saved.tree_width = self.files.tree_width.map(|width| width.round() as u32);
            saved.tree_hidden = self.files.tree_hidden;
            saved.wrap = self.files.wrap;
            let mut expanded: Vec<String> = self.files.expanded.iter().cloned().collect();
            expanded.sort();
            expanded.truncate(MAX_SAVED_FOLDERS);
            if expanded.is_empty() {
                saved.expanded.remove(workspace);
            } else {
                saved.expanded.insert(workspace.to_string(), expanded);
            }
            while saved.expanded.len() > MAX_SAVED_WORKSPACES {
                let Some(other) = saved
                    .expanded
                    .keys()
                    .find(|key| key.as_str() != workspace)
                    .cloned()
                else {
                    break;
                };
                saved.expanded.remove(&other);
            }
        }
    }

    /// Restores surfaces and browser tabs from a previous launch. Pages
    /// load when the browser is shown; the panel itself starts closed.
    pub fn restore(&mut self, saved: &crate::preferences::SavedWorkbench) {
        self.files_open = saved.files_open;
        self.terminal_open = saved.terminal_open;
        self.maximized = saved.maximized;
        self.tab = match saved.surface.as_deref() {
            Some("terminal") => WorkbenchTab::Terminal,
            Some("browser") => WorkbenchTab::Browser,
            _ => WorkbenchTab::Files,
        };
        self.browser
            .restore_tabs(&saved.browser_tabs, saved.browser_active);
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn open_tab(&mut self, tab: WorkbenchTab) {
        if !tab.enabled() {
            return;
        }
        self.open = true;
        self.tab = tab;
        self.menu_open = false;
        match tab {
            WorkbenchTab::Files => self.files_open = true,
            WorkbenchTab::Terminal => self.terminal_open = true,
            WorkbenchTab::Browser => {
                if self.browser.tabs.is_empty() {
                    self.browser.new_tab();
                }
            }
            WorkbenchTab::Review => self.review_open = true,
            WorkbenchTab::Mobile => {}
        }
        // A blank browser tab starts in the address bar; a loaded page does not.
        let blank_page = self
            .browser
            .tabs
            .get(self.browser.active)
            .is_none_or(|tab| tab.url.is_empty());
        self.begin_edit(match tab {
            WorkbenchTab::Browser if blank_page => WorkbenchInput::Address,
            _ => WorkbenchInput::Terminal,
        });
        if tab != WorkbenchTab::Browser {
            self.hide_browser();
        }
    }

    /// Puts the caret in the address bar (all selected, like a browser) or
    /// at the end of the filter; `Terminal` leaves both fields.
    pub fn begin_edit(&mut self, input: WorkbenchInput) {
        self.input = input;
        self.field_scroll.set_offset(gpui::Point::default());
        match input {
            WorkbenchInput::Address => self.field.set(&self.browser.address, true),
            WorkbenchInput::Filter => self.field.set(&self.files.filter, false),
            WorkbenchInput::GoToLine => self.field.set("", false),
            WorkbenchInput::Find => {
                self.browser.open_find();
                let query = self
                    .browser
                    .find
                    .as_ref()
                    .map(|find| find.query.clone())
                    .unwrap_or_default();
                self.field.set(&query, true);
            }
            WorkbenchInput::CommitMessage => self.field.set(&self.review.message, false),
            WorkbenchInput::Terminal | WorkbenchInput::TreeEdit => {}
        }
        if input != WorkbenchInput::TreeEdit {
            self.files.tree_edit = None;
        }
    }

    /// Starts naming an entry inline. A rename selects the name without its
    /// extension, the way Finder does; a new entry opens its folder.
    pub fn begin_tree_edit(&mut self, edit: TreeEdit) {
        match &edit {
            TreeEdit::Rename(path) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                self.field.set(name, false);
                let stem = match name.rfind('.') {
                    Some(dot) if dot > 0 => dot,
                    _ => name.len(),
                };
                self.field.anchor = Some(0);
                self.field.cursor = stem;
            }
            TreeEdit::NewFile(dir) | TreeEdit::NewFolder(dir) => {
                if !dir.is_empty() {
                    self.files.expanded.insert(dir.clone());
                }
                self.field.set("", false);
            }
        }
        self.input = WorkbenchInput::TreeEdit;
        self.files.tree_edit = Some(edit);
    }

    /// Copies the edited field back into what it edits.
    pub fn commit_field(&mut self) {
        match self.input {
            WorkbenchInput::Address => self.browser.address = self.field.text.clone(),
            WorkbenchInput::Filter => self.files.filter = self.field.text.clone(),
            WorkbenchInput::Find => {
                let query = self.field.text.clone();
                self.browser.set_find_query(&query);
            }
            WorkbenchInput::CommitMessage => {
                self.review.message = self.field.text.clone();
                self.review.error = None;
                self.review.notice = None;
            }
            WorkbenchInput::Terminal | WorkbenchInput::TreeEdit | WorkbenchInput::GoToLine => {}
        }
    }

    /// Whether a text field (not the terminal) is taking keys.
    pub fn editing_field(&self) -> bool {
        self.open
            && matches!(
                self.input,
                WorkbenchInput::Address
                    | WorkbenchInput::Filter
                    | WorkbenchInput::TreeEdit
                    | WorkbenchInput::GoToLine
                    | WorkbenchInput::Find
                    | WorkbenchInput::CommitMessage
            )
    }

    /// A maximized, open workbench takes the chat card's place.
    pub fn covers_chat(&self) -> bool {
        self.open && self.maximized
    }

    pub fn hide_browser(&mut self) {
        self.browser.covered_right.set(0.0);
        self.browser.host.borrow_mut().set_visible(false);
        self.browser.visible.set(false);
    }

    pub fn surface_open(&self, tab: WorkbenchTab) -> bool {
        match tab {
            WorkbenchTab::Files => self.files_open,
            WorkbenchTab::Terminal => self.terminal_open,
            WorkbenchTab::Browser => !self.browser.tabs.is_empty(),
            WorkbenchTab::Review => self.review_open,
            WorkbenchTab::Mobile => false,
        }
    }

    /// The surface on screen, or `None` when the launcher shows.
    pub fn active_surface(&self) -> Option<WorkbenchTab> {
        self.surface_open(self.tab).then_some(self.tab)
    }

    /// Closes Files or the terminal (browser tabs close one by one) and moves
    /// to the nearest surface still open.
    pub fn close_surface(&mut self, tab: WorkbenchTab) {
        match tab {
            WorkbenchTab::Files => self.files_open = false,
            WorkbenchTab::Terminal => {
                self.terminal_open = false;
                self.terminal = TerminalPane::default();
            }
            WorkbenchTab::Browser => self.browser.close_active_tab(),
            WorkbenchTab::Review => {
                self.review_open = false;
                if self.input == WorkbenchInput::CommitMessage {
                    self.input = WorkbenchInput::Terminal;
                }
            }
            WorkbenchTab::Mobile => {}
        }
        self.settle_after_close(tab);
    }

    pub fn close_browser_tab(&mut self, index: usize) {
        self.browser.close_tab(index);
        self.settle_after_close(WorkbenchTab::Browser);
    }

    fn settle_after_close(&mut self, closed: WorkbenchTab) {
        if self.tab != closed || self.surface_open(self.tab) {
            return;
        }
        let order = [
            WorkbenchTab::Review,
            WorkbenchTab::Browser,
            WorkbenchTab::Terminal,
            WorkbenchTab::Files,
        ];
        if let Some(next) = order.into_iter().find(|tab| self.surface_open(*tab)) {
            self.tab = next;
        }
        if self.tab != WorkbenchTab::Browser || !self.surface_open(WorkbenchTab::Browser) {
            self.hide_browser();
        }
    }

    /// The narrowest and widest the panel may be in this window: the chat
    /// keeps `MIN_CHAT_WIDTH` beside the left drawer and the panel keeps
    /// `MIN_WIDTH`; when both cannot fit they split the room evenly.
    fn width_bounds(&self, viewport_width: f32) -> (f32, f32) {
        let available = (viewport_width - self.reserved_left).max(0.0);
        let maximum = available - MIN_CHAT_WIDTH;
        if maximum < MIN_WIDTH {
            let even = available / 2.0;
            (even, even)
        } else {
            (MIN_WIDTH, maximum)
        }
    }

    /// 46% of the window until resized, then the live or saved share
    /// (per mille of the window width), so it scales with the window.
    pub fn effective_width(&self, viewport_width: f32, persisted_share: Option<u32>) -> f32 {
        let share = self
            .share
            .or_else(|| persisted_share.map(|share| share as f32 / 1000.0))
            .unwrap_or(DEFAULT_FRACTION);
        let (minimum, maximum) = self.width_bounds(viewport_width);
        (viewport_width * share).clamp(minimum, maximum)
    }

    pub fn begin_resize(&mut self, pointer_x: f32, width: f32) {
        self.resize = Some((pointer_x, width));
    }

    /// Moves the divider with the pointer (dragging left widens the panel).
    pub fn drag_resize(&mut self, pointer_x: f32, viewport_width: f32) -> bool {
        let Some((start_x, start_width)) = self.resize else {
            return false;
        };
        if viewport_width <= 0.0 {
            return false;
        }
        let (minimum, maximum) = self.width_bounds(viewport_width);
        let next = (start_width - (pointer_x - start_x)).clamp(minimum, maximum);
        let share = next / viewport_width;
        if self.share == Some(share) {
            return false;
        }
        self.share = Some(share);
        true
    }

    /// Ends a divider drag; returns the share to save, in per mille.
    pub fn end_resize(&mut self) -> Option<u32> {
        self.resize.take()?;
        self.share.map(|share| (share * 1000.0).round() as u32)
    }

    pub fn resizing(&self) -> bool {
        self.resize.is_some() || self.tree_resize.is_some()
    }

    pub fn begin_tree_resize(&mut self, pointer_x: f32, width: f32) {
        self.tree_resize = Some((pointer_x, width));
    }

    /// The tree divider moves with the pointer (dragging right widens it).
    pub fn drag_tree(&mut self, pointer_x: f32) -> bool {
        let Some((start_x, start_width)) = self.tree_resize else {
            return false;
        };
        let next = (start_width + (pointer_x - start_x)).clamp(TREE_MIN_WIDTH, TREE_MAX_WIDTH);
        if self.files.tree_width == Some(next) {
            return false;
        }
        self.files.tree_width = Some(next);
        true
    }

    pub fn end_tree_resize(&mut self) {
        self.tree_resize = None;
    }

    pub fn reset_width(&mut self) {
        self.share = None;
        self.resize = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_defaults_to_46_percent_then_honors_resize() {
        let mut state = WorkbenchState::default();
        assert!((state.effective_width(1600.0, None) - 736.0).abs() < 0.01);
        assert_eq!(state.effective_width(1600.0, Some(500)), 800.0);

        state.begin_resize(1000.0, 800.0);
        assert!(state.drag_resize(900.0, 1600.0), "dragging left widens");
        assert_eq!(state.effective_width(1600.0, None), 900.0);
        assert_eq!(state.end_resize(), Some(563));

        // The share scales with the window.
        assert!((state.effective_width(2000.0, None) - 1125.0).abs() < 0.01);
        // Live share beats the saved one until reset.
        assert!((state.effective_width(1600.0, Some(400)) - 900.0).abs() < 0.01);
        state.reset_width();
        assert_eq!(state.effective_width(1600.0, Some(400)), 640.0);
    }

    #[test]
    fn width_keeps_both_minimums_beside_the_drawer() {
        let mut state = WorkbenchState::default();
        assert_eq!(
            state.effective_width(1600.0, Some(950)),
            1600.0 - MIN_CHAT_WIDTH
        );
        state.begin_resize(100.0, 500.0);
        state.drag_resize(10_000.0, 1600.0);
        assert_eq!(state.effective_width(1600.0, None), MIN_WIDTH);

        // An open drawer takes room from the panel, not from the chat's floor.
        state.reset_width();
        state.reserved_left = 300.0;
        assert_eq!(
            state.effective_width(1600.0, Some(950)),
            1600.0 - 300.0 - MIN_CHAT_WIDTH
        );
        // Too narrow for both minimums: an even split.
        assert_eq!(state.effective_width(800.0, Some(950)), 250.0);
    }

    #[test]
    fn file_tree_rows_follow_expansion() {
        use crate::workspace_files::WorkspaceEntry;
        let mut pane = FilesPane::default();
        pane.set_dir_entries(
            String::new(),
            vec![
                WorkspaceEntry {
                    path: "src".into(),
                    name: "src".into(),
                    is_dir: true,
                    ignored: false,
                },
                WorkspaceEntry {
                    path: "README.md".into(),
                    name: "README.md".into(),
                    is_dir: false,
                    ignored: false,
                },
            ],
        );
        let rows = pane.rows();
        assert_eq!(
            rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
            vec!["src", "README.md"]
        );
        assert!(rows[0].is_dir);

        let needs_load = pane.toggle_directory("src");
        assert!(needs_load);
        pane.set_dir_entries(
            "src".into(),
            vec![
                WorkspaceEntry {
                    path: "src/ui".into(),
                    name: "ui".into(),
                    is_dir: true,
                    ignored: false,
                },
                WorkspaceEntry {
                    path: "src/main.rs".into(),
                    name: "main.rs".into(),
                    is_dir: false,
                    ignored: false,
                },
            ],
        );
        let rows = pane.rows();
        assert_eq!(
            rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
            vec!["src", "src/ui", "src/main.rs", "README.md"]
        );
        assert_eq!(rows[2].depth, 1);
    }

    #[test]
    fn file_reader_blocks_traversal_and_flags_binary() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ok.txt"), "hello\nworld\n").unwrap();
        std::fs::write(dir.path().join("bin.dat"), [0u8, 1, 2]).unwrap();
        let open = read_workspace_file(dir.path(), "ok.txt").unwrap();
        assert_eq!(open.lines, vec!["hello", "world"]);
        assert!(!open.binary);

        let binary = read_workspace_file(dir.path(), "bin.dat").unwrap();
        assert!(binary.binary);

        let escape = read_workspace_file(dir.path(), "../outside.txt").unwrap_err();
        assert!(escape.contains("outside the workspace") || escape.contains("Could not open"));
    }

    #[test]
    fn addresses_normalize_to_http_or_https() {
        assert_eq!(normalize_address("example.com"), "https://example.com");
        assert_eq!(normalize_address("localhost:3000"), "http://localhost:3000");
        assert_eq!(normalize_address("http://a.b/c"), "http://a.b/c");
        assert_eq!(normalize_address("ftp://a.b"), "");
        assert_eq!(normalize_address("  "), "");
    }

    #[test]
    fn resolve_relative_path_handles_common_markdown_links() {
        assert_eq!(
            resolve_relative_path("docs/guide", "../README.md"),
            "docs/README.md"
        );
        assert_eq!(
            resolve_relative_path("docs/guide", "intro.md"),
            "docs/guide/intro.md"
        );
        assert_eq!(
            resolve_relative_path("", ".github/workflows/ci.yml"),
            ".github/workflows/ci.yml"
        );
        assert_eq!(resolve_relative_path("src", "./main.rs"), "src/main.rs");
        assert_eq!(
            resolve_relative_path("src/ui", "../../Cargo.toml"),
            "Cargo.toml"
        );
    }

    #[test]
    fn browser_history_truncates_forward_entries() {
        let mut tab = BrowserTabState::default();
        tab.navigate_to("https://a".into());
        tab.navigate_to("https://b".into());
        tab.navigate_to("https://c".into());
        assert!(tab.can_back());
        assert_eq!(tab.back(), Some("https://b".into()));
        assert_eq!(tab.forward(), Some("https://c".into()));
        assert_eq!(tab.back(), Some("https://b".into()));
        tab.navigate_to("https://d".into());
        assert!(!tab.can_forward());
        assert_eq!(tab.history, vec!["https://a", "https://b", "https://d"]);
    }

    #[test]
    fn closed_browser_tabs_can_be_restored() {
        let mut pane = BrowserPane::new();
        assert!(pane.tabs.is_empty(), "no browser tab until one is opened");
        pane.new_tab();
        pane.tabs[0].navigate_to("https://a".into());
        pane.new_tab();
        pane.tabs[1].navigate_to("https://b".into());
        pane.close_active_tab();
        assert_eq!(pane.closed_tabs.len(), 1);
        assert_eq!(pane.closed_tabs[0].url, "https://b");
        pane.restore_closed_tab(0);
        assert!(pane.closed_tabs.is_empty());
        assert_eq!(pane.active_tab().unwrap().url, "https://b");
        assert_eq!(pane.address, "https://b");

        // Closing every tab leaves the list empty.
        pane.close_active_tab();
        pane.close_active_tab();
        assert!(pane.tabs.is_empty());
        assert_eq!(pane.closed_tabs.len(), 2);
    }

    #[test]
    fn surfaces_close_to_the_next_open_one_then_the_launcher() {
        let mut state = WorkbenchState::default();
        assert_eq!(state.active_surface(), Some(WorkbenchTab::Files));
        state.open_tab(WorkbenchTab::Terminal);
        state.open_tab(WorkbenchTab::Browser);
        assert_eq!(state.browser.tabs.len(), 1);
        state.close_browser_tab(0);
        assert_eq!(state.active_surface(), Some(WorkbenchTab::Terminal));
        state.close_surface(WorkbenchTab::Terminal);
        assert_eq!(state.active_surface(), Some(WorkbenchTab::Files));
        state.close_surface(WorkbenchTab::Files);
        assert_eq!(
            state.active_surface(),
            None,
            "nothing open shows the launcher"
        );
        state.open_tab(WorkbenchTab::Mobile);
        assert_eq!(state.active_surface(), None, "mobile stays disabled");
    }

    #[test]
    fn ignored_folders_dim_their_children_and_the_filter_finds_files() {
        use crate::workspace_files::WorkspaceEntry;
        let entry = |path: &str, is_dir: bool, ignored: bool| WorkspaceEntry {
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            is_dir,
            ignored,
        };
        let mut pane = FilesPane::default();
        pane.set_dir_entries(
            String::new(),
            vec![entry(".hex", true, true), entry("README.md", false, false)],
        );
        pane.toggle_directory(".hex");
        pane.set_dir_entries(".hex".into(), vec![entry(".hex/state.json", false, false)]);
        let rows = pane.rows();
        assert!(rows
            .iter()
            .all(|row| row.ignored == row.path.starts_with(".hex")));

        pane.filter = "STATE".into();
        let found = pane.filtered_rows();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].parent.as_deref(), Some(".hex"));
        assert!(found[0].ignored);
    }

    /// Stands in for the web view: the test sets what it reports.
    #[derive(Default)]
    struct FakeView {
        state: Rc<RefCell<(bool, Option<String>, Option<String>)>>,
        /// Load error and new-window requests the page reports.
        events: Rc<RefCell<(Option<String>, Vec<String>)>>,
    }

    impl BrowserHost for FakeView {
        fn available(&self) -> bool {
            true
        }
        fn show(&mut self, _window: &mut gpui::Window) -> Result<(), String> {
            Ok(())
        }
        fn set_visible(&mut self, _visible: bool) {}
        fn set_bounds(&mut self, _bounds: gpui::Bounds<gpui::Pixels>) {}
        fn navigate(&mut self, url: &str) -> Result<(), String> {
            let mut state = self.state.borrow_mut();
            // Like WKWebView, the URL only changes once the load commits.
            state.0 = true;
            let _ = url;
            Ok(())
        }
        fn go_back(&mut self) {}
        fn go_forward(&mut self) {}
        fn reload(&mut self) {}
        fn close(&mut self) {}
        fn is_loading(&self) -> bool {
            self.state.borrow().0
        }
        fn page_title(&self) -> Option<String> {
            self.state.borrow().1.clone()
        }
        fn current_url(&self) -> Option<String> {
            self.state.borrow().2.clone()
        }
        fn load_error(&self) -> Option<String> {
            self.events.borrow().0.clone()
        }
        fn take_new_tab_urls(&mut self) -> Vec<String> {
            std::mem::take(&mut self.events.borrow_mut().1)
        }
    }

    /// Keeps one "page" per tab like the macOS host, and logs what it's asked.
    #[derive(Default)]
    struct FakePool {
        log: Rc<RefCell<PoolLog>>,
    }

    #[derive(Default)]
    struct PoolLog {
        live: Vec<u64>,
        active: u64,
        loads: Vec<(u64, String)>,
        zoom: f32,
        finds: Vec<(String, bool, bool)>,
        update: Option<crate::browser_host::FindUpdate>,
    }

    impl BrowserHost for FakePool {
        fn available(&self) -> bool {
            true
        }
        fn show(&mut self, _window: &mut gpui::Window) -> Result<(), String> {
            Ok(())
        }
        fn set_visible(&mut self, _visible: bool) {}
        fn set_bounds(&mut self, _bounds: gpui::Bounds<gpui::Pixels>) {}
        fn navigate(&mut self, url: &str) -> Result<(), String> {
            let mut log = self.log.borrow_mut();
            let active = log.active;
            log.loads.push((active, url.to_string()));
            Ok(())
        }
        fn go_back(&mut self) {}
        fn go_forward(&mut self) {}
        fn reload(&mut self) {}
        fn close(&mut self) {}
        fn activate(&mut self, key: u64) -> bool {
            let mut log = self.log.borrow_mut();
            log.active = key;
            if log.live.contains(&key) {
                true
            } else {
                log.live.push(key);
                false
            }
        }
        fn discard(&mut self, key: u64) {
            self.log.borrow_mut().live.retain(|live| *live != key);
        }
        fn find(&mut self, query: &str, backwards: bool, recount: bool) {
            self.log
                .borrow_mut()
                .finds
                .push((query.to_string(), backwards, recount));
        }
        fn take_find_update(&mut self) -> Option<crate::browser_host::FindUpdate> {
            self.log.borrow_mut().update.take()
        }
        fn set_zoom(&mut self, zoom: f32) {
            self.log.borrow_mut().zoom = zoom;
        }
    }

    fn pooled_browser() -> (BrowserPane, Rc<RefCell<PoolLog>>) {
        let pool = FakePool::default();
        let log = pool.log.clone();
        let mut browser = BrowserPane::new();
        browser.host = Rc::new(RefCell::new(Box::new(pool)));
        (browser, log)
    }

    #[test]
    fn the_layout_survives_a_relaunch() {
        let mut state = WorkbenchState::default();
        let (browser, _) = pooled_browser();
        state.browser = browser;
        state.files_open = true;
        state.terminal_open = true;
        state.maximized = true;
        state.browser.new_tab();
        state.browser.navigate("a.example");
        state.browser.zoom(Some(true));
        state.browser.new_tab(); // blank: not worth keeping
        state.browser.new_tab();
        state.browser.navigate("b.example");
        state.tab = WorkbenchTab::Browser;

        // Files never loaded here: the saved tree layout is left alone.
        let mut saved = crate::preferences::SavedWorkbench {
            tree_width: Some(300),
            ..Default::default()
        };
        state.save_into(&mut saved, "/ws");
        assert_eq!(saved.tree_width, Some(300));
        assert_eq!(saved.browser_tabs.len(), 2);
        assert_eq!(saved.browser_active, 1);
        assert_eq!(saved.browser_tabs[0].zoom, 110);
        assert_eq!(saved.surface.as_deref(), Some("browser"));

        state.files.loaded_workspace = Some("/ws".into());
        state.files.tree_width = Some(240.4);
        state
            .files
            .expanded
            .extend(["src".to_string(), "src/a".to_string()]);
        state.save_into(&mut saved, "/ws");
        assert_eq!(saved.tree_width, Some(240));
        assert_eq!(saved.expanded["/ws"], vec!["src", "src/a"]);

        // A fresh launch gets the same surfaces and tabs back, active
        // page loaded, without the panel opening by itself.
        let mut next = WorkbenchState::default();
        let (browser, log) = pooled_browser();
        next.browser = browser;
        next.restore(&saved);
        assert!(!next.open);
        assert!(next.maximized && next.files_open && next.terminal_open);
        assert_eq!(next.tab, WorkbenchTab::Browser);
        assert_eq!(next.browser.tabs.len(), 2);
        assert_eq!(next.browser.active, 1);
        assert_eq!(next.browser.tabs[0].zoom, 110);
        assert_eq!(log.borrow().loads.len(), 1, "only the active tab loads");

        let folders = next.files.restore_layout(&saved, "/ws");
        assert_eq!(folders, vec!["src", "src/a"]);
        assert_eq!(next.files.tree_width, Some(240.0));
        assert!(next.files.expanded.contains("src/a"));
        assert!(next.files.restore_layout(&saved, "/other").is_empty());
    }

    #[test]
    fn each_tab_keeps_its_own_page_and_zoom() {
        let (mut browser, log) = pooled_browser();
        browser.new_tab();
        browser.navigate("a.example");
        browser.new_tab();
        browser.navigate("b.example");
        let (first, second) = (browser.tabs[0].id, browser.tabs[1].id);
        assert_ne!(first, second);
        assert_eq!(log.borrow().loads.len(), 2);

        // Switching back finds the page still live: nothing reloads.
        browser.select_tab(0);
        assert_eq!(log.borrow().active, first);
        browser.select_tab(1);
        assert_eq!(log.borrow().loads.len(), 2, "no reloads when switching");

        // Zoom belongs to the tab.
        browser.zoom(Some(true));
        browser.zoom(Some(true));
        assert_eq!(browser.tabs[1].zoom, 125);
        assert!((log.borrow().zoom - 1.25).abs() < 1e-6);
        browser.select_tab(0);
        assert!((log.borrow().zoom - 1.0).abs() < 1e-6);
        browser.zoom(Some(false));
        assert_eq!(browser.tabs[0].zoom, 90);
        browser.zoom(None);
        assert_eq!(browser.tabs[0].zoom, 100);
        assert_eq!(step_zoom(300, true), 300, "zoom stops at the last step");

        // Closing drops the page; restoring it loads the page again.
        browser.close_tab(1);
        assert!(!log.borrow().live.contains(&second));
        browser.restore_closed_tab(0);
        assert_eq!(browser.tabs.len(), 2);
        assert_eq!(
            log.borrow().loads.last(),
            Some(&(second, "https://b.example".to_string()))
        );
    }

    #[test]
    fn find_counts_matches_and_steps_through_them() {
        let (mut browser, log) = pooled_browser();
        browser.new_tab();
        browser.navigate("a.example");
        browser.open_find();
        browser.set_find_query("hex");
        assert_eq!(
            log.borrow().finds.last(),
            Some(&("hex".to_string(), false, true))
        );

        log.borrow_mut().update = Some(crate::browser_host::FindUpdate {
            found: Some(true),
            total: Some(3),
        });
        assert!(browser.sync_from_host(false));
        let index = |browser: &BrowserPane| browser.find.as_ref().unwrap().index;
        assert_eq!(index(&browser), 1);
        assert_eq!(browser.find.as_ref().unwrap().total, Some(3));
        browser.find_step(false);
        browser.find_step(false);
        assert_eq!(index(&browser), 3);
        browser.find_step(false);
        assert_eq!(index(&browser), 1, "wraps around");
        browser.find_step(true);
        assert_eq!(index(&browser), 3);
        assert_eq!(
            log.borrow().finds.last(),
            Some(&("hex".to_string(), true, false))
        );

        // Switching tabs ends the search and clears the highlight.
        browser.new_tab();
        assert!(browser.find.is_none());
        assert_eq!(
            log.borrow().finds.last(),
            Some(&(String::new(), false, false))
        );
    }

    #[test]
    fn link_clicks_and_page_history_follow_the_web_view() {
        let view = FakeView::default();
        let state = view.state.clone();
        let mut browser = BrowserPane::new();
        browser.host = Rc::new(RefCell::new(Box::new(view)));
        browser.new_tab();
        browser.navigate("example.com");
        *state.borrow_mut() = (
            false,
            Some("Example".into()),
            Some("https://example.com/".into()),
        );
        assert!(browser.sync_from_host(false));
        let tab = browser.active_tab().unwrap();
        assert_eq!(tab.url, "https://example.com/", "redirects are adopted");
        assert_eq!(tab.title, "Example");
        assert!(!tab.loading);
        assert_eq!(browser.visited.len(), 1);

        // A link click inside the page.
        *state.borrow_mut() = (
            false,
            Some("Docs".into()),
            Some("https://example.com/docs".into()),
        );
        assert!(browser.sync_from_host(false));
        assert_eq!(browser.address, "https://example.com/docs");
        assert_eq!(browser.active_tab().unwrap().title, "Docs");
        assert!(browser.active_tab().unwrap().can_back());

        // The page goes back on its own (swipe or script): no new entry.
        *state.borrow_mut() = (
            false,
            Some("Example".into()),
            Some("https://example.com/".into()),
        );
        browser.sync_from_host(false);
        let tab = browser.active_tab().unwrap();
        assert!(!tab.can_back() && tab.can_forward());

        // Typing in the address bar is not overwritten.
        *state.borrow_mut() = (false, None, Some("https://example.com/x".into()));
        browser.address = "rust-l".into();
        browser.sync_from_host(true);
        assert_eq!(browser.address, "rust-l");
    }

    #[test]
    fn the_old_page_is_not_recorded_while_a_new_one_starts() {
        let view = FakeView::default();
        let state = view.state.clone();
        let mut browser = BrowserPane::new();
        browser.host = Rc::new(RefCell::new(Box::new(view)));
        browser.new_tab();
        *state.borrow_mut() = (false, Some("A".into()), Some("https://a.example/".into()));
        browser.navigate("https://a.example/");
        browser.sync_from_host(false);

        browser.navigate("https://b.example/");
        // The view still reports the old page until the new load commits.
        assert!(!browser.sync_from_host(false));
        assert_eq!(browser.active_tab().unwrap().url, "https://b.example/");
        *state.borrow_mut() = (false, Some("B".into()), Some("https://b.example/".into()));
        browser.sync_from_host(false);
        let tab = browser.active_tab().unwrap();
        assert_eq!(
            tab.history,
            vec!["https://a.example/", "https://b.example/"]
        );

        // A blank tab never takes over the page the view last showed.
        browser.new_tab();
        assert!(!browser.sync_from_host(false));
        assert!(browser.active_tab().unwrap().url.is_empty());
    }

    #[test]
    fn failed_loads_keep_the_address_and_new_window_links_open_tabs() {
        let view = FakeView::default();
        let (state, events) = (view.state.clone(), view.events.clone());
        let mut browser = BrowserPane::new();
        browser.host = Rc::new(RefCell::new(Box::new(view)));
        browser.new_tab();
        *state.borrow_mut() = (false, Some("A".into()), Some("https://a.example/".into()));
        browser.navigate("https://a.example/");
        browser.sync_from_host(false);

        // The view stays on the old page when the new one cannot load.
        browser.navigate("http://localhost:9");
        state.borrow_mut().0 = false;
        events.borrow_mut().0 = Some("Could not connect to the server.".into());
        assert!(browser.sync_from_host(false));
        let tab = browser.active_tab().unwrap();
        assert_eq!(tab.url, "http://localhost:9");
        assert_eq!(tab.title, "A", "the old page's title is not taken");
        assert!(!tab.loading);
        assert!(tab.load_error.is_some());
        browser.reload();
        assert!(browser.active_tab().unwrap().load_error.is_none());

        // target=_blank: a new tab opens and takes focus.
        events.borrow_mut().0 = None;
        events.borrow_mut().1.push("https://b.example/".into());
        assert!(browser.sync_from_host(false));
        assert_eq!(browser.tabs.len(), 2);
        assert_eq!(browser.active, 1);
        assert_eq!(browser.active_tab().unwrap().url, "https://b.example/");
    }

    fn tree_fixture() -> FilesPane {
        use crate::workspace_files::WorkspaceEntry;
        let entry = |path: &str, is_dir: bool| WorkspaceEntry {
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap().to_string(),
            is_dir,
            ignored: false,
        };
        let mut files = FilesPane::default();
        files.set_dir_entries(
            String::new(),
            vec![entry("src", true), entry("README.md", false)],
        );
        files.set_dir_entries(
            "src".into(),
            vec![
                entry("src/main.rs", false),
                entry("src/workbench.rs", false),
            ],
        );
        files
    }

    #[test]
    fn arrows_move_through_the_tree_and_fold_folders() {
        let mut files = tree_fixture();
        files.expanded.insert("src".into());
        let paths = |files: &FilesPane| -> Vec<String> {
            files
                .visible_rows()
                .into_iter()
                .map(|row| row.path)
                .collect()
        };
        assert_eq!(
            paths(&files),
            ["src", "src/main.rs", "src/workbench.rs", "README.md"]
        );

        assert_eq!(
            files.move_selection(1),
            Some(0),
            "nothing selected starts at the top"
        );
        assert_eq!(files.move_selection(2), Some(2));
        assert_eq!(files.selected.as_deref(), Some("src/workbench.rs"));
        assert_eq!(
            files.move_selection(isize::MAX / 2),
            Some(3),
            "clamped to the end"
        );

        // Left on a file selects its folder; left on an open folder folds it.
        files.selected = Some("src/main.rs".into());
        assert_eq!(files.collapse_or_select_parent(), Some(0));
        assert_eq!(files.selected.as_deref(), Some("src"));
        assert_eq!(files.collapse_or_select_parent(), Some(0));
        assert!(!files.is_expanded("src"));
        assert_eq!(paths(&files), ["src", "README.md"]);
    }

    #[test]
    fn the_filter_ranks_fuzzy_matches() {
        let mut files = tree_fixture();
        files.filter = "wbrs".into();
        let rows = files.filtered_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "src/workbench.rs");
        assert_eq!(rows[0].parent.as_deref(), Some("src"));
        files.filter = "main".into();
        assert_eq!(files.filtered_rows()[0].path, "src/main.rs");
    }

    #[test]
    fn git_status_marks_files_and_their_folders() {
        use crate::git_review::{ChangeKind, FileChange};
        let change = |path: &str, kind| FileChange {
            path: path.to_string(),
            kind,
            staged: false,
        };
        let mut files = FilesPane::default();
        let changes = vec![
            change("app/src/new.rs", ChangeKind::Untracked),
            change("app/src/lib.rs", ChangeKind::Modified),
            change("other/x.rs", ChangeKind::Modified),
        ];
        // The workspace is `app/` inside the repository.
        assert!(files.apply_git_status("app", changes.clone()));
        assert_eq!(
            files.git_marks.get("src/new.rs"),
            Some(&ChangeKind::Untracked)
        );
        assert_eq!(
            files.git_marks.get("src/lib.rs"),
            Some(&ChangeKind::Modified)
        );
        assert_eq!(
            files.git_marks.get("src"),
            Some(&ChangeKind::Modified),
            "a folder shows its strongest change"
        );
        assert!(!files.git_marks.keys().any(|path| path.contains("x.rs")));
        assert!(!files.apply_git_status("app", changes), "unchanged status");
        assert!(files.apply_git_status("app", Vec::new()));
        assert!(files.git_marks.is_empty());
    }

    #[test]
    fn tree_edits_show_inline_and_touch_only_the_workspace() {
        let mut state = WorkbenchState::default();
        state.files = tree_fixture();
        state.open = true;
        state.begin_tree_edit(TreeEdit::NewFile("src".into()));
        assert!(state.editing_field());
        assert!(state.files.is_expanded("src"));
        let rows = state.files.rows();
        assert!(rows[1].editing && rows[1].name.is_empty() && rows[1].depth == 1);

        state.begin_tree_edit(TreeEdit::Rename("src/main.rs".into()));
        assert_eq!(
            state.field.selected_text(),
            "main",
            "the extension stays unselected"
        );
        assert!(state
            .files
            .rows()
            .iter()
            .any(|row| row.editing && row.path == "src/main.rs"));
        state.begin_edit(WorkbenchInput::Terminal);
        assert!(state.files.tree_edit.is_none());

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        create_entry(root, "src/new.rs", false).unwrap();
        assert!(
            create_entry(root, "src/new.rs", false).is_err(),
            "never overwrites"
        );
        create_entry(root, "docs", true).unwrap();
        assert!(root.join("docs").is_dir());
        assert_eq!(
            rename_entry(root, "src/new.rs", "renamed.rs").unwrap(),
            "src/renamed.rs"
        );
        assert!(root.join("src/renamed.rs").is_file());
        assert!(rename_entry(root, "src/renamed.rs", "../escape.rs").is_err());
        assert!(create_entry(root, "../outside.txt", false).is_err());
        assert!(validate_entry_name("  ").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert_eq!(validate_entry_name(" ok.txt "), Ok("ok.txt"));
    }

    #[test]
    fn refresh_picks_up_new_files_and_drops_deleted_folders() {
        use crate::workspace_files::WorkspaceEntry;
        let entry = |path: &str, is_dir: bool| WorkspaceEntry {
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap().to_string(),
            is_dir,
            ignored: false,
        };
        let mut files = FilesPane::default();
        files.set_dir_entries(String::new(), vec![entry("src", true)]);
        files.set_dir_entries("src".into(), vec![entry("src/a.rs", false)]);
        files.set_dir_entries("old".into(), vec![]);
        files.expanded.insert("src".into());
        files.expanded.insert("old".into());
        files.expanded.insert("never-listed".into());
        files.index = Some(vec!["src/a.rs".into()]);
        assert_eq!(files.dirs_to_refresh(), vec!["", "old", "src"]);

        // Nothing changed on disk.
        assert!(!files.apply_refresh(vec![("src".into(), Ok(vec![entry("src/a.rs", false)]))]));
        assert!(files.index.is_some());

        // A new file appeared and a folder vanished.
        assert!(files.apply_refresh(vec![
            (
                "src".into(),
                Ok(vec![entry("src/a.rs", false), entry("src/b.rs", false)])
            ),
            ("old".into(), Err("gone".into())),
        ]));
        assert_eq!(files.dirs["src"].len(), 2);
        assert!(!files.dirs.contains_key("old") && !files.expanded.contains("old"));
        assert!(files.index.is_none(), "the filter index is rebuilt");
    }

    #[test]
    fn line_edit_moves_by_grapheme_word_and_line() {
        let mut field = LineEdit::default();
        field.set("hello wörld 👍🏽", false);
        field.move_by(EditUnit::Char, false, false);
        assert_eq!(
            &field.text[field.cursor..],
            "👍🏽",
            "one grapheme, not one byte"
        );
        field.move_by(EditUnit::Word, false, false);
        assert_eq!(&field.text[field.cursor..], "wörld 👍🏽");
        field.move_by(EditUnit::Word, false, false);
        assert_eq!(field.cursor, 0);
        field.move_by(EditUnit::Word, true, true);
        assert_eq!(field.selected_text(), "hello");
        field.move_by(EditUnit::Line, true, true);
        assert_eq!(field.selected_text(), field.text);
        // An arrow collapses the selection to its edge.
        field.move_by(EditUnit::Char, false, false);
        assert_eq!((field.cursor, field.anchor), (0, None));
    }

    #[test]
    fn line_edit_replaces_selections_and_cleans_pastes() {
        let mut field = LineEdit::default();
        field.set("https://old.example/path", true);
        field.insert("localhost:\n3000\t/x");
        assert_eq!(field.text, "localhost: 3000 /x");
        assert_eq!(field.cursor, field.text.len());

        field.delete(EditUnit::Word, false);
        assert_eq!(field.text, "localhost: 3000 /");
        field.delete(EditUnit::Word, false);
        assert_eq!(field.text, "localhost: ");
        field.move_by(EditUnit::Line, false, false);
        field.delete(EditUnit::Char, true);
        assert_eq!(field.text, "ocalhost: ");
        field.delete(EditUnit::Line, true);
        assert!(field.text.is_empty());

        // Backspace at the start and delete at the end do nothing.
        field.delete(EditUnit::Char, false);
        field.delete(EditUnit::Char, true);
        assert!(field.text.is_empty());
    }
}
