//! Reading something whole: Enter on a message the feed cut shows all of
//! it in a box over the screen, scrolled with vim's keys.
//!
//! The reader holds plain text and a title, not a message, so anything
//! too long for where it is shown can open in it.

use gc_ui::markdown::Format;
use gc_ui::reader::{max_scroll, page};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::model::Model;

/// What is open for reading, and how far down it is scrolled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reading {
    /// What it is, such as who wrote it and when.
    pub(crate) title: String,
    /// All of it.
    pub(crate) text: String,
    /// How it reads: a chat message as markdown.
    pub(crate) format: Format,
    /// The first wrapped line on screen.
    pub(crate) scroll: usize,
}

impl Reading {
    /// `text`, read as `format`, under `title`, from the top.
    pub(crate) fn new(title: String, text: String, format: Format) -> Self {
        Self {
            title,
            text,
            format,
            scroll: 0,
        }
    }
}

/// What a key does while the reader is open: j/k and the arrows move a
/// line, ctrl-d/ctrl-u half a page, g/G and Home/End to the ends; Esc or
/// q close it. Other keys do nothing, so nothing acts behind it.
pub(crate) fn key(model: &mut Model, key: KeyEvent) {
    let Some(reading) = model.reader.as_mut() else {
        return;
    };
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let half = (page(model.terminal) / 2).max(1);
    let last = max_scroll(&reading.text, reading.format, model.terminal);
    let scroll = reading.scroll;
    reading.scroll = match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            model.reader = None;
            return;
        }
        KeyCode::Char('d') if ctrl => scroll + half,
        KeyCode::Char('u') if ctrl => scroll.saturating_sub(half),
        KeyCode::PageDown => scroll + 2 * half,
        KeyCode::PageUp => scroll.saturating_sub(2 * half),
        KeyCode::Char('j') | KeyCode::Down => scroll + 1,
        KeyCode::Char('k') | KeyCode::Up => scroll.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => 0,
        KeyCode::Char('G') | KeyCode::End => last,
        _ => scroll,
    }
    .min(last);
}
