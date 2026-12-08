//! State for the workbench's Review surface: every changed file stacked in
//! one scrolling page, each with its diff against `HEAD`, unchanged stretches
//! folded into expandable gaps, the files ticked for the next commit, and the
//! commit message.
//!
//! A commit always records each ticked file as it is on disk (see
//! [`crate::git_review::commit`]), so there is no separate index juggling here
//! to contradict it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use hex_protocol::diff::{DiffLineType, UnifiedDiff};

use crate::git_review::{ChangeKind, FileChange};
use crate::syntax_highlight::LineTokens;

/// Working-tree files larger than this are not read for gap expansion.
const MAX_CONTEXT_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// One hunk of a file's diff.
#[derive(Debug, Clone, PartialEq)]
pub struct HunkInfo {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    /// The enclosing function or section git found, if any.
    pub heading: Option<String>,
    /// This hunk's lines in [`PreparedDiff::lines`].
    pub lines: Range<usize>,
}

/// One changed or context line of a diff.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffLineView {
    pub kind: DiffLineType,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
    /// Byte range of the words that changed against its paired line.
    pub emphasis: Option<Range<usize>>,
}

/// A run of unchanged lines between (or after) hunks, folded by default.
#[derive(Debug, Clone, PartialEq)]
pub struct Gap {
    /// First line of the gap in the new file, 1-based.
    pub new_start: usize,
    pub count: usize,
    /// Old line number minus new line number inside the gap.
    pub old_offset: isize,
    /// Heading of the hunk that follows, shown beside the count.
    pub heading: Option<String>,
}

/// A file's diff made ready to draw, built off the UI thread.
#[derive(Debug, Clone, Default)]
pub struct PreparedDiff {
    pub hunks: Vec<HunkInfo>,
    pub lines: Vec<DiffLineView>,
    /// Syntax colors, parallel to `lines`.
    pub highlights: Option<Vec<LineTokens>>,
    pub additions: usize,
    pub deletions: usize,
    pub binary: bool,
    /// The raw diff was cut at the size limit.
    pub truncated: bool,
    /// The file as it is on disk, for unfolding gaps.
    pub file_lines: Option<Vec<String>>,
    /// Syntax colors for `file_lines`.
    pub file_highlights: Option<Vec<LineTokens>>,
}

impl PreparedDiff {
    /// Parses one file's unified diff. `file_text` is the working-tree
    /// content, when readable, so unchanged stretches can be unfolded.
    pub fn build(path: &str, raw: &str, file_text: Option<String>) -> Self {
        let truncated = raw.contains("\n… diff truncated …");
        let file_lines: Option<Vec<String>> = file_text.map(|text| {
            text.lines()
                .map(|line| line.replace('\t', "    "))
                .collect()
        });
        let file_highlights = file_lines
            .as_ref()
            .and_then(|lines| crate::syntax_highlight::highlight(path, lines));
        let Some(file) = UnifiedDiff::parse(raw).files.into_iter().next() else {
            return Self {
                truncated,
                file_lines,
                file_highlights,
                ..Self::default()
            };
        };
        let mut hunks = Vec::new();
        let mut lines: Vec<DiffLineView> = Vec::new();
        for hunk in &file.hunks {
            let start = lines.len();
            for line in &hunk.lines {
                if matches!(line.line_type, DiffLineType::HunkHeader) {
                    continue;
                }
                lines.push(DiffLineView {
                    kind: line.line_type,
                    old: line.old_lineno,
                    new: line.new_lineno,
                    text: line.content.replace('\t', "    "),
                    emphasis: None,
                });
            }
            mark_word_changes(&mut lines[start..]);
            hunks.push(HunkInfo {
                old_start: hunk.old_start,
                old_count: hunk.old_count,
                new_start: hunk.new_start,
                new_count: hunk.new_count,
                heading: hunk
                    .heading
                    .as_ref()
                    .map(|heading| heading.trim().to_string())
                    .filter(|heading| !heading.is_empty()),
                lines: start..lines.len(),
            });
        }
        let texts: Vec<String> = lines.iter().map(|line| line.text.clone()).collect();
        let highlights = crate::syntax_highlight::highlight(path, &texts);
        Self {
            additions: file.total_additions(),
            deletions: file.total_deletions(),
            binary: file.is_binary,
            hunks,
            lines,
            highlights,
            truncated,
            file_lines,
            file_highlights,
        }
    }

    /// The folded stretches: `gaps()[i]` comes before hunk `i`, and the
    /// last entry (index `hunks.len()`) follows the last hunk. Empty gaps are
    /// `None`.
    pub fn gaps(&self) -> Vec<Option<Gap>> {
        let mut gaps = Vec::with_capacity(self.hunks.len() + 1);
        let mut next_new = 1usize;
        let mut offset = 0isize;
        for hunk in &self.hunks {
            // A hunk on an empty new side (a deleted file) starts at line 0.
            let count = if hunk.new_start == 0 {
                0
            } else {
                hunk.new_start.saturating_sub(next_new)
            };
            offset = hunk.old_start as isize - hunk.new_start as isize;
            gaps.push((count > 0).then(|| Gap {
                new_start: next_new,
                count,
                old_offset: offset,
                heading: hunk.heading.clone(),
            }));
            next_new = hunk.new_start + hunk.new_count;
            offset = (hunk.old_start + hunk.old_count) as isize - next_new as isize;
        }
        let total = self.file_lines.as_ref().map(Vec::len).unwrap_or(0);
        let trailing = total.saturating_sub(next_new.saturating_sub(1));
        gaps.push((trailing > 0 && !self.hunks.is_empty()).then_some(Gap {
            new_start: next_new,
            count: trailing,
            old_offset: offset,
            heading: None,
        }));
        gaps
    }

    /// Widest line number, for sizing the gutter.
    pub fn gutter_digits(&self) -> usize {
        let largest = self
            .lines
            .iter()
            .flat_map(|line| [line.old, line.new])
            .flatten()
            .max()
            .unwrap_or(1)
            .max(self.file_lines.as_ref().map(Vec::len).unwrap_or(0));
        largest.to_string().len()
    }
}

/// Pairs each run of removed lines with the added lines right after it and
/// marks the part of each pair that differs, so an edited line shows which
/// words changed. Pairs with little in common are left whole.
fn mark_word_changes(lines: &mut [DiffLineView]) {
    let mut index = 0;
    while index < lines.len() {
        if lines[index].kind != DiffLineType::Deleted {
            index += 1;
            continue;
        }
        let deleted_start = index;
        while index < lines.len() && lines[index].kind == DiffLineType::Deleted {
            index += 1;
        }
        let added_start = index;
        while index < lines.len() && lines[index].kind == DiffLineType::Added {
            index += 1;
        }
        let pairs = (added_start - deleted_start).min(index - added_start);
        for pair in 0..pairs {
            let (old, new) = changed_span(
                &lines[deleted_start + pair].text,
                &lines[added_start + pair].text,
            );
            lines[deleted_start + pair].emphasis = old;
            lines[added_start + pair].emphasis = new;
        }
    }
}

/// The differing middle of two lines after their common prefix and suffix,
/// as byte ranges into each. `None` for a side when the lines share too
/// little (the whole line already reads as changed) or that side lost or
/// gained nothing.
fn changed_span(old: &str, new: &str) -> (Option<Range<usize>>, Option<Range<usize>>) {
    let old_chars: Vec<(usize, char)> = old.char_indices().collect();
    let new_chars: Vec<(usize, char)> = new.char_indices().collect();
    let mut prefix = 0;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix].1 == new_chars[prefix].1
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_chars.len() - prefix
        && suffix < new_chars.len() - prefix
        && old_chars[old_chars.len() - 1 - suffix].1 == new_chars[new_chars.len() - 1 - suffix].1
    {
        suffix += 1;
    }
    let shared = prefix + suffix;
    let shorter = old_chars.len().min(new_chars.len());
    // Too little in common: highlighting nearly the whole line is noise.
    if shared == 0 || shared * 4 < shorter {
        return (None, None);
    }
    let byte = |chars: &[(usize, char)], text: &str, at: usize| {
        chars
            .get(at)
            .map(|(offset, _)| *offset)
            .unwrap_or(text.len())
    };
    let span = |chars: &[(usize, char)], text: &str| {
        let start = byte(chars, text, prefix);
        let end = byte(chars, text, chars.len() - suffix);
        (start < end).then_some(start..end)
    };
    (span(&old_chars, old), span(&new_chars, new))
}

/// One row of the stacked diff page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewRow {
    /// A file's header: name, stats, fold and commit toggles.
    Header(usize),
    /// Loading, binary, empty or failed: a single note under the header.
    Note(usize),
    /// A line of the diff: file, index into `PreparedDiff::lines`.
    Line(usize, usize),
    /// A folded stretch: file, gap index.
    Gap(usize, usize),
    /// An unfolded unchanged line: file, new line number (1-based), old
    /// line number.
    Context(usize, usize, usize),
    /// Space after a file.
    End(usize),
}

/// A file's diff as it loads.
#[derive(Debug, Clone, Default)]
pub struct FileSlot {
    pub diff: Option<PreparedDiff>,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct ReviewState {
    pub entries: Vec<FileChange>,
    /// Parallel to `entries`: whether each path goes into the next commit.
    pub included: Vec<bool>,
    /// Parallel to `entries`.
    pub files: Vec<FileSlot>,
    /// The file the keyboard acts on.
    pub selected: usize,
    /// Folded files, by path.
    pub collapsed: HashSet<String>,
    /// Unfolded gaps, by path and gap index.
    pub expanded: HashSet<(String, usize)>,
    /// The file list beside the diffs is showing.
    pub show_list: bool,
    pub message: String,
    pub branch: String,
    pub loading: bool,
    /// At least one read of the working tree has finished.
    pub loaded: bool,
    /// A commit is running.
    pub busy: bool,
    pub error: Option<String>,
    /// What the last commit did, shown until the next action.
    pub notice: Option<String>,
    /// Bumped on each load so a slow, stale result is dropped.
    pub generation: u64,
    /// The rows the page's list currently holds.
    pub rows: Vec<ViewRow>,
    pub page: gpui::ListState,
    pub list_scroll: gpui::UniformListScrollHandle,
}

impl std::fmt::Debug for ReviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReviewState")
            .field("entries", &self.entries)
            .field("included", &self.included)
            .field("selected", &self.selected)
            .field("loading", &self.loading)
            .field("busy", &self.busy)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl Default for ReviewState {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            included: Vec::new(),
            files: Vec::new(),
            selected: 0,
            collapsed: HashSet::new(),
            expanded: HashSet::new(),
            show_list: false,
            message: String::new(),
            branch: String::new(),
            loading: false,
            loaded: false,
            busy: false,
            error: None,
            notice: None,
            generation: 0,
            rows: Vec::new(),
            page: gpui::ListState::new(0, gpui::ListAlignment::Top, gpui::px(600.0)),
            list_scroll: gpui::UniformListScrollHandle::new(),
        }
    }
}

impl ReviewState {
    /// Starts a fresh read of the working tree, keeping the message, the
    /// ticks and the folds for paths that are still changed.
    pub fn begin_load(&mut self, branch: impl Into<String>) -> u64 {
        self.branch = branch.into();
        self.loading = true;
        self.error = None;
        self.generation += 1;
        self.generation
    }

    /// Replaces the change list. Diffs already shown stay until their
    /// reload lands, so the page does not flash empty.
    pub fn set_entries(&mut self, entries: Vec<FileChange>) {
        let previous_path = self.selected_path();
        let mut previous: HashMap<String, (bool, FileSlot)> = self
            .entries
            .drain(..)
            .zip(self.included.drain(..).zip(self.files.drain(..)))
            .map(|(entry, (included, slot))| (entry.path, (included, slot)))
            .collect();
        self.included = Vec::with_capacity(entries.len());
        self.files = Vec::with_capacity(entries.len());
        for entry in &entries {
            let (included, mut slot) = previous.remove(&entry.path).unwrap_or_else(|| {
                (
                    !matches!(entry.kind, ChangeKind::Conflict),
                    FileSlot::default(),
                )
            });
            slot.loading = true;
            slot.error = None;
            self.included.push(included);
            self.files.push(slot);
        }
        let paths: HashSet<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        self.collapsed.retain(|path| paths.contains(path.as_str()));
        self.expanded
            .retain(|(path, _)| paths.contains(path.as_str()));
        self.selected = previous_path
            .and_then(|path| entries.iter().position(|entry| entry.path == path))
            .unwrap_or(0);
        self.entries = entries;
        self.loading = false;
        self.loaded = true;
        self.sync_rows();
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.error = Some(error.into());
        self.loading = false;
        self.loaded = true;
    }

    /// Stores a file's loaded diff, or why it failed.
    pub fn set_file_diff(&mut self, path: &str, result: Result<PreparedDiff, String>) {
        let Some(index) = self.entries.iter().position(|entry| entry.path == path) else {
            return;
        };
        let slot = &mut self.files[index];
        slot.loading = false;
        match result {
            Ok(diff) => {
                slot.diff = Some(diff);
                slot.error = None;
            }
            Err(err) => {
                slot.diff = None;
                slot.error = Some(err);
            }
        }
        self.sync_rows();
    }

    pub fn selected_entry(&self) -> Option<&FileChange> {
        self.entries.get(self.selected)
    }

    pub fn selected_path(&self) -> Option<String> {
        self.selected_entry().map(|entry| entry.path.clone())
    }

    /// Paths handed to the commit. Conflicted files cannot be committed with
    /// explicit paths, so they never appear here.
    pub fn included_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .zip(self.included.iter())
            .filter(|(entry, included)| **included && !matches!(entry.kind, ChangeKind::Conflict))
            .map(|(entry, _)| entry.path.clone())
            .collect()
    }

    pub fn included_count(&self) -> usize {
        self.included_paths().len()
    }

    /// Every committable file is ticked.
    pub fn all_included(&self) -> bool {
        self.entries
            .iter()
            .zip(self.included.iter())
            .filter(|(entry, _)| !matches!(entry.kind, ChangeKind::Conflict))
            .all(|(_, included)| *included)
    }

    /// Lines added and removed across every loaded diff.
    pub fn totals(&self) -> (usize, usize) {
        self.files
            .iter()
            .filter_map(|slot| slot.diff.as_ref())
            .fold((0, 0), |(adds, dels), diff| {
                (adds + diff.additions, dels + diff.deletions)
            })
    }

    pub fn can_commit(&self) -> bool {
        !self.busy && !self.message.trim().is_empty() && self.included_count() > 0
    }

    /// Why Commit is disabled, for its tooltip and the status line.
    pub fn commit_blocker(&self) -> Option<&'static str> {
        if self.busy {
            Some("Committing…")
        } else if self.included_count() == 0 {
            Some("Tick at least one file")
        } else if self.message.trim().is_empty() {
            Some("Write a commit message")
        } else {
            None
        }
    }

    pub fn toggle_included(&mut self, index: usize) {
        let conflicted = self
            .entries
            .get(index)
            .is_some_and(|entry| matches!(entry.kind, ChangeKind::Conflict));
        if conflicted {
            return;
        }
        if let Some(included) = self.included.get_mut(index) {
            *included = !*included;
            self.notice = None;
        }
    }

    /// Ticks every committable file, or clears them all when all are ticked.
    pub fn toggle_all(&mut self) {
        let value = !self.all_included();
        for (entry, included) in self.entries.iter().zip(self.included.iter_mut()) {
            if !matches!(entry.kind, ChangeKind::Conflict) {
                *included = value;
            }
        }
        self.notice = None;
    }

    /// Folds or unfolds a file's diff under its header.
    pub fn toggle_collapsed(&mut self, index: usize) {
        let Some(path) = self.entries.get(index).map(|entry| entry.path.clone()) else {
            return;
        };
        if !self.collapsed.remove(&path) {
            self.collapsed.insert(path);
        }
        self.sync_rows();
    }

    /// Shows the unchanged lines a gap stands for.
    pub fn expand_gap(&mut self, index: usize, gap: usize) {
        let Some(path) = self.entries.get(index).map(|entry| entry.path.clone()) else {
            return;
        };
        if self.expanded.insert((path, gap)) {
            self.sync_rows();
        }
    }

    /// Highlights a file and scrolls its header to the top.
    pub fn select(&mut self, index: usize) {
        if index >= self.entries.len() {
            return;
        }
        self.selected = index;
        self.list_scroll
            .scroll_to_item(index, gpui::ScrollStrategy::Center);
        if let Some(row) = self.header_row(index) {
            self.page.scroll_to(gpui::ListOffset {
                item_ix: row,
                offset_in_item: gpui::px(0.0),
            });
        }
    }

    /// Moves the highlight to the next or previous file, wrapping.
    pub fn move_selection(&mut self, delta: isize) {
        let count = self.entries.len();
        if count == 0 {
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        self.select(next);
    }

    pub fn header_row(&self, index: usize) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| *row == ViewRow::Header(index))
    }

    /// Clears the commit inputs after a successful commit.
    pub fn committed(&mut self, notice: String) {
        self.busy = false;
        self.message.clear();
        self.error = None;
        self.notice = Some(notice);
    }

    /// The page's rows for the current files, folds and unfolded gaps.
    pub fn build_rows(&self) -> Vec<ViewRow> {
        let mut rows = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            rows.push(ViewRow::Header(index));
            if self.collapsed.contains(&entry.path) {
                rows.push(ViewRow::End(index));
                continue;
            }
            match self.files[index].diff.as_ref() {
                Some(diff) if !diff.binary && !diff.lines.is_empty() => {
                    let gaps = diff.gaps();
                    for (hunk_index, hunk) in diff.hunks.iter().enumerate() {
                        self.push_gap(&mut rows, index, hunk_index, gaps[hunk_index].as_ref());
                        rows.extend(hunk.lines.clone().map(|line| ViewRow::Line(index, line)));
                    }
                    let last = diff.hunks.len();
                    self.push_gap(&mut rows, index, last, gaps[last].as_ref());
                }
                _ => rows.push(ViewRow::Note(index)),
            }
            rows.push(ViewRow::End(index));
        }
        rows
    }

    /// Whether a gap's lines can be shown (the file was read from disk).
    pub fn can_unfold(&self, index: usize, gap: &Gap) -> bool {
        self.files[index]
            .diff
            .as_ref()
            .and_then(|diff| diff.file_lines.as_ref())
            .is_some_and(|lines| lines.len() + 1 >= gap.new_start + gap.count)
    }

    fn push_gap(&self, rows: &mut Vec<ViewRow>, index: usize, gap_index: usize, gap: Option<&Gap>) {
        let Some(gap) = gap else {
            return;
        };
        let path = &self.entries[index].path;
        if self.can_unfold(index, gap) && self.expanded.contains(&(path.clone(), gap_index)) {
            rows.extend((gap.new_start..gap.new_start + gap.count).map(|new| {
                let old = (new as isize + gap.old_offset).max(1) as usize;
                ViewRow::Context(index, new, old)
            }));
        } else {
            rows.push(ViewRow::Gap(index, gap_index));
        }
    }

    /// Rebuilds the rows and tells the list only about the stretch that
    /// changed, so the scroll position holds while files load or fold.
    pub fn sync_rows(&mut self) {
        let new = self.build_rows();
        let old = &self.rows;
        if self.page.item_count() != old.len() {
            self.page.reset(new.len());
        } else {
            let prefix = old
                .iter()
                .zip(new.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let max_suffix = old.len().min(new.len()) - prefix;
            let suffix = old
                .iter()
                .rev()
                .zip(new.iter().rev())
                .take(max_suffix)
                .take_while(|(a, b)| a == b)
                .count();
            if prefix != old.len() || old.len() != new.len() {
                self.page
                    .splice(prefix..old.len() - suffix, new.len() - prefix - suffix);
            }
        }
        self.rows = new;
    }
}

/// Splits a repository path into its file name and parent directory.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(slash) => (&path[slash + 1..], &path[..slash]),
        None => (path, ""),
    }
}

/// Reads a changed file from disk for unfolding gaps, when it is small text.
pub fn read_context(repo: &std::path::Path, change: &FileChange) -> Option<String> {
    if matches!(change.kind, ChangeKind::Deleted) {
        return None;
    }
    let path = repo.join(&change.path);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONTEXT_FILE_BYTES {
        return None;
    }
    String::from_utf8(std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, kind: ChangeKind) -> FileChange {
        FileChange {
            path: path.into(),
            kind,
            staged: false,
        }
    }

    fn two_files() -> ReviewState {
        let mut state = ReviewState::default();
        state.begin_load("main");
        state.set_entries(vec![
            change("src/a.rs", ChangeKind::Modified),
            change("src/b.rs", ChangeKind::Added),
        ]);
        state
    }

    const DIFF: &str = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -3,3 +3,3 @@ fn main()
 keep
-let total = count + 1;
+let total = count + 2;
 tail
@@ -20,1 +20,2 @@
 end
+\tmore
";

    fn file_text() -> String {
        (1..=25).map(|n| format!("line {n}\n")).collect::<String>()
    }

    #[test]
    fn includes_everything_by_default_and_needs_a_message() {
        let mut state = two_files();
        assert_eq!(state.included_paths(), vec!["src/a.rs", "src/b.rs"]);
        assert_eq!(state.commit_blocker(), Some("Write a commit message"));
        state.message = "tidy".into();
        assert!(state.can_commit());

        state.toggle_included(1);
        assert_eq!(state.included_paths(), vec!["src/a.rs"]);
        state.toggle_all();
        assert_eq!(state.included_count(), 2);
        state.toggle_all();
        assert_eq!(state.included_count(), 0);
        assert_eq!(state.commit_blocker(), Some("Tick at least one file"));
    }

    #[test]
    fn diff_keeps_line_numbers_and_marks_changed_words() {
        let diff = PreparedDiff::build("src/a.rs", DIFF, Some(file_text()));
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(diff.hunks[0].heading.as_deref(), Some("fn main()"));
        let deleted = &diff.lines[1];
        assert_eq!(
            (deleted.kind, deleted.old, deleted.new),
            (DiffLineType::Deleted, Some(4), None)
        );
        let added = &diff.lines[2];
        assert_eq!(
            (added.kind, added.old, added.new),
            (DiffLineType::Added, None, Some(4))
        );
        // Only the changed digit is emphasized in each line.
        assert_eq!(&deleted.text[deleted.emphasis.clone().unwrap()], "1");
        assert_eq!(&added.text[added.emphasis.clone().unwrap()], "2");
        assert_eq!(diff.lines[5].text, "    more", "tabs become spaces");
        assert_eq!((diff.additions, diff.deletions), (2, 1));
        assert!(diff.highlights.is_some(), "Rust lines get syntax colors");
    }

    #[test]
    fn unrelated_line_pairs_are_not_word_marked() {
        assert_eq!(changed_span("alpha beta", "zzz"), (None, None));
        assert_eq!(changed_span("same", "same"), (None, None));
        assert_eq!(
            changed_span("foo(a, b)", "foo(a, c)"),
            (Some(7..8), Some(7..8))
        );
    }

    #[test]
    fn gaps_fold_unchanged_stretches_and_unfold_with_numbers() {
        let diff = PreparedDiff::build("src/a.rs", DIFF, Some(file_text()));
        let gaps = diff.gaps();
        assert_eq!(gaps.len(), 3);
        let first = gaps[0].clone().unwrap();
        assert_eq!((first.new_start, first.count), (1, 2));
        let middle = gaps[1].clone().unwrap();
        assert_eq!((middle.new_start, middle.count), (6, 14));
        let last = gaps[2].clone().unwrap();
        assert_eq!((last.new_start, last.count, last.old_offset), (22, 4, -1));

        let mut state = two_files();
        state.set_file_diff("src/a.rs", Ok(diff));
        assert_eq!(state.rows[0], ViewRow::Header(0));
        assert_eq!(state.rows[1], ViewRow::Gap(0, 0));
        assert!(state.rows.contains(&ViewRow::Gap(0, 2)));
        assert_eq!(state.page.item_count(), state.rows.len());

        state.expand_gap(0, 2);
        assert!(state.rows.contains(&ViewRow::Context(0, 22, 21)));
        assert!(!state.rows.contains(&ViewRow::Gap(0, 2)));
        assert_eq!(state.page.item_count(), state.rows.len());

        state.toggle_collapsed(0);
        assert_eq!(
            &state.rows[..3],
            &[ViewRow::Header(0), ViewRow::End(0), ViewRow::Header(1)]
        );
        assert_eq!(state.page.item_count(), state.rows.len());
    }

    #[test]
    fn deleted_files_have_no_gaps() {
        let raw = "\
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-one
-two
";
        let diff = PreparedDiff::build("gone.rs", raw, None);
        assert!(diff.gaps().iter().all(Option::is_none));
        assert_eq!(diff.lines.len(), 2);
    }

    #[test]
    fn reload_keeps_ticks_folds_and_selection_by_path() {
        let mut state = two_files();
        state.toggle_included(1);
        state.move_selection(1);
        state.toggle_collapsed(1);
        state.message = "keep me".into();

        state.begin_load("main");
        state.set_entries(vec![
            change("src/b.rs", ChangeKind::Added),
            change("src/c.rs", ChangeKind::Deleted),
        ]);
        assert_eq!(state.selected_path().as_deref(), Some("src/b.rs"));
        assert_eq!(state.included_paths(), vec!["src/c.rs"]);
        assert!(state.collapsed.contains("src/b.rs"));
        assert_eq!(state.message, "keep me");
        assert_eq!(state.page.item_count(), state.rows.len());
    }

    #[test]
    fn conflicted_files_are_never_committable() {
        let mut state = ReviewState::default();
        state.message = "msg".into();
        state.set_entries(vec![
            change("src/stuck.rs", ChangeKind::Conflict),
            change("src/fine.rs", ChangeKind::Modified),
        ]);
        assert_eq!(state.included_paths(), vec!["src/fine.rs"]);
        state.toggle_included(0);
        assert_eq!(state.included_paths(), vec!["src/fine.rs"]);
        state.toggle_all();
        assert!(state.included_paths().is_empty());
        assert!(!state.can_commit());
    }

    #[test]
    fn commit_clears_the_message_and_reports() {
        let mut state = two_files();
        state.message = "ship".into();
        state.busy = true;
        state.committed("Committed abc123".into());
        assert!(!state.busy);
        assert!(state.message.is_empty());
        assert_eq!(state.notice.as_deref(), Some("Committed abc123"));
    }

    #[test]
    fn splits_paths_into_name_and_folder() {
        assert_eq!(split_path("src/chat/mod.rs"), ("mod.rs", "src/chat"));
        assert_eq!(split_path("README.md"), ("README.md", ""));
    }
}
