//! Pulsating glow card + mockup-styled composer state for HEX Desktop.
//!
//! Mirrors the mockup's `.glow` composer: a rounded card ringed by an
//! electric-blue halo whose opacity breathes on a ~5s loop
//! (`@keyframes breathe` in DesktopSession.dc.html). The halo is the mockup's
//! `.glow::before` (inset -2px, radius 26, 120° accent gradient, blur 16px)
//! approximated with GPUI primitives: a gradient div plus two stacked
//! blur-16 box shadows, with a short one-shot entrance fade. The halo rests at
//! a static opacity afterward so an idle composer does not request frames.

use std::sync::{Arc, Mutex};

use gpui::*;
use hex_protocol::models::SessionMode;

use crate::theme::HermesTheme;
use crate::ui::token_gauge::{GaugeThreshold, TokenGaugeWidget};

/// One-shot glow entrance duration in milliseconds.
pub const GLOW_ENTRANCE_DURATION_MS: u64 = 600;

/// One-shot reactive bloom duration in milliseconds (triggered on focus,
/// mode switch, or prompt send; rests calmly at `HALO_STATIC_OPACITY`).
pub const GLOW_BLOOM_DURATION_MS: u64 = 900;

/// Minimum glow alpha (exhale) from the mockup's breathe keyframes.
pub const GLOW_MIN_ALPHA: f32 = 0.32;

/// Maximum glow alpha (inhale) from the mockup's breathe keyframes.
pub const GLOW_MAX_ALPHA: f32 = 0.70;

/// Halo overhang past the card edge (mockup `inset:-2px`).
pub const HALO_INSET: f32 = 2.0;

/// Halo corner radius. The calmer composer uses a close-fitting 20px rim.
pub const HALO_RADIUS: f32 = 20.0;

/// Halo blur emulated by stacked shadows (mockup `filter:blur(16px)`).
pub const HALO_BLUR: f32 = 16.0;

/// Halo gradient angle in CSS convention (0° = up, clockwise).
pub const GLOW_ANGLE_DEG: f32 = 120.0;

/// Gradient start alpha (mockup `rgba(122,167,255,.6)`).
pub const GLOW_START_ALPHA: f32 = 0.6;

/// Gradient end alpha (mockup's far stop `rgba(122,167,255,.4)`; the middle
/// `.08` dip is approximated away — GPUI gradients have exactly two stops).
pub const GLOW_END_ALPHA: f32 = 0.4;

/// Static halo opacity at rest. Blue is reserved for focus and active work,
/// rather than making the idle composer read as a permanent primary action.
pub const HALO_STATIC_OPACITY: f32 = 0.18;

/// Composer card corner radius.
pub const CARD_RADIUS: f32 = 18.0;

/// Composer card padding (tightened vertically so multi-line drafts stay compact).
pub const CARD_PADDING_TOP: f32 = 16.0;
pub const CARD_PADDING_X: f32 = 22.0;
pub const CARD_PADDING_BOTTOM: f32 = 12.0;

/// Gap between the composer input row and its toolbar.
pub const COMPOSER_COLUMN_GAP: f32 = 14.0;

/// Context bar width (matches `FEED_COLUMN_WIDTH`).
pub const CONTEXT_BAR_WIDTH: f32 = 760.0;
/// Context track width / height / radius (mockup 88×4, radius 2).
pub const CONTEXT_TRACK_WIDTH: f32 = 88.0;
pub const CONTEXT_TRACK_HEIGHT: f32 = 4.0;
pub const CONTEXT_TRACK_RADIUS: f32 = 2.0;
/// Gap between track and label, and the row's left padding.
pub const CONTEXT_GAP: f32 = 10.0;
pub const CONTEXT_PADDING_LEFT: f32 = 6.0;
/// Context label size (13px `#9a9a9a`).
pub const CONTEXT_LABEL_SIZE: f32 = 13.0;

/// Session-screen composer placeholder (the Start screen uses the
/// `PromptComposer` default).
pub const SESSION_PLACEHOLDER: &str = "Ask a follow-up...";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: &'static str,
    pub summary: &'static str,
    pub mode: Option<SessionMode>,
}

pub const SLASH_COMMANDS: [SlashCommand; 6] = [
    SlashCommand {
        name: "/plan",
        summary: "Plan a goal without changing the workspace",
        mode: Some(SessionMode::Plan),
    },
    SlashCommand {
        name: "/mode",
        summary: "Show or switch the live session mode",
        mode: None,
    },
    SlashCommand {
        name: "/config",
        summary: "Set ACP session config option (id=value)",
        mode: None,
    },
    SlashCommand {
        name: "/agent",
        summary: "Switch to autonomous agent execution",
        mode: Some(SessionMode::Agent),
    },
    SlashCommand {
        name: "/code",
        summary: "Switch to direct code execution",
        mode: Some(SessionMode::Code),
    },
    SlashCommand {
        name: "/chat",
        summary: "General chat without a project workspace",
        mode: Some(SessionMode::Chat),
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashDispatch {
    SetMode { mode: SessionMode, goal: String },
    CycleMode,
    SetConfigOption { config_id: String, value: String },
    InvalidConfigOption(String),
    InvalidMode(String),
}

pub fn matching_slash_commands(input: &str) -> Vec<&'static SlashCommand> {
    let query = input;
    if !query.starts_with('/') || query.chars().any(char::is_whitespace) {
        return Vec::new();
    }
    SLASH_COMMANDS
        .iter()
        .filter(|command| command.name.starts_with(&query.to_ascii_lowercase()))
        .collect()
}

pub fn parse_slash_dispatch(input: &str) -> Option<SlashDispatch> {
    let trimmed = input.trim();
    let (name, goal) = trimmed
        .split_once(char::is_whitespace)
        .map_or((trimmed, ""), |(name, rest)| (name, rest.trim()));
    let command = SLASH_COMMANDS
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(name))?;
    if command.name == "/mode" && goal.is_empty() {
        return Some(SlashDispatch::CycleMode);
    }
    if command.name == "/mode" {
        return Some(
            SessionMode::parse(goal)
                .map(|mode| SlashDispatch::SetMode {
                    mode,
                    goal: String::new(),
                })
                .unwrap_or_else(|| SlashDispatch::InvalidMode(goal.to_string())),
        );
    }
    if command.name == "/config" {
        if goal.is_empty() {
            return Some(SlashDispatch::InvalidConfigOption(
                "Use /config <id>=<value>".to_string(),
            ));
        }
        let (config_id, value) = goal
            .split_once('=')
            .map(|(k, v)| (k.trim(), v.trim()))
            .unwrap_or((goal.trim(), ""));
        if config_id.is_empty() || value.is_empty() {
            return Some(SlashDispatch::InvalidConfigOption(
                "Use /config <id>=<value>".to_string(),
            ));
        }
        return Some(SlashDispatch::SetConfigOption {
            config_id: config_id.to_string(),
            value: value.to_string(),
        });
    }
    command.mode.map(|mode| SlashDispatch::SetMode {
        mode,
        goal: goal.to_string(),
    })
}

/// Maps a linear animation phase to the mockup's ease-in-out breathing curve.
pub fn breathe_easing(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    // Triangle wave 0..2 so the glow inhales then exhales within one loop.
    let tri = if x < 0.5 { x * 2.0 } else { (1.0 - x) * 2.0 };
    // Ease-in-out smoothing on each leg.
    let s = tri * tri * (3.0 - 2.0 * tri);
    s.clamp(0.0, 1.0)
}

/// Interpolates the glow alpha for an animation phase.
pub fn glow_alpha(phase: f32) -> f32 {
    GLOW_MIN_ALPHA + (GLOW_MAX_ALPHA - GLOW_MIN_ALPHA) * breathe_easing(phase)
}

/// Opacity for the finite glow entrance, ending at the resting halo value.
pub fn glow_entrance_opacity(phase: f32) -> f32 {
    GLOW_MIN_ALPHA + (HALO_STATIC_OPACITY - GLOW_MIN_ALPHA) * phase.clamp(0.0, 1.0)
}

/// Smooth 1-shot bloom envelope `0.0 -> 1.0 -> 0.0` over `[0.0, 1.0]`:
/// quick smooth rise in the first 28%, then a calm settle back to rest.
pub fn glow_bloom_envelope(phase: f32) -> f32 {
    let p = phase.clamp(0.0, 1.0);
    let smooth = |u: f32| u * u * (3.0 - 2.0 * u);
    if p < 0.28 {
        smooth(p / 0.28)
    } else {
        1.0 - smooth((p - 0.28) / 0.72)
    }
}

/// The two gradient stops backing [`glow_halo_gradient`], exposed for tests
/// (GPUI `Background` fields are crate-private).
pub fn glow_gradient_stops(accent: Rgba) -> (Hsla, Hsla) {
    (
        rgba_to_hsla(accent, GLOW_START_ALPHA),
        rgba_to_hsla(accent, GLOW_END_ALPHA),
    )
}

/// The halo's 120° accent wash.
pub fn glow_halo_gradient(accent: Rgba) -> Background {
    let (start, end) = glow_gradient_stops(accent);
    linear_gradient(
        GLOW_ANGLE_DEG,
        linear_color_stop(start, 0.0),
        linear_color_stop(end, 1.0),
    )
}

/// Two stacked blur-16 shadows extending the gradient rim into a diffuse
/// skirt, standing in for the mockup's blurred `::before`.
pub fn glow_shadow_stack(accent: Rgba) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba_to_hsla(accent, 0.45),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(HALO_BLUR),
            spread_radius: px(0.0),
        },
        BoxShadow {
            color: rgba_to_hsla(accent, 0.18),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(HALO_BLUR),
            spread_radius: px(6.0),
        },
    ]
}

/// Shadow stack modulated by a reactive bloom `envelope ∈ [0.0, 1.0]`.
pub fn glow_shadow_stack_bloom(accent: Rgba, envelope: f32) -> Vec<BoxShadow> {
    let b = envelope.clamp(0.0, 1.0);
    let blur = HALO_BLUR + 6.0 * b;
    vec![
        BoxShadow {
            color: rgba_to_hsla(accent, 0.45 + 0.16 * b),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
        },
        BoxShadow {
            color: rgba_to_hsla(accent, 0.18 + 0.10 * b),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(blur),
            spread_radius: px(6.0 + 3.5 * b),
        },
    ]
}

/// Painted geometry of one glow card, recorded for the one-card smoke tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlowCardPaint {
    /// Bounds of the composer card itself.
    pub card: Bounds<Pixels>,
    /// Bounds of the halo behind it (card ± 2px).
    pub halo: Bounds<Pixels>,
}

/// Probe installed by tests; production never sets this global, so glow_card's
/// paint listener is a no-op read of a missing global.
#[derive(Default)]
pub struct GlowCardProbe(pub Arc<Mutex<Vec<GlowCardPaint>>>);

impl Global for GlowCardProbe {}

/// Wraps the composer in the mockup's pulsating glow card: the single
/// `#171717` card with the accent border, halo behind it, and the mockup's
/// card padding (20px 22px 14px 22px). `inner` is the composer column
/// (input row + toolbar); the column supplies its own 30px gap.
pub fn glow_card(inner: Div, theme: &HermesTheme, reduced: bool) -> Div {
    glow_card_with_accent(inner, theme, reduced, theme.accent_blue())
}

pub fn glow_card_with_accent(inner: Div, theme: &HermesTheme, reduced: bool, accent: Rgba) -> Div {
    glow_card_with_bloom(inner, theme, reduced, accent, 0, 1.0)
}

/// Tight, zero-spread shadow stack for a sharp border-hugging glow.
pub fn glow_crisp_shadow_stack(accent: Rgba) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba_to_hsla(accent, 0.52),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(4.0),
            spread_radius: px(0.0),
        },
        BoxShadow {
            color: rgba_to_hsla(accent, 0.24),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(12.0),
            spread_radius: px(0.0),
        },
    ]
}

pub fn glow_card_with_bloom(
    inner: Div,
    theme: &HermesTheme,
    reduced: bool,
    accent: Rgba,
    bloom_generation: u64,
    focus: f32,
) -> Div {
    let focus = focus.clamp(0.0, 1.0);
    // Focus keeps a calmer but visibly brighter rim than an unfocused editor.
    let rest_opacity = HALO_STATIC_OPACITY * (0.62 + 0.38 * focus);
    let border_alpha = theme.mockup_accent_border.a.max(0.42) + 0.20 * focus;
    let border_color = Rgba {
        a: border_alpha.min(1.0),
        ..accent
    };
    let card = div()
        .relative()
        .w_full()
        .min_w_0()
        .rounded(px(CARD_RADIUS))
        .bg(theme.mockup_surface_raised)
        .border_1()
        .border_color(border_color)
        .pt(theme.space(CARD_PADDING_TOP))
        .px(theme.space(CARD_PADDING_X))
        .pb(theme.space(CARD_PADDING_BOTTOM))
        .child(inner);

    let halo = div()
        .absolute()
        .top(px(-HALO_INSET))
        .bottom(px(-HALO_INSET))
        .left(px(-HALO_INSET))
        .right(px(-HALO_INSET))
        .rounded(px(CARD_RADIUS + HALO_INSET))
        .shadow(glow_crisp_shadow_stack(accent));

    let halo = if reduced {
        halo.opacity(rest_opacity).into_any_element()
    } else if bloom_generation == 0 {
        let scale = rest_opacity / HALO_STATIC_OPACITY;
        halo.with_animation(
            "glow-entrance",
            Animation::new(std::time::Duration::from_millis(GLOW_ENTRANCE_DURATION_MS))
                .with_easing(|phase| phase * phase * (3.0 - 2.0 * phase)),
            move |el, phase| el.opacity(glow_entrance_opacity(phase) * scale),
        )
        .into_any_element()
    } else {
        halo.with_animation(
            ("glow-bloom", bloom_generation),
            Animation::new(std::time::Duration::from_millis(420)),
            move |el, phase| {
                let envelope = glow_bloom_envelope(phase);
                el.opacity(rest_opacity + 0.34 * envelope)
            },
        )
        .into_any_element()
    };

    div()
        .relative()
        .w_full()
        .min_w_0()
        .on_children_prepainted(|children, _window, cx| {
            if let Some(probe) = cx.try_global::<GlowCardProbe>() {
                if let (Some(&halo), Some(&card)) = (children.first(), children.get(1)) {
                    probe.0.lock().unwrap().push(GlowCardPaint { card, halo });
                }
            }
        })
        .child(halo)
        .child(card)
}

/// Formats the mockup context-bar label: "Context N% full" with an integer
/// percent.
pub fn context_label(fraction: f64) -> String {
    format!("Context {}% full", (fraction * 100.0).round() as i64)
}

/// Session-only context bar: 88×4 track (radius 2, `#2a2a2a`) with a band
/// colored fill and the 13px `#9a9a9a` "Context N% full" label, 560px wide
/// with 6px left padding.
pub fn context_bar(fraction: f64, band: GaugeThreshold, theme: &HermesTheme) -> Div {
    let fill = fraction.clamp(0.0, 1.0) as f32;
    let fill_color = match band {
        GaugeThreshold::Normal => crate::theme::PILL_TEXT_COLOR,
        GaugeThreshold::Warning => theme.warning_amber(),
        GaugeThreshold::Critical => theme.rose_fg(),
    };
    div()
        .w_full()
        .max_w(px(CONTEXT_BAR_WIDTH))
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(CONTEXT_GAP))
        .pl(theme.space(CONTEXT_PADDING_LEFT))
        .text_size(theme.font(CONTEXT_LABEL_SIZE))
        .text_color(theme.mockup_text_muted)
        .child(
            div()
                .w(px(CONTEXT_TRACK_WIDTH))
                .h(px(CONTEXT_TRACK_HEIGHT))
                .rounded(px(CONTEXT_TRACK_RADIUS))
                .bg(theme.mockup_track)
                .child(
                    div()
                        .h_full()
                        .w(relative(fill))
                        .rounded(px(CONTEXT_TRACK_RADIUS))
                        .bg(fill_color),
                ),
        )
        .child(context_label(fraction))
}

/// Converts an Rgba to an Hsla with the given alpha (for borders/shadows).
fn rgba_to_hsla(c: Rgba, alpha: f32) -> Hsla {
    let hsla: Hsla = c.into();
    hsla.alpha(alpha)
}

// Directly mirrors Hermes Desktop composer (`app/chat/composer/`):
// - Key shortcuts: Enter to submit, Shift+Enter for newline, Cmd+Enter forced submit
// - Integrated `TokenGaugeWidget` tracking context usage
// - Integrated `ModelSelectorPill`
// (Rendering now lives in `ChatView::render_composer`; this struct holds the
// shared composer state.)

use crate::ui::model_pill::ModelSelectorPill;

/// Prompt composer state shared by the Home and Session screens.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptComposer {
    /// Currently buffered prompt input text.
    pub input_text: String,
    /// Placeholder display text when buffer is empty.
    pub placeholder: String,
    /// Context token gauge tracking session capacity.
    pub token_gauge: TokenGaugeWidget,
    /// Model selector pill button.
    pub model_pill: ModelSelectorPill,
    /// Whether the agent is currently streaming generation.
    pub is_streaming: bool,
}

impl Default for PromptComposer {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptComposer {
    pub fn new() -> Self {
        Self {
            input_text: String::new(),
            placeholder: "Describe what to build or fix".to_string(),
            token_gauge: TokenGaugeWidget::default(),
            model_pill: ModelSelectorPill::default(),
            is_streaming: false,
        }
    }

    pub fn with_tokens(mut self, current: usize, max: usize) -> Self {
        self.token_gauge.set_tokens(current, max);
        self
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.input_text = text.into();
    }

    pub fn append_text(&mut self, chunk: &str) {
        self.input_text.push_str(chunk);
    }

    pub fn clear(&mut self) {
        self.input_text.clear();
    }

    pub fn set_streaming(&mut self, streaming: bool) {
        self.is_streaming = streaming;
    }

    pub fn can_send(&self) -> bool {
        !self.input_text.trim().is_empty() && !self.is_streaming
    }
}

#[cfg(test)]
mod planning_tests {
    use super::{matching_slash_commands, parse_slash_dispatch, SlashDispatch};
    use hex_protocol::models::SessionMode;

    #[test]
    fn slash_autocomplete_matches_planning_commands() {
        let names: Vec<_> = matching_slash_commands("/")
            .into_iter()
            .map(|command| command.name)
            .collect();
        assert_eq!(
            names,
            vec!["/plan", "/mode", "/config", "/agent", "/code", "/chat"]
        );
        assert_eq!(matching_slash_commands("/pl")[0].name, "/plan");
        assert!(matching_slash_commands("/plan ").is_empty());
        assert!(matching_slash_commands("plan").is_empty());
    }

    #[test]
    fn slash_dispatch_switches_modes_and_preserves_goals() {
        assert_eq!(
            parse_slash_dispatch("/plan split the parser"),
            Some(SlashDispatch::SetMode {
                mode: SessionMode::Plan,
                goal: "split the parser".to_string(),
            })
        );
        assert_eq!(
            parse_slash_dispatch("/agent fix the bug"),
            Some(SlashDispatch::SetMode {
                mode: SessionMode::Agent,
                goal: "fix the bug".to_string(),
            })
        );
        assert_eq!(
            parse_slash_dispatch("/code update tests"),
            Some(SlashDispatch::SetMode {
                mode: SessionMode::Code,
                goal: "update tests".to_string(),
            })
        );
        assert_eq!(
            parse_slash_dispatch("/chat explain fourier transforms"),
            Some(SlashDispatch::SetMode {
                mode: SessionMode::Chat,
                goal: "explain fourier transforms".to_string(),
            })
        );
    }

    #[test]
    fn mode_slash_cycles_or_selects_a_valid_mode() {
        assert_eq!(
            parse_slash_dispatch("/mode"),
            Some(SlashDispatch::CycleMode)
        );
        assert_eq!(
            parse_slash_dispatch("/MODE ask"),
            Some(SlashDispatch::SetMode {
                mode: SessionMode::Plan,
                goal: String::new(),
            })
        );
        assert_eq!(
            parse_slash_dispatch("/mode turbo"),
            Some(SlashDispatch::InvalidMode("turbo".to_string()))
        );
        assert_eq!(parse_slash_dispatch("/unknown"), None);
    }

    #[test]
    fn config_slash_dispatch_parses_id_and_value() {
        assert_eq!(
            parse_slash_dispatch("/config model=claude-3-7-sonnet"),
            Some(SlashDispatch::SetConfigOption {
                config_id: "model".to_string(),
                value: "claude-3-7-sonnet".to_string(),
            })
        );
        assert_eq!(
            parse_slash_dispatch("/config"),
            Some(SlashDispatch::InvalidConfigOption(
                "Use /config <id>=<value>".to_string(),
            ))
        );
        assert_eq!(
            parse_slash_dispatch("/config model="),
            Some(SlashDispatch::InvalidConfigOption(
                "Use /config <id>=<value>".to_string(),
            ))
        );
    }
}

#[cfg(test)]
mod glow_tests {
    use super::{
        breathe_easing, context_label, glow_alpha, glow_bloom_envelope, glow_entrance_opacity,
        glow_gradient_stops, glow_shadow_stack, glow_shadow_stack_bloom, GLOW_BLOOM_DURATION_MS,
        GLOW_END_ALPHA, GLOW_ENTRANCE_DURATION_MS, GLOW_MAX_ALPHA, GLOW_MIN_ALPHA,
        GLOW_START_ALPHA, HALO_BLUR, HALO_STATIC_OPACITY,
    };

    #[test]
    fn test_glow_alpha_pulsates_between_bounds() {
        let a0 = glow_alpha(0.0);
        let a_peak = glow_alpha(0.5);
        let a_end = glow_alpha(1.0);
        assert!((a0 - GLOW_MIN_ALPHA).abs() < 1e-4);
        assert!((a_peak - GLOW_MAX_ALPHA).abs() < 1e-4);
        assert!((a_end - GLOW_MIN_ALPHA).abs() < 1e-4);
        assert!(a_peak > a0);
    }

    #[test]
    fn test_breathe_easing_is_smooth_and_bounded() {
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let e = breathe_easing(t);
            assert!((0.0..=1.0).contains(&e));
        }
        // Monotonic on the inhale leg.
        assert!(breathe_easing(0.1) < breathe_easing(0.2));
    }

    #[test]
    fn test_glow_entrance_is_finite_and_monotonic() {
        const { assert!(GLOW_ENTRANCE_DURATION_MS <= 1_000) };
        assert!((glow_entrance_opacity(0.0) - GLOW_MIN_ALPHA).abs() < 1e-4);
        assert!((glow_entrance_opacity(1.0) - HALO_STATIC_OPACITY).abs() < 1e-4);
        for i in 0..=100 {
            let phase = i as f32 / 100.0;
            let next = (i + 1) as f32 / 100.0;
            if HALO_STATIC_OPACITY >= GLOW_MIN_ALPHA {
                assert!(glow_entrance_opacity(phase) <= glow_entrance_opacity(next));
            } else {
                assert!(glow_entrance_opacity(phase) >= glow_entrance_opacity(next));
            }
        }
    }

    #[test]
    fn test_glow_gradient_stops_match_mockup() {
        let accent = gpui::rgb(0x7aa7ff);
        let (start, end) = glow_gradient_stops(accent);
        assert!((start.a - GLOW_START_ALPHA).abs() < 1e-4);
        assert!((end.a - GLOW_END_ALPHA).abs() < 1e-4);
        let start_rgb: gpui::Rgba = gpui::Rgba::from(start);
        assert_eq!((start_rgb.r * 255.0).round() as u8, 0x7a);
    }

    #[test]
    fn test_glow_shadow_stack_is_stacked_blur_16() {
        let accent = gpui::rgb(0x7aa7ff);
        let shadows = glow_shadow_stack(accent);
        assert_eq!(shadows.len(), 2);
        for shadow in &shadows {
            assert_eq!(shadow.blur_radius, gpui::px(HALO_BLUR));
            assert_eq!(shadow.offset.x, gpui::px(0.0));
            assert_eq!(shadow.offset.y, gpui::px(0.0));
        }
        assert_eq!(shadows[0].spread_radius, gpui::px(0.0));
        assert_eq!(shadows[1].spread_radius, gpui::px(6.0));
        assert!(shadows[0].color.a > shadows[1].color.a);
    }

    #[test]
    fn test_context_label_formats_integer_percent() {
        assert_eq!(context_label(0.38), "Context 38% full");
        assert_eq!(context_label(0.0), "Context 0% full");
        assert_eq!(context_label(1.0), "Context 100% full");
        assert_eq!(context_label(0.376), "Context 38% full");
    }

    #[test]
    fn test_glow_bloom_envelope_rises_and_settles_smoothly() {
        assert_eq!(GLOW_BLOOM_DURATION_MS, 900);
        assert!((glow_bloom_envelope(0.0) - 0.0).abs() < 1e-5);
        assert!((glow_bloom_envelope(0.28) - 1.0).abs() < 1e-5);
        assert!((glow_bloom_envelope(1.0) - 0.0).abs() < 1e-5);
        assert!(glow_bloom_envelope(0.14) < glow_bloom_envelope(0.28));
        assert!(glow_bloom_envelope(0.60) > glow_bloom_envelope(0.90));

        let shadows = glow_shadow_stack_bloom(gpui::rgb(0x7aa7ff), 1.0);
        assert_eq!(shadows.len(), 2);
        assert!(shadows[0].blur_radius > gpui::px(HALO_BLUR));
    }
}
