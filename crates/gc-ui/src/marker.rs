//! How semantic states look: one glyph and one style each.
//!
//! Widgets never pick colors for a state themselves; they ask the state's
//! [`Marker`]. Changing how "CI failing" looks is a change here only.

use gc_domain::member::Presence;
use gc_domain::message::{PermissionState, Source};
use gc_domain::project::CiState;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::theme::Theme;

/// A state that knows how it is drawn.
pub trait Marker {
    /// The glyph that stands for it.
    fn glyph(&self) -> &'static str;

    /// Its style in `theme`.
    fn style(&self, theme: &Theme) -> Style;

    /// The glyph, styled.
    fn span(&self, theme: &Theme) -> Span<'static> {
        Span::styled(self.glyph(), self.style(theme))
    }
}

impl Marker for CiState {
    fn glyph(&self) -> &'static str {
        match self {
            Self::Unknown => "·",
            Self::Running => "◐",
            Self::Passing => "✓",
            Self::Failing => "✗",
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        let color = match self {
            Self::Unknown => theme.offline,
            Self::Running => theme.busy,
            Self::Passing => theme.success,
            Self::Failing => theme.error,
        };
        Style::new().fg(color)
    }
}

impl Marker for Source {
    fn glyph(&self) -> &'static str {
        match self {
            Self::Git => "↑",
            Self::GitHub => "◆",
            Self::Linear => "◇",
            Self::Ci => "⚙",
            Self::Host => "▣",
            Self::Process => "▶",
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        Style::new().fg(theme.text_subtle)
    }
}

impl Marker for PermissionState {
    fn glyph(&self) -> &'static str {
        match self {
            Self::Pending => "?",
            Self::Approved => "✓",
            Self::Denied => "✗",
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        match self {
            Self::Pending => Style::new()
                .fg(theme.attention)
                .add_modifier(Modifier::BOLD),
            Self::Approved => Style::new().fg(theme.success),
            Self::Denied => Style::new().fg(theme.deletion),
        }
    }
}

impl Marker for Presence {
    fn glyph(&self) -> &'static str {
        match self {
            Self::Working | Self::Waiting => "●",
            Self::Idle => "○",
            Self::Done => "✓",
        }
    }

    fn style(&self, theme: &Theme) -> Style {
        let color = match self {
            Self::Working => theme.busy,
            Self::Waiting => theme.attention,
            Self::Idle => theme.offline,
            Self::Done => theme.success,
        };
        Style::new().fg(color)
    }
}
