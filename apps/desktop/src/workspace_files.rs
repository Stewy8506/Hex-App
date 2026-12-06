//! Bounded workspace file listing for composer `@`-mentions.

use std::path::Path;

/// Upper bound on indexed files; large workspaces degrade to a prefix of the
/// tree rather than unbounded memory.
pub const MAX_FILES: usize = 8_000;
/// Maximum displayed matches in the mention popover.
pub const MAX_MATCHES: usize = 8;

const MAX_DEPTH: usize = 12;
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hex",
    "target",
    "node_modules",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "coverage",
    "__pycache__",
];

/// Lists files for the in-app file browser, honoring `.gitignore` and the
/// same hidden/noisy-directory rules as [`scan`].
pub fn scan_visible(workspace: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let walker = ignore::WalkBuilder::new(workspace)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(false)
        .parents(true)
        .max_depth(Some(MAX_DEPTH))
        .filter_entry(|entry| {
            !entry
                .file_type()
                .is_some_and(|file_type| file_type.is_dir())
                || !SKIP_DIRS.contains(&entry.file_name().to_string_lossy().as_ref())
        })
        .build();
    for entry in walker.flatten() {
        if files.len() >= MAX_FILES {
            break;
        }
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_file())
        {
            continue;
        }
        if let Ok(relative) = entry.path().strip_prefix(workspace) {
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    files.sort();
    files
}

/// Lists non-hidden files under `workspace` as slash-separated relative paths.
pub fn scan(workspace: &Path) -> Vec<String> {
    let mut files = Vec::new();
    walk(workspace, workspace, 0, &mut files);
    files.sort();
    files
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            walk(root, &entry.path(), depth + 1, out);
        } else if file_type.is_file() {
            if let Ok(relative) = entry.path().strip_prefix(root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
        if out.len() >= MAX_FILES {
            return;
        }
    }
}

/// Detects an in-progress `@token` ending at `cursor`. Returns the byte index
/// of the `@` and the query typed after it (possibly empty).
pub fn mention_token(content: &str, cursor: usize) -> Option<(usize, String)> {
    let cursor = cursor.min(content.len());
    let mut start = cursor;
    for (index, ch) in content[..cursor].char_indices().rev() {
        if is_token_char(ch) {
            start = index;
        } else {
            break;
        }
    }
    if start == 0 {
        return None;
    }
    let at = start - 1;
    // `at` can land inside a multibyte character when a non-token char (emoji,
    // smart quote) directly precedes the token; only an ASCII `@` can start a
    // mention, so a non-boundary byte means there is none here.
    if !content.is_char_boundary(at) || !content[at..].starts_with('@') {
        return None;
    }
    if at > 0 && !content[..at].ends_with(char::is_whitespace) {
        return None;
    }
    Some((at, content[start..cursor].to_string()))
}

fn is_token_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-' | '\\')
}

/// Ranks files against `query` by case-insensitive subsequence match:
/// matching basename and earlier start positions score higher.
pub fn rank(files: &[String], query: &str, limit: usize) -> Vec<String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return files.iter().take(limit).cloned().collect();
    }
    let mut scored: Vec<(u8, usize, usize, &String)> = Vec::new();
    for file in files {
        let lower = file.to_lowercase();
        let basename_start = lower.rfind('/').map(|index| index + 1).unwrap_or(0);
        let basename = &lower[basename_start..];
        let (score, position) = if basename.starts_with(&needle) {
            (0u8, basename_start)
        } else if let Some(offset) = subsequence_position(basename, &needle) {
            (1, basename_start + offset)
        } else if let Some(position) = subsequence_position(&lower, &needle) {
            (2, position)
        } else {
            continue;
        };
        scored.push((score, position, file.len(), file));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(b.3))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, _, file)| file.clone())
        .collect()
}

/// Extracts sorted unique relative folder paths (e.g. `src/`, `src/ui/`) from scanned files.
pub fn folders_from_files(files: &[String]) -> Vec<String> {
    let mut dirs = std::collections::BTreeSet::new();
    for file in files {
        let mut idx = 0;
        while let Some(slash) = file[idx..].find('/') {
            let end = idx + slash + 1;
            dirs.insert(file[..end].to_string());
            idx = end;
        }
    }
    dirs.into_iter().collect()
}

/// Fuzzy-scores `haystack` against `needle`:
/// `0` = exact prefix, `1` = word/path-segment prefix, `2` = contiguous substring, `3` = subsequence.
pub fn fuzzy_score(haystack: &str, needle: &str) -> Option<(u8, usize, usize)> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Some((0, 0, haystack.len()));
    }
    let lower = haystack.to_lowercase();
    if lower.starts_with(&needle) {
        return Some((0, 0, haystack.len()));
    }
    if let Some(pos) = lower.find(&needle) {
        let at_boundary = pos == 0
            || matches!(
                lower[..pos].chars().last(),
                Some('/' | '_' | '-' | ' ' | '.')
            );
        return Some((if at_boundary { 1 } else { 2 }, pos, haystack.len()));
    }
    subsequence_position(&lower, &needle).map(|pos| (3, pos, haystack.len()))
}

fn subsequence_position(haystack: &str, needle: &str) -> Option<usize> {
    let mut haystack_chars = haystack.char_indices();
    let mut first = None;
    for needle_ch in needle.chars() {
        loop {
            let (index, hay_ch) = haystack_chars.next()?;
            if hay_ch == needle_ch {
                first.get_or_insert(index);
                break;
            }
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_token_finds_active_at_token() {
        assert_eq!(mention_token("@", 1), Some((0, String::new())));
        assert_eq!(
            mention_token("look @src/ui", 12),
            Some((5, "src/ui".into()))
        );
        assert_eq!(mention_token("a @x", 4), Some((2, "x".into())));
        // No token once whitespace ends it.
        assert_eq!(mention_token("@x ", 3), None);
        // `@` inside a word is not a mention.
        assert_eq!(mention_token("mail@host", 9), None);
        assert_eq!(mention_token("plain", 5), None);
        // Multibyte characters before the token must not slice mid-character.
        let emoji = "👍x";
        assert_eq!(mention_token(emoji, emoji.len()), None);
        let quote = "“x";
        assert_eq!(mention_token(quote, quote.len()), None);
        assert_eq!(mention_token("👍 @x", 6), Some((5, String::new())));
        assert_eq!(mention_token("👍 @x", 7), Some((5, "x".into())));
    }

    #[test]
    fn rank_prefers_basename_prefix_then_shorter_paths() {
        let files = vec![
            "src/toolbar.rs".to_string(),
            "docs/notes.md".to_string(),
            "src/chat.rs".to_string(),
            "tests/chat_flow.rs".to_string(),
        ];
        let ranked = rank(&files, "chat", MAX_MATCHES);
        assert_eq!(
            ranked,
            vec!["src/chat.rs".to_string(), "tests/chat_flow.rs".to_string()]
        );
        assert!(rank(&files, "zzz", MAX_MATCHES).is_empty());
        assert_eq!(rank(&files, "", 2).len(), 2);
    }

    #[test]
    fn rank_matches_subsequences_across_directories() {
        let files = vec!["src/ui/feed.rs".to_string(), "src/ui/find.rs".to_string()];
        let ranked = rank(&files, "suif", MAX_MATCHES);
        assert_eq!(
            ranked,
            vec!["src/ui/feed.rs".to_string(), "src/ui/find.rs".to_string()]
        );
    }

    #[test]
    fn scan_skips_hidden_and_noisy_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join("target/debug/bin"), "x").unwrap();
        std::fs::write(root.join(".git/config"), "x").unwrap();
        std::fs::write(root.join(".env"), "x").unwrap();
        std::fs::write(root.join("README.md"), "# hi").unwrap();

        let files = scan(root);
        assert_eq!(
            files,
            vec!["README.md".to_string(), "src/main.rs".to_string()]
        );
    }

    #[test]
    fn scan_visible_honors_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("ignored")).unwrap();
        std::fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join("ignored/big.bin"), "x").unwrap();
        std::fs::write(root.join("README.md"), "# hi").unwrap();

        let files = scan_visible(root);
        assert!(files.contains(&"src/main.rs".to_string()));
        assert!(files.contains(&"README.md".to_string()));
        assert!(
            !files.iter().any(|file| file.starts_with("ignored/")),
            "gitignored directories must not be indexed: {files:?}"
        );
    }
}
