//! High-level spring interaction helpers for disclosures and interactive controls.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui::{div, px, App, Div, EntityId, Hsla, InteractiveElement, MouseButton, ParentElement, Styled, Window};

use super::lerp::lerp_hsla;
use super::system::{MotionSystem, SpringKey};
use super::SMOOTH;

/// Vertical reveal travel (`8px`) applied to expanding disclosures and attachment chips.
pub const REVEAL_RISE: f32 = 8.0;
/// Downward offset (`1px`) applied while a control is pressed.
pub const CONTROL_PRESS_OFFSET: f32 = 1.0;
/// Opacity attenuation applied while a control is pressed (`18%`).
pub const CONTROL_PRESS_OPACITY: f32 = 0.18;

/// Hashes a dynamic surface identity string into a stable `SpringKey` slot ID.
pub fn slot(identity: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    identity.hash(&mut hasher);
    hasher.finish()
}

/// Paired spatial and opacity springs driving collapsible reveals and session transitions.
#[derive(Clone, Copy, Debug)]
pub struct RevealMotion {
    /// Spring controlling vertical offset / collapse progress.
    pub spatial: SpringKey,
    /// Spring controlling alpha fade progress.
    pub opacity: SpringKey,
}

impl RevealMotion {
    /// Creates a reveal pair scoped to `owner`, `namespace`, and unique `identity`.
    pub fn for_identity(owner: EntityId, namespace: &'static str, identity: &str) -> Self {
        let slot = slot(&format!("{namespace}:{identity}"));
        Self {
            spatial: SpringKey::for_slot(owner, "reveal_spatial", slot),
            opacity: SpringKey::for_slot(owner, "reveal_opacity", slot),
        }
    }

    /// Initializes missing reveal springs to `target` without animating.
    pub fn ensure(&self, window: &mut Window, cx: &mut App, target: f32) {
        if !MotionSystem::has(cx, self.spatial) {
            MotionSystem::snap(window, cx, self.spatial, target, SMOOTH);
        }
        if !MotionSystem::has(cx, self.opacity) {
            MotionSystem::snap(window, cx, self.opacity, target, SMOOTH);
        }
    }

    /// Animates the surface into view (`0.0 -> 1.0`) using `SMOOTH`.
    pub fn enter(&self, window: &mut Window, cx: &mut App) {
        if !MotionSystem::has(cx, self.spatial) || !MotionSystem::has(cx, self.opacity) {
            MotionSystem::snap(window, cx, self.spatial, 0.0, SMOOTH);
            MotionSystem::snap(window, cx, self.opacity, 0.0, SMOOTH);
        }
        MotionSystem::set_target(window, cx, self.spatial, 1.0, SMOOTH);
        MotionSystem::set_opacity_target(window, cx, self.opacity, 1.0, SMOOTH);
    }

    /// Animates the surface out of view (`1.0 -> 0.0`) using `SMOOTH`.
    pub fn exit(&self, window: &mut Window, cx: &mut App) {
        if !MotionSystem::has(cx, self.spatial) || !MotionSystem::has(cx, self.opacity) {
            MotionSystem::snap(window, cx, self.spatial, 1.0, SMOOTH);
            MotionSystem::snap(window, cx, self.opacity, 1.0, SMOOTH);
        }
        MotionSystem::set_target(window, cx, self.spatial, 0.0, SMOOTH);
        MotionSystem::set_opacity_target(window, cx, self.opacity, 0.0, SMOOTH);
    }

    /// Retargets the reveal toward `expanded` (`true -> 1.0`, `false -> 0.0`).
    pub fn set(&self, window: &mut Window, cx: &mut App, expanded: bool) {
        self.ensure(window, cx, f32::from(expanded));
        let target = f32::from(expanded);
        MotionSystem::set_target(window, cx, self.spatial, target, SMOOTH);
        MotionSystem::set_opacity_target(window, cx, self.opacity, target, SMOOTH);
    }

    /// Samples current spatial and opacity progress from `MotionSystem`.
    pub fn values(&self, cx: &App) -> RevealValues {
        RevealValues {
            spatial: MotionSystem::value_or(cx, self.spatial, 0.0),
            opacity: MotionSystem::value_or(cx, self.opacity, 0.0),
            measured_height: MotionSystem::measured_height(cx, self.spatial),
        }
    }

    /// Wraps a collapsible body so both opening and closing smoothly animate
    /// height (`0 <-> measured_height`) and opacity (`0 <-> 1`) symmetrically.
    pub fn collapsible(&self, body: impl gpui::IntoElement, values: RevealValues) -> Div {
        let key = self.spatial;
        let spatial = values.spatial.clamp(0.0, 1.0);
        let opacity = values.opacity.clamp(0.0, 1.0);
        let inner = div()
            .w_full()
            .min_w_0()
            .flex_none()
            .on_children_prepainted(move |children, _window, cx| {
                if spatial >= 0.98 {
                    if let Some(child) = children.first() {
                        let h = f32::from(child.size.height);
                        if h > 0.0 {
                            MotionSystem::set_measured_height(cx, key, h);
                        }
                    }
                }
            })
            .child(body);
        let mut clip = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .opacity(opacity);
        if let Some(h) = values.measured_height {
            if spatial < 0.999 {
                clip = clip.h(px((h * spatial).max(0.0)));
            }
        } else {
            clip = clip.mt(px(REVEAL_RISE * (1.0 - spatial)));
        }
        clip.child(inner)
    }

    /// Unregisters both reveal springs when the associated item is removed.
    pub fn remove(&self, cx: &mut App) {
        MotionSystem::remove(cx, self.spatial);
        MotionSystem::remove(cx, self.opacity);
    }
}

/// Instantaneous sampled reveal state for rendering a collapsible or transitioning element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevealValues {
    pub spatial: f32,
    pub opacity: f32,
    pub measured_height: Option<f32>,
}

impl RevealValues {
    /// Returns `true` while either spatial or opacity progress remains non-zero.
    pub fn is_visible(self) -> bool {
        self.spatial.abs() > 1e-4 || self.opacity.abs() > 1e-4
    }

    /// Applies interpolated opacity and `8px` vertical rise onto `element`.
    pub fn apply<T: Styled>(self, element: T) -> T {
        let spatial = self.spatial.clamp(0.0, 1.0);
        element
            .opacity(self.opacity.clamp(0.0, 1.0))
            .mt(px(REVEAL_RISE * (1.0 - spatial)))
    }
}

/// Paired press and hover springs (`SNAPPY`) for buttons, pills, and chips.
#[derive(Clone, Copy, Debug)]
pub struct ControlMotion {
    /// Spring tracking pointer press depression (`0.0 -> 1.0`).
    pub press: SpringKey,
    /// Spring tracking pointer hover tint (`0.0 -> 1.0`).
    pub hover: SpringKey,
}

impl ControlMotion {
    /// Creates press and hover springs scoped to `owner`, `namespace`, and `identity`.
    pub fn for_identity(owner: EntityId, namespace: &'static str, identity: &str) -> Self {
        let slot = slot(&format!("{namespace}:{identity}"));
        Self {
            press: SpringKey::for_slot(owner, "control_press", slot),
            hover: SpringKey::for_slot(owner, "control_hover", slot),
        }
    }

    /// Retargets the press spring on mouse down/up.
    pub fn set_pressed(&self, window: &mut Window, cx: &mut App, pressed: bool) {
        MotionSystem::set_target(window, cx, self.press, f32::from(pressed), super::SNAPPY);
    }

    /// Retargets the hover spring on pointer enter/leave.
    pub fn set_hovered(&self, window: &mut Window, cx: &mut App, hovered: bool) {
        MotionSystem::set_target(window, cx, self.hover, f32::from(hovered), super::SNAPPY);
    }

    /// Samples current press and hover spring values.
    pub fn values(&self, cx: &App) -> ControlValues {
        ControlValues {
            press: MotionSystem::value_or(cx, self.press, 0.0),
            hover: MotionSystem::value_or(cx, self.hover, 0.0),
        }
    }
}

/// Sampled press and hover progress for an interactive control.
#[derive(Clone, Copy, Debug)]
pub struct ControlValues {
    pub press: f32,
    pub hover: f32,
}

impl ControlValues {
    /// Applies `1px` downward compression and opacity reduction while pressed.
    pub fn apply_press<T: Styled>(self, element: T) -> T {
        let press = self.press.clamp(0.0, 1.0);
        element
            .mt(px(CONTROL_PRESS_OFFSET * press))
            .opacity(1.0 - CONTROL_PRESS_OPACITY * press)
    }

    /// Interpolates between `base` and `hover` colors using the active hover spring.
    pub fn color(self, base: Hsla, hover: Hsla) -> Hsla {
        lerp_hsla(base, hover, self.hover.clamp(0.0, 1.0))
    }
}

/// Attaches `SNAPPY` tactile press feedback (`on_mouse_down` / `up` / `up_out`) to `button`.
pub fn press_feedback<T: InteractiveElement + Styled>(
    button: T,
    control: ControlMotion,
    cx: &App,
) -> T {
    control
        .values(cx)
        .apply_press(button)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            control.set_pressed(window, cx, true);
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            control.set_pressed(window, cx, false);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
            control.set_pressed(window, cx, false);
        })
}

/// Attaches `SNAPPY` hover state tracking (`on_hover`) to `button`.
pub fn hover_feedback<T: gpui::StatefulInteractiveElement>(button: T, control: ControlMotion) -> T {
    button.on_hover(move |hovered, window, cx| {
        control.set_hovered(window, cx, *hovered);
    })
}

#[cfg(test)]
mod tests {
    use super::super::reduced::MotionPolicy;
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn dynamic_slots_are_stable_and_distinct() {
        assert_eq!(slot("call_1:input"), slot("call_1:input"));
        assert_ne!(slot("call_1:input"), slot("call_1:output"));
        assert_ne!(slot("/tmp/a.txt"), slot("/tmp/b.txt"));
    }

    #[gpui::test]
    fn reduced_reveal_snaps_space_and_fades_opacity(cx: &mut gpui::TestAppContext) {
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
        let (entity, vc) = cx.add_window_view(|_, _| gpui::Empty);
        let owner = entity.entity_id();
        let reveal = RevealMotion::for_identity(owner, "test_reveal", "row");
        let control = ControlMotion::for_identity(owner, "test_control", "send");

        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            reveal.ensure(window, app, 0.0);
            assert!(MotionSystem::has(app, reveal.spatial));
            assert!(MotionSystem::policy(app).is_reduced());
            assert!(!app.global::<MotionSystem>().driver_active(window_id));

            reveal.enter(window, app);
            assert_eq!(reveal.values(app).spatial, 1.0);
            assert_eq!(reveal.values(app).opacity, 0.0);
            assert!(app.global::<MotionSystem>().driver_active(window_id));
            for _ in 0..600 {
                app.global_mut::<MotionSystem>()
                    .tick(window_id, std::time::Duration::from_millis(16));
            }
            assert_eq!(reveal.values(app).opacity, 1.0);
            assert!(!app.global::<MotionSystem>().driver_active(window_id));

            control.set_pressed(window, app, true);
            assert_eq!(control.values(app).press, 1.0);
            assert!(!app.global::<MotionSystem>().driver_active(window_id));

            reveal.exit(window, app);
            assert_eq!(reveal.values(app).spatial, 0.0);
            assert_eq!(reveal.values(app).opacity, 1.0);
            for _ in 0..600 {
                app.global_mut::<MotionSystem>()
                    .tick(window_id, std::time::Duration::from_millis(16));
            }
            assert_eq!(reveal.values(app).opacity, 0.0);
            assert!(!app.global::<MotionSystem>().driver_active(window_id));
        });
    }
}
