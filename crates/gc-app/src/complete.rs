//! Tab completion in the command bar: `/commands` and `@mentions`.
//!
//! Tab completes the word before the cursor and Shift-Tab goes back. With
//! several candidates, each further Tab replaces the last one with the
//! next, as vim's wildmenu does, and the bottom line shows them all.
//! While they show, Enter takes the one in place (it doesn't send) and Esc
//! puts back what was typed; any other key keeps what is there and ends
//! the round.
//!
//! - A line starting with `/` completes to a command of the registry,
//!   connectors' included (`/gh r` → `/gh rerun`, or fuzzily, `/gr`).
//! - A word starting with `@` completes to a member's mention: its name,
//!   when a source that knows it gave it and it reads as one word
//!   (`@liet` for `claude:liet`), else its id. The open room's members,
//!   or everyone in the lobby. It matches the id or the shown name,
//!   fuzzily and ignoring case.

use gc_domain::id::MemberId;
use gc_domain::room::Room;
use gc_domain::world::World;

use crate::model::{Model, Screen};
use crate::{fuzzy, present};

/// A round of completion: where the completed text starts, and what it
/// can become.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Completion {
    /// The column, in characters, where the completed text starts.
    start: usize,
    /// What was typed there before Tab, for Esc to put back.
    typed: String,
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
    let Some((start, typed, candidates)) = candidates(model) else {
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
            typed,
            candidates,
            index,
        });
    }
}

/// Ends the round keeping the candidate in place; whether one was under
/// way.
pub(crate) fn accept(model: &mut Model) -> bool {
    model.completion.take().is_some()
}

/// Ends the round putting back what was typed; whether one was under way.
pub(crate) fn cancel(model: &mut Model) -> bool {
    let Some(round) = model.completion.take() else {
        return false;
    };
    replace(model, round.start, &round.typed);
    true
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

/// Where the word before the cursor starts, what was typed of it, and
/// what it can become; `None` when it is neither a command nor a mention,
/// or nothing matches.
fn candidates(model: &Model) -> Option<(usize, String, Vec<Candidate>)> {
    let (row, col) = (model.bar.cursor().0, model.bar.cursor().1);
    let before: Vec<char> = model.bar.lines().get(row)?.chars().take(col).collect();
    let (start, typed, candidates) = if row == 0 && before.first() == Some(&'/') {
        let typed: String = before[1..].iter().collect();
        let candidates = commands(model, &typed);
        (1, typed, candidates)
    } else {
        let word_start = before
            .iter()
            .rposition(|c| c.is_whitespace())
            .map_or(0, |i| i + 1);
        if before.get(word_start) != Some(&'@') {
            return None;
        }
        let typed: String = before[word_start + 1..].iter().collect();
        let candidates = mentions(model, &typed);
        (word_start + 1, typed, candidates)
    };
    (!candidates.is_empty()).then_some((start, typed, candidates))
}

/// The registry's commands that match `typed`, fuzzily, best first, each
/// by its first name.
fn commands(model: &Model, typed: &str) -> Vec<Candidate> {
    let names = model
        .registry
        .entries()
        .iter()
        .filter_map(|e| e.commands.first())
        .map(|c| (c.clone(), c.clone()))
        .collect();
    fuzzy::rank(typed, names)
        .into_iter()
        .map(|c| Candidate {
            text: format!("{c} "),
            label: format!("/{c}"),
        })
        .collect()
}

/// The members to mention that match `typed` by id or shown name,
/// fuzzily, best first: the open room's, or everyone's from the lobby;
/// never me.
fn mentions(model: &Model, typed: &str) -> Vec<Candidate> {
    let ids = match &model.screen {
        Screen::Room(room @ (Room::Project(_) | Room::Direct(_) | Room::Group(_))) => {
            present::member_order(&model.world, room, &model.me)
        }
        Screen::Room(Room::Alerts) | Screen::Lobby => model
            .world
            .members()
            .filter(|m| m.here())
            .map(|m| m.id.clone())
            .collect(),
    };
    let ids: Vec<MemberId> = ids.into_iter().filter(|id| *id != model.me).collect();
    let named = ids
        .iter()
        .map(|id| {
            let name = model.world.member(id).map(|m| m.name.clone());
            let text = format!("{id} {}", name.unwrap_or_default());
            (mention(&model.world, id, &ids), text)
        })
        .collect();
    fuzzy::rank(typed, named)
        .into_iter()
        .map(|mention| Candidate {
            text: format!("{mention} "),
            label: format!("@{mention}"),
        })
        .collect()
}

/// How member `id` is mentioned, among `others`: by the name a source
/// that knows it gave it, which the sessions route by (`liet`), if that
/// reads as one mention and no other member goes by it; else by its id.
fn mention(world: &World, id: &MemberId, others: &[MemberId]) -> String {
    let Some(name) = world.known_name(id).filter(|name| one_word(name)) else {
        return id.to_string();
    };
    let lower = name.to_lowercase();
    let taken = others.iter().filter(|other| *other != id).any(|other| {
        other.to_string().to_lowercase() == lower
            || world
                .known_name(other)
                .is_some_and(|n| n.to_lowercase() == lower)
    });
    // A name that is its id spelled another way (`Liet`) is the id.
    if taken || id.to_string().to_lowercase() == lower {
        id.to_string()
    } else {
        name.to_string()
    }
}

/// Whether `name` reads whole as a mention (`@name`): letters, digits,
/// `-` and `_`, not ending in `_` (see [`gc_domain::message::mentions`]).
fn one_word(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        && name
            .chars()
            .last()
            .is_some_and(|c| c.is_alphanumeric() || c == '-')
}
