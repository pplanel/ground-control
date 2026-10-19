//! A project's header: what it is, where, and how its working copy stands.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

use crate::picture::Picture;
use crate::theme::Theme;

/// Between the header's parts.
const GAP: &str = "   ";

/// What the header shows; a part that is `None` or zero stays out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectHeader {
    /// The project's name.
    pub name: String,
    /// Its logo, made to fit the header's row; without one, the
    /// project's glyph stands in.
    pub icon: Option<Picture>,
    /// Where in the project you are, after its name: the open tab, and
    /// the page shown when the tab has several (`Linear`, `Issues`).
    pub trail: Vec<String>,
    /// Where its working copy is, as shown: `~/src/ground-control`.
    pub path: Option<String>,
    /// Its repository, `owner/name`.
    pub repository: Option<String>,
    /// The branch checked out.
    pub branch: Option<String>,
    /// Commits ahead of its upstream.
    pub ahead: u32,
    /// Commits behind its upstream.
    pub behind: u32,
    /// Files changed in the working copy.
    pub dirty: u32,
    /// Other working copies, such as agents' worktrees.
    pub worktrees: u32,
    /// What waits for you in the project.
    pub needs_you: usize,
}

/// One line: the project's logo (or glyph), its name and where in it you
/// are, its path, repository, branch with how it stands, its worktrees,
/// and on the right what needs you. Where the line is short, the
/// worktrees, the path and then the repository give way, in that order.
///
/// ```text
/// ◈ claude-mesh › Linear › Issues   ~/src/claude-mesh   pplanel/claude-mesh   fix/tail-race ↑9 ↓1 ●2   ⎇ 1      1 needs you
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Header<'a> {
    header: &'a ProjectHeader,
    theme: &'a Theme,
}

impl<'a> Header<'a> {
    /// The header for `header`, in `theme`.
    pub fn new(header: &'a ProjectHeader, theme: &'a Theme) -> Self {
        Self { header, theme }
    }

    /// The parts after the name, in order, each with whether it gives way
    /// when the line is short (and how early: lower goes first).
    fn parts(&self) -> Vec<(Option<u8>, Vec<Span<'static>>)> {
        let (h, theme) = (self.header, self.theme);
        let mut parts = Vec::new();
        if let Some(path) = &h.path {
            parts.push((Some(1), vec![Span::styled(path.clone(), theme.text_subtle)]));
        }
        if let Some(repository) = &h.repository {
            parts.push((Some(2), vec![Span::styled(repository.clone(), theme.text)]));
        }
        if let Some(branch) = &h.branch {
            let mut spans = vec![Span::styled(branch.clone(), theme.text_strong)];
            let counts = [
                ("↑", h.ahead, theme.text),
                ("↓", h.behind, theme.text),
                ("●", h.dirty, theme.warning),
            ];
            for (sign, n, color) in counts {
                if n > 0 {
                    spans.push(Span::styled(format!(" {sign}{n}"), color));
                }
            }
            parts.push((None, spans));
        }
        if h.worktrees > 0 {
            parts.push((
                Some(0),
                vec![Span::styled(
                    format!("{} {}", theme.icons.branch, h.worktrees),
                    theme.text_subtle,
                )],
            ));
        }
        parts
    }
}

/// How wide `spans` are.
fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

impl Widget for Header<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let h = self.header;
        // The logo is drawn over blanks kept for it.
        let icon = h.icon.as_ref().map(|icon| {
            let width = icon.size().width.min(area.width);
            (
                icon,
                Rect {
                    width,
                    height: 1,
                    ..area
                },
            )
        });
        let slot = match icon {
            Some((_, at)) => Span::raw(" ".repeat(usize::from(at.width) + 1)),
            None => Span::styled(format!("{} ", theme.icons.project), theme.primary),
        };
        let mut left = vec![
            slot,
            Span::styled(
                h.name.clone(),
                Style::new()
                    .fg(theme.text_strong)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        for step in &h.trail {
            left.push(Span::styled(" › ", theme.text_subtle));
            left.push(Span::styled(step.clone(), theme.text));
        }
        let right = if h.needs_you > 0 {
            vec![Span::styled(
                format!("{} needs you", h.needs_you),
                Style::new()
                    .fg(theme.attention)
                    .add_modifier(Modifier::BOLD),
            )]
        } else {
            Vec::new()
        };
        let mut parts = self.parts();
        let beside = if right.is_empty() {
            0
        } else {
            width(&right) + GAP.width()
        };
        let room = usize::from(area.width).saturating_sub(beside);
        let total = |parts: &[(Option<u8>, Vec<Span>)]| {
            width(&left)
                + parts
                    .iter()
                    .map(|(_, s)| GAP.width() + width(s))
                    .sum::<usize>()
        };
        while total(&parts) > room {
            let first = parts
                .iter()
                .enumerate()
                .filter_map(|(i, (order, _))| order.map(|o| (o, i)))
                .min();
            match first {
                Some((_, i)) => {
                    parts.remove(i);
                }
                None => break,
            }
        }
        for (_, spans) in parts {
            left.push(Span::raw(GAP));
            left.extend(spans);
        }
        Line::from(left).render(area, buf);
        if let Some((icon, at)) = icon {
            icon.render(at, buf);
        }
        let right_width = u16::try_from(width(&right)).unwrap_or(u16::MAX);
        if !right.is_empty() && right_width < area.width {
            let at = Rect {
                x: area.right() - right_width,
                width: right_width,
                ..area
            };
            Line::from(right).render(at, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(header: &ProjectHeader, width: u16) -> String {
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, width, 1));
        Header::new(header, &theme).render(buf.area, &mut buf);
        (0..width)
            .map(|x| buf[(x, 0)].symbol().to_string())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    fn mesh() -> ProjectHeader {
        ProjectHeader {
            name: "claude-mesh".into(),
            icon: None,
            trail: Vec::new(),
            path: Some("~/src/claude-mesh".into()),
            repository: Some("pplanel/claude-mesh".into()),
            branch: Some("main".into()),
            ahead: 9,
            behind: 0,
            dirty: 2,
            worktrees: 2,
            needs_you: 1,
        }
    }

    #[test]
    fn only_counts_that_are_not_zero_show() {
        assert_eq!(
            line(&mesh(), 100),
            "◈ claude-mesh   ~/src/claude-mesh   pplanel/claude-mesh   main ↑9 ●2   ⎇ 2               1 needs you"
        );
    }

    #[test]
    fn worktrees_then_the_path_then_the_repository_give_way() {
        assert_eq!(
            line(&mesh(), 80),
            "◈ claude-mesh   pplanel/claude-mesh   main ↑9 ●2                     1 needs you"
        );
        assert_eq!(
            line(&mesh(), 40),
            "◈ claude-mesh   main ↑9 ●2   1 needs you"
        );
    }

    #[test]
    fn a_project_known_by_name_only_shows_its_name() {
        let header = ProjectHeader {
            name: "airshell".into(),
            ..ProjectHeader::default()
        };
        assert_eq!(line(&header, 40), "◈ airshell");
    }

    #[test]
    fn a_logo_takes_the_glyphs_place() {
        let red = gc_domain::project::Logo::new(1, 1, vec![255, 0, 0, 255]).expect("a pixel");
        let icon = crate::picture::Graphics::default()
            .picture(&red, ratatui::layout::Size::new(2, 1))
            .expect("a picture");
        let header = ProjectHeader {
            name: "airshell".into(),
            icon: Some(icon),
            ..ProjectHeader::default()
        };
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 1));
        Header::new(&header, &theme).render(buf.area, &mut buf);
        assert_eq!(buf[(0, 0)].fg, ratatui::style::Color::Rgb(255, 0, 0));
        assert_eq!(buf[(1, 0)].fg, ratatui::style::Color::Rgb(255, 0, 0));
        let text = line(&header, 20);
        assert!(!text.contains('◈'), "{text}");
        assert_eq!(text.chars().skip(2).collect::<String>(), " airshell");
    }

    #[test]
    fn the_trail_follows_the_name_and_stays_when_the_line_is_short() {
        let header = ProjectHeader {
            trail: vec!["Linear".into(), "Issues".into()],
            ..mesh()
        };
        assert_eq!(
            line(&header, 60),
            "◈ claude-mesh › Linear › Issues   main ↑9 ●2     1 needs you"
        );
    }
}
