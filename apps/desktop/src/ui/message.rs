//! Message views for User queries and Assistant responses in HEX Desktop.
//!
//! Mirrors the mockup conversation thread (`docs/design/mockups-desktop`):
//! - User bubble: right-aligned `#1e1e1e` pill, radius 18, padding 10px 18px,
//!   max-width 440 — no border, avatar, header, or timestamp.
//! - Assistant: plain 15/26 `#d9d9d9` prose with bold `#fff` lead-ins and
//!   inline `.cd` code chips (mono 12.5 on `#202020`), a mockup action bar
//!   (Copy / thumbs / Retry, 13.5px `#858585`, no emoji), and a collapsed
//!   "Changes" button that expands into the turn's diff cards.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::{InteractiveElement, StatefulInteractiveElement};
use gpui::*;

use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::feed::FEED_GAP;
use crate::ui::markdown::{
    parse_inline, parse_markdown_with_offsets, InlineToken, MarkdownBlock,
};
use crate::ui::motion::{self, RevealMotion, RevealValues};
use crate::ui::payload::{
    copy_button, preview_notice, preview_text_shared, ByteBudgetedCache, ScrollablePayload,
    TextCopyHandler, PAYLOAD_MAX_HEIGHT,
};
use crate::ui::reasoning::{format_reasoning_elapsed, DisclosureClickHandler, ThinkingDisclosure};
use crate::ui::tool_card::{
    format_duration, tool_action_label, ToolCallCard, ToolFoldClickHandler,
    ToolStatus,
};

/// Handler signature for the interactive message action bar.
pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
/// Handler signature for clicking an individual timeline row inside an assistant message.
pub type WorkStepClickHandler = Rc<dyn Fn(usize, &ClickEvent, &mut Window, &mut App)>;
/// Optional handler invoked when a Markdown link (e.g. `hex-cite://n`) is clicked.
pub type LinkClickHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Optional handler invoked when a user bubble's Edit affordance is clicked.
pub type EditPromptHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
/// Right-click context menu handler anchored at pointer coordinates.
pub type ContextMenuClickHandler = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
/// Right-click context menu handler for a fenced code block `(code, filename, position)`.
pub type CodeContextMenuHandler = Rc<dyn Fn(String, String, Point<Pixels>, &mut Window, &mut App)>;
/// UI error surface callback for failed attachment/snippet file operations.
pub type ActionErrorHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Per-assistant action handlers wired by `ChatView`. A `None` field renders
/// the corresponding button without a click action (legacy static path).
#[derive(Clone, Default)]
pub struct ActionBarHandlers {
    pub copy: Option<ClickHandler>,
    pub retry: Option<ClickHandler>,
    pub changes: Option<ClickHandler>,
    pub work_group: Option<ClickHandler>,
    pub work_step: Option<WorkStepClickHandler>,
    pub reasoning: Option<DisclosureClickHandler>,
    pub tool_input: Option<ToolFoldClickHandler>,
    pub tool_output: Option<ToolFoldClickHandler>,
    pub copy_payload: Option<TextCopyHandler>,
    pub edit_prompt: Option<EditPromptHandler>,
    pub context_menu: Option<ContextMenuClickHandler>,
    pub code_context_menu: Option<CodeContextMenuHandler>,
    pub on_error: Option<ActionErrorHandler>,
}

/// Gap between action-bar buttons (mockup `gap:18px`).
pub const ACTION_BAR_GAP: f32 = 18.0;
/// Gap between a button's icon and its label (mockup `gap:6px`).
pub const ACTION_BUTTON_GAP: f32 = 6.0;
/// Action-bar icon size (mockup `width:15`).
pub const ACTION_ICON_SIZE: f32 = 15.0;
/// Retry chevron size (mockup `width:12`).
pub const ACTION_CHEV_SIZE: f32 = 12.0;
/// Changes-card icon size (mockup `width:16`).
pub const CHANGES_ICON_SIZE: f32 = 16.0;
/// Changes-card chevron size (mockup `width:14`).
pub const CHANGES_CHEV_SIZE: f32 = 14.0;
/// Changes-card padding (mockup `padding:12px 16px`).
pub const CHANGES_PADDING_Y: f32 = 12.0;
pub const CHANGES_PADDING_X: f32 = 16.0;
/// Changes-card gap between label and summary (mockup `gap:10px`).
pub const CHANGES_GAP: f32 = 10.0;
/// Changes-card corner radius (mockup `border-radius:14px`).
pub const CHANGES_RADIUS: f32 = 14.0;
/// User bubble corner radius (mockup `border-radius:18px`, matching composer pill).
pub const USER_BUBBLE_RADIUS: f32 = crate::theme::RadiusTokens::COMPOSER;
/// User bubble padding (mockup `padding:10px 18px`).
pub const USER_BUBBLE_PADDING_Y: f32 = 10.0;
pub const USER_BUBBLE_PADDING_X: f32 = 18.0;
/// User bubble max width (mockup `max-width:440px`).
pub const USER_BUBBLE_MAX_WIDTH: f32 = 440.0;

/// Mockup action-bar labels — plain text, never emoji (D5).
pub const ACTION_BAR_LABELS: [&str; 2] = ["Copy", "Retry"];

// --------------------------------------------------------------------------
// Structured Markdown
// --------------------------------------------------------------------------

fn prose_base(theme: &HermesTheme, level: u8) -> Div {
    let size = MockupTypeScale::heading_size(level);
    let mut prose = div()
        .text_size(theme.font(size))
        .line_height(theme.prose_line_height(level))
        .text_color(if level > 0 {
            theme.mockup_text
        } else {
            theme.mockup_text_base
        });
    if level > 0 {
        prose = prose.font_weight(FontWeight::BOLD);
    }
    prose
}

fn prose_style(theme: &HermesTheme, level: u8) -> Div {
    prose_base(theme, level).w_full().min_w_0()
}

fn split_inline_token_lines(tokens: &[InlineToken]) -> Vec<Vec<InlineToken>> {
    let mut lines: Vec<Vec<InlineToken>> = vec![Vec::new()];
    for token in tokens {
        let mut parts = token.text.split('\n');
        if let Some(first) = parts.next() {
            if !first.is_empty() {
                let mut part_tok = token.clone();
                part_tok.text = first.to_string();
                lines.last_mut().expect("non-empty lines").push(part_tok);
            }
        }
        for next_part in parts {
            let mut new_line = Vec::new();
            if !next_part.is_empty() {
                let mut part_tok = token.clone();
                part_tok.text = next_part.to_string();
                new_line.push(part_tok);
            }
            lines.push(new_line);
        }
    }
    if lines.len() > 1 && lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

struct MarkdownCacheEntry {
    hash: u64,
    /// Length of the rendered source; identity is `(hash, len)`, so the cache
    /// never retains a second copy of the text it was built from.
    len: usize,
    blocks: Arc<Vec<MarkdownBlock>>,
}

/// Blocks for one rendered Markdown string: settled segments plus the current
/// tail. Segments are shared `Arc`s so an append-only streaming re-render
/// never clones already-parsed blocks.
pub struct MarkdownBlockView {
    segments: Vec<Arc<Vec<MarkdownBlock>>>,
    tail: Arc<Vec<MarkdownBlock>>,
}

impl MarkdownBlockView {
    fn single(blocks: Arc<Vec<MarkdownBlock>>) -> Self {
        Self {
            segments: Vec::new(),
            tail: blocks,
        }
    }

    fn iter(&self) -> impl DoubleEndedIterator<Item = &MarkdownBlock> + '_ {
        self.segments
            .iter()
            .flat_map(|segment| segment.iter())
            .chain(self.tail.iter())
    }
}

/// Incremental parse state for the message currently streaming. Everything
/// before `boundary` is byte-verified settled; only the tail re-parses per frame.
struct StreamingMarkdownState {
    prefix: Arc<str>,
    boundary: usize,
    segments: Vec<Arc<Vec<MarkdownBlock>>>,
    tail: Arc<Vec<MarkdownBlock>>,
}

thread_local! {
    static STREAMING_MD: RefCell<Option<StreamingMarkdownState>> = const { RefCell::new(None) };
}

fn streaming_markdown_update(content: &str) -> Option<MarkdownBlockView> {
    STREAMING_MD.with(|slot| {
        let mut slot = slot.borrow_mut();
        let state = slot.as_mut()?;
        if content.len() < state.boundary {
            return None;
        }
        if content.as_bytes()[..state.boundary] != state.prefix.as_bytes()[..state.boundary] {
            return None;
        }
        let tail_src = &content[state.boundary..];
        let (mut blocks, offsets) = parse_markdown_with_offsets(tail_src);
        let last = offsets.len().checked_sub(1)?;
        let tail_block = blocks.pop()?;
        if !blocks.is_empty() {
            state.segments.push(Arc::new(blocks));
            state.boundary += offsets[last];
            state.prefix = Arc::from(&content[..state.boundary]);
        }
        state.tail = Arc::new(vec![tail_block]);
        Some(MarkdownBlockView {
            segments: state.segments.clone(),
            tail: Arc::clone(&state.tail),
        })
    })
}

fn remember_streaming_source(content: &str, blocks: &[MarkdownBlock], offsets: &[usize]) {
    let Some((&last_off, head_offsets)) = offsets.split_last() else {
        return;
    };
    let segments = if head_offsets.is_empty() {
        Vec::new()
    } else {
        vec![Arc::new(blocks[..head_offsets.len()].to_vec())]
    };
    let tail = Arc::new(vec![blocks[offsets.len() - 1].clone()]);
    STREAMING_MD.with(|slot| {
        *slot.borrow_mut() = Some(StreamingMarkdownState {
            prefix: Arc::from(&content[..last_off]),
            boundary: last_off,
            segments,
            tail,
        });
    });
}

struct InlineTokenCacheEntry {
    hash: u64,
    len: usize,
    tokens: Arc<Vec<InlineToken>>,
}

#[derive(Clone, PartialEq, Eq)]
struct TextRunsStyleKey {
    default_bold: bool,
    default_color_bits: [u32; 4],
    text_color_bits: [u32; 4],
    inline_code_bg_bits: [u32; 4],
    accent_blue_bits: [u32; 4],
    sans_family: SharedString,
    mono_family: SharedString,
}

struct TextRunsCacheEntry {
    hash: u64,
    len: usize,
    style: TextRunsStyleKey,
    full_text: SharedString,
    runs: Vec<TextRun>,
}

const MARKDOWN_CACHE_CAP: usize = 32;
const INLINE_CACHE_CAP: usize = 128;
const TEXT_RUNS_CACHE_CAP: usize = 128;
/// Retained source bytes per render cache.
const MARKDOWN_CACHE_BYTES: usize = 6 * 1024 * 1024;
const INLINE_CACHE_BYTES: usize = 4 * 1024 * 1024;
const TEXT_RUNS_CACHE_BYTES: usize = 4 * 1024 * 1024;

thread_local! {
    static MARKDOWN_CACHE: RefCell<ByteBudgetedCache<MarkdownCacheEntry>> =
        const { RefCell::new(ByteBudgetedCache::new(MARKDOWN_CACHE_CAP, MARKDOWN_CACHE_BYTES)) };
    static INLINE_CACHE: RefCell<ByteBudgetedCache<InlineTokenCacheEntry>> =
        const { RefCell::new(ByteBudgetedCache::new(INLINE_CACHE_CAP, INLINE_CACHE_BYTES)) };
    static TEXT_RUNS_CACHE: RefCell<ByteBudgetedCache<TextRunsCacheEntry>> =
        const { RefCell::new(ByteBudgetedCache::new(TEXT_RUNS_CACHE_CAP, TEXT_RUNS_CACHE_BYTES)) };
}

fn hash_str(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn rgba_bits(c: Rgba) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

fn cached_markdown_blocks(content: &str) -> MarkdownBlockView {
    if let Some(view) = streaming_markdown_update(content) {
        return view;
    }

    let hash = hash_str(content);
    if let Some(hit) = MARKDOWN_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache
            .entries
            .iter()
            .position(|entry| entry.hash == hash && entry.len == content.len())?;
        let entry = cache.entries.remove(pos).expect("valid cache position");
        let blocks = Arc::clone(&entry.blocks);
        cache.entries.push_back(entry);
        Some(blocks)
    }) {
        return MarkdownBlockView::single(hit);
    }

    let (parsed, offsets) = parse_markdown_with_offsets(content);
    let blocks = Arc::new(parsed);
    MARKDOWN_CACHE.with(|cache| {
        cache.borrow_mut().push(
            MarkdownCacheEntry {
                hash,
                len: content.len(),
                blocks: Arc::clone(&blocks),
            },
            |entry| entry.len,
        );
    });
    remember_streaming_source(content, &blocks, &offsets);
    MarkdownBlockView::single(blocks)
}

fn cached_inline_tokens(text: &str) -> Arc<Vec<InlineToken>> {
    let hash = hash_str(text);
    if let Some(hit) = INLINE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache
            .entries
            .iter()
            .position(|entry| entry.hash == hash && entry.len == text.len())?;
        let entry = cache.entries.remove(pos).expect("valid cache position");
        let tokens = Arc::clone(&entry.tokens);
        cache.entries.push_back(entry);
        Some(tokens)
    }) {
        return hit;
    }

    let tokens = Arc::new(parse_inline(text));
    INLINE_CACHE.with(|cache| {
        cache.borrow_mut().push(
            InlineTokenCacheEntry {
                hash,
                len: text.len(),
                tokens: Arc::clone(&tokens),
            },
            |entry| entry.len,
        );
    });
    tokens
}

fn cached_text_runs(
    raw: &str,
    tokens: &[InlineToken],
    theme: &HermesTheme,
    default_bold: bool,
    default_color: Rgba,
) -> (SharedString, Vec<TextRun>) {
    let sans_family = theme
        .font_sans()
        .first()
        .cloned()
        .unwrap_or_else(|| SharedString::from(".SystemFont"));
    let mono_family = theme
        .font_mono()
        .first()
        .cloned()
        .unwrap_or_else(|| SharedString::from("Menlo"));
    let style = TextRunsStyleKey {
        default_bold,
        default_color_bits: rgba_bits(default_color),
        text_color_bits: rgba_bits(theme.mockup_text),
        inline_code_bg_bits: rgba_bits(theme.mockup_inline_code_bg),
        accent_blue_bits: rgba_bits(theme.accent_blue()),
        sans_family,
        mono_family,
    };
    let hash = hash_str(raw);

    if let Some(hit) = TEXT_RUNS_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache
            .entries
            .iter()
            .position(|entry| {
                entry.hash == hash && entry.len == raw.len() && entry.style == style
            })?;
        let entry = cache.entries.remove(pos).expect("valid cache position");
        let result = (entry.full_text.clone(), entry.runs.clone());
        cache.entries.push_back(entry);
        Some(result)
    }) {
        return hit;
    }

    let (full_text, runs) = build_text_runs(tokens, theme, default_bold, default_color);
    let shared = SharedString::from(full_text);
    TEXT_RUNS_CACHE.with(|cache| {
        cache.borrow_mut().push(
            TextRunsCacheEntry {
                hash,
                len: raw.len(),
                style,
                full_text: shared.clone(),
                runs: runs.clone(),
            },
            |entry| entry.len,
        );
    });
    (shared, runs)
}

fn build_text_runs(
    tokens: &[InlineToken],
    theme: &HermesTheme,
    default_bold: bool,
    default_color: Rgba,
) -> (String, Vec<TextRun>) {
    let sans_family = theme
        .font_sans()
        .first()
        .cloned()
        .unwrap_or_else(|| SharedString::from(".SystemFont"));
    let mono_family = theme
        .font_mono()
        .first()
        .cloned()
        .unwrap_or_else(|| SharedString::from("Menlo"));

    let mut full_text = String::new();
    let mut runs = Vec::new();
    for token in tokens {
        if token.text.is_empty() {
            continue;
        }
        full_text.push_str(&token.text);
        let is_bold = default_bold || token.bold;
        let mut font = if token.code {
            gpui::font(mono_family.clone())
        } else {
            gpui::font(sans_family.clone())
        };
        if is_bold {
            font.weight = FontWeight::BOLD;
        }
        if token.italic {
            font.style = FontStyle::Italic;
        }
        let color: Rgba = if token.link.is_some() {
            theme.accent_blue()
        } else if token.code || is_bold {
            theme.mockup_text
        } else {
            default_color
        };
        let underline = token.link.as_ref().map(|_| UnderlineStyle {
            thickness: px(1.0),
            color: Some(theme.accent_blue().into()),
            wavy: false,
        });
        runs.push(TextRun {
            len: token.text.len(),
            font,
            color: color.into(),
            background_color: if token.code {
                Some(theme.mockup_inline_code_bg.into())
            } else {
                None
            },
            underline,
            strikethrough: None,
        });
    }
    (full_text, runs)
}

fn split_inline_segments(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut saw_non_ws = false;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if saw_non_ws {
                // Keep trailing spaces attached to the word or standalone cleanly without mid-word wraps.
                continue;
            }
        } else if idx > start && text[start..idx].chars().all(char::is_whitespace) {
            out.push(&text[start..idx]);
            start = idx;
            saw_non_ws = true;
        } else if !saw_non_ws {
            saw_non_ws = true;
        } else if idx > start {
            let prev = text[start..idx].chars().next_back();
            if prev.is_some_and(char::is_whitespace) {
                out.push(&text[start..idx]);
                start = idx;
            }
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn style_inline_node(
    token: &InlineToken,
    theme: &HermesTheme,
    default_bold: bool,
    default_color: Rgba,
) -> Div {
    let is_bold = default_bold || token.bold;
    let mut view = div()
        .flex_none()
        .max_w_full()
        .whitespace_normal()
        .text_color(default_color);
    if token.code {
        view = view
            .px(px(3.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(theme.mockup_inline_code_bg)
            .font_family(theme.font_mono()[0].clone())
            .text_size(px(MockupTypeScale::INLINE_CODE_SIZE))
            .text_color(theme.mockup_text);
    }
    if is_bold {
        view = view
            .font_weight(FontWeight::BOLD)
            .text_color(theme.mockup_text);
    }
    if token.italic {
        view = view.italic();
    }
    view
}

fn render_inline_tokens_styled(
    tokens: &[InlineToken],
    theme: &HermesTheme,
    id_prefix: &str,
    default_bold: bool,
    default_color: Rgba,
    on_link: Option<&LinkClickHandler>,
) -> Div {
    let has_links = tokens.iter().any(|t| t.link.is_some());
    if !has_links {
        let (full_text, runs) = build_text_runs(tokens, theme, default_bold, default_color);
        if full_text.is_empty() {
            return div().w_full().min_w_0();
        }
        return div()
            .w_full()
            .min_w_0()
            .child(crate::ui::SelectableText::new(
                format!("sel_inline_{id_prefix}"),
                full_text,
                Some(runs),
                theme.selection_tint().into(),
            ));
    }

    // Interactive and code-bearing paragraphs use wrapping, non-shrinking inline
    // boxes so Taffy cannot collapse them while links and long tokens still wrap.
    let lines = split_inline_token_lines(tokens);
    let mut container = div().w_full().min_w_0().flex().flex_col();
    let mut token_index = 0usize;

    for line_tokens in lines {
        let mut row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_baseline();
        if line_tokens.is_empty() {
            row = row.min_h(px(14.0));
        } else {
            for token in &line_tokens {
                if let Some(url) = &token.link {
                    let selector = format!("markdown_link_{id_prefix}_{token_index}");
                    let url_owned = url.clone();
                    let is_citation = url_owned.starts_with("hex-cite://");
                    let mut link = style_inline_node(token, theme, default_bold, default_color)
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector)
                        .text_color(theme.accent_blue())
                        .cursor_pointer();
                    if is_citation {
                        link = link
                            .px(px(5.0))
                            .mx(px(2.0))
                            .rounded(px(5.0))
                            .bg(theme.mockup_accent_chip_bg)
                            .text_size(px(MockupTypeScale::CHIP_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|this| this.bg(theme.mockup_hover).text_color(theme.mockup_text_bright))
                            .child(token.text.clone());
                    } else {
                        link = link
                            .underline()
                            .hover(|this| this.text_color(theme.mockup_text))
                            .child(token.text.clone());
                    }
                    let link_handler = on_link.cloned();
                    link.interactivity().on_click(move |_, window, cx| {
                        if let Some(handler) = &link_handler {
                            handler(&url_owned, window, cx);
                        } else if !url_owned.starts_with("hex-cite://") {
                            cx.open_url(&url_owned);
                        }
                    });
                    row = row.child(link);
                } else if token.code {
                    let selector = format!("markdown_code_{id_prefix}_{token_index}");
                    row = row.child(
                        style_inline_node(token, theme, default_bold, default_color)
                            .debug_selector(move || selector)
                            .child(token.text.clone()),
                    );
                } else {
                    for (segment_index, seg) in
                        split_inline_segments(&token.text).into_iter().enumerate()
                    {
                        let selector =
                            format!("markdown_text_{id_prefix}_{token_index}_{segment_index}");
                        row = row.child(
                            style_inline_node(token, theme, default_bold, default_color)
                                .debug_selector(move || selector)
                                .child(seg.to_string()),
                        );
                    }
                }
                token_index += 1;
            }
        }
        container = container.child(row);
    }

    container
}

fn render_inline_markdown_styled(
    raw: &str,
    theme: &HermesTheme,
    id_prefix: &str,
    default_bold: bool,
    default_color: Rgba,
    on_link: Option<&LinkClickHandler>,
) -> Div {
    let tokens = cached_inline_tokens(raw);
    let has_links = tokens.iter().any(|t| t.link.is_some());
    if !has_links {
        let (full_text, runs) = cached_text_runs(raw, &tokens, theme, default_bold, default_color);
        if full_text.is_empty() {
            return div().w_full().min_w_0();
        }
        return div()
            .w_full()
            .min_w_0()
            .child(crate::ui::SelectableText::new(
                format!("sel_inline_{id_prefix}"),
                full_text,
                Some(runs),
                theme.selection_tint().into(),
            ));
    }
    render_inline_tokens_styled(
        &tokens,
        theme,
        id_prefix,
        default_bold,
        default_color,
        on_link,
    )
}

fn render_inline_markdown(
    raw: &str,
    theme: &HermesTheme,
    id_prefix: &str,
    on_link: Option<&LinkClickHandler>,
) -> Div {
    render_inline_markdown_styled(
        raw,
        theme,
        id_prefix,
        false,
        theme.mockup_text_base,
        on_link,
    )
}

fn render_markdown_table(
    headers: &[String],
    rows: &[Vec<String>],
    theme: &HermesTheme,
    id_prefix: &str,
    on_link: Option<&LinkClickHandler>,
) -> Div {
    let columns = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);

    let mut col_weights = vec![10.0_f32; columns];
    for (col, weight) in col_weights.iter_mut().enumerate() {
        let mut max_chars = headers.get(col).map(|s| s.chars().count()).unwrap_or(0);
        for row in rows {
            if let Some(cell) = row.get(col) {
                max_chars = max_chars.max(cell.chars().count());
            }
        }
        *weight = (max_chars as f32).clamp(10.0, 38.0);
    }

    let wide_horizontal = columns > 5;
    let mut inner = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .text_size(theme.font(MockupTypeScale::TABLE_SIZE))
        .line_height(theme.table_line_height());
    if wide_horizontal {
        inner = inner.min_w(px((columns as f32 * 115.0).max(320.0)));
    }

    let style_table_cell = |mut cell: Div, col: usize, wide: bool| -> Div {
        if wide {
            cell = cell.flex_1().min_w(px(110.0));
        } else {
            let s = cell.style();
            s.flex_grow = Some(col_weights[col]);
            s.flex_shrink = Some(1.0);
            s.flex_basis = Some(relative(0.0).into());
            cell = cell.min_w(px(56.0));
        }
        cell
    };

    let mut header = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .bg(theme.mockup_sidebar);
    for index in 0..columns {
        let text = headers.get(index).map(String::as_str).unwrap_or("");
        let cell_id = format!("md_table_cell_{id_prefix}_header_{index}");
        let mut cell = style_table_cell(
            div()
                .debug_selector(move || cell_id)
                .px(px(10.0))
                .py(px(8.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme.mockup_text)
                .child(render_inline_markdown_styled(
                    text,
                    theme,
                    &format!("{id_prefix}_header_{index}"),
                    true,
                    theme.mockup_text,
                    on_link,
                )),
            index,
            wide_horizontal,
        );
        if index + 1 < columns {
            cell = cell.border_r_1().border_color(theme.mockup_border);
        }
        header = header.child(cell);
    }
    inner = inner.child(header);

    for (row_index, row) in rows.iter().enumerate() {
        let mut table_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row();
        for column in 0..columns {
            let text = row.get(column).map(String::as_str).unwrap_or("");
            let cell_id = format!("md_table_cell_{id_prefix}_row_{row_index}_{column}");
            let mut cell = style_table_cell(
                div()
                    .debug_selector(move || cell_id)
                    .px(px(10.0))
                    .py(px(7.0))
                    .border_t_1()
                    .border_color(theme.mockup_border)
                    .text_color(theme.mockup_text_base)
                    .child(render_inline_markdown_styled(
                        text,
                        theme,
                        &format!("{id_prefix}_row_{row_index}_{column}"),
                        false,
                        theme.mockup_text_base,
                        on_link,
                    )),
                column,
                wide_horizontal,
            );
            if column + 1 < columns {
                cell = cell.border_r_1().border_color(theme.mockup_border);
            }
            table_row = table_row.child(cell);
        }
        inner = inner.child(table_row);
    }

    let scroll_id = format!("table_{id_prefix}_scroll");
    let debug_id = scroll_id.clone();
    let mut wrapper = div()
        .w_full()
        .min_w_0()
        .debug_selector(move || debug_id)
        .rounded(px(8.0))
        .border_1()
        .border_color(theme.mockup_border)
        .bg(theme.mockup_surface);
    wrapper = if wide_horizontal {
        wrapper.scroll_x(&scroll_id)
    } else {
        wrapper.overflow_hidden()
    };
    wrapper.child(inner)
}

fn render_markdown_block(
    block: &MarkdownBlock,
    theme: &HermesTheme,
    id_prefix: &str,
    on_copy: Option<&TextCopyHandler>,
    on_link: Option<&LinkClickHandler>,
    on_code_menu: Option<&CodeContextMenuHandler>,
    on_error: Option<&ActionErrorHandler>,
) -> Div {
    match block {
        MarkdownBlock::Paragraph(text) => {
            prose_style(theme, 0).child(render_inline_markdown(text, theme, id_prefix, on_link))
        }
        MarkdownBlock::Heading { level, text } => {
            let level = (*level).min(4);
            prose_style(theme, level).child(render_inline_markdown_styled(
                text,
                theme,
                id_prefix,
                level > 0,
                if level > 0 {
                    theme.mockup_text
                } else {
                    theme.mockup_text_base
                },
                on_link,
            ))
        }
        MarkdownBlock::List { items } => {
            let mut list = div().w_full().min_w_0().flex().flex_col().gap_1();
            for (index, item) in items.iter().enumerate() {
                let marker = if item.ordered {
                    format!("{}.", item.number)
                } else {
                    "•".to_string()
                };
                let row_sel = format!("md_list_row_{id_prefix}_{index}");
                let body_sel = format!("md_list_body_{id_prefix}_{index}");
                list = list.child(
                    div()
                        .debug_selector(move || row_sel)
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .pl(px((item.indent.min(8) as f32) * 16.0))
                        .child(
                            div()
                                .w(px(24.0))
                                .flex_none()
                                .text_size(theme.font(MockupTypeScale::BASE_SIZE))
                                .line_height(theme.line_height(MockupTypeScale::BASE_LINE_HEIGHT))
                                .text_color(theme.mockup_text_dim)
                                .child(marker),
                        )
                        .child(
                            prose_base(theme, 0)
                                .debug_selector(move || body_sel)
                                .flex_1()
                                .min_w_0()
                                .child(render_inline_markdown(
                                    &item.text,
                                    theme,
                                    &format!("{id_prefix}_{index}"),
                                    on_link,
                                )),
                        ),
                );
            }
            list
        }
        MarkdownBlock::BlockQuote(blocks) => div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .border_l_2()
            .border_color(theme.mockup_border_strong)
            .pl(px(12.0))
            .text_color(theme.mockup_text_muted)
            .child(render_markdown_blocks(
                blocks.iter(),
                theme,
                &format!("{id_prefix}_quote"),
                on_copy,
                on_link,
                on_code_menu,
                on_error,
            )),
        MarkdownBlock::Code { language, code } => {
            if language.trim().eq_ignore_ascii_case("mermaid") {
                if let Some(chart) = crate::ui::mermaid::parse_flowchart(code) {
                    return render_mermaid_block(
                        &chart,
                        code,
                        &format!("mmd_{id_prefix}"),
                        theme,
                        on_copy,
                    );
                }
            }
            render_code_block_with_menu(
                code,
                language,
                &format!("code_{id_prefix}"),
                theme,
                on_copy,
                on_code_menu,
                on_error,
            )
        }
        MarkdownBlock::Math(text) => {
            render_math_block(text, &format!("math_{id_prefix}"), theme, on_copy)
        }
        MarkdownBlock::Table { headers, rows } => {
            render_markdown_table(headers, rows, theme, id_prefix, on_link)
        }
        MarkdownBlock::Rule => div()
            .w_full()
            .h(px(1.0))
            .my(px(4.0))
            .bg(theme.mockup_border),
    }
}

fn render_markdown_blocks<'a>(
    blocks: impl Iterator<Item = &'a MarkdownBlock>,
    theme: &HermesTheme,
    id_prefix: &str,
    on_copy: Option<&TextCopyHandler>,
    on_link: Option<&LinkClickHandler>,
    on_code_menu: Option<&CodeContextMenuHandler>,
    on_error: Option<&ActionErrorHandler>,
) -> Div {
    let mut container = div().w_full().min_w_0().flex().flex_col().gap_3();
    for (index, block) in blocks.enumerate() {
        container = container.child(render_markdown_block(
            block,
            theme,
            &format!("{id_prefix}_{index}"),
            on_copy,
            on_link,
            on_code_menu,
            on_error,
        ));
    }
    container
}

pub fn render_markdown(
    content: &str,
    theme: &HermesTheme,
    id_prefix: &str,
    on_copy: Option<&TextCopyHandler>,
) -> Div {
    let blocks = cached_markdown_blocks(content);
    render_markdown_blocks(blocks.iter(), theme, id_prefix, on_copy, None, None, None)
}

/// Render Markdown with an explicit link/citation click callback (e.g. `hex-cite://n`).
pub fn render_markdown_with_links(
    content: &str,
    theme: &HermesTheme,
    id_prefix: &str,
    on_copy: Option<&TextCopyHandler>,
    on_link: Option<&LinkClickHandler>,
) -> Div {
    let blocks = cached_markdown_blocks(content);
    render_markdown_blocks(blocks.iter(), theme, id_prefix, on_copy, on_link, None, None)
}

/// Render Markdown with a right-click context menu handler on code blocks.
pub fn render_markdown_with_code_menu(
    content: &str,
    theme: &HermesTheme,
    id_prefix: &str,
    on_copy: Option<&TextCopyHandler>,
    on_code_menu: Option<&CodeContextMenuHandler>,
    on_error: Option<&ActionErrorHandler>,
) -> Div {
    let blocks = cached_markdown_blocks(content);
    render_markdown_blocks(
        blocks.iter(),
        theme,
        id_prefix,
        on_copy,
        None,
        on_code_menu,
        on_error,
    )
}

fn render_code_block_with_menu(
    code: &str,
    language: &str,
    id: &str,
    theme: &HermesTheme,
    on_copy: Option<&TextCopyHandler>,
    on_code_menu: Option<&CodeContextMenuHandler>,
    on_error: Option<&ActionErrorHandler>,
) -> Div {
    let block = render_code_block(code, language, id, theme, on_copy, on_error);
    if let Some(menu) = on_code_menu.cloned() {
        let snippet = code.to_string();
        let filename = format!(
            "hex-snippet-{}.{}",
            sanitize_snippet_id(id),
            snippet_extension(language)
        );
        block.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            menu(snippet.clone(), filename.clone(), event.position, window, cx);
        })
    } else {
        block
    }
}

fn render_code_block(
    code: &str,
    language: &str,
    id: &str,
    theme: &HermesTheme,
    on_copy: Option<&TextCopyHandler>,
    on_error: Option<&ActionErrorHandler>,
) -> Div {
    let (preview, truncated) = on_copy
        .map(|_| preview_text_shared(code, 400))
        .unwrap_or_else(|| (SharedString::from(code.to_string()), false));
    let label = if language.is_empty() {
        "code"
    } else {
        language
    };
    let open_selector = format!("code_open_{id}");
    let open_snippet = code.to_string();
    let open_filename = format!(
        "hex-snippet-{}.{}",
        sanitize_snippet_id(id),
        snippet_extension(language)
    );
    let mut actions = div().flex().flex_row().items_center().gap(px(6.0));
    if !code.trim().is_empty() {
        let on_open_err = on_error.cloned();
        actions = actions.child(
            div()
                .id(SharedString::from(open_selector.clone()))
                .debug_selector(move || open_selector)
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(5.0))
                .text_size(px(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .cursor_pointer()
                .hover(|this| this.bg(theme.mockup_hover).text_color(theme.mockup_text))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    let _ = event;
                    if let Err(err) = open_code_snippet(&open_snippet, &open_filename) {
                        log::warn!("{err}");
                        if let Some(cb) = on_open_err.as_ref() {
                            cb(err, window, cx);
                        }
                    }
                })
                .child(crate::ui::icon_svg("file", 12.0).text_color(theme.mockup_text_dim))
                .child("Open"),
        );
    }
    actions = actions.child(copy_button(id, code, on_copy, theme));
    let mut block = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border_1()
        .border_color(theme.mockup_border)
        .bg(theme.mockup_sidebar)
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px(px(10.0))
                .py(px(5.0))
                .border_b_1()
                .border_color(theme.mockup_border)
                .text_size(px(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child(div().min_w_0().truncate().child(label.to_string()))
                .child(actions),
        )
        .child({
            let line_count = preview.lines().count().max(1);
            let estimated_height =
                (line_count as f32) * MockupTypeScale::DIFF_LINE_HEIGHT + 20.0;
            let scroll_id = format!("code_{id}_scroll");
            let body = div().w_full().min_w_0();
            let body = body
                .px(px(12.0))
                .py(px(10.0))
                .font_family(theme.font_mono()[0].clone())
                .text_size(px(MockupTypeScale::DIFF_SIZE))
                .line_height(px(MockupTypeScale::DIFF_LINE_HEIGHT))
                .text_color(theme.mockup_text_base)
                .whitespace_nowrap()
                .child(
                    crate::ui::SelectableText::new(
                        format!("sel_code_{id}"),
                        preview,
                        None,
                        theme.selection_tint().into(),
                    )
                    .code_block(true),
                );
            if estimated_height > PAYLOAD_MAX_HEIGHT {
                body.max_h(px(PAYLOAD_MAX_HEIGHT))
                    .scroll_both(&scroll_id)
                    .into_any_element()
            } else {
                body.scroll_x(&scroll_id).into_any_element()
            }
        });
    if truncated {
        block = block.child(preview_notice(theme));
    }
    block
}

/// Display math rendered through the TeX-to-Unicode subset in `ui::tex`
/// directly in the message flow without code-block chrome.
fn render_math_block(
    source: &str,
    id: &str,
    theme: &HermesTheme,
    on_copy: Option<&TextCopyHandler>,
) -> Div {
    let text = crate::ui::tex::to_unicode(source);
    let group_name = SharedString::from(format!("math_group_{id}"));
    div()
        .w_full()
        .min_w_0()
        .group(group_name.clone())
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .px(px(28.0))
        .py(px(10.0))
        .text_size(px(MockupTypeScale::BASE_SIZE + 8.0))
        .line_height(px(MockupTypeScale::BASE_LINE_HEIGHT + 8.0))
        .text_color(theme.mockup_text_bright)
        .child(crate::ui::SelectableText::new(
            format!("sel_math_{id}"),
            text,
            None,
            theme.selection_tint().into(),
        ))
        .child(
            div()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .opacity(0.0)
                .group_hover(group_name, |style| style.opacity(1.0))
                .child(copy_button(id, source, on_copy, theme)),
        )
}

/// A parsed Mermaid flowchart rendered as indented node rows with edge labels.
fn render_mermaid_block(
    chart: &crate::ui::mermaid::Flowchart,
    source: &str,
    id: &str,
    theme: &HermesTheme,
    on_copy: Option<&TextCopyHandler>,
) -> Div {
    let rows = crate::ui::mermaid::layout(chart);
    let mut tree_edges = std::collections::BTreeSet::new();
    let mut body = div()
        .w_full()
        .min_w_0()
        .max_h(px(420.0))
        .scroll_y(&format!("mermaid_body_{id}"))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .py(px(10.0));

    for row in &rows {
        let node = &chart.nodes[row.node];
        let mut line = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pl(px((row.depth.min(8) as f32) * 18.0));
        if let Some(edge_index) = row.via {
            tree_edges.insert(edge_index);
            line = line.child(
                div()
                    .flex_none()
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("↳"),
            );
            if let Some(label) = chart.edges[edge_index].label.as_ref() {
                line = line.child(
                    div()
                        .flex_none()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.mockup_inline_code_bg)
                        .text_size(px(MockupTypeScale::CHIP_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(SharedString::from(label.clone())),
                );
            }
        }
        let radius = match node.shape {
            crate::ui::mermaid::NodeShape::Circle => 999.0,
            crate::ui::mermaid::NodeShape::Decision => 4.0,
            _ => 6.0,
        };
        let border = if node.shape == crate::ui::mermaid::NodeShape::Decision {
            theme.accent_blue()
        } else {
            theme.mockup_border
        };
        line = line.child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(radius))
                .border_1()
                .border_color(border)
                .bg(theme.mockup_seg_active)
                .text_size(px(MockupTypeScale::BASE_SIZE))
                .text_color(theme.mockup_text)
                .child(SharedString::from(node.label.clone())),
        );
        body = body.child(line);
    }

    let mut extras = Vec::new();
    for (index, edge) in chart.edges.iter().enumerate() {
        if tree_edges.contains(&index) {
            continue;
        }
        let label = edge
            .label
            .as_ref()
            .map(|label| format!(" ({label})"))
            .unwrap_or_default();
        let connector = if edge.arrow { "→" } else { "—" };
        extras.push(format!(
            "{} {} {}{}",
            chart.nodes[edge.from].label, connector, chart.nodes[edge.to].label, label
        ));
    }
    if !extras.is_empty() {
        let mut footer = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .mt(px(4.0))
            .pt(px(6.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .text_size(px(MockupTypeScale::CHIP_SIZE))
            .text_color(theme.mockup_text_dim);
        for extra in extras {
            footer = footer.child(div().min_w_0().truncate().child(extra));
        }
        body = body.child(footer);
    }

    let group_name = SharedString::from(format!("mmd_group_{id}"));
    div()
        .w_full()
        .min_w_0()
        .group(group_name.clone())
        .relative()
        .flex()
        .flex_col()
        .py(px(4.0))
        .child(body)
        .child(
            div()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .opacity(0.0)
                .group_hover(group_name, |style| style.opacity(1.0))
                .child(copy_button(id, source, on_copy, theme)),
        )
}

// --------------------------------------------------------------------------
// Action bar + Changes card
// --------------------------------------------------------------------------

/// An action-bar SVG icon: gpui does not flow container text color into svg
/// children, so the icon carries its own tint and brightens via group_hover
/// on the enclosing button group (hover restyle reaches the stroke).
fn action_icon(name: &str, size: f32, group: &str, tint: Rgba, hover_tint: Rgba) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .w(px(size))
        .h(px(size))
        .flex_none()
        .text_color(tint)
        .group_hover(SharedString::from(group.to_string()), move |s| {
            s.text_color(hover_tint)
        })
}

/// One action-bar button: flex row (icon, optional label, optional trailing
/// chevron) at 13.5px `#858585`; becomes a cursor-pointer target when a
/// handler is wired.
fn action_button(
    theme: &HermesTheme,
    key: String,
    handler: Option<&ClickHandler>,
    icon: &str,
    label: Option<&str>,
    trailing_icon: Option<(&str, f32)>,
) -> AnyElement {
    let group_name = format!("actb_{key}");
    let mut button = div()
        .group(SharedString::from(group_name.clone()))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(ACTION_BUTTON_GAP))
        .text_size(px(MockupTypeScale::ACTION_BAR_SIZE))
        .text_color(theme.mockup_text_dim)
        .hover(|s| s.text_color(theme.mockup_text))
        .child(action_icon(
            icon,
            ACTION_ICON_SIZE,
            &group_name,
            theme.mockup_text_dim,
            theme.mockup_text,
        ));
    if let Some(label) = label {
        button = button.child(label.to_string());
    }
    if let Some((icon, size)) = trailing_icon {
        button = button.child(action_icon(
            icon,
            size,
            &group_name,
            theme.mockup_text_dim,
            theme.mockup_text,
        ));
    }
    match handler {
        Some(handler) => {
            let handler = handler.clone();
            button
                .id(SharedString::from(key))
                .cursor_pointer()
                .on_click(move |event, window, cx| handler(event, window, cx))
                .into_any_element()
        }
        None => button.into_any_element(),
    }
}

/// Builds the mockup action bar for one assistant message: Copy, Retry, then
/// the real token count when known. Controls without handlers stay noninteractive.
pub fn mockup_action_bar(
    theme: &HermesTheme,
    id: &str,
    token_count: Option<String>,
    handlers: &ActionBarHandlers,
) -> Div {
    let mut row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(ACTION_BAR_GAP));

    row = row.child(action_button(
        theme,
        format!("action_copy_{id}"),
        handlers.copy.as_ref(),
        "files",
        Some(ACTION_BAR_LABELS[0]),
        None,
    ));
    row = row.child(action_button(
        theme,
        format!("action_retry_{id}"),
        handlers.retry.as_ref(),
        "retry",
        Some(ACTION_BAR_LABELS[1]),
        Some(("chevron-down", ACTION_CHEV_SIZE)),
    ));

    if let Some(tokens) = token_count {
        row = row.child(
            div()
                .text_size(px(MockupTypeScale::TOKEN_COUNT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child(tokens),
        );
    }
    row
}

/// Formats the Changes-button summary: `"N files, +A −D"` with a U+2212 minus.
pub fn changes_summary(file_count: usize, adds: usize, dels: usize) -> String {
    format!(
        "{file_count} file{}, +{adds} \u{2212}{dels}",
        if file_count == 1 { "" } else { "s" }
    )
}

// --------------------------------------------------------------------------
// Message models
// --------------------------------------------------------------------------

/// Best-effort file label for the Changes card: the path from a diff, else the
/// tool's own name.
fn file_label_from_tool(tool: &ToolCallCard) -> String {
    if let Some(view) = tool.diff_view() {
        if let Some(file) = view.diff.files.first() {
            return file.path().to_string();
        }
    }
    tool.tool_name.clone()
}

/// User prompt block.
#[derive(Debug, Clone, PartialEq)]
pub struct UserMessageCard {
    pub id: String,
    pub content: String,
    /// Names of files attached to this prompt (display-only chips).
    pub attachments: Vec<String>,
    /// Optional formatted timestamp surfaced on hover alongside copy actions.
    pub timestamp: Option<String>,
}

impl UserMessageCard {
    pub fn new(id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            content: content.into(),
            attachments: Vec::new(),
            timestamp: None,
        }
    }

    pub fn with_attachments(mut self, attachments: Vec<String>) -> Self {
        self.attachments = attachments;
        self
    }

    pub fn with_timestamp(mut self, timestamp: impl Into<String>) -> Self {
        self.timestamp = Some(timestamp.into());
        self
    }

    /// Renders the exact mockup bubble: right-aligned `#1e1e1e` pill, radius
    /// 18, padding 10px 18px, max-width 440, 15/26 `#e6e6e6` — no border,
    /// avatar, header, or timestamp.
    pub fn render(&self, theme: &HermesTheme) -> Div {
        self.render_with_copy(theme, None)
    }

    /// Renders the classic borderless `#1e1e1e` rounded-18 user pill, optionally
    /// revealing a subtle copy icon on the left when hovered.
    pub fn render_with_copy(&self, theme: &HermesTheme, on_copy: Option<&TextCopyHandler>) -> Div {
        self.render_with_actions(theme, on_copy, None)
    }

    /// Like [`Self::render_with_copy`], plus an optional Edit affordance that
    /// reopens this prompt in the composer for edit-and-resend.
    pub fn render_with_actions(
        &self,
        theme: &HermesTheme,
        on_copy: Option<&TextCopyHandler>,
        on_edit: Option<&EditPromptHandler>,
    ) -> Div {
        self.render_with_handlers(theme, on_copy, on_edit, None)
    }

    /// Renders the user bubble with optional copy, edit, and UI error handlers.
    pub fn render_with_handlers(
        &self,
        theme: &HermesTheme,
        on_copy: Option<&TextCopyHandler>,
        on_edit: Option<&EditPromptHandler>,
        on_error: Option<&ActionErrorHandler>,
    ) -> Div {
        let group_name = SharedString::from(format!("user_turn_{}", self.id));
        let mut bubble = div()
            .max_w(px(USER_BUBBLE_MAX_WIDTH))
            .rounded(px(USER_BUBBLE_RADIUS))
            .bg(theme.mockup_hover)
            .px(px(USER_BUBBLE_PADDING_X))
            .py(px(USER_BUBBLE_PADDING_Y))
            .text_size(theme.font(MockupTypeScale::BASE_SIZE))
            .line_height(theme.line_height(MockupTypeScale::BASE_LINE_HEIGHT))
            .text_color(theme.mockup_text);
        if !self.attachments.is_empty() {
            let mut previews = div().w_full().flex().flex_wrap().gap(px(6.0)).pb(px(6.0));
            let mut has_preview = false;
            for (index, name) in self.attachments.iter().enumerate() {
                if !is_image_attachment(name) || !std::path::Path::new(name).is_file() {
                    continue;
                }
                has_preview = true;
                let path = name.clone();
                let selector = SharedString::from(format!("attachment_image_{}_{index}", self.id));
                previews = previews.child(
                    img(ImageSource::from(std::path::PathBuf::from(name)))
                        .max_w(px(240.0))
                        .max_h(px(180.0))
                        .rounded(px(8.0))
                        .object_fit(ObjectFit::Contain)
                        .cursor_pointer()
                        .hover(|this| this.opacity(0.85))
                        .id(selector)
                        .on_click({
                            let on_err = on_error.cloned();
                            move |_, window, cx| {
                                if let Err(error) =
                                    crate::platform::open_path(std::path::Path::new(&path))
                                {
                                    let msg = format!("Could not open attachment: {error}");
                                    log::warn!("{msg}");
                                    if let Some(cb) = on_err.as_ref() {
                                        cb(msg, window, cx);
                                    }
                                }
                            }
                        }),
                );
            }
            if has_preview {
                bubble = bubble.child(previews);
            }
            let mut documents = div().w_full().flex().flex_wrap().gap(px(6.0)).pb(px(6.0));
            let mut has_document = false;
            for (index, name) in self.attachments.iter().enumerate() {
                if !is_pdf_attachment(name) || !std::path::Path::new(name).is_file() {
                    continue;
                }
                has_document = true;
                let path = name.clone();
                let size = std::fs::metadata(name).map(|meta| meta.len()).unwrap_or(0);
                let selector = format!("attachment_pdf_{}_{index}", self.id);
                documents = documents.child(
                    div()
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector)
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme.mockup_border)
                        .bg(theme.mockup_sidebar)
                        .cursor_pointer()
                        .hover(|this| this.bg(theme.mockup_hover))
                        .on_click({
                            let on_err = on_error.cloned();
                            move |_, window, cx| {
                                if let Err(error) =
                                    crate::platform::open_path(std::path::Path::new(&path))
                                {
                                    let msg = format!("Could not open attachment: {error}");
                                    log::warn!("{msg}");
                                    if let Some(cb) = on_err.as_ref() {
                                        cb(msg, window, cx);
                                    }
                                }
                            }
                        })
                        .child(crate::ui::icon_svg("file", 14.0).text_color(theme.rose_fg()))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .max_w(px(220.0))
                                        .truncate()
                                        .text_size(px(MockupTypeScale::HINT_SIZE))
                                        .text_color(theme.mockup_text)
                                        .child(file_display_name(name)),
                                )
                                .child(
                                    div()
                                        .text_size(px(MockupTypeScale::CHIP_SIZE))
                                        .text_color(theme.mockup_text_dim)
                                        .child(format!("PDF · {}", format_file_size(size))),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(MockupTypeScale::CHIP_SIZE))
                                .text_color(theme.accent_blue())
                                .child("Open"),
                        ),
                );
            }
            if has_document {
                bubble = bubble.child(documents);
            }
            let mut chips = div().w_full().flex().flex_wrap().gap(px(6.0)).pb(px(6.0));
            for name in &self.attachments {
                chips = chips.child(
                    div()
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(theme.mockup_chip)
                        .text_color(theme.mockup_text_muted)
                        .child(file_display_name(name)),
                );
            }
            bubble = bubble.child(chips);
        }
        bubble = bubble.child(crate::ui::SelectableText::new(
            format!("sel_user_{}", self.id),
            self.content.clone(),
            None,
            theme.selection_tint().into(),
        ));

        let mut row = div()
            .group(group_name.clone())
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(8.0));
        if on_edit.is_some() {
            let handler = on_edit.cloned().unwrap();
            let row_group = group_name.clone();
            let selector = format!("user_edit_{}", self.id);
            row = row.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .cursor_pointer()
                    .opacity(0.0)
                    .group_hover(row_group, |style| style.opacity(1.0))
                    .hover(|style| style.bg(theme.mockup_hover).text_color(theme.mockup_text))
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
                    .child(crate::ui::icon_svg("pencil", 12.0).text_color(theme.mockup_text_dim))
                    .child("Edit"),
            );
        }
        if on_copy.is_some() {
            row = row.child(
                div()
                    .flex_none()
                    .opacity(0.0)
                    .group_hover(group_name, |s| s.opacity(1.0))
                    .child(copy_button(
                        &format!("user_{}", self.id),
                        &self.content,
                        on_copy,
                        theme,
                    )),
            );
        }
        row.child(bubble)
    }
}

/// Strips a path down to its file name for chip display.
fn file_display_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

fn is_image_attachment(path: &str) -> bool {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff"
    )
}

fn is_pdf_attachment(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes < KB {
        format!("{bytes:.0} B")
    } else if bytes < KB * KB {
        format!("{:.1} KB", bytes / KB)
    } else {
        format!("{:.1} MB", bytes / (KB * KB))
    }
}

/// Picks a temp-file extension for "open in editor" on a fenced code block.
fn snippet_extension(language: &str) -> &'static str {
    match language.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => "rs",
        "python" | "py" => "py",
        "javascript" | "js" | "jsx" => "js",
        "typescript" | "ts" | "tsx" => "ts",
        "shell" | "sh" | "bash" | "zsh" | "console" => "sh",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yml",
        "html" => "html",
        "css" => "css",
        "sql" => "sql",
        "swift" => "swift",
        "c" => "c",
        "cpp" | "c++" => "cpp",
        "go" => "go",
        "java" => "java",
        "md" | "markdown" => "md",
        _ => "txt",
    }
}

fn sanitize_snippet_id(id: &str) -> String {
    let sanitized: String = id
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect();
    if sanitized.is_empty() {
        "snippet".to_string()
    } else {
        sanitized
    }
}

/// Writes a code block to a temp file and hands it to the OS default handler.
///
/// Each snippet lands in its own uniquely-suffixed directory (pid +
/// nanosecond timestamp): predictable shared temp paths are a symlink/clobber
/// risk in a multi-user `/tmp`, and unix files are created 0600 inside a 0700
/// directory.
pub fn open_code_snippet(code: &str, filename: &str) -> Result<(), String> {
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    );
    let dir = std::env::temp_dir().join("hex-snippets").join(&unique);
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
    };
    #[cfg(not(unix))]
    let created = std::fs::create_dir_all(&dir);
    created.map_err(|error| format!("Could not create snippet directory: {error}"))?;
    let path = dir.join(filename);
    write_snippet_file(&path, code)
        .map_err(|error| format!("Could not write snippet: {error}"))?;
    crate::platform::open_path(&path)
        .map_err(|error| format!("Could not open snippet: {error}"))
}

#[cfg(unix)]
fn write_snippet_file(path: &std::path::Path, code: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(code.as_bytes())
}

#[cfg(not(unix))]
fn write_snippet_file(path: &std::path::Path, code: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(code.as_bytes())
}
/// Chronological item inside an assistant turn's collapsible Working timeline.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkStep {
    Thought(ThinkingDisclosure),
    Tool { call_id: String },
}

/// Formats total turn duration concisely for restored turns without action logs.
pub fn format_work_duration_label(seconds: f64) -> String {
    if seconds < 1.0 {
        "Worked briefly".to_string()
    } else {
        format!("Worked for {}", format_reasoning_elapsed(seconds))
    }
}

fn thought_summary_preview(text: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let max_chars = 110;
    match first.char_indices().nth(max_chars) {
        Some((end, _)) => {
            let mut s = String::with_capacity(end + '…'.len_utf8());
            s.push_str(&first[..end]);
            s.push('…');
            s
        }
        None => first.to_string(),
    }
}

/// Assistant response view hosting prose, reasoning, tool calls, action bar,
/// and the Changes card.
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantMessageView {
    pub id: String,
    pub content: String,
    pub reasoning: Option<ThinkingDisclosure>,
    pub tool_calls: Vec<ToolCallCard>,
    /// Chronological work steps (thoughts interleaved with tool calls).
    pub work_steps: Vec<WorkStep>,
    /// Whether the whole-turn work timeline is expanded. Starts `true` while
    /// working and collapses automatically when the turn finishes.
    pub work_expanded: bool,
    /// Total elapsed work duration for this turn (in seconds), shown concisely
    /// on restored history turns ("Worked for 12s") when individual actions are omitted.
    pub work_duration_secs: Option<f64>,
    pub is_streaming: bool,
    pub model_name: String,
    /// Whether the collapsed Changes button is expanded into diff cards.
    pub changes_expanded: bool,
}

impl AssistantMessageView {
    pub fn new(id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            content: content.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            work_steps: Vec::new(),
            work_expanded: false,
            work_duration_secs: None,
            is_streaming: false,
            // Unknown until the runtime reports it; never invent a model.
            model_name: String::new(),
            changes_expanded: false,
        }
    }

    pub fn with_work_duration(mut self, seconds: f64) -> Self {
        self.work_duration_secs = Some(seconds);
        self
    }

    pub fn with_reasoning(mut self, reasoning: ThinkingDisclosure) -> Self {
        if reasoning.is_expanded {
            self.work_expanded = true;
        }
        self.work_steps.push(WorkStep::Thought(reasoning.clone()));
        self.reasoning = Some(reasoning);
        self
    }

    pub fn with_tool_call(mut self, tool_call: ToolCallCard) -> Self {
        if tool_call.details_expanded || tool_call.input_expanded {
            self.work_expanded = true;
        }
        self.work_steps.push(WorkStep::Tool {
            call_id: tool_call.call_id.clone(),
        });
        self.tool_calls.push(tool_call);
        self
    }

    pub fn with_streaming(mut self, streaming: bool) -> Self {
        self.is_streaming = streaming;
        if streaming {
            self.work_expanded = true;
        }
        self
    }

    pub fn with_work_expanded(mut self, expanded: bool) -> Self {
        self.work_expanded = expanded;
        self
    }

    /// Appends streaming thought tokens to the current active thought step (or
    /// starts a new thought step when a tool call occurred since the last one).
    pub fn append_thought_chunk(&mut self, chunk: &str) {
        if let Some(WorkStep::Thought(disclosure)) = self.work_steps.last_mut() {
            disclosure.is_generating = true;
            disclosure.append_chunk(chunk);
        } else {
            let mut disc = ThinkingDisclosure::new("").with_generating(true);
            disc.append_chunk(chunk);
            self.work_steps.push(WorkStep::Thought(disc));
        }
        let aggregate = self
            .reasoning
            .get_or_insert_with(|| ThinkingDisclosure::new("").with_generating(true));
        aggregate.append_chunk(chunk);
        if self.is_streaming {
            self.work_expanded = true;
        }
    }

    /// Appends a tool call chronologically after settling any active thought step.
    pub fn push_tool_call(&mut self, tool_call: ToolCallCard) {
        if let Some(WorkStep::Thought(disclosure)) = self.work_steps.last_mut() {
            disclosure.is_generating = false;
        }
        self.work_steps.push(WorkStep::Tool {
            call_id: tool_call.call_id.clone(),
        });
        self.tool_calls.push(tool_call);
        if self.is_streaming {
            self.work_expanded = true;
        }
    }

    /// Marks the turn's work finished, settles thoughts, and collapses the
    /// whole work group automatically.
    pub fn finish_work(&mut self, elapsed_seconds: Option<f64>) {
        self.is_streaming = false;
        if let Some(disclosure) = &mut self.reasoning {
            if let Some(secs) = elapsed_seconds {
                disclosure.finish(secs);
            } else {
                disclosure.is_generating = false;
            }
        }
        for step in &mut self.work_steps {
            if let WorkStep::Thought(disclosure) = step {
                disclosure.is_generating = false;
            }
        }
        if let Some(secs) = elapsed_seconds {
            if let Some(WorkStep::Thought(disclosure)) = self
                .work_steps
                .iter_mut()
                .rev()
                .find(|s| matches!(s, WorkStep::Thought(_)))
            {
                disclosure.finish(secs);
            }
        }
        if !self.work_steps.is_empty() {
            self.work_expanded = false;
            // The timeline renders from `work_steps`; the aggregate only feeds
            // the header label, so its duplicate copy of the thought text goes.
            if let Some(aggregate) = &mut self.reasoning {
                aggregate.thought_text = String::new();
            }
        }
        if let Some(secs) = elapsed_seconds {
            self.work_duration_secs = Some(secs);
        }
    }

    pub fn toggle_work_group(&mut self) {
        self.work_expanded = !self.work_expanded;
    }

    pub fn toggle_work_step(&mut self, step_index: usize) -> bool {
        let Some(step) = self.work_steps.get_mut(step_index) else {
            return false;
        };
        match step {
            WorkStep::Thought(disclosure) => {
                disclosure.toggle();
                if let Some(agg) = &mut self.reasoning {
                    agg.is_expanded = disclosure.is_expanded;
                }
                disclosure.is_expanded
            }
            WorkStep::Tool { call_id } => {
                let target_id = call_id.clone();
                if let Some(tool) = self
                    .tool_calls
                    .iter_mut()
                    .find(|tool| tool.call_id == target_id)
                {
                    tool.toggle_details();
                    tool.details_expanded
                } else {
                    false
                }
            }
        }
    }

    /// Effective chronological work steps (handles legacy callers mutating
    /// `reasoning` or `tool_calls` directly). Borrows the stored steps so the
    /// timeline does not deep-copy every thought on each repaint.
    fn effective_work_steps(&self) -> Cow<'_, [WorkStep]> {
        if !self.work_steps.is_empty() {
            return Cow::Borrowed(&self.work_steps);
        }
        let mut steps = Vec::new();
        if let Some(reasoning) = &self.reasoning {
            steps.push(WorkStep::Thought(reasoning.clone()));
        }
        for tool in &self.tool_calls {
            steps.push(WorkStep::Tool {
                call_id: tool.call_id.clone(),
            });
        }
        Cow::Owned(steps)
    }

    fn work_group_summary(&self, steps: &[WorkStep]) -> String {
        let tool_count = self.tool_calls.len();
        let failed_count = self
            .tool_calls
            .iter()
            .filter(|t| t.status == ToolStatus::Failed)
            .count();
        let any_running = self.is_streaming
            || self
                .tool_calls
                .iter()
                .any(|t| t.status == ToolStatus::Running)
            || steps
                .iter()
                .any(|s| matches!(s, WorkStep::Thought(d) if d.is_generating));

        if tool_count > 0 {
            let noun = if tool_count == 1 { "tool" } else { "tools" };
            if any_running {
                if failed_count > 0 {
                    format!("Running {tool_count} {noun}, {failed_count} failed…")
                } else {
                    format!("Running {tool_count} {noun}…")
                }
            } else if failed_count > 0 {
                format!("Ran {tool_count} {noun}, {failed_count} failed")
            } else {
                format!("Ran {tool_count} {noun}")
            }
        } else if let Some(reasoning) = &self.reasoning {
            reasoning.header_label()
        } else if let Some(WorkStep::Thought(d)) = steps.first() {
            d.header_label()
        } else if any_running {
            "Working…".to_string()
        } else {
            "Thought".to_string()
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model_name = model.into();
        self
    }

    /// Renders the static action bar (legacy `AppShell` path): mockup-styled
    /// buttons without click actions, no token count (unknown).
    fn render_action_bar(&self, theme: &HermesTheme) -> Div {
        mockup_action_bar(theme, &self.id, None, &ActionBarHandlers::default())
    }

    /// Renders the assistant message view aligned to the left.
    pub fn render(&self, theme: &HermesTheme) -> Div {
        self.render_with_action_bar(theme, None, None)
    }

    /// Renders the message body with the mockup action bar wired through
    /// `handlers` (or the static bar when `None`), and the Changes card.
    pub fn render_with_action_bar(
        &self,
        theme: &HermesTheme,
        handlers: Option<&ActionBarHandlers>,
        token_count: Option<String>,
    ) -> Div {
        self.render_inner(theme, handlers, token_count, None)
    }

    pub fn render_with_action_bar_motion(
        &self,
        theme: &HermesTheme,
        handlers: Option<&ActionBarHandlers>,
        token_count: Option<String>,
        window: &mut Window,
        cx: &mut App,
        owner: EntityId,
    ) -> Div {
        self.render_inner(theme, handlers, token_count, Some((window, cx, owner)))
    }

    fn render_work_timeline(
        &self,
        theme: &HermesTheme,
        handlers: Option<&ActionBarHandlers>,
        motion: Option<(&mut Window, &mut App, EntityId)>,
        reduced: bool,
    ) -> Option<Div> {
        let steps = self.effective_work_steps();
        if steps.is_empty() {
            return None;
        }

        let summary = self.work_group_summary(&steps);
        let mut motion = motion;
        let (group_reveal, group_values, group_progress) =
            if let Some((window, cx, owner)) = motion.as_mut() {
                let reveal = RevealMotion::for_identity(
                    *owner,
                    "work_reveal",
                    &format!("work_{}", self.id),
                );
                // `set` both initializes new springs cleanly and animates transitions
                // when `work_expanded` auto-collapses on TurnComplete.
                reveal.set(window, cx, self.work_expanded);
                let values = reveal.values(cx);
                (Some(reveal), Some(values), values.spatial.clamp(0.0, 1.0))
            } else {
                (None, None, f32::from(self.work_expanded))
            };

        let chevron = svg()
            .path("icons/chevron-right.svg")
            .w(px(10.5))
            .h(px(10.5))
            .flex_none()
            .text_color(theme.mockup_text_dim)
            .with_transformation(Transformation::rotate(radians(
                group_progress * std::f32::consts::FRAC_PI_2,
            )));

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .child(chevron)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(theme.mockup_text_dim)
                    .child(summary),
            );

        let group_id = self.id.clone();
        let header: AnyElement = match handlers.and_then(|h| h.work_group.as_ref()) {
            Some(on_toggle) => {
                let on_toggle = on_toggle.clone();
                let selector = format!("work_group_{group_id}");
                header
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.mockup_text))
                    .on_click(move |event, window, cx| on_toggle(event, window, cx))
                    .into_any_element()
            }
            None => header.into_any_element(),
        };

        let mut container = div().w_full().min_w_0().flex().flex_col().gap(px(4.0)).child(header);

        let body_visible = group_values.map_or(self.work_expanded, RevealValues::is_visible);
        if body_visible {
            let any_step_expanded = self.reasoning.as_ref().is_some_and(|r| r.is_expanded)
                || self.tool_calls.iter().any(|t| t.details_expanded);
            let mut spine = div()
                .w_full()
                .min_w_0()
                .pl(px(12.0))
                .py(px(2.0))
                .border_l_1()
                .border_color(theme.spine_border())
                .flex()
                .flex_col()
                .gap(px(2.0));

            for (idx, step) in steps.iter().enumerate() {
                spine = spine.child(self.render_work_step_row(
                    idx,
                    step,
                    theme,
                    handlers,
                    motion.as_mut().map(|(w, c, o)| (&mut **w, &mut **c, *o)),
                    reduced,
                ));
            }

            let mut outer = div()
                .w_full()
                .min_w_0()
                .pl(px(8.5))
                .child(if any_step_expanded {
                    spine.into_any_element()
                } else {
                    spine
                        .max_h(px(210.0))
                        .scroll_y(&format!("work_spine_{}", self.id))
                        .into_any_element()
                });
            if let (Some(reveal), Some(values)) = (group_reveal, group_values) {
                outer = reveal.collapsible(outer, values);
            }
            container = container.child(outer);
        }

        Some(container)
    }

    fn render_work_step_row(
        &self,
        idx: usize,
        step: &WorkStep,
        theme: &HermesTheme,
        handlers: Option<&ActionBarHandlers>,
        mut motion: Option<(&mut Window, &mut App, EntityId)>,
        reduced: bool,
    ) -> Div {
        let on_copy = handlers.and_then(|h| h.copy_payload.clone());
        let on_step = handlers.and_then(|h| h.work_step.clone());
        let on_input = handlers.and_then(|h| h.tool_input.clone());
        let on_output = handlers.and_then(|h| h.tool_output.clone());

        let (
            row_selector,
            is_running,
            is_failed,
            verb,
            preview,
            duration_label,
            step_expanded,
            tool_ref,
            thought_ref,
        ) = match step {
            WorkStep::Thought(disc) => {
                let sel = format!("work_step_{}_{}", self.id, idx);
                let verb = if disc.is_generating {
                    "Thinking".to_string()
                } else {
                    "Thought".to_string()
                };
                let preview: Cow<'_, str> = Cow::Owned(thought_summary_preview(&disc.thought_text));
                (
                    sel,
                    disc.is_generating,
                    false,
                    verb,
                    preview,
                    None,
                    disc.is_expanded,
                    None,
                    Some(disc),
                )
            }
            WorkStep::Tool { call_id } => {
                let tool = self.tool_calls.iter().find(|t| &t.call_id == call_id);
                let sel = format!("work_tool_{call_id}");
                if let Some(t) = tool {
                    let running = t.status == ToolStatus::Running;
                    let failed = t.status == ToolStatus::Failed;
                    let verb = tool_action_label(&t.tool_name, running, failed);
                    let preview: Cow<'_, str> = Cow::Owned(t.compact_result_summary());
                    let duration = t.duration_ms.map(format_duration);
                    (
                        sel,
                        running,
                        failed,
                        verb,
                        preview,
                        duration,
                        t.details_expanded,
                        Some(t),
                        None,
                    )
                } else {
                    (
                        sel,
                        false,
                        false,
                        "Tool ran".to_string(),
                        Cow::Borrowed(""),
                        None,
                        false,
                        None,
                        None,
                    )
                }
            }
        };

        let status_badge: AnyElement = if is_running {
            let spinner = div()
                .w(px(12.0))
                .h(px(12.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme.font_mono()[0].clone())
                .text_size(px(11.0))
                .text_color(theme.accent_blue());
            if reduced {
                spinner
                    .child(motion::spinner_frame(motion::SPIN_PERIOD).to_string())
                    .into_any_element()
            } else {
                let anim_id = SharedString::from(format!("work_spin_{}_{}", self.id, idx));
                spinner
                    .with_animation(
                        anim_id,
                        Animation::new(motion::SPIN_PERIOD).repeat(),
                        |el, phase| {
                            let elapsed = motion::SPIN_PERIOD.mul_f32(phase);
                            el.child(motion::spinner_frame(elapsed).to_string())
                        },
                    )
                    .into_any_element()
            }
        } else if is_failed {
            div()
                .w(px(12.0))
                .h(px(12.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(crate::ui::icon_svg("x", 12.0).text_color(theme.rose_fg()))
                .into_any_element()
        } else {
            div()
                .w(px(12.0))
                .h(px(12.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(crate::ui::icon_svg("check", 12.0).text_color(theme.sage_fg()))
                .into_any_element()
        };

        let mut row_line = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .px(px(4.0))
            .py(px(1.5))
            .rounded(px(5.0))
            .child(status_badge)
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_failed {
                        theme.rose_fg()
                    } else {
                        theme.mockup_text
                    })
                    .child(verb),
            );
        if !preview.is_empty() {
            row_line = row_line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(theme.mockup_text_dim)
                    .child(format!("· {preview}")),
            );
        } else {
            row_line = row_line.child(div().flex_1());
        }
        if let Some(dur) = duration_label {
            row_line = row_line.child(
                div()
                    .flex_none()
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(px(crate::ui::tool_card::TOOL_META_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child(dur),
            );
        }

        let sel_clone = row_selector.clone();
        let row_header: AnyElement = if let Some(on_step) = on_step {
            row_line
                .id(SharedString::from(row_selector.clone()))
                .debug_selector(move || sel_clone.clone())
                .cursor_pointer()
                .hover(|s| s.bg(theme.mockup_hover))
                .on_click(move |event, window, cx| on_step(idx, event, window, cx))
                .into_any_element()
        } else {
            row_line
                .id(SharedString::from(row_selector.clone()))
                .debug_selector(move || sel_clone.clone())
                .into_any_element()
        };

        let mut row_col = div().w_full().min_w_0().flex().flex_col().child(row_header);

        let (step_reveal, step_values) = if let Some((window, cx, owner)) = motion.as_mut() {
            let reveal = RevealMotion::for_identity(
                *owner,
                "work_step_reveal",
                &format!("{}:{idx}", self.id),
            );
            reveal.set(window, cx, step_expanded);
            (Some(reveal), Some(reveal.values(cx)))
        } else {
            (None, None)
        };

        if step_values.map_or(step_expanded, RevealValues::is_visible) {
            let mut drawer = div().w_full().min_w_0().pl(px(17.0)).pt(px(2.0)).pb(px(4.0));
            if let Some(disc) = thought_ref {
                let thought_box = div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .rounded(px(6.0))
                    .bg(theme.mockup_surface)
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .max_h(px(PAYLOAD_MAX_HEIGHT))
                            .scroll_y(&format!("work_thought_{}_{}_scroll", self.id, idx))
                            .pl(px(10.0))
                            .pr(px(30.0))
                            .py(px(7.0))
                            .child(render_markdown(
                                &disc.thought_text,
                                theme,
                                &format!("work_thought_{}_{}", self.id, idx),
                                on_copy.as_ref(),
                            )),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(6.0))
                            .child(copy_button(
                                &format!("reasoning_{}", self.id),
                                &disc.thought_text,
                                on_copy.as_ref(),
                                theme,
                            )),
                    );
                drawer = drawer.child(thought_box);
            } else if let Some(tool) = tool_ref {
                let details = if let Some((window, cx, owner)) = motion.as_mut() {
                    tool.render_details_drawer_motion(
                        theme, on_input, on_output, on_copy, window, cx, *owner,
                    )
                } else {
                    tool.render_details_drawer(theme, on_input, on_output, on_copy)
                };
                drawer = drawer.child(details);
            }

            if let (Some(reveal), Some(values)) = (step_reveal, step_values) {
                drawer = reveal.collapsible(drawer, values);
            }
            row_col = row_col.child(drawer);
        }

        row_col
    }

    fn render_inner(
        &self,
        theme: &HermesTheme,
        handlers: Option<&ActionBarHandlers>,
        token_count: Option<String>,
        mut motion: Option<(&mut Window, &mut App, EntityId)>,
    ) -> Div {
        let reduced = match motion.as_ref() {
            Some((_, cx, _)) => motion::MotionSystem::is_reduced(cx),
            None => true,
        };
        let turn_group = SharedString::from(format!("assistant_turn_{}", self.id));
        let mut card = div()
            .group(turn_group.clone())
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(FEED_GAP));

        if let Some(timeline) = self.render_work_timeline(
            theme,
            handlers,
            motion.as_mut().map(|(w, c, o)| (&mut **w, &mut **c, *o)),
            reduced,
        ) {
            card = card.child(timeline);
        } else if let Some(secs) = self.work_duration_secs {
            let label = format_work_duration_label(secs);
            card = card.child(
                div()
                    .debug_selector({
                        let id = self.id.clone();
                        move || format!("work_duration_{id}")
                    })
                    .w_full()
                    .text_size(px(12.5))
                    .text_color(theme.mockup_text_dim)
                    .child(label),
            );
        }

        if !self.content.trim().is_empty() {
            card = card.child(
                div().w_full().pt(px(2.0)).pb(px(4.0)).child(
                    render_markdown_with_code_menu(
                        &self.content,
                        theme,
                        &self.id,
                        handlers.and_then(|h| h.copy_payload.as_ref()),
                        handlers.and_then(|h| h.code_context_menu.as_ref()),
                        handlers.and_then(|h| h.on_error.as_ref()),
                    ),
                ),
            );
        }

        // 4. Streaming braille spinner at the tail (mockup `.sp`).
        if self.is_streaming {
            card = card.child(self.render_streaming_spinner(theme, reduced));
        }

        // 5. Quiet action bar (fades into full contrast on turn hover) + Changes button.
        if !self.is_streaming {
            let bar = match handlers {
                Some(h) => mockup_action_bar(theme, &self.id, token_count, h),
                None => self.render_action_bar(theme),
            };
            card = card.child(
                bar.opacity(0.45)
                    .group_hover(turn_group, |s| s.opacity(1.0)),
            );
            let changes_click = handlers.and_then(|h| h.changes.as_ref());
            let copy_payload = handlers.and_then(|h| h.copy_payload.clone());
            if let Some((window, cx, owner)) = motion.as_mut() {
                if let Some(changes) = self.render_changes_button_motion(
                    theme,
                    changes_click,
                    copy_payload,
                    window,
                    cx,
                    *owner,
                ) {
                    card = card.child(changes);
                }
            } else if let Some(changes) =
                self.render_changes_button(theme, changes_click, copy_payload)
            {
                card = card.child(changes);
            }
        }

        card
    }

    /// The mockup `.sp` braille spinner (900ms steps(1)); reduced motion keeps
    /// the first frame static.
    fn render_streaming_spinner(&self, theme: &HermesTheme, reduced: bool) -> AnyElement {
        let spinner = div()
            .font_family(theme.font_mono()[0].clone())
            .text_size(px(MockupTypeScale::SPINNER_SIZE))
            .text_color(theme.accent_blue());
        if reduced {
            spinner
                .child(motion::spinner_frame(std::time::Duration::ZERO).to_string())
                .into_any_element()
        } else {
            spinner
                .with_animation(
                    ElementId::Name(SharedString::from(format!("feed_sp_{}", self.id))),
                    Animation::new(motion::SPIN_PERIOD).repeat(),
                    |el, phase| {
                        let elapsed = std::time::Duration::from_secs_f32(
                            phase * motion::SPIN_PERIOD.as_secs_f32(),
                        );
                        el.child(motion::spinner_frame(elapsed).to_string())
                    },
                )
                .into_any_element()
        }
    }

    /// Collapsed "Changes" button per the mockup (border `#222`, radius 14,
    /// padding 12px 16px, gap 10): files icon 16, label `#e6e6e6`, summary
    /// "N files, +A −D" flex-1 `#9a9a9a`, chevron-down 14. Expanded, the
    /// turn's diff cards render below the button. Returns `None` when the
    /// turn touched no files.
    fn render_changes_button(
        &self,
        theme: &HermesTheme,
        on_toggle: Option<&ClickHandler>,
        on_copy: Option<TextCopyHandler>,
    ) -> Option<AnyElement> {
        self.render_changes_button_inner(theme, on_toggle, on_copy, None)
    }

    fn render_changes_button_motion(
        &self,
        theme: &HermesTheme,
        on_toggle: Option<&ClickHandler>,
        on_copy: Option<TextCopyHandler>,
        window: &mut Window,
        cx: &mut App,
        owner: EntityId,
    ) -> Option<AnyElement> {
        let reveal =
            RevealMotion::for_identity(owner, "changes_reveal", &format!("changes_{}", self.id));
        reveal.ensure(window, cx, f32::from(self.changes_expanded));
        self.render_changes_button_inner(theme, on_toggle, on_copy, Some((reveal, cx)))
    }

    fn render_changes_button_inner(
        &self,
        theme: &HermesTheme,
        on_toggle: Option<&ClickHandler>,
        on_copy: Option<TextCopyHandler>,
        reveal: Option<(RevealMotion, &App)>,
    ) -> Option<AnyElement> {
        let mut files: Vec<(String, usize, usize)> = Vec::new();
        for tool in &self.tool_calls {
            let Some(view) = tool.diff_view() else {
                continue;
            };
            let label = file_label_from_tool(tool);
            let entry = (label, view.total_additions(), view.total_deletions());
            if !files.iter().any(|f| f.0 == entry.0) {
                files.push(entry);
            }
        }
        if files.is_empty() {
            return None;
        }
        let file_count = files.len();
        let adds: usize = files.iter().map(|f| f.1).sum();
        let dels: usize = files.iter().map(|f| f.2).sum();
        let values = reveal.map(|(reveal, cx)| reveal.values(cx));
        let caret: AnyElement = if let Some(values) = values {
            svg()
                .path("icons/chevron-right.svg")
                .w(px(CHANGES_CHEV_SIZE))
                .h(px(CHANGES_CHEV_SIZE))
                .flex_none()
                .text_color(theme.mockup_text_dim)
                .with_transformation(Transformation::rotate(radians(
                    values.spatial.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2,
                )))
                .into_any_element()
        } else {
            action_icon(
                "chevron-down",
                CHANGES_CHEV_SIZE,
                "changes_hdr",
                theme.mockup_text_dim,
                theme.mockup_text,
            )
            .into_any_element()
        };

        let button = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(CHANGES_GAP))
            .px(px(CHANGES_PADDING_X))
            .py(px(CHANGES_PADDING_Y))
            .rounded(px(CHANGES_RADIUS))
            .border_1()
            .border_color(theme.mockup_border)
            .text_size(px(MockupTypeScale::CHANGES_SIZE))
            .text_color(theme.mockup_text_muted)
            .group("changes_hdr")
            .child(action_icon(
                "files",
                CHANGES_ICON_SIZE,
                "changes_hdr",
                theme.mockup_text_dim,
                theme.mockup_text,
            ))
            .child(div().text_color(theme.mockup_text).child("Changes"))
            .child(
                div()
                    .flex_1()
                    .child(changes_summary(file_count, adds, dels)),
            )
            .child(caret);
        let button: AnyElement = match on_toggle {
            Some(handler) => {
                let handler = handler.clone();
                button
                    .id(SharedString::from(format!("changes_{}", self.id)))
                    .cursor_pointer()
                    .on_click(move |event, window, cx| handler(event, window, cx))
                    .into_any_element()
            }
            None => button.into_any_element(),
        };

        let mut column = div().w_full().flex().flex_col().gap(px(8.0)).child(button);
        if values.map_or(self.changes_expanded, RevealValues::is_visible) {
            let mut body = div().w_full().flex().flex_col().gap(px(8.0));
            for (index, tool) in self.tool_calls.iter().enumerate() {
                if let Some(view) = tool.diff_view() {
                    body = body.child(view.render_with_copy(
                        theme,
                        on_copy.as_ref(),
                        &format!("changes_{}_{}", self.id, index),
                    ));
                }
            }
            if let (Some((reveal, _)), Some(values)) = (reveal, values) {
                body = reveal.collapsible(body, values);
            }
            column = column.child(body);
        }
        Some(column.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::markdown::parse_markdown;
    use crate::ui::diff_view::DiffView;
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
        assert!(lines[2].iter().any(|t| t.text == "bold " && t.bold && !t.italic));
        assert!(lines[2].iter().any(|t| t.text == "italic" && t.bold && t.italic));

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
        assert_eq!(runs[2].font.family, theme.font_mono()[0]);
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
                .p(px(24.0))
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
        let mut content = String::from("| Feature | HEX | Hermes | OpenClaw |\n| --- | --- | --- | --- |\n");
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
            ToolCallCard::new("tc_1", "run_command", r#"{"cmd":"git status"}"#)
                .with_output("clean"),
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

        let restored = AssistantMessageView::new("msg_old", "Short summary.")
            .with_work_duration(42.0);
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
}
