//! What the person at the keyboard asks the world to do.
//!
//! A command is a wish, not a fact: the app sends it to a backend and
//! changes nothing itself. What actually happened comes back later as
//! [`DomainEvent`]s, from the backend that carried the command out, so the
//! world has one way in whether a change started here, on another Mac, or
//! in GitHub.
//!
//! [`DomainEvent`]: crate::event::DomainEvent

use crate::action::Context;
use crate::form::Answers;
use crate::id::{ActionId, PermissionId, QuestionId};
use crate::message::{About, Decision};

/// Something to do on behalf of the person using the app. Who that is is
/// the backend's to know, as a chat server knows who is logged in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Say something in a room. It shows up when the backend reports it
    /// as [`DomainEvent::Posted`](crate::event::DomainEvent::Posted), with
    /// the id and time the backend gave it.
    Post {
        /// Where it goes: the project or the direct conversation.
        about: About,
        /// What it says; `@name` mentions are found in it.
        text: String,
    },
    /// Decide an agent's permission request. The request shows as
    /// decided when the agent's connector reports it.
    Resolve {
        /// The request.
        permission: PermissionId,
        /// Approve or deny.
        decision: Decision,
    },
    /// Answer a connector's question; it goes to the connector that asked.
    Answer {
        /// The question.
        question: QuestionId,
        /// The connector that asked.
        connector: String,
        /// The answers to its form.
        answers: Answers,
    },
    /// Run a connector's action, from its key or its `/command`.
    Invoke {
        /// Which action.
        action: ActionId,
        /// Where it runs.
        context: Context,
    },
}
