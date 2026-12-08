//! P0.3 acceptance: every icon asset the app references exists and parses as
//! a mockup-convention stroke SVG. The palette's chat/trash entries previously
//! pointed at missing assets (invisible icons); this pins the full manifest.

use std::fs;
use std::path::PathBuf;

fn icons_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icons")
}

fn parse_svg(name: &str) -> Result<(), String> {
    let path = icons_dir().join(format!("{name}.svg"));
    let text = fs::read_to_string(&path).map_err(|e| format!("{name}.svg unreadable: {e}"))?;
    let t = text.trim();
    let header = r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">"#;
    if !t.starts_with(header) {
        return Err(format!(
            "{name}.svg header deviates from the mockup convention"
        ));
    }
    if !t.ends_with("</svg>") {
        return Err(format!("{name}.svg is truncated (no closing </svg>)"));
    }
    let body_len = t.len() - header.len() - "</svg>".len();
    if body_len == 0 {
        return Err(format!("{name}.svg has no shape elements"));
    }
    Ok(())
}

#[test]
fn test_missing_mockup_icons_now_exist() {
    // Active icons added from the parity plan §2.5 manifest (unused icons such
    // as hamburger/thumbs-up/thumbs-down were pruned for asset hygiene).
    let added = [
        "folder",
        "chevron-right",
        "chat",
        "files",
        "browser",
        "terminal",
        "device",
        "more",
        "retry",
        "trash",
        "check",
        "x",
    ];
    for name in added {
        let path = icons_dir().join(format!("{name}.svg"));
        assert!(path.is_file(), "missing icon asset: {name}.svg");
    }
}

#[test]
fn test_palette_icon_references_resolve() {
    // palette.rs action rows reference these names via icon_svg(); both were
    // invisible before P0.3 added the assets.
    for name in ["chat", "trash", "folder", "git-branch", "cloud"] {
        assert!(
            icons_dir().join(format!("{name}.svg")).is_file(),
            "palette/dock references missing icon: {name}.svg"
        );
    }
}

#[test]
fn test_settings_icon_is_a_gear() {
    let settings = fs::read_to_string(icons_dir().join("settings.svg")).unwrap();
    assert!(settings.contains(r#"<circle cx="8" cy="8" r="2"/>"#));
    assert!(!settings.contains("transform="));
    assert!(!settings.contains(r#"stroke-width="1.95""#));
}

#[test]
fn test_every_icon_asset_parses_as_mockup_svg() {
    let mut count = 0;
    for entry in fs::read_dir(icons_dir()).expect("icons dir readable") {
        let entry = entry.expect("icon dir entry readable");
        let name = entry
            .path()
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        if let Err(err) = parse_svg(&name) {
            panic!("{err}");
        }
        count += 1;
    }
    assert!(
        count >= 30,
        "expected the full 30-icon manifest (15 existing + 15 added), found {count}"
    );
}

#[test]
fn test_brand_logos_exist_and_parse() {
    let brands_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/brands");
    for name in [
        "openai",
        "nvidia",
        "gemini",
        "anthropic",
        "glm",
        "qwen",
        "deepseek",
        "meta",
        "mistral",
        "xai",
        "qoder",
        "opencode",
        "kiro",
        "minimax",
        "kimi",
        "stepfun",
        "mimo",
    ] {
        let path = brands_dir.join(format!("{name}.svg"));
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing/unreadable brand svg {name}.svg: {e}"));
        assert!(
            text.len() <= 8192,
            "{name}.svg should stay lightweight (<= 8 KB), got {} bytes",
            text.len()
        );
        let trimmed = text.trim();
        assert!(
            trimmed.starts_with(r#"<svg width="16" height="16" viewBox="0 0 24 24""#),
            "{name}.svg missing expected dimensions/viewBox header"
        );
        assert!(
            trimmed.contains("currentColor"),
            "{name}.svg must tint with currentColor"
        );
        assert!(
            trimmed.contains("<path ") || trimmed.contains("<rect "),
            "{name}.svg missing vector geometry"
        );
        assert!(
            trimmed.ends_with("</svg>"),
            "{name}.svg missing closing </svg>"
        );
    }
}

#[test]
fn test_no_ds_store_or_unreferenced_icon_assets() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut stack = vec![manifest_dir.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                if path.file_name().and_then(|s| s.to_str()) != Some("target") {
                    stack.push(path);
                }
                continue;
            }
            assert_ne!(
                path.file_name().and_then(|s| s.to_str()),
                Some(".DS_Store"),
                "unexpected .DS_Store file at {}",
                path.display()
            );
        }
    }

    let mut combined_rust = String::new();
    let mut rust_dirs = vec![manifest_dir.join("src"), manifest_dir.join("tests")];
    while let Some(dir) = rust_dirs.pop() {
        for entry in fs::read_dir(&dir).expect("read rust dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                rust_dirs.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                combined_rust.push_str(&fs::read_to_string(&path).expect("read rust"));
                combined_rust.push('\n');
            }
        }
    }

    for folder in ["icons", "brands"] {
        for entry in fs::read_dir(manifest_dir.join("assets").join(folder)).expect("assets dir") {
            let path = entry.expect("asset entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("svg") {
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            assert!(
                combined_rust.contains(stem),
                "unreferenced asset {folder}/{stem}.svg"
            );
        }
    }
}
