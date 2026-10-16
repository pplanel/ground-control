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
//! - `gc-backend` holds the connectors: integrations that report domain
//!   events and carry commands out.
//! - `gc-app` keeps the state, decides, and lays out the screens.
//! - `gc-ui` draws view models in the charmtone theme.

use std::ops::ControlFlow;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use color_eyre::Result;
use futures::StreamExt;
use gc_app::nav::Direction;
use gc_app::{Effect, Model, Msg, update, view};
use gc_backend::connector::{AnyConnector, Emit, Stamper, Timed};
use gc_backend::domain::{Command, DomainEvent, World};
use gc_backend::mock::{MockGithub, Responder, fixtures};
use gc_ui::Theme;
use gc_ui::icons::Icons;
use jiff::Timestamp;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{Event, EventStream, KeyEventKind};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};

/// How many backend events may wait before senders have to.
const BACKLOG: usize = 1024;
/// How often the clock moves on, for "4m ago" to stay true.
const CLOCK: Duration = Duration::from_secs(15);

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

/// Draws, waits for the next key, backend event or clock tick, updates,
/// and carries out effects until one of them is [`Effect::Quit`].
///
/// Backend events reach the model through one channel, so the model has a
/// single owner and needs no lock. Everything waiting in the channel is
/// applied before the next draw, so a burst of events costs one frame.
async fn run(terminal: &mut DefaultTerminal, theme: Theme) -> Result<()> {
    let now = Timestamp::now();
    let mut model = Model::new(theme, env!("CARGO_PKG_VERSION"), fixtures::me(), now);
    // The mock stands in for real sources: its fixtures as one snapshot,
    // and two pretend connectors.
    let events = fixtures::events(now);
    let mut connectors: Vec<Box<dyn AnyConnector>> = vec![
        Box::new(Responder::new(fixtures::me(), &events)),
        Box::new(MockGithub::default()),
    ];
    let world: World = events.into_iter().collect();
    let last = world.all_messages().map(|m| m.id.clone()).max();
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(world))),
    );
    for connector in &mut connectors {
        let capabilities = connector.capabilities();
        model.plug(connector.name(), connector.actions(), capabilities);
    }
    let (tx, mut rx) = mpsc::channel(BACKLOG);
    let mut stamper = Stamper::after(last);
    let size = terminal.size()?;
    update(
        &mut model,
        Msg::Resize {
            width: size.width,
            height: size.height,
        },
    );
    let mut terminal_events = EventStream::new();
    let mut clock = tokio::time::interval(CLOCK);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        terminal.draw(|frame| view(&model, frame))?;
        let msgs = tokio::select! {
            event = terminal_events.next() => {
                let Some(event) = event else { return Ok(()) };
                match event? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => vec![Msg::Key(key)],
                    Event::Resize(width, height) => vec![Msg::Resize { width, height }],
                    _ => continue,
                }
            }
            Some(emit) = rx.recv() => {
                // Stamped as delivered, so ids follow arrival order.
                let now = Timestamp::now();
                let mut msgs = vec![Msg::Now(now), Msg::Domain(stamper.stamp(emit, now))];
                while let Ok(emit) = rx.try_recv() {
                    msgs.push(Msg::Domain(stamper.stamp(emit, now)));
                }
                msgs
            }
            _ = clock.tick() => vec![Msg::Now(Timestamp::now())],
        };
        for msg in msgs {
            for effect in update(&mut model, msg) {
                if carry_out(effect, &mut connectors, &tx).is_break() {
                    return Ok(());
                }
            }
        }
    }
}

/// Does what an effect asks, outside the model. Breaks on [`Effect::Quit`].
fn carry_out(
    effect: Effect,
    connectors: &mut [Box<dyn AnyConnector>],
    tx: &mpsc::Sender<Emit>,
) -> ControlFlow<()> {
    match effect {
        Effect::Quit => return ControlFlow::Break(()),
        Effect::FocusPane(direction) => focus_tmux_pane(direction),
        Effect::Send(command) => send(&command, connectors, tx.clone()),
    }
    ControlFlow::Continue(())
}

/// Hands `command` to every connector and plays back what follows, each
/// thing at its time, in order, on a task of its own.
fn send(command: &Command, connectors: &mut [Box<dyn AnyConnector>], tx: mpsc::Sender<Emit>) {
    let sent = Instant::now();
    let mut timeline: Vec<Timed> = connectors
        .iter_mut()
        .flat_map(|c| c.handle(command))
        .collect();
    // Stable, so each connector's order holds at the same moment.
    timeline.sort_by_key(|t| t.after);
    tokio::spawn(async move {
        for timed in timeline {
            tokio::time::sleep_until(sent + timed.after.unsigned_abs()).await;
            if tx.send(timed.emit).await.is_err() {
                return; // The app is gone.
            }
        }
    });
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
