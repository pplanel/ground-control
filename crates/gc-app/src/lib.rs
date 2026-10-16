//! The core of Ground Control, in the Elm architecture.
//!
//! [`Model`] holds everything the screen shows. [`update`] is the only
//! place it changes: it takes one [`Msg`] (a key, a resize, later a domain
//! event) and returns the [`Effect`]s the runtime should carry out, such as
//! quitting. [`view`] draws the model and changes nothing.
//!
//! The app speaks vim: it is always in one [`Mode`]. Normal navigates,
//! Command edits an ex command line opened with `:` (see [`ExCommand`]),
//! and Insert, for the composer, arrives with it.
//!
//! This crate owns state and decisions; [`gc_ui`] owns drawing. Presenters
//! here turn the [`gc_domain::World`] into the view models `gc_ui` widgets
//! take (counts, names, relative times are decided here), and screens lay
//! those widgets out in named regions. Nothing in `gc_ui` needs to know
//! what a room or an agent is.

mod command;
mod lobby;
mod model;
pub mod nav;
mod present;
mod room;
mod update;
mod view;

pub use command::{ExCommand, ExError};
pub use model::{Mode, Model, Screen, Status};
pub use update::{Effect, Msg, update};
pub use view::view;
