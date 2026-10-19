//! Tokens of the default theme: charmtone colors as Crush uses them, and
//! the icon set.
//!
//! Each color field names the role it plays, and its doc names the
//! charmtone color or Crush style it comes from.

use std::str::FromStr;

use ratatui::style::Color;

use crate::icons::Icons;

/// The colors and icons every widget draws with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    /// Terminal background (charmtone Pepper).
    pub background: Color,
    /// Primary brand color: diagonals, version, gradient end (charmtone Charple).
    pub primary: Color,
    /// Secondary brand color: gradient start, scrollbar thumb (charmtone Dolly).
    pub secondary: Color,
    /// Ordinary text: titles, names, paths (charmtone Squid).
    pub text: Color,
    /// Text that must stand out, such as a model or member name.
    pub text_strong: Color,
    /// Quiet text: section titles, status, counts, hints.
    pub text_subtle: Color,
    /// Rules and scrollbar tracks (charmtone Char).
    pub separator: Color,
    /// Behind the selected item of the focused panel, between the
    /// background and the separator.
    pub selection: Color,
    /// Good news: additions, online, done (charmtone Guac).
    pub success: Color,
    /// Removals and error counts.
    pub deletion: Color,
    /// Error state marker (charmtone Coral).
    pub error: Color,
    /// Offline or not started (charmtone Iron).
    pub offline: Color,
    /// Busy or starting (charmtone Citron).
    pub busy: Color,
    /// Waiting for a person to act (charmtone Tang).
    pub attention: Color,
    /// Disabled (charmtone Squid).
    pub disabled: Color,
    /// Warnings.
    pub warning: Color,
    /// Hints (charmtone Smoke).
    pub hint: Color,
    /// Information (charmtone Malibu).
    pub info: Color,
    /// Inline code in a message, on the separator color (charmtone Coral,
    /// as code reads in Crush's markdown).
    pub code: Color,
    /// Headings in a message (charmtone Malibu).
    pub heading: Color,
    /// Links in a message, underlined (charmtone Malibu).
    pub link: Color,
    /// The glyph for each role; plain Unicode unless the terminal is known
    /// to render Nerd Font glyphs.
    pub icons: Icons,
}

impl Default for Theme {
    fn default() -> Self {
        let c = |hex: &str| Color::from_str(hex).expect("theme colors are valid hex");
        Self {
            background: c("#201F26"),
            primary: c("#6B50FF"),
            secondary: c("#FF60FF"),
            text: c("#858392"),
            text_strong: c("#ECEBF0"),
            text_subtle: c("#605F6B"),
            separator: c("#3A3943"),
            selection: c("#2D2C35"),
            success: c("#12C78F"),
            deletion: c("#EB4268"),
            error: c("#FF577D"),
            offline: c("#4D4C57"),
            busy: c("#E8FF27"),
            attention: c("#FF985A"),
            disabled: c("#858392"),
            warning: c("#E8FE96"),
            hint: c("#BFBCC8"),
            info: c("#00A4FF"),
            code: c("#FF577D"),
            heading: c("#00A4FF"),
            link: c("#00A4FF"),
            icons: Icons::default(),
        }
    }
}
