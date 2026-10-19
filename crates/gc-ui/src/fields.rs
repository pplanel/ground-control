//! Labelled values that wrap, for reading one thing in detail: a quiet
//! label column, and each value wrapped under itself, never cut, as the
//! inspector shows a selected row's cells or an agent.
//!
//! ```text
//! title   Fix the tail race in
//!         sync.rs
//! state   ● open
//! ```

use gc_domain::signal::Value;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use textwrap::{Options, WordSplitter};
use unicode_width::UnicodeWidthStr;

use crate::marker::Marker;
use crate::state::{StateRow, StateValue, presence_word};
use crate::theme::Theme;

/// The columns between a label and its value.
const GAP: usize = 2;

/// `rows` as labelled values in `theme`, each value wrapped to fit beside
/// its label.
#[derive(Debug, Clone, Copy)]
pub struct Fields<'a> {
    rows: &'a [StateRow],
    theme: &'a Theme,
}

impl<'a> Fields<'a> {
    /// The labelled values `rows`, in `theme`.
    pub fn new(rows: &'a [StateRow], theme: &'a Theme) -> Self {
        Self { rows, theme }
    }
}

/// How many lines `rows` take `width` columns wide.
///
/// ```
/// use gc_ui::fields::height;
/// use gc_ui::state::{StateRow, StateValue};
///
/// let row = |label: &str, text: &str| StateRow {
///     label: label.into(),
///     value: StateValue::Text(text.into()),
/// };
/// let rows = [row("title", "Fix the tail race in sync.rs"), row("state", "open")];
/// assert_eq!(height(&rows, 40), 2);
/// assert_eq!(height(&rows, 28), 3, "the title wraps under itself");
/// ```
pub fn height(rows: &[StateRow], width: u16) -> u16 {
    let lines = lines(rows, width, &Theme::default()).len();
    u16::try_from(lines).unwrap_or(u16::MAX)
}

/// A value's mark, if it has one, its text, and how the text looks.
fn parts(value: &StateValue, theme: &Theme) -> (Option<Span<'static>>, String, Style) {
    let plain = Style::new().fg(theme.text);
    match value {
        StateValue::Text(text) | StateValue::Signal(Value::Text(text)) => {
            (None, text.clone(), plain)
        }
        StateValue::Signal(Value::Count(n)) => (None, n.to_string(), plain),
        StateValue::Signal(Value::Status { tone, text }) => {
            (Some(tone.span(theme)), text.clone(), tone.style(theme))
        }
        StateValue::Presence(presence) => {
            (Some(presence.span(theme)), presence_word(presence), plain)
        }
        StateValue::Count { n, .. } => (None, n.to_string(), plain),
    }
}

/// `rows` laid out `width` columns wide: each label once, its value's
/// mark beside it, and the value's text wrapped under itself.
fn lines(rows: &[StateRow], width: u16, theme: &Theme) -> Vec<Line<'static>> {
    let label_width = rows.iter().map(|r| r.label.width()).max().unwrap_or(0);
    let mut lines = Vec::new();
    for row in rows {
        let (mark, text, style) = parts(&row.value, theme);
        // A mark and the space after it.
        let marked = mark.as_ref().map_or(0, |m| m.content.width() + 1);
        let indent = label_width + GAP + marked;
        let room = usize::from(width).saturating_sub(indent).max(1);
        let options = Options::new(room).word_splitter(WordSplitter::NoHyphenation);
        let wrapped = textwrap::wrap(&text, options);
        for (i, part) in wrapped.iter().enumerate() {
            let mut spans = Vec::new();
            if i == 0 {
                spans.push(Span::styled(
                    format!("{:<label_width$}{:GAP$}", row.label, ""),
                    theme.text_subtle,
                ));
                if let Some(mark) = &mark {
                    spans.extend([mark.clone(), Span::raw(" ")]);
                }
            } else {
                spans.push(Span::raw(" ".repeat(indent)));
            }
            spans.push(Span::styled(part.to_string(), style));
            lines.push(Line::from(spans));
        }
    }
    lines
}

impl Widget for Fields<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(lines(self.rows, area.width, self.theme)).render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use gc_domain::signal::Tone;

    use super::*;

    #[test]
    fn values_wrap_under_themselves_after_their_mark() {
        let rows = [
            StateRow {
                label: "state".into(),
                value: StateValue::Signal(Value::Status {
                    tone: Tone::Bad,
                    text: "failed on aarch64".into(),
                }),
            },
            StateRow {
                label: "by".into(),
                value: StateValue::Text("Liet".into()),
            },
        ];
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 18, 3));
        Fields::new(&rows, &theme).render(buf.area, &mut buf);
        let line = |y: u16| {
            (0..18)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        };
        let mark = Tone::Bad.span(&theme).content.to_string();
        assert_eq!(line(0), format!("state  {mark} failed on"));
        assert_eq!(line(1), "         aarch64");
        assert_eq!(line(2), "by     Liet");
    }
}
