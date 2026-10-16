//! What the app knows and shows.

use gc_domain::World;
use gc_domain::id::MemberId;
use gc_ui::Theme;
use gc_ui::logo::Logo;
use jiff::Timestamp;

/// Which vim mode the app is in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    /// Keys move and act.
    #[default]
    Normal,
    /// Keys edit the `:` command line; holds what has been typed after `:`.
    Command(String),
}

/// A one-line message on the bottom line, as vim shows after a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Something went wrong, such as an unknown command.
    Error(String),
}

/// The whole UI state.
#[derive(Debug, Clone)]
pub struct Model {
    pub(crate) theme: Theme,
    pub(crate) logo: Logo,
    pub(crate) world: World,
    pub(crate) me: MemberId,
    pub(crate) now: Timestamp,
    pub(crate) mode: Mode,
    pub(crate) status: Option<Status>,
}

impl Model {
    /// A fresh app for `me`, in Normal mode, drawn with `theme`, showing
    /// `version`, with times shown relative to `now`.
    pub fn new(theme: Theme, version: &str, me: MemberId, now: Timestamp) -> Self {
        let logo = Logo::new(&theme, version);
        Self {
            theme,
            logo,
            world: World::default(),
            me,
            now,
            mode: Mode::default(),
            status: None,
        }
    }

    /// Everything known so far.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The current mode.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// The message on the bottom line, if any.
    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }
}
