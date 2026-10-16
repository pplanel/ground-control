//! Tab completion in the command bar: `/commands` and `@mentions`.
//!
//! Tab completes the word before the cursor and Shift-Tab goes back. With
//! several candidates, each further Tab replaces the last one with the
//! next, as vim's wildmenu does, and the bottom line shows them all. Any
//! other key keeps what is there and ends the round.
//!
//! - A line starting with `/` completes to a command of the registry,
//!   connectors' included (`/gh r` → `/gh rerun`).
//! - A word starting with `@` completes to a member's id, the name
//!   mentions use: the open room's members, or everyone in the lobby.
//!   It matches the id or the shown name, ignoring case.

use gc_domain::room::Room;

use crate::model::{Model, Screen};
use crate::present;

/// A round of completion: where the completed text starts, and what it
/// can become.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Completion {
    /// The column, in characters, where the completed text starts.
    start: usize,
    /// What can go there.
    pub(crate) candidates: Vec<Candidate>,
    /// The candidate in place now.
    pub(crate) index: usize,
}

/// Something the word can become.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// What goes in the bar, with the space after it.
    text: String,
    /// How the bottom line shows it: `/gh rerun`, `@liet`.
    pub(crate) label: String,
}

/// Which way Tab moves through the candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Tab: the next one.
    Next,
    /// Shift-Tab: the one before.
    Previous,
}

/// Completes the word before the cursor, or moves to the next candidate
/// if a round is under way. With a single candidate the round ends at
/// once, so the next Tab starts on the next word.
pub(crate) fn complete(model: &mut Model, step: Step) {
    if let Some(mut round) = model.completion.take() {
        let len = round.candidates.len();
        round.index = match step {
            Step::Next => (round.index + 1) % len,
            Step::Previous => (round.index + len - 1) % len,
        };
        replace(model, round.start, &round.candidates[round.index].text);
        model.completion = Some(round);
        return;
    }
    let Some((start, candidates)) = candidates(model) else {
        return;
    };
    let index = match step {
        Step::Next => 0,
        Step::Previous => candidates.len() - 1,
    };
    replace(model, start, &candidates[index].text);
    if candidates.len() > 1 {
        model.completion = Some(Completion {
            start,
            candidates,
            index,
        });
    }
}

/// Puts `text` in place of everything from column `start` to the cursor.
fn replace(model: &mut Model, start: usize, text: &str) {
    let (row, col) = (model.bar.cursor().0, model.bar.cursor().1);
    let to_u16 = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    model.bar.move_cursor(ratatui_textarea::CursorMove::Jump(
        to_u16(row),
        to_u16(start),
    ));
    model.bar.delete_str(col.saturating_sub(start));
    model.bar.insert_str(text);
}

/// Where the word before the cursor starts, and what it can become; `None`
/// when it is neither a command nor a mention, or nothing matches.
fn candidates(model: &Model) -> Option<(usize, Vec<Candidate>)> {
    let (row, col) = (model.bar.cursor().0, model.bar.cursor().1);
    let before: Vec<char> = model.bar.lines().get(row)?.chars().take(col).collect();
    let (start, candidates) = if row == 0 && before.first() == Some(&'/') {
        let typed: String = before[1..].iter().collect();
        (1, commands(model, &typed))
    } else {
        let word_start = before
            .iter()
            .rposition(|c| c.is_whitespace())
            .map_or(0, |i| i + 1);
        if before.get(word_start) != Some(&'@') {
            return None;
        }
        let typed: String = before[word_start + 1..].iter().collect();
        (word_start + 1, mentions(model, &typed))
    };
    (!candidates.is_empty()).then_some((start, candidates))
}

/// The registry's commands that start with `typed`, each by its first
/// name, in registry order.
fn commands(model: &Model, typed: &str) -> Vec<Candidate> {
    model
        .registry
        .entries()
        .iter()
        .filter_map(|e| e.commands.first())
        .filter(|c| c.starts_with(typed))
        .map(|c| Candidate {
            text: format!("{c} "),
            label: format!("/{c}"),
        })
        .collect()
}

/// The members to mention that match `typed`: the open room's in the
/// order the room lists them, or everyone's from the lobby; never me.
fn mentions(model: &Model, typed: &str) -> Vec<Candidate> {
    let ids = match &model.screen {
        Screen::Room(room @ (Room::Project(_) | Room::Direct(_))) => {
            present::member_order(&model.world, room, &model.me)
        }
        Screen::Room(Room::Alerts) | Screen::Lobby => {
            model.world.members().map(|m| m.id.clone()).collect()
        }
    };
    let typed = typed.to_lowercase();
    ids.into_iter()
        .filter(|id| *id != model.me)
        .filter(|id| {
            let name = model.world.member(id).map(|m| m.name.to_lowercase());
            id.to_string().to_lowercase().starts_with(&typed)
                || name.is_some_and(|n| n.starts_with(&typed))
        })
        .map(|id| Candidate {
            text: format!("{id} "),
            label: format!("@{id}"),
        })
        .collect()
}
