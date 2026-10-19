//! How semantic states look: one glyph and one style each.
//!
//! Widgets never pick a glyph or a color for a state themselves; they ask
//! the state's [`Marker`], which takes both from the theme. Changing how
//! "failing" looks is a change here or in the theme only.

use gc_domain::member::Presence;
use gc_domain::message::{PermissionState, Source};
use gc_domain::page::Level;
use gc_domain::signal::Tone;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::theme::Theme;

/// A state that knows how it is drawn.
pub trait Marker {
    /// The glyph that stands for it, from `theme`'s icons.
    fn glyph(&self, theme: &Theme) -> &'static str;

    /// Its style in `theme`.
    fn style(&self, theme: &Theme) -> Style;

    /// The glyph, styled.
    fn span(&self, theme: &Theme) -> Span<'static> {
        Span::styled(self.glyph(theme), self.style(theme))
    }
}

impl Marker for Tone {
    fn glyph(&self, theme: &Theme) -> &'static str {
        let icons = &theme.icons;
        match self {
            Self::Quiet => icons.status_quiet,
            Self::Busy => icons.status_busy,
            Self::Good => icons.status_good,
            Self::Bad => icons.status_bad,
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        let color = match self {
            Self::Quiet => theme.offline,
            Self::Busy => theme.busy,
            Self::Good => theme.success,
            Self::Bad => theme.error,
        };
        Style::new().fg(color)
    }
}

impl Marker for Source {
    fn glyph(&self, theme: &Theme) -> &'static str {
        let icons = &theme.icons;
        match self {
            Self::Git => icons.git,
            Self::GitHub => icons.github,
            Self::Linear => icons.linear,
            Self::Ci => icons.ci,
            Self::Host => icons.host,
            Self::Process => icons.process,
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        Style::new().fg(theme.text_subtle)
    }
}

impl Marker for PermissionState {
    fn glyph(&self, theme: &Theme) -> &'static str {
        let icons = &theme.icons;
        match self {
            Self::Pending => icons.pending,
            Self::Approved => icons.approved,
            Self::Denied => icons.denied,
            Self::Withdrawn => icons.idle,
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        match self {
            Self::Pending => Style::new()
                .fg(theme.attention)
                .add_modifier(Modifier::BOLD),
            Self::Approved => Style::new().fg(theme.success),
            Self::Denied => Style::new().fg(theme.deletion),
            Self::Withdrawn => Style::new().fg(theme.offline),
        }
    }
}

impl Marker for Level {
    fn glyph(&self, theme: &Theme) -> &'static str {
        let icons = &theme.icons;
        match self {
            Self::Info => icons.status_quiet,
            Self::Decision => icons.pending,
            Self::Alert => icons.status_bad,
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        match self {
            Self::Info => Style::new().fg(theme.info),
            Self::Decision => Style::new()
                .fg(theme.attention)
                .add_modifier(Modifier::BOLD),
            Self::Alert => Style::new().fg(theme.error),
        }
    }
}

impl Marker for Presence {
    fn glyph(&self, theme: &Theme) -> &'static str {
        let icons = &theme.icons;
        match self {
            Self::Working | Self::Typing | Self::Running(_) | Self::Waiting => icons.active,
            Self::Idle => icons.idle,
            Self::Done => icons.done,
            Self::Gone => icons.offline,
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        let color = match self {
            Self::Working | Self::Typing | Self::Running(_) => theme.busy,
            Self::Waiting => theme.attention,
            Self::Idle => theme.offline,
            Self::Done => theme.success,
            Self::Gone => theme.offline,
        };
        Style::new().fg(color)
    }
}
