//! The badges on the right of a project or room: `!2 4`.

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::theme::Theme;

/// `!needs_you` in the attention color, then `unread` as a quiet count;
/// zeros are left out.
pub(crate) fn spans(needs_you: usize, unread: usize, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    if needs_you > 0 {
        let style = Style::new()
            .fg(theme.attention)
            .add_modifier(Modifier::BOLD);
        spans.push(Span::styled(format!("!{needs_you}"), style));
    }
    if unread > 0 {
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(unread.to_string(), theme.text_subtle));
    }
    spans
}
