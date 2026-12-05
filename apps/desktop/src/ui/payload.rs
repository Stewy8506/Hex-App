//! Bounded scrollable payload containers and copy button helpers.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use gpui::*;

use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::icon_svg;

/// Adds named horizontal, vertical, or bidirectional scrolling behavior to a GPUI `Div`.
pub trait ScrollablePayload {
    /// Enables horizontal scroll overflow on `self` using element identity `id`.
    fn scroll_x(self, id: &str) -> Self;
    /// Enables vertical scroll overflow on `self` using element identity `id`.
    fn scroll_y(self, id: &str) -> Stateful<Div>;
    /// Enables both horizontal and vertical scroll overflow on `self`.
    fn scroll_both(self, id: &str) -> Stateful<Div>;
}

impl ScrollablePayload for Div {
    fn scroll_x(mut self, id: &str) -> Self {
        self.interactivity().element_id = Some(ElementId::Name(SharedString::from(id.to_owned())));
        self.interactivity().base_style.overflow.x = Some(Overflow::Scroll);
        self
    }

    fn scroll_y(mut self, id: &str) -> Stateful<Div> {
        let handle = scroll_handle_for(id);
        self.interactivity().base_style.overflow.y = Some(Overflow::Scroll);
        self.id(SharedString::from(id.to_owned()))
            .track_scroll(&handle)
            .on_scroll_wheel(move |event, _, cx| {
                let delta = event.delta.pixel_delta(px(20.0));
                if should_stop_scroll_propagation(
                    handle.offset(),
                    handle.max_offset(),
                    delta,
                    false,
                    true,
                ) {
                    cx.stop_propagation();
                }
            })
    }

    fn scroll_both(mut self, id: &str) -> Stateful<Div> {
        let handle = scroll_handle_for(id);
        self.interactivity().base_style.overflow.x = Some(Overflow::Scroll);
        self.interactivity().base_style.overflow.y = Some(Overflow::Scroll);
        self.id(SharedString::from(id.to_owned()))
            .track_scroll(&handle)
            .on_scroll_wheel(move |event, _, cx| {
                let delta = event.delta.pixel_delta(px(20.0));
                if should_stop_scroll_propagation(
                    handle.offset(),
                    handle.max_offset(),
                    delta,
                    true,
                    true,
                ) {
                    cx.stop_propagation();
                }
            })
    }
}

const SCROLL_HANDLE_CAP: usize = 512;

thread_local! {
    static SCROLL_HANDLES: RefCell<VecDeque<(String, ScrollHandle)>> =
        RefCell::new(VecDeque::with_capacity(SCROLL_HANDLE_CAP));
}

fn scroll_handle_for(id: &str) -> ScrollHandle {
    SCROLL_HANDLES.with(|handles| {
        let mut handles = handles.borrow_mut();
        if let Some(pos) = handles.iter().position(|(key, _)| key == id) {
            let entry = handles.remove(pos).expect("valid handle position");
            let handle = entry.1.clone();
            handles.push_back(entry);
            return handle;
        }
        if handles.len() >= SCROLL_HANDLE_CAP {
            handles.pop_front();
        }
        let handle = ScrollHandle::new();
        handles.push_back((id.to_owned(), handle.clone()));
        handle
    })
}

/// Returns true only when the container has overflow along the dominant scroll
/// axis and has not yet reached the edge in that scroll direction, so unused
/// wheel events bubble to the outer chat feed.
fn should_stop_scroll_propagation(
    offset: Point<Pixels>,
    max_offset: Size<Pixels>,
    delta: Point<Pixels>,
    allow_x: bool,
    allow_y: bool,
) -> bool {
    const EPSILON: f32 = 0.5;
    let dx = f32::from(delta.x);
    let dy = f32::from(delta.y);
    if dy.abs() >= dx.abs() {
        if !allow_y || f32::from(max_offset.height) <= EPSILON {
            return false;
        }
        let oy = f32::from(offset.y);
        let max_y = f32::from(max_offset.height);
        if dy < 0.0 {
            oy > -max_y + EPSILON
        } else if dy > 0.0 {
            oy < -EPSILON
        } else {
            false
        }
    } else {
        if !allow_x || f32::from(max_offset.width) <= EPSILON {
            return false;
        }
        let ox = f32::from(offset.x);
        let max_x = f32::from(max_offset.width);
        if dx < 0.0 {
            ox > -max_x + EPSILON
        } else if dx > 0.0 {
            ox < -EPSILON
        } else {
            false
        }
    }
}

/// Callback invoked when clicking a payload or code-block copy button.
pub type TextCopyHandler = Rc<dyn Fn(&str, &ClickEvent, &mut Window, &mut App)>;

/// Maximum height (`280px`) before scrollable payload previews clip vertically.
pub const PAYLOAD_MAX_HEIGHT: f32 = 280.0;
/// Maximum number of lines retained in inline payload previews.
pub const PAYLOAD_MAX_LINES: usize = 400;
/// Maximum byte length retained in inline payload previews (`24,000` bytes).
pub const PAYLOAD_MAX_CHARS: usize = 24_000;

/// Truncates `text` to `max_lines` and [`PAYLOAD_MAX_CHARS`], returning `(preview, was_truncated)`.
pub fn preview_text(text: &str, max_lines: usize) -> (String, bool) {
    let mut lines = text.lines();
    let mut preview = lines
        .by_ref()
        .take(max_lines)
        .collect::<Vec<_>>()
        .join("\n");
    let mut truncated = lines.next().is_some();
    if preview.len() > PAYLOAD_MAX_CHARS {
        let mut end = PAYLOAD_MAX_CHARS.min(preview.len());
        while !preview.is_char_boundary(end) {
            end -= 1;
        }
        preview.truncate(end);
        truncated = true;
    }
    (preview, truncated)
}

/// Returns the last `max_lines` lines of `text`, keeping the newest content
/// when the byte budget forces further truncation. Terminal output grows at
/// the end, so the tail is the interesting part.
pub fn tail_text(text: &str, max_lines: usize) -> (String, bool) {
    let lines: Vec<&str> = text.lines().collect();
    let mut truncated = lines.len() > max_lines;
    let kept = if truncated {
        &lines[lines.len() - max_lines..]
    } else {
        &lines[..]
    };
    let mut preview = kept.join("\n");
    while preview.len() > PAYLOAD_MAX_CHARS {
        match preview.find('\n') {
            Some(newline) => {
                truncated = true;
                preview = preview[newline + 1..].to_string();
            }
            None => break,
        }
    }
    (preview, truncated)
}

/// LRU list bounded by entry count and by the source bytes each entry was
/// built from, so a long session cannot grow a render cache without limit.
///
/// Entries are identified by `(hash, len)` of their source rather than a
/// retained copy of it: keeping the source would duplicate the very payload
/// the cache exists to stop re-parsing.
pub(crate) struct ByteBudgetedCache<T> {
    pub(crate) entries: VecDeque<T>,
    retained: usize,
    cap_entries: usize,
    cap_bytes: usize,
}

impl<T> ByteBudgetedCache<T> {
    pub(crate) const fn new(cap_entries: usize, cap_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            retained: 0,
            cap_entries,
            cap_bytes,
        }
    }

    /// Inserts the most-recently-used entry, evicting from the coldest end
    /// until both budgets hold. The newest entry is always kept.
    pub(crate) fn push(&mut self, entry: T, weight_of: fn(&T) -> usize) {
        self.retained += weight_of(&entry);
        self.entries.push_back(entry);
        while self.entries.len() > 1
            && (self.entries.len() > self.cap_entries || self.retained > self.cap_bytes)
        {
            match self.entries.pop_front() {
                Some(evicted) => self.retained -= weight_of(&evicted),
                None => break,
            }
        }
    }
}

struct PreviewCacheEntry {
    hash: u64,
    max_lines: usize,
    len: usize,
    preview: SharedString,
    truncated: bool,
}

const PREVIEW_CACHE_CAP: usize = 256;
/// Retained source bytes for the payload preview cache.
const PREVIEW_CACHE_BYTES: usize = 6 * 1024 * 1024;

thread_local! {
    static PREVIEW_CACHE: RefCell<ByteBudgetedCache<PreviewCacheEntry>> =
        const { RefCell::new(ByteBudgetedCache::new(PREVIEW_CACHE_CAP, PREVIEW_CACHE_BYTES)) };
}

/// Cached variant of [`preview_text`] returning a ref-counted [`SharedString`]
/// so scrolling and frame ticks avoid re-splitting and re-joining large payloads.
pub fn preview_text_shared(text: &str, max_lines: usize) -> (SharedString, bool) {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    max_lines.hash(&mut hasher);
    let hash = hasher.finish();

    if let Some(hit) = PREVIEW_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache.entries.iter().position(|entry| {
            entry.hash == hash && entry.max_lines == max_lines && entry.len == text.len()
        })?;
        let entry = cache.entries.remove(pos).expect("valid cache position");
        let result = (entry.preview.clone(), entry.truncated);
        cache.entries.push_back(entry);
        Some(result)
    }) {
        return hit;
    }

    let (preview, truncated) = preview_text(text, max_lines);
    let shared = SharedString::from(preview);
    PREVIEW_CACHE.with(|cache| {
        cache.borrow_mut().push(
            PreviewCacheEntry {
                hash,
                max_lines,
                len: text.len(),
                preview: shared.clone(),
                truncated,
            },
            |entry| entry.len,
        );
    });
    (shared, truncated)
}

/// Renders the footer banner shown when a preview was clipped by [`preview_text`].
pub fn preview_notice(theme: &HermesTheme) -> Div {
    div()
        .px(theme.space(12.0))
        .py(theme.space(6.0))
        .border_t_1()
        .border_color(theme.mockup_border)
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .text_color(theme.mockup_text_dim)
        .child("Preview truncated — copy for the full payload")
}

/// Renders an inline copy button that passes the unclipped `text` to `handler`.
pub fn copy_button(
    id: &str,
    text: &str,
    handler: Option<&TextCopyHandler>,
    theme: &HermesTheme,
) -> AnyElement {
    let Some(handler) = handler else {
        return div().into_any_element();
    };
    let handler = handler.clone();
    let text = text.to_string();
    let selector = format!("payload_copy_{id}");
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(4.0))
        .px(theme.space(6.0))
        .py(theme.space(3.0))
        .rounded(px(crate::theme::RadiusTokens::SM))
        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
        .text_color(theme.mockup_text_dim)
        .cursor_pointer()
        .hover(|this| this.bg(theme.mockup_hover).text_color(theme.mockup_text))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            handler(&text, event, window, cx);
        })
        .child(icon_svg("files", 12.0).text_color(theme.mockup_text_dim))
        .child("Copy")
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn previews_are_bounded_and_utf8_safe() {
        let text = (0..500)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (preview, truncated) = preview_text(&text, 400);
        assert!(truncated);
        assert_eq!(preview.lines().count(), 400);
        assert!(!preview.contains("line 400"));

        let unicode = "👩\u{200d}💻".repeat(10_000);
        let (preview, truncated) = preview_text(&unicode, 400);
        assert!(truncated);
        assert!(preview.len() <= PAYLOAD_MAX_CHARS);
    }

    #[test]
    fn short_payloads_are_not_truncated() {
        assert_eq!(
            preview_text("short\ntext", 400),
            ("short\ntext".into(), false)
        );
    }

    #[test]
    fn tails_keep_the_newest_lines_under_both_budgets() {
        let text = (0..500)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (preview, truncated) = tail_text(&text, 400);
        assert!(truncated);
        assert_eq!(preview.lines().count(), 400);
        assert!(preview.contains("line 499"));
        assert!(!preview.contains("line 99\n"));

        let unicode = "👩\u{200d}💻 line ".to_string() + &"filler\n".repeat(500);
        let (preview, truncated) = tail_text(&unicode, 400);
        assert!(truncated);
        assert!(preview.len() <= PAYLOAD_MAX_CHARS);
        assert!(preview.is_char_boundary(0));
        assert!(preview.contains("filler"));
    }

    #[test]
    fn byte_budget_evicts_before_entry_count_allows_growth() {
        let mut cache = ByteBudgetedCache::<usize>::new(8, 24);
        for _ in 0..6 {
            cache.push(10usize, |entry| *entry);
        }
        assert_eq!(cache.entries.len(), 2, "10 bytes each, 24-byte budget");
        assert_eq!(cache.retained, 20);
    }

    #[test]
    fn entry_cap_keeps_the_newest_entry() {
        let mut cache = ByteBudgetedCache::<usize>::new(2, usize::MAX);
        for value in 1..=5 {
            cache.push(value, |_| 1);
        }
        assert_eq!(
            cache.entries.iter().copied().collect::<Vec<_>>(),
            vec![4, 5]
        );
    }

    #[test]
    fn scroll_propagation_only_stops_when_container_can_scroll_in_direction() {
        let no_overflow = size(px(0.0), px(0.0));
        assert!(!should_stop_scroll_propagation(
            point(px(0.0), px(0.0)),
            no_overflow,
            point(px(0.0), px(-20.0)),
            true,
            true,
        ));

        let y_overflow = size(px(0.0), px(120.0));
        // At top: scrolling up bubbles, scrolling down stops propagation.
        assert!(!should_stop_scroll_propagation(
            point(px(0.0), px(0.0)),
            y_overflow,
            point(px(0.0), px(20.0)),
            true,
            true,
        ));
        assert!(should_stop_scroll_propagation(
            point(px(0.0), px(0.0)),
            y_overflow,
            point(px(0.0), px(-20.0)),
            true,
            true,
        ));

        // At bottom: scrolling down bubbles, scrolling up stops propagation.
        assert!(!should_stop_scroll_propagation(
            point(px(0.0), px(-120.0)),
            y_overflow,
            point(px(0.0), px(-20.0)),
            true,
            true,
        ));
        assert!(should_stop_scroll_propagation(
            point(px(0.0), px(-120.0)),
            y_overflow,
            point(px(0.0), px(20.0)),
            true,
            true,
        ));
    }
}
