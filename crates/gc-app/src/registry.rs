//! One registry of everything that can be done, and how to reach it.
//!
//! The core and every plugged connector register actions here. An action
//! has one name ([`ActionId`]) and any number of ways in: `/commands` in
//! the bar and key sequences in the [`Keymap`]. The bar, the hint bar and
//! the help overlay all read this registry, so what they show is what
//! exists, and a connector that isn't plugged leaves no trace.

use gc_domain::action::{ActionSpec, Icon, Scope};
use gc_domain::form::FormSpec;
use gc_domain::id::{ActionId, PageId};
use gc_domain::page::PageSpec;
use thiserror::Error;

use crate::nav::{Intent, Keymap};

/// Who carries an action out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    /// The app itself.
    Core(Intent),
    /// The connector that offered it, given what it needs, after asking
    /// its form, if it has one.
    Connector(Scope, Option<FormSpec>),
    /// Going to a connector's tab on this page, in the room of the
    /// project in play.
    Tab(PageId),
}

/// A registered action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its name.
    pub id: ActionId,
    /// What it does, for help.
    pub summary: String,
    /// Who carries it out.
    pub run: Run,
    /// The `/commands` that run it, without the slash; the first is the
    /// one help shows.
    pub commands: Vec<String>,
    /// Whether it is its connector's main action.
    pub primary: bool,
    /// What its button shows beside its label, if anything.
    pub icon: Option<Icon>,
}

/// What a core action without keys does, for help.
fn unbound_summary(intent: Intent) -> &'static str {
    match intent {
        Intent::Metrics => "app metrics",
        _ => "quit",
    }
}

/// Why a command line didn't run.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CommandError {
    /// The line named no registered command.
    #[error("not a command: {0}")]
    Unknown(String),
}

/// Every action, its commands, and the keys that run them.
///
/// ```
/// use gc_app::{Registry, Run};
/// use gc_app::nav::Intent;
/// use gc_domain::action::{ActionSpec, Icon, Scope};
/// use gc_domain::id::ActionId;
///
/// let mut registry = Registry::core();
/// let (quit, _) = registry.command("q").unwrap();
/// assert_eq!(quit.run, Run::Core(Intent::Quit));
///
/// let problems = registry.plug(vec![ActionSpec {
///     id: ActionId::new("github.ci.rerun"),
///     summary: "re-run CI".into(),
///     scope: Scope::Project,
///     command: Some("gh rerun".into()),
///     keys: Some("g a r".into()),
///     form: None,
///     primary: true,
///     icon: None,
/// }]);
/// assert!(problems.is_empty());
/// let (rerun, args) = registry.command("gh rerun --failed").unwrap();
/// assert_eq!((rerun.id.to_string().as_str(), args.as_str()), ("github.ci.rerun", "--failed"));
/// ```
#[derive(Debug, Clone)]
pub struct Registry {
    entries: Vec<Entry>,
    keymap: Keymap,
}

impl Registry {
    /// The core's actions, with the vim keys and the core's commands.
    pub fn core() -> Self {
        let keymap = Keymap::vim();
        let entries = Intent::ALL
            .into_iter()
            .map(|intent| {
                let id = intent.action();
                let summary = keymap
                    .bindings()
                    .iter()
                    .find(|b| b.action == id)
                    .map_or(unbound_summary(intent), |b| b.help.as_str())
                    .to_string();
                let commands: &[&str] = match intent {
                    Intent::Quit => &["quit", "q", "qa", "qall"],
                    Intent::Help => &["help"],
                    Intent::Approve => &["approve"],
                    Intent::Deny => &["deny"],
                    Intent::Switch => &["rooms"],
                    Intent::Metrics => &["metrics"],
                    Intent::Answer => &["answer"],
                    _ => &[],
                };
                Entry {
                    id,
                    summary,
                    run: Run::Core(intent),
                    commands: commands.iter().map(ToString::to_string).collect(),
                    primary: false,
                    icon: None,
                }
            })
            .collect();
        Self { entries, keymap }
    }

    /// Registers a connector's actions, with their commands and suggested
    /// keys. What clashes with something already there is left out, and
    /// each clash is returned as a line to show: an action whose name is
    /// taken is skipped whole; a taken command or keys only lose that way
    /// in.
    pub fn plug(&mut self, specs: Vec<ActionSpec>) -> Vec<String> {
        let mut problems = Vec::new();
        for spec in specs {
            if self.entry(&spec.id).is_some() {
                problems.push(format!("{} is already registered", spec.id));
                continue;
            }
            let mut commands = Vec::new();
            if let Some(command) = spec.command {
                match self.command(&command) {
                    Ok((taken, args)) if args.is_empty() => {
                        problems.push(format!("/{command} already runs {}", taken.id));
                    }
                    _ => commands.push(command),
                }
            }
            if let Some(keys) = &spec.keys
                && let Err(err) = self.keymap.bind(keys, spec.id.clone(), &spec.summary)
            {
                problems.push(format!("{}: {err}", spec.id));
            }
            self.entries.push(Entry {
                id: spec.id,
                summary: spec.summary,
                run: Run::Connector(spec.scope, spec.form),
                commands,
                primary: spec.primary,
                icon: spec.icon,
            });
        }
        problems
    }

    /// Registers going to each of `pages` (as `github.workflows.open`),
    /// with the keys the connector suggests; clashes are reported and left
    /// out, as for actions.
    pub fn plug_pages(&mut self, pages: &[PageSpec]) -> Vec<String> {
        let mut problems = Vec::new();
        for page in pages {
            let id = ActionId::new(format!("{}.open", page.id));
            let summary = format!("go to {}", page.label);
            if let Some(keys) = &page.keys
                && let Err(err) = self.keymap.bind(keys, id.clone(), &summary)
            {
                problems.push(format!("{id}: {err}"));
            }
            self.entries.push(Entry {
                id,
                summary,
                run: Run::Tab(page.id.clone()),
                commands: Vec::new(),
                primary: false,
                icon: None,
            });
        }
        problems
    }

    /// Every action, the core's first, then in the order they were
    /// plugged.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The action named `id`.
    pub fn entry(&self, id: &ActionId) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == *id)
    }

    /// The keys.
    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    /// The action a command line runs, without its `/`, and the rest of
    /// the line as its arguments. Commands may be several words
    /// (`gh rerun`); the longest that matches wins.
    pub fn command(&self, line: &str) -> Result<(&Entry, String), CommandError> {
        let words: Vec<&str> = line.split_whitespace().collect();
        self.entries
            .iter()
            .flat_map(|e| e.commands.iter().map(move |c| (e, c)))
            .filter_map(|(entry, command)| {
                let name: Vec<&str> = command.split_whitespace().collect();
                words.starts_with(&name).then_some((entry, name.len()))
            })
            .max_by_key(|(_, len)| *len)
            .map(|(entry, len)| (entry, words[len..].join(" ")))
            .ok_or_else(|| CommandError::Unknown(words.first().copied().unwrap_or("").into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, command: &str, keys: &str) -> ActionSpec {
        ActionSpec {
            id: ActionId::new(id),
            summary: id.into(),
            scope: Scope::Anywhere,
            command: Some(command.into()),
            keys: Some(keys.into()),
            form: None,
            primary: false,
            icon: None,
        }
    }

    #[test]
    fn clashes_are_reported_and_left_out() {
        let mut registry = Registry::core();
        let problems = registry.plug(vec![
            spec("a.one", "a one", "g a o"),
            spec("a.one", "a again", "g a a"),
            spec("b.two", "q", "g g"),
        ]);
        assert_eq!(
            problems,
            [
                "a.one is already registered",
                "/q already runs core.quit",
                "b.two: g g already runs core.top",
            ]
        );
        let b = registry
            .entry(&ActionId::new("b.two"))
            .expect("still there");
        assert!(b.commands.is_empty(), "without its taken command");
        assert_eq!(registry.keymap().keys_for(&b.id), None, "and its keys");
    }

    #[test]
    fn unknown_commands_name_their_first_word() {
        assert_eq!(
            Registry::core().command("frob nicate").unwrap_err(),
            CommandError::Unknown("frob".into())
        );
    }
}
