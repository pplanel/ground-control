//! Settings: what Ground Control does, as you choose it, for every
//! project and for each one.
//!
//! Ground Control ships opinionated defaults, and every one of them can
//! be changed. A value comes from the first of these that has it
//! ([`Settings::get`]):
//!
//! 1. a flag given when Ground Control started, such as `--matrix-may`:
//!    it wins for that run only ([`Source::Flag`]);
//! 2. the project's own settings ([`Source::Project`]);
//! 3. the global settings, for every project ([`Source::Global`]);
//! 4. Ground Control's default ([`Source::Default`]).
//!
//! Each value says where it came from, so the Settings tab can show it,
//! and an edit ([`Edit`]) sets a value globally or for one project, or
//! resets it there so it is inherited again. Some settings only make
//! sense in one place ([`Reach`]): a working copy belongs to a project,
//! where projects are looked for to every project.
//!
//! What a channel such as Matrix may do on your behalf (`matrix.may`) is
//! a setting like the others ([`Settings::policy`]). It is edited at the
//! keyboard only: no [`Command`](crate::command::Command) changes
//! settings, so nothing said on a channel can widen what it may do.
//!
//! This module is the model alone, with no I/O: the files that keep it
//! are read and written elsewhere.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::channel::{ActionClass, Channel, Policy};
use crate::cost::{Family, Price, Prices};
use crate::form::{FieldKind, FormSpec};
use crate::id::{ActionId, ProjectId};

/// The permission modes `/claude new` offers, the first by default.
/// `bypassPermissions` is never one: anything that can write in a room
/// could then turn approvals off.
pub const CLAUDE_MODES: &[&str] = &["manual", "acceptEdits", "plan", "dontAsk", "auto"];

/// The models `/claude new` offers; `default` leaves it to Claude Code's
/// config.
pub const CLAUDE_MODELS: &[&str] = &["default", "opus", "sonnet", "fable", "haiku"];

/// The effort levels `/claude new` offers; `default` leaves it to Claude
/// Code's config.
pub const CLAUDE_EFFORTS: &[&str] = &["default", "low", "medium", "high", "xhigh", "max"];

/// What a channel may be allowed to do, as `matrix.may` lists it.
pub const MATRIX_MAY: &[&str] = &["post", "decide"];

/// A switch's two options, off first.
pub const ON_OFF: &[&str] = &["off", "on"];

/// One setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// Where projects' working copies are, each the directory of the
    /// project's name.
    Sources,
    /// The other machines, each with its own agent, as `host:agent`.
    Hosts,
    /// Where the project's working copy is.
    WorkingCopy,
    /// What the project is, for its overview.
    Description,
    /// The project's logo, a path to an image.
    Logo,
    /// The project's accent colour.
    Accent,
    /// The project's Matrix room, by alias.
    MatrixRoom,
    /// What Matrix may do on your behalf.
    MatrixMay,
    /// The permission mode `/claude new` starts on.
    ClaudeMode,
    /// The model `/claude new` starts on.
    ClaudeModel,
    /// The effort `/claude new` starts on.
    ClaudeEffort,
    /// Tool rules held Claude sessions are always allowed, such as
    /// `Bash(cargo test:*)`.
    ClaudeAlways,
    /// The overview's cards, by title, in order.
    OverviewCards,
    /// Whether the Agents tab reopens on the page last shown, rather
    /// than on Runtime.
    AgentsRememberPage,
    /// What Fable's tokens cost at API prices, per million.
    PriceFable,
    /// What Opus's tokens cost at API prices, per million.
    PriceOpus,
    /// What Sonnet's tokens cost at API prices, per million.
    PriceSonnet,
    /// What Haiku's tokens cost at API prices, per million.
    PriceHaiku,
}

/// What kind of value a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A line of text.
    Text,
    /// A path; `~` stands for your home.
    Path,
    /// One of a few options.
    Choice(&'static [&'static str]),
    /// Any of a few options, in their order.
    Set(&'static [&'static str]),
    /// A list of free text items.
    List,
}

/// Where a setting may be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// For each project only.
    Project,
    /// For every project only.
    Global,
    /// For every project, and differently for each.
    Both,
}

/// When a change to a setting is seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applies {
    /// At once.
    Now,
    /// When Ground Control starts again.
    OnRestart,
    /// Nothing reads it yet: kept for what will.
    NotYet,
}

impl Key {
    /// Every setting, in the order the Settings tab lists them.
    pub const ALL: [Key; 18] = [
        Key::WorkingCopy,
        Key::Description,
        Key::Logo,
        Key::Accent,
        Key::MatrixRoom,
        Key::MatrixMay,
        Key::ClaudeMode,
        Key::ClaudeModel,
        Key::ClaudeEffort,
        Key::ClaudeAlways,
        Key::OverviewCards,
        Key::AgentsRememberPage,
        Key::PriceOpus,
        Key::PriceSonnet,
        Key::PriceHaiku,
        Key::PriceFable,
        Key::Sources,
        Key::Hosts,
    ];

    /// Its name in the files, dotted by table: `matrix.may` is `may`
    /// under `[matrix]`.
    ///
    /// ```
    /// use gc_domain::settings::Key;
    ///
    /// assert_eq!(Key::MatrixMay.name(), "matrix.may");
    /// assert_eq!(Key::named("claude.mode"), Some(Key::ClaudeMode));
    /// assert_eq!(Key::named("nope"), None);
    /// ```
    pub fn name(self) -> &'static str {
        match self {
            Self::Sources => "sources",
            Self::Hosts => "hosts",
            Self::WorkingCopy => "working_copy",
            Self::Description => "description",
            Self::Logo => "logo",
            Self::Accent => "colours.accent",
            Self::MatrixRoom => "matrix.room",
            Self::MatrixMay => "matrix.may",
            Self::ClaudeMode => "claude.mode",
            Self::ClaudeModel => "claude.model",
            Self::ClaudeEffort => "claude.effort",
            Self::ClaudeAlways => "claude.always",
            Self::OverviewCards => "overview.cards",
            Self::AgentsRememberPage => "agents.remember_page",
            Self::PriceFable => "prices.fable",
            Self::PriceOpus => "prices.opus",
            Self::PriceSonnet => "prices.sonnet",
            Self::PriceHaiku => "prices.haiku",
        }
    }

    /// The setting called `name` in the files.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.name() == name)
    }

    /// How the Settings tab labels it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Sources => "Sources",
            Self::Hosts => "Hosts",
            Self::WorkingCopy => "Working copy",
            Self::Description => "Description",
            Self::Logo => "Logo",
            Self::Accent => "Accent colour",
            Self::MatrixRoom => "Matrix room",
            Self::MatrixMay => "Matrix may",
            Self::ClaudeMode => "Claude mode",
            Self::ClaudeModel => "Claude model",
            Self::ClaudeEffort => "Claude effort",
            Self::ClaudeAlways => "Claude always allows",
            Self::OverviewCards => "Overview cards",
            Self::AgentsRememberPage => "Agents remembers page",
            Self::PriceFable => "Fable price",
            Self::PriceOpus => "Opus price",
            Self::PriceSonnet => "Sonnet price",
            Self::PriceHaiku => "Haiku price",
        }
    }

    /// What it does, in a line.
    pub fn help(self) -> &'static str {
        match self {
            Self::Sources => "where projects are: each the directory of its name",
            Self::Hosts => "the other machines and their agents, comma-separated: caladan:duncan",
            Self::WorkingCopy => "where the project's working copy is",
            Self::Description => "what the project is, atop its overview",
            Self::Logo => "a path to the project's logo",
            Self::Accent => "the project's colour, such as #8b5cf6",
            Self::MatrixRoom => "the project's Matrix room, such as #gc-airshell or #room:server",
            Self::MatrixMay => "what your lines and reactions on Matrix may do",
            Self::ClaudeMode => "the mode /claude new starts on",
            Self::ClaudeModel => "the model /claude new starts on",
            Self::ClaudeEffort => "the effort /claude new starts on",
            Self::ClaudeAlways => "tool rules held sessions may always use, comma-separated",
            Self::OverviewCards => "the overview's cards by title, comma-separated, in order",
            Self::AgentsRememberPage => {
                "on: the Agents tab reopens on the page last shown; off: on Runtime"
            }
            Self::PriceFable | Self::PriceOpus | Self::PriceSonnet | Self::PriceHaiku => {
                "$ per million tokens: input / output / cache write 5m / 1h / cache read"
            }
        }
    }

    /// What kind of value it takes.
    pub fn kind(self) -> Kind {
        match self {
            Self::Sources | Self::WorkingCopy | Self::Logo => Kind::Path,
            Self::Description | Self::Accent | Self::MatrixRoom => Kind::Text,
            Self::PriceFable | Self::PriceOpus | Self::PriceSonnet | Self::PriceHaiku => Kind::Text,
            Self::MatrixMay => Kind::Set(MATRIX_MAY),
            Self::ClaudeMode => Kind::Choice(CLAUDE_MODES),
            Self::ClaudeModel => Kind::Choice(CLAUDE_MODELS),
            Self::ClaudeEffort => Kind::Choice(CLAUDE_EFFORTS),
            Self::AgentsRememberPage => Kind::Choice(ON_OFF),
            Self::ClaudeAlways | Self::OverviewCards | Self::Hosts => Kind::List,
        }
    }

    /// Where it may be set.
    pub fn reach(self) -> Reach {
        match self {
            Self::Sources
            | Self::Hosts
            | Self::PriceFable
            | Self::PriceOpus
            | Self::PriceSonnet
            | Self::PriceHaiku => Reach::Global,
            Self::WorkingCopy | Self::Description | Self::Logo | Self::MatrixRoom => Reach::Project,
            _ => Reach::Both,
        }
    }

    /// Whether it may be set at `scope`.
    ///
    /// ```
    /// use gc_domain::id::ProjectId;
    /// use gc_domain::settings::{Key, Scope};
    ///
    /// let here = Scope::Project(ProjectId::new("airshell"));
    /// assert!(Key::WorkingCopy.settable(&here));
    /// assert!(!Key::WorkingCopy.settable(&Scope::Global));
    /// assert!(Key::MatrixMay.settable(&here) && Key::MatrixMay.settable(&Scope::Global));
    /// ```
    pub fn settable(self, scope: &Scope) -> bool {
        matches!(
            (self.reach(), scope),
            (Reach::Both, _) | (Reach::Global, Scope::Global) | (Reach::Project, Scope::Project(_))
        )
    }

    /// When a change to it is seen.
    pub fn applies(self) -> Applies {
        match self {
            Self::Sources | Self::WorkingCopy | Self::MatrixRoom | Self::Hosts => {
                Applies::OnRestart
            }
            Self::Description
            | Self::MatrixMay
            | Self::ClaudeMode
            | Self::ClaudeModel
            | Self::ClaudeEffort
            | Self::OverviewCards
            | Self::AgentsRememberPage
            | Self::PriceFable
            | Self::PriceOpus
            | Self::PriceSonnet
            | Self::PriceHaiku => Applies::Now,
            Self::Logo | Self::Accent | Self::ClaudeAlways => Applies::NotYet,
        }
    }

    /// Ground Control's own default, when it doesn't depend on where it
    /// runs or on the project.
    pub fn builtin(self) -> Option<Value> {
        match self {
            Self::MatrixMay => Some(Value::List(vec!["post".into()])),
            Self::ClaudeMode => Some(Value::Text(CLAUDE_MODES[0].into())),
            Self::ClaudeModel => Some(Value::Text("default".into())),
            Self::ClaudeEffort => Some(Value::Text("default".into())),
            Self::ClaudeAlways => Some(Value::List(Vec::new())),
            Self::AgentsRememberPage => Some(Value::Text(ON_OFF[0].into())),
            Self::PriceFable | Self::PriceOpus | Self::PriceSonnet | Self::PriceHaiku => {
                let family = self.family()?;
                let price = Prices::PUBLISHED.of(family)?;
                Some(Value::Text(price.to_string()))
            }
            _ => None,
        }
    }

    /// The model family whose price it is, for a price.
    pub fn family(self) -> Option<Family> {
        match self {
            Self::PriceFable => Some(Family::Fable),
            Self::PriceOpus => Some(Family::Opus),
            Self::PriceSonnet => Some(Family::Sonnet),
            Self::PriceHaiku => Some(Family::Haiku),
            _ => None,
        }
    }

    /// What it means to have no value, as the Settings tab says it.
    pub fn unset(self) -> &'static str {
        match self {
            Self::Sources => "~/src",
            Self::Hosts => "this machine only",
            Self::WorkingCopy => "its directory under the sources",
            Self::Description => "its README's first paragraph",
            Self::Logo => "none",
            Self::Accent => "the theme's",
            Self::OverviewCards => "all, in Ground Control's order",
            _ => "none",
        }
    }

    /// The field of a connector's form it fills in, as the field's
    /// default: `/claude new`'s `mode`, `model` and `effort`.
    pub fn form_field(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::ClaudeMode => Some(("claude.new", "mode")),
            Self::ClaudeModel => Some(("claude.new", "model")),
            Self::ClaudeEffort => Some(("claude.new", "effort")),
            _ => None,
        }
    }

    /// `value` as this setting keeps it, or why it can't be: a choice
    /// among its options, a set of its options in their order, a text
    /// not empty. Texts are trimmed; list items too, empty ones left out.
    ///
    /// ```
    /// use gc_domain::settings::{Key, Value};
    ///
    /// let may = Key::MatrixMay.check(Value::List(vec!["decide".into(), "post".into()]));
    /// assert_eq!(may, Ok(Value::List(vec!["post".into(), "decide".into()])));
    /// assert!(Key::ClaudeMode.check(Value::Text("bypassPermissions".into())).is_err());
    /// ```
    pub fn check(self, value: Value) -> Result<Value, String> {
        let name = self.name();
        match (self.kind(), value) {
            (Kind::Text, Value::Text(text)) if self.family().is_some() => Price::parse(&text)
                .map(|price| Value::Text(price.to_string()))
                .map_err(|why| format!("{name}: {why}")),
            (Kind::Text | Kind::Path, Value::Text(text)) => {
                let text = text.trim();
                if text.is_empty() {
                    Err(format!("{name} can't be empty: reset it instead"))
                } else {
                    Ok(Value::Text(text.into()))
                }
            }
            (Kind::Choice(options), Value::Text(text)) => {
                let text = text.trim();
                if options.contains(&text) {
                    Ok(Value::Text(text.into()))
                } else {
                    Err(format!("{name} is one of {}", options.join(", ")))
                }
            }
            (Kind::Set(options), Value::List(items)) => {
                let items: Vec<String> = items.iter().map(|i| i.trim().to_string()).collect();
                if let Some(unknown) = items
                    .iter()
                    .find(|i| !i.is_empty() && !options.contains(&i.as_str()))
                {
                    return Err(format!(
                        "{name} takes {}, not {unknown:?}",
                        options.join(", ")
                    ));
                }
                Ok(Value::List(
                    options
                        .iter()
                        .filter(|o| items.iter().any(|i| i == *o))
                        .map(ToString::to_string)
                        .collect(),
                ))
            }
            (Kind::List, Value::List(items)) => {
                let items: Vec<String> = items
                    .iter()
                    .map(|i| i.trim().to_string())
                    .filter(|i| !i.is_empty())
                    .collect();
                if self == Self::Hosts
                    && let Some(bad) = items.iter().find(|i| host_agent(i).is_none())
                {
                    return Err(format!("{name} are host:agent, not {bad:?}"));
                }
                if self == Self::OverviewCards && items.is_empty() {
                    return Err(format!("{name} needs a card: reset it to show them all"));
                }
                Ok(Value::List(items))
            }
            (Kind::Set(_) | Kind::List, Value::Text(_)) => Err(format!("{name} is a list")),
            (_, Value::List(_)) => Err(format!("{name} isn't a list")),
        }
    }

    /// `text`, as typed in a form, as this setting's value: a list is
    /// comma-separated.
    ///
    /// ```
    /// use gc_domain::settings::{Key, Value};
    ///
    /// assert_eq!(
    ///     Key::ClaudeAlways.parse("Bash(cargo test:*), Read"),
    ///     Ok(Value::List(vec!["Bash(cargo test:*)".into(), "Read".into()])),
    /// );
    /// assert!(Key::WorkingCopy.parse("  ").is_err());
    /// ```
    pub fn parse(self, text: &str) -> Result<Value, String> {
        let value = match self.kind() {
            Kind::Set(_) | Kind::List => Value::List(text.split(',').map(String::from).collect()),
            _ => Value::Text(text.into()),
        };
        self.check(value)
    }
}

/// A setting's value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    /// One text: a line, a path or a choice.
    Text(String),
    /// Several texts, in order.
    List(Vec<String>),
}

impl std::fmt::Display for Value {
    /// A text as it is; a list comma-separated, `none` when empty.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::List(items) if items.is_empty() => f.write_str("none"),
            Self::List(items) => f.write_str(&items.join(", ")),
        }
    }
}

/// Where a resolved value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, derive_more::Display)]
pub enum Source {
    /// Ground Control's default.
    #[display("default")]
    Default,
    /// The global settings.
    #[display("global")]
    Global,
    /// The project's own settings.
    #[display("this project")]
    Project,
    /// A flag given for this run.
    #[display("flag")]
    Flag,
}

/// Where a setting is set: for every project, or for one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// Every project.
    Global,
    /// This project.
    Project(ProjectId),
}

/// A change to the settings, made at the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Set `key` to `value` at `scope`.
    Set {
        /// Where.
        scope: Scope,
        /// Which setting.
        key: Key,
        /// Its new value.
        value: Value,
    },
    /// Take `key` out of `scope`, so it is inherited there again.
    Reset {
        /// Where.
        scope: Scope,
        /// Which setting.
        key: Key,
    },
}

impl Edit {
    /// Where it changes.
    pub fn scope(&self) -> &Scope {
        match self {
            Self::Set { scope, .. } | Self::Reset { scope, .. } => scope,
        }
    }

    /// Which setting it changes.
    pub fn key(&self) -> Key {
        match self {
            Self::Set { key, .. } | Self::Reset { key, .. } => *key,
        }
    }
}

/// A value and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The value; `None` when nothing sets one (see [`Key::unset`]).
    pub value: Option<Value>,
    /// Where it came from.
    pub source: Source,
}

/// Values set in one place, such as one file, by setting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Layer {
    values: BTreeMap<Key, Value>,
}

impl Layer {
    /// `key`'s value here, if set.
    pub fn get(&self, key: Key) -> Option<&Value> {
        self.values.get(&key)
    }

    /// Sets `key` to `value`, as [`Key::check`] keeps it, or says why
    /// it can't.
    ///
    /// ```
    /// use gc_domain::settings::{Key, Layer, Value};
    ///
    /// let mut layer = Layer::default();
    /// assert!(layer.set(Key::ClaudeModel, Value::Text("opus".into())).is_ok());
    /// assert!(layer.set(Key::ClaudeModel, Value::Text("gpt".into())).is_err());
    /// assert_eq!(layer.get(Key::ClaudeModel), Some(&Value::Text("opus".into())));
    /// ```
    pub fn set(&mut self, key: Key, value: Value) -> Result<(), String> {
        let value = key.check(value)?;
        self.values.insert(key, value);
        Ok(())
    }

    /// Takes `key` out; whether it was set.
    pub fn remove(&mut self, key: Key) -> bool {
        self.values.remove(&key).is_some()
    }

    /// The values set here, by setting.
    pub fn iter(&self) -> impl Iterator<Item = (Key, &Value)> {
        self.values.iter().map(|(key, value)| (*key, value))
    }

    /// Whether nothing is set here.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Every setting, resolved from the flags, the projects' settings, the
/// global ones and the defaults (see the [module docs](self)).
///
/// ```
/// use gc_domain::id::ProjectId;
/// use gc_domain::settings::{Edit, Key, Scope, Settings, Source, Value};
///
/// let airshell = ProjectId::new("airshell");
/// let mut settings = Settings::default();
/// let mode = |s: &Settings| s.get(Some(&airshell), Key::ClaudeMode);
/// assert_eq!(mode(&settings).source, Source::Default);
///
/// let plan = Value::Text("plan".into());
/// settings.apply(Edit::Set { scope: Scope::Global, key: Key::ClaudeMode, value: plan.clone() }).unwrap();
/// assert_eq!((mode(&settings).value, mode(&settings).source), (Some(plan), Source::Global));
///
/// let auto = Value::Text("auto".into());
/// let here = Scope::Project(airshell.clone());
/// settings.apply(Edit::Set { scope: here.clone(), key: Key::ClaudeMode, value: auto.clone() }).unwrap();
/// assert_eq!((mode(&settings).value, mode(&settings).source), (Some(auto), Source::Project));
///
/// settings.apply(Edit::Reset { scope: here, key: Key::ClaudeMode }).unwrap();
/// assert_eq!(mode(&settings).source, Source::Global);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings {
    /// Defaults that depend on where Ground Control runs, such as where
    /// projects are; they take the place of [`Key::builtin`].
    defaults: Layer,
    global: Layer,
    projects: BTreeMap<ProjectId, Layer>,
    flags: Layer,
}

impl Settings {
    /// Settings from the `global` ones and each project's.
    pub fn new(global: Layer, projects: BTreeMap<ProjectId, Layer>) -> Self {
        Self {
            global,
            projects,
            ..Self::default()
        }
    }

    /// The same, with `key`'s default `value` instead of Ground
    /// Control's own, for a default that depends on where it runs.
    /// A value that doesn't check is left out.
    #[must_use]
    pub fn with_default(mut self, key: Key, value: Value) -> Self {
        let _ = self.defaults.set(key, value);
        self
    }

    /// The same, with `key` set to `value` by a flag for this run: it
    /// wins over every file, for every project. A value that doesn't
    /// check is left out.
    #[must_use]
    pub fn with_flag(mut self, key: Key, value: Value) -> Self {
        let _ = self.flags.set(key, value);
        self
    }

    /// `key`'s value for `project` (or for no project in particular,
    /// `None`), and where it came from. A setting kept per project only
    /// is read from the project's settings; one kept globally only
    /// isn't.
    pub fn get(&self, project: Option<&ProjectId>, key: Key) -> Resolved {
        let found = |layer: &Layer, source| {
            layer.get(key).map(|value| Resolved {
                value: Some(value.clone()),
                source,
            })
        };
        let own = project
            .filter(|_| key.reach() != Reach::Global)
            .and_then(|project| self.projects.get(project));
        let global = (key.reach() != Reach::Project).then_some(&self.global);
        found(&self.flags, Source::Flag)
            .or_else(|| own.and_then(|layer| found(layer, Source::Project)))
            .or_else(|| global.and_then(|layer| found(layer, Source::Global)))
            .unwrap_or_else(|| Resolved {
                value: self.fallback(project, key),
                source: Source::Default,
            })
    }

    /// `key`'s default for `project`: one given for where Ground Control
    /// runs, else Ground Control's own; a working copy is the project's
    /// directory under the sources, its Matrix room `#gc-<project>`.
    fn fallback(&self, project: Option<&ProjectId>, key: Key) -> Option<Value> {
        if let Some(value) = self.defaults.get(key) {
            return Some(value.clone());
        }
        match (key, project) {
            (Key::WorkingCopy, Some(project)) => {
                let sources = self.text(None, Key::Sources)?;
                let sources = sources.trim_end_matches('/');
                Some(Value::Text(format!("{sources}/{project}")))
            }
            (Key::MatrixRoom, Some(project)) => Some(Value::Text(format!("#gc-{project}"))),
            _ => key.builtin(),
        }
    }

    /// `key`'s value for `project`, as one text: a list comma-separated.
    pub fn text(&self, project: Option<&ProjectId>, key: Key) -> Option<String> {
        self.get(project, key).value.map(|value| value.to_string())
    }

    /// Whether the switch `key` is on for `project`.
    ///
    /// ```
    /// use gc_domain::settings::{Edit, Key, Scope, Settings, Value};
    ///
    /// let mut settings = Settings::default();
    /// assert!(!settings.on(None, Key::AgentsRememberPage), "off by default");
    /// let on = Value::Text("on".into());
    /// settings.apply(Edit::Set { scope: Scope::Global, key: Key::AgentsRememberPage, value: on }).unwrap();
    /// assert!(settings.on(None, Key::AgentsRememberPage));
    /// ```
    pub fn on(&self, project: Option<&ProjectId>, key: Key) -> bool {
        self.text(project, key).as_deref() == Some(ON_OFF[1])
    }

    /// `key`'s value for `project` as a list: a text is one item, no
    /// value none.
    pub fn list(&self, project: Option<&ProjectId>, key: Key) -> Vec<String> {
        match self.get(project, key).value {
            Some(Value::List(items)) => items,
            Some(Value::Text(text)) => vec![text],
            None => Vec::new(),
        }
    }

    /// Where `project`'s working copy is, with `~` standing for `home`.
    ///
    /// ```
    /// use std::path::{Path, PathBuf};
    /// use gc_domain::id::ProjectId;
    /// use gc_domain::settings::{Key, Settings, Value};
    ///
    /// let settings = Settings::default().with_default(Key::Sources, Value::Text("~/src".into()));
    /// let home = Some(Path::new("/Users/p"));
    /// assert_eq!(
    ///     settings.working_copy(&ProjectId::new("airshell"), home),
    ///     Some(PathBuf::from("/Users/p/src/airshell")),
    /// );
    /// ```
    pub fn working_copy(&self, project: &ProjectId, home: Option<&Path>) -> Option<PathBuf> {
        self.text(Some(project), Key::WorkingCopy)
            .map(|path| expand(&path, home))
    }

    /// What each model family's tokens cost, as the prices settings
    /// say; a family whose setting doesn't read as a price keeps the
    /// published one.
    ///
    /// ```
    /// use gc_domain::cost::{DOLLAR, Prices};
    /// use gc_domain::settings::{Edit, Key, Scope, Settings, Value};
    ///
    /// let mut settings = Settings::default();
    /// assert_eq!(settings.prices(), Prices::PUBLISHED);
    /// let opus = Value::Text("5 / 25 / 6.25 / 10 / 0.50".into());
    /// settings.apply(Edit::Set { scope: Scope::Global, key: Key::PriceOpus, value: opus }).unwrap();
    /// assert_eq!(settings.prices().opus.output, 25 * DOLLAR);
    /// assert_eq!(settings.prices().sonnet, Prices::PUBLISHED.sonnet);
    /// ```
    pub fn prices(&self) -> Prices {
        let price = |key: Key, published: Price| {
            self.text(None, key)
                .and_then(|text| Price::parse(&text).ok())
                .unwrap_or(published)
        };
        let published = Prices::PUBLISHED;
        Prices {
            fable: price(Key::PriceFable, published.fable),
            opus: price(Key::PriceOpus, published.opus),
            sonnet: price(Key::PriceSonnet, published.sonnet),
            haiku: price(Key::PriceHaiku, published.haiku),
        }
    }

    /// What each channel may do on your behalf about `project` (or
    /// about none, `None`): what `matrix.may` lists, and nothing else.
    ///
    /// ```
    /// use gc_domain::channel::{ActionClass, Channel};
    /// use gc_domain::id::ProjectId;
    /// use gc_domain::settings::{Edit, Key, Scope, Settings, Value};
    ///
    /// let airshell = ProjectId::new("airshell");
    /// let mut settings = Settings::default();
    /// let decide = |s: &Settings, p| s.policy(p).allows(Channel::Matrix, ActionClass::Decide);
    /// assert!(!decide(&settings, Some(&airshell)));
    ///
    /// let both = Value::List(vec!["post".into(), "decide".into()]);
    /// let here = Scope::Project(airshell.clone());
    /// settings.apply(Edit::Set { scope: here, key: Key::MatrixMay, value: both }).unwrap();
    /// assert!(decide(&settings, Some(&airshell)));
    /// assert!(!decide(&settings, None), "only there");
    /// ```
    pub fn policy(&self, project: Option<&ProjectId>) -> Policy {
        self.list(project, Key::MatrixMay)
            .iter()
            .filter_map(|may| match may.as_str() {
                "post" => Some(ActionClass::Post),
                "decide" => Some(ActionClass::Decide),
                _ => None,
            })
            .fold(Policy::none(), |policy, class| {
                policy.allow(Channel::Matrix, class)
            })
    }

    /// `form`, the form of `action`, with the defaults the settings give
    /// its fields for `project`, such as `/claude new`'s mode. A value
    /// that isn't one of a choice's options leaves the field as it was.
    ///
    /// ```
    /// use gc_domain::form::{Field, FieldKind, FormSpec};
    /// use gc_domain::id::{ActionId, ProjectId};
    /// use gc_domain::settings::{Edit, Key, Scope, Settings, Value};
    ///
    /// let mut settings = Settings::default();
    /// let opus = Value::Text("opus".into());
    /// settings.apply(Edit::Set { scope: Scope::Global, key: Key::ClaudeModel, value: opus }).unwrap();
    /// let form = FormSpec { fields: vec![Field::choice("model", "Model", &["default", "opus"])] };
    /// let filled = settings.prefill(None, &ActionId::new("claude.new"), form);
    /// assert!(matches!(filled.fields[0].kind, FieldKind::Choice { default: 1, .. }));
    /// ```
    pub fn prefill(
        &self,
        project: Option<&ProjectId>,
        action: &ActionId,
        mut form: FormSpec,
    ) -> FormSpec {
        for key in Key::ALL {
            let Some((of, name)) = key.form_field() else {
                continue;
            };
            if action.to_string() != of {
                continue;
            }
            let Some(value) = self.text(project, key) else {
                continue;
            };
            for field in form.fields.iter_mut().filter(|f| f.name == name) {
                match &mut field.kind {
                    FieldKind::Choice { options, default } => {
                        if let Some(at) = options.iter().position(|o| *o == value) {
                            *default = at;
                        }
                    }
                    FieldKind::Text { default, .. } => default.clone_from(&value),
                    FieldKind::Toggle { default } => *default = value == "true",
                }
            }
        }
        form
    }

    /// Makes `edit`, checking its value; where it changed, or why it
    /// can't: a setting kept per project only can't be set for every
    /// project, nor one kept globally for one.
    pub fn apply(&mut self, edit: Edit) -> Result<Scope, String> {
        let key = edit.key();
        let scope = edit.scope().clone();
        if !key.settable(&scope) {
            return Err(match key.reach() {
                Reach::Project => format!("{} is set for each project, not every one", key.name()),
                _ => format!("{} is set for every project, not one", key.name()),
            });
        }
        let layer = match &scope {
            Scope::Global => &mut self.global,
            Scope::Project(project) => self.projects.entry(project.clone()).or_default(),
        };
        match edit {
            Edit::Set { value, .. } => layer.set(key, value)?,
            Edit::Reset { .. } => {
                layer.remove(key);
            }
        }
        Ok(scope)
    }

    /// What is set at `scope`; an empty layer where nothing is.
    pub fn layer(&self, scope: &Scope) -> Layer {
        match scope {
            Scope::Global => self.global.clone(),
            Scope::Project(project) => self.projects.get(project).cloned().unwrap_or_default(),
        }
    }

    /// The projects with settings of their own.
    pub fn projects(&self) -> impl Iterator<Item = &ProjectId> {
        self.projects.keys()
    }
}

/// A `hosts` item, `host:agent`, as its two names, or `None` when it
/// isn't one.
///
/// ```
/// use gc_domain::settings::host_agent;
///
/// assert_eq!(host_agent(" caladan : duncan "), Some(("caladan", "duncan")));
/// assert_eq!(host_agent("caladan"), None);
/// assert_eq!(host_agent("caladan:"), None);
/// ```
pub fn host_agent(item: &str) -> Option<(&str, &str)> {
    let (host, agent) = item.split_once(':')?;
    let (host, agent) = (host.trim(), agent.trim());
    (!host.is_empty() && !agent.is_empty() && !agent.contains(':')).then_some((host, agent))
}

impl Settings {
    /// The other machines and their agents, as the `hosts` setting
    /// lists them; items that aren't `host:agent` are left out.
    ///
    /// ```
    /// use gc_domain::settings::{Edit, Key, Scope, Settings, Value};
    ///
    /// let mut settings = Settings::default();
    /// assert!(settings.hosts().is_empty());
    /// let hosts = Value::List(vec!["caladan:duncan".into(), "imperium:thufir".into()]);
    /// settings.apply(Edit::Set { scope: Scope::Global, key: Key::Hosts, value: hosts }).unwrap();
    /// assert_eq!(settings.hosts()[1], ("imperium".to_string(), "thufir".to_string()));
    /// assert!(settings.apply(Edit::Set {
    ///     scope: Scope::Global,
    ///     key: Key::Hosts,
    ///     value: Value::List(vec!["caladan".into()]),
    /// }).is_err());
    /// ```
    pub fn hosts(&self) -> Vec<(String, String)> {
        self.list(None, Key::Hosts)
            .iter()
            .filter_map(|item| host_agent(item))
            .map(|(host, agent)| (host.to_string(), agent.to_string()))
            .collect()
    }
}

/// `path` with a leading `~` standing for `home`; as it is without a
/// home, or without `~`.
///
/// ```
/// use std::path::{Path, PathBuf};
/// use gc_domain::settings::expand;
///
/// let home = Some(Path::new("/Users/p"));
/// assert_eq!(expand("~/src/x", home), PathBuf::from("/Users/p/src/x"));
/// assert_eq!(expand("~", home), PathBuf::from("/Users/p"));
/// assert_eq!(expand("/opt/x", home), PathBuf::from("/opt/x"));
/// assert_eq!(expand("~/x", None), PathBuf::from("~/x"));
/// ```
pub fn expand(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) if rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }

    fn list(items: &[&str]) -> Value {
        Value::List(items.iter().map(ToString::to_string).collect())
    }

    fn airshell() -> ProjectId {
        ProjectId::new("airshell")
    }

    fn set(settings: &mut Settings, scope: Scope, key: Key, value: Value) {
        settings
            .apply(Edit::Set { scope, key, value })
            .expect("a valid edit");
    }

    #[test]
    fn a_flag_wins_over_the_project_the_global_and_the_default() {
        let here = Scope::Project(airshell());
        let mut settings = Settings::default();
        set(
            &mut settings,
            Scope::Global,
            Key::MatrixMay,
            list(&["decide"]),
        );
        set(&mut settings, here, Key::MatrixMay, list(&[]));
        let settings = settings.with_flag(Key::MatrixMay, list(&["post", "decide"]));
        let got = settings.get(Some(&airshell()), Key::MatrixMay);
        assert_eq!(got.source, Source::Flag);
        assert_eq!(got.value, Some(list(&["post", "decide"])));
    }

    #[test]
    fn each_level_shows_where_it_came_from() {
        let mut settings = Settings::default();
        let get = |s: &Settings| s.get(Some(&airshell()), Key::ClaudeEffort);
        assert_eq!(
            get(&settings),
            Resolved {
                value: Some(text("default")),
                source: Source::Default
            }
        );
        set(
            &mut settings,
            Scope::Global,
            Key::ClaudeEffort,
            text("high"),
        );
        assert_eq!(get(&settings).source, Source::Global);
        set(
            &mut settings,
            Scope::Project(airshell()),
            Key::ClaudeEffort,
            text("low"),
        );
        assert_eq!(get(&settings).value, Some(text("low")));
        assert_eq!(get(&settings).source, Source::Project);
        let other = ProjectId::new("nix-darwin");
        assert_eq!(
            settings.get(Some(&other), Key::ClaudeEffort).value,
            Some(text("high")),
            "another project inherits the global"
        );
    }

    #[test]
    fn an_empty_set_is_a_value_not_a_reset() {
        let mut settings = Settings::default();
        set(&mut settings, Scope::Global, Key::MatrixMay, list(&[]));
        let got = settings.get(None, Key::MatrixMay);
        assert_eq!((got.value, got.source), (Some(list(&[])), Source::Global));
        assert_eq!(settings.policy(None), Policy::none());
    }

    #[test]
    fn the_default_policy_lets_matrix_post_only() {
        assert_eq!(Settings::default().policy(None), Policy::default());
    }

    #[test]
    fn a_working_copy_defaults_to_the_projects_directory_under_the_sources() {
        let settings = Settings::default().with_default(Key::Sources, text("/src/"));
        let got = settings.get(Some(&airshell()), Key::WorkingCopy);
        assert_eq!(
            (got.value, got.source),
            (Some(text("/src/airshell")), Source::Default)
        );
        let settings = settings.with_flag(Key::Sources, text("/elsewhere"));
        assert_eq!(
            settings.working_copy(&airshell(), None),
            Some(PathBuf::from("/elsewhere/airshell")),
            "a flag for the sources moves the default with it"
        );
        let mut settings = settings;
        set(
            &mut settings,
            Scope::Project(airshell()),
            Key::WorkingCopy,
            text("~/code/air"),
        );
        assert_eq!(
            settings.working_copy(&airshell(), Some(Path::new("/h"))),
            Some(PathBuf::from("/h/code/air"))
        );
    }

    #[test]
    fn no_sources_no_default_working_copy() {
        assert_eq!(Settings::default().working_copy(&airshell(), None), None);
    }

    #[test]
    fn a_projects_only_setting_isnt_set_globally_nor_a_global_one_per_project() {
        let mut settings = Settings::default();
        let working = Edit::Set {
            scope: Scope::Global,
            key: Key::WorkingCopy,
            value: text("/x"),
        };
        assert!(settings.apply(working).is_err());
        let sources = Edit::Set {
            scope: Scope::Project(airshell()),
            key: Key::Sources,
            value: text("/x"),
        };
        assert!(settings.apply(sources).is_err());
        assert_eq!(settings, Settings::default(), "nothing changed");
    }

    #[test]
    fn a_global_only_setting_ignores_the_project() {
        let mut settings = Settings::default();
        set(&mut settings, Scope::Global, Key::Sources, text("/g"));
        let got = settings.get(Some(&airshell()), Key::Sources);
        assert_eq!((got.value, got.source), (Some(text("/g")), Source::Global));
    }

    #[test]
    fn a_bad_value_changes_nothing() {
        let mut settings = Settings::default();
        let bad = Edit::Set {
            scope: Scope::Global,
            key: Key::MatrixMay,
            value: list(&["post", "everything"]),
        };
        assert!(settings.apply(bad).is_err());
        assert_eq!(settings.get(None, Key::MatrixMay).source, Source::Default);
    }

    #[test]
    fn a_reset_where_nothing_is_set_is_fine() {
        let mut settings = Settings::default();
        let reset = Edit::Reset {
            scope: Scope::Project(airshell()),
            key: Key::Description,
        };
        assert_eq!(settings.apply(reset), Ok(Scope::Project(airshell())));
        assert!(settings.layer(&Scope::Project(airshell())).is_empty());
    }

    #[test]
    fn the_matrix_room_defaults_to_the_projects_alias() {
        let got = Settings::default().get(Some(&airshell()), Key::MatrixRoom);
        assert_eq!(got.value, Some(text("#gc-airshell")));
    }

    #[test]
    fn prefill_leaves_other_actions_and_unknown_options_alone() {
        use crate::form::Field;
        let mut settings = Settings::default();
        set(&mut settings, Scope::Global, Key::ClaudeMode, text("plan"));
        let form = || FormSpec {
            fields: vec![Field::choice("mode", "Mode", &["manual", "auto"])],
        };
        let other = settings.prefill(None, &ActionId::new("github.ci.rerun"), form());
        assert_eq!(other, form(), "another action");
        let filled = settings.prefill(None, &ActionId::new("claude.new"), form());
        assert_eq!(filled, form(), "plan isn't offered there");
    }

    #[test]
    fn every_key_is_named_once_and_found_by_its_name() {
        for key in Key::ALL {
            assert_eq!(Key::named(key.name()), Some(key));
        }
        let mut names: Vec<_> = Key::ALL.iter().map(|k| k.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Key::ALL.len());
    }

    #[test]
    fn every_builtin_default_checks() {
        for key in Key::ALL {
            if let Some(value) = key.builtin() {
                assert_eq!(key.check(value.clone()), Ok(value), "{}", key.name());
            }
        }
    }

    #[test]
    fn lists_are_trimmed_and_cards_need_one() {
        assert_eq!(Key::ClaudeAlways.parse(" a ,, b "), Ok(list(&["a", "b"])));
        assert_eq!(Key::ClaudeAlways.parse(""), Ok(list(&[])));
        assert!(Key::OverviewCards.parse(" , ").is_err());
        assert_eq!(Key::MatrixMay.parse(""), Ok(list(&[])));
    }

    #[test]
    fn kinds_take_their_values_only() {
        assert!(Key::MatrixMay.check(text("post")).is_err());
        assert!(Key::ClaudeMode.check(list(&["plan"])).is_err());
        assert_eq!(Key::ClaudeMode.check(text(" plan ")), Ok(text("plan")));
    }
}
