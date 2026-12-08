//! Embedded fonts.
//!
//! - Inter (SIL OFL 1.1, `assets/fonts/Inter-OFL.txt`) is the UI font on
//!   Windows and Linux. macOS draws UI text in its system font, SF Pro, which
//!   may not be shipped or used off Apple platforms.
//! - Fragment Mono (SIL OFL 1.1) is the code font everywhere.
//!
//! The Windows text system (DirectWrite) accepts TTF/OTF only, so these are
//! static TTFs. Each weight of a family shares one family name; the text
//! system picks the nearest weight within the family.

use std::borrow::Cow;

use gpui::{App, Result};

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");
const FRAGMENT_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/FragmentMono-Regular.ttf");
const FRAGMENT_MONO_ITALIC: &[u8] = include_bytes!("../assets/fonts/FragmentMono-Italic.ttf");

/// Registers the embedded fonts with the text system.
pub fn load_embedded_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(INTER_REGULAR),
        Cow::Borrowed(INTER_MEDIUM),
        Cow::Borrowed(INTER_SEMIBOLD),
        Cow::Borrowed(INTER_BOLD),
        Cow::Borrowed(FRAGMENT_MONO_REGULAR),
        Cow::Borrowed(FRAGMENT_MONO_ITALIC),
    ])
}

/// Returns the embedded bytes for one of the bundled font files, by name.
pub fn embedded_font(name: &str) -> Option<&'static [u8]> {
    match name {
        "Inter-Regular.ttf" => Some(INTER_REGULAR),
        "Inter-Medium.ttf" => Some(INTER_MEDIUM),
        "Inter-SemiBold.ttf" => Some(INTER_SEMIBOLD),
        "Inter-Bold.ttf" => Some(INTER_BOLD),
        "FragmentMono-Regular.ttf" => Some(FRAGMENT_MONO_REGULAR),
        "FragmentMono-Italic.ttf" => Some(FRAGMENT_MONO_ITALIC),
        _ => None,
    }
}
