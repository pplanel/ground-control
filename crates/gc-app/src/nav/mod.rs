//! Navigation: what keys mean, and where focus and selection go.
//!
//! Keys run actions through the [`Keymap`], a single table that also
//! feeds the hint bar and the help overlay; the core's actions are
//! [`Intent`]s. Multi-key sequences (`gg`,
//! `ctrl-w l`) wait in the model until they resolve, and the bottom line
//! shows them as they are typed, like vim's `showcmd`.
//!
//! Focus moves between [`Panel`]s by direction over the [`Layout`] on
//! screen; past the edge it leaves the app, the way vim-tmux-navigator
//! hands off to the next tmux pane. Selections move with [`step`] and hold
//! the selected item itself, not its position, so they stay put as new
//! items arrive.

mod focus;
mod intent;
mod keymap;
mod select;

pub use focus::{Layout, Panel};
pub use intent::{Direction, Intent};
pub use keymap::{BindError, Binding, Keymap, Resolution, canonical, key_label, sequence_label};
pub use select::step;
