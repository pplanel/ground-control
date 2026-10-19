//! Keys to actions, in one table.
//!
//! The table is the single source for what keys do: resolving keys, the
//! hint bar and the help overlay all read it, so they can't drift apart.
//! Bindings are sequences, as in vim (`gg`, `ctrl-w l`), and point at an
//! [`ActionId`]: the core's own bindings are written with crokey's `key!`,
//! which checks every key at compile time, and connectors' suggestions
//! are parsed and join the table only if they don't clash.

use crokey::{KeyCombination, KeyCombinationFormat, key};
use gc_domain::id::ActionId;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use thiserror::Error;

use super::intent::{Direction, Intent};

/// One entry of the table: the key sequences that run an action, and how
/// help shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Every sequence that runs [`Binding::action`]; usually one or two.
    pub sequences: Vec<Vec<KeyCombination>>,
    /// What those keys run.
    pub action: ActionId,
    /// The line in the help overlay.
    pub help: String,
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
/// capital stays capital. Back-tab is written as it is typed,
/// `shift-tab`.
pub fn key_label(key: KeyCombination) -> String {
    if key == KeyCombination::new(KeyCode::BackTab, KeyModifiers::SHIFT) {
        return "shift-tab".into();
    }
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
/// assert_eq!(sequence_label(&[key!(g), key!(shift - t)]), "gT");
/// assert_eq!(sequence_label(&[key!(ctrl - w), key!(l)]), "ctrl-w l");
/// ```
pub fn sequence_label(keys: &[KeyCombination]) -> String {
    let labels: Vec<String> = keys.iter().copied().map(key_label).collect();
    // Single characters run together, capitals included (`gT`).
    let plain = labels.iter().all(|l| l.chars().count() == 1);
    labels.join(if plain { "" } else { " " })
}

/// What a sequence of keys amounts to so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// The keys complete a binding.
    Action(ActionId),
    /// The keys start one or more bindings; wait for the next key.
    Pending,
    /// No binding starts with these keys.
    Unbound,
}

/// Why a binding can't join the table.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BindError {
    /// The keys don't parse.
    #[error("can't read keys {0:?}")]
    Keys(String),
    /// The keys, or a sequence they start or extend, already run something.
    #[error("{keys} already runs {taken}")]
    Taken {
        /// The keys asked for.
        keys: String,
        /// The action they clash with.
        taken: ActionId,
    },
}

/// The key table for Normal mode.
///
/// ```
/// use crokey::key;
/// use gc_app::nav::{Keymap, Resolution};
/// use gc_domain::id::ActionId;
///
/// let keymap = Keymap::vim();
/// assert_eq!(keymap.resolve(&[key!(j)]), Resolution::Action(ActionId::new("core.down")));
/// assert_eq!(keymap.resolve(&[key!(g)]), Resolution::Pending);
/// assert_eq!(keymap.resolve(&[key!(g), key!(g)]), Resolution::Action(ActionId::new("core.top")));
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
        let bind =
            |sequences: Vec<Vec<KeyCombination>>, intent: Intent, help: &str, hint| Binding {
                sequences: sequences
                    .into_iter()
                    .map(|s| s.into_iter().map(canonical).collect())
                    .collect(),
                action: intent.action(),
                help: help.into(),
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
                bind(
                    vec![vec![key!(enter)]],
                    Intent::Open,
                    "open a room, a message, details; edit a setting",
                    Some("open"),
                ),
                bind(
                    vec![vec![key!(o)]],
                    Intent::Inspect,
                    "the selection's details, whole",
                    None,
                ),
                bind(
                    vec![vec![key!(esc)]],
                    Intent::Back,
                    "back, close, hide the details",
                    None,
                ),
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
                bind(
                    vec![vec![key!(a)]],
                    Intent::Approve,
                    "approve the selected request",
                    None,
                ),
                bind(
                    vec![vec![key!(d)]],
                    Intent::Deny,
                    "deny the selected request",
                    None,
                ),
                bind(
                    vec![vec![key!(']'), key!(p)]],
                    Intent::NextPending,
                    "next request waiting",
                    None,
                ),
                bind(
                    vec![vec![key!('['), key!(p)]],
                    Intent::PreviousPending,
                    "previous request waiting",
                    None,
                ),
                bind(
                    vec![vec![key!(shift - l)], vec![key!(g), key!(t)]],
                    Intent::NextTab,
                    "next tab",
                    None,
                ),
                bind(
                    vec![vec![key!(shift - h)], vec![key!(g), key!(shift - t)]],
                    Intent::PreviousTab,
                    "previous tab",
                    None,
                ),
                bind(
                    vec![vec![key!(']'), key!(t)]],
                    Intent::NextTable,
                    "next table in a connector's tab",
                    None,
                ),
                bind(
                    vec![vec![key!('['), key!(t)]],
                    Intent::PreviousTable,
                    "previous table in a connector's tab",
                    None,
                ),
                bind(
                    vec![vec![key!(space)]],
                    Intent::Switch,
                    "find a room",
                    Some("rooms"),
                ),
                bind(
                    vec![vec![key!(shift - a)]],
                    Intent::Answer,
                    "answer a connector's question",
                    None,
                ),
                bind(
                    vec![vec![key!(tab)]],
                    Intent::NextButton,
                    "next button, where buttons have focus",
                    None,
                ),
                bind(
                    vec![vec![key!(backtab)]],
                    Intent::PreviousButton,
                    "previous button",
                    None,
                ),
                bind(vec![vec![key!('?')]], Intent::Help, "keys", Some("keys")),
            ],
        }
    }

    /// Every binding, in table order.
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// Adds `keys`, written as space-separated key names (`g a r`,
    /// `ctrl-w l`), to run `action`, unless they don't parse or clash with
    /// a binding already there: the same keys, or a sequence that starts
    /// or extends them, so one of the two could never be typed.
    ///
    /// ```
    /// use gc_app::nav::{BindError, Keymap};
    /// use gc_domain::id::ActionId;
    ///
    /// let mut keymap = Keymap::vim();
    /// let rerun = ActionId::new("github.ci.rerun");
    /// assert_eq!(keymap.bind("g a r", rerun.clone(), "re-run CI"), Ok(()));
    /// assert_eq!(
    ///     keymap.bind("g", rerun, "re-run CI"),
    ///     Err(BindError::Taken { keys: "g".into(), taken: ActionId::new("core.top") }),
    /// );
    /// ```
    pub fn bind(&mut self, keys: &str, action: ActionId, help: &str) -> Result<(), BindError> {
        let sequence = keys
            .split_whitespace()
            .map(|k| crokey::parse(k).map(canonical))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| BindError::Keys(keys.into()))?;
        if sequence.is_empty() {
            return Err(BindError::Keys(keys.into()));
        }
        let clash = self.bindings.iter().find(|b| {
            b.sequences
                .iter()
                .any(|s| s.starts_with(&sequence) || sequence.starts_with(s))
        });
        if let Some(clash) = clash {
            return Err(BindError::Taken {
                keys: keys.into(),
                taken: clash.action.clone(),
            });
        }
        self.bindings.push(Binding {
            sequences: vec![sequence],
            action,
            help: help.into(),
            hint: None,
        });
        Ok(())
    }

    /// The keys bound to `action`, as help writes them.
    pub fn keys_for(&self, action: &ActionId) -> Option<String> {
        self.bindings
            .iter()
            .find(|b| b.action == *action)
            .map(Binding::keys_label)
    }

    /// What `keys`, typed in order, amount to.
    pub fn resolve(&self, keys: &[KeyCombination]) -> Resolution {
        let keys: Vec<KeyCombination> = keys.iter().copied().map(canonical).collect();
        let sequences = || {
            self.bindings
                .iter()
                .flat_map(|b| b.sequences.iter().map(move |s| (s, &b.action)))
        };
        if let Some((_, action)) = sequences().find(|(s, _)| **s == keys) {
            return Resolution::Action(action.clone());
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
    fn shift_tab_from_the_terminal_matches_the_table() {
        let keymap = Keymap::vim();
        let back = from_terminal(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(
            keymap.resolve(&[back]),
            Resolution::Action(Intent::PreviousButton.action())
        );
    }

    #[test]
    fn shifted_letters_and_symbols_match_the_table() {
        let keymap = Keymap::vim();
        let big_g = from_terminal(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(
            keymap.resolve(&[big_g]),
            Resolution::Action(Intent::Bottom.action())
        );
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            let question = from_terminal(KeyCode::Char('?'), modifiers);
            assert_eq!(
                keymap.resolve(&[question]),
                Resolution::Action(Intent::Help.action()),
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
            Resolution::Action(Intent::Focus(Direction::Right).action())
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
