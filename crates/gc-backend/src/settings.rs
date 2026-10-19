//! Where settings are kept: TOML files, one for every project and one
//! per project.
//!
//! ```text
//! ~/.config/ground-control/
//!   settings.toml             every project's (global)
//!   projects.d/<name>.toml    one project's own
//! ```
//!
//! The directory follows `$XDG_CONFIG_HOME` when it is set. Projects'
//! files are in `projects.d`, beside the `projects` file that lists the
//! projects, which is a file and so can't also be their directory.
//!
//! A file holds the settings by their names ([`Key::name`]), a dotted
//! name being a key in a table:
//!
//! ```toml
//! working_copy = "~/src/pplanel/ground-control"
//!
//! [matrix]
//! may = ["post", "decide"]
//!
//! [claude]
//! model = "opus"
//! ```
//!
//! Files are edited in place: saving a setting rewrites that key alone,
//! so comments, keys Ground Control doesn't know and values it couldn't
//! read stay as they were. A file is replaced whole, by renaming a new
//! one over it, so a crash never leaves half of one.
//!
//! What the settings mean, and how they resolve, is
//! [`gc_domain::settings`]'s.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use gc_domain::id::ProjectId;
use gc_domain::settings::{Key, Kind, Layer, Scope, Settings, Value};
use toml_edit::{Array, DocumentMut, Item, Table};

/// The global settings' file, in the settings directory.
pub const GLOBAL: &str = "settings.toml";

/// The directory of projects' own settings, in the settings directory.
pub const PROJECTS: &str = "projects.d";

/// Where settings are kept: `$XDG_CONFIG_HOME/ground-control`, or
/// `~/.config/ground-control`.
pub fn default_dir() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("ground-control"))
}

/// The settings' files in one directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    dir: PathBuf,
}

/// The settings as read, and what couldn't be.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Loaded {
    /// The settings, without flags or defaults that depend on where
    /// Ground Control runs.
    pub settings: Settings,
    /// What was left out, a line each, such as a value that isn't one
    /// of its options.
    pub problems: Vec<String>,
}

impl Store {
    /// The files in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The file that keeps the settings at `scope`; `None` for a project
    /// whose name can't be a file name.
    ///
    /// ```
    /// use std::path::Path;
    /// use gc_backend::settings::Store;
    /// use gc_domain::id::ProjectId;
    /// use gc_domain::settings::Scope;
    ///
    /// let store = Store::new("/c");
    /// assert_eq!(store.file(&Scope::Global).as_deref(), Some(Path::new("/c/settings.toml")));
    /// let airshell = Scope::Project(ProjectId::new("airshell"));
    /// assert_eq!(store.file(&airshell).as_deref(), Some(Path::new("/c/projects.d/airshell.toml")));
    /// assert_eq!(store.file(&Scope::Project(ProjectId::new("../x"))), None);
    /// ```
    pub fn file(&self, scope: &Scope) -> Option<PathBuf> {
        match scope {
            Scope::Global => Some(self.dir.join(GLOBAL)),
            Scope::Project(project) => {
                let name = project.to_string();
                let fits =
                    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0']);
                fits.then(|| self.dir.join(PROJECTS).join(format!("{name}.toml")))
            }
        }
    }

    /// Every settings file there is: the global one and each project's.
    /// A file that is missing is no settings; one that can't be read or
    /// parsed is left out, and so is a value that doesn't fit, each
    /// said in [`Loaded::problems`].
    pub fn load(&self) -> Loaded {
        let mut problems = Vec::new();
        let global = self.load_layer(&Scope::Global, &mut problems);
        let mut projects = BTreeMap::new();
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join(PROJECTS))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.strip_suffix(".toml").map(String::from)
            })
            .filter(|name| !name.is_empty() && !name.starts_with('.'))
            .collect();
        names.sort();
        for name in names {
            let project = ProjectId::new(name);
            let layer = self.load_layer(&Scope::Project(project.clone()), &mut problems);
            projects.insert(project, layer);
        }
        Loaded {
            settings: Settings::new(global, projects),
            problems,
        }
    }

    /// The settings at `scope`, from its file; problems go to
    /// `problems`.
    fn load_layer(&self, scope: &Scope, problems: &mut Vec<String>) -> Layer {
        let Some(path) = self.file(scope) else {
            return Layer::default();
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Layer::default(),
            Err(e) => {
                problems.push(format!("{}: {e}", path.display()));
                return Layer::default();
            }
        };
        match read(&text, scope) {
            Ok((layer, found)) => {
                problems.extend(
                    found
                        .into_iter()
                        .map(|p| format!("{}: {p}", path.display())),
                );
                layer
            }
            Err(e) => {
                problems.push(format!("{}: {e}", path.display()));
                Layer::default()
            }
        }
    }

    /// Writes `key`'s `value` at `scope` to its file, or takes the key
    /// out of it with `None`, leaving everything else in the file as it
    /// was; the file and its directory are made if missing. Where it
    /// wrote, or why it couldn't.
    pub fn save(&self, scope: &Scope, key: Key, value: Option<&Value>) -> Result<PathBuf, String> {
        let path = self
            .file(scope)
            .ok_or_else(|| "this project's name can't be a file name".to_string())?;
        let old = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let new = write(&old, key, value).map_err(|e| format!("{}: {e}", path.display()))?;
        replace(&path, &new).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }
}

/// The settings a file's `text` holds for `scope`, and what was left out
/// of them: a value that doesn't fit its setting, or a setting that
/// isn't kept at that scope. Keys Ground Control doesn't know are
/// ignored. Fails when the text isn't TOML.
///
/// ```
/// use gc_backend::settings::read;
/// use gc_domain::settings::{Key, Scope, Value};
///
/// let text = "[claude]\nmodel = \"opus\"\nmode = \"yolo\"\n[mine]\nkept = 1\n";
/// let (layer, problems) = read(text, &Scope::Global).unwrap();
/// assert_eq!(layer.get(Key::ClaudeModel), Some(&Value::Text("opus".into())));
/// assert_eq!(layer.get(Key::ClaudeMode), None);
/// assert_eq!(problems.len(), 1);
/// ```
pub fn read(text: &str, scope: &Scope) -> Result<(Layer, Vec<String>), String> {
    let doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.message().to_string())?;
    let mut layer = Layer::default();
    let mut problems = Vec::new();
    for key in Key::ALL {
        let Some(item) = find(doc.as_item(), key.name()) else {
            continue;
        };
        if !key.settable(scope) {
            let place = match scope {
                Scope::Global => "a project's own settings",
                Scope::Project(_) => "the global settings",
            };
            problems.push(format!("{} belongs in {place}", key.name()));
            continue;
        }
        let value = match value_of(item) {
            Some(value) => value,
            None => {
                problems.push(format!("{} isn't a text or a list of texts", key.name()));
                continue;
            }
        };
        // A list's setting written as one text is a list of one.
        let value = match (key.kind(), value) {
            (Kind::Set(_) | Kind::List, Value::Text(text)) => {
                Value::List(text.split(',').map(String::from).collect())
            }
            (_, value) => value,
        };
        if let Err(why) = layer.set(key, value) {
            problems.push(why);
        }
    }
    Ok((layer, problems))
}

/// `text`, a settings file, with `key` set to `value`, or taken out with
/// `None`; everything else as it was. Fails when the text isn't TOML,
/// or a table on the way to the key isn't one.
///
/// ```
/// use gc_backend::settings::write;
/// use gc_domain::settings::{Key, Value};
///
/// let text = "# mine\n[claude]\nmodel = \"opus\"\n";
/// let may = Value::List(vec!["post".into(), "decide".into()]);
/// let written = write(text, Key::MatrixMay, Some(&may)).unwrap();
/// assert!(written.starts_with("# mine\n"));
/// assert!(written.contains("[matrix]\nmay = [\"post\", \"decide\"]"));
/// let reset = write(&written, Key::ClaudeModel, None).unwrap();
/// assert!(!reset.contains("[claude]"), "an emptied table goes too");
/// ```
pub fn write(text: &str, key: Key, value: Option<&Value>) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.message().to_string())?;
    let parts: Vec<&str> = key.name().split('.').collect();
    let (last, tables) = parts.split_last().expect("a name has a part");
    match value {
        Some(value) => {
            let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
            for part in tables {
                let item = table.entry(part).or_insert(Item::Table(Table::new()));
                table = item
                    .as_table_like_mut()
                    .ok_or_else(|| format!("{part} isn't a table"))?;
            }
            table.insert(last, item_of(value));
        }
        None => remove(doc.as_table_mut(), tables, last),
    }
    Ok(doc.to_string())
}

/// Takes `last` out of the table at `tables` under `table`, and the
/// tables that leaves empty.
fn remove(table: &mut dyn toml_edit::TableLike, tables: &[&str], last: &str) {
    match tables.split_first() {
        None => {
            table.remove(last);
        }
        Some((first, rest)) => {
            let Some(inner) = table.get_mut(first).and_then(Item::as_table_like_mut) else {
                return;
            };
            remove(inner, rest, last);
            if inner.is_empty() {
                table.remove(first);
            }
        }
    }
}

/// The item at the dotted `name` under `item`.
fn find<'a>(item: &'a Item, name: &str) -> Option<&'a Item> {
    name.split('.')
        .try_fold(item, |item, part| item.as_table_like()?.get(part))
}

/// A file's item as a setting's value: a string, or an array of strings;
/// a boolean is a switch's `on` or `off`, as written by hand.
fn value_of(item: &Item) -> Option<Value> {
    if let Some(text) = item.as_str() {
        return Some(Value::Text(text.into()));
    }
    if let Some(on) = item.as_bool() {
        return Some(Value::Text(if on { "on" } else { "off" }.into()));
    }
    let items = item
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(String::from))
        .collect::<Option<Vec<_>>>()?;
    Some(Value::List(items))
}

/// A setting's value as a file's item.
fn item_of(value: &Value) -> Item {
    match value {
        Value::Text(text) => toml_edit::value(text.as_str()),
        Value::List(items) => toml_edit::value(items.iter().map(String::as_str).collect::<Array>()),
    }
}

/// Puts `text` at `path` whole: written beside it, then renamed over it.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let written = std::fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    match written.and_then(|()| std::fs::rename(&temporary, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&temporary);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use gc_domain::settings::Source;
    use pretty_assertions::assert_eq;

    use super::*;

    /// A fresh directory under the system's temporary one, never the
    /// real settings.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gc-settings-{name}-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_nanosecond()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }

    #[test]
    fn nothing_there_is_no_settings() {
        let dir = scratch("empty");
        let loaded = Store::new(&dir).load();
        assert_eq!(loaded, Loaded::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_settings_load_back_at_their_level() {
        let dir = scratch("roundtrip");
        let store = Store::new(&dir);
        let airshell = ProjectId::new("airshell");
        let here = Scope::Project(airshell.clone());
        store
            .save(&Scope::Global, Key::ClaudeModel, Some(&text("sonnet")))
            .unwrap();
        let path = store
            .save(&here, Key::ClaudeModel, Some(&text("opus")))
            .unwrap();
        assert_eq!(path, dir.join("projects.d/airshell.toml"));
        store
            .save(&here, Key::WorkingCopy, Some(&text("~/code/air")))
            .unwrap();

        let loaded = Store::new(&dir).load();
        assert_eq!(loaded.problems, Vec::<String>::new());
        let settings = loaded.settings;
        let model = settings.get(Some(&airshell), Key::ClaudeModel);
        assert_eq!(
            (model.value, model.source),
            (Some(text("opus")), Source::Project)
        );
        let other = settings.get(Some(&ProjectId::new("nix-darwin")), Key::ClaudeModel);
        assert_eq!(
            (other.value, other.source),
            (Some(text("sonnet")), Source::Global)
        );
        assert_eq!(settings.projects().collect::<Vec<_>>(), [&airshell]);

        store.save(&here, Key::ClaudeModel, None).unwrap();
        let settings = Store::new(&dir).load().settings;
        assert_eq!(
            settings.get(Some(&airshell), Key::ClaudeModel).source,
            Source::Global,
            "reset, it inherits again"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_keeps_comments_unknown_keys_and_values_it_couldnt_read() {
        let dir = scratch("keep");
        let store = Store::new(&dir);
        let file = dir.join(GLOBAL);
        let before = "# Pedro's\ntheme = \"dune\"\n\n[claude]\nmode = \"yolo\" # not one\n";
        std::fs::write(&file, before).unwrap();
        store
            .save(&Scope::Global, Key::ClaudeEffort, Some(&text("high")))
            .unwrap();
        let after = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            after,
            "# Pedro's\ntheme = \"dune\"\n\n[claude]\nmode = \"yolo\" # not one\neffort = \"high\"\n"
        );
        let loaded = store.load();
        assert_eq!(loaded.problems.len(), 1, "{:?}", loaded.problems);
        assert!(loaded.problems[0].contains("claude.mode"));
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            leftovers,
            [std::ffi::OsString::from(GLOBAL)],
            "no temporary file left"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_is_said_and_left_out() {
        let dir = scratch("broken");
        std::fs::create_dir_all(dir.join(PROJECTS)).unwrap();
        std::fs::write(dir.join(PROJECTS).join("airshell.toml"), "working_copy = ").unwrap();
        let loaded = Store::new(&dir).load();
        assert_eq!(loaded.problems.len(), 1);
        assert!(loaded.problems[0].contains("airshell.toml"));
        assert_eq!(
            Store::new(&dir)
                .save(
                    &Scope::Project(ProjectId::new("airshell")),
                    Key::Logo,
                    Some(&text("x.png"))
                )
                .map(|_| ()),
            Err(format!(
                "{}: {}",
                dir.join(PROJECTS).join("airshell.toml").display(),
                read("working_copy = ", &Scope::Global).unwrap_err()
            )),
            "nor overwritten"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_setting_in_the_wrong_file_is_said_and_left_out() {
        let (layer, problems) = read("working_copy = \"/x\"\n", &Scope::Global).unwrap();
        assert!(layer.is_empty());
        assert_eq!(
            problems,
            ["working_copy belongs in a project's own settings"]
        );
        let here = Scope::Project(ProjectId::new("airshell"));
        let (layer, problems) = read("sources = \"/x\"\n", &here).unwrap();
        assert!(layer.is_empty());
        assert_eq!(problems, ["sources belongs in the global settings"]);
    }

    #[test]
    fn a_switch_written_as_a_boolean_is_read_as_on_or_off() {
        let (layer, problems) = read("[agents]\nremember_page = true\n", &Scope::Global).unwrap();
        assert!(problems.is_empty());
        assert_eq!(layer.get(Key::AgentsRememberPage), Some(&text("on")));
    }

    #[test]
    fn a_list_written_as_one_text_is_read_as_a_list() {
        let (layer, problems) = read("[matrix]\nmay = \"post, decide\"\n", &Scope::Global).unwrap();
        assert!(problems.is_empty());
        assert_eq!(
            layer.get(Key::MatrixMay),
            Some(&Value::List(vec!["post".into(), "decide".into()]))
        );
    }

    #[test]
    fn dotted_and_inline_tables_are_read_and_written_in_place() {
        let file = "matrix = { room = \"#ops\" }\nclaude.model = \"opus\"\n";
        let here = Scope::Project(ProjectId::new("airshell"));
        let (layer, problems) = read(file, &here).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(layer.get(Key::MatrixRoom), Some(&text("#ops")));
        assert_eq!(layer.get(Key::ClaudeModel), Some(&text("opus")));
        let written = write(file, Key::MatrixRoom, Some(&text("#dev"))).unwrap();
        assert_eq!(
            written,
            "matrix = { room = \"#dev\" }\nclaude.model = \"opus\"\n"
        );
    }
}
