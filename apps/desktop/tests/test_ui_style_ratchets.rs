use std::fs;
use std::path::PathBuf;

fn ui_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/ui")
}

fn collect_rs_files(dir: &PathBuf, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read ui dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn count_matches(predicate: impl Fn(&str) -> bool) -> usize {
    let mut files = Vec::new();
    collect_rs_files(&ui_dir(), &mut files);
    let mut count = 0usize;
    for path in files {
        // Motion springs use fixed pixel offsets (not layout spacing).
        if path.components().any(|c| c.as_os_str() == "motion") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read rs");
        for line in text.lines() {
            if predicate(line) {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn p2_no_hardcoded_text_size_px_in_ui() {
    let mut files = Vec::new();
    collect_rs_files(&ui_dir(), &mut files);
    // The chat view renders the composer, titlebar, tabs and Home: the same
    // rule applies so they follow the Text size setting.
    let chat_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/chat");
    collect_rs_files(&chat_dir, &mut files);
    files.retain(|path| path.file_name().and_then(|n| n.to_str()) != Some("tests.rs"));
    let mut offenders = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).expect("read rs");
        for (i, line) in text.lines().enumerate() {
            if line.contains("text_size(px(") {
                offenders.push(format!("{}:{}", path.display(), i + 1));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "P2.2 ratchet: use theme.font(...) instead of text_size(px(...)) in UI:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn p2_spacing_literal_calls_do_not_increase() {
    // P2.1 ratchet: migrate raw spacing calls to theme.space(...)/tokens over time.
    // Current baseline after P2.2/P2.3 pass; this must only go down.
    let count = count_matches(|line| {
        [
            ".px(px(", ".py(px(", ".p(px(", ".pt(px(", ".pb(px(", ".pl(px(", ".pr(px(", ".gap(px(",
            ".mt(px(", ".mb(px(", ".ml(px(", ".mr(px(", ".mx(px(", ".my(px(",
        ]
        .iter()
        .any(|needle| line.contains(needle))
    });
    assert!(
        count <= 2,
        "P2.1 ratchet: raw spacing literal calls increased ({count} > 2). Exclude motion offsets only when truly non-layout; prefer theme.space(...). Use theme.space(...) or spacing tokens."
    );
}

#[test]
fn p2_no_numeric_rounded_px_literals_in_ui() {
    let mut files = Vec::new();
    collect_rs_files(&ui_dir(), &mut files);
    let mut offenders = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).expect("read rs");
        for (i, line) in text.lines().enumerate() {
            if line.contains(".rounded(px(") {
                // Allow tokenized values like RadiusTokens::X; flag numeric literals.
                let after = line.split(".rounded(px(").nth(1).unwrap_or("");
                let ch = after.chars().next().unwrap_or(' ');
                if ch.is_ascii_digit() || ch == '-' {
                    offenders.push(format!("{}:{}", path.display(), i + 1));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "P2.3 ratchet: use RadiusTokens instead of numeric rounded(px(...)) in UI:\n{}",
        offenders.join("\n")
    );
}
