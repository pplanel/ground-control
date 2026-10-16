//! Text measuring helpers shared by the widgets.

use unicode_truncate::UnicodeTruncateStr;
use unicode_width::UnicodeWidthStr;

/// `s` cut to at most `width` columns, ending in `…` when it was cut, like
/// `ansi.Truncate(s, width, "…")` in lipgloss.
///
/// ```
/// use gc_ui::text::truncate;
///
/// assert_eq!(truncate("error: connection refused", 20), "error: connection r…");
/// assert_eq!(truncate("short", 20), "short");
/// ```
pub fn truncate(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let (head, _) = s.unicode_truncate(width.saturating_sub(1));
    format!("{head}…")
}
