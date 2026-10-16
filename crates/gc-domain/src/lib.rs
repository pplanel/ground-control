//! The vocabulary of Ground Control, with no UI and no I/O.
//!
//! Ground Control is a chat lobby for projects and the agents working on
//! them: every project is a room, agents and people are its members, and
//! what happens around the project (CI, pull requests, issues, permission
//! requests) arrives as messages in the room's feed.
//!
//! This crate holds those concepts as plain data, the [`event::DomainEvent`]s
//! that change them, and the [`world::World`] that folds those events. It
//! depends on nothing that draws or talks to the outside world, and it has
//! no notion of "now": time arrives inside events. So every other crate can
//! share it: backends produce its events, the app folds them and asks the
//! world questions, and the UI names semantic states (presence, CI) with its
//! types.
//!
//! The pieces compose through events and iterators:
//!
//! - the world is built and updated only by folding events, as a collection
//!   (`collect`, `extend`) or one at a time ([`world::World::apply`]);
//! - queries ([`room::Room::unread`], [`room::Room::pending`],
//!   [`world::World::pending`]) return iterators, so callers count, filter
//!   and sort without copying.
//!
//! # Status: draft
//!
//! This is a first draft, shaped so far only by the product idea and the
//! mock fixtures. It is not a stable contract: expect changes after the
//! milestone 1 checkpoint (HGR-220) and when the first real adapter lands.
//!
//! Likely to hold:
//! - the world changes only by folding events, so several backends,
//!   replays and syncing between machines fit;
//! - rooms, members and messages as separate concepts; the permission
//!   request lifecycle; read markers per member;
//! - typed identifiers, and no I/O or clock in this crate.
//!
//! Provisional:
//! - [`id::MessageId`] is a single `u64` sequence. It collides as soon as
//!   more than one source or machine creates messages; it will likely
//!   become an id that carries its origin (or a ULID), with ordering by
//!   timestamp.
//! - [`project::Project`] only knows a branch and CI state: no repository
//!   path, no projects spanning several repositories, no hosts.
//! - Long-running processes aren't a concept yet; they only appear as
//!   [`message::Source::Process`] events.
//! - The variants of [`member::Presence`], [`project::CiState`],
//!   [`message::Source`] and [`member::AgentRole`] are guesses from workmux
//!   and GitHub, to be revised against real data.
//! - Commands (post, approve, spawn) and the data behind the room tabs are
//!   still missing.

pub mod event;
pub mod host;
pub mod id;
pub mod member;
pub mod message;
pub mod project;
pub mod room;
pub mod world;

pub use event::DomainEvent;
pub use world::World;
