//! Two-tier physics and ambient motion engine for HEX Desktop.
//!
//! - **Tier A ([`spring_easing`], [`breathe_opacity`], [`pulse_opacity`], [`spinner_frame`]):**
//!   Fire-and-forget monotonic spring step responses and periodic mockup curves driven by GPUI's `AnimationElement`.
//! - **Tier B ([`MotionSystem`], [`Spring`], [`RevealMotion`], [`ControlMotion`]):**
//!   Interruptible symplectic-Euler spring simulation keyed by [`SpringKey`] with
//!   velocity preservation across mid-flight reversals and zero idle frame churn.
//! - **Policy ([`MotionPolicy`], [`MotionPreference`], [`reduced_motion`]):**
//!   Centralized reduced-motion enforcement across spatial and opacity channels.

mod ambient;
mod interaction;
mod lerp;
mod presets;
mod reduced;
mod spring;
mod system;

pub use ambient::{
    blink_visible, breathe_opacity, cubic_bezier, pulse_opacity, rise_progress, spinner_frame,
    BLINK_ON_FRACTION, BLINK_PERIOD, BREATHE_MAX, BREATHE_MIN, BREATHE_PERIOD, PULSE_MIN,
    PULSE_PERIOD, RISE_DURATION, SPINNER_FRAMES, SPIN_PERIOD,
};
pub use interaction::{
    hover_feedback, press_feedback, slot, ControlMotion, ControlValues, RevealMotion, RevealValues,
    CONTROL_PRESS_OFFSET, CONTROL_PRESS_OPACITY, REVEAL_RISE,
};
pub use lerp::{lerp, lerp_hsla, lerp_px};
pub use presets::{spring_easing, spring_step, SpringPreset, BOUNCY, SMOOTH, SNAPPY};
pub use reduced::{
    reduced_motion, MotionKind, MotionLevel, MotionPolicy, MotionPreference, REDUCED_OPACITY_FADE,
    SUBTLE_DURATION_SCALE,
};
pub use spring::{Spring, SETTLE_POSITION_EPSILON, SETTLE_VELOCITY_EPSILON};
pub use system::{ambient_allowed, MotionSystem, SpringKey};
