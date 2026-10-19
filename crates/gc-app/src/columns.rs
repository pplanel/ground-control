//! How a screen's columns give way as the terminal narrows.
//!
//! Both screens have the same shape: a side column that takes focus (the
//! navigator, or a room's members), the feed, and an extra column that
//! only shows (the wordmark and hosts, or a room's state). As the terminal
//! narrows, the extra column goes first. Below [`SINGLE_BELOW`] there's
//! room for one column only, so the focused one fills the screen, as on a
//! phone, and moving focus left or right swaps them: the side column never
//! becomes unreachable.

use ratatui::layout::{Constraint, Layout, Rect};

/// Below this width one column shows at a time.
pub(crate) const SINGLE_BELOW: u16 = 60;

/// The widths of a screen's columns, and when the extra one fits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Columns {
    /// Width of the side column.
    pub(crate) side: u16,
    /// Width of the extra column.
    pub(crate) extra: u16,
    /// Below this width the extra column goes.
    pub(crate) extra_from: u16,
}

/// Where the columns go; those not on screen are `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) side: Option<Rect>,
    pub(crate) main: Option<Rect>,
    pub(crate) extra: Option<Rect>,
}

impl Columns {
    /// Lays the columns out in `area`, with Crush's margins: one cell
    /// around and two columns between. `side_focused` picks the column
    /// that shows when only one fits.
    pub(crate) fn place(self, area: Rect, side_focused: bool) -> Placed {
        self.place_with(area, side_focused, 1)
    }

    /// Lays the columns out in `area` as [`Columns::place`] does, without
    /// the margin around: for columns under something that already has
    /// it, such as a project's header and tabs.
    pub(crate) fn place_flush(self, area: Rect, side_focused: bool) -> Placed {
        self.place_with(area, side_focused, 0)
    }

    /// Lays the columns out with `margin` cells around.
    fn place_with(self, area: Rect, side_focused: bool, margin: u16) -> Placed {
        let single = area.width < SINGLE_BELOW;
        let side = !single || side_focused;
        let main = !single || !side_focused;
        let extra = area.width >= self.extra_from;
        let columns = [
            side.then_some(Constraint::Length(self.side)),
            main.then_some(Constraint::Fill(1)),
            extra.then_some(Constraint::Length(self.extra)),
        ];
        // Alone, the side column takes the whole width.
        let columns = columns.map(|c| match c {
            Some(Constraint::Length(_)) if single => Some(Constraint::Fill(1)),
            c => c,
        });
        let rects = Layout::horizontal(columns.into_iter().flatten())
            .margin(margin)
            .spacing(2)
            .split(area);
        let mut rects = rects.iter().copied();
        Placed {
            side: side.then(|| rects.next()).flatten(),
            main: main.then(|| rects.next()).flatten(),
            extra: extra.then(|| rects.next()).flatten(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOBBY: Columns = Columns {
        side: 26,
        extra: 31,
        extra_from: 100,
    };

    fn at(width: u16, side_focused: bool) -> Placed {
        LOBBY.place(Rect::new(0, 0, width, 30), side_focused)
    }

    #[test]
    fn the_extra_column_goes_first() {
        let wide = at(160, false);
        assert_eq!(wide.side.map(|r| r.width), Some(26));
        assert!(wide.main.is_some() && wide.extra.is_some());

        let medium = at(77, false);
        assert_eq!(medium.side.map(|r| r.width), Some(26), "a 77-column pane");
        assert_eq!(medium.main.map(|r| r.width), Some(47));
        assert!(medium.extra.is_none());
    }

    #[test]
    fn below_single_the_focused_column_fills_the_screen() {
        let side = at(50, true);
        assert_eq!(side.side.map(|r| r.width), Some(48));
        assert!(side.main.is_none());

        let main = at(50, false);
        assert_eq!(main.main.map(|r| r.width), Some(48));
        assert!(main.side.is_none());
    }
}
