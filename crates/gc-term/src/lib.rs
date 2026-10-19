//! Ground Control's terminals.
//!
//! Each program Ground Control runs gets a *holder*: a small process that
//! owns the program's PTY, keeps its screen in a terminal emulator, and
//! serves a Unix socket. Neither the app nor a central daemon is the
//! program's parent, so the app can come and go, and a holder that dies or
//! is upgraded takes only its own program with it (as dtach and abduco do).
//!
//! ```text
//! launchd
//!  └─ ground-control hold claude-1   owns the PTY, keeps the screen
//!      └─ zsh → claude
//! app ──connects──▶ ~/.local/state/ground-control/pty/claude-1.sock
//! ```
//!
//! - [`screen`]: the emulator, Ghostty's libghostty-vt.
//! - [`protocol`]: what holders and clients say to each other.
//! - [`holder`]: starting a holder and running one.
//! - [`client`]: finding holders and attaching to them.

pub mod client;
pub mod holder;
pub mod protocol;
pub mod screen;
pub mod view;
