//! The command bar: one input, always on screen, for chat and commands.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Widget};
use ratatui_textarea::TextArea;

use crate::theme::Theme;

/// Rows the bar takes: the input and its border.
pub const HEIGHT: u16 = 3;

const PROMPT: &str = " ❯ ";
const PLACEHOLDER: &str = "i to write · / for a command";

/// A rounded box titled with where the text goes (the lobby, a room),
/// holding a `❯` prompt and the input. While focused its border lights up
/// and the cursor shows; otherwise an empty bar shows how to start.
#[derive(Debug, Clone, Copy)]
pub struct CommandBar<'a> {
    input: &'a TextArea<'static>,
    context: &'a str,
    focused: bool,
    theme: &'a Theme,
}

impl<'a> CommandBar<'a> {
    /// A bar over `input`, titled `context`, in `theme`.
    pub fn new(input: &'a TextArea<'static>, context: &'a str, theme: &'a Theme) -> Self {
        Self {
            input,
            context,
            focused: false,
            theme,
        }
    }

    /// Whether the bar has the keyboard (Insert mode).
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }
}

impl Widget for CommandBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let accent = if self.focused {
            theme.primary
        } else {
            theme.separator
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(accent)
            .title(Line::styled(
                format!(" {} ", self.context),
                theme.text_subtle,
            ))
            .style(Style::new().bg(theme.background));
        let inner = block.inner(area);
        block.render(area, buf);

        let [prompt, text] =
            Layout::horizontal([Constraint::Length(3), Constraint::Fill(1)]).areas(inner);
        let prompt_style = if self.focused {
            theme.secondary
        } else {
            theme.text_subtle
        };
        Line::styled(PROMPT, prompt_style).render(prompt, buf);

        let mut input = self.input.clone();
        input.set_style(Style::new().fg(theme.text));
        input.set_cursor_line_style(Style::new());
        input.set_cursor_style(if self.focused {
            Style::new().add_modifier(Modifier::REVERSED)
        } else {
            Style::new()
        });
        input.set_placeholder_text(if self.focused { "" } else { PLACEHOLDER });
        input.set_placeholder_style(Style::new().fg(theme.text_subtle));
        Widget::render(&input, text, buf);
    }
}
