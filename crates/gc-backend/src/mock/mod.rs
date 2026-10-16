//! A backend made of scripted data, for the prototype and for tests.
//!
//! [`fixtures`] describes a believable moment in Pedro's day: his real
//! projects, the three Macs and their agents, a colleague, some CI and
//! review activity, and two agents waiting for permission. Three pretend
//! connectors bring it to life: [`MockMesh`] reports it and keeps the
//! agents coming and going, the [`Responder`]'s agents reply in the chat,
//! and [`MockGithub`] re-runs CI.

pub mod fixtures;
mod github;
mod mesh;
mod responder;

pub use github::{CiState, Github, GithubSignal, MockGithub};
pub use mesh::{MockMesh, PACE};
pub use responder::Responder;
