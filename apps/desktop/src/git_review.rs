//! Read-only git inspection plus commit helpers backing the desktop
//! "Review changes" modal: parse `git status`, render per-file unified diffs,
//! and stage/commit an explicit set of paths.
//!
//! Every command runs with `current_dir(root)` and passes user-supplied paths
//! after a `--` separator so nothing can be read as a git option; commit
//! messages travel as a single `-m` argument, never through a shell.

use std::path::Path;
use std::process::{Command, Output};

use crate::git_checkpoints;

/// Diffs larger than this are truncated before reaching the renderer.
pub const MAX_DIFF_BYTES: usize = 400_000;
/// Upper bound on a commit message typed in the app.
pub const MAX_COMMIT_MESSAGE_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl ChangeKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Conflict => "!",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Untracked => "untracked",
            Self::Conflict => "conflicted",
        }
    }

    /// Classifies a porcelain status pair. `index_status`/`worktree_status`
    /// are the two letters `git status --porcelain` reports.
    fn from_statuses(index_status: char, worktree_status: char) -> Option<Self> {
        // Unmerged pairs: UU AA DD AU UA DU UD. Anything with a worktree `U`
        // or two identical add/delete letters is a conflict.
        let conflict = index_status == 'U'
            || worktree_status == 'U'
            || (index_status == 'A' && worktree_status == 'A')
            || (index_status == 'D' && worktree_status == 'D');
        if conflict {
            return Some(Self::Conflict);
        }
        match if index_status == ' ' || index_status == '?' {
            worktree_status
        } else {
            index_status
        } {
            'M' | 'T' => Some(Self::Modified),
            'A' => Some(Self::Added),
            'D' => Some(Self::Deleted),
            'R' | 'C' => Some(Self::Renamed),
            '?' => Some(Self::Untracked),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Repository-root-relative path, exactly as git reports it.
    pub path: String,
    pub kind: ChangeKind,
    /// True when the change is already in the index (staged).
    pub staged: bool,
}

/// Parses `git status --porcelain=v1 -z` output. Records are NUL-separated;
/// rename/copy entries carry the original path as the following record.
pub fn parse_porcelain(output: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut records = output.split('\0').filter(|record| !record.is_empty());
    while let Some(record) = records.next() {
        let mut statuses = record.chars();
        let (Some(index_status), Some(worktree_status)) = (statuses.next(), statuses.next()) else {
            continue;
        };
        let Some(path) = record.get(3..).filter(|path| !path.is_empty()) else {
            continue;
        };
        if matches!(index_status, 'R' | 'C') || matches!(worktree_status, 'R' | 'C') {
            // Original path of a rename/copy; not shown in the picker.
            records.next();
        }
        let Some(kind) = ChangeKind::from_statuses(index_status, worktree_status) else {
            continue;
        };
        changes.push(FileChange {
            path: path.to_string(),
            kind,
            staged: index_status != ' '
                && index_status != '?'
                && !matches!(kind, ChangeKind::Conflict),
        });
    }
    changes
}

/// Lists every changed path in the repository containing `root`, reported
/// relative to the repository root.
pub fn load_changes(root: &Path) -> Result<Vec<FileChange>, String> {
    let repo = git_checkpoints::repo_root(root)?;
    let output = git(
        &repo,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    if !output.status.success() {
        return Err(failure(&output, "Could not read git status."));
    }
    Ok(parse_porcelain(&String::from_utf8_lossy(&output.stdout)))
}

/// Unified diff of what committing the change would record. Tracked files are
/// diffed against `HEAD` so staged and unstaged edits both show; untracked
/// files are diffed against `/dev/null`.
pub fn file_diff(root: &Path, change: &FileChange) -> Result<String, String> {
    let repo = git_checkpoints::repo_root(root)?;
    let head = git(&repo, &["rev-parse", "--verify", "HEAD"])?;
    let has_head = head.status.success();
    if !has_head || change.kind == ChangeKind::Untracked {
        // No commits yet (or untracked): the content a commit would record is
        // the file itself.
        let output = git(
            &repo,
            &[
                "diff",
                "--no-color",
                "--no-index",
                "--",
                "/dev/null",
                change.path.as_str(),
            ],
        )?;
        if !output.status.success() && output.status.code() != Some(1) {
            return Err(failure(&output, "Could not read the file diff."));
        }
        return Ok(truncate_diff(
            String::from_utf8_lossy(&output.stdout).into_owned(),
        ));
    }
    let pathspec = literal_pathspec(change.path.as_str());
    let output = git(
        &repo,
        &["diff", "--no-color", "HEAD", "--", pathspec.as_str()],
    )?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(failure(&output, "Could not read the file diff."));
    }
    Ok(truncate_diff(
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

/// Stages the given paths and commits exactly those paths, leaving any other
/// staged work in the index untouched. Returns the short commit hash.
pub fn commit(root: &Path, message: &str, paths: &[String]) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("Write a commit message first.".to_string());
    }
    if message.chars().count() > MAX_COMMIT_MESSAGE_CHARS {
        return Err(format!(
            "Commit message is longer than {MAX_COMMIT_MESSAGE_CHARS} characters."
        ));
    }
    if paths.is_empty() {
        return Err("Select at least one changed file.".to_string());
    }
    let repo = git_checkpoints::repo_root(root)?;
    let pathspecs: Vec<String> = paths.iter().map(|path| literal_pathspec(path)).collect();
    let mut add = vec!["add", "-A", "--"];
    add.extend(pathspecs.iter().map(String::as_str));
    let output = git(&repo, &add)?;
    if !output.status.success() {
        return Err(failure(&output, "git add failed."));
    }
    let mut args = vec!["commit", "-m", message, "--"];
    args.extend(pathspecs.iter().map(String::as_str));
    let output = git(&repo, &args)?;
    if !output.status.success() {
        return Err(failure(&output, "git commit failed."));
    }
    let output = git(&repo, &["rev-parse", "--short", "HEAD"])?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Stages the given paths in the index (`git add -A -- <paths>`).
pub fn stage_paths(root: &Path, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("Select at least one changed file.".to_string());
    }
    let repo = git_checkpoints::repo_root(root)?;
    let pathspecs: Vec<String> = paths.iter().map(|path| literal_pathspec(path)).collect();
    let mut args = vec!["add", "-A", "--"];
    args.extend(pathspecs.iter().map(String::as_str));
    let output = git(&repo, &args)?;
    if !output.status.success() {
        return Err(failure(&output, "git add failed."));
    }
    Ok(())
}

/// Unstages the given paths (`git restore --staged -- <paths>`). For a new
/// repository without HEAD, falls back to `git rm --cached`.
pub fn unstage_paths(root: &Path, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("Select at least one changed file.".to_string());
    }
    let repo = git_checkpoints::repo_root(root)?;
    let pathspecs: Vec<String> = paths.iter().map(|path| literal_pathspec(path)).collect();
    let head = git(&repo, &["rev-parse", "--verify", "HEAD"])?;
    let (cmd, label): (&[&str], &str) = if head.status.success() {
        (
            &["restore", "--staged", "--"],
            "git restore --staged failed.",
        )
    } else {
        (&["rm", "--cached", "-q", "--"], "git rm --cached failed.")
    };
    let mut args: Vec<&str> = cmd.to_vec();
    args.extend(pathspecs.iter().map(String::as_str));
    let output = git(&repo, &args)?;
    if !output.status.success() {
        return Err(failure(&output, label));
    }
    Ok(())
}

/// Wraps a repository-relative path as a literal pathspec so names starting
/// with `:` (pathspec magic) or `-` are never reinterpreted by git.
fn literal_pathspec(path: &str) -> String {
    format!(":(literal){path}")
}

fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|err| format!("Could not run git: {err}"))
}

fn failure(output: &Output, fallback: &str) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        fallback.to_string()
    } else {
        stderr.to_string()
    }
}

fn truncate_diff(mut diff: String) -> String {
    if diff.len() <= MAX_DIFF_BYTES {
        return diff;
    }
    let mut cut = MAX_DIFF_BYTES;
    while cut > 0 && !diff.is_char_boundary(cut) {
        cut -= 1;
    }
    diff.truncate(cut);
    diff.push_str("\n… diff truncated …\n");
    diff
}

/// Splits a unified diff into per-hunk patches, each including the file header.
/// Returns an empty vec for empty/binary/unparseable diffs.
pub fn split_unified_hunks(diff: &str) -> Vec<String> {
    if diff.trim().is_empty() || diff.contains("Binary files ") {
        return Vec::new();
    }
    let lines: Vec<&str> = diff.lines().collect();
    let mut header_end = 0usize;
    while header_end < lines.len() && !lines[header_end].starts_with("@@") {
        header_end += 1;
    }
    if header_end >= lines.len() {
        return Vec::new();
    }
    let header = lines[..header_end].join("\n");
    let mut hunks = Vec::new();
    let mut i = header_end;
    while i < lines.len() {
        if !lines[i].starts_with("@@") {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < lines.len() && !lines[i].starts_with("@@") && !lines[i].starts_with("diff --git ")
        {
            i += 1;
        }
        let mut patch = String::new();
        patch.push_str(&header);
        patch.push('\n');
        for line in &lines[start..i] {
            patch.push_str(line);
            patch.push('\n');
        }
        hunks.push(patch);
    }
    hunks
}

/// Applies a unified patch to the git index (stage selected hunk).
pub fn stage_patch(root: &Path, patch: &str) -> Result<(), String> {
    apply_patch(
        root,
        patch,
        &["apply", "--cached", "--whitespace=nowarn", "-"],
        "git apply --cached failed.",
    )
}

/// Reverses a unified patch from the git index (unstage selected hunk).
pub fn unstage_patch(root: &Path, patch: &str) -> Result<(), String> {
    apply_patch(
        root,
        patch,
        &["apply", "--cached", "--reverse", "--whitespace=nowarn", "-"],
        "git apply --cached --reverse failed.",
    )
}

fn apply_patch(root: &Path, patch: &str, args: &[&str], fallback: &str) -> Result<(), String> {
    if patch.trim().is_empty() {
        return Err("No diff hunk selected.".to_string());
    }
    let repo = git_checkpoints::repo_root(root)?;
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(&repo);
    cmd.stdin(std::process::Stdio::piped());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Could not run git: {err}"))?;
    if let Some(stdin) = child.stdin.as_mut() {
        use std::io::Write;
        stdin
            .write_all(patch.as_bytes())
            .map_err(|err| format!("Could not write patch to git: {err}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("Could not run git: {err}"))?;
    if !output.status.success() {
        return Err(failure(&output, fallback));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn parses_porcelain_records_with_renames_and_statuses() {
        let output = " M src/a.rs\0?? notes.md\0R  new name.rs\0old name.rs\0MM src/b.rs\0";
        let changes = parse_porcelain(output);
        assert_eq!(
            changes,
            vec![
                FileChange {
                    path: "src/a.rs".into(),
                    kind: ChangeKind::Modified,
                    staged: false,
                },
                FileChange {
                    path: "notes.md".into(),
                    kind: ChangeKind::Untracked,
                    staged: false,
                },
                FileChange {
                    path: "new name.rs".into(),
                    kind: ChangeKind::Renamed,
                    staged: true,
                },
                FileChange {
                    path: "src/b.rs".into(),
                    kind: ChangeKind::Modified,
                    staged: true,
                },
            ]
        );
    }

    #[test]
    fn rejects_empty_commit_inputs_before_touching_git() {
        let root = Path::new("/nonexistent");
        assert_eq!(
            commit(root, "  ", &["a".into()]).unwrap_err(),
            "Write a commit message first."
        );
        assert_eq!(
            commit(root, "message", &[]).unwrap_err(),
            "Select at least one changed file."
        );
    }

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn init_repo(root: &Path) {
        let run = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?} failed");
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "Hex Test"]);
        run(&["config", "user.email", "hex@test.local"]);
    }

    #[test]
    fn reviews_and_commits_only_the_selected_files() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        std::fs::write(root.join("b.txt"), "other\n").unwrap();

        let changes = load_changes(root).unwrap();
        assert_eq!(changes.len(), 2);
        assert!(changes
            .iter()
            .all(|change| change.kind == ChangeKind::Untracked));

        let diff = file_diff(root, &changes[0]).unwrap();
        assert!(diff.contains("+hello"), "diff was: {diff}");

        let hash = commit(root, "first", &["a.txt".into()]).unwrap();
        assert!(!hash.is_empty());

        let remaining = load_changes(root).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].path, "b.txt");

        let log = Command::new("git")
            .args(["log", "--format=%s"])
            .current_dir(root)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "first");
    }

    fn run_git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
    }

    #[test]
    fn shows_the_worktree_content_a_commit_would_record() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        std::fs::write(root.join("b.txt"), "old\n").unwrap();
        run_git(root, &["add", "--", "a.txt", "b.txt"]);
        run_git(root, &["commit", "-q", "-m", "base"]);

        // Partially staged file: "two" staged, "three" left in the work tree.
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        run_git(root, &["add", "--", "a.txt"]);
        std::fs::write(root.join("a.txt"), "three\n").unwrap();
        // b.txt keeps hunk-level staging that must survive committing a.txt.
        std::fs::write(root.join("b.txt"), "new\n").unwrap();
        run_git(root, &["add", "--", "b.txt"]);

        let changes = load_changes(root).unwrap();
        let staged = changes
            .iter()
            .find(|change| change.path == "a.txt")
            .unwrap();
        assert!(staged.staged);
        let diff = file_diff(root, staged).unwrap();
        assert!(diff.contains("+three"), "diff was: {diff}");
        assert!(
            !diff.contains("+two"),
            "diff must not show stale staged text: {diff}"
        );

        commit(root, "only a", &["a.txt".into()]).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "three\n"
        );

        // b.txt keeps its staged entry after committing a different path.
        let cached = Command::new("git")
            .args(["diff", "--cached", "--name-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&cached.stdout).trim(), "b.txt");
    }

    #[test]
    fn classifies_merge_conflicts_as_conflicted() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        std::fs::write(root.join("a.txt"), "base\n").unwrap();
        run_git(root, &["add", "--", "a.txt"]);
        run_git(root, &["commit", "-q", "-m", "base"]);
        run_git(root, &["checkout", "-q", "-b", "side"]);
        std::fs::write(root.join("a.txt"), "side\n").unwrap();
        run_git(root, &["commit", "-q", "-am", "side"]);
        run_git(root, &["checkout", "-q", "main"]);
        std::fs::write(root.join("a.txt"), "main\n").unwrap();
        run_git(root, &["commit", "-q", "-am", "main"]);
        let merge = Command::new("git")
            .args(["merge", "side"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(!merge.status.success(), "expected a conflict");

        let changes = load_changes(root).unwrap();
        let conflicted = changes
            .iter()
            .find(|change| change.path == "a.txt")
            .unwrap();
        assert_eq!(conflicted.kind, ChangeKind::Conflict);
        assert!(!conflicted.staged);
    }

    #[test]
    fn commits_from_a_repository_subdirectory() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "one\n").unwrap();
        run_git(root, &["add", "--", "src/lib.rs"]);
        run_git(root, &["commit", "-q", "-m", "base"]);

        let workspace = root.join("src");
        std::fs::write(workspace.join("lib.rs"), "two\n").unwrap();
        let changes = load_changes(&workspace).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "src/lib.rs");

        let diff = file_diff(&workspace, &changes[0]).unwrap();
        assert!(diff.contains("+two"), "diff was: {diff}");

        commit(&workspace, "from subdir", &["src/lib.rs".into()]).unwrap();
        assert_eq!(
            std::fs::read_to_string(workspace.join("lib.rs")).unwrap(),
            "two\n"
        );
        let dirty = load_changes(&workspace).unwrap();
        assert!(dirty.is_empty());
    }

    // Windows does not allow `:` in file names.
    #[cfg(unix)]
    #[test]
    fn colon_prefixed_paths_commit_as_literals() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        std::fs::write(root.join(":weird.txt"), "content\n").unwrap();

        let changes = load_changes(root).unwrap();
        assert_eq!(changes[0].path, ":weird.txt");
        let diff = file_diff(root, &changes[0]).unwrap();
        assert!(diff.contains("+content"), "diff was: {diff}");

        commit(root, "weird", &[":weird.txt".into()]).unwrap();
        let files = Command::new("git")
            .args(["ls-files"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&files.stdout).contains(":weird.txt"));
    }

    #[test]
    fn stage_and_unstage_paths_updates_index() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        std::fs::write(root.join("b.txt"), "other\n").unwrap();

        stage_paths(root, &["a.txt".into()]).unwrap();
        let changes = load_changes(root).unwrap();
        let a = changes.iter().find(|c| c.path == "a.txt").unwrap();
        let b = changes.iter().find(|c| c.path == "b.txt").unwrap();
        assert!(a.staged, "a.txt should be staged: {changes:?}");
        assert!(!b.staged, "b.txt should remain unstaged: {changes:?}");

        unstage_paths(root, &["a.txt".into()]).unwrap();
        let changes = load_changes(root).unwrap();
        let a = changes.iter().find(|c| c.path == "a.txt").unwrap();
        assert!(
            !a.staged,
            "a.txt should be unstaged after restore: {changes:?}"
        );
    }

    #[test]
    fn split_unified_hunks_extracts_patch_per_hunk() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
-fn a() {}
+fn a() { println!(\"a\"); }
 fn keep() {}
 fn b() {}
@@ -10,3 +10,3 @@
 fn x() {}
-fn y() {}
+fn y() { println!(\"y\"); }
 fn z() {}
";
        let hunks = split_unified_hunks(diff);
        assert_eq!(hunks.len(), 2);
        assert!(hunks[0].contains("diff --git a/src/lib.rs b/src/lib.rs"));
        assert!(hunks[0].contains("@@ -1,3 +1,3 @@"));
        assert!(hunks[0].contains("+fn a()"));
        assert!(!hunks[0].contains("+fn y()"));
        assert!(hunks[1].contains("@@ -10,3 +10,3 @@"));
        assert!(hunks[1].contains("+fn y()"));
    }

    #[test]
    fn stage_and_unstage_patch_applies_single_hunk() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_repo(root);
        let original = (1..=20).map(|n| format!("line {n}\n")).collect::<String>();
        std::fs::write(root.join("file.txt"), &original).unwrap();
        stage_paths(root, &["file.txt".into()]).unwrap();
        commit(root, "init file", &["file.txt".into()]).unwrap();

        let mut edited: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
        edited[1] = "line 2 changed".to_string(); // hunk 1
        edited[17] = "line 18 changed".to_string(); // hunk 2
        std::fs::write(root.join("file.txt"), edited.join("\n") + "\n").unwrap();

        let change = load_changes(root)
            .unwrap()
            .into_iter()
            .find(|c| c.path == "file.txt")
            .unwrap();
        let diff = file_diff(root, &change).unwrap();
        let hunks = split_unified_hunks(&diff);
        assert_eq!(hunks.len(), 2, "expected two hunks, diff was:\n{diff}");

        stage_patch(root, &hunks[0]).unwrap();
        let staged = git(root, &["diff", "--cached", "--", "file.txt"]).unwrap();
        let staged = String::from_utf8_lossy(&staged.stdout);
        assert!(staged.contains("line 2 changed"), "staged diff: {staged}");
        assert!(
            !staged.contains("line 18 changed"),
            "only first hunk should be staged: {staged}"
        );

        let unstaged = git(root, &["diff", "--", "file.txt"]).unwrap();
        let unstaged = String::from_utf8_lossy(&unstaged.stdout);
        assert!(
            unstaged.contains("line 18 changed"),
            "second hunk should remain unstaged: {unstaged}"
        );

        unstage_patch(root, &hunks[0]).unwrap();
        let staged_after = git(root, &["diff", "--cached", "--", "file.txt"]).unwrap();
        assert!(String::from_utf8_lossy(&staged_after.stdout)
            .trim()
            .is_empty());
    }
}
