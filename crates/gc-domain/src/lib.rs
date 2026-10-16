//! The vocabulary of Ground Control, with no UI and no I/O.
//!
//! Ground Control is a chat lobby for projects and the agents working on
//! them: every project is a room, agents and people are its members, and
//! what happens around the project (CI, pull requests, issues, permission
//! requests) arrives as messages in the room's feed.
//!
//! This crate holds those concepts as plain data, plus the events that
//! change them and the commands that ask for changes. It depends on nothing
//! that draws or talks to the outside world, so every other crate can share
//! it: backends produce its events, the app folds them into its state, and
//! the UI names its semantic states (presence, CI) with its types.
//!
//! Its types arrive in milestone 2; for now it only marks the boundary.
