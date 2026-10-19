//! What a key means, independent of which key it was.

use gc_domain::id::ActionId;

/// A direction on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Toward the left edge.
    Left,
    /// Toward the bottom edge.
    Down,
    /// Toward the top edge.
    Up,
    /// Toward the right edge.
    Right,
}

/// Something the user means to do, handled by the app itself: the core's
/// actions. Keys and `/commands` reach them by [`Intent::action`] through
/// the registry, and panels react to intents, never to raw keys, so a key
/// means the same thing everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Intent {
    /// Move the selection one item down.
    Down,
    /// Move the selection one item up.
    Up,
    /// Select the first item.
    Top,
    /// Select the last item.
    Bottom,
    /// Open or act on the selected item.
    Open,
    /// Show the selection's details whole, over the screen.
    Inspect,
    /// Close, cancel, or go back.
    Back,
    /// Move focus to the neighbouring panel, or past the edge.
    Focus(Direction),
    /// Write in the command bar.
    Write,
    /// Write a `/command` in the command bar.
    Command,
    /// Show or hide the keys.
    Help,
    /// Leave Ground Control.
    Quit,
    /// Approve a permission request.
    Approve,
    /// Deny a permission request.
    Deny,
    /// Select the next permission request waiting.
    NextPending,
    /// Select the previous permission request waiting.
    PreviousPending,
    /// Show the room's next tab.
    NextTab,
    /// Show the room's previous tab.
    PreviousTab,
    /// Show the next page of the room's tab, wrapping around.
    NextPage,
    /// Show the previous page of the room's tab, wrapping around.
    PreviousPage,
    /// Open the room switcher.
    Switch,
    /// Show or hide what the app counts about itself.
    Metrics,
    /// Answer the oldest question a connector asked.
    Answer,
    /// Focus the next button, when buttons have focus.
    NextButton,
    /// Focus the previous button, when buttons have focus.
    PreviousButton,
}

impl Intent {
    /// Every intent, in the order help lists them.
    pub const ALL: [Self; 28] = [
        Self::Down,
        Self::Up,
        Self::Top,
        Self::Bottom,
        Self::Open,
        Self::Inspect,
        Self::Back,
        Self::Focus(Direction::Left),
        Self::Focus(Direction::Down),
        Self::Focus(Direction::Up),
        Self::Focus(Direction::Right),
        Self::Write,
        Self::Command,
        Self::Help,
        Self::Quit,
        Self::Approve,
        Self::Deny,
        Self::NextPending,
        Self::PreviousPending,
        Self::NextTab,
        Self::PreviousTab,
        Self::NextPage,
        Self::PreviousPage,
        Self::Switch,
        Self::Metrics,
        Self::Answer,
        Self::NextButton,
        Self::PreviousButton,
    ];

    /// Its action's name, `core.` and what it does.
    ///
    /// ```
    /// use gc_app::nav::{Direction, Intent};
    ///
    /// assert_eq!(Intent::Quit.action().to_string(), "core.quit");
    /// assert_eq!(Intent::Focus(Direction::Left).action().to_string(), "core.focus.left");
    /// ```
    pub fn action(self) -> ActionId {
        let name = match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Open => "open",
            Self::Inspect => "inspect",
            Self::Back => "back",
            Self::Focus(Direction::Left) => "focus.left",
            Self::Focus(Direction::Down) => "focus.down",
            Self::Focus(Direction::Up) => "focus.up",
            Self::Focus(Direction::Right) => "focus.right",
            Self::Write => "write",
            Self::Command => "command",
            Self::Help => "help",
            Self::Quit => "quit",
            Self::Approve => "approve",
            Self::Deny => "deny",
            Self::NextPending => "pending.next",
            Self::PreviousPending => "pending.previous",
            Self::NextTab => "tab.next",
            Self::PreviousTab => "tab.previous",
            Self::NextPage => "page.next",
            Self::PreviousPage => "page.previous",
            Self::Switch => "switch",
            Self::Metrics => "metrics",
            Self::Answer => "answer",
            Self::NextButton => "button.next",
            Self::PreviousButton => "button.previous",
        };
        ActionId::new(format!("core.{name}"))
    }
}
