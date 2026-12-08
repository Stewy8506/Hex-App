//! Moving-ball preview for the Motion setting. Each level drives the ball
//! with the same spring the app uses for that level, so the preview cannot
//! drift from real behaviour. It plays once per replay and never loops.

use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::motion::{
    spring_step, MotionKind, MotionLevel, MotionPolicy, BOUNCY, REDUCED_OPACITY_FADE,
};

const TRACK_WIDTH: f32 = 128.0;
const TRACK_HEIGHT: f32 = 26.0;
const BALL_SIZE: f32 = 14.0;
/// Inset from the track ends; leaves room for Full's overshoot.
const TRACK_PAD: f32 = 8.0;

/// The spring a level applies to an expressive transition.
fn level_preset(level: MotionLevel) -> crate::ui::motion::SpringPreset {
    MotionPolicy::for_level(level).preset(MotionKind::Spatial, BOUNCY)
}

/// How long one run lasts: long enough for the spring to settle.
pub(super) fn run_duration(level: MotionLevel) -> Duration {
    match level {
        MotionLevel::Off => REDUCED_OPACITY_FADE,
        _ => Duration::from_secs_f32(level_preset(level).duration * 1.6),
    }
}

/// Ball travel (0 = start, 1 = end, may overshoot) and opacity at `progress`
/// through a run.
pub(super) fn ball_state(level: MotionLevel, progress: f32) -> (f32, f32) {
    match level {
        // Off: the ball is already at the end and fades in.
        MotionLevel::Off => (1.0, progress.clamp(0.0, 1.0)),
        _ => {
            let elapsed = progress.clamp(0.0, 1.0) * run_duration(level).as_secs_f32();
            (spring_step(level_preset(level), elapsed), 1.0)
        }
    }
}

/// The preview track. `run` counts replays: 0 shows the ball at rest, and
/// each later run travels to the opposite end.
pub(super) fn render_motion_preview(
    level: MotionLevel,
    run: u64,
    busy: bool,
    theme: &HermesTheme,
    on_replay: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let travel = TRACK_WIDTH - BALL_SIZE - TRACK_PAD * 2.0;
    let forward = run % 2 == 1;
    // Where a run starts and ends, as a share of the travel.
    let (from, to) = if forward { (0.0, 1.0) } else { (1.0, 0.0) };
    let ball = div()
        .absolute()
        .top(px((TRACK_HEIGHT - BALL_SIZE) / 2.0 - 1.0))
        .size(px(BALL_SIZE))
        .rounded_full()
        .bg(theme.accent_blue);

    let ball: AnyElement = if run == 0 {
        ball.left(px(TRACK_PAD)).into_any_element()
    } else {
        ball.with_animation(
            ElementId::Name(SharedString::from(format!(
                "settings_motion_preview_{}_{run}",
                level.id()
            ))),
            Animation::new(run_duration(level)),
            move |el, progress| {
                let (x, opacity) = ball_state(level, progress);
                let share = from + (to - from) * x;
                el.left(px(TRACK_PAD + travel * share)).opacity(opacity)
            },
        )
        .into_any_element()
    };

    div()
        .id("settings_motion_preview")
        .debug_selector(|| "settings_motion_preview".to_string())
        .relative()
        .flex_shrink_0()
        .w(px(TRACK_WIDTH))
        .h(px(TRACK_HEIGHT))
        .rounded_full()
        .bg(theme.mockup_canvas)
        .border_1()
        .border_color(theme.mockup_border)
        .overflow_hidden()
        .tooltip(crate::ui::pill::text_tooltip("Replay preview".to_string()))
        .when(!busy, |this| {
            this.cursor_pointer()
                .hover(|s| s.border_color(theme.mockup_border_strong))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    on_replay(event, window, cx)
                })
        })
        .child(ball)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn path(level: MotionLevel) -> Vec<f32> {
        (0..=20)
            .map(|step| ball_state(level, step as f32 / 20.0).0)
            .collect()
    }

    #[test]
    fn each_level_moves_the_ball_differently() {
        let full = path(MotionLevel::Full);
        let subtle = path(MotionLevel::Subtle);
        let off = path(MotionLevel::Off);

        // Full overshoots its target before settling; Subtle never does.
        assert!(full.iter().any(|x| *x > 1.01));
        assert!(subtle.iter().all(|x| *x <= 1.0 + 1e-4));
        // Subtle is quicker than Full.
        assert!(run_duration(MotionLevel::Subtle) < run_duration(MotionLevel::Full));
        // Off does not travel at all: it is already at the end.
        assert!(off.iter().all(|x| (*x - 1.0).abs() < f32::EPSILON));
        // Every level comes to rest at the end.
        for level in MotionLevel::ALL {
            assert!((ball_state(level, 1.0).0 - 1.0).abs() < 0.02, "{level:?}");
        }
    }
}
