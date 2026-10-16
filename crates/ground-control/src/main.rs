//! Ground Control: a terminal command center shaped like a chat lobby.
//!
//! Every project is a room. Its center is the chat and feed, its side bars
//! show the agents working on it and the project's state, and tabs inside
//! the room manage Linear, GitHub issues, workflows, environments and
//! secrets. One level up, the lobby merges every room's feed and holds the
//! direct messages with coordinators and colleagues.
//!
//! This binary only wires the pieces together:
//!
//! ```text
//!   terminal ──keys──▶ ┌─────────┐ ──Effect──▶ runtime (this crate)
//!                      │ gc-app  │                 │
//!   gc-backend ─event─▶│ update  │ ◀──Command──────┘
//!   (mock, later       │ view    │──draws with──▶ gc-ui
//!    adapters)         └─────────┘
//!                           ▲
//!                       gc-domain: the shared vocabulary
//! ```
//!
//! - `gc-domain` holds projects, rooms, members and messages, with no I/O.
//! - `gc-backend` turns the world into domain events and carries commands
//!   back out.
//! - `gc-app` keeps the state, decides, and lays out the screens.
//! - `gc-ui` draws view models in the charmtone theme.

use clap::{Parser, ValueEnum};
use color_eyre::Result;
use futures::StreamExt;
use gc_app::nav::Direction;
use gc_app::{Effect, Model, Msg, update, view};
use gc_backend::domain::DomainEvent;
use gc_backend::mock::fixtures;
use gc_ui::Theme;
use gc_ui::icons::Icons;
use jiff::Timestamp;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{Event, EventStream, KeyEventKind};

/// Command-line options.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Which icons to draw. `auto` uses Nerd Font glyphs when the terminal
    /// is known to render them (set `NERD_FONT=1` to force it) and plain
    /// Unicode otherwise, as over SSH.
    #[arg(long, value_enum, default_value_t = IconSet::Auto)]
    icons: IconSet,
}

/// The choice behind `--icons`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum IconSet {
    /// Detect the terminal.
    Auto,
    /// Nerd Font glyphs.
    Nerd,
    /// Plain Unicode.
    Unicode,
}

impl IconSet {
    /// The icons to draw with, detecting the terminal for `Auto`. Only a
    /// clear yes picks Nerd Font glyphs; an unknown terminal gets Unicode.
    fn resolve(self) -> Icons {
        let nerd = match self {
            Self::Nerd => true,
            Self::Unicode => false,
            Self::Auto => {
                has_nerd_font::detect(&std::env::vars().collect::<Vec<_>>()).detected == Some(true)
            }
        };
        if nerd {
            Icons::nerd()
        } else {
            Icons::unicode()
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    color_eyre::install()?;
    let args = Args::parse();
    let theme = Theme {
        icons: args.icons.resolve(),
        ..Theme::default()
    };
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, theme).await;
    ratatui::restore();
    result
}

/// Draws, waits for the next event, updates, and carries out effects until
/// one of them is [`Effect::Quit`].
async fn run(terminal: &mut DefaultTerminal, theme: Theme) -> Result<()> {
    let now = Timestamp::now();
    let mut model = Model::new(theme, env!("CARGO_PKG_VERSION"), fixtures::me(), now);
    // Until the backend boundary lands (HGR-223), the mock's fixtures stand
    // in for it as one snapshot.
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now)))),
    );
    let size = terminal.size()?;
    update(
        &mut model,
        Msg::Resize {
            width: size.width,
            height: size.height,
        },
    );
    let mut events = EventStream::new();
    loop {
        terminal.draw(|frame| view(&model, frame))?;
        let Some(event) = events.next().await else {
            return Ok(());
        };
        let msg = match event? {
            Event::Key(key) if key.kind == KeyEventKind::Press => Msg::Key(key),
            Event::Resize(width, height) => Msg::Resize { width, height },
            _ => continue,
        };
        for effect in update(&mut model, msg) {
            match effect {
                Effect::Quit => return Ok(()),
                Effect::FocusPane(direction) => focus_tmux_pane(direction),
            }
        }
    }
}

/// Moves focus to the tmux pane in `direction`, as vim-tmux-navigator does
/// from vim. Outside tmux there is nowhere to go, so nothing happens. While
/// the window is zoomed no other pane is visible, so focus stays here too,
/// like the vim plugin's `tmux_navigator_disable_when_zoomed`; otherwise
/// `select-pane` would unzoom. A failed `tmux` call is ignored.
fn focus_tmux_pane(direction: Direction) {
    if std::env::var_os("TMUX").is_none() {
        return;
    }
    let flag = match direction {
        Direction::Left => "-L",
        Direction::Down => "-D",
        Direction::Up => "-U",
        Direction::Right => "-R",
    };
    // On a thread, so the children are reaped without blocking the UI.
    // This app's own pane, so the commands act from here even if another
    // pane took focus in the meantime.
    let pane = std::env::var("TMUX_PANE").unwrap_or_default();
    std::thread::spawn(move || {
        if tmux_window_zoomed(&pane) {
            return;
        }
        let _ = std::process::Command::new("tmux")
            .args(["select-pane", "-t", &pane, flag])
            .status();
    });
}

/// Whether the tmux window holding `pane` is zoomed.
fn tmux_window_zoomed(pane: &str) -> bool {
    std::process::Command::new("tmux")
        .args(["display-message", "-p", "-t", pane, "#{window_zoomed_flag}"])
        .output()
        .is_ok_and(|out| out.stdout.trim_ascii() == b"1")
}
