//! Home / start screen building blocks for HEX Desktop (Phase 2).
//!
//! Mirrors the mockup's `DesktopStart.dc.html`: the h60 top bar (panel toggle,
//! search / bell / settings icon buttons), the ASCII logo with its `rise`
//! entrance, the pulsating glowing prompt composer card (reusing `glow_card`),
//! the "Continue" list of recent sessions with running/pending-review state.
//! Unfinished release destinations are omitted rather than presented as controls.

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::motion;

/// The mockup's ASCII wordmark (56px mono block art), byte-exact.
pub const ASCII_LOGO: &str = "█ █ █▀▀ ▀▄▀\n█▀█ ██▄ ▄▀▄";

/// `rise` translateY start offset in px (settles to 0).
pub const RISE_OFFSET: f32 = 6.0;

/// Top bar: h44 (centers icons at y=22px to match macOS traffic lights), padding 0 20px.
pub const TOP_BAR_HEIGHT: f32 = 44.0;
pub const TOP_BAR_PADDING_X: f32 = 20.0;
/// Header icon-button SVG size (mockup `.ib` svgs are 16px).
pub const TOP_BAR_ICON_SIZE: f32 = 16.0;

/// Center column bottom padding (flex-1 centered content sits 96px up).
pub const CENTER_PADDING_BOTTOM: f32 = 96.0;

/// Continue block: w600, margin-top 48; `.sl` header padding 0 14px 4px 33px.
pub const CONTINUE_WIDTH: f32 = 600.0;
pub const CONTINUE_MARGIN_TOP: f32 = 48.0;
pub const CONTINUE_HEADER_PAD_LEFT: f32 = 33.0;
pub const CONTINUE_HEADER_PAD_BOTTOM: f32 = 4.0;
/// Maximum recent chats shown in the collapsed Continue list on Home.
pub const CONTINUE_DEFAULT_LIMIT: usize = 3;

/// Continue `.bt.row` inline overrides: padding 7px 14px, gap 12, radius 10.
pub const CONTINUE_ROW_PADDING_X: f32 = 14.0;
pub const CONTINUE_ROW_PADDING_Y: f32 = 7.0;
pub const CONTINUE_ROW_GAP: f32 = 12.0;
/// 7px leading dot slot (empty, or pulsing accent dot when running).
pub const CONTINUE_DOT_SIZE: f32 = 7.0;
/// Project column: Geist Mono 12.
pub const CONTINUE_PROJECT_SIZE: f32 = 12.0;
/// Time column: 13px, w48 right-aligned so dates like "Nov 17" fit on one line.
pub const CONTINUE_TIME_SIZE: f32 = 13.0;
pub const CONTINUE_TIME_WIDTH: f32 = 48.0;

/// Fixed vertical stage height and bottom margin shared by all steady-state and
/// transitioning heroes so swapping agents never shifts the composer below.
pub const HERO_STAGE_HEIGHT: f32 = 112.0;
pub const HERO_STAGE_MB: f32 = 46.0;

/// Renders the centered ASCII logo block with a `SMOOTH` (`0.45s`) spring
/// entrance (`opacity` `0→1` and a `6px→0` upward settle simulated via
/// `margin-top`). Skipped entirely under reduced motion.
pub fn render_logo(theme: &HermesTheme, reduced: bool) -> AnyElement {
    render_agent_hero("hex", "HEX", theme, reduced, true)
}

/// Renders the core visual lockup for an agent hero without outer bottom margin
/// or entrance animation, shared by steady-state rendering and hero crossfades.
fn render_agent_hero_lockup(agent_id: &str, agent_name: &str, theme: &HermesTheme) -> Div {
    let lower_id = agent_id.trim().to_ascii_lowercase();
    let lower_name = agent_name.trim().to_ascii_lowercase();
    if lower_id.is_empty() || lower_id == "hex" {
        return div().flex().flex_col().items_center().child(
            div()
                .font_family(theme.font_mono()[0].clone())
                .text_size(px(MockupTypeScale::LOGO_SIZE))
                .line_height(px(MockupTypeScale::LOGO_LINE_HEIGHT))
                .font_weight(MockupTypeScale::LOGO_WEIGHT)
                .text_color(theme.mockup_text_bright)
                .whitespace_nowrap()
                .child(ASCII_LOGO),
        );
    }

    let is_claude = lower_id.contains("claude") || lower_name.contains("claude");
    let display_title = if is_claude {
        "Claude Code".to_string()
    } else if agent_name.trim().is_empty() {
        agent_id.to_string()
    } else {
        agent_name.to_string()
    };

    let mut title = div()
        .text_size(px(if is_claude { 40.0 } else { 36.0 }))
        .line_height(px(if is_claude { 46.0 } else { 42.0 }))
        .font_weight(if is_claude {
            FontWeight::MEDIUM
        } else {
            FontWeight::SEMIBOLD
        })
        .text_color(theme.mockup_text_bright)
        .whitespace_nowrap()
        .child(display_title);
    if is_claude {
        title = title.font_family(theme.font_serif()[0].clone());
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(14.0))
        .child(crate::ui::render_agent_brand_icon(
            agent_id,
            agent_name,
            theme,
            if is_claude { 40.0 } else { 36.0 },
            false,
        ))
        .child(title)
}

/// Renders the home hero mark for the active coding-agent harness inside a
/// uniform `HERO_STAGE_HEIGHT` + `HERO_STAGE_MB` container so switching agents
/// never shifts the composer. Pass `animate_entrance = false` right after an
/// inline agent transition finishes so the settled hero never replays a fade-in.
pub fn render_agent_hero(
    agent_id: &str,
    agent_name: &str,
    theme: &HermesTheme,
    reduced: bool,
    animate_entrance: bool,
) -> AnyElement {
    let hero = div()
        .w_full()
        .min_h(px(HERO_STAGE_HEIGHT))
        .mb(px(HERO_STAGE_MB))
        .flex()
        .items_center()
        .justify_center()
        .child(render_agent_hero_lockup(agent_id, agent_name, theme));
    if reduced || !animate_entrance {
        hero.into_any_element()
    } else {
        hero.with_animation(
            "home_logo_rise",
            Animation::new(std::time::Duration::from_secs_f32(motion::SMOOTH.duration)),
            |el, phase| {
                let progress = motion::spring_easing(motion::SMOOTH, phase);
                el.opacity(progress).mt(px(RISE_OFFSET * (1.0 - progress)))
            },
        )
        .into_any_element()
    }
}

#[inline]
fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Renders a clean optical soft-dissolve crossfade between an outgoing agent
/// hero (`from_*`) and the incoming hero (`to_*`) along `progress` (`0.0..=1.0`).
/// Both stay centered inside the shared `HERO_STAGE_HEIGHT` + `HERO_STAGE_MB`
/// stage so the layout never shifts during or after the handoff.
#[allow(clippy::too_many_arguments)]
pub fn render_agent_hero_transition(
    from_id: &str,
    from_name: &str,
    from_theme: &HermesTheme,
    to_id: &str,
    to_name: &str,
    to_theme: &HermesTheme,
    progress: f32,
    reduced: bool,
) -> AnyElement {
    let p = progress.clamp(0.0, 1.0);
    if reduced {
        let out_alpha = (1.0 - p * 1.4).clamp(0.0, 1.0);
        let in_alpha = smoothstep01((p - 0.25) / 0.75);
        return div()
            .relative()
            .w_full()
            .min_h(px(HERO_STAGE_HEIGHT))
            .mb(px(HERO_STAGE_MB))
            .flex()
            .items_center()
            .justify_center()
            .when(out_alpha > 0.01, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(out_alpha)
                        .child(render_agent_hero_lockup(from_id, from_name, from_theme)),
                )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(in_alpha)
                    .child(render_agent_hero_lockup(to_id, to_name, to_theme)),
            )
            .into_any_element();
    }

    let out_t = smoothstep01(p / 0.56);
    let out_alpha = (1.0 - out_t).clamp(0.0, 1.0);
    let in_t = smoothstep01((p - 0.24) / 0.64);
    let in_alpha = in_t.clamp(0.0, 1.0);

    // Subtle soft-focus bloom peaks mid-dissolve and settles to 0.0px cleanly.
    let out_soft = (out_t * (1.0 - out_t) * 4.0) * 2.5;
    let in_soft = (in_t * (1.0 - in_t) * 4.0) * 2.5;

    div()
        .relative()
        .w_full()
        .min_h(px(HERO_STAGE_HEIGHT))
        .mb(px(HERO_STAGE_MB))
        .flex()
        .items_center()
        .justify_center()
        .when(out_alpha > 0.01, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .mt(px(-4.0 * out_t))
                    .when(out_soft > 0.15, |layer| {
                        layer
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .ml(px(-out_soft))
                                    .opacity(out_alpha * 0.22)
                                    .child(render_agent_hero_lockup(from_id, from_name, from_theme)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .ml(px(out_soft))
                                    .opacity(out_alpha * 0.22)
                                    .child(render_agent_hero_lockup(from_id, from_name, from_theme)),
                            )
                    })
                    .child(
                        div()
                            .opacity(out_alpha)
                            .child(render_agent_hero_lockup(from_id, from_name, from_theme)),
                    ),
            )
        })
        .when(in_alpha > 0.01, |d| {
            d.child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .mt(px(5.0 * (1.0 - in_t)))
                    .when(in_soft > 0.15, |layer| {
                        layer
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .ml(px(-in_soft))
                                    .opacity(in_alpha * 0.22)
                                    .child(render_agent_hero_lockup(to_id, to_name, to_theme)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .ml(px(in_soft))
                                    .opacity(in_alpha * 0.22)
                                    .child(render_agent_hero_lockup(to_id, to_name, to_theme)),
                            )
                    })
                    .child(
                        div()
                            .opacity(in_alpha)
                            .child(render_agent_hero_lockup(to_id, to_name, to_theme)),
                    ),
            )
        })
        .into_any_element()
}

/// A "Continue" session row: title, project column, location chip, compact
/// relative time and the 7px leading dot slot state.
pub struct ContinueRow {
    pub id: String,
    pub title: String,
    pub relative_time: String,
    pub is_cloud: bool,
    pub project: String,
    pub running: bool,
    pub pending_review: bool,
}

/// Chip label + accent variant for a Continue row: sessions with a pending
/// approval get the mockup's accent "Review" chip; normal local/cloud chats
/// stay clean without a redundant "This Mac" chip.
pub fn continue_chip(row: &ContinueRow) -> Option<(&'static str, bool)> {
    row.pending_review.then_some(("Review", true))
}

/// Renders one Continue row; clicking opens the session via `on_open`.
pub fn render_continue_row(
    theme: &HermesTheme,
    row: &ContinueRow,
    reduced: bool,
    on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let chip = continue_chip(row);
    let dot_slot = if row.running {
        let dot = div().size_full().rounded_full().bg(theme.accent_blue);
        let animated = if reduced {
            dot.into_any_element()
        } else {
            dot.with_animation(
                ElementId::Name(SharedString::from(format!("continue_pl_{}", row.id))),
                Animation::new(motion::PULSE_PERIOD).repeat(),
                |el, phase| {
                    let elapsed = std::time::Duration::from_secs_f32(
                        phase * motion::PULSE_PERIOD.as_secs_f32(),
                    );
                    el.opacity(motion::pulse_opacity(elapsed))
                },
            )
            .into_any_element()
        };
        div()
            .w(px(CONTINUE_DOT_SIZE))
            .h(px(CONTINUE_DOT_SIZE))
            .flex_none()
            .child(animated)
            .into_any_element()
    } else {
        div()
            .w(px(CONTINUE_DOT_SIZE))
            .h(px(CONTINUE_DOT_SIZE))
            .flex_none()
            .into_any_element()
    };

    div()
        .id(SharedString::from(format!("continue_{}", row.id)))
        .debug_selector(move || format!("continue_{}", row.id))
        .cursor_pointer()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(CONTINUE_ROW_GAP))
        .px(theme.space(CONTINUE_ROW_PADDING_X))
        .py(theme.space(CONTINUE_ROW_PADDING_Y))
        .rounded(px(10.0))
        .hover(|s| s.bg(theme.mockup_row_hover))
        .on_click(move |event, window, cx| on_open(event, window, cx))
        .child(dot_slot)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(MockupTypeScale::BASE_SIZE))
                .line_height(px(MockupTypeScale::BASE_LINE_HEIGHT))
                .text_color(theme.mockup_text)
                .child(row.title.clone()),
        )
        .when(row.is_cloud, |r| {
            r.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(crate::ui::icon_svg("cloud", 13.5).text_color(theme.mockup_text_dim)),
            )
        })
        .child(
            div()
                .font_family(theme.font_mono()[0].clone())
                .text_size(px(CONTINUE_PROJECT_SIZE))
                .text_color(theme.mockup_text_dim)
                .min_w_0()
                .max_w(px(160.0))
                .truncate()
                .flex_none()
                .child(row.project.clone()),
        )
        .when_some(chip, |r, (chip_label, chip_accent)| {
            r.child(
                div()
                    .flex_none()
                    .text_size(px(MockupTypeScale::CHIP_SIZE))
                    .line_height(px(MockupTypeScale::CHIP_LINE_HEIGHT))
                    .rounded(px(6.0))
                    .px_2()
                    .when(chip_accent, |c| {
                        c.text_color(theme.accent_blue)
                            .bg(theme.mockup_accent_chip_bg)
                    })
                    .when(!chip_accent, |c| {
                        c.text_color(theme.mockup_text_muted).bg(theme.mockup_chip)
                    })
                    .child(chip_label),
            )
        })
        .child(
            div()
                .text_size(px(CONTINUE_TIME_SIZE))
                .text_color(theme.mockup_text_dim)
                .w(px(CONTINUE_TIME_WIDTH))
                .flex_none()
                .whitespace_nowrap()
                .text_right()
                .child(row.relative_time.clone()),
        )
}

/// Label for the Continue list expand/collapse footer (`+ X more` / `Show less`).
pub fn continue_toggle_label(hidden_count: usize, expanded: bool) -> String {
    if expanded {
        "Show less".to_string()
    } else {
        format!("+ {hidden_count} more")
    }
}

/// Renders the subtle clickable `+ x more` / `Show less` row beneath the
/// recent chats list, aligned with row titles via the leading dot spacer.
pub fn render_continue_toggle(
    theme: &HermesTheme,
    hidden_count: usize,
    expanded: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id("continue_more_toggle")
        .debug_selector(|| "continue_more_toggle".to_string())
        .cursor_pointer()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(CONTINUE_ROW_GAP))
        .px(theme.space(CONTINUE_ROW_PADDING_X))
        .py(px(6.0))
        .rounded(px(10.0))
        .text_size(px(MockupTypeScale::CONTINUE_HEADER_SIZE))
        .text_color(theme.mockup_text_dim)
        .hover(|s| s.text_color(theme.mockup_text_muted).bg(theme.mockup_row_hover))
        .on_click(move |event, window, cx| on_toggle(event, window, cx))
        .child(div().w(px(CONTINUE_DOT_SIZE)).h(px(CONTINUE_DOT_SIZE)).flex_none())
        .child(continue_toggle_label(hidden_count, expanded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_ascii_logo_matches_mockup_exactly() {
        assert_eq!(ASCII_LOGO, "█ █ █▀▀ ▀▄▀\n█▀█ ██▄ ▄▀▄");
    }

    #[test]
    fn test_top_bar_and_center_tokens_match_mockup() {
        assert_eq!(TOP_BAR_HEIGHT, 44.0);
        assert_eq!(TOP_BAR_PADDING_X, 20.0);
        assert_eq!(TOP_BAR_ICON_SIZE, 16.0);
        assert_eq!(CENTER_PADDING_BOTTOM, 96.0);
        assert_eq!(RISE_OFFSET, 6.0);
    }

    #[test]
    fn test_continue_block_tokens_match_mockup() {
        assert_eq!(CONTINUE_WIDTH, 600.0);
        assert_eq!(CONTINUE_MARGIN_TOP, 48.0);
        assert_eq!(CONTINUE_HEADER_PAD_LEFT, 33.0);
        assert_eq!(CONTINUE_HEADER_PAD_BOTTOM, 4.0);
        assert_eq!(CONTINUE_ROW_PADDING_X, 14.0);
        assert_eq!(CONTINUE_ROW_PADDING_Y, 7.0);
        assert_eq!(CONTINUE_ROW_GAP, 12.0);
        assert_eq!(CONTINUE_DOT_SIZE, 7.0);
        assert_eq!(CONTINUE_PROJECT_SIZE, 12.0);
        assert_eq!(CONTINUE_TIME_SIZE, 13.0);
        assert_eq!(CONTINUE_TIME_WIDTH, 48.0);
    }

    #[test]
    fn test_continue_chip_variants() {
        let mut row = ContinueRow {
            id: "s1".into(),
            title: "Fix flaky test".into(),
            relative_time: "5m".into(),
            is_cloud: false,
            project: "hex-agent".into(),
            running: false,
            pending_review: false,
        };
        assert_eq!(continue_chip(&row), None);

        row.pending_review = true;
        assert_eq!(continue_chip(&row), Some(("Review", true)));
    }

    #[test]
    fn test_continue_row_tones_match_mockup() {
        let theme = HermesTheme::default();
        // Row hover `#1a1a1a`; default chip `#9a9a9a` on `#1d1d1d`; Review
        // accent chip `#7aa7ff` on rgba(122,167,255,.14).
        assert_eq!(theme.mockup_row_hover, rgb(0x1a1a1a));
        assert_eq!(theme.mockup_text_muted, rgb(0x9a9a9a));
        assert_eq!(theme.mockup_chip, rgb(0x1d1d1d));
        assert_eq!(theme.accent_blue, rgb(0x7aa7ff));
        assert_eq!(theme.mockup_accent_chip_bg, rgba(0x7aa7ff24));
    }

    #[test]
    fn test_continue_default_limit_and_toggle_label() {
        assert_eq!(CONTINUE_DEFAULT_LIMIT, 3);
        assert_eq!(continue_toggle_label(2, false), "+ 2 more");
        assert_eq!(continue_toggle_label(0, true), "Show less");
    }

    #[test]
    fn test_render_agent_hero_supports_hex_and_claude() {
        let hex_theme = HermesTheme::default();
        let claude_theme = HermesTheme::default().with_harness_branding("claude-native");
        let _ = render_agent_hero("hex", "HEX", &hex_theme, true, false);
        let _ = render_agent_hero("claude-native", "Claude Code", &claude_theme, true, false);
        let _ = render_agent_hero("claude-acp", "Claude Code", &claude_theme, false, false);
    }

    #[test]
    fn test_render_agent_hero_transition_crossfade_and_reduced_motion() {
        let hex_theme = HermesTheme::default();
        let claude_theme = HermesTheme::default().with_harness_branding("claude-native");
        for progress in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let _ = render_agent_hero_transition(
                "hex",
                "HEX",
                &hex_theme,
                "claude-native",
                "Claude Code",
                &claude_theme,
                progress,
                false,
            );
            let _ = render_agent_hero_transition(
                "claude-native",
                "Claude Code",
                &claude_theme,
                "hex",
                "HEX",
                &hex_theme,
                progress,
                true,
            );
        }
    }
}
