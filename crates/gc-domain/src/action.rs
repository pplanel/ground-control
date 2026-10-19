//! What can be done: the actions connectors and the core offer.
//!
//! An action is named once ([`ActionId`]) and reached in several ways: a
//! `/command` in the bar, a key sequence, the help overlay. Connectors
//! describe their actions with an [`ActionSpec`]; the app collects every
//! spec into one registry, and running one sends a
//! [`Command::Invoke`](crate::command::Command::Invoke) back to the
//! connector with the [`Context`] it runs in.

use crate::form::{Answers, FormSpec};
use crate::id::{ActionId, MemberId, ProjectId};

/// An action as a connector offers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionSpec {
    /// Its name, such as `github.ci.rerun`.
    pub id: ActionId,
    /// What it does, for help, such as `re-run CI`.
    pub summary: String,
    /// What it needs to run.
    pub scope: Scope,
    /// The `/command` that runs it, without the slash, such as
    /// `gh rerun`. Commands are namespaced by connector, so they don't
    /// clash.
    pub command: Option<String>,
    /// Keys the connector suggests, as space-separated key names in
    /// crokey's syntax (`g a r`, `ctrl-w l`). Keys belong to the user, so
    /// a suggestion that clashes with a key already bound is left out.
    pub keys: Option<String>,
    /// What it asks before it runs, if anything; the app shows the form
    /// and sends the answers in the [`Context`].
    pub form: Option<FormSpec>,
    /// Whether it is the connector's main action, the one its buttons
    /// put first in line. A connector has one at most.
    pub primary: bool,
    /// What its button shows beside its label, if anything.
    pub icon: Option<Icon>,
}

/// What an action's button shows beside its label: a meaning, not a
/// glyph. The app draws each in the icon set the terminal can show, so
/// a connector never picks a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    /// Doing something again, such as re-running CI.
    Rerun,
    /// Starting something, such as a workflow.
    Run,
    /// Opening a page in the browser.
    Browser,
}

/// What an action needs before it can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Nothing: it runs anywhere.
    Anywhere,
    /// A project: the open project room, or the project selected in the
    /// lobby.
    Project,
    /// A member: the one selected in the members bar, and only there. An
    /// action on one agent, such as ending its session, never reaches
    /// another from elsewhere in the workspace.
    Member,
}

/// Where an action runs: what was open or selected, and what was typed
/// after its `/command`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Context {
    /// The project in play, if any.
    pub project: Option<ProjectId>,
    /// The rest of the command line, trimmed; empty from a key.
    pub args: String,
    /// The answers to the action's form, if it has one.
    pub answers: Answers,
    /// The member selected in the members bar, for a [`Scope::Member`]
    /// action.
    pub member: Option<MemberId>,
}

/// What a plugged connector can do beyond its actions, for the app to
/// know what is possible: with no chat plugged, nothing carries what is
/// written in the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// It carries what is written in the bar.
    pub chat: bool,
    /// It speaks for agents: their permission requests go to it.
    pub agents: bool,
}

impl Capabilities {
    /// What `self` and `other` can do together.
    ///
    /// ```
    /// use gc_domain::action::Capabilities;
    ///
    /// let chat = Capabilities { chat: true, ..Capabilities::default() };
    /// let agents = Capabilities { agents: true, ..Capabilities::default() };
    /// assert_eq!(chat.union(agents), Capabilities { chat: true, agents: true });
    /// ```
    pub fn union(self, other: Self) -> Self {
        let Self { chat, agents } = other;
        Self {
            chat: self.chat || chat,
            agents: self.agents || agents,
        }
    }
}
