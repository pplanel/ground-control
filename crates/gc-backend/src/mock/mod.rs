//! A backend made of scripted data, for the prototype and for tests.
//!
//! [`fixtures`] describes a believable moment in Pedro's day: his real
//! projects, the three Macs and their agents, a colleague, some CI and
//! review activity, and two agents waiting for permission. Pretend
//! connectors bring it to life: [`MockMesh`] reports it, keeps the agents
//! coming and going and passes decisions on; the [`Responder`]'s agents
//! reply in the chat; [`MockGithub`] re-runs CI and adds issues,
//! workflows, environments and secrets pages; [`MockLinear`] adds a
//! Linear page.

pub mod fixtures;
mod github;
mod linear;
mod mesh;
mod responder;

pub use crate::github::{CiState, Github, GithubPage, GithubSignal};
pub use github::MockGithub;
pub use linear::{LinearPage, MockLinear};
pub use mesh::{MockMesh, PACE};
pub use responder::Responder;
