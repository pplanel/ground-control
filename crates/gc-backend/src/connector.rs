//! Connectors: the integrations plugged into Ground Control.
//!
//! A connector (GitHub, Linear, an MCP server, a terminal, claude-mesh…)
//! does two things. It tells: it reports what it sees as domain events.
//! And it acts: it offers actions, each reachable by a `/command` and a
//! key, and carries them out when invoked. A connector that isn't plugged
//! brings neither its events nor its commands.
//!
//! # Writing one
//!
//! A connector's actions are an enum implementing [`Actions`]: each
//! variant is an action, and [`Actions::spec`] says how it is reached.
//! The connector implements [`Connector`], whose [`Connector::invoke`]
//! gets a variant, already parsed. Both are exhaustive `match`es, so an
//! action can't be offered without being handled, or the other way round.
//!
//! What a connector is, beyond its actions, it says through capability
//! accessors that answer `None` by default: a chat connector returns
//! itself from [`Connector::chat`] and implements [`Chat`].
//!
//! ```
//! use gc_backend::connector::{Actions, Connector, Spec, Timed};
//! use gc_domain::action::{Context, Scope};
//! use strum::{Display, EnumString, VariantArray};
//!
//! #[derive(Debug, Clone, Copy, Display, EnumString, VariantArray)]
//! enum Linear {
//!     #[strum(serialize = "issue.assign")]
//!     Assign,
//! }
//!
//! impl Actions for Linear {
//!     fn spec(self) -> Spec {
//!         match self {
//!             Linear::Assign => Spec::new("assign an issue", Scope::Project).command("linear assign"),
//!         }
//!     }
//! }
//!
//! struct MockLinear;
//!
//! impl Connector for MockLinear {
//!     type Action = Linear;
//!     fn name(&self) -> &str {
//!         "linear"
//!     }
//!     fn invoke(&mut self, action: Linear, _context: &Context) -> Vec<Timed> {
//!         match action {
//!             Linear::Assign => Vec::new(),
//!         }
//!     }
//! }
//! ```
//!
//! # Running them
//!
//! The runtime holds connectors as [`AnyConnector`]s, which every
//! [`Connector`] is: the same connector seen in strings, as the registry
//! and commands name actions (`linear.issue.assign`). Every [`Command`]
//! goes to every connector, and each one answers what is its own and
//! ignores the rest, as listeners on a bus do.
//!
//! A connector keeps only the state it owns (CI runs, sessions, pull
//! requests), never a copy of the world, and it never picks message ids:
//! it emits posts, and the [`Stamper`] gives them ids and times as they
//! are delivered, so ids from different connectors never collide and
//! follow the order messages arrive in.

use std::fmt::Display;
use std::str::FromStr;

use gc_domain::action::{ActionSpec, Capabilities, Context, Scope};
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::{ActionId, MessageId};
use gc_domain::message::{About, Content, Message};
use jiff::{SignedDuration, Timestamp};
use strum::VariantArray;

/// A connector's actions, as an enum: one variant per action. Its
/// `Display` and `FromStr` (derive them with strum) name each action
/// within the connector, such as `ci.rerun`.
pub trait Actions: Copy + Display + FromStr + VariantArray + 'static {
    /// How the action is reached and what it needs.
    fn spec(self) -> Spec;
}

/// How an action is described and reached: [`ActionSpec`] without the
/// id, which comes from the connector and the variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    summary: String,
    scope: Scope,
    command: Option<String>,
    keys: Option<String>,
}

impl Spec {
    /// An action that does `summary`, needing `scope`.
    pub fn new(summary: impl Into<String>, scope: Scope) -> Self {
        Self {
            summary: summary.into(),
            scope,
            command: None,
            keys: None,
        }
    }

    /// Reached by `/command`.
    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// With suggested keys, space-separated (`g a r`).
    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = Some(keys.into());
        self
    }
}

/// An integration: actions out, events in.
pub trait Connector {
    /// Its actions.
    type Action: Actions;

    /// Its name, such as `github`; the first part of its action ids.
    fn name(&self) -> &str;

    /// What follows `action`, run in `context`, in the order it happens.
    fn invoke(&mut self, action: Self::Action, context: &Context) -> Vec<Timed>;

    /// This connector as a [`Chat`], if it is one; by default it isn't.
    /// Capabilities like this one let the app (and other connectors) ask
    /// what a plugged connector can do.
    fn chat(&mut self) -> Option<&mut dyn Chat> {
        None
    }
}

/// The capability of carrying what is written in the bar: posting it,
/// and whatever follows, such as replies.
pub trait Chat {
    /// What follows `text` posted in `about`, in the order it happens.
    fn post(&mut self, about: &About, text: &str) -> Vec<Timed>;
}

/// No actions, for a connector that offers none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoActions {}

impl Display for NoActions {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {}
    }
}

impl FromStr for NoActions {
    type Err = ();
    fn from_str(_: &str) -> Result<Self, ()> {
        Err(())
    }
}

impl VariantArray for NoActions {
    const VARIANTS: &'static [Self] = &[];
}

impl Actions for NoActions {
    fn spec(self) -> Spec {
        match self {}
    }
}

/// A connector seen in strings, as the runtime holds it: every
/// [`Connector`] is one.
pub trait AnyConnector {
    /// Its name.
    fn name(&self) -> &str;

    /// Its actions, with their full ids (`github.ci.rerun`). Read once,
    /// when it is plugged.
    fn actions(&self) -> Vec<ActionSpec>;

    /// What it can do beyond its actions, from its capability accessors.
    /// Read once, when it is plugged.
    fn capabilities(&mut self) -> Capabilities;

    /// What follows `command`, in the order it happens; nothing for a
    /// command that isn't this connector's.
    fn handle(&mut self, command: &Command) -> Vec<Timed>;
}

impl<C: Connector> AnyConnector for C {
    fn name(&self) -> &str {
        Connector::name(self)
    }

    fn actions(&self) -> Vec<ActionSpec> {
        C::Action::VARIANTS
            .iter()
            .map(|&action| {
                let Spec {
                    summary,
                    scope,
                    command,
                    keys,
                } = action.spec();
                ActionSpec {
                    id: ActionId::new(format!("{}.{action}", Connector::name(self))),
                    summary,
                    scope,
                    command,
                    keys,
                }
            })
            .collect()
    }

    fn capabilities(&mut self) -> Capabilities {
        Capabilities {
            chat: self.chat().is_some(),
        }
    }

    fn handle(&mut self, command: &Command) -> Vec<Timed> {
        match command {
            Command::Post { about, text } => self
                .chat()
                .map(|chat| chat.post(about, text))
                .unwrap_or_default(),
            Command::Invoke { action, context } => {
                let id = action.to_string();
                let parsed = id
                    .strip_prefix(Connector::name(self))
                    .and_then(|rest| rest.strip_prefix('.'))
                    .and_then(|name| name.parse::<C::Action>().ok());
                match parsed {
                    Some(action) => self.invoke(action, context),
                    None => Vec::new(),
                }
            }
        }
    }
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
