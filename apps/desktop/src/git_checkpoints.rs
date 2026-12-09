//! Workspace checkpoints stored as git objects under
//! `refs/hex/checkpoints/<session>/…`.
//!
//! A checkpoint is a commit created from a throwaway index that stages the
//! entire work tree (`git add -A`, honouring `.gitignore`), so the user's real
//! index is never touched. Restoring rewrites the index and working tree to
//! that tree and removes files that were tracked at restore time but did not
//! exist in the checkpoint; untracked files created later are left alone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

/// Checkpoints retained per session before the oldest are pruned.
pub const MAX_CHECKPOINTS_PER_SESSION: usize = 25;

static INDEX_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub commit: String,
    pub label: String,
    pub created_at: i64,
}

fn ref_prefix(session: &str) -> String {
    let sanitized: String = session
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let sanitized = sanitized.trim_matches('-');
    let session = if sanitized.is_empty() {
        "workspace"
    } else {
        sanitized
    };
    format!("refs/hex/checkpoints/{session}/")
}

/// Snapshot the whole work tree and point a checkpoint ref at it.
pub fn capture(root: &Path, session: &str, label: &str) -> Result<Checkpoint, String> {
    let repo = repo_root(root)?;
    let index = temp_index_path();
    let result = capture_with_index(&repo, session, label, &index);
    let _ = std::fs::remove_file(&index);
    let _ = std::fs::remove_file(index.with_extension("lock"));
    result
}

fn capture_with_index(
    repo: &Path,
    session: &str,
    label: &str,
    index: &Path,
) -> Result<Checkpoint, String> {
    let head_output = git_env(repo, &["rev-parse", "HEAD"], &[])?;
    let head = head_output
        .status
        .success()
        .then(|| {
            String::from_utf8_lossy(&head_output.stdout)
                .trim()
                .to_string()
        })
        .filter(|head| !head.is_empty());
    let index_env = [("GIT_INDEX_FILE", index.to_string_lossy().to_string())];
    if head.is_some() {
        require_ok(
            git_env(repo, &["read-tree", "HEAD"], &index_env)?,
            "read-tree HEAD failed.",
        )?;
    } else {
        require_ok(
            git_env(repo, &["read-tree", "--empty"], &index_env)?,
            "read-tree failed.",
        )?;
    }
    require_ok(
        git_env(repo, &["add", "-A", "--", "."], &index_env)?,
        "staging the workspace failed.",
    )?;
    let tree = git_env(repo, &["write-tree"], &index_env)?;
    require_ok(tree.clone(), "git write-tree failed.")?;
    let tree_id = String::from_utf8_lossy(&tree.stdout).trim().to_string();

    let identity = [
        ("GIT_AUTHOR_NAME", "HEX Checkpoint".to_string()),
        ("GIT_AUTHOR_EMAIL", "checkpoint@hex.local".to_string()),
        ("GIT_COMMITTER_NAME", "HEX Checkpoint".to_string()),
        ("GIT_COMMITTER_EMAIL", "checkpoint@hex.local".to_string()),
    ];
    let subject = if label.trim().is_empty() {
        "Checkpoint".to_string()
    } else {
        label.trim().to_string()
    };
    let mut args = vec!["commit-tree", tree_id.as_str(), "-m", subject.as_str()];
    if let Some(head) = head.as_deref() {
        args.extend(["-p", head]);
    }
    let commit = git_env(repo, &args, &identity)?;
    require_ok(commit.clone(), "git commit-tree failed.")?;
    let commit_id = String::from_utf8_lossy(&commit.stdout).trim().to_string();

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let seq = INDEX_SEQ.fetch_add(1, Ordering::Relaxed);
    let reference = format!("{}{stamp}-{seq:06}", ref_prefix(session));
    require_ok(
        git(repo, &["update-ref", &reference, &commit_id])?,
        "could not record the checkpoint ref.",
    )?;
    prune(repo, session)?;
    Ok(Checkpoint {
        commit: commit_id,
        label: subject,
        created_at: stamp as i64,
    })
}

/// Lists this session's checkpoints, newest first.
pub fn list(root: &Path, session: &str) -> Result<Vec<Checkpoint>, String> {
    let repo = repo_root(root)?;
    let prefix = ref_prefix(session);
    let output = git(
        &repo,
        &[
            "for-each-ref",
            "--format=%(objectname)%00%(subject)%00%(committerdate:unix)%00%(refname)",
            prefix.as_str(),
        ],
    )?;
    require_ok(output.clone(), "could not list checkpoints.")?;
    let mut checkpoints: Vec<(i64, String, Checkpoint)> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            let commit = fields.next()?.to_string();
            let label = fields.next().unwrap_or_default().to_string();
            let created_at = fields
                .next()
                .and_then(|stamp| stamp.parse().ok())
                .unwrap_or(0);
            let reference = fields.next().unwrap_or_default().to_string();
            Some((
                created_at,
                reference,
                Checkpoint {
                    commit,
                    label,
                    created_at,
                },
            ))
        })
        .collect();
    // Same-second captures tie on committerdate; the zero-padded sequence in
    // the ref name breaks ties in capture order.
    checkpoints.sort_by(|a, b| (b.0, &b.1).cmp(&(a.0, &a.1)));
    Ok(checkpoints
        .into_iter()
        .map(|(_, _, checkpoint)| checkpoint)
        .collect())
}

/// Rewrites the index and work tree to the checkpoint tree. Files tracked at
/// restore time but absent from the checkpoint are deleted from disk.
pub fn restore(root: &Path, commit: &str) -> Result<(), String> {
    if commit.len() < 7 || commit.len() > 64 || !commit.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("Not a checkpoint commit.".to_string());
    }
    let repo = repo_root(root)?;
    let current = git(&repo, &["ls-files", "-z"])?;
    let checkpoint_files = git(&repo, &["ls-tree", "-r", "-z", "--name-only", commit])?;
    require_ok(
        checkpoint_files.clone(),
        "could not read the checkpoint tree.",
    )?;
    require_ok(
        git(&repo, &["read-tree", commit])?,
        "could not reset the index to the checkpoint.",
    )?;
    require_ok(
        git(&repo, &["checkout-index", "-a", "-f"])?,
        "could not write checkpoint files to the workspace.",
    )?;

    let keep: HashSet<&str> = std::str::from_utf8(&checkpoint_files.stdout)
        .unwrap_or_default()
        .split('\0')
        .filter(|path| !path.is_empty())
        .collect();
    for path in String::from_utf8_lossy(&current.stdout).split('\0') {
        if path.is_empty() || keep.contains(path) {
            continue;
        }
        let target = repo.join(path);
        if target.is_file() || target.is_symlink() {
            std::fs::remove_file(&target)
                .map_err(|err| format!("could not remove {path}: {err}"))?;
        }
    }
    Ok(())
}

fn prune(repo: &Path, session: &str) -> Result<(), String> {
    let prefix = ref_prefix(session);
    let output = git(
        repo,
        &[
            "for-each-ref",
            "--sort=committerdate",
            "--format=%(refname)",
            prefix.as_str(),
        ],
    )?;
    require_ok(output.clone(), "could not prune checkpoints.")?;
    let refs: Vec<&str> = std::str::from_utf8(&output.stdout)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .collect();
    if refs.len() <= MAX_CHECKPOINTS_PER_SESSION {
        return Ok(());
    }
    for reference in &refs[..refs.len() - MAX_CHECKPOINTS_PER_SESSION] {
        let _ = git(repo, &["update-ref", "-d", reference])?;
    }
    Ok(())
}

/// Removes every checkpoint ref for `session`. Called when a session is
/// deleted so checkpoint objects do not accumulate forever.
pub fn delete_refs(root: &Path, session: &str) -> Result<(), String> {
    let repo = repo_root(root)?;
    let prefix = ref_prefix(session);
    let output = git(
        &repo,
        &["for-each-ref", "--format=%(refname)", prefix.as_str()],
    )?;
    require_ok(output.clone(), "could not list checkpoint refs.")?;
    for reference in String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.is_empty())
    {
        let _ = git(&repo, &["update-ref", "-d", reference])?;
    }
    Ok(())
}

pub(crate) fn repo_root(root: &Path) -> Result<PathBuf, String> {
    let output = git(root, &["rev-parse", "--show-toplevel"])?;
    if !output.status.success() {
        return Err("Workspace is not a git repository.".to_string());
    }
    let top = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if top.is_empty() {
        return Err("Workspace is not a git repository.".to_string());
    }
    Ok(PathBuf::from(top))
}

fn temp_index_path() -> PathBuf {
    let seq = INDEX_SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("hex-checkpoint-index-{}-{seq}", std::process::id()))
}

fn require_ok(output: Output, fallback: &str) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    Err(if stderr.is_empty() {
        fallback.to_string()
    } else {
        stderr.to_string()
    })
}

fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
    git_env(root, args, &[])
}

fn git_env(root: &Path, args: &[&str], envs: &[(&str, String)]) -> Result<Output, String> {
    let mut command = Command::new("git");
    command.args(args).current_dir(root);
    for (key, value) in envs {
        command.env(key, value);
    }
    command
        .output()
        .map_err(|err| format!("Could not run git: {err}"))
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

    fn init_repo(root: &Path) -> bool {
        if !git_available() {
            return false;
        }
        let run = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        // Keep LF fixtures byte-exact on Windows runners with autocrlf on.
        run(&["config", "core.autocrlf", "false"]);
        run(&["config", "user.name", "Hex Test"]);
        run(&["config", "user.email", "hex@test.local"]);
        run(&["commit", "-q", "--allow-empty", "-m", "base"]);
        true
    }

    #[test]
    fn rejects_workspaces_that_are_not_git_repositories() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            capture(dir.path(), "sess", "before").unwrap_err(),
            "Workspace is not a git repository."
        );
        assert_eq!(
            list(dir.path(), "sess").unwrap_err(),
            "Workspace is not a git repository."
        );
    }

    #[test]
    fn rejects_non_checkpoint_commit_ids() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            restore(dir.path(), "--upload-pack=touch /tmp/pwned").unwrap_err(),
            "Not a checkpoint commit."
        );
        // 64 hex chars are valid SHA-256 object ids; beyond that is rejected.
        let sha256 = "a".repeat(64);
        assert_ne!(
            restore(dir.path(), &sha256).unwrap_err(),
            "Not a checkpoint commit."
        );
        assert_eq!(
            restore(dir.path(), &"a".repeat(65)).unwrap_err(),
            "Not a checkpoint commit."
        );
    }

    #[test]
    fn delete_refs_removes_the_sessions_checkpoints() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !init_repo(root) {
            return;
        }
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        capture(root, "sess-d", "Before turn").unwrap();
        assert_eq!(list(root, "sess-d").unwrap().len(), 1);

        delete_refs(root, "sess-d").unwrap();
        assert!(list(root, "sess-d").unwrap().is_empty());
        // Deleting an unknown session is a no-op.
        delete_refs(root, "other").unwrap();
    }

    #[test]
    fn captures_lists_and_restores_tracked_state() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !init_repo(root) {
            return;
        }
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        let first = capture(root, "sess-a", "Before turn 1").unwrap();
        assert!(!first.commit.is_empty());
        assert_eq!(first.label, "Before turn 1");

        // Drift: modify a tracked file and add a staged new file.
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        std::fs::write(root.join("b.txt"), "new\n").unwrap();
        Command::new("git")
            .args(["add", "--", "b.txt"])
            .current_dir(root)
            .output()
            .unwrap();

        let listed = list(root, "sess-a").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].commit, first.commit);

        restore(root, &first.commit).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "one\n"
        );
        assert!(
            !root.join("b.txt").exists(),
            "files added after the checkpoint are removed"
        );

        // Restoring is idempotent.
        restore(root, &first.commit).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "one\n"
        );
    }

    #[test]
    fn prunes_checkpoints_beyond_the_session_cap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !init_repo(root) {
            return;
        }
        for index in 0..(MAX_CHECKPOINTS_PER_SESSION + 3) {
            std::fs::write(root.join("a.txt"), format!("{index}\n")).unwrap();
            capture(root, "sess-b", &format!("cp {index}")).unwrap();
        }
        let listed = list(root, "sess-b").unwrap();
        assert_eq!(listed.len(), MAX_CHECKPOINTS_PER_SESSION);
        assert_eq!(
            listed[0].label,
            format!("cp {}", MAX_CHECKPOINTS_PER_SESSION + 2)
        );
    }
}
