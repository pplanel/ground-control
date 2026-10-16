//! A backend made of scripted data, for the prototype and for tests.
//!
//! [`fixtures`] describes a believable moment in Pedro's day: his real
//! projects, the three Macs and their agents, a colleague, some CI and
//! review activity, and two agents waiting for permission. Two pretend
//! connectors make it answer: the [`Responder`]'s agents reply in the
//! chat, and [`MockGithub`] re-runs CI.

pub mod fixtures;
mod github;
mod responder;

pub use github::{Github, MockGithub};
pub use responder::Responder;
