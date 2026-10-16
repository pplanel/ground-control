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
//! The backend trait arrives with HGR-223; for now [`mock`] provides the
//! fixtures the prototype starts from and the [`mock::Responder`] that
//! answers commands.

pub use gc_domain as domain;

pub mod mock;
