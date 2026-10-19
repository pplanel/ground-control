//! The vocabulary of Ground Control, with no UI and no I/O.
//!
//! Ground Control is a chat lobby for projects and the agents working on
//! them. Agents and people are members; what happens around a project (its
//! chat, CI, pull requests, permission requests) arrives as messages; and
//! rooms are queries that select messages: a project's room shows
//! everything about the project, a view such as Alerts cuts across all of
//! them.
//!
//! This crate holds those concepts as plain data, the [`event::DomainEvent`]s
//! that change them, and the [`world::World`] that folds those events. It
//! depends on nothing that draws or talks to the outside world, and it has
//! no notion of "now": time arrives inside events. So every other crate can
//! share it: backends produce its events, the app folds them and asks the
//! world questions, and the UI names semantic states (presence, CI) with its
//! types.
//!
//! The pieces compose through events, queries and iterators:
//!
//! - the world is built and updated only by folding events, as a collection
//!   (`collect`, `extend`) or one at a time ([`world::World::apply`]);
//! - every message says what it is [`message::About`], and a
//!   [`room::Room`] is a query over messages, so a new room is a new query
//!   with no change to the data;
//! - questions ([`world::World::messages`], [`world::World::unread`],
//!   [`world::World::pending`]) take a room and return iterators, so callers
//!   count, filter and sort without copying.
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
//! - the fold doesn't depend on the order events arrive in: state keeps
//!   the fact true latest, messages are kept by id, decisions and changes
//!   wait for what they apply to (see [`world`]);
//! - rooms as queries over one log of messages; the permission request
//!   lifecycle; read markers per member and room;
//! - typed identifiers, and no I/O or clock in this crate.
//!
//! Provisional:
//! - [`id::MessageId`] is a single `u64` sequence. It collides as soon as
//!   more than one source or machine creates messages; it will likely
//!   become an id that carries its origin (or a ULID), with ordering by
//!   timestamp.
//! - Rooms are a closed set of queries. "Assigned to me" waits for issues,
//!   which the domain doesn't have yet; queries that combine others may
//!   follow.
//! - [`project::Project`] knows one working copy: its path, repository,
//!   branch and how it stands ([`project::WorkingCopy`]); no projects
//!   spanning several repositories, no hosts. What integrations know
//!   about it are their [`signal`]s (CI is GitHub's).
//! - What agents run beside their turns is [`runtime`]: a session's
//!   model, context and tokens, its subagents and background commands,
//!   the processes under it and the worktrees of its project, each
//!   saying how much its source knows. Processes don't post messages;
//!   [`message::Source::Process`] events are still separate.
//! - The variants of [`member::Presence`],
//!   [`message::Source`] and [`member::AgentRole`] are guesses from workmux
//!   and GitHub, to be revised against real data.
//! - [`command::Command`] posts and invokes connector actions
//!   ([`action`]), on your behalf from other [`channel`]s too, as far as
//!   their policy allows; approving and spawning are still missing.
//! - Connectors bring their own pages, as data ([`page`]): a table, a
//!   text, a list, labelled values, actions. Forms and terminals are to
//!   come as new blocks.
//! - A project's overview is a grid of [`card`]s, each a query over the
//!   facts the world keeps: Ground Control's defaults, then those plugged
//!   connectors suggest; settings may pick and reorder them.
//! - What a project's agents cost is [`cost`]: tokens by day, model
//!   family and feature, priced at API rates from the settings, as an
//!   equivalent: on a subscription nothing is paid per token.
//! - [`settings`] resolve each value from a flag, the project's own
//!   settings, the global ones, then the default, saying which; the
//!   settings themselves are a closed set of keys.
//! - [`message::Source`] is still a closed enum. It should come from the
//!   adapters instead: each plugged adapter (git, GitHub, Linear…) brings
//!   its events, pages, commands and key bindings, and an unplugged one
//!   brings none. To shape when the backend boundary lands (HGR-223).

pub mod action;
pub mod card;
pub mod channel;
pub mod command;
pub mod cost;
pub mod event;
pub mod form;
pub mod host;
pub mod id;
pub mod member;
pub mod message;
pub mod page;
pub mod plug;
pub mod project;
pub mod room;
pub mod runtime;
pub mod settings;
pub mod signal;
pub mod world;

pub use command::Command;
pub use event::DomainEvent;
pub use world::World;
