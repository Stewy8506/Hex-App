use super::*;
use crate::ui::diff_view::DiffView;
use crate::ui::markdown::parse_markdown;
use core::prelude::v1::test;

#[test]
fn test_user_and_assistant_message_creation() {
    let u = UserMessageCard::new("msg_1", "How do I implement GPUI views?");
    assert_eq!(u.id, "msg_1");
    assert_eq!(u.content, "How do I implement GPUI views?");

    let a = AssistantMessageView::new("msg_2", "GPUI views implement the Render trait.")
        .with_model("Claude 3.7 Sonnet")
        .with_streaming(true);

    assert_eq!(a.id, "msg_2");
    assert!(a.is_streaming);
    assert_eq!(a.model_name, "Claude 3.7 Sonnet");
    assert!(!a.changes_expanded, "Changes must start collapsed");
}

#[test]
fn test_assistant_model_identity_defaults_to_unknown() {
    let a = AssistantMessageView::new("msg_1", "hello");
    assert_eq!(a.model_name, "", "must not invent a model name");
}

#[test]
fn test_markdown_content_renders_structured_blocks() {
    let content =
        "# Result\n\n**Done** with `cargo test`.\n\n- one\n- two\n\n```rust\nfn main() {}\n```";
    let blocks = parse_markdown(content);
    assert!(matches!(blocks[0], MarkdownBlock::Heading { level: 1, .. }));
    assert!(matches!(blocks[1], MarkdownBlock::Paragraph(_)));
    assert!(matches!(blocks[2], MarkdownBlock::List { .. }));
    assert!(matches!(blocks[3], MarkdownBlock::Code { .. }));

    let theme = HermesTheme::default();
    let view = AssistantMessageView::new("msg_markdown", content);
    let _ = view.render(&theme);
}

#[test]
fn test_inline_tokens_preserve_streaming_markers() {
    let tokens = parse_inline("**partial `code");
    let text = tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<String>();
    assert_eq!(text, "**partial `code");
}

#[test]
fn test_changes_summary_format() {
    assert_eq!(changes_summary(2, 22, 33), "2 files, +22 \u{2212}33");
    assert_eq!(changes_summary(1, 2, 3), "1 file, +2 \u{2212}3");
}

#[test]
fn test_action_bar_labels_contain_no_emoji() {
    // D5: the action bar must never regress to "📋 Copy" / "🔄 Retry".
    for label in ACTION_BAR_LABELS {
        assert!(
            label.is_ascii(),
            "action-bar label {label:?} must be plain ASCII text"
        );
    }
    assert_eq!(ACTION_BAR_LABELS, ["Copy", "Retry"]);
}

#[test]
fn test_message_render_smoke_with_code_and_unknown_model() {
    let theme = HermesTheme::default();
    let view = AssistantMessageView::new("msg_1", "Answer:\n```bash\nls -la\n```\nDone.");
    let _ = view.render(&theme);
    let _ = view.with_model("claude-3-7-sonnet").render(&theme);
    let streaming = AssistantMessageView::new("msg_2", "partial").with_streaming(true);
    let _ = streaming.render(&theme);
}

#[test]
fn test_changes_button_smoke_expanded_and_collapsed() {
    let theme = HermesTheme::default();
    let tool = ToolCallCard::new("tc_1", "edit_file", "{}").with_diff(DiffView::from_patch(
        "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
    ));
    let collapsed = AssistantMessageView::new("msg_1", "").with_tool_call(tool.clone());
    let _ = collapsed.render(&theme);
    let expanded = AssistantMessageView::new("msg_1", "")
        .with_tool_call(tool)
        .with_streaming(false);
    let mut expanded = expanded;
    expanded.changes_expanded = true;
    let _ = expanded.render(&theme);
}

#[test]
fn test_multiline_inline_tokens_split_across_separate_rows() {
    let tokens = parse_inline("read\nfile: /tmp/a_b.py\n**bold _italic_**");
    let lines = split_inline_token_lines(&tokens);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0][0].text, "read");
    assert_eq!(lines[1][0].text, "file: /tmp/a_b.py");
    assert!(lines[2]
        .iter()
        .any(|t| t.text == "bold " && t.bold && !t.italic));
    assert!(lines[2]
        .iter()
        .any(|t| t.text == "italic" && t.bold && t.italic));

    let theme = HermesTheme::default();
    let view = AssistantMessageView::new(
        "msg_multiline",
        "read\nfile: /Users/example/ANIMATIONS_PLAN.md",
    );
    let _ = view.render(&theme);
}

#[test]
fn test_styled_runs_match_byte_lengths_and_inline_segments() {
    let theme = HermesTheme::default();
    let tokens = parse_inline("**Bold** `read_file` _em_ [docs](https://example.com)");
    let (text, runs) = build_text_runs(&tokens, &theme, false, theme.mockup_text_base);
    let sum_len: usize = runs.iter().map(|r| r.len).sum();
    assert_eq!(text, "Bold read_file em docs");
    assert_eq!(sum_len, text.len());
    assert_eq!(runs[0].font.weight, FontWeight::BOLD);
    assert_eq!(runs[2].font.family, theme.font_sans()[0]);
    assert!(runs[2].background_color.is_some());
    assert_eq!(runs[4].font.style, FontStyle::Italic);
    assert!(runs[6].underline.is_some());

    let segs = split_inline_segments("See ARCHITECTURE.md for details");
    assert_eq!(segs.concat(), "See ARCHITECTURE.md for details");
    assert!(segs.len() >= 4);
}

struct MarkdownLayoutHarness {
    content: String,
    width: f32,
}

impl Render for MarkdownLayoutHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = HermesTheme::default();
        div()
            .debug_selector(|| "markdown_layout_harness".to_string())
            .w(px(self.width))
            .p(theme.space(24.0))
            .bg(theme.mockup_body)
            .child(AssistantMessageView::new("msg_layout", &self.content).render(&theme))
    }
}

#[gpui::test]
fn test_table_and_ordered_list_never_collapse_or_overlap_in_gpui_layout(
    cx: &mut gpui::TestAppContext,
) {
    let md = concat!(
        "### HEX Tech Stack\n\n",
        "| Layer | Components & Choices |\n",
        "| --- | --- |\n",
        "| **LLM Providers** | Gemini, Groq, Cerebras, Ollama (`MLX`, etc.) |\n",
        "| **Auth & Routing** | Multi-key pools, OS Keychain (`keyring`), 429 rotation with jittered backoff |\n",
        "| **AST & Indexing** | Tree-sitter (`Graphify`) — polyglot AST, blast-radius analysis |\n",
        "| **Context & Memory** | 5-slot frozen prompt, AST-scoped memory, A-MEM Zettelkasten, SkillSpector AST gate |\n\n",
        "### Key Architectural Planes\n\n",
        "1. **Presentation** — GPUI desktop (experimental), Ratatui TUI, ACP server\n",
        "2. **Orchestration** — `ReActLoop`, MoA, timeline rewind, approval leases\n",
        "3. **Execution & Capabilities** — `ToolGateway`, sandboxed shell, `file_tools`, MCP adapters\n",
        "4. **Context & Memory** — `PromptBuilder` 5-slot freeze, Graphify surgical slicing, guardrails\n",
        "5. **Storage/Isolation** — CoW sandboxes, dual-driver DB, SHA-256 event chaining, GC\n",
    );

    let (_entity, vc) = cx.add_window_view(|_, _| MarkdownLayoutHarness {
        content: md.to_string(),
        width: 760.0,
    });
    vc.simulate_resize(size(px(800.0), px(900.0)));
    vc.update(|window, _| window.refresh());
    vc.run_until_parked();

    // Table block index is 1: header + 4 rows, 2 columns each
    let mut prev_row_bottom = px(0.0);
    for row_idx in 0..4 {
        let c0 = vc
            .debug_bounds(Box::leak(
                format!("md_table_cell_msg_layout_1_row_{row_idx}_0").into_boxed_str(),
            ))
            .expect("table col 0 bounds");
        let c1 = vc
            .debug_bounds(Box::leak(
                format!("md_table_cell_msg_layout_1_row_{row_idx}_1").into_boxed_str(),
            ))
            .expect("table col 1 bounds");
        assert!(
            c0.size.width >= px(140.0),
            "row {row_idx} col 0 collapsed horizontally: {:?}",
            c0
        );
        assert!(
            c1.size.width >= px(140.0),
            "row {row_idx} col 1 collapsed horizontally: {:?}",
            c1
        );
        assert!(
            c0.size.height <= px(90.0) && c1.size.height <= px(90.0),
            "row {row_idx} stacked vertically into 1-char column: c0={c0:?} c1={c1:?}"
        );
        assert!(
            c0.origin.y >= prev_row_bottom - px(0.5),
            "row {row_idx} overlapped previous row bottom {prev_row_bottom:?}: {c0:?}"
        );
        prev_row_bottom = c0.bottom().max(c1.bottom());
    }

    // Ordered list block index is 3: items 0..5
    let mut prev_item_bottom = px(0.0);
    for item_idx in 0..5 {
        let row_bounds = vc
            .debug_bounds(Box::leak(
                format!("md_list_row_msg_layout_3_{item_idx}").into_boxed_str(),
            ))
            .expect("list row bounds");
        let body_bounds = vc
            .debug_bounds(Box::leak(
                format!("md_list_body_msg_layout_3_{item_idx}").into_boxed_str(),
            ))
            .expect("list body bounds");
        assert!(
            body_bounds.size.width >= px(450.0),
            "list item {item_idx} collapsed horizontally: {body_bounds:?}"
        );
        assert!(
            row_bounds.size.height <= px(80.0),
            "list item {item_idx} stacked vertically: {row_bounds:?}"
        );
        assert!(
            row_bounds.origin.y >= prev_item_bottom - px(0.5),
            "list item {item_idx} overlapped previous item bottom {prev_item_bottom:?}: {row_bounds:?}"
        );
        prev_item_bottom = row_bounds.bottom();
    }
}

#[gpui::test]
fn test_link_labels_and_unbroken_tokens_wrap_in_narrow_panes(cx: &mut gpui::TestAppContext) {
    let long_label = "A deliberately long link label with enough words to wrap across several lines in a narrow pane";
    let long_token = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(8);
    let second_paragraph = format!("See [docs](https://example.com) and {long_token}");
    let (long_token_index, long_segment_index) = parse_inline(&second_paragraph)
        .iter()
        .enumerate()
        .find_map(|(token_index, token)| {
            split_inline_segments(&token.text)
                .iter()
                .position(|segment| *segment == long_token)
                .map(|segment_index| (token_index, segment_index))
        })
        .expect("unbroken token parsed");
    let content = format!("[{long_label}](https://example.com)\n\n{second_paragraph}");
    let (_entity, vc) = cx.add_window_view(|_, _| MarkdownLayoutHarness {
        content,
        width: 260.0,
    });
    vc.simulate_resize(size(px(320.0), px(900.0)));
    vc.update(|window, _| window.refresh());
    vc.run_until_parked();

    let root = vc
        .debug_bounds(Box::leak(
            "markdown_layout_harness".to_string().into_boxed_str(),
        ))
        .expect("layout harness bounds");
    let pane_left = root.origin.x + px(24.0);
    let pane_right = root.right() - px(24.0);
    let pane_width = pane_right - pane_left;
    let link = vc
        .debug_bounds(Box::leak(
            "markdown_link_msg_layout_0_0".to_string().into_boxed_str(),
        ))
        .expect("long link label bounds");
    let unbroken_selector =
        format!("markdown_text_msg_layout_1_{long_token_index}_{long_segment_index}");
    let unbroken = vc
        .debug_bounds(Box::leak(unbroken_selector.into_boxed_str()))
        .expect("unbroken inline token bounds");

    for (name, bounds) in [("link", link), ("unbroken token", unbroken)] {
        assert!(
            bounds.size.width <= pane_width + px(0.5),
            "{name} overflowed narrow pane: {bounds:?} pane={pane_width:?}"
        );
        assert!(
            bounds.origin.x >= pane_left - px(0.5) && bounds.right() <= pane_right + px(0.5),
            "{name} escaped pane horizontally: {bounds:?} pane=({pane_left:?}, {pane_right:?})"
        );
        assert!(
            bounds.size.height > px(30.0),
            "{name} did not wrap: {bounds:?}"
        );
    }
}

#[gpui::test]
fn test_inline_code_uses_styled_text_without_links_and_preserves_link_layout(
    cx: &mut gpui::TestAppContext,
) {
    let second_paragraph = "See [docs](https://example.com) and `read_file`";
    let code_index = parse_inline(second_paragraph)
        .iter()
        .position(|token| token.code)
        .expect("inline code parsed");
    let content = format!("`read_file`\n\n{second_paragraph}");
    let (_entity, vc) = cx.add_window_view(|_, _| MarkdownLayoutHarness {
        content,
        width: 760.0,
    });
    vc.simulate_resize(size(px(800.0), px(900.0)));
    vc.update(|window, _| window.refresh());
    vc.run_until_parked();

    assert!(
        vc.debug_bounds("markdown_code_msg_layout_0_0").is_none(),
        "inline code without links should render as a single StyledText instead of Taffy flex-wrap divs"
    );
    let linked_code_selector = format!("markdown_code_msg_layout_1_{code_index}");
    let linked_code = vc
        .debug_bounds(Box::leak(linked_code_selector.into_boxed_str()))
        .expect("inline code with link bounds");

    assert!(linked_code.size.width >= px(40.0));
    assert!(linked_code.size.height > px(0.0) && linked_code.size.height <= px(32.0));
}

#[test]
fn test_cached_markdown_and_inline_runs_match_uncached() {
    let theme = HermesTheme::default();
    let md = "### Heading\n\nUse `cargo test` in **Hex-App**.\n\n```rust\nfn main() {}\n```";
    let first_blocks = cached_markdown_blocks(md);
    let second_blocks = cached_markdown_blocks(md);
    assert_eq!(
        first_blocks.iter().cloned().collect::<Vec<_>>(),
        parse_markdown(md)
    );
    let third_blocks = cached_markdown_blocks(md);
    assert_eq!(
        second_blocks.iter().cloned().collect::<Vec<_>>(),
        first_blocks.iter().cloned().collect::<Vec<_>>()
    );
    assert_eq!(second_blocks.segments.len(), third_blocks.segments.len());
    for (a, b) in second_blocks.segments.iter().zip(&third_blocks.segments) {
        assert!(Arc::ptr_eq(a, b), "settled segments must be shared");
    }

    let line = "Use `cargo test` in **Hex-App**.";
    let first_tokens = cached_inline_tokens(line);
    let second_tokens = cached_inline_tokens(line);
    assert!(Arc::ptr_eq(&first_tokens, &second_tokens));
    let (cached_text, cached_runs) =
        cached_text_runs(line, &first_tokens, &theme, false, theme.mockup_text_base);
    let (uncached_text, uncached_runs) =
        build_text_runs(&first_tokens, &theme, false, theme.mockup_text_base);
    assert_eq!(cached_text.as_ref(), uncached_text);
    assert_eq!(cached_runs.len(), uncached_runs.len());
}

#[test]
fn streaming_appends_incrementally_match_full_parse() {
    let chunks = [
        "Intro paragraph keeps ",
        "growing across frames.\n\n",
        "## Steps\n\n",
        "- first item\n",
        "- second item\n\n",
        "```rust\nfn main() {}\n",
        "```\n",
        "| a | b |\n",
        "| - | - |\n",
        "| 1 | 2 |\n",
    ];
    let mut content = String::new();
    for chunk in chunks {
        content.push_str(chunk);
        let view = cached_markdown_blocks(&content);
        assert_eq!(
            view.iter().cloned().collect::<Vec<_>>(),
            parse_markdown(&content),
            "mismatch after chunk {chunk:?}"
        );
    }
}

#[test]
fn streaming_replaces_settled_segments_as_blocks_complete() {
    let mut content = String::from("one\n\n");
    let _ = cached_markdown_blocks(&content);
    content.push_str("two\n\n");
    let view = cached_markdown_blocks(&content);
    assert_eq!(
        view.iter().cloned().collect::<Vec<_>>(),
        parse_markdown(&content)
    );
    content.push_str("three");
    let view = cached_markdown_blocks(&content);
    assert_eq!(
        view.iter().cloned().collect::<Vec<_>>(),
        parse_markdown(&content)
    );
}

#[gpui::test]
fn test_markdown_tables_render_whole_without_vertical_clipping(cx: &mut gpui::TestAppContext) {
    let mut content =
        String::from("| Feature | HEX | Hermes | OpenClaw |\n| --- | --- | --- | --- |\n");
    for row in 0..15 {
        content.push_str(&format!(
            "| Row {row} | Copy-on-write sandbox verification | Persistent general agent | Personal assistant gateway |\n"
        ));
    }
    let (_entity, vc) = cx.add_window_view(|_, _| MarkdownLayoutHarness {
        content,
        width: 560.0,
    });
    vc.simulate_resize(size(px(640.0), px(1200.0)));
    vc.update(|window, _| window.refresh());
    vc.run_until_parked();

    let root = vc
        .debug_bounds(Box::leak(
            "markdown_layout_harness".to_string().into_boxed_str(),
        ))
        .expect("layout harness bounds");
    let pane_width = root.size.width - px(48.0);
    let table = vc
        .debug_bounds(Box::leak(
            "table_msg_layout_0_scroll".to_string().into_boxed_str(),
        ))
        .expect("full table container");
    let last_cell = vc
        .debug_bounds(Box::leak(
            "md_table_cell_msg_layout_0_row_14_3"
                .to_string()
                .into_boxed_str(),
        ))
        .expect("last table cell bounds");

    assert!(
        table.size.width <= pane_width + px(0.5),
        "4-column table escaped pane width: {table:?} pane={pane_width:?}"
    );
    assert!(
        last_cell.right() <= table.right() + px(0.5),
        "4-column table clipped right cell: table={table:?} cell={last_cell:?}"
    );
    assert!(
        last_cell.bottom() <= table.bottom() + px(0.5),
        "table clipped bottom row instead of rendering as a whole: table={table:?} cell={last_cell:?}"
    );
}

#[test]
fn test_work_timeline_interleaves_steps_and_auto_collapses_on_finish() {
    let mut msg = AssistantMessageView::new("msg_wt", "").with_streaming(true);
    assert!(msg.work_expanded);

    msg.append_thought_chunk("Inspecting the repository.");
    msg.push_tool_call(
        ToolCallCard::new("tc_1", "run_command", r#"{"cmd":"git status"}"#).with_output("clean"),
    );
    msg.append_thought_chunk("Checking failing test.");
    msg.push_tool_call(
        ToolCallCard::new("tc_2", "web_search", r#"{"query":"gpui reveal"}"#)
            .with_error("timed out"),
    );

    assert_eq!(msg.work_steps.len(), 4);
    assert!(matches!(msg.work_steps[0], WorkStep::Thought(_)));
    assert!(matches!(msg.work_steps[1], WorkStep::Tool { ref call_id } if call_id == "tc_1"));
    assert!(matches!(msg.work_steps[2], WorkStep::Thought(_)));
    assert!(matches!(msg.work_steps[3], WorkStep::Tool { ref call_id } if call_id == "tc_2"));
    assert!(!msg.tool_calls[0].details_expanded);
    assert!(!msg.tool_calls[1].details_expanded);

    // Toggle single step individually without touching sibling rows or group.
    assert!(msg.toggle_work_step(0));
    assert!(msg.toggle_work_step(1));
    assert!(msg.tool_calls[0].details_expanded);
    assert!(!msg.tool_calls[1].details_expanded);

    // Finishing the turn settles thoughts and auto-collapses the whole group.
    msg.finish_work(Some(3.2));
    assert!(!msg.is_streaming);
    assert!(!msg.work_expanded);
    assert_eq!(
        msg.work_group_summary(&msg.work_steps),
        "Ran 2 tools, 1 failed"
    );

    msg.toggle_work_group();
    assert!(msg.work_expanded);
}

#[test]
fn test_historical_turn_shows_non_collapsible_worked_duration() {
    assert_eq!(format_work_duration_label(0.4), "Worked briefly");
    assert_eq!(format_work_duration_label(14.2), "Worked for 14s");
    assert_eq!(format_work_duration_label(135.0), "Worked for 2m 15s");

    let restored = AssistantMessageView::new("msg_old", "Short summary.").with_work_duration(42.0);
    assert!(restored.work_steps.is_empty());
    assert_eq!(restored.work_duration_secs, Some(42.0));
    let _ = restored.render(&HermesTheme::default());
}

#[test]
fn attachment_helpers_cover_pdf_sizes_and_snippet_names() {
    assert!(is_pdf_attachment("notes/design.PDF"));
    assert!(!is_pdf_attachment("notes/design.png"));
    assert_eq!(format_file_size(512), "512 B");
    assert_eq!(format_file_size(1536), "1.5 KB");
    assert_eq!(format_file_size(3 * 1024 * 1024), "3.0 MB");
    assert_eq!(snippet_extension("rust"), "rs");
    assert_eq!(snippet_extension("TypeScript"), "ts");
    assert_eq!(snippet_extension("brainfuck"), "txt");
    assert_eq!(sanitize_snippet_id("code_feed_3/0"), "code_feed_3_0");
    assert_eq!(sanitize_snippet_id(""), "snippet");
}

#[test]
fn file_path_candidates_only_match_real_file_shapes() {
    assert_eq!(
        file_path_candidate("apps/desktop/src/assets.rs").as_deref(),
        Some("apps/desktop/src/assets.rs")
    );
    assert_eq!(
        file_path_candidate("main.rs:12").as_deref(),
        Some("main.rs")
    );
    assert_eq!(
        file_path_candidate("./Cargo.toml").as_deref(),
        Some("Cargo.toml")
    );
    assert_eq!(file_path_candidate("AssetSource"), None);
    assert_eq!(file_path_candidate("e.g."), None);
    assert_eq!(file_path_candidate("v1.2"), None);
    assert_eq!(file_path_candidate("two words.rs"), None);
}

#[test]
fn resolve_local_markdown_image_resolves_workspace_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("docs/img")).unwrap();
    // minimal png header bytes are enough for path resolution; renderer only checks extension+file existence.
    std::fs::write(root.join("docs/img/screen.png"), b"fakepng").unwrap();
    std::fs::write(root.join("docs/readme.md"), "# hi\n").unwrap();

    let resolved =
        resolve_local_markdown_image(Some(root), Some("docs"), "img/screen.png").unwrap();
    assert!(resolved.ends_with("docs/img/screen.png"));

    let resolved2 =
        resolve_local_markdown_image(Some(root), Some("docs/nested"), "../img/screen.png").unwrap();
    assert!(resolved2.ends_with("docs/img/screen.png"));

    assert!(
        resolve_local_markdown_image(Some(root), Some("docs"), "https://example.com/x.png")
            .is_none()
    );
    assert!(resolve_local_markdown_image(Some(root), Some("docs"), "../outside.png").is_none());
}

#[test]
fn file_path_tokens_force_interactive_rendering_only_with_a_handler() {
    let tokens = crate::ui::markdown::parse_inline("See `apps/desktop/src/assets.rs` now.");
    let handler: FileClickHandler = Rc::new(|_, _, _| {});
    assert!(needs_inline_token_rendering(&tokens, Some(&handler)));
    assert!(!needs_inline_token_rendering(&tokens, None));

    let plain = crate::ui::markdown::parse_inline("See `AssetSource` now.");
    assert!(!needs_inline_token_rendering(&plain, Some(&handler)));
}
