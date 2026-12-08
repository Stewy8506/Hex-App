//! HEX Desktop design tokens (docs/design/mockups-desktop) & typography.
//!
//! Canonical palette is the mockup token language (plan P0/P6); the semantic
//! accent/diff tints below are shared with it:
//! - Canvas: `#141414`, Body: `#141414`, Sidebar: `#1c1c1c`, Surface: `#171717`
//! - Raised surface: `#1f1f1f`
//! - Hover: `#1e1e1e`, Chip: `#1d1d1d`, Borders: `#222222` / `#262626`
//! - Text: `#e6e6e6` / bright `#f2f2f2` / muted `#9a9a9a` / dim `#888888`
//! - Electric Blue Accent: `#7aa7ff`
//! - Sage Green / Addition FG: `#8fbf93`
//! - Sage Tint / Addition BG: `rgba(0x8fbf93, 0.12)` (#171f18)
//! - Rose Red / Deletion FG: `#c98b8b`
//! - Rose Tint / Deletion BG: `rgba(0xc98b8b, 0.10)` (#1c1616)
//! - Warning Amber: `#f59e0b`

use gpui::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    #[default]
    Hermes,
    Midnight,
    Mono,
    Forest,
    Ember,
    Rose,
    Ocean,
    Dusk,
}

impl ThemePreset {
    pub const ALL: [Self; 8] = [
        Self::Hermes,
        Self::Midnight,
        Self::Mono,
        Self::Forest,
        Self::Ember,
        Self::Rose,
        Self::Ocean,
        Self::Dusk,
    ];

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Hermes => "hermes",
            Self::Midnight => "midnight",
            Self::Mono => "mono",
            Self::Forest => "forest",
            Self::Ember => "ember",
            Self::Rose => "rose",
            Self::Ocean => "ocean",
            Self::Dusk => "dusk",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hermes => "Hermes",
            Self::Midnight => "Midnight",
            Self::Mono => "Mono",
            Self::Forest => "Forest",
            Self::Ember => "Ember",
            Self::Rose => "Rosé",
            Self::Ocean => "Ocean",
            Self::Dusk => "Dusk",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Hermes => "The canonical graphite palette with electric-blue accents.",
            Self::Midnight => "Cool blue-violet surfaces for low-light work.",
            Self::Mono => "A restrained grayscale palette with stronger contrast.",
            Self::Forest => "Deep green-tinted surfaces with a soft sage accent.",
            Self::Ember => "Warm brown-black surfaces with an amber accent.",
            Self::Rose => "Plum-tinted surfaces with a rosé pink accent.",
            Self::Ocean => "Blue-green surfaces with a calm teal accent.",
            Self::Dusk => "Violet-tinted surfaces with a lavender accent.",
        }
    }

    pub fn apply(self, theme: &mut HermesTheme) {
        match self {
            Self::Hermes => {}
            Self::Midnight => {
                theme.accent_blue = rgb(0x8ab4ff);
                theme.mockup_canvas = rgb(0x10141c);
                theme.mockup_body = rgb(0x080b12);
                theme.mockup_sidebar = rgb(0x0d121b);
                theme.mockup_surface = rgb(0x151c28);
                theme.mockup_surface_raised = rgb(0x1b2534);
                theme.mockup_hover = rgb(0x1d2735);
                theme.mockup_chip = rgb(0x1a2330);
                theme.mockup_border = rgb(0x273346);
                theme.mockup_border_strong = rgb(0x33445c);
                theme.mockup_text = rgb(0xe7edf7);
                theme.mockup_text_bright = rgb(0xf7f9fc);
                theme.mockup_text_muted = rgb(0xa3b1c5);
                theme.mockup_text_dim = rgb(0x7f8da3);
                theme.mockup_row_hover = rgb(0x182130);
                theme.mockup_pill = rgb(0x1c2635);
                theme.mockup_pill_hover = rgb(0x29374a);
                theme.mockup_dock = rgb(0x121925);
                theme.mockup_dock_border = rgb(0x263349);
                theme.mockup_seg_active = rgb(0x223047);
                theme.mockup_track = rgb(0x2b3a50);
                theme.mockup_session_inactive = rgb(0xc3cede);
                theme.mockup_text_base = rgb(0xdbe4f1);
                theme.mockup_inline_code_bg = rgb(0x202b3b);
                theme.mockup_accent_border = rgba(0x8ab4ff4d);
                theme.mockup_accent_chip_bg = rgba(0x8ab4ff24);
                theme.focus_ring = rgba(0x8ab4ff8c);
            }
            Self::Mono => {
                theme.accent_blue = rgb(0xd4d4d4);
                theme.mockup_canvas = rgb(0x111111);
                theme.mockup_body = rgb(0x080808);
                theme.mockup_sidebar = rgb(0x0d0d0d);
                theme.mockup_surface = rgb(0x171717);
                theme.mockup_surface_raised = rgb(0x1d1d1d);
                theme.mockup_hover = rgb(0x222222);
                theme.mockup_chip = rgb(0x202020);
                theme.mockup_border = rgb(0x343434);
                theme.mockup_border_strong = rgb(0x484848);
                theme.mockup_text = rgb(0xf0f0f0);
                theme.mockup_text_bright = rgb(0xffffff);
                theme.mockup_text_muted = rgb(0xc4c4c4);
                theme.mockup_text_dim = rgb(0xa8a8a8);
                theme.mockup_row_hover = rgb(0x1c1c1c);
                theme.mockup_pill = rgb(0x242424);
                theme.mockup_pill_hover = rgb(0x303030);
                theme.mockup_dock = rgb(0x161616);
                theme.mockup_dock_border = rgb(0x383838);
                theme.mockup_seg_active = rgb(0x2c2c2c);
                theme.mockup_track = rgb(0x343434);
                theme.mockup_session_inactive = rgb(0xd8d8d8);
                theme.mockup_text_base = rgb(0xe4e4e4);
                theme.mockup_inline_code_bg = rgb(0x242424);
                theme.mockup_accent_border = rgba(0xd4d4d44d);
                theme.mockup_accent_chip_bg = rgba(0xd4d4d424);
                theme.focus_ring = rgba(0xe5e5e58c);
            }
            Self::Forest => PresetPalette {
                accent: 0x7fc99a,
                canvas: 0x111612,
                body: 0x090c0a,
                sidebar: 0x0e130f,
                surface: 0x151b17,
                surface_raised: 0x1b231d,
                hover: 0x1d261f,
                chip: 0x19211b,
                border: 0x26322a,
                border_strong: 0x334237,
                text: 0xe3ece5,
                text_bright: 0xf5f9f6,
                text_muted: 0xa0b3a5,
                text_dim: 0x7d8f82,
                row_hover: 0x172019,
                pill: 0x1b241e,
                pill_hover: 0x273329,
                dock: 0x121914,
                seg_active: 0x213026,
                track: 0x2a3a2f,
                session_inactive: 0xc2d2c6,
                text_base: 0xd9e4dc,
                inline_code_bg: 0x1f2a22,
            }
            .apply(theme),
            Self::Ember => PresetPalette {
                accent: 0xf0a35e,
                canvas: 0x17130f,
                body: 0x0d0a08,
                sidebar: 0x14100d,
                surface: 0x1b1612,
                surface_raised: 0x231c17,
                hover: 0x261e18,
                chip: 0x211a15,
                border: 0x352a21,
                border_strong: 0x46372b,
                text: 0xefe6dd,
                text_bright: 0xfbf7f2,
                text_muted: 0xbcaa98,
                text_dim: 0x968676,
                row_hover: 0x1f1914,
                pill: 0x241d17,
                pill_hover: 0x322820,
                dock: 0x19140f,
                seg_active: 0x2e241c,
                track: 0x3a2e24,
                session_inactive: 0xd9cbbd,
                text_base: 0xe6dbcf,
                inline_code_bg: 0x2a211a,
            }
            .apply(theme),
            Self::Rose => PresetPalette {
                accent: 0xf28fad,
                canvas: 0x171215,
                body: 0x0d090b,
                sidebar: 0x140f12,
                surface: 0x1b1519,
                surface_raised: 0x231b20,
                hover: 0x261d23,
                chip: 0x21191e,
                border: 0x35262f,
                border_strong: 0x46323e,
                text: 0xf0e4ea,
                text_bright: 0xfcf6f9,
                text_muted: 0xbda4b1,
                text_dim: 0x97808c,
                row_hover: 0x1f171b,
                pill: 0x241b20,
                pill_hover: 0x33252d,
                dock: 0x191317,
                seg_active: 0x2f2129,
                track: 0x3b2b34,
                session_inactive: 0xdac7d0,
                text_base: 0xe7d9e0,
                inline_code_bg: 0x2a1f25,
            }
            .apply(theme),
            Self::Ocean => PresetPalette {
                accent: 0x5ec8d6,
                canvas: 0x0f1517,
                body: 0x080c0d,
                sidebar: 0x0c1214,
                surface: 0x131b1e,
                surface_raised: 0x192328,
                hover: 0x1b262a,
                chip: 0x172024,
                border: 0x243338,
                border_strong: 0x304349,
                text: 0xe1edf0,
                text_bright: 0xf4fafb,
                text_muted: 0x9cb4ba,
                text_dim: 0x7a9096,
                row_hover: 0x152024,
                pill: 0x19242a,
                pill_hover: 0x243439,
                dock: 0x11191c,
                seg_active: 0x1f2f35,
                track: 0x283a40,
                session_inactive: 0xc0d4d9,
                text_base: 0xd7e5e9,
                inline_code_bg: 0x1c292e,
            }
            .apply(theme),
            Self::Dusk => PresetPalette {
                accent: 0xb49cff,
                canvas: 0x13111a,
                body: 0x0a0910,
                sidebar: 0x100e17,
                surface: 0x18151f,
                surface_raised: 0x1f1b29,
                hover: 0x221e2c,
                chip: 0x1d1926,
                border: 0x2e283c,
                border_strong: 0x3c344e,
                text: 0xe9e5f3,
                text_bright: 0xf8f6fc,
                text_muted: 0xaba3c2,
                text_dim: 0x8c86a0,
                row_hover: 0x1b1824,
                pill: 0x201c2a,
                pill_hover: 0x2d273a,
                dock: 0x16131d,
                seg_active: 0x2a2338,
                track: 0x352e46,
                session_inactive: 0xd0c9e0,
                text_base: 0xdfd9ec,
                inline_code_bg: 0x252030,
            }
            .apply(theme),
        }
    }
}

/// Surface, text and accent colours for one dark preset. The accent's
/// translucent border, chip and focus-ring tints derive from `accent`.
struct PresetPalette {
    accent: u32,
    canvas: u32,
    body: u32,
    sidebar: u32,
    surface: u32,
    surface_raised: u32,
    hover: u32,
    chip: u32,
    border: u32,
    border_strong: u32,
    text: u32,
    text_bright: u32,
    text_muted: u32,
    text_dim: u32,
    row_hover: u32,
    pill: u32,
    pill_hover: u32,
    dock: u32,
    seg_active: u32,
    track: u32,
    session_inactive: u32,
    text_base: u32,
    inline_code_bg: u32,
}

impl PresetPalette {
    fn apply(&self, theme: &mut HermesTheme) {
        theme.accent_blue = rgb(self.accent);
        theme.mockup_canvas = rgb(self.canvas);
        theme.mockup_body = rgb(self.body);
        theme.mockup_sidebar = rgb(self.sidebar);
        theme.mockup_surface = rgb(self.surface);
        theme.mockup_surface_raised = rgb(self.surface_raised);
        theme.mockup_hover = rgb(self.hover);
        theme.mockup_chip = rgb(self.chip);
        theme.mockup_border = rgb(self.border);
        theme.mockup_border_strong = rgb(self.border_strong);
        theme.mockup_text = rgb(self.text);
        theme.mockup_text_bright = rgb(self.text_bright);
        theme.mockup_text_muted = rgb(self.text_muted);
        theme.mockup_text_dim = rgb(self.text_dim);
        theme.mockup_row_hover = rgb(self.row_hover);
        theme.mockup_pill = rgb(self.pill);
        theme.mockup_pill_hover = rgb(self.pill_hover);
        theme.mockup_dock = rgb(self.dock);
        theme.mockup_dock_border = rgb(self.border);
        theme.mockup_seg_active = rgb(self.seg_active);
        theme.mockup_track = rgb(self.track);
        theme.mockup_session_inactive = rgb(self.session_inactive);
        theme.mockup_text_base = rgb(self.text_base);
        theme.mockup_inline_code_bg = rgb(self.inline_code_bg);
        theme.mockup_accent_border = rgba((self.accent << 8) | 0x4d);
        theme.mockup_accent_chip_bg = rgba((self.accent << 8) | 0x24);
        theme.focus_ring = rgba((self.accent << 8) | 0x8c);
    }
}

/// Standardized corner radii across HEX Desktop:
/// `6px` controls, `10px` rows, `14px` panels, `18px` composer.
pub struct RadiusTokens;

impl RadiusTokens {
    /// Hairline caret/indicator.
    pub const HAIRLINE: f32 = 1.0;
    /// Hairline/indicator bars.
    pub const INDICATOR: f32 = 2.0;
    /// Tiny badges/progress fragments.
    pub const MICRO: f32 = 3.0;
    /// Small controls/icons.
    pub const XS: f32 = 4.0;
    /// Small chips/tags.
    pub const SM: f32 = 5.0;
    pub const CONTROL: f32 = 6.0;
    /// Small chips/badges/inline notices (between control and row).
    pub const CHIP: f32 = 8.0;
    pub const ROW: f32 = 10.0;
    /// Medium cards/popovers.
    pub const CARD: f32 = 12.0;
    pub const PANEL: f32 = 14.0;
    /// Large shells/modals.
    pub const SHELL: f32 = 16.0;
    pub const COMPOSER: f32 = 18.0;
}

/// Named spacing tokens in logical pixels scaled via [`HermesTheme::space`].
pub struct SpaceTokens;

impl SpaceTokens {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 12.0;
    pub const XXL: f32 = 16.0;
    pub const SECTION: f32 = 24.0;
}

/// Standardized square SVG stroke icon sizes (12 / 14 / 16 px).
pub struct IconSizeTokens;

impl IconSizeTokens {
    pub const SM: f32 = 12.0;
    pub const MD: f32 = 14.0;
    pub const LG: f32 = 16.0;
}

/// Standardized border thicknesses across HEX Desktop:
/// `1px` default hairline frames, `2px` emphasis/selected/focus outlines.
pub struct BorderTokens;

impl BorderTokens {
    pub const DEFAULT: f32 = 1.0;
    pub const EMPHASIS: f32 = 2.0;
    pub const FOCUS_RING: f32 = 2.0;
}

/// Elevation shadow stacks across floating popovers and modal dialogs.
pub struct ElevationTokens;

impl ElevationTokens {
    /// Layered elevation shadow for floating menus, dropdowns, and pickers.
    pub fn popover_shadow(theme: &HermesTheme) -> Vec<BoxShadow> {
        let primary = Rgba {
            a: theme.scrim_shadow().a.max(0.45),
            ..theme.scrim_shadow()
        };
        let edge = Rgba {
            a: 0.22,
            ..theme.scrim_shadow()
        };
        vec![
            BoxShadow {
                color: primary.into(),
                offset: point(px(0.0), px(10.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
            },
            BoxShadow {
                color: edge.into(),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
            },
        ]
    }

    /// Barely-there elevation for docked cards (the workspace card, the
    /// workbench and the settings page).
    ///
    /// A docked card already separates from the shell by fill and a hairline,
    /// so the shadow only adds a hint of lift: a tight contact shadow plus a
    /// faint ambient falloff that sits *under* the card. Both layers use a
    /// negative spread at least as large as the offset, so nothing bleeds
    /// above the card's top edge into the titlebar, where the active tab
    /// joins the card and any shadow would read as a halo around the tab.
    pub fn dock_shadow(theme: &HermesTheme) -> Vec<BoxShadow> {
        let contact = Rgba {
            a: 0.12,
            ..theme.scrim_shadow()
        };
        let ambient = Rgba {
            a: 0.06,
            ..theme.scrim_shadow()
        };
        vec![
            BoxShadow {
                color: contact.into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(2.0),
                spread_radius: px(-1.0),
            },
            BoxShadow {
                color: ambient.into(),
                offset: point(px(0.0), px(6.0)),
                blur_radius: px(12.0),
                spread_radius: px(-8.0),
            },
        ]
    }

    /// Deeper elevation shadow for full-viewport modal dialogs.
    pub fn modal_shadow(theme: &HermesTheme) -> Vec<BoxShadow> {
        let umbra = Rgba {
            a: 0.58,
            ..theme.scrim_shadow()
        };
        let penumbra = Rgba {
            a: 0.30,
            ..theme.scrim_shadow()
        };
        vec![
            BoxShadow {
                color: umbra.into(),
                offset: point(px(0.0), px(18.0)),
                blur_radius: px(48.0),
                spread_radius: px(-4.0),
            },
            BoxShadow {
                color: penumbra.into(),
                offset: point(px(0.0), px(4.0)),
                blur_radius: px(14.0),
                spread_radius: px(0.0),
            },
        ]
    }
}

/// Optional interface text scaling for accessibility & larger-type preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceTextSize {
    #[default]
    Standard,
    Large,
    ExtraLarge,
}

impl InterfaceTextSize {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Large, Self::ExtraLarge];

    pub fn id(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Large => "large",
            Self::ExtraLarge => "extra_large",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Large => "Large",
            Self::ExtraLarge => "Extra large",
        }
    }

    pub fn scale(self) -> f32 {
        match self {
            Self::Standard => 1.0,
            Self::Large => 1.125,
            Self::ExtraLarge => 1.25,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceDensity {
    #[default]
    Comfortable,
    Compact,
}

impl InterfaceDensity {
    pub const ALL: [Self; 2] = [Self::Comfortable, Self::Compact];

    pub fn id(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Comfortable => "Comfortable",
            Self::Compact => "Compact",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Comfortable => "Balanced spacing for navigation, messages, and controls.",
            Self::Compact => "Tighter spacing to fit more content without shrinking text.",
        }
    }

    pub fn scale(self) -> f32 {
        match self {
            Self::Comfortable => 1.0,
            Self::Compact => 0.82,
        }
    }
}

/// First family of the sans stack. Like T3 Code: SF Pro (the system font) on
/// macOS, the embedded Inter everywhere else, since SF Pro may not be shipped
/// or used off Apple platforms.
#[cfg(target_os = "macos")]
pub const SANS_PRIMARY: &str = ".SystemUIFont";
#[cfg(not(target_os = "macos"))]
pub const SANS_PRIMARY: &str = "Inter";

/// SF Pro and the embedded Inter both ship a real Semibold.
const TITLE_WEIGHT: FontWeight = FontWeight::SEMIBOLD;

/// Typography scale and font family hierarchy for the Hermes Design System.
#[derive(Debug, Clone, PartialEq)]
pub struct TypographyTokens {
    /// Monospace font family stack.
    pub font_mono: std::sync::Arc<[SharedString]>,
    /// Sans-serif system font family stack.
    pub font_sans: std::sync::Arc<[SharedString]>,
    /// Editorial serif font family stack.
    pub font_serif: std::sync::Arc<[SharedString]>,
    /// Monospace stack for glyph art (ASCII logo, gauges, spinners) that needs
    /// consistent block/box-drawing advances.
    pub font_symbols: std::sync::Arc<[SharedString]>,
    /// Title size in pixels (default 15px).
    pub title_size: Pixels,
    /// Title font weight (default 600 / Semibold).
    pub title_weight: FontWeight,
    /// Body size in pixels (default 13px).
    pub body_size: Pixels,
    /// Body font weight (default 400 / Normal).
    pub body_weight: FontWeight,
    /// Code size in pixels (default 12px).
    pub code_size: Pixels,
    /// Code font weight (default 400 / Normal).
    pub code_weight: FontWeight,
    /// Caption size in pixels (default 11px).
    pub caption_size: Pixels,
    /// Caption font weight (default 400 / Normal).
    pub caption_weight: FontWeight,
}

impl Default for TypographyTokens {
    fn default() -> Self {
        Self {
            font_mono: std::sync::Arc::from([
                // Humanist mono that reads like a sans: Fragment Mono first.
                "Fragment Mono".into(),
                "JetBrains Mono".into(),
                "SF Mono".into(),
                "Menlo".into(),
                "Courier New".into(),
                "monospace".into(),
            ]),
            font_sans: std::sync::Arc::from([
                // GPUI draws with the first family only: see `SANS_PRIMARY`.
                SANS_PRIMARY.into(),
                "Segoe UI".into(),
                "Helvetica Neue".into(),
                "Arial".into(),
                "-apple-system".into(),
                "BlinkMacSystemFont".into(),
                "SF Pro Text".into(),
                "system-ui".into(),
                "sans-serif".into(),
            ]),
            font_serif: std::sync::Arc::from([
                "Charter".into(),
                "Georgia".into(),
                "Baskerville".into(),
                "serif".into(),
            ]),
            font_symbols: std::sync::Arc::from([
                "Menlo".into(),
                "SF Mono".into(),
                "Consolas".into(),
                "Segoe UI Symbol".into(),
                "DejaVu Sans Mono".into(),
                "monospace".into(),
            ]),
            title_size: px(16.0),
            title_weight: TITLE_WEIGHT,
            body_size: px(14.0),
            body_weight: FontWeight::NORMAL,
            code_size: px(12.0),
            code_weight: FontWeight::NORMAL,
            caption_size: px(12.0),
            caption_weight: FontWeight::NORMAL,
        }
    }
}

/// HEX Desktop theme: mockup palette tokens, diff tints, and typography.
#[derive(Debug, Clone, PartialEq)]
pub struct HermesTheme {
    pub preset: ThemePreset,
    pub density: InterfaceDensity,
    pub text_size: InterfaceTextSize,
    /// Electric Blue accent for focus and active indicators (#7aa7ff).
    pub accent_blue: Rgba,
    /// Keyboard focus ring outline tint across all themes.
    pub focus_ring: Rgba,
    /// Sage green for diff additions and test passes (#8fbf93).
    pub sage_fg: Rgba,
    /// Sage background tint for addition lines (12% alpha / rgba(0x8fbf931f)).
    pub sage_bg: Rgba,
    /// Rose red for diff deletions and test failures (#c98b8b).
    pub rose_fg: Rgba,
    /// Rose background tint for deletion lines (10% alpha / rgba(0xc98b8b1a)).
    pub rose_bg: Rgba,
    /// Warning amber for alerts (#f59e0b).
    pub warning_amber: Rgba,
    /// Typography tokens.
    pub typography: TypographyTokens,
    /// Render code surfaces in the mono stack (`false` uses the sans stack).
    pub monospace_code: bool,
    // --- Mockup palette (docs/design/mockups-desktop) ---
    /// Window canvas (#141414).
    pub mockup_canvas: Rgba,
    /// Deep body background (#141414).
    pub mockup_body: Rgba,
    /// Sidebar background (#1c1c1c).
    pub mockup_sidebar: Rgba,
    /// Composer / card surface (#171717).
    pub mockup_surface: Rgba,
    /// Raised, short-lived surfaces such as the composer and command palette.
    /// Keeping this distinct from the ordinary card surface lets the workspace
    /// retain depth without drawing a border around every piece of content.
    pub mockup_surface_raised: Rgba,
    /// Hover surface (#1e1e1e).
    pub mockup_hover: Rgba,
    /// Chip background (#1d1d1d).
    pub mockup_chip: Rgba,
    /// Subtle mockup border (#222222).
    pub mockup_border: Rgba,
    /// Structural mockup border (#262626).
    pub mockup_border_strong: Rgba,
    /// Primary mockup text (#e6e6e6).
    pub mockup_text: Rgba,
    /// Bright heading text (#f2f2f2).
    pub mockup_text_bright: Rgba,
    /// Muted mockup text (#9a9a9a).
    pub mockup_text_muted: Rgba,
    /// Dim mockup text (#888888, AA >= 4.5:1 across raised/pill surfaces).
    pub mockup_text_dim: Rgba,
    /// Row hover / search box background (#1a1a1a).
    pub mockup_row_hover: Rgba,
    /// Pill background (#1f1f1f).
    pub mockup_pill: Rgba,
    /// Pill hover background (#272727).
    pub mockup_pill_hover: Rgba,
    /// Dock / segmented container background (#191919).
    pub mockup_dock: Rgba,
    /// Dock / segmented container border (#232323).
    pub mockup_dock_border: Rgba,
    /// Active segmented button background (#262626).
    pub mockup_seg_active: Rgba,
    /// Send circle / context track background (#2a2a2a).
    pub mockup_track: Rgba,
    /// Non-active session row titles (#bdbdbd).
    pub mockup_session_inactive: Rgba,
    /// Assistant prose base text (#d9d9d9).
    pub mockup_text_base: Rgba,
    /// Inline code chip background (#202020).
    pub mockup_inline_code_bg: Rgba,
    /// Composer card border (rgba(122,167,255,.3)).
    pub mockup_accent_border: Rgba,
    /// Review / Needs-you chip background (rgba(122,167,255,.14)).
    pub mockup_accent_chip_bg: Rgba,
    /// Added diff line text (#c4e0c7).
    pub mockup_diff_add_fg: Rgba,
    /// Added diff line tint (rgba(143,191,147,.1)).
    pub mockup_diff_add_bg: Rgba,
    /// Deleted diff line text (#d4a9a9).
    pub mockup_diff_del_fg: Rgba,
    /// Deleted diff line tint (rgba(201,139,139,.09)).
    pub mockup_diff_del_bg: Rgba,
}

impl Default for HermesTheme {
    fn default() -> Self {
        Self {
            preset: ThemePreset::Hermes,
            density: InterfaceDensity::Comfortable,
            text_size: InterfaceTextSize::Standard,
            accent_blue: rgb(0x7aa7ff),
            focus_ring: rgba(0x7aa7ff8c),
            sage_fg: rgb(0x8fbf93),
            sage_bg: rgba(0x8fbf931f),
            rose_fg: rgb(0xc98b8b),
            rose_bg: rgba(0xc98b8b1a),
            warning_amber: rgb(0xf59e0b),
            monospace_code: true,
            mockup_canvas: rgb(0x141414),
            mockup_body: rgb(0x141414),
            mockup_sidebar: rgb(0x1c1c1c),
            mockup_surface: rgb(0x171717),
            mockup_surface_raised: rgb(0x1f1f1f),
            mockup_hover: rgb(0x1e1e1e),
            mockup_chip: rgb(0x1d1d1d),
            mockup_border: rgb(0x222222),
            mockup_border_strong: rgb(0x262626),
            mockup_text: rgb(0xe6e6e6),
            mockup_text_bright: rgb(0xf2f2f2),
            mockup_text_muted: DEFAULT_ICON_TINT,
            mockup_text_dim: rgb(0x888888),
            mockup_row_hover: rgb(0x1a1a1a),
            mockup_pill: rgb(0x1f1f1f),
            mockup_pill_hover: rgb(0x272727),
            mockup_dock: rgb(0x191919),
            mockup_dock_border: rgb(0x232323),
            mockup_seg_active: rgb(0x262626),
            mockup_track: rgb(0x2a2a2a),
            mockup_session_inactive: rgb(0xbdbdbd),
            mockup_text_base: rgb(0xd9d9d9),
            mockup_inline_code_bg: rgb(0x202020),
            mockup_accent_border: rgba(0x7aa7ff4d),
            mockup_accent_chip_bg: rgba(0x7aa7ff24),
            mockup_diff_add_fg: rgb(0xc4e0c7),
            mockup_diff_add_bg: rgba(0x8fbf931a),
            mockup_diff_del_fg: rgb(0xd4a9a9),
            mockup_diff_del_bg: rgba(0xc98b8b17),
            typography: TypographyTokens::default(),
        }
    }
}

impl Global for HermesTheme {}

impl HermesTheme {
    /// Retrieve the current theme from the GPUI application context.
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Initialize the global theme on the GPUI application context.
    pub fn init(cx: &mut App) {
        cx.set_global(Self::default());
    }

    pub fn configured(preset: ThemePreset, density: InterfaceDensity) -> Self {
        Self::configured_with_text_scale(preset, density, InterfaceTextSize::Standard)
    }

    pub fn configured_with_text_scale(
        preset: ThemePreset,
        density: InterfaceDensity,
        text_size: InterfaceTextSize,
    ) -> Self {
        let mut theme = Self::default();
        theme.preset = preset;
        theme.density = density;
        theme.text_size = text_size;
        let s = text_size.scale();
        theme.typography.title_size = px((16.0 * s).round());
        theme.typography.body_size = px((14.0 * s).round());
        theme.typography.code_size = px((12.0 * s).round());
        theme.typography.caption_size = px((12.0 * s).round());
        preset.apply(&mut theme);
        theme
    }

    /// Chooses the code font stack (mono when enabled, sans otherwise).
    pub fn with_monospace_code(mut self, enabled: bool) -> Self {
        self.monospace_code = enabled;
        self
    }

    pub fn with_extension_colors(
        mut self,
        colors: &std::collections::BTreeMap<String, String>,
    ) -> Self {
        fn color(value: &str) -> Option<Rgba> {
            let hex = value.strip_prefix('#')?;
            if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            Some(rgb(u32::from_str_radix(hex, 16).ok()?))
        }
        if let Some(accent) = colors.get("accent").and_then(|value| color(value)) {
            self.accent_blue = accent;
            self.mockup_accent_border = Rgba { a: 0.30, ..accent };
            self.mockup_accent_chip_bg = Rgba { a: 0.14, ..accent };
        }
        for (token, field) in [
            ("background", 0),
            ("surface", 1),
            ("border", 2),
            ("text", 3),
            ("textMuted", 4),
        ] {
            let Some(value) = colors.get(token).and_then(|value| color(value)) else {
                continue;
            };
            match field {
                0 => self.mockup_canvas = value,
                1 => {
                    self.mockup_surface = value;
                    self.mockup_surface_raised = value;
                    self.mockup_inline_code_bg = value;
                }
                2 => {
                    self.mockup_border = value;
                    self.mockup_border_strong = value;
                }
                3 => {
                    self.mockup_text = value;
                    self.mockup_text_bright = value;
                    self.mockup_text_base = value;
                    self.mockup_session_inactive = value;
                }
                _ => {
                    self.mockup_text_muted = value;
                    self.mockup_text_dim = value;
                }
            }
        }
        self
    }

    /// Applies the signature palette of the active coding-agent harness across
    /// the entire desktop workspace while leaving the default `hex` harness
    /// untouched. Typography is deliberately harness-invariant: swapping font
    /// families mid-crossfade re-measures every glyph, so the sidebar and feed
    /// would resize and re-rasterize partway through the transition.
    pub fn with_harness_branding(mut self, harness_id: &str) -> Self {
        let lower = harness_id.to_ascii_lowercase();
        if lower.contains("claude") {
            let terracotta = rgb(0xd97757);
            self.accent_blue = terracotta;
            self.focus_ring = rgba(0xd977578c);
            self.mockup_accent_border = rgba(0xd977574d);
            self.mockup_accent_chip_bg = rgba(0xd9775724);

            // Warm Anthropic obsidian surfaces + parchment inks (WCAG AA/AAA verified).
            self.mockup_canvas = rgb(0x1a1917);
            self.mockup_body = rgb(0x11100f);
            self.mockup_sidebar = rgb(0x141311);
            self.mockup_surface = rgb(0x21201d);
            self.mockup_surface_raised = rgb(0x262421);
            self.mockup_hover = rgb(0x2a2824);
            self.mockup_chip = rgb(0x272522);
            self.mockup_border = rgb(0x2c2a26);
            self.mockup_border_strong = rgb(0x36332e);
            self.mockup_text = rgb(0xece8df);
            self.mockup_text_bright = rgb(0xf5f2eb);
            self.mockup_text_muted = rgb(0xa49e93);
            self.mockup_text_dim = rgb(0x958f84);
            self.mockup_row_hover = rgb(0x24221f);
            self.mockup_pill = rgb(0x292723);
            self.mockup_pill_hover = rgb(0x32302b);
            self.mockup_dock = rgb(0x1f1e1b);
            self.mockup_dock_border = rgb(0x2e2c28);
            self.mockup_seg_active = rgb(0x302e2a);
            self.mockup_track = rgb(0x35322d);
            self.mockup_session_inactive = rgb(0xc6c1b6);
            self.mockup_text_base = rgb(0xdfdbd2);
            self.mockup_inline_code_bg = rgb(0x282622);
        } else if lower.contains("codex") {
            let emerald = rgb(0x10b981);
            self.accent_blue = emerald;
            self.focus_ring = rgba(0x10b9818c);
            self.mockup_accent_border = rgba(0x10b9814d);
            self.mockup_accent_chip_bg = rgba(0x10b98124);
        } else if lower.contains("gemini") {
            let gemini_blue = rgb(0x5c9aff);
            self.accent_blue = gemini_blue;
            self.focus_ring = rgba(0x5c9aff8c);
            self.mockup_accent_border = rgba(0x5c9aff4d);
            self.mockup_accent_chip_bg = rgba(0x5c9aff24);
        }
        self
    }

    /// Interpolates every palette color between `from` and `to` along `progress`
    /// (`0.0..=1.0`) using shortest-hue `Hsla` blending. Used during harness
    /// switches so the entire cockpit smoothly shifts themes without a hard cut.
    pub fn lerp(from: &Self, to: &Self, progress: f32) -> Self {
        let t = progress.clamp(0.0, 1.0);
        if t <= 0.0 {
            return from.clone();
        }
        if t >= 1.0 {
            return to.clone();
        }
        let blend = |a: Rgba, b: Rgba| -> Rgba {
            crate::ui::motion::lerp_hsla(a.into(), b.into(), t).into()
        };
        let mut out = if t < 0.4 { from.clone() } else { to.clone() };
        out.accent_blue = blend(from.accent_blue, to.accent_blue);
        out.focus_ring = blend(from.focus_ring, to.focus_ring);
        out.sage_fg = blend(from.sage_fg, to.sage_fg);
        out.sage_bg = blend(from.sage_bg, to.sage_bg);
        out.rose_fg = blend(from.rose_fg, to.rose_fg);
        out.rose_bg = blend(from.rose_bg, to.rose_bg);
        out.warning_amber = blend(from.warning_amber, to.warning_amber);
        out.mockup_canvas = blend(from.mockup_canvas, to.mockup_canvas);
        out.mockup_body = blend(from.mockup_body, to.mockup_body);
        out.mockup_sidebar = blend(from.mockup_sidebar, to.mockup_sidebar);
        out.mockup_surface = blend(from.mockup_surface, to.mockup_surface);
        out.mockup_surface_raised = blend(from.mockup_surface_raised, to.mockup_surface_raised);
        out.mockup_hover = blend(from.mockup_hover, to.mockup_hover);
        out.mockup_chip = blend(from.mockup_chip, to.mockup_chip);
        out.mockup_border = blend(from.mockup_border, to.mockup_border);
        out.mockup_border_strong = blend(from.mockup_border_strong, to.mockup_border_strong);
        out.mockup_text = blend(from.mockup_text, to.mockup_text);
        out.mockup_text_bright = blend(from.mockup_text_bright, to.mockup_text_bright);
        out.mockup_text_muted = blend(from.mockup_text_muted, to.mockup_text_muted);
        out.mockup_text_dim = blend(from.mockup_text_dim, to.mockup_text_dim);
        out.mockup_row_hover = blend(from.mockup_row_hover, to.mockup_row_hover);
        out.mockup_pill = blend(from.mockup_pill, to.mockup_pill);
        out.mockup_pill_hover = blend(from.mockup_pill_hover, to.mockup_pill_hover);
        out.mockup_dock = blend(from.mockup_dock, to.mockup_dock);
        out.mockup_dock_border = blend(from.mockup_dock_border, to.mockup_dock_border);
        out.mockup_seg_active = blend(from.mockup_seg_active, to.mockup_seg_active);
        out.mockup_track = blend(from.mockup_track, to.mockup_track);
        out.mockup_session_inactive =
            blend(from.mockup_session_inactive, to.mockup_session_inactive);
        out.mockup_text_base = blend(from.mockup_text_base, to.mockup_text_base);
        out.mockup_inline_code_bg = blend(from.mockup_inline_code_bg, to.mockup_inline_code_bg);
        out.mockup_accent_border = blend(from.mockup_accent_border, to.mockup_accent_border);
        out.mockup_accent_chip_bg = blend(from.mockup_accent_chip_bg, to.mockup_accent_chip_bg);
        out.mockup_diff_add_fg = blend(from.mockup_diff_add_fg, to.mockup_diff_add_fg);
        out.mockup_diff_add_bg = blend(from.mockup_diff_add_bg, to.mockup_diff_add_bg);
        out.mockup_diff_del_fg = blend(from.mockup_diff_del_fg, to.mockup_diff_del_fg);
        out.mockup_diff_del_bg = blend(from.mockup_diff_del_bg, to.mockup_diff_del_bg);
        out
    }

    pub fn space(&self, base: f32) -> Pixels {
        px(base * self.density.scale())
    }

    /// Scales a typographic point size using the configured interface text scale.
    #[inline]
    pub fn font(&self, base: f32) -> Pixels {
        px(base * self.text_size.scale())
    }

    /// Scales a line height proportionally using the configured interface text scale.
    #[inline]
    pub fn line_height(&self, base: f32) -> Pixels {
        px(base * self.text_size.scale())
    }

    /// Scaled line-height for markdown prose (`level == 0`) or headings (`level > 0`).
    #[inline]
    pub fn prose_line_height(&self, level: u8) -> Pixels {
        self.line_height(MockupTypeScale::prose_line_height(level))
    }

    /// Scaled line-height for dense markdown tables and code/diff grids.
    #[inline]
    pub fn table_line_height(&self) -> Pixels {
        self.line_height(MockupTypeScale::TABLE_LINE_HEIGHT)
    }

    #[inline]
    pub fn focus_ring(&self) -> Rgba {
        self.focus_ring
    }

    // --- Color Getters ---

    #[inline]
    pub fn accent_blue(&self) -> Rgba {
        self.accent_blue
    }

    #[inline]
    pub fn sage_fg(&self) -> Rgba {
        self.sage_fg
    }

    #[inline]
    pub fn sage_bg(&self) -> Rgba {
        self.sage_bg
    }

    #[inline]
    pub fn rose_fg(&self) -> Rgba {
        self.rose_fg
    }

    #[inline]
    pub fn rose_bg(&self) -> Rgba {
        self.rose_bg
    }

    #[inline]
    pub fn warning_amber(&self) -> Rgba {
        self.warning_amber
    }

    /// Fully transparent color (`rgba(0, 0, 0, 0)`).
    #[inline]
    pub fn transparent(&self) -> Rgba {
        TRANSPARENT
    }

    /// Selection highlight tint derived from the active accent color.
    #[inline]
    pub fn selection_tint(&self) -> Rgba {
        Rgba {
            a: 0.25,
            ..self.accent_blue
        }
    }

    /// Subtle accent tint (~9% alpha) for icon fallback tiles and gentle highlights.
    #[inline]
    pub fn accent_tint_subtle(&self) -> Rgba {
        Rgba {
            a: 0.09,
            ..self.accent_blue
        }
    }

    /// Soft accent tint (~14% alpha) for active badges and verified seals.
    #[inline]
    pub fn accent_tint_soft(&self) -> Rgba {
        Rgba {
            a: 0.14,
            ..self.accent_blue
        }
    }

    /// Strong accent border/tint (~35% alpha) for selected option frames.
    #[inline]
    pub fn accent_tint_strong(&self) -> Rgba {
        Rgba {
            a: 0.35,
            ..self.accent_blue
        }
    }

    /// Amber background tint (~15% alpha) for medium-risk badges.
    #[inline]
    pub fn warning_bg(&self) -> Rgba {
        Rgba {
            a: 0.15,
            ..self.warning_amber
        }
    }

    /// Amber border tint (~35% alpha) for pending approval/clarification cards.
    #[inline]
    pub fn warning_border(&self) -> Rgba {
        Rgba {
            a: 0.35,
            ..self.warning_amber
        }
    }

    /// Rose border tint (~40% alpha) for destructive confirmation actions.
    #[inline]
    pub fn danger_border(&self) -> Rgba {
        Rgba {
            a: 0.40,
            ..self.rose_fg
        }
    }

    /// Faint neutral fill (~4% foreground) for compact metadata chips.
    #[inline]
    pub fn subtle_surface_tint(&self) -> Rgba {
        Rgba {
            a: 0.04,
            ..self.mockup_text
        }
    }

    /// Hairline timeline spine/drawer border (~7% foreground).
    #[inline]
    pub fn spine_border(&self) -> Rgba {
        Rgba {
            a: 0.07,
            ..self.mockup_text
        }
    }

    /// Soft popover drop-shadow color (40% black).
    #[inline]
    pub fn scrim_shadow(&self) -> Rgba {
        Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.40,
        }
    }

    /// High-contrast foreground ink for solid `accent_blue` buttons and toggles.
    #[inline]
    pub fn accent_contrast_fg(&self) -> Rgba {
        if relative_luminance(self.accent_blue) > 0.25 {
            rgb(0x0b0b0c)
        } else {
            rgb(0xffffff)
        }
    }

    /// Semantic color for background subagent role orbs.
    pub fn agent_role_color(&self, role: &str) -> Rgba {
        match role.to_ascii_lowercase().as_str() {
            "researcher" => rgb(0x60a5fa),
            "coder" => rgb(0x34d399),
            "tester" => rgb(0xfbbf24),
            "reviewer" => rgb(0xa78bfa),
            "planner" => rgb(0xf472b6),
            _ => rgb(0x94a3b8),
        }
    }

    /// Canonical maker/provider brand color for model pills and agent badges.
    pub fn brand_color(&self, brand: &str) -> Rgba {
        match brand.to_ascii_lowercase().as_str() {
            "nvidia" => rgb(0x76b900),
            "openai" | "gpt" => rgb(0x10b981),
            "google" => rgb(0x3b82f6),
            "gemini" => rgb(0x5c9aff),
            "anthropic" | "claude-brand" => rgb(0xd97706),
            "claude" => rgb(0xd97757),
            "kiro" => rgb(0x9046ff),
            "minimax" => rgb(0xf23f5d),
            "kimi" => rgb(0xe4e4e7),
            "stepfun" => rgb(0x3b82f6),
            "mimo" => rgb(0xff6900),
            "glm" => rgb(0x5b6cff),
            "qwen" => rgb(0x7c7cff),
            "deepseek" => rgb(0x4d6bfe),
            "meta" => rgb(0x0ea5e9),
            "mistral" => rgb(0xf97316),
            "xai" => rgb(0xd4d4d8),
            "local" | "ollama" | "lmstudio" => self.sage_fg,
            _ => self.accent_blue,
        }
    }

    // --- Typography Getters ---

    #[inline]
    pub fn font_mono(&self) -> &[SharedString] {
        &self.typography.font_mono
    }

    #[inline]
    pub fn font_sans(&self) -> &[SharedString] {
        &self.typography.font_sans
    }

    #[inline]
    pub fn font_serif(&self) -> &[SharedString] {
        &self.typography.font_serif
    }

    /// Font stack for code surfaces, honoring the "Monospace code" setting.
    #[inline]
    pub fn font_symbols(&self) -> &[SharedString] {
        &self.typography.font_symbols
    }

    #[inline]
    pub fn font_code(&self) -> &[SharedString] {
        if self.monospace_code {
            &self.typography.font_mono
        } else {
            &self.typography.font_sans
        }
    }

    #[inline]
    pub fn title_size(&self) -> Pixels {
        self.typography.title_size
    }

    #[inline]
    pub fn title_weight(&self) -> FontWeight {
        self.typography.title_weight
    }

    #[inline]
    pub fn body_size(&self) -> Pixels {
        self.typography.body_size
    }

    #[inline]
    pub fn body_weight(&self) -> FontWeight {
        self.typography.body_weight
    }

    #[inline]
    pub fn code_size(&self) -> Pixels {
        self.typography.code_size
    }

    #[inline]
    pub fn code_weight(&self) -> FontWeight {
        self.typography.code_weight
    }

    #[inline]
    pub fn caption_size(&self) -> Pixels {
        self.typography.caption_size
    }

    #[inline]
    pub fn caption_weight(&self) -> FontWeight {
        self.typography.caption_weight
    }
}

/// Unified HEX Desktop type scale (`docs/design/mockups-desktop §2.2`), paired
/// with semantic role accessors on [`TypographyTokens`]. Sizes in px are scaled
/// via [`HermesTheme::font`] and [`HermesTheme::line_height`].
pub struct MockupTypeScale;

impl MockupTypeScale {
    /// Base prose / bold lead-ins / user bubble / Continue + project titles.
    pub const BASE_SIZE: f32 = 15.0;
    pub const BASE_LINE_HEIGHT: f32 = 26.0;
    pub const PROSE_LINE_HEIGHT_RATIO: f32 = Self::BASE_LINE_HEIGHT / Self::BASE_SIZE;
    pub const HEADING_LINE_HEIGHT_RATIO: f32 = 1.45;
    /// Markdown table size & line-height, sharing monospace/diff metrics.
    pub const TABLE_SIZE: f32 = Self::DIFF_SIZE;
    pub const TABLE_LINE_HEIGHT: f32 = Self::DIFF_LINE_HEIGHT;
    /// Markdown heading point size derived from the unified scale.
    pub const fn heading_size(level: u8) -> f32 {
        match level {
            1 => 24.0,
            2 => 20.0,
            3 => 17.0,
            _ => Self::BASE_SIZE,
        }
    }
    /// Unscaled line-height for body prose (`level == 0`) and markdown headings (`level > 0`).
    pub fn prose_line_height(level: u8) -> f32 {
        if level == 0 {
            Self::BASE_LINE_HEIGHT
        } else {
            (Self::heading_size(level) * Self::HEADING_LINE_HEIGHT_RATIO).round()
        }
    }
    /// ASCII logo size (glyph-art stack).
    pub const LOGO_SIZE: f32 = 56.0;
    pub const LOGO_LINE_HEIGHT: f32 = 56.0;
    pub const LOGO_WEIGHT: FontWeight = FontWeight::MEDIUM;
    /// Bold lead-ins inside assistant prose.
    pub const BOLD_WEIGHT: FontWeight = FontWeight::BOLD;
    /// Composer placeholder.
    pub const PLACEHOLDER_SIZE: f32 = 16.0;
    /// `.pill` rows.
    pub const PILL_SIZE: f32 = 14.0;
    pub const PILL_LINE_HEIGHT: f32 = 20.0;
    /// `.chip` rows.
    pub const CHIP_SIZE: f32 = 11.5;
    pub const CHIP_LINE_HEIGHT: f32 = 20.0;
    /// Inline code `.cd` and diff header/lines (lines use DIFF_LINE_HEIGHT).
    pub const INLINE_CODE_SIZE: f32 = 12.5;
    pub const DIFF_SIZE: f32 = 12.5;
    pub const DIFF_LINE_HEIGHT: f32 = 21.0;
    /// Sidebar search placeholder / session titles / feature labels.
    pub const SEARCH_SIZE: f32 = 14.5;
    pub const SESSION_TITLE_SIZE: f32 = 14.5;
    pub const FEATURE_LABEL_SIZE: f32 = 14.5;
    /// `cmd K` hint.
    pub const HINT_SIZE: f32 = 11.5;
    /// Projects header.
    pub const PROJECTS_HEADER_SIZE: f32 = 13.5;
    /// Project count / running spinner.
    pub const PROJECT_COUNT_SIZE: f32 = 13.0;
    pub const SPINNER_SIZE: f32 = 13.0;
    /// Account footer.
    pub const ACCOUNT_NAME_SIZE: f32 = 14.0;
    pub const ACCOUNT_SUB_SIZE: f32 = 12.0;
    pub const ACCOUNT_LINE_HEIGHT: f32 = 18.0;
    /// Avatar letter.
    pub const AVATAR_SIZE: f32 = 13.0;
    /// Continue list.
    pub const CONTINUE_HEADER_SIZE: f32 = 13.0;
    pub const CONTINUE_PROJECT_SIZE: f32 = 12.0;
    pub const CONTINUE_TIME_SIZE: f32 = 13.0;
    /// Action bar / token count / context label.
    pub const ACTION_BAR_SIZE: f32 = 13.5;
    pub const TOKEN_COUNT_SIZE: f32 = 13.0;
    pub const CONTEXT_LABEL_SIZE: f32 = 13.0;
    /// Changes button.
    pub const CHANGES_SIZE: f32 = 14.0;
    /// Tooltip.
    pub const TOOLTIP_SIZE: f32 = 12.5;
    pub const TOOLTIP_LINE_HEIGHT: f32 = 20.0;
}

// --- WCAG Contrast & Luminance Calculations ---
/// Computes the linear sRGB channel value according to WCAG 2.1 specifications.
fn srgb_to_linear(channel: f32) -> f32 {
    let c = channel.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Computes the WCAG 2.1 relative luminance for an RGBA color.
pub fn relative_luminance(color: Rgba) -> f32 {
    let r = srgb_to_linear(color.r);
    let g = srgb_to_linear(color.g);
    let b = srgb_to_linear(color.b);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Computes the WCAG 2.1 contrast ratio between two colors (ranging from 1.0 to 21.0).
pub fn contrast_ratio(c1: Rgba, c2: Rgba) -> f32 {
    let l1 = relative_luminance(c1);
    let l2 = relative_luminance(c2);
    let lighter = l1.max(l2);
    let darker = l1.min(l2);
    (lighter + 0.05) / (darker + 0.05)
}

/// Shared transparent RGBA value (`#00000000`).
pub const TRANSPARENT: Rgba = Rgba {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

/// Default muted tint (`#9a9a9a`) for standalone SVG icons without an explicit override.
pub const DEFAULT_ICON_TINT: Rgba = Rgba {
    r: 0x9a as f32 / 255.0,
    g: 0x9a as f32 / 255.0,
    b: 0x9a as f32 / 255.0,
    a: 1.0,
};

/// Default pill foreground / primary send icon tint (`#cfcfcf`).
pub const PILL_TEXT_COLOR: Rgba = Rgba {
    r: 0xcf as f32 / 255.0,
    g: 0xcf as f32 / 255.0,
    b: 0xcf as f32 / 255.0,
    a: 1.0,
};

/// Pill chevron tint (`#888888`) calibrated above 4.5:1 AA on `#1f1f1f`.
pub const PILL_CHEVRON_COLOR: Rgba = Rgba {
    r: 0x88 as f32 / 255.0,
    g: 0x88 as f32 / 255.0,
    b: 0x88 as f32 / 255.0,
    a: 1.0,
};

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_theme_color_tokens() {
        let theme = HermesTheme::default();

        // Canvas #141414 (canonical mockup canvas)
        assert_eq!((theme.mockup_canvas.r * 255.0).round() as u8, 0x14);
        assert_eq!((theme.mockup_canvas.g * 255.0).round() as u8, 0x14);
        assert_eq!((theme.mockup_canvas.b * 255.0).round() as u8, 0x14);

        // Surface #171717 (canonical mockup card surface)
        assert_eq!((theme.mockup_surface.r * 255.0).round() as u8, 0x17);
        assert_eq!((theme.mockup_surface.g * 255.0).round() as u8, 0x17);
        assert_eq!((theme.mockup_surface.b * 255.0).round() as u8, 0x17);

        // Bright text #f2f2f2 (canonical mockup heading text)
        assert_eq!((theme.mockup_text_bright.r * 255.0).round() as u8, 0xf2);
        assert_eq!((theme.mockup_text_bright.g * 255.0).round() as u8, 0xf2);
        assert_eq!((theme.mockup_text_bright.b * 255.0).round() as u8, 0xf2);

        // Sage green #8fbf93
        assert_eq!((theme.sage_fg.r * 255.0).round() as u8, 0x8f);
        assert_eq!((theme.sage_fg.g * 255.0).round() as u8, 0xbf);
        assert_eq!((theme.sage_fg.b * 255.0).round() as u8, 0x93);

        // Rose red #c98b8b
        assert_eq!((theme.rose_fg.r * 255.0).round() as u8, 0xc9);
        assert_eq!((theme.rose_fg.g * 255.0).round() as u8, 0x8b);
        assert_eq!((theme.rose_fg.b * 255.0).round() as u8, 0x8b);

        // Accent blue #7aa7ff
        assert_eq!((theme.accent_blue.r * 255.0).round() as u8, 0x7a);
        assert_eq!((theme.accent_blue.g * 255.0).round() as u8, 0xa7);
        assert_eq!((theme.accent_blue.b * 255.0).round() as u8, 0xff);
    }

    #[test]
    fn test_wcag_contrast_ratios() {
        let theme = HermesTheme::default();

        let cr_canvas = contrast_ratio(theme.mockup_text_bright, theme.mockup_canvas);
        assert!(
            cr_canvas > 12.0,
            "Contrast ratio on canvas must exceed 12:1, got {:.2}",
            cr_canvas
        );

        let cr_card = contrast_ratio(theme.mockup_text_bright, theme.mockup_surface);
        assert!(
            cr_card > 9.0,
            "Contrast ratio on card must exceed 9:1, got {:.2}",
            cr_card
        );
    }

    #[test]
    fn test_theme_presets_change_palette_without_losing_contrast() {
        let hermes = HermesTheme::configured(ThemePreset::Hermes, InterfaceDensity::Comfortable);
        let midnight =
            HermesTheme::configured(ThemePreset::Midnight, InterfaceDensity::Comfortable);
        let mono = HermesTheme::configured(ThemePreset::Mono, InterfaceDensity::Comfortable);

        assert_eq!(hermes, HermesTheme::default());
        assert_ne!(hermes.mockup_canvas, midnight.mockup_canvas);
        assert_ne!(midnight.accent_blue, mono.accent_blue);
        for theme in [hermes, midnight, mono] {
            assert!(contrast_ratio(theme.mockup_text_bright, theme.mockup_canvas) > 9.0);
            assert!(contrast_ratio(theme.mockup_text_bright, theme.mockup_surface) > 9.0);
        }
    }

    #[test]
    fn test_compact_density_scales_spacing_only() {
        let comfortable =
            HermesTheme::configured(ThemePreset::Hermes, InterfaceDensity::Comfortable);
        let compact = HermesTheme::configured(ThemePreset::Hermes, InterfaceDensity::Compact);

        assert_eq!(comfortable.space(10.0), px(10.0));
        assert_eq!(compact.space(10.0), px(8.2));
        assert_eq!(comfortable.body_size(), compact.body_size());
    }

    #[test]
    fn extension_colors_only_change_supported_valid_tokens() {
        let colors = std::collections::BTreeMap::from([
            ("accent".to_string(), "#8fbf93".to_string()),
            ("background".to_string(), "#101010".to_string()),
            ("css".to_string(), "red".to_string()),
            (
                "surface".to_string(),
                "url(https://example.com)".to_string(),
            ),
            ("border".to_string(), "#+fffff".to_string()),
        ]);
        let theme = HermesTheme::default().with_extension_colors(&colors);
        assert_eq!(theme.accent_blue, rgb(0x8fbf93));
        assert_eq!(theme.mockup_canvas, rgb(0x101010));
        assert_eq!(theme.mockup_surface, HermesTheme::default().mockup_surface);
        assert_eq!(theme.mockup_border, HermesTheme::default().mockup_border);
        assert_eq!(theme.preset, ThemePreset::Hermes);
    }

    #[test]
    fn test_typography_hierarchy() {
        let theme = HermesTheme::default();
        assert_eq!(theme.title_size(), px(16.0));
        assert_eq!(theme.title_weight(), TITLE_WEIGHT);
        assert_eq!(theme.font_sans()[0].as_ref(), SANS_PRIMARY);
        #[cfg(target_os = "macos")]
        assert_eq!(
            SANS_PRIMARY, ".SystemUIFont",
            "macOS draws UI text in SF Pro"
        );
        assert_eq!(theme.body_size(), px(14.0));
        assert_eq!(theme.body_weight(), FontWeight::NORMAL);
        assert_eq!(theme.code_size(), px(12.0));
        assert_eq!(theme.caption_size(), px(12.0));

        assert!(theme
            .font_mono()
            .iter()
            .any(|f| f.as_ref() == "JetBrains Mono"));
        assert!(theme
            .font_sans()
            .iter()
            .any(|f| f.as_ref() == "-apple-system"));
        assert!(theme.font_serif().iter().any(|f| f.as_ref() == "Charter"));
    }

    #[test]
    fn claude_harness_branding_switches_palette_but_never_typography() {
        let base = HermesTheme::default();
        let hex = base.clone().with_harness_branding("hex");
        assert_eq!(hex, base);

        let claude = base.with_harness_branding("claude-native");
        assert_eq!(claude.accent_blue, rgb(0xd97757));
        assert_ne!(claude.mockup_canvas, hex.mockup_canvas);
        // Metrics must stay identical so a harness switch cannot reflow text.
        assert_eq!(claude.typography, hex.typography);

        // WCAG legibility checks across Claude warm obsidian surfaces.
        for bg in [
            claude.mockup_canvas,
            claude.mockup_body,
            claude.mockup_sidebar,
            claude.mockup_surface,
            claude.mockup_surface_raised,
            claude.mockup_pill,
            claude.mockup_dock,
        ] {
            assert!(contrast_ratio(claude.mockup_text_bright, bg) >= 9.0);
            assert!(contrast_ratio(claude.mockup_text_base, bg) >= 7.0);
            assert!(contrast_ratio(claude.mockup_text_muted, bg) >= 4.5);
            assert!(contrast_ratio(claude.mockup_text_dim, bg) >= 4.5);
            assert!(contrast_ratio(claude.accent_blue(), bg) >= 4.5);
        }

        let acp_claude = HermesTheme::default().with_harness_branding("claude-acp");
        assert_eq!(acp_claude, claude);
    }

    #[test]
    fn harness_theme_lerp_crossfades_endpoints_and_mid_flight() {
        let hex = HermesTheme::default();
        let claude = HermesTheme::default().with_harness_branding("claude-native");
        assert_eq!(HermesTheme::lerp(&hex, &claude, 0.0), hex);
        assert_eq!(HermesTheme::lerp(&hex, &claude, 1.0), claude);

        let mid = HermesTheme::lerp(&hex, &claude, 0.5);
        assert_ne!(mid.accent_blue, hex.accent_blue);
        assert_ne!(mid.accent_blue, claude.accent_blue);
        assert_ne!(mid.mockup_canvas, hex.mockup_canvas);
        assert_ne!(mid.mockup_canvas, claude.mockup_canvas);
    }

    #[test]
    fn border_and_elevation_tokens_define_hierarchy() {
        let theme = HermesTheme::default();
        assert_eq!(BorderTokens::DEFAULT, 1.0);
        assert_eq!(BorderTokens::EMPHASIS, 2.0);
        assert_eq!(BorderTokens::FOCUS_RING, 2.0);

        let popover = ElevationTokens::popover_shadow(&theme);
        let modal = ElevationTokens::modal_shadow(&theme);
        assert_eq!(popover.len(), 2);
        assert_eq!(modal.len(), 2);
        assert!(modal[0].blur_radius > popover[0].blur_radius);
        assert!(modal[0].offset.y > popover[0].offset.y);
    }

    #[test]
    fn unified_type_scale_derives_prose_and_table_line_heights() {
        let standard = HermesTheme::configured_with_text_scale(
            ThemePreset::Hermes,
            InterfaceDensity::Comfortable,
            InterfaceTextSize::Standard,
        );
        let large = HermesTheme::configured_with_text_scale(
            ThemePreset::Hermes,
            InterfaceDensity::Comfortable,
            InterfaceTextSize::ExtraLarge,
        );
        assert_eq!(
            standard.prose_line_height(0),
            px(MockupTypeScale::BASE_LINE_HEIGHT)
        );
        assert_eq!(
            standard.table_line_height(),
            px(MockupTypeScale::DIFF_LINE_HEIGHT)
        );
        assert!(large.prose_line_height(0) > standard.prose_line_height(0));
        assert!(large.prose_line_height(1) > large.prose_line_height(2));
        assert!(large.table_line_height() > standard.table_line_height());
    }

    #[test]
    fn no_raw_color_literals_outside_theme() {
        fn scan_dir(dir: &std::path::Path, violations: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("read src dir") {
                let entry = entry.expect("dir entry");
                let path = entry.path();
                if path.is_dir() {
                    scan_dir(&path, violations);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if file_name == "theme.rs" || file_name == "tests.rs" {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("read source file");
                let mut pending_test = false;
                let mut in_test = false;
                let mut test_depth: usize = 0;
                for (idx, line) in text.lines().enumerate() {
                    let trimmed = line.trim();
                    if trimmed.contains("#[cfg(test)]") {
                        pending_test = true;
                        continue;
                    }
                    if pending_test && !in_test {
                        let opens = trimmed.matches('{').count();
                        let closes = trimmed.matches('}').count();
                        if opens > 0 {
                            in_test = true;
                            test_depth = opens.saturating_sub(closes);
                            pending_test = false;
                            if test_depth == 0 {
                                in_test = false;
                            }
                            continue;
                        }
                        if trimmed.ends_with(';') {
                            pending_test = false;
                        }
                        continue;
                    }
                    if in_test {
                        test_depth = test_depth
                            .saturating_add(trimmed.matches('{').count())
                            .saturating_sub(trimmed.matches('}').count());
                        if test_depth == 0 {
                            in_test = false;
                        }
                        continue;
                    }
                    if trimmed.starts_with("//") {
                        continue;
                    }
                    if line.contains("rgb(0x") || line.contains("rgba(0x") {
                        violations.push(format!("{}:{}: {}", path.display(), idx + 1, trimmed));
                    }
                }
            }
        }

        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut violations = Vec::new();
        scan_dir(&src_dir, &mut violations);
        assert!(
            violations.is_empty(),
            "raw rgb(0x/rgba(0x literals found outside theme.rs:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn ui_token_ratchet_and_dense_hierarchy_guards() {
        fn collect_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read ui dir") {
                let path = entry.expect("ui entry").path();
                if path.is_dir() {
                    collect_rs(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }

        let ui_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut files = Vec::new();
        collect_rs(&ui_dir, &mut files);

        let mut raw_text_px = 0usize;
        let mut raw_space_px = 0usize;
        let mut raw_rounded_px = 0usize;
        let mut tiny_labels = Vec::new();
        let mut non_standard_icons = Vec::new();

        for path in files {
            let text = std::fs::read_to_string(&path).expect("read ui source");
            let prod = text.split("#[cfg(test)]").next().unwrap_or("");
            for (idx, line) in prod.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//") {
                    continue;
                }
                if let Some(pos) = trimmed.find(".text_size(px(") {
                    let after = &trimmed[pos + ".text_size(px(".len()..];
                    if let Some(end) = after.find(')') {
                        let inner = &after[..end];
                        if inner.starts_with(|c: char| c.is_ascii_digit()) {
                            raw_text_px += 1;
                        }
                        if let Ok(val) = inner.parse::<f32>() {
                            if val < 11.0 {
                                tiny_labels.push(format!(
                                    "{}:{}: {}",
                                    path.display(),
                                    idx + 1,
                                    val
                                ));
                            }
                        }
                    }
                }
                if let Some(pos) = trimmed.find(".text_size(theme.font(") {
                    let after = &trimmed[pos + ".text_size(theme.font(".len()..];
                    if let Some(end) = after.find(')') {
                        if let Ok(val) = after[..end].parse::<f32>() {
                            if val < 11.0 {
                                tiny_labels.push(format!(
                                    "{}:{}: {}",
                                    path.display(),
                                    idx + 1,
                                    val
                                ));
                            }
                        }
                    }
                }
                for prefix in [
                    ".px(px(", ".py(px(", ".p(px(", ".pt(px(", ".pb(px(", ".pl(px(", ".pr(px(",
                    ".gap(px(", ".mt(px(", ".mb(px(", ".ml(px(", ".mr(px(",
                ] {
                    if let Some(pos) = trimmed.find(prefix) {
                        let after = &trimmed[pos + prefix.len()..];
                        if after.starts_with(|c: char| c.is_ascii_digit()) {
                            raw_space_px += 1;
                        }
                    }
                }
                if let Some(pos) = trimmed.find(".rounded(px(") {
                    let after = &trimmed[pos + ".rounded(px(".len()..];
                    if after.starts_with(|c: char| c.is_ascii_digit()) {
                        raw_rounded_px += 1;
                    }
                }
                if let Some(pos) = trimmed.find("icon_svg(") {
                    let after = &trimmed[pos + "icon_svg(".len()..];
                    if let Some(comma) = after.find(',') {
                        let rest = after[comma + 1..].trim_start();
                        if let Some(close) = rest.find(')') {
                            if let Ok(sz) = rest[..close].trim().parse::<f32>() {
                                if !matches!(sz, 12.0 | 14.0 | 16.0) {
                                    non_standard_icons.push(format!(
                                        "{}:{}: {}",
                                        path.display(),
                                        idx + 1,
                                        sz
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }

        assert!(
            tiny_labels.is_empty(),
            "dense labels below 11px found in src/ui:\n{}",
            tiny_labels.join("\n")
        );
        assert!(
            non_standard_icons.is_empty(),
            "non-standard icon_svg sizes (expected 12/14/16px) found:\n{}",
            non_standard_icons.join("\n")
        );
        assert!(
            raw_text_px <= 220,
            "raw .text_size(px(N)) ratchet exceeded (expected <= 220, got {raw_text_px})"
        );
        assert!(
            raw_space_px <= 430,
            "raw spacing (px(N)) ratchet exceeded (expected <= 430, got {raw_space_px})"
        );
        assert!(
            raw_rounded_px <= 135,
            "raw .rounded(px(N)) ratchet exceeded (expected <= 135, got {raw_rounded_px})"
        );
    }
}
