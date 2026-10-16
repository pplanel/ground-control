//! A backend made of scripted data, for the prototype and for tests.
//!
//! [`fixtures`] describes a believable moment in Pedro's day: his real
//! projects, the three Macs and their agents, a colleague, some CI and
//! review activity, and two agents waiting for permission. The
//! [`Responder`] makes the fixture agents answer what is posted.

pub mod fixtures;
mod responder;

pub use responder::{Responder, Timed};
