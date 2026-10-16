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

use clap::Parser;
use color_eyre::Result;
use futures::StreamExt;
use gc_app::{Effect, Model, Msg, update, view};
use gc_backend::domain::DomainEvent;
use gc_backend::mock::fixtures;
use gc_ui::Theme;
use jiff::Timestamp;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{Event, EventStream, KeyEventKind};

/// Command-line options.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    color_eyre::install()?;
    Args::parse();
    let mut terminal = ratatui::init();
    let result = run(&mut terminal).await;
    ratatui::restore();
    result
}

/// Draws, waits for the next event, updates, and carries out effects until
/// one of them is [`Effect::Quit`].
async fn run(terminal: &mut DefaultTerminal) -> Result<()> {
    let now = Timestamp::now();
    let mut model = Model::new(
        Theme::default(),
        env!("CARGO_PKG_VERSION"),
        fixtures::me(),
        now,
    );
    // Until the backend boundary lands (HGR-223), the mock's fixtures stand
    // in for it as one snapshot.
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now)))),
    );
    let mut events = EventStream::new();
    loop {
        terminal.draw(|frame| view(&model, frame))?;
        let Some(event) = events.next().await else {
            return Ok(());
        };
        let msg = match event? {
            Event::Key(key) if key.kind == KeyEventKind::Press => Msg::Key(key),
            Event::Resize(..) => Msg::Resize,
            _ => continue,
        };
        if update(&mut model, msg).contains(&Effect::Quit) {
            return Ok(());
        }
    }
}
