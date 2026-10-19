//! Which panel has focus, and which panel lies in each direction.

use super::intent::Direction;

/// A panel that can take focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Panel {
    /// The lobby's column of projects and rooms.
    #[default]
    Navigator,
    /// A room's members.
    Members,
    /// The feed of messages, in the lobby or a room.
    Feed,
    /// A connector's buttons, in the sidebar on the right of its tab.
    Buttons,
}

/// The panels on screen, left to right. Panels hidden on a narrow screen
/// aren't in it, so focus skips them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    columns: Vec<Panel>,
}

impl Layout {
    /// A layout of `columns`, left to right.
    pub fn new(columns: impl IntoIterator<Item = Panel>) -> Self {
        Self {
            columns: columns.into_iter().collect(),
        }
    }

    /// The panel next to `from` in `direction`, or `None` at the edge,
    /// where focus should leave the app (to the next tmux pane, say).
    ///
    /// ```
    /// use gc_app::nav::{Direction, Layout, Panel};
    ///
    /// let wide = Layout::new([Panel::Navigator, Panel::Feed]);
    /// assert_eq!(wide.neighbour(Panel::Navigator, Direction::Right), Some(Panel::Feed));
    /// assert_eq!(wide.neighbour(Panel::Navigator, Direction::Left), None);
    /// assert_eq!(wide.neighbour(Panel::Feed, Direction::Up), None);
    ///
    /// let narrow = Layout::new([Panel::Feed]);
    /// assert_eq!(narrow.neighbour(Panel::Feed, Direction::Left), None);
    /// ```
    pub fn neighbour(&self, from: Panel, direction: Direction) -> Option<Panel> {
        let at = self.columns.iter().position(|p| *p == from)?;
        match direction {
            Direction::Left => at.checked_sub(1).map(|i| self.columns[i]),
            Direction::Right => self.columns.get(at + 1).copied(),
            Direction::Up | Direction::Down => None,
        }
    }

    /// `panel` if it is on screen, otherwise the first panel that is.
    pub fn visible(&self, panel: Panel) -> Panel {
        if self.columns.contains(&panel) {
            panel
        } else {
            self.columns.first().copied().unwrap_or_default()
        }
    }
}
