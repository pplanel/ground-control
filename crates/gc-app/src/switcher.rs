//! The room switcher: Space, type a few letters, Enter.
//!
//! It offers every room the navigator lists (projects, views, direct
//! conversations) and, after them, a direct conversation with each member
//! you haven't talked to yet, so a new DM with an agent or a colleague is
//! a few keys away. Matching is fuzzy, best first.

use gc_domain::room::{DirectId, Room};
use gc_ui::switcher::SwitcherRow;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::model::Model;
use crate::{fuzzy, present};

/// The switcher while it is open: what is typed, and which match is lit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Switcher {
    pub(crate) query: String,
    pub(crate) selected: usize,
}

/// Every room on offer, with how the switcher shows it, in navigator
/// order, then new direct conversations.
fn rooms(model: &Model) -> Vec<(Room, SwitcherRow)> {
    let mut rooms: Vec<(Room, SwitcherRow)> = present::room_order(&model.world, &model.me)
        .into_iter()
        .map(|room| {
            let kind = match room {
                Room::Project(_) => "project",
                Room::Alerts => "view",
                Room::Direct(_) => "direct",
                Room::Group(_) => "room",
            };
            let label = present::room_title(&model.world, &room, &model.me);
            let row = SwitcherRow {
                label,
                kind: kind.into(),
            };
            (room, row)
        })
        .collect();
    for member in model.world.members().filter(|m| m.here()) {
        let room = Room::Direct(DirectId::between(model.me.clone(), member.id.clone()));
        if member.id == model.me || rooms.iter().any(|(r, _)| *r == room) {
            continue;
        }
        let row = SwitcherRow {
            label: format!("@{}", member.name),
            kind: "new direct".into(),
        };
        rooms.push((room, row));
    }
    rooms
}

/// The rooms that match what is typed, best first.
pub(crate) fn matches(model: &Model, query: &str) -> Vec<(Room, SwitcherRow)> {
    let rooms = rooms(model)
        .into_iter()
        .map(|(room, row)| {
            let text = format!("{} {}", row.label, row.kind);
            ((room, row), text)
        })
        .collect();
    fuzzy::rank(query, rooms)
}

/// What a key does while the switcher is open. Returns the room to open,
/// if Enter chose one.
pub(crate) fn key(model: &mut Model, key: KeyEvent) -> Option<Room> {
    let switcher = model.switcher.as_mut()?;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => model.switcher = None,
        KeyCode::Enter => {
            let query = switcher.query.clone();
            let selected = switcher.selected;
            model.switcher = None;
            return matches(model, &query)
                .into_iter()
                .nth(selected)
                .map(|(room, _)| room);
        }
        KeyCode::Down | KeyCode::Tab => switcher.selected += 1,
        KeyCode::Char('n' | 'j') if ctrl => switcher.selected += 1,
        KeyCode::Up | KeyCode::BackTab => {
            switcher.selected = switcher.selected.saturating_sub(1);
        }
        KeyCode::Char('p' | 'k') if ctrl => {
            switcher.selected = switcher.selected.saturating_sub(1);
        }
        KeyCode::Backspace => {
            switcher.query.pop();
            switcher.selected = 0;
        }
        KeyCode::Char(c) if !ctrl => {
            switcher.query.push(c);
            switcher.selected = 0;
        }
        _ => {}
    }
    // Keep the selection on a match.
    if let Some(switcher) = &model.switcher {
        let count = matches(model, &switcher.query).len();
        let last = count.saturating_sub(1);
        if let Some(switcher) = model.switcher.as_mut() {
            switcher.selected = switcher.selected.min(last);
        }
    }
    None
}
