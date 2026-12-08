//! Reduced-motion policy, in-app overrides, and OS accessibility probes.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::presets::SpringPreset;

/// Maximum opacity transition duration permitted when reduced motion is active (`180ms`).
pub const REDUCED_OPACITY_FADE: Duration = Duration::from_millis(180);

/// How much the interface animates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionLevel {
    /// Springs with bounce plus ambient loops (breathing glows, pulsing dots).
    #[default]
    Full,
    /// Shorter, bounce-free transitions and no decorative loops.
    Subtle,
    /// Spatial motion snaps; opacity fades stay short.
    Off,
}

impl MotionLevel {
    /// All selectable levels in display order.
    pub const ALL: [Self; 3] = [Self::Full, Self::Subtle, Self::Off];

    /// Stable serialized identifier.
    pub fn id(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Subtle => "subtle",
            Self::Off => "off",
        }
    }

    /// Parses [`Self::id`].
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.id() == id)
    }

    /// Human-readable label shown in Settings.
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Subtle => "Subtle",
            Self::Off => "Off",
        }
    }

    /// Short description shown in Settings.
    pub fn description(self) -> &'static str {
        match self {
            Self::Full => "Springy transitions and ambient effects.",
            Self::Subtle => "Quick, bounce-free transitions; no ambient effects.",
            Self::Off => "Things appear in place; fades stay short.",
        }
    }
}

/// User motion preference: a level, optionally capped by the OS
/// reduced-motion accessibility setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MotionPreference {
    pub level: MotionLevel,
    /// When the OS asks for reduced motion, use [`MotionLevel::Off`].
    pub follow_system: bool,
}

impl Default for MotionPreference {
    fn default() -> Self {
        Self {
            level: MotionLevel::Full,
            follow_system: true,
        }
    }
}

impl MotionPreference {
    pub const fn new(level: MotionLevel, follow_system: bool) -> Self {
        Self {
            level,
            follow_system,
        }
    }

    /// Effective level given the OS reduced-motion flag.
    pub fn resolve(self, system_reduced: bool) -> MotionLevel {
        if self.follow_system && system_reduced {
            MotionLevel::Off
        } else {
            self.level
        }
    }

    /// Resolved policy given the OS reduced-motion flag.
    pub fn policy(self, system_reduced: bool) -> MotionPolicy {
        MotionPolicy::for_level(self.resolve(system_reduced))
    }

    /// Returns `true` when motion resolves to [`MotionLevel::Off`].
    pub fn is_reduced(self, system_reduced: bool) -> bool {
        self.resolve(system_reduced) == MotionLevel::Off
    }

    /// Reads the current object form or the legacy single value
    /// (`"system"`, `"reduced"`, `"full"`, booleans, `null`).
    pub fn from_json(value: serde_json::Value) -> Result<Self, String> {
        use serde_json::Value;
        match value {
            Value::Null => Ok(Self::default()),
            Value::Bool(true) => Ok(Self::new(MotionLevel::Off, true)),
            Value::Bool(false) => Ok(Self::new(MotionLevel::Full, false)),
            Value::String(id) => match id.as_str() {
                "system" => Ok(Self::new(MotionLevel::Full, true)),
                "reduced" => Ok(Self::new(MotionLevel::Off, true)),
                // The old "full" ignored the OS setting.
                "full" => Ok(Self::new(MotionLevel::Full, false)),
                other => MotionLevel::from_id(other)
                    .map(|level| Self::new(level, true))
                    .ok_or_else(|| format!("unknown motion value {other:?}")),
            },
            Value::Object(map) => {
                let level = match map.get("level") {
                    Some(Value::String(id)) => MotionLevel::from_id(id)
                        .ok_or_else(|| format!("unknown motion level {id:?}"))?,
                    None => MotionLevel::Full,
                    Some(_) => return Err("motion level must be a string".to_string()),
                };
                let follow_system = match map.get("follow_system") {
                    Some(Value::Bool(follow)) => *follow,
                    None => true,
                    Some(_) => return Err("follow_system must be a boolean".to_string()),
                };
                Ok(Self::new(level, follow_system))
            }
            _ => Err("motion must be an object, a level name, or a legacy boolean".to_string()),
        }
    }
}

impl<'de> Deserialize<'de> for MotionPreference {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Self::from_json(value).map_err(serde::de::Error::custom)
    }
}

/// Distinguishes spatial movement (snapped under reduced motion) from opacity crossfades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionKind {
    Spatial,
    Opacity,
}

/// Share of a preset's duration kept under [`MotionLevel::Subtle`].
pub const SUBTLE_DURATION_SCALE: f32 = 0.65;

/// Resolved motion policy applied across `MotionSystem` and Tier A animations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionPolicy {
    level: MotionLevel,
}

impl MotionPolicy {
    /// Creates a policy with reduced motion either enabled ([`MotionLevel::Off`])
    /// or disabled ([`MotionLevel::Full`]).
    pub const fn new(reduced: bool) -> Self {
        Self {
            level: if reduced {
                MotionLevel::Off
            } else {
                MotionLevel::Full
            },
        }
    }

    /// Creates a policy for an explicit level.
    pub const fn for_level(level: MotionLevel) -> Self {
        Self { level }
    }

    /// The resolved motion level.
    pub const fn level(self) -> MotionLevel {
        self.level
    }

    /// Returns `true` when reduced motion is active.
    pub const fn is_reduced(self) -> bool {
        matches!(self.level, MotionLevel::Off)
    }

    /// Whether decorative loops (breathing glows, pulsing dots) may run.
    /// Progress indicators such as spinners are not ambient.
    pub const fn allows_ambient(self) -> bool {
        matches!(self.level, MotionLevel::Full)
    }

    /// Returns `true` when `kind` should snap immediately to its target (`Spatial` when reduced).
    pub const fn snaps(self, kind: MotionKind) -> bool {
        self.is_reduced() && matches!(kind, MotionKind::Spatial)
    }

    /// Clamps `normal` duration to [`REDUCED_OPACITY_FADE`] for opacity transitions when reduced.
    pub fn duration(self, kind: MotionKind, normal: Duration) -> Duration {
        match self.level {
            MotionLevel::Off if kind == MotionKind::Opacity && normal > REDUCED_OPACITY_FADE => {
                REDUCED_OPACITY_FADE
            }
            MotionLevel::Subtle => normal.mul_f32(SUBTLE_DURATION_SCALE),
            _ => normal,
        }
    }

    /// Adapts `normal` to the level: unchanged under Full, shorter and
    /// bounce-free under Subtle, a short critically damped fade for opacity
    /// under Off.
    pub fn preset(self, kind: MotionKind, normal: SpringPreset) -> SpringPreset {
        match self.level {
            MotionLevel::Full => normal,
            MotionLevel::Subtle => SpringPreset::new(normal.duration * SUBTLE_DURATION_SCALE, 0.0),
            MotionLevel::Off if kind == MotionKind::Opacity => SpringPreset::new(
                self.duration(kind, Duration::from_secs_f32(normal.duration))
                    .as_secs_f32(),
                0.0,
            ),
            MotionLevel::Off => normal,
        }
    }
}

/// Probes the host OS reduced-motion accessibility setting (`NSWorkspace` on macOS, `user32` on Windows).
pub fn reduced_motion() -> bool {
    #[cfg(windows)]
    {
        const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
        #[link(name = "user32")]
        extern "system" {
            fn SystemParametersInfoW(
                action: u32,
                uiparam: u32,
                pvparam: *mut core::ffi::c_void,
                winini: u32,
            ) -> i32;
        }
        let mut animations_enabled: i32 = 1;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animations_enabled as *mut i32).cast(),
                0,
            )
        };
        return ok != 0 && animations_enabled == 0;
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion::{BOUNCY, SMOOTH};
    use core::prelude::v1::test;

    #[test]
    fn reduced_policy_snaps_space_but_shortens_opacity() {
        let policy = MotionPolicy::new(true);
        assert!(policy.snaps(MotionKind::Spatial));
        assert!(!policy.snaps(MotionKind::Opacity));
        assert_eq!(
            policy.duration(
                MotionKind::Spatial,
                Duration::from_secs_f32(SMOOTH.duration)
            ),
            Duration::from_secs_f32(SMOOTH.duration)
        );
        assert_eq!(
            policy.duration(
                MotionKind::Opacity,
                Duration::from_secs_f32(BOUNCY.duration)
            ),
            REDUCED_OPACITY_FADE
        );
        assert_eq!(
            policy.preset(MotionKind::Opacity, BOUNCY).duration,
            REDUCED_OPACITY_FADE.as_secs_f32()
        );
        assert_eq!(policy.preset(MotionKind::Opacity, BOUNCY).bounce, 0.0);
    }

    #[test]
    fn full_policy_preserves_presets() {
        let policy = MotionPolicy::new(false);
        assert!(!policy.snaps(MotionKind::Spatial));
        assert_eq!(policy.preset(MotionKind::Opacity, BOUNCY), BOUNCY);
    }

    #[test]
    fn motion_preference_resolves_system_and_overrides() {
        let follow = MotionPreference::new(MotionLevel::Full, true);
        assert!(follow.is_reduced(true));
        assert!(!follow.is_reduced(false));
        assert_eq!(
            MotionPreference::new(MotionLevel::Subtle, true).resolve(false),
            MotionLevel::Subtle
        );
        assert!(MotionPreference::new(MotionLevel::Off, false).is_reduced(false));
        assert!(!MotionPreference::new(MotionLevel::Full, false).is_reduced(true));
    }

    #[test]
    fn legacy_motion_values_migrate() {
        use serde_json::json;
        for (legacy, expected) in [
            (
                json!("system"),
                MotionPreference::new(MotionLevel::Full, true),
            ),
            (
                json!("reduced"),
                MotionPreference::new(MotionLevel::Off, true),
            ),
            (
                json!("full"),
                MotionPreference::new(MotionLevel::Full, false),
            ),
            (json!(true), MotionPreference::new(MotionLevel::Off, true)),
            (
                json!(false),
                MotionPreference::new(MotionLevel::Full, false),
            ),
            (json!(null), MotionPreference::default()),
            (
                json!({"level": "subtle", "follow_system": false}),
                MotionPreference::new(MotionLevel::Subtle, false),
            ),
        ] {
            assert_eq!(MotionPreference::from_json(legacy).unwrap(), expected);
        }
        let saved =
            serde_json::to_value(MotionPreference::new(MotionLevel::Subtle, false)).unwrap();
        assert_eq!(saved, json!({"level": "subtle", "follow_system": false}));
    }

    #[test]
    fn subtle_policy_shortens_and_drops_bounce() {
        let policy = MotionPolicy::for_level(MotionLevel::Subtle);
        assert!(!policy.is_reduced());
        assert!(!policy.allows_ambient());
        assert!(!policy.snaps(MotionKind::Spatial));
        let preset = policy.preset(MotionKind::Spatial, BOUNCY);
        assert_eq!(preset.bounce, 0.0);
        assert!(preset.duration < BOUNCY.duration);
        assert!(MotionPolicy::for_level(MotionLevel::Full).allows_ambient());
    }

    #[test]
    fn reduced_motion_probe_does_not_panic() {
        let _ = reduced_motion();
    }
}
