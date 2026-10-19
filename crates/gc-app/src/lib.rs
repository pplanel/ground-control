//! The core of Ground Control, in the Elm architecture.
//!
//! [`Model`] holds everything the screen shows. [`update`] is the only
//! place it changes: it takes one [`Msg`] (a key, a resize, later a domain
//! event) and returns the [`Effect`]s the runtime should carry out, such as
//! quitting. [`view`] draws the model and changes nothing.
//!
//! The app speaks vim: it is always in one [`Mode`]. Normal navigates the
//! panels; Insert types in the command bar, always on screen, where text
//! goes to the open room and `/name` runs an action of the [`Registry`].
//!
//! This crate owns state and decisions; [`gc_ui`] owns drawing. Presenters
//! here turn the [`gc_domain::World`] into the view models `gc_ui` widgets
//! take (counts, names, relative times are decided here), and screens lay
//! those widgets out in named regions. Nothing in `gc_ui` needs to know
//! what a room or an agent is.
//!
//! [`runtime`] gathers what a project's agents are running (sessions,
//! subagents, background work, processes, worktrees) from the model's
//! world ([`Model::world`]), for a screen to come.

mod complete;
mod form;
mod fuzzy;
mod inspector;
mod lobby;
mod metrics;
mod model;
pub mod nav;
mod page;
mod pictures;
mod present;
mod reader;
mod registry;
mod room;
pub mod runtime;
mod switcher;
mod update;
mod view;

pub use metrics::Metrics;
pub use model::{AgentsPage, Mode, Model, ProjectTab, Screen, Status};
pub use registry::{CommandError, Entry, Registry, Run};
pub use update::{Effect, Msg, update};
pub use view::view;
