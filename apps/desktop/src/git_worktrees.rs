//! Git worktree management for parallel agent sessions.
//!
//! Worktrees let one checkout host multiple working directories/branches. Hex
//! uses them as a lightweight way to run parallel sessions against the same
//! repository without stashing or branch-switching the active workspace.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::{Deserialize, Serialize};

use crate::git_checkpoints;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: String,
    pub head: String,
    pub branch: String,
    pub bare: bool,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
}

impl WorktreeInfo {
    pub fn display_branch(&self) -> &str {
        if self.detached {
            "(detached)"
        } else if self.branch.is_empty() {
            "(unknown)"
        } else {
            self.branch.as_str()
        }
    }

    pub fn is_current(&self, current: &Path) -> bool {
        same_path(Path::new(&self.path), current)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub fn list_worktrees(root: &Path) -> Result<Vec<WorktreeInfo>, String> {
    let repo = git_checkpoints::repo_root(root)?;
    let output = git(&repo, &["worktree", "list", "--porcelain"])?;
    if !output.status.success() {
        return Err(failure(&output, "Could not list git worktrees."));
    }
    Ok(parse_porcelain(&String::from_utf8_lossy(&output.stdout)))
}

pub fn create_worktree(root: &Path, path: &Path, branch: &str) -> Result<WorktreeInfo, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("Worktree branch name is required.".to_string());
    }
    if branch.chars().any(char::is_whitespace) {
        return Err("Branch name cannot contain whitespace.".to_string());
    }
    let repo = git_checkpoints::repo_root(root)?;
    let path_str = path.to_string_lossy().to_string();
    let output = git(&repo, &["worktree", "add", "-b", branch, &path_str])?;
    if !output.status.success() {
        return Err(failure(&output, "Could not create git worktree."));
    }
    let worktrees = list_worktrees(&repo)?;
    worktrees
        .into_iter()
        .find(|wt| same_path(Path::new(&wt.path), path))
        .ok_or_else(|| "Worktree was created but could not be read back.".to_string())
}

/// Creates a worktree for an existing local branch (no `-b`).
pub fn create_worktree_for_existing_branch(
    root: &Path,
    path: &Path,
    branch: &str,
) -> Result<WorktreeInfo, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("Branch name is required.".to_string());
    }
    let repo = git_checkpoints::repo_root(root)?;
    let path_str = path.to_string_lossy().to_string();
    let output = git(&repo, &["worktree", "add", &path_str, branch])?;
    if !output.status.success() {
        return Err(failure(
            &output,
            "Could not create git worktree for branch.",
        ));
    }
    let worktrees = list_worktrees(&repo)?;
    worktrees
        .into_iter()
        .find(|wt| same_path(Path::new(&wt.path), path))
        .ok_or_else(|| "Worktree was created but could not be read back.".to_string())
}

pub fn list_local_branches(root: &Path) -> Result<Vec<String>, String> {
    let repo = git_checkpoints::repo_root(root)?;
    let output = git(
        &repo,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )?;
    if !output.status.success() {
        return Err(failure(&output, "Could not list git branches."));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect())
}

pub fn worktree_is_dirty(path: &Path) -> Result<bool, String> {
    let output = git(path, &["status", "--porcelain"])?;
    if !output.status.success() {
        return Err(failure(&output, "Could not read worktree status."));
    }
    Ok(!String::from_utf8_lossy(&output.stdout).trim().is_empty())
}

pub fn remove_worktree(root: &Path, path: &Path, force: bool) -> Result<(), String> {
    let repo = git_checkpoints::repo_root(root)?;
    let path_str = path.to_string_lossy().to_string();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&path_str);
    let output = git(&repo, &args)?;
    if !output.status.success() {
        return Err(failure(&output, "Could not remove git worktree."));
    }
    Ok(())
}

pub fn suggested_worktree_path(root: &Path, branch: &str) -> Result<PathBuf, String> {
    let repo = git_checkpoints::repo_root(root)?;
    let parent = repo
        .parent()
        .ok_or_else(|| "Repository has no parent directory for a sibling worktree.".to_string())?;
    let repo_name = repo
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("workspace");
    let slug = slugify_branch(branch);
    let base = if slug.is_empty() {
        format!("{repo_name}-worktree")
    } else {
        format!("{repo_name}-{slug}")
    };
    let mut candidate = parent.join(&base);
    let mut n = 2usize;
    while candidate.exists() {
        candidate = parent.join(format!("{base}-{n}"));
        n += 1;
    }
    Ok(candidate)
}

fn slugify_branch(branch: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in branch.trim().chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            Some(ch.to_ascii_lowercase())
        } else if matches!(ch, '/' | '\\' | '_' | '.' | ' ' | '-') {
            Some('-')
        } else {
            None
        };
        let Some(ch) = mapped else { continue };
        if ch == '-' {
            if last_dash || out.is_empty() {
                last_dash = true;
                continue;
            }
            last_dash = true;
            out.push(ch);
        } else {
            last_dash = false;
            out.push(ch);
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn parse_porcelain(output: &str) -> Vec<WorktreeInfo> {
    let mut worktrees = Vec::new();
    let mut current: Option<WorktreeInfo> = None;
    for line in output.lines() {
        if line.is_empty() {
            if let Some(wt) = current.take() {
                worktrees.push(wt);
            }
            continue;
        }
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                worktrees.push(wt);
            }
            current = Some(WorktreeInfo {
                path: path.to_string(),
                head: String::new(),
                branch: String::new(),
                bare: false,
                detached: false,
                locked: false,
                prunable: false,
            });
            continue;
        }
        let Some(wt) = current.as_mut() else { continue };
        if let Some(head) = line.strip_prefix("HEAD ") {
            wt.head = head.to_string();
        } else if let Some(branch) = line.strip_prefix("branch ") {
            wt.branch = branch
                .strip_prefix("refs/heads/")
                .unwrap_or(branch)
                .to_string();
        } else if line == "bare" {
            wt.bare = true;
        } else if line == "detached" {
            wt.detached = true;
        } else if line.starts_with("locked") {
            wt.locked = true;
        } else if line.starts_with("prunable") {
            wt.prunable = true;
        }
    }
    if let Some(wt) = current {
        worktrees.push(wt);
    }
    worktrees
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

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
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "Hex Test"]);
        run(&["config", "user.email", "hex@test.local"]);
        std::fs::write(root.join("README.md"), "hello\n").unwrap();
        run(&["add", "README.md"]);
        run(&["commit", "-q", "-m", "init"]);
    }

    #[test]
    fn parses_porcelain_worktree_list() {
        let output = "worktree /repo\nHEAD abc123\nbranch refs/heads/main\n\nworktree /repo/.worktrees/feature\nHEAD def456\nbranch refs/heads/feature/x\ndetached\nlocked reason\n\n";
        let worktrees = parse_porcelain(output);
        assert_eq!(worktrees.len(), 2);
        assert_eq!(worktrees[0].path, "/repo");
        assert_eq!(worktrees[0].branch, "main");
        assert!(!worktrees[0].locked);
        assert_eq!(worktrees[1].display_branch(), "(detached)");
        assert!(worktrees[1].locked);
    }

    #[test]
    fn slugifies_branch_names() {
        assert_eq!(slugify_branch("feature/my thing"), "feature-my-thing");
        assert_eq!(slugify_branch("  A_B..C  "), "a-b-c");
        assert_eq!(slugify_branch("///"), "");
    }

    #[test]
    fn create_list_remove_worktree_round_trip() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        init_repo(&root);

        let listed = list_worktrees(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].is_current(&root));

        let wt_path = suggested_worktree_path(&root, "feature/parallel").unwrap();
        assert!(wt_path.to_string_lossy().contains("repo-feature-parallel"));

        let created = create_worktree(&root, &wt_path, "feature/parallel").unwrap();
        assert_eq!(created.branch, "feature/parallel");
        assert!(wt_path.exists());

        let listed = list_worktrees(&root).unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|wt| wt.branch == "feature/parallel"));

        remove_worktree(&root, &wt_path, false).unwrap();
        let listed = list_worktrees(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(!wt_path.exists());
    }

    #[test]
    fn create_worktree_from_existing_branch_and_dirty_check() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        init_repo(&root);

        // create a branch
        let out = Command::new("git")
            .args(["branch", "feature/existing"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(out.status.success());

        let branches = list_local_branches(&root).unwrap();
        assert!(branches.iter().any(|b| b == "feature/existing"));

        let wt_path = suggested_worktree_path(&root, "feature/existing").unwrap();
        let created =
            create_worktree_for_existing_branch(&root, &wt_path, "feature/existing").unwrap();
        assert_eq!(created.branch, "feature/existing");
        assert!(!worktree_is_dirty(&wt_path).unwrap());

        std::fs::write(wt_path.join("dirty.txt"), "x").unwrap();
        assert!(worktree_is_dirty(&wt_path).unwrap());

        // removal should fail when dirty without force
        let err = remove_worktree(&root, &wt_path, false).unwrap_err();
        assert!(!err.is_empty());
        remove_worktree(&root, &wt_path, true).unwrap();
        assert!(!wt_path.exists());
    }
}
