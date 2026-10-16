//! Projects as cards: what each one is up to, at a glance.

use gc_domain::member::Presence;
use gc_domain::project::CiState;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{List, ListItem, Widget};
use unicode_width::UnicodeWidthStr;

use crate::marker::Marker;
use crate::text::truncate;
use crate::theme::Theme;

/// One project as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCard {
    /// The project's name.
    pub name: String,
    /// Its latest CI run.
    pub ci: CiState,
    /// The branch checked out, if known.
    pub branch: Option<String>,
    /// The agents working on it, with what each is doing.
    pub agents: Vec<(String, Presence)>,
    /// Messages in its room not read yet.
    pub unread: usize,
    /// Permission requests in its room waiting for a decision.
    pub needs_you: usize,
}

/// Project cards, one under the other with a blank line between:
///
/// ```text
/// ✗ claude-mesh        !1 3
///   ⎇ fix/tail-race
///   ● Duncan ● tail-fix
/// ```
///
/// The first line carries the CI marker, the name (bright while something
/// is unread) and the badges; then the branch, then each agent with its
/// presence. Lines with nothing to say are left out.
#[derive(Debug, Clone, Copy)]
pub struct ProjectList<'a> {
    cards: &'a [ProjectCard],
    theme: &'a Theme,
}

impl<'a> ProjectList<'a> {
    /// Cards for `cards` in `theme`.
    pub fn new(cards: &'a [ProjectCard], theme: &'a Theme) -> Self {
        Self { cards, theme }
    }

    /// Rows the cards take, blank separators included.
    pub fn height(&self) -> u16 {
        let lines: usize = self
            .cards
            .iter()
            .map(|c| 1 + usize::from(c.branch.is_some()) + usize::from(!c.agents.is_empty()))
            .sum();
        (lines + self.cards.len().saturating_sub(1)) as u16
    }

    fn card(&self, card: &ProjectCard, width: usize, last: bool) -> ListItem<'static> {
        let theme = self.theme;
        let mut lines = vec![self.title(card, width)];
        if let Some(branch) = &card.branch {
            let icon = theme.icons.branch;
            let room = width.saturating_sub(3 + icon.width());
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(icon, theme.text_subtle),
                Span::raw(" "),
                Span::styled(truncate(branch, room), theme.text_subtle),
            ]));
        }
        if !card.agents.is_empty() {
            let mut spans = vec![Span::raw(" ")];
            for (name, presence) in &card.agents {
                spans.extend([
                    Span::raw(" "),
                    presence.span(theme),
                    Span::raw(" "),
                    Span::styled(name.clone(), theme.text),
                ]);
            }
            lines.push(Line::from(spans));
        }
        if !last {
            lines.push(Line::default());
        }
        ListItem::new(Text::from(lines))
    }

    fn title(&self, card: &ProjectCard, width: usize) -> Line<'static> {
        let theme = self.theme;
        let mut badges = Vec::new();
        if card.needs_you > 0 {
            let style = Style::new()
                .fg(theme.attention)
                .add_modifier(Modifier::BOLD);
            badges.push(Span::styled(format!("!{}", card.needs_you), style));
        }
        if card.unread > 0 {
            if !badges.is_empty() {
                badges.push(Span::raw(" "));
            }
            badges.push(Span::styled(card.unread.to_string(), theme.text_subtle));
        }
        let badges_width = Line::from(badges.clone()).width();
        let name = truncate(
            &card.name,
            width.saturating_sub(2 + badges_width + usize::from(badges_width > 0)),
        );
        let name_style = Style::new()
            .fg(if card.unread > 0 {
                theme.text_strong
            } else {
                theme.text
            })
            .add_modifier(Modifier::BOLD);
        let gap = width.saturating_sub(2 + name.width() + badges_width);
        let mut spans = vec![
            card.ci.span(theme),
            Span::raw(" "),
            Span::styled(name, name_style),
            Span::raw(" ".repeat(gap)),
        ];
        spans.extend(badges);
        Line::from(spans)
    }
}

impl Widget for ProjectList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = area.width as usize;
        let last = self.cards.len().saturating_sub(1);
        let items: Vec<ListItem> = self
            .cards
            .iter()
            .enumerate()
            .map(|(i, card)| self.card(card, width, i == last))
            .collect();
        Widget::render(List::new(items), area, buf);
    }
}
