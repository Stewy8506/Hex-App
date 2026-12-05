//! Selectable text element and native clipboard helpers for GPUI.

use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use gpui::*;

/// Long retention window so scrolled-away messages in an active conversation
/// remain selectable when dragging across tall feeds.
const STALE_BLOCK_CUTOFF: Duration = Duration::from_secs(86_400);
/// Hard cap keeping the registry bounded even while a long feed streams.
const MAX_PAINTED_BLOCKS: usize = 16_384;

#[derive(Clone)]
struct PaintedTextBlock {
    id: String,
    text: String,
    bounds: Bounds<Pixels>,
    layout: TextLayout,
    is_code: bool,
    painted_at: Instant,
}

impl std::fmt::Debug for PaintedTextBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaintedTextBlock")
            .field("id", &self.id)
            .field("bounds", &self.bounds)
            .finish()
    }
}

/// App-wide text selection state for read-only prose, markdown, and code blocks,
/// supporting both single-block and cross-paragraph drag selection.
#[derive(Default, Clone, Debug)]
pub struct TextSelectionGlobal {
    pub active_id: Option<String>,
    pub text: String,
    pub anchor: usize,
    pub cursor_id: Option<String>,
    pub cursor_text: String,
    pub cursor: usize,
    pub dragging: bool,
    pub last_drag_pos: Option<Point<Pixels>>,
    blocks: Vec<PaintedTextBlock>,
}

impl Global for TextSelectionGlobal {}

impl TextSelectionGlobal {
    fn register_painted_block(
        &mut self,
        id: String,
        text: String,
        bounds: Bounds<Pixels>,
        layout: TextLayout,
        is_code: bool,
    ) {
        if let Some(existing) = self.blocks.iter_mut().find(|b| b.id == id) {
            existing.text = text;
            existing.bounds = bounds;
            existing.layout = layout;
            existing.is_code = is_code;
            existing.painted_at = Instant::now();
        } else {
            self.blocks.push(PaintedTextBlock {
                id,
                text,
                bounds,
                layout,
                is_code,
                painted_at: Instant::now(),
            });
            if self.blocks.len() > MAX_PAINTED_BLOCKS {
                self.prune_stale_blocks(STALE_BLOCK_CUTOFF);
            }
        }
        // Keep blocks in top-to-bottom, left-to-right reading order.
        self.blocks.sort_by(|a, b| {
            a.bounds
                .origin
                .y
                .partial_cmp(&b.bounds.origin.y)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    a.bounds
                        .origin
                        .x
                        .partial_cmp(&b.bounds.origin.x)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
    }

    /// Removes registrations that have not repainted recently. Any block inside
    /// an active cross-block selection range always survives so long copies do
    /// not lose intermediate scrolled-away paragraphs.
    pub fn prune_stale_blocks(&mut self, max_age: Duration) {
        let cutoff = Instant::now()
            .checked_sub(max_age)
            .unwrap_or(Instant::now());
        let active_span = self
            .ordered_endpoints()
            .map(|((start_ix, _), (end_ix, _))| start_ix..=end_ix);
        let mut idx = 0usize;
        self.blocks.retain(|block| {
            let cur = idx;
            idx += 1;
            let in_active_span = active_span
                .as_ref()
                .is_some_and(|range| range.contains(&cur));
            block.painted_at >= cutoff
                || in_active_span
                || self.active_id.as_deref() == Some(block.id.as_str())
                || self.cursor_id.as_deref() == Some(block.id.as_str())
        });
    }

    fn block_index(&self, id: &str) -> Option<usize> {
        self.blocks.iter().position(|b| b.id == id)
    }

    fn ordered_endpoints(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor_id = self.active_id.as_deref()?;
        let cursor_id = self.cursor_id.as_deref().unwrap_or(anchor_id);

        if anchor_id == cursor_id {
            let ix = self.block_index(anchor_id).unwrap_or(0);
            let a = self.anchor.min(self.text.len());
            let c = self.cursor.min(self.text.len());
            let (s, e) = if a <= c { (a, c) } else { (c, a) };
            return Some(((ix, s), (ix, e)));
        }

        let a_ix = self.block_index(anchor_id)?;
        let c_ix = self.block_index(cursor_id)?;
        let a_byte = self.anchor.min(self.blocks[a_ix].text.len());
        let c_byte = self.cursor.min(self.blocks[c_ix].text.len());
        if a_ix < c_ix {
            Some(((a_ix, a_byte), (c_ix, c_byte)))
        } else {
            Some(((c_ix, c_byte), (a_ix, a_byte)))
        }
    }

    pub fn selected_range(&self, id: &str) -> Option<Range<usize>> {
        let anchor_id = self.active_id.as_deref()?;
        let cursor_id = self.cursor_id.as_deref().unwrap_or(anchor_id);

        // Fast path for single-block selection (also works in headless unit tests).
        if anchor_id == cursor_id {
            if id != anchor_id {
                return None;
            }
            let start = self.anchor.min(self.cursor).min(self.text.len());
            let end = self.anchor.max(self.cursor).min(self.text.len());
            return (start < end).then_some(start..end);
        }

        let ((start_ix, start_byte), (end_ix, end_byte)) = self.ordered_endpoints()?;
        let my_ix = self.block_index(id)?;
        if my_ix < start_ix || my_ix > end_ix {
            return None;
        }
        let len = self.blocks[my_ix].text.len();
        let range = if my_ix == start_ix && my_ix == end_ix {
            start_byte..end_byte
        } else if my_ix == start_ix {
            start_byte..len
        } else if my_ix == end_ix {
            0..end_byte
        } else {
            0..len
        };
        (range.start < range.end).then_some(range)
    }

    pub fn selected_text(&self) -> Option<String> {
        let anchor_id = self.active_id.as_deref()?;
        let cursor_id = self.cursor_id.as_deref().unwrap_or(anchor_id);
        if anchor_id == cursor_id {
            let range = self.selected_range(anchor_id)?;
            return self.text.get(range).map(str::to_string);
        }

        let ((start_ix, start_byte), (end_ix, end_byte)) = self.ordered_endpoints()?;
        let mut out = String::new();
        let mut prev_is_code = false;
        let mut has_prev = false;
        for ix in start_ix..=end_ix {
            let block = &self.blocks[ix];
            let s = if ix == start_ix { start_byte } else { 0 };
            let e = if ix == end_ix {
                end_byte
            } else {
                block.text.len()
            };
            if s < e {
                if let Some(slice) = block.text.get(s..e) {
                    if has_prev {
                        let sep = if prev_is_code || block.is_code {
                            "\n"
                        } else {
                            "\n\n"
                        };
                        out.push_str(sep);
                    }
                    out.push_str(slice);
                    prev_is_code = block.is_code;
                    has_prev = true;
                }
            }
        }
        has_prev.then_some(out)
    }

    /// Extends the active selection by one character forward (`forward == true`)
    /// or backward (`forward == false`), crossing block boundaries in reading order.
    pub fn extend_horizontal(&mut self, forward: bool) -> bool {
        let Some(anchor_id) = self.active_id.clone() else {
            return false;
        };
        let cur_id = self.cursor_id.clone().unwrap_or_else(|| anchor_id.clone());
        let cur_text = if self.cursor_id.is_some() {
            self.cursor_text.clone()
        } else {
            self.text.clone()
        };
        let cursor = clamp_char_boundary(&cur_text, self.cursor);
        if forward {
            if cursor < cur_text.len() {
                let next = cur_text[cursor..]
                    .char_indices()
                    .nth(1)
                    .map_or(cur_text.len(), |(idx, _)| cursor + idx);
                self.cursor = next;
                self.cursor_id = Some(cur_id);
                self.cursor_text = cur_text;
                return true;
            }
            if let Some(ix) = self.block_index(&cur_id) {
                if let Some(next_block) = self.blocks.get(ix + 1) {
                    self.cursor_id = Some(next_block.id.clone());
                    self.cursor_text = next_block.text.clone();
                    self.cursor = 0;
                    return true;
                }
            }
            false
        } else {
            if cursor > 0 {
                let prev = cur_text[..cursor]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(idx, _)| idx);
                self.cursor = prev;
                self.cursor_id = Some(cur_id);
                self.cursor_text = cur_text;
                return true;
            }
            if let Some(ix) = self.block_index(&cur_id) {
                if ix > 0 {
                    let prev_block = &self.blocks[ix - 1];
                    self.cursor_id = Some(prev_block.id.clone());
                    self.cursor_text = prev_block.text.clone();
                    self.cursor = prev_block.text.len();
                    return true;
                }
            }
            false
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Returns a vertical scroll delta (pixels) when dragging near a viewport edge.
    /// Positive scrolls down, negative scrolls up.
    pub fn edge_scroll_delta(
        &self,
        viewport: Bounds<Pixels>,
        margin: Pixels,
        max_step: f32,
    ) -> Option<f32> {
        if !self.dragging {
            return None;
        }
        let pos = self.last_drag_pos?;
        let top = f32::from(viewport.origin.y);
        let bottom = f32::from(viewport.origin.y + viewport.size.height);
        let y = f32::from(pos.y);
        let m = f32::from(margin).max(1.0);
        if y < top + m {
            let t = ((top + m - y) / m).clamp(0.0, 1.0);
            return Some(-(max_step * t));
        }
        if y > bottom - m {
            let t = ((y - (bottom - m)) / m).clamp(0.0, 1.0);
            return Some(max_step * t);
        }
        None
    }

    pub fn drag_at(&mut self, pos: Point<Pixels>) {
        self.last_drag_pos = Some(pos);
        self.update_drag_at_position(pos);
    }

    pub fn begin_drag(&mut self, id: String, text: String, byte_index: usize) {
        let clamped = clamp_char_boundary(&text, byte_index);
        self.active_id = Some(id.clone());
        self.text = text.clone();
        self.anchor = clamped;
        self.cursor_id = Some(id);
        self.cursor_text = text;
        self.cursor = clamped;
        self.dragging = true;
    }

    pub fn set_range(&mut self, id: String, text: String, range: Range<usize>) {
        let start = clamp_char_boundary(&text, range.start);
        let end = clamp_char_boundary(&text, range.end);
        self.active_id = Some(id.clone());
        self.text = text.clone();
        self.anchor = start;
        self.cursor_id = Some(id);
        self.cursor_text = text;
        self.cursor = end;
        self.dragging = false;
    }

    pub fn update_drag(&mut self, id: &str, byte_index: usize) {
        if self.active_id.as_deref() == Some(id) && self.dragging {
            self.cursor_id = Some(id.to_string());
            self.cursor_text = self.text.clone();
            self.cursor = clamp_char_boundary(&self.text, byte_index);
        }
    }

    fn update_drag_at_position(&mut self, pos: Point<Pixels>) {
        if !self.dragging || self.blocks.is_empty() {
            return;
        }
        // 1. Exact block hit if pointer is inside any painted block.
        if let Some(block) = self.blocks.iter().find(|b| b.bounds.contains(&pos)) {
            let idx = match block.layout.index_for_position(pos) {
                Ok(i) | Err(i) => i,
            };
            self.cursor_id = Some(block.id.clone());
            self.cursor_text = block.text.clone();
            self.cursor = clamp_char_boundary(&block.text, idx);
            return;
        }
        // 2. Pointer is in vertical gap or above/below blocks: pick nearest reading-order position.
        if pos.y < self.blocks[0].bounds.top() {
            let first = &self.blocks[0];
            self.cursor_id = Some(first.id.clone());
            self.cursor_text = first.text.clone();
            self.cursor = 0;
            return;
        }
        if let Some(last) = self.blocks.last() {
            if pos.y > last.bounds.bottom() {
                self.cursor_id = Some(last.id.clone());
                self.cursor_text = last.text.clone();
                self.cursor = last.text.len();
                return;
            }
        }
        // Pointer is in a gap between blocks or horizontally outside a line:
        // find the block whose vertical span contains pos.y, or the last block above pos.y.
        if let Some(row) = self
            .blocks
            .iter()
            .find(|b| pos.y >= b.bounds.top() && pos.y <= b.bounds.bottom())
        {
            let idx = if pos.x < row.bounds.left() {
                0
            } else {
                row.text.len()
            };
            self.cursor_id = Some(row.id.clone());
            self.cursor_text = row.text.clone();
            self.cursor = idx;
            return;
        }
        if let Some(above) = self.blocks.iter().rfind(|b| b.bounds.bottom() < pos.y) {
            self.cursor_id = Some(above.id.clone());
            self.cursor_text = above.text.clone();
            self.cursor = above.text.len();
        }
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
        self.last_drag_pos = None;
    }

    pub fn clear(&mut self) {
        self.active_id = None;
        self.text.clear();
        self.anchor = 0;
        self.cursor_id = None;
        self.cursor_text.clear();
        self.cursor = 0;
        self.dragging = false;
    }
}

fn clamp_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

pub fn word_bounds_at(text: &str, index: usize) -> Range<usize> {
    let idx = clamp_char_boundary(text, index);
    if text.is_empty() {
        return 0..0;
    }
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut start = idx;
    for (pos, ch) in text[..idx].char_indices().rev() {
        if !is_word(ch) {
            break;
        }
        start = pos;
    }
    let mut end = idx;
    for (offset, ch) in text[idx..].char_indices() {
        if !is_word(ch) {
            break;
        }
        end = idx + offset + ch.len_utf8();
    }
    if start == end && idx < text.len() {
        if let Some(ch) = text[idx..].chars().next() {
            return idx..(idx + ch.len_utf8());
        }
    }
    start..end
}

/// Merges a byte selection range `[start, end)` into `base_runs` by splitting
/// overlapping runs and setting `background_color = Some(selection_bg)`.
pub fn merge_selection_runs(
    text: &str,
    base_runs: Option<Vec<TextRun>>,
    default_style: &TextStyle,
    selection: Option<Range<usize>>,
    selection_bg: Hsla,
) -> Option<Vec<TextRun>> {
    if text.is_empty() {
        return base_runs;
    }
    let Some(range) = selection.filter(|r| r.start < r.end && r.end <= text.len()) else {
        return base_runs;
    };
    let runs = base_runs.unwrap_or_else(|| vec![default_style.to_run(text.len())]);
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut offset = 0usize;
    for run in runs {
        let run_start = offset;
        let run_end = offset + run.len;
        offset = run_end;
        if run.len == 0 {
            continue;
        }
        if run_end <= range.start || run_start >= range.end {
            out.push(run);
            continue;
        }
        if run_start < range.start {
            let mut before = run.clone();
            before.len = range.start - run_start;
            out.push(before);
        }
        let sel_start = run_start.max(range.start);
        let sel_end = run_end.min(range.end);
        if sel_start < sel_end {
            let mut mid = run.clone();
            mid.len = sel_end - sel_start;
            mid.background_color = Some(selection_bg);
            out.push(mid);
        }
        if run_end > range.end {
            let mut after = run;
            after.len = run_end - range.end;
            out.push(after);
        }
    }
    Some(out)
}

/// Read-only text element supporting native mouse drag selection (both within
/// and across multiple paragraphs/blocks), double-click word selection,
/// triple-click block selection, and `Cmd+C` clipboard copy.
pub struct SelectableText {
    id: String,
    text: SharedString,
    runs: Option<Vec<TextRun>>,
    selection_bg: Hsla,
    is_code: bool,
    inner: Option<StyledText>,
}

impl SelectableText {
    pub fn new(
        id: impl Into<String>,
        text: impl Into<SharedString>,
        runs: Option<Vec<TextRun>>,
        selection_bg: Hsla,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            runs,
            selection_bg,
            is_code: false,
            inner: None,
        }
    }

    pub fn code_block(mut self, is_code: bool) -> Self {
        self.is_code = is_code;
        self
    }
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let selection = cx
            .try_global::<TextSelectionGlobal>()
            .and_then(|g| g.selected_range(&self.id));
        let default_style = window.text_style();
        let runs = merge_selection_runs(
            &self.text,
            self.runs.take(),
            &default_style,
            selection,
            self.selection_bg,
        );
        let mut styled = StyledText::new(self.text.clone());
        if let Some(runs) = runs {
            styled = styled.with_runs(runs);
        }
        let (layout_id, ()) = styled.request_layout(id, inspector_id, window, cx);
        self.inner = Some(styled);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(styled) = self.inner.as_mut() {
            styled.prepaint(id, inspector_id, bounds, state, window, cx);
        }
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id_opt: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(styled) = self.inner.as_mut() else {
            return;
        };
        let layout = styled.layout().clone();
        if !cx.has_global::<TextSelectionGlobal>() {
            cx.set_global(TextSelectionGlobal::default());
        }
        cx.global_mut::<TextSelectionGlobal>()
            .register_painted_block(
                self.id.clone(),
                self.text.to_string(),
                bounds,
                layout.clone(),
                self.is_code,
            );

        styled.paint(id_opt, inspector_id, bounds, state, &mut (), window, cx);
        window.set_cursor_style(CursorStyle::IBeam, hitbox);

        let id = self.id.clone();
        let text = self.text.clone();
        let down_layout = layout;
        let down_hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if down_hitbox.is_hovered(window) {
                let idx = match down_layout.index_for_position(event.position) {
                    Ok(i) | Err(i) => i,
                };
                if !cx.has_global::<TextSelectionGlobal>() {
                    cx.set_global(TextSelectionGlobal::default());
                }
                let global = cx.global_mut::<TextSelectionGlobal>();
                if event.click_count >= 3 {
                    global.set_range(id.clone(), text.to_string(), 0..text.len());
                } else if event.click_count == 2 {
                    let word = word_bounds_at(&text, idx);
                    global.set_range(id.clone(), text.to_string(), word);
                } else {
                    global.begin_drag(id.clone(), text.to_string(), idx);
                }
                cx.refresh_windows();
            } else if cx.has_global::<TextSelectionGlobal>() {
                let global = cx.global_mut::<TextSelectionGlobal>();
                if global.active_id.as_deref() == Some(&id) && !global.dragging {
                    global.clear();
                    cx.refresh_windows();
                }
            }
        });

        let move_id = self.id.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let Some(global) = cx.try_global::<TextSelectionGlobal>() else {
                return;
            };
            if !global.dragging || global.active_id.as_deref() != Some(&move_id) {
                return;
            }
            cx.global_mut::<TextSelectionGlobal>()
                .update_drag_at_position(event.position);
            cx.refresh_windows();
        });

        let up_id = self.id.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if cx.has_global::<TextSelectionGlobal>() {
                let global = cx.global_mut::<TextSelectionGlobal>();
                if global.dragging && global.active_id.as_deref() == Some(&up_id) {
                    global.end_drag();
                }
            }
        });
    }
}

impl IntoElement for SelectableText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// Copies raw image bytes of `format` to the system clipboard.
pub fn copy_image_bytes_to_clipboard(bytes: Vec<u8>, format: ImageFormat, cx: &mut App) {
    let image = Image::from_bytes(format, bytes);
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
}

/// Copies an image file on disk to the system clipboard. Returns `true` if copied.
pub fn copy_image_file_to_clipboard(path: &Path, cx: &mut App) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let format = match ext.as_deref() {
        Some("png") => ImageFormat::Png,
        Some("jpg" | "jpeg") => ImageFormat::Jpeg,
        Some("webp") => ImageFormat::Webp,
        Some("gif") => ImageFormat::Gif,
        Some("svg") => ImageFormat::Svg,
        Some("bmp") => ImageFormat::Bmp,
        Some("tif" | "tiff") => ImageFormat::Tiff,
        _ => return false,
    };
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    copy_image_bytes_to_clipboard(bytes, format, cx);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn selection_global_clamps_and_extracts_utf8_substrings() {
        let mut sel = TextSelectionGlobal::default();
        sel.begin_drag("b1".into(), "Hello 🚀 world".into(), 0);
        sel.update_drag("b1", 5);
        sel.end_drag();
        assert_eq!(sel.selected_text().as_deref(), Some("Hello"));
        sel.clear();
        assert_eq!(sel.selected_text(), None);
    }

    #[test]
    fn multi_block_selection_spans_across_paragraphs() {
        let mut sel = TextSelectionGlobal::default();
        sel.register_painted_block(
            "p1".into(),
            "First paragraph".into(),
            Bounds::new(point(px(0.0), px(10.0)), size(px(300.0), px(20.0))),
            TextLayout::default(),
            false,
        );
        sel.register_painted_block(
            "p2".into(),
            "Middle heading".into(),
            Bounds::new(point(px(0.0), px(40.0)), size(px(300.0), px(20.0))),
            TextLayout::default(),
            false,
        );
        sel.register_painted_block(
            "p3".into(),
            "Last paragraph".into(),
            Bounds::new(point(px(0.0), px(70.0)), size(px(300.0), px(20.0))),
            TextLayout::default(),
            false,
        );

        sel.begin_drag("p1".into(), "First paragraph".into(), 6);
        sel.cursor_id = Some("p3".into());
        sel.cursor_text = "Last paragraph".into();
        sel.cursor = 4;

        assert_eq!(sel.selected_range("p1"), Some(6..15));
        assert_eq!(sel.selected_range("p2"), Some(0..14));
        assert_eq!(sel.selected_range("p3"), Some(0..4));
        assert_eq!(
            sel.selected_text().as_deref(),
            Some("paragraph\n\nMiddle heading\n\nLast")
        );
    }

    #[test]
    fn code_blocks_join_with_single_newline_and_extend_horizontal_works() {
        let mut sel = TextSelectionGlobal::default();
        sel.register_painted_block(
            "c1".into(),
            "let a = 1;".into(),
            Bounds::new(point(px(0.0), px(10.0)), size(px(300.0), px(20.0))),
            TextLayout::default(),
            true,
        );
        sel.register_painted_block(
            "c2".into(),
            "let b = 2;".into(),
            Bounds::new(point(px(0.0), px(35.0)), size(px(300.0), px(20.0))),
            TextLayout::default(),
            true,
        );
        sel.begin_drag("c1".into(), "let a = 1;".into(), 0);
        sel.cursor = 10;
        assert!(sel.extend_horizontal(true));
        assert_eq!(sel.cursor_id.as_deref(), Some("c2"));
        assert!(sel.extend_horizontal(true));
        assert!(sel.extend_horizontal(true));
        assert!(sel.extend_horizontal(true));
        assert_eq!(sel.selected_text().as_deref(), Some("let a = 1;\nlet"));
    }

    #[test]
    fn word_bounds_selects_whole_word() {
        let text = "hello_world foo bar";
        assert_eq!(word_bounds_at(text, 3), 0..11);
        assert_eq!(word_bounds_at(text, 13), 12..15);
    }

    #[test]
    fn merge_selection_splits_runs_cleanly() {
        let style = TextStyle::default();
        let text = "abcdef";
        let bg: Hsla = rgba(0x7aa7ff40).into();
        let runs = merge_selection_runs(text, None, &style, Some(2..4), bg).unwrap();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].len, 2);
        assert!(runs[0].background_color.is_none());
        assert_eq!(runs[1].len, 2);
        assert_eq!(runs[1].background_color, Some(bg));
        assert_eq!(runs[2].len, 2);
        assert!(runs[2].background_color.is_none());
    }
}
