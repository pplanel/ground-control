//! Keys to intents, in one table.
//!
//! The table is the single source for what keys do: resolving keys, the
//! hint bar and the help overlay all read it, so they can't drift apart.
//! Bindings are sequences, as in vim (`gg`, `ctrl-w l`), written with
//! crokey's `key!`, which checks every key at compile time.

use crokey::{KeyCombination, KeyCombinationFormat, key};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use super::intent::{Direction, Intent};

/// One entry of the table: the key sequences that mean an intent, and how
/// help shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Every sequence that means [`Binding::intent`]; usually one or two.
    pub sequences: Vec<Vec<KeyCombination>>,
    /// What those keys mean.
    pub intent: Intent,
    /// The line in the help overlay.
    pub help: &'static str,
    /// A short label for the hint bar; `None` keeps it out of the bar.
    pub hint: Option<&'static str>,
}

impl Binding {
    /// How help writes the keys: each sequence as [`sequence_label`], the
    /// alternatives joined by `/` (`j/down`), or by a space when `/` is one
    /// of the keys (`/ :`).
    pub fn keys_label(&self) -> String {
        let labels: Vec<String> = self.sequences.iter().map(|s| sequence_label(s)).collect();
        // `/` can't separate alternatives when it is one of them.
        let separator = if labels.iter().any(|l| l.contains('/')) {
            " "
        } else {
            "/"
        };
        labels.join(separator)
    }
}

/// How a key is written: `ctrl-h`, `G`, `enter`, `esc`. Named keys and
/// modifiers are lowercase; a single character is the key itself, so a
/// capital stays capital.
pub fn key_label(key: KeyCombination) -> String {
    let format = KeyCombinationFormat::default()
        .with_lowercase_modifiers()
        .with_implicit_shift();
    let label = format.to_string(key);
    if label.chars().count() > 1 {
        label.to_lowercase()
    } else {
        label
    }
}

/// How a sequence is written: plain characters run together, as vim
/// writes them (`gg`); anything with a modifier is spaced (`ctrl-w l`).
///
/// ```
/// use crokey::key;
/// use gc_app::nav::sequence_label;
///
/// assert_eq!(sequence_label(&[key!(g), key!(g)]), "gg");
/// assert_eq!(sequence_label(&[key!(ctrl - w), key!(l)]), "ctrl-w l");
/// ```
pub fn sequence_label(keys: &[KeyCombination]) -> String {
    let labels: Vec<String> = keys.iter().copied().map(key_label).collect();
    let plain = keys.iter().all(|k| k.as_letter().is_some());
    labels.join(if plain { "" } else { " " })
}

/// What a sequence of keys amounts to so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The keys complete a binding.
    Intent(Intent),
    /// The keys start one or more bindings; wait for the next key.
    Pending,
    /// No binding starts with these keys.
    Unbound,
}

/// The key table for Normal mode.
///
/// ```
/// use crokey::key;
/// use gc_app::nav::{Intent, Keymap, Resolution};
///
/// let keymap = Keymap::vim();
/// assert_eq!(keymap.resolve(&[key!(j)]), Resolution::Intent(Intent::Down));
/// assert_eq!(keymap.resolve(&[key!(g)]), Resolution::Pending);
/// assert_eq!(keymap.resolve(&[key!(g), key!(g)]), Resolution::Intent(Intent::Top));
/// assert_eq!(keymap.resolve(&[key!(z)]), Resolution::Unbound);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    bindings: Vec<Binding>,
}

impl Keymap {
    /// The vim-flavoured table Ground Control ships with.
    pub fn vim() -> Self {
        use Direction::{Down, Left, Right, Up};
        let bind = |sequences: Vec<Vec<KeyCombination>>, intent, help, hint| Binding {
            sequences: sequences
                .into_iter()
                .map(|s| s.into_iter().map(canonical).collect())
                .collect(),
            intent,
            help,
            hint,
        };
        Self {
            bindings: vec![
                bind(
                    vec![vec![key!(j)], vec![key!(down)]],
                    Intent::Down,
                    "move down",
                    Some("move"),
                ),
                bind(
                    vec![vec![key!(k)], vec![key!(up)]],
                    Intent::Up,
                    "move up",
                    None,
                ),
                bind(
                    vec![vec![key!(g), key!(g)]],
                    Intent::Top,
                    "first item",
                    None,
                ),
                bind(
                    vec![vec![key!(shift - g)]],
                    Intent::Bottom,
                    "last item",
                    None,
                ),
                bind(vec![vec![key!(enter)]], Intent::Open, "open", Some("open")),
                bind(vec![vec![key!(esc)]], Intent::Back, "back, close", None),
                bind(
                    vec![vec![key!(ctrl - h)], vec![key!(ctrl - w), key!(h)]],
                    Intent::Focus(Left),
                    "focus the panel to the left",
                    Some("panes"),
                ),
                bind(
                    vec![vec![key!(ctrl - j)], vec![key!(ctrl - w), key!(j)]],
                    Intent::Focus(Down),
                    "focus the panel below",
                    None,
                ),
                bind(
                    vec![vec![key!(ctrl - k)], vec![key!(ctrl - w), key!(k)]],
                    Intent::Focus(Up),
                    "focus the panel above",
                    None,
                ),
                bind(
                    vec![vec![key!(ctrl - l)], vec![key!(ctrl - w), key!(l)]],
                    Intent::Focus(Right),
                    "focus the panel to the right",
                    None,
                ),
                bind(
                    vec![vec![key!(i)]],
                    Intent::Write,
                    "write in the command bar",
                    Some("write"),
                ),
                bind(
                    vec![vec![key!('/')], vec![key!(':')]],
                    Intent::Command,
                    "type a /command",
                    Some("command"),
                ),
                bind(vec![vec![key!('?')]], Intent::Help, "keys", Some("keys")),
            ],
        }
    }

    /// Every binding, in table order.
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// What `keys`, typed in order, amount to.
    pub fn resolve(&self, keys: &[KeyCombination]) -> Resolution {
        let keys: Vec<KeyCombination> = keys.iter().copied().map(canonical).collect();
        let sequences = || {
            self.bindings
                .iter()
                .flat_map(|b| b.sequences.iter().map(move |s| (s, b.intent)))
        };
        if let Some((_, intent)) = sequences().find(|(s, _)| **s == keys) {
            return Resolution::Intent(intent);
        }
        if sequences().any(|(s, _)| s.starts_with(&keys)) {
            return Resolution::Pending;
        }
        Resolution::Unbound
    }
}

/// A key as the table compares it. Terminals disagree on whether `?` or
/// `:` come with Shift, so Shift is dropped from symbols; for letters it is
/// meaningful (`G`) and crokey's normalization keeps it.
pub fn canonical(key: KeyCombination) -> KeyCombination {
    let key = key.normalized();
    match key.codes.first() {
        KeyCode::Char(c) if !c.is_alphabetic() && key.codes.len() == 1 => {
            KeyCombination::one_key(KeyCode::Char(*c), key.modifiers - KeyModifiers::SHIFT)
        }
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyEvent;

    use super::*;

    fn from_terminal(code: KeyCode, modifiers: KeyModifiers) -> KeyCombination {
        KeyCombination::from(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn shifted_letters_and_symbols_match_the_table() {
        let keymap = Keymap::vim();
        let big_g = from_terminal(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(keymap.resolve(&[big_g]), Resolution::Intent(Intent::Bottom));
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            let question = from_terminal(KeyCode::Char('?'), modifiers);
            assert_eq!(
                keymap.resolve(&[question]),
                Resolution::Intent(Intent::Help),
                "{modifiers:?}"
            );
        }
    }

    #[test]
    fn ctrl_w_starts_a_sequence() {
        let keymap = Keymap::vim();
        let ctrl_w = from_terminal(KeyCode::Char('w'), KeyModifiers::CONTROL);
        let l = from_terminal(KeyCode::Char('l'), KeyModifiers::NONE);
        assert_eq!(keymap.resolve(&[ctrl_w]), Resolution::Pending);
        assert_eq!(
            keymap.resolve(&[ctrl_w, l]),
            Resolution::Intent(Intent::Focus(Direction::Right))
        );
    }

    #[test]
    fn no_sequence_is_bound_twice() {
        let keymap = Keymap::vim();
        let all: Vec<_> = keymap
            .bindings()
            .iter()
            .flat_map(|b| b.sequences.iter())
            .collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b, "bound twice");
                assert!(
                    !b.starts_with(a) && !a.starts_with(b),
                    "{a:?} and {b:?} shadow each other"
                );
            }
        }
    }
}
