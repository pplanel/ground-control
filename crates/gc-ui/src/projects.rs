//! Projects as cards: what each one is up to, at a glance.

use gc_domain::member::Presence;
use gc_domain::signal::Tone;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use unicode_width::UnicodeWidthStr;

use crate::marker::Marker;
use crate::text::truncate;
use crate::theme::Theme;

/// One project as its card shows it:
///
/// ```text
/// ✗ claude-mesh        !1 3
///   ⎇ fix/tail-race
///   ● Duncan ● tail-fix
/// ```
///
/// The first line carries the status marker (the tone of the signal
/// cards lead with, such as CI), the name (bright while something is
/// unread) and the badges; then the branch, then each agent with its
/// presence. A card is always three lines, so cards line up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCard {
    /// The project's name.
    pub name: String,
    /// The tone of the signal cards lead with, such as CI; quiet when no
    /// plugged connector says.
    pub status: Tone,
    /// The branch checked out, if known.
    pub branch: Option<String>,
    /// The agents working on it, with what each is doing.
    pub agents: Vec<(String, Presence)>,
    /// Messages in its room not read yet.
    pub unread: usize,
    /// Permission requests in its room waiting for a decision.
    pub needs_you: usize,
}

impl ProjectCard {
    /// The card's three lines at `width`. Every card has all three, with a
    /// quiet placeholder where there is nothing to say, so cards line up.
    pub(crate) fn text(&self, width: usize, theme: &Theme) -> Text<'static> {
        let icon = theme.icons.branch;
        let branch = match &self.branch {
            Some(branch) => Span::styled(
                truncate(branch, width.saturating_sub(3 + icon.width())),
                theme.text_subtle,
            ),
            None => Span::styled("no branch", theme.offline),
        };
        let branch = Line::from(vec![
            Span::raw("  "),
            Span::styled(icon, theme.text_subtle),
            Span::raw(" "),
            branch,
        ]);

        let mut agents = vec![Span::raw(" ")];
        if self.agents.is_empty() {
            agents.push(Span::styled(" no agents", theme.offline));
        }
        for (name, presence) in &self.agents {
            agents.extend([
                Span::raw(" "),
                presence.span(theme),
                Span::raw(" "),
                Span::styled(name.clone(), theme.text),
            ]);
        }
        Text::from(vec![self.title(width, theme), branch, Line::from(agents)])
    }

    fn title(&self, width: usize, theme: &Theme) -> Line<'static> {
        let badges = crate::badges::spans(self.needs_you, self.unread, theme);
        let badges_width = Line::from(badges.clone()).width();
        let name = truncate(
            &self.name,
            width.saturating_sub(2 + badges_width + usize::from(badges_width > 0)),
        );
        let name_style = Style::new()
            .fg(if self.unread > 0 {
                theme.text_strong
            } else {
                theme.text
            })
            .add_modifier(Modifier::BOLD);
        let gap = width.saturating_sub(2 + name.width() + badges_width);
        let mut spans = vec![
            self.status.span(theme),
            Span::raw(" "),
            Span::styled(name, name_style),
            Span::raw(" ".repeat(gap)),
        ];
        spans.extend(badges);
        Line::from(spans)
    }
}
