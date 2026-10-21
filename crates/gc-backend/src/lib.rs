//! The boundary between Ground Control and the world it watches.
//!
//! A backend is one stream of domain events in and one channel of commands
//! out. The app never queries a backend and never waits on one: it folds
//! whatever events arrive into its own state and sends commands that come
//! back, later, as more events. That keeps the boundary narrow enough that
//! very different sources fit behind it: the scripted [`mock`] used for the
//! prototype, and later adapters for workmux, GitHub, Linear, Claude Code
//! transcripts and the other Macs.
//!
//! What plugs in is a [`connector::Connector`]: an integration that
//! reports events on its own and offers actions, running as tasks of its
//! own. [`mock`] provides the pretend connectors of the demo, one of
//! which reports the fixtures it starts from; outside the demo, [`local`]
//! reports this machine, you and your projects instead, with what their
//! working copies ([`git`]) and READMEs ([`readme`]) say, and their
//! logos ([`logo`]), and what their agents have spent ([`cost`]). The
//! [`settings`] files are read and written here too.

pub use gc_domain as domain;

pub mod claude;
pub mod connector;
pub mod cost;
pub mod council;
pub mod git;
pub mod github;
pub mod hooks;
pub mod local;
pub mod logo;
pub mod matrix;
pub mod mock;
pub mod permissions;
pub mod processes;
pub mod readme;
pub mod settings;
