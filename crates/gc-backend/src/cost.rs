//! What each project's agents have spent, as Claude Code's transcripts
//! on this machine tell: [`Costs`] reads them every so often and reports
//! each project's [`Spend`] when it changes.
//!
//! Claude Code writes a transcript per session under its config
//! directory, `projects/<the folder, encoded>/<session>.jsonl`, and its
//! subagents' under `<session>/subagents/`. Each assistant message
//! carries its model, its usage, when, and the folder and branch it
//! worked in. So a [`Ledger`] reads:
//!
//! - every directory whose name is the project's folder encoded
//!   ([`encode`]), or starts so (`…-ground-control--claude-worktrees-hgr-263`
//!   for a session started in a worktree inside it), and every
//!   transcript under it, subagents' too;
//! - assistant messages that worked in the project's folder, or in one
//!   of its worktrees: a session started here may have gone elsewhere;
//! - each message once, by its id and request: the same message is
//!   written again as it streams (its output growing) and copied into a
//!   resumed session's transcript, so the greatest usage told is kept.
//!
//! A message is for a feature when it worked in a worktree: the issue
//! its branch names, else the one its worktree's folder names (a
//! worktree since removed still says it); work in the main working copy
//! is for none.
//!
//! Transcripts grow to hundreds of megabytes, so they are read once and
//! then only what was appended: each file's offset is remembered, up to
//! its last whole line. A file that shrank is read again from the start;
//! as messages are kept by id, nothing counts twice. Reading runs on a
//! blocking thread, never on the async ones.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::future::Future;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::cost::{Bucket, Family, Spend, Usage};
use gc_domain::event::DomainEvent;
use gc_domain::id::ProjectId;
use gc_domain::runtime::issue_key;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;

use crate::connector::{Connector, Emit, NoActions, NoPages, NoSignals, Outbox};
use crate::git;

/// A folder as Claude Code names its transcripts' directory: every
/// character but ASCII letters and digits as `-`.
///
/// ```
/// use gc_backend::cost::encode;
/// use std::path::Path;
///
/// assert_eq!(
///     encode(Path::new("/Users/p/src/ground-control/.claude/worktrees/hgr-263")),
///     "-Users-p-src-ground-control--claude-worktrees-hgr-263"
/// );
/// ```
pub fn encode(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// One assistant message, as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// When it was written; the earliest told.
    at: Timestamp,
    family: Family,
    feature: Option<String>,
    usage: Usage,
}

/// Where a transcript was read up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Mark {
    /// The bytes read, up to the end of the last whole line.
    offset: u64,
}

/// One project's transcripts, read so far, and the messages in them.
#[derive(Debug, Clone)]
pub struct Ledger {
    /// The project's working copy.
    project: PathBuf,
    /// Claude Code's `projects` directory.
    transcripts: PathBuf,
    /// The project's linked worktrees, wherever they are.
    worktrees: Vec<PathBuf>,
    files: HashMap<PathBuf, Mark>,
    /// Messages by id and request.
    messages: HashMap<String, Entry>,
}

impl Ledger {
    /// The transcripts in Claude Code's config directory `config` of the
    /// project whose working copy is at `project`.
    pub fn new(config: &Path, project: &Path) -> Self {
        Self {
            project: project.to_path_buf(),
            transcripts: config.join("projects"),
            worktrees: Vec::new(),
            files: HashMap::new(),
            messages: HashMap::new(),
        }
    }

    /// The same, knowing the project's linked `worktrees`, so work in
    /// one outside the working copy counts, and is for its feature.
    pub fn with_worktrees(mut self, worktrees: Vec<PathBuf>) -> Self {
        self.worktrees = worktrees;
        self
    }

    /// Sets the project's linked worktrees, as they are now.
    pub fn set_worktrees(&mut self, worktrees: Vec<PathBuf>) {
        self.worktrees = worktrees;
    }

    /// How many messages it has counted.
    pub fn messages(&self) -> usize {
        self.messages.len()
    }

    /// Reads what was appended to the project's transcripts since the
    /// last time, and any new ones. Blocking: a first read can take a
    /// while.
    pub fn read(&mut self) {
        for dir in self.dirs() {
            let mut files = Vec::new();
            transcripts_in(&self.transcripts.join(&dir), &mut files);
            for file in files {
                if let Err(why) = self.read_file(&dir, &file) {
                    tracing::debug!(file = %file.display(), %why, "cost: couldn't read a transcript");
                }
            }
        }
    }

    /// The project's transcript directories, with what their names say
    /// past the project's own (`--claude-worktrees-hgr-263`, say).
    fn dirs(&self) -> Vec<String> {
        let own = encode(&self.project);
        let Ok(entries) = std::fs::read_dir(&self.transcripts) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                name.strip_prefix(&own)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            })
            .collect()
    }

    /// Reads what is new in `file`, of directory `dir`.
    fn read_file(&mut self, dir: &str, file: &Path) -> std::io::Result<()> {
        let len = std::fs::metadata(file)?.len();
        let mark = self.files.get(file).copied().unwrap_or_default();
        let from = if len < mark.offset { 0 } else { mark.offset };
        if len == from {
            return Ok(());
        }
        let mut opened = File::open(file)?;
        opened.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::with_capacity(usize::try_from(len - from).unwrap_or(0));
        opened.take(len - from).read_to_end(&mut bytes)?;
        // A line still being written waits for the next read.
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let worktree_dir = dir[encode(&self.project).len()..]
            .split_once("-worktrees-")
            .map(|(_, name)| name.to_string());
        for line in bytes[..whole].split(|b| *b == b'\n') {
            if let Some((key, entry)) = self.message(line, worktree_dir.as_deref()) {
                self.keep(key, entry);
            }
        }
        self.files.insert(
            file.to_path_buf(),
            Mark {
                offset: from + whole as u64,
            },
        );
        Ok(())
    }

    /// Keeps `entry` under `key`: the greatest usage told, the earliest
    /// time.
    fn keep(&mut self, key: String, entry: Entry) {
        match self.messages.get_mut(&key) {
            Some(kept) => {
                kept.usage = kept.usage.max(entry.usage);
                kept.at = kept.at.min(entry.at);
            }
            None => {
                self.messages.insert(key, entry);
            }
        }
    }

    /// The assistant message on `line`, by its key, if it is one with
    /// usage that worked in the project. `worktree_dir` is the worktree
    /// its directory's name says, for a line that doesn't say its folder.
    fn message(&self, line: &[u8], worktree_dir: Option<&str>) -> Option<(String, Entry)> {
        // Most lines are something else, and some are large: skip them
        // before parsing.
        if !contains(line, br#""type":"assistant""#) || !contains(line, br#""usage""#) {
            return None;
        }
        let line: Line = serde_json::from_slice(line).ok()?;
        let message = line.message?;
        let usage = message.usage?;
        if message.model.as_deref() == Some("<synthetic>") {
            return None;
        }
        let worktree = match &line.cwd {
            Some(cwd) => Some(self.worktree(cwd)?),
            None => None,
        };
        let worktree = worktree.unwrap_or(worktree_dir);
        let feature = worktree.map(|name| {
            let branch = line.branch.as_deref().and_then(issue_key);
            branch.or_else(|| issue_key(name))
        });
        let key = format!(
            "{}/{}",
            message.id.as_deref().or(line.uuid.as_deref())?,
            line.request.as_deref().unwrap_or_default()
        );
        Some((
            key,
            Entry {
                at: line.timestamp?.parse().ok()?,
                family: Family::of(message.model.as_deref().unwrap_or_default()),
                feature: feature.flatten(),
                usage: usage.into(),
            },
        ))
    }

    /// The worktree `cwd` is in, by its folder's name: `Some(None)` for
    /// the main working copy, `None` when it is in neither the project
    /// nor any of its worktrees.
    fn worktree<'a>(&self, cwd: &'a Path) -> Option<Option<&'a str>> {
        let linked = self
            .worktrees
            .iter()
            .filter(|w| cwd.starts_with(w))
            .max_by_key(|w| w.components().count());
        if let Some(linked) = linked {
            let depth = linked.components().count();
            let name = cwd.components().nth(depth - 1).and_then(name_of);
            return Some(name);
        }
        let inside = cwd.strip_prefix(&self.project).ok()?;
        // A worktree since removed: `…/worktrees/<name>/…`.
        let parts: Vec<&str> = inside.components().filter_map(name_of).collect();
        let name = parts
            .windows(2)
            .find(|pair| pair[0] == "worktrees")
            .map(|pair| pair[1]);
        Some(name)
    }

    /// What the messages counted so far add up to, by day as `zone`
    /// counts them, as of `now`.
    pub fn spend(&self, zone: &TimeZone, now: Timestamp) -> Spend {
        let mut spend = Spend::new(now.to_zoned(zone.clone()).date());
        for entry in self.messages.values() {
            let bucket = Bucket {
                day: entry.at.to_zoned(zone.clone()).date(),
                family: entry.family,
                feature: entry.feature.clone(),
            };
            spend.add(bucket, entry.usage);
        }
        spend
    }
}

/// A path component's name, if it is a plain one.
fn name_of(component: Component<'_>) -> Option<&str> {
    match component {
        Component::Normal(name) => name.to_str(),
        _ => None,
    }
}

/// Whether `needle` is in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// The transcripts under `dir`, at any depth (subagents' are in
/// `<session>/subagents/`), into `found`. Links aren't followed.
fn transcripts_in(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            transcripts_in(&path, found);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            found.push(path);
        }
    }
}

/// Reports what each project's agents have spent, from the transcripts
/// in a Claude Code config directory, read again every so often.
#[derive(Debug, Clone)]
pub struct Costs {
    config: PathBuf,
    projects: Vec<(ProjectId, PathBuf)>,
    every: Duration,
}

impl Costs {
    /// Reads the transcripts in Claude Code's config directory `config`
    /// of `projects` (each with its working copy) `every` so often.
    pub fn new(config: PathBuf, projects: Vec<(ProjectId, PathBuf)>, every: Duration) -> Self {
        Self {
            config,
            projects,
            every,
        }
    }
}

impl Connector for Costs {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "cost"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let mut ledgers: Vec<(ProjectId, PathBuf, Option<Ledger>)> = self
            .projects
            .iter()
            .map(|(id, path)| {
                (
                    id.clone(),
                    path.clone(),
                    Some(Ledger::new(&self.config, path)),
                )
            })
            .collect();
        let every = self.every;
        async move {
            let mut ticks = tokio::time::interval(every);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut told: BTreeMap<ProjectId, Spend> = BTreeMap::new();
            loop {
                ticks.tick().await;
                for (project, path, slot) in &mut ledgers {
                    let Some(mut ledger) = slot.take() else {
                        continue;
                    };
                    if let Some(worktrees) = git::read_worktrees(path).await {
                        let linked = worktrees.into_iter().filter(|w| !w.main);
                        ledger.set_worktrees(linked.map(|w| w.path).collect());
                    }
                    let first = !told.contains_key(project);
                    let started = std::time::Instant::now();
                    let Ok(read) = tokio::task::spawn_blocking(move || {
                        ledger.read();
                        ledger
                    })
                    .await
                    else {
                        tracing::warn!(%project, "cost: reading transcripts failed");
                        continue;
                    };
                    if first {
                        tracing::info!(
                            %project,
                            messages = read.messages(),
                            took = ?started.elapsed(),
                            "cost: transcripts read"
                        );
                    }
                    let now = Timestamp::now();
                    let spend = read.spend(&TimeZone::system(), now);
                    *slot = Some(read);
                    if told.get(project) != Some(&spend) {
                        told.insert(project.clone(), spend.clone());
                        out.emit(Emit::Event(DomainEvent::SpendChanged {
                            project: project.clone(),
                            spend: Box::new(spend),
                            at: now,
                        }))
                        .await;
                    }
                }
            }
        }
    }
}

/// What a transcript line says, as far as cost goes.
#[derive(Debug, Deserialize)]
struct Line {
    message: Option<Message>,
    #[serde(rename = "requestId")]
    request: Option<String>,
    uuid: Option<String>,
    timestamp: Option<String>,
    cwd: Option<PathBuf>,
    #[serde(rename = "gitBranch")]
    branch: Option<String>,
}

/// An assistant message, as far as cost goes.
#[derive(Debug, Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<RawUsage>,
}

/// Usage as the API reports it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawUsage {
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation: Option<CacheCreation>,
}

/// Cache writes by how long they last.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CacheCreation {
    ephemeral_5m_input_tokens: u64,
    ephemeral_1h_input_tokens: u64,
}

impl From<RawUsage> for Usage {
    /// Cache writes split by how long they last when told; else all for
    /// five minutes, the API's default.
    fn from(raw: RawUsage) -> Self {
        let (write_5m, write_1h) = match raw.cache_creation {
            Some(split)
                if split.ephemeral_5m_input_tokens + split.ephemeral_1h_input_tokens
                    == raw.cache_creation_input_tokens =>
            {
                (
                    split.ephemeral_5m_input_tokens,
                    split.ephemeral_1h_input_tokens,
                )
            }
            _ => (raw.cache_creation_input_tokens, 0),
        };
        Self {
            input: raw.input_tokens,
            output: raw.output_tokens,
            cache_write_5m: write_5m,
            cache_write_1h: write_1h,
            cache_read: raw.cache_read_input_tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use gc_domain::cost::Prices;
    use serde_json::json;

    use super::*;

    /// A config directory of its own, under the system's temporary one.
    fn config(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gc-cost-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects")).unwrap();
        dir
    }

    const PROJECT: &str = "/src/gc";

    /// An assistant line: message `id`, model, output tokens, folder and
    /// branch, at minute `minute` of 2026-10-19 (UTC).
    fn assistant(id: &str, model: &str, output: u64, cwd: Option<&str>, branch: &str) -> String {
        let mut line = json!({
            "type": "assistant",
            "requestId": format!("req_{id}"),
            "uuid": format!("uuid-{id}-{output}"),
            "timestamp": "2026-10-19T12:00:00.000Z",
            "gitBranch": branch,
            "message": {
                "id": format!("msg_{id}"),
                "model": model,
                "usage": {
                    "input_tokens": 2,
                    "output_tokens": output,
                    "cache_creation_input_tokens": 300,
                    "cache_read_input_tokens": 1_000,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 100,
                        "ephemeral_1h_input_tokens": 200
                    }
                }
            }
        });
        if let Some(cwd) = cwd {
            line["cwd"] = json!(cwd);
        }
        format!("{line}\n")
    }

    /// Writes `lines` to `file` under the transcripts of `config`, after
    /// what is there.
    fn append(config: &Path, file: &str, lines: &[String]) {
        let path = config.join("projects").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        for line in lines {
            f.write_all(line.as_bytes()).unwrap();
        }
    }

    fn now() -> Timestamp {
        "2026-10-19T18:00:00Z".parse().unwrap()
    }

    fn spend(ledger: &Ledger) -> Spend {
        ledger.spend(&TimeZone::UTC, now())
    }

    /// Output tokens by feature.
    fn outputs(spend: &Spend) -> BTreeMap<Option<String>, u64> {
        let mut by = BTreeMap::new();
        for (bucket, usage) in &spend.buckets {
            *by.entry(bucket.feature.clone()).or_default() += usage.output;
        }
        by
    }

    #[test]
    fn each_message_counts_once_with_the_most_it_was_told() {
        let config = config("once");
        let main = Some(PROJECT);
        append(
            &config,
            "-src-gc/s1.jsonl",
            &[
                r#"{"type":"user","message":{"role":"user","content":"hi"}}"#.to_string() + "\n",
                assistant("a", "claude-opus-5-5", 3, main, "main"),
                assistant("a", "claude-opus-5-5", 2_864, main, "main"),
                assistant("b", "<synthetic>", 0, main, "main"),
            ],
        );
        // A resumed session copies the history into its own transcript.
        append(
            &config,
            "-src-gc/s2.jsonl",
            &[assistant("a", "claude-opus-5-5", 2_864, main, "main")],
        );
        // A subagent's transcript, beside its session's.
        append(
            &config,
            "-src-gc/s1/subagents/agent-1.jsonl",
            &[assistant("c", "claude-haiku-5-5", 10, main, "main")],
        );
        // Another project whose name starts the same.
        append(
            &config,
            "-src-gcx/s3.jsonl",
            &[assistant(
                "d",
                "claude-opus-5-5",
                99,
                Some("/src/gcx"),
                "main",
            )],
        );
        let mut ledger = Ledger::new(&config, Path::new(PROJECT));
        ledger.read();
        assert_eq!(ledger.messages(), 2);
        let spend = spend(&ledger);
        assert_eq!(outputs(&spend), BTreeMap::from([(None, 2_874)]));
        let opus = spend
            .buckets
            .iter()
            .find(|(b, _)| b.family == Family::Opus)
            .map(|(_, u)| *u)
            .unwrap();
        assert_eq!(
            opus,
            Usage {
                input: 2,
                output: 2_864,
                cache_write_5m: 100,
                cache_write_1h: 200,
                cache_read: 1_000,
            }
        );
        assert!(spend.cost(&Prices::PUBLISHED) > 0);
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn work_in_a_worktree_is_for_the_issue_its_branch_or_folder_names() {
        let config = config("features");
        append(
            &config,
            "-src-gc/s1.jsonl",
            &[
                assistant(
                    "main",
                    "claude-opus-5-5",
                    1,
                    Some("/src/gc/crates"),
                    "hgr-9-x",
                ),
                assistant(
                    "branch",
                    "claude-opus-5-5",
                    10,
                    Some("/src/gc/.claude/worktrees/hgr-263/crates"),
                    "hgr-263-logo",
                ),
                assistant(
                    "gone",
                    "claude-opus-5-5",
                    100,
                    Some("/src/gc/.claude/worktrees/hgr-264"),
                    "HEAD",
                ),
                assistant(
                    "agent",
                    "claude-opus-5-5",
                    1_000,
                    Some("/src/gc/.claude/worktrees/agent-a93"),
                    "worktree-agent-a93",
                ),
                assistant(
                    "linked",
                    "claude-sonnet-5-5",
                    10_000,
                    Some("/elsewhere/gc-275"),
                    "hgr-275-runtime",
                ),
                assistant("away", "claude-opus-5-5", 7, Some("/src/crush"), "main"),
            ],
        );
        // An old transcript of a session started in a worktree, its
        // folder not on its lines.
        append(
            &config,
            "-src-gc--claude-worktrees-hgr-200/s2.jsonl",
            &[assistant("old", "claude-opus-5-5", 100_000, None, "")],
        );
        let mut ledger = Ledger::new(&config, Path::new(PROJECT))
            .with_worktrees(vec![PathBuf::from("/elsewhere/gc-275")]);
        ledger.read();
        let some = |key: &str| Some(key.to_string());
        assert_eq!(
            outputs(&spend(&ledger)),
            BTreeMap::from([
                (None, 1_001),
                (some("HGR-200"), 100_000),
                (some("HGR-263"), 10),
                (some("HGR-264"), 100),
                (some("HGR-275"), 10_000),
            ]),
            "the main copy and an agent's worktree are for no feature; the session away doesn't count"
        );
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn later_reads_take_only_whole_lines_appended_since() {
        let config = config("appended");
        let main = Some(PROJECT);
        let file = "-src-gc/s1.jsonl";
        append(
            &config,
            file,
            &[assistant("a", "claude-opus-5-5", 5, main, "main")],
        );
        let mut ledger = Ledger::new(&config, Path::new(PROJECT));
        ledger.read();
        let total = |l: &Ledger| spend(l).buckets.values().map(|u| u.output).sum::<u64>();
        assert_eq!(total(&ledger), 5);

        let next = assistant("b", "claude-opus-5-5", 20, main, "main");
        let (half, rest) = next.split_at(40);
        append(&config, file, &[half.to_string()]);
        ledger.read();
        assert_eq!(total(&ledger), 5, "a line still being written waits");
        append(&config, file, &[rest.to_string()]);
        ledger.read();
        assert_eq!(total(&ledger), 25);
        ledger.read();
        assert_eq!(total(&ledger), 25, "nothing new, nothing counted twice");

        // Rewritten shorter: read again from the start, still once each.
        let path = config.join("projects").join(file);
        std::fs::write(&path, assistant("a", "claude-opus-5-5", 5, main, "main")).unwrap();
        ledger.read();
        assert_eq!(total(&ledger), 25);
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn days_are_counted_where_they_are_and_today_is_now() {
        let config = config("days");
        let mut line = assistant("a", "claude-opus-5-5", 5, Some(PROJECT), "main");
        line = line.replace("2026-10-19T12:00:00.000Z", "2026-10-19T02:00:00.000Z");
        append(&config, "-src-gc/s1.jsonl", &[line]);
        let mut ledger = Ledger::new(&config, Path::new(PROJECT));
        ledger.read();
        let sao_paulo = TimeZone::get("America/Sao_Paulo").unwrap();
        let spend = ledger.spend(&sao_paulo, now());
        let day = spend.buckets.keys().next().unwrap().day;
        assert_eq!(day.to_string(), "2026-10-18", "23:00 the day before, there");
        assert_eq!(spend.today.to_string(), "2026-10-19");
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn cache_writes_not_split_by_how_long_count_as_five_minutes() {
        let raw = RawUsage {
            cache_creation_input_tokens: 50,
            ..RawUsage::default()
        };
        assert_eq!(Usage::from(raw).cache_write_5m, 50);
    }
}
