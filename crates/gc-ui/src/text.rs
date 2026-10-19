//! Text measuring and wrapping helpers shared by the widgets.

use textwrap::{Options, WordSplitter};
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

/// `values` as a sparkline, a block a value, each as tall as it is
/// against the greatest; nothing is the lowest block.
///
/// ```
/// use gc_ui::text::spark;
///
/// assert_eq!(spark(&[0, 1, 4, 2, 8, 6, 1]), "▁▂▅▃█▆▂");
/// assert_eq!(spark(&[0, 0]), "▁▁");
/// ```
pub fn spark(values: &[u64]) -> String {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let top = values.iter().copied().max().unwrap_or(0).max(1);
    values
        .iter()
        .map(|&v| {
            let step = (u128::from(v) * 7 + u128::from(top) / 2) / u128::from(top);
            BLOCKS[usize::try_from(step).unwrap_or(7).min(7)]
        })
        .collect()
}

/// Wraps `text` into lines of at most `width` columns, where the first
/// line starts after something `head` columns wide (an author, a marker).
/// Words never break at hyphens; a word longer than a line is split.
///
/// ```
/// use gc_ui::text::wrap_after;
///
/// // "Liet " is drawn before the text, so the first line has 5 fewer columns.
/// assert_eq!(wrap_after(5, "Domain crate is in; presenters next.", 20),
///            ["Domain crate is", "in; presenters next."]);
/// ```
pub fn wrap_after(head: usize, text: &str, width: usize) -> Vec<String> {
    let head_room = " ".repeat(head);
    let options = Options::new(width.max(1))
        .initial_indent(&head_room)
        .word_splitter(WordSplitter::NoHyphenation);
    let mut lines: Vec<String> = textwrap::wrap(text, options)
        .into_iter()
        .map(|l| l.into_owned())
        .collect();
    if let Some(first) = lines.first_mut() {
        *first = first.trim_start().to_string();
    }
    lines
}
