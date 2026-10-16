//! What the app knows and shows.

use crokey::KeyCombination;
use gc_domain::World;
use gc_domain::id::{MemberId, MessageId};
use gc_domain::room::Room;
use gc_ui::Theme;
use gc_ui::logo::Logo;
use jiff::Timestamp;
use ratatui::layout::Rect;

use crate::lobby::LobbyRegions;
use crate::nav::{self, Keymap, Panel};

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
    pub(crate) keymap: Keymap,
    /// Keys of a sequence typed so far, such as the first `g` of `gg`.
    pub(crate) pending: Vec<KeyCombination>,
    pub(crate) screen: Rect,
    pub(crate) focus: Panel,
    pub(crate) selected_room: Option<Room>,
    pub(crate) selected_message: Option<MessageId>,
    /// Whether the keys overlay is open.
    pub(crate) help: bool,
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
            keymap: Keymap::vim(),
            pending: Vec::new(),
            screen: Rect::default(),
            focus: Panel::default(),
            selected_room: None,
            selected_message: None,
            help: false,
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

    /// The panel with focus, among those on screen.
    pub fn focus(&self) -> Panel {
        self.panels().visible(self.focus)
    }

    /// The selected room in the navigator, if any.
    pub fn selected_room(&self) -> Option<&Room> {
        self.selected_room.as_ref()
    }

    /// The selected message in the feed, if any.
    pub fn selected_message(&self) -> Option<&MessageId> {
        self.selected_message.as_ref()
    }

    /// Whether the keys overlay is open.
    pub fn help_open(&self) -> bool {
        self.help
    }

    /// Where the lobby goes: the screen minus the bottom line.
    pub(crate) fn lobby_area(&self) -> Rect {
        Rect {
            height: self.screen.height.saturating_sub(1),
            ..self.screen
        }
    }

    /// The focusable panels on screen, left to right.
    pub(crate) fn panels(&self) -> nav::Layout {
        let regions = LobbyRegions::new(self.lobby_area());
        nav::Layout::new(
            regions
                .rooms
                .map(|_| Panel::Navigator)
                .into_iter()
                .chain([Panel::Feed]),
        )
    }
}
