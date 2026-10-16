//! Connectors: the integrations plugged into Ground Control.
//!
//! A connector (GitHub, Linear, an MCP server, a terminal, claude-mesh…)
//! does two things. It tells: it reports what it sees as domain events.
//! And it acts: it offers actions ([`ActionSpec`]), each reachable by a
//! `/command` and a key, and carries them out when invoked. A connector
//! that isn't plugged brings neither its events nor its commands.
//!
//! Every [`Command`] goes to every connector, and each one answers the
//! commands it knows and ignores the rest, as listeners on a bus do. A
//! connector keeps only the state it owns (CI runs, sessions, pull
//! requests), never a copy of the world, and it never picks message ids:
//! it emits posts, and the [`Stamper`] gives them ids and times as they
//! are delivered, so ids from different connectors never collide and
//! follow the order messages arrive in.

use gc_domain::action::ActionSpec;
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::MessageId;
use gc_domain::message::{About, Content, Message};
use jiff::{SignedDuration, Timestamp};

/// An integration: actions out, events in.
pub trait Connector {
    /// Its name, such as `github`; the first part of its action ids.
    fn name(&self) -> &str;

    /// The actions it offers. Read once, when it is plugged.
    fn actions(&self) -> Vec<ActionSpec>;

    /// What follows `command`, sent at `now`, in the order it happens;
    /// nothing for a command this connector doesn't know.
    fn handle(&mut self, command: &Command, now: Timestamp) -> Vec<Timed>;
}

/// Something a connector makes happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Emit {
    /// A fact, as is.
    Event(DomainEvent),
    /// A message, which the [`Stamper`] gives an id and a time.
    Post {
        /// What it is about.
        about: About,
        /// What it says.
        content: Content,
    },
}

/// What a connector makes happen, and how long after the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timed {
    /// The delay since the command was sent.
    pub after: SignedDuration,
    /// What happens then.
    pub emit: Emit,
}

impl Timed {
    /// `emit`, `after` the command.
    pub fn new(after: SignedDuration, emit: Emit) -> Self {
        Self { after, emit }
    }
}

/// Gives messages their ids and times as they are delivered, one sequence
/// for every connector.
///
/// Provisional: one machine, one sequence. A hybrid logical clock takes
/// its place when the world orders messages by stamp (HGR-223).
///
/// ```
/// use gc_backend::connector::{Emit, Stamper};
/// use gc_domain::event::DomainEvent;
/// use gc_domain::id::{MemberId, MessageId, ProjectId};
/// use gc_domain::message::{About, Chat, Content};
///
/// let mut stamper = Stamper::after(Some(MessageId::new(41u64)));
/// let post = Emit::Post {
///     about: About::Project(ProjectId::new("airshell")),
///     content: Content::Chat(Chat { from: MemberId::new("thufir"), text: "hi".into(), mentions: vec![] }),
/// };
/// let at = "2026-10-16T12:00:00Z".parse().unwrap();
/// let DomainEvent::Posted(message) = stamper.stamp(post, at) else { panic!() };
/// assert_eq!((message.id, message.at), (MessageId::new(42u64), at));
/// ```
#[derive(Debug, Clone)]
pub struct Stamper {
    next: MessageId,
}

impl Stamper {
    /// A stamper that continues after `last`, the newest id known.
    pub fn after(last: Option<MessageId>) -> Self {
        Self {
            next: last.map_or(MessageId::new(1u64), |id| id.next()),
        }
    }

    /// The event `emit` amounts to, delivered `at`.
    pub fn stamp(&mut self, emit: Emit, at: Timestamp) -> DomainEvent {
        match emit {
            Emit::Event(event) => event,
            Emit::Post { about, content } => {
                let id = self.next.clone();
                self.next = id.next();
                DomainEvent::Posted(Message {
                    id,
                    at,
                    about,
                    content,
                })
            }
        }
    }
}
