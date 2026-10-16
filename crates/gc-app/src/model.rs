//! What the app knows and shows.

use gc_ui::Theme;
use gc_ui::logo::Logo;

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
    pub(crate) mode: Mode,
    pub(crate) status: Option<Status>,
}

impl Model {
    /// A fresh app in Normal mode, drawn with `theme`, showing `version`.
    pub fn new(theme: Theme, version: &str) -> Self {
        let logo = Logo::new(&theme, version);
        Self {
            theme,
            logo,
            mode: Mode::default(),
            status: None,
        }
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
