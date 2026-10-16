//! Signals: current values connectors keep about things in the world.
//!
//! State that belongs to an integration doesn't live in the core: CI is
//! GitHub's, not the project's. A connector declares the signals it keeps
//! ([`SignalSpec`]), such as `github.ci` about each project, and reports
//! their values as [`DomainEvent::Signal`]s; the world keeps the latest
//! value per subject and signal, and the screens show what plugged
//! connectors declared, without knowing what any of it means. A connector
//! that isn't plugged leaves no field behind.
//!
//! Signals are state, what is true now. What happened stays in messages,
//! the history the feed shows.
//!
//! [`DomainEvent::Signal`]: crate::event::DomainEvent::Signal

use crate::id::{HostId, MemberId, ProjectId, SignalId};

/// What a signal value is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Subject {
    /// A project.
    Project(ProjectId),
    /// A member.
    Member(MemberId),
    /// A machine.
    Host(HostId),
}

/// What kind of thing a signal is about, as declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SubjectKind {
    /// Projects.
    Project,
    /// Members.
    Member,
    /// Machines.
    Host,
}

impl Subject {
    /// What kind of thing it is.
    pub fn kind(&self) -> SubjectKind {
        match self {
            Self::Project(_) => SubjectKind::Project,
            Self::Member(_) => SubjectKind::Member,
            Self::Host(_) => SubjectKind::Host,
        }
    }
}

/// A signal's value, by what it means rather than how it looks, so the
/// screens can draw any connector's signals.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    /// A state worth a glance, such as `passing` or `failing`.
    Status {
        /// How it reads at a glance.
        tone: Tone,
        /// In a word.
        text: String,
    },
    /// How many, such as open pull requests.
    Count(u32),
    /// Plain text, such as a cycle's name.
    Text(String),
}

/// How a status reads at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Tone {
    /// Nothing to say: unknown, none, off.
    #[default]
    Quiet,
    /// In progress.
    Busy,
    /// Fine.
    Good,
    /// Wrong, worth acting on.
    Bad,
}

/// A signal as a connector declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalSpec {
    /// Its name, such as `github.ci`.
    pub id: SignalId,
    /// How the screens label it, such as `ci`.
    pub label: String,
    /// What kind of thing it is about.
    pub about: SubjectKind,
    /// Whether a project card leads with it: the card shows the tone of
    /// the first such signal as its marker.
    pub on_card: bool,
}
