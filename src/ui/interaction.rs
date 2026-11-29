//! Reusable interaction state specification across all HEX Desktop control classes.
//!
//! Defines a uniform visual contract (`hover`, `press`, `focus`, `disabled`,
//! `loading`, `success`, `error`, `selected`) parameterized by [`ControlClass`]
//! so controls stay restrained and consistent across all three theme presets.

use gpui::*;

use crate::theme::{HermesTheme, RadiusTokens};

/// High-level surface family determining default radius and elevation treatment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlClass {
    /// Inline buttons, chips, and icon actions (`6px` radius).
    Control,
    /// Full-width list, navigation, and session rows (`10px` radius).
    Row,
    /// Structured containers, modals, tool/approval/planning cards (`14px` radius).
    Panel,
    /// Prompt composer card (`18px` radius).
    Composer,
}

impl ControlClass {
    pub const fn radius(self) -> f32 {
        match self {
            Self::Control => RadiusTokens::CONTROL,
            Self::Row => RadiusTokens::ROW,
            Self::Panel => RadiusTokens::PANEL,
            Self::Composer => RadiusTokens::COMPOSER,
        }
    }
}

/// Standardized interactive states supported by HEX Desktop controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlState {
    #[default]
    Rest,
    Hover,
    Press,
    Focus,
    Disabled,
    Loading,
    Success,
    Error,
    Selected,
}

impl ControlState {
    pub const ALL: [Self; 9] = [
        Self::Rest,
        Self::Hover,
        Self::Press,
        Self::Focus,
        Self::Disabled,
        Self::Loading,
        Self::Success,
        Self::Error,
        Self::Selected,
    ];
}

/// Resolved visual properties for a (`ControlClass`, `ControlState`) pair under a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractionStyle {
    pub bg: Rgba,
    pub border: Rgba,
    pub fg: Rgba,
    pub opacity: f32,
    pub radius: f32,
}

/// Resolves deterministic colors, opacity, and corner radius for a control class & state.
pub fn resolve_style(
    theme: &HermesTheme,
    class: ControlClass,
    state: ControlState,
) -> InteractionStyle {
    let radius = class.radius();
    let transparent = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    let rest_bg = match class {
        ControlClass::Control => theme.mockup_pill,
        ControlClass::Row => transparent,
        ControlClass::Panel => theme.mockup_surface,
        ControlClass::Composer => theme.mockup_surface_raised,
    };
    let rest_border = match class {
        ControlClass::Control | ControlClass::Row => transparent,
        ControlClass::Panel => theme.mockup_border,
        ControlClass::Composer => theme.mockup_border_strong,
    };

    match state {
        ControlState::Rest => InteractionStyle {
            bg: rest_bg,
            border: rest_border,
            fg: theme.mockup_text,
            opacity: 1.0,
            radius,
        },
        ControlState::Hover => InteractionStyle {
            bg: match class {
                ControlClass::Control => theme.mockup_pill_hover,
                ControlClass::Row => theme.mockup_row_hover,
                ControlClass::Panel | ControlClass::Composer => theme.mockup_hover,
            },
            border: match class {
                ControlClass::Control | ControlClass::Row => theme.mockup_border,
                ControlClass::Panel | ControlClass::Composer => theme.mockup_border_strong,
            },
            fg: theme.mockup_text_bright,
            opacity: 1.0,
            radius,
        },
        ControlState::Press => InteractionStyle {
            bg: theme.mockup_seg_active,
            border: theme.mockup_border_strong,
            fg: theme.mockup_text_bright,
            opacity: 0.92,
            radius,
        },
        ControlState::Focus => InteractionStyle {
            bg: rest_bg,
            border: theme.focus_ring(),
            fg: theme.mockup_text_bright,
            opacity: 1.0,
            radius,
        },
        ControlState::Disabled => InteractionStyle {
            bg: rest_bg,
            border: rest_border,
            fg: theme.mockup_text_dim,
            opacity: 0.45,
            radius,
        },
        ControlState::Loading => InteractionStyle {
            bg: theme.mockup_accent_chip_bg,
            border: theme.mockup_accent_border,
            fg: theme.accent_blue(),
            opacity: 0.92,
            radius,
        },
        ControlState::Success => InteractionStyle {
            bg: theme.sage_bg(),
            border: Rgba {
                a: 0.40,
                ..theme.sage_fg()
            },
            fg: theme.sage_fg(),
            opacity: 1.0,
            radius,
        },
        ControlState::Error => InteractionStyle {
            bg: theme.rose_bg(),
            border: Rgba {
                a: 0.42,
                ..theme.rose_fg()
            },
            fg: theme.rose_fg(),
            opacity: 1.0,
            radius,
        },
        ControlState::Selected => InteractionStyle {
            bg: match class {
                ControlClass::Row => theme.mockup_row_hover,
                _ => theme.mockup_seg_active,
            },
            border: theme.focus_ring(),
            fg: theme.mockup_text_bright,
            opacity: 1.0,
            radius,
        },
    }
}

/// Applies the interaction contract's radius, surface, text color, and hover
/// styling onto a `Div` container.
pub fn styled_control_div(theme: &HermesTheme, class: ControlClass, state: ControlState) -> Div {
    let style = resolve_style(theme, class, state);
    let hover = resolve_style(theme, class, ControlState::Hover);
    let mut el = div()
        .rounded(px(style.radius))
        .bg(style.bg)
        .text_color(style.fg)
        .opacity(style.opacity);
    if style.border.a > 0.0 {
        el = el.border_1().border_color(style.border);
    }
    if !matches!(state, ControlState::Disabled) {
        el = el.hover(move |s| s.bg(hover.bg).text_color(hover.fg));
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemePreset;
    use core::prelude::v1::test;

    #[test]
    fn interaction_spec_covers_all_classes_and_states_across_themes() {
        for preset in ThemePreset::ALL {
            let theme = HermesTheme::configured(preset, Default::default());
            for class in [
                ControlClass::Control,
                ControlClass::Row,
                ControlClass::Panel,
                ControlClass::Composer,
            ] {
                for state in ControlState::ALL {
                    let style = resolve_style(&theme, class, state);
                    assert_eq!(style.radius, class.radius());
                    assert!(style.opacity > 0.0 && style.opacity <= 1.0);
                    if state == ControlState::Disabled {
                        assert!(style.opacity < 0.6);
                    }
                    if state == ControlState::Focus {
                        assert!(style.border.a > 0.4);
                    }
                }
            }
        }
    }
}
