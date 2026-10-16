//! What a key means, independent of which key it was.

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

/// Something the user means to do. Keys resolve to intents through the
/// [`Keymap`](super::Keymap), and panels react to intents, never to raw
/// keys, so a key means the same thing everywhere.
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
}
