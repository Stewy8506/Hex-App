//! Mockup `.pill` and `.ib` control primitives for HEX Desktop.
//!
//! Mirrors the mockup's shared control classes:
//! - `.pill`: inline-flex, gap 6, `#1f1f1f`, radius 99, padding 5px 14px,
//!   14/20 `#cfcfcf`, hover `#272727`
//! - `.ib`: 32×32 radius-8 icon button, tint `#9a9a9a`; hover bg `#1e1e1e`,
//!   tint `#e6e6e6`

pub use gpui::*;

use crate::theme::{HermesTheme, RadiusTokens};
use crate::ui::interaction::{resolve_style, ControlClass, ControlState};

/// Minimal themed tooltip view for icon buttons and header pills.
struct TextTooltip {
    label: SharedString,
}

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = HermesTheme::get(cx);
        div()
            .px(theme.space(8.0))
            .py(theme.space(4.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .text_size(theme.font(11.5))
            .text_color(theme.mockup_text)
            .shadow_md()
            .whitespace_nowrap()
            .child(self.label.clone())
    }
}

/// Builds a GPUI `.tooltip(...)` closure showing a crisp themed label.
pub fn text_tooltip(
    label: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label: SharedString = label.into();
    move |_, cx| {
        let label = label.clone();
        cx.new(|_| TextTooltip { label }).into()
    }
}

/// Horizontal pill padding in px (`.pill` padding 5px 14px).
pub const PILL_PADDING_X: f32 = 14.0;
/// Vertical pill padding in px.
pub const PILL_PADDING_Y: f32 = 5.0;
/// Pill label size / line height (14/20).
pub const PILL_TEXT_SIZE: f32 = 14.0;
pub const PILL_LINE_HEIGHT: f32 = 20.0;
/// Gap between pill label and chevron.
pub const PILL_GAP: f32 = 6.0;
/// Chevron-down size inside pills.
pub const PILL_CHEVRON_SIZE: f32 = 12.0;
/// Icon-button (`.ib`) square size.
pub const ICON_BUTTON_SIZE: f32 = 32.0;
/// Icon-button corner radius (standardized 6px control radius).
pub const ICON_BUTTON_RADIUS: f32 = RadiusTokens::CONTROL;

/// Mockup pill text tone (`#cfcfcf`).
pub const PILL_TEXT_HEX: u32 = 0xcfcfcf;
/// Chevron tone inside pills (`#888888`, >= 4.5:1 AA on `#1f1f1f`).
pub const PILL_CHEVRON_HEX: u32 = 0x888888;

/// Mockup `.pill` base: bg `#1f1f1f`, radius 99, padding 5px 14px, 14/20
/// `#cfcfcf`, hover `#272727`.
pub fn mockup_pill(theme: &HermesTheme) -> Div {
    let hover = resolve_style(theme, ControlClass::Control, ControlState::Hover);
    mockup_pill_base(theme).hover(move |s| s.bg(theme.mockup_pill_hover).text_color(hover.fg))
}

pub fn mockup_pill_base(theme: &HermesTheme) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(PILL_GAP))
        .rounded_full()
        .bg(theme.mockup_pill)
        .px(theme.space(PILL_PADDING_X))
        .py(theme.space(PILL_PADDING_Y))
        .text_size(theme.font(PILL_TEXT_SIZE))
        .line_height(theme.line_height(PILL_LINE_HEIGHT))
        .text_color(rgb(PILL_TEXT_HEX))
        .min_w_0()
        .cursor_pointer()
}

/// Pill chevron: bundled chevron-down SVG sized 12px in `#858585`.
pub fn mockup_pill_chevron() -> Svg {
    svg()
        .path("icons/chevron-down.svg")
        .w(px(PILL_CHEVRON_SIZE))
        .h(px(PILL_CHEVRON_SIZE))
        .flex_none()
        .text_color(crate::theme::PILL_CHEVRON_COLOR)
}

/// Mockup `.ib` icon button: 32×32, radius 8, icon tinted `tint`; hover bg
/// `#1e1e1e`. `hover_tint` mirrors the mockup's inline-color buttons (e.g.
/// Attach `#cfcfcf`), whose tint survives hover because the inline color beats
/// `.ib:hover`; default-tinted buttons (`.ib` `#9a9a9a`) brighten to
/// `#e6e6e6`. The SVG inherits the container's text color so the hover tint
/// swap reaches the stroke.
pub fn mockup_icon_button(
    theme: &HermesTheme,
    icon: &str,
    icon_size: f32,
    tint: Rgba,
    hover_tint: Option<Rgba>,
) -> Div {
    let hover_bg = theme.mockup_hover;
    let hover_stroke = hover_tint.unwrap_or(theme.mockup_text);
    icon_button(
        icon,
        icon_size,
        tint.into(),
        transparent_black(),
        Some(hover_stroke.into()),
    )
    .hover(move |s| s.bg(hover_bg))
}

pub fn mockup_icon_button_motion(
    theme: &HermesTheme,
    icon: &str,
    icon_size: f32,
    tint: Rgba,
    hover_tint: Option<Rgba>,
    motion: crate::ui::motion::ControlValues,
) -> Div {
    let hover_stroke: Hsla = hover_tint.unwrap_or(theme.mockup_text).into();
    let background = motion.color(transparent_black(), theme.mockup_hover.into());
    let stroke = motion.color(tint.into(), hover_stroke);
    icon_button(icon, icon_size, stroke, background, None)
}

fn icon_button(
    icon: &str,
    icon_size: f32,
    stroke: Hsla,
    background: Hsla,
    hover_stroke: Option<Hsla>,
) -> Div {
    let mut icon = svg()
        .path(format!("icons/{icon}.svg"))
        .w(px(icon_size))
        .h(px(icon_size))
        .flex_none()
        .text_color(stroke);
    if let Some(hover_stroke) = hover_stroke {
        icon = icon.group_hover("icon_button", move |s| s.text_color(hover_stroke));
    }
    div()
        .group("icon_button")
        .w(px(ICON_BUTTON_SIZE))
        .h(px(ICON_BUTTON_SIZE))
        .rounded(px(ICON_BUTTON_RADIUS))
        .bg(background)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_pill_geometry_constants_match_mockup() {
        assert_eq!(PILL_PADDING_X, 14.0);
        assert_eq!(PILL_PADDING_Y, 5.0);
        assert_eq!(PILL_TEXT_SIZE, 14.0);
        assert_eq!(PILL_LINE_HEIGHT, 20.0);
        assert_eq!(PILL_GAP, 6.0);
        assert_eq!(PILL_CHEVRON_SIZE, 12.0);
    }

    #[test]
    fn test_icon_button_geometry_constants_match_mockup() {
        assert_eq!(ICON_BUTTON_SIZE, 32.0);
        assert_eq!(ICON_BUTTON_RADIUS, RadiusTokens::CONTROL);
    }

    #[test]
    fn test_pill_tones_match_mockup() {
        assert_eq!(PILL_TEXT_HEX, 0xcfcfcf);
        assert_eq!(PILL_CHEVRON_HEX, 0x888888);

        let theme = HermesTheme::default();
        // The pill backgrounds come from the shared mockup tokens.
        assert_eq!(theme.mockup_pill, rgb(0x1f1f1f));
        assert_eq!(theme.mockup_pill_hover, rgb(0x272727));
        assert_eq!(theme.mockup_hover, rgb(0x1e1e1e));
        assert_eq!(theme.mockup_text, rgb(0xe6e6e6));
    }
}
