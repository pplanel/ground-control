//! Claude Code sessions, read from their transcripts.
//!
//! Claude Code keeps each session as a JSON-lines transcript under its
//! config directory, in `projects/<project path, slashes as dashes>/`.
//! This connector follows the newest session of each project and posts,
//! in the project's room, what was said: the prompts typed, and the
//! agent's replies (tool calls, tool results and lines Claude Code adds
//! itself are left out). It reads only the end of a transcript, which can
//! run to a hundred megabytes, and only when it has grown. Parsing
//! follows claude-mesh's `session.rs`.
//!
//! Nothing leaves the machine: the transcripts are read where they are.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::{Read as _, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider};
use gc_domain::message::{About, Chat, Content};
use jiff::Timestamp;
use serde::Deserialize;

use crate::claude::Held;
use crate::connector::{Connector, Emit, NoActions, NoSignals, NoTabs, Outbox};
use crate::hooks;

/// How often transcripts are looked at.
const POLL: Duration = Duration::from_secs(5);
/// How much of a transcript's end is read each time it grows.
const TAIL: u64 = 1024 * 1024;
/// How far back the first read of a session may go to find [`FIRST`]
/// messages: transcripts carry large request blobs between them.
const FIRST_TAIL: u64 = 16 * 1024 * 1024;
/// The most messages posted when a session is first seen.
const FIRST: usize = 12;
/// The longest a posted message gets, in characters.
const LONGEST: usize = 400;

/// Claude Code's sessions, one per project, as a chat in each room.
#[derive(Debug, Clone)]
pub struct ClaudeSessions {
    config: PathBuf,
    projects: Vec<(ProjectId, PathBuf)>,
    me: MemberId,
    agent: Member,
    /// Sessions Ground Control holds: their transcripts are theirs to tell.
    held: Option<Held>,
}

impl ClaudeSessions {
    /// Sessions under the Claude Code `config` directory, for `projects`
    /// (each with its path on disk). Prompts are posted as `me`, replies
    /// as `agent`, an agent on `host`.
    pub fn new(
        config: impl Into<PathBuf>,
        projects: impl IntoIterator<Item = (ProjectId, PathBuf)>,
        me: MemberId,
        agent: (&str, &str, HostId),
    ) -> Self {
        let (id, name, host) = agent;
        Self {
            config: config.into(),
            projects: projects.into_iter().collect(),
            me,
            agent: Member {
                id: MemberId::new(id),
                name: name.into(),
                kind: MemberKind::Agent(Agent {
                    host,
                    role: AgentRole::HostAgent,
                    presence: Presence::Idle,
                    provider: Some(Provider::Claude),
                }),
            },
            held: None,
        }
    }

    /// The same, leaving out the sessions `held` holds: what they say is
    /// told by the held session itself.
    pub fn without(mut self, held: Held) -> Self {
        self.held = Some(held);
        self
    }
}

/// The directory Claude Code keeps `project`'s transcripts in.
///
/// ```
/// use std::path::Path;
/// use gc_backend::claude::transcripts;
///
/// assert_eq!(
///     transcripts(Path::new("/c"), Path::new("/Users/p/src/ground-control")),
///     Path::new("/c/projects/-Users-p-src-ground-control"),
/// );
/// ```
pub fn transcripts(config: &Path, project: &Path) -> PathBuf {
    let slug: String = project
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    config.join("projects").join(slug)
}

/// The session's name in `text`, a transcript's end: the last title
/// Claude Code recorded (`claude --name liet`, `/rename`), if any.
fn title(text: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        (value["type"] == "custom-title")
            .then(|| value["customTitle"].as_str().map(str::to_string))
            .flatten()
            .filter(|t| !t.is_empty())
    })
}

/// The newest transcript in `dir`, if any.
fn newest(dir: &Path, skip: impl Fn(&str) -> bool) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter(|e| {
            !e.path()
                .file_stem()
                .is_some_and(|stem| skip(&stem.to_string_lossy()))
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// What the connector needs from a transcript line.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    uuid: Option<String>,
    timestamp: Option<Timestamp>,
    #[serde(rename = "isMeta")]
    is_meta: Option<bool>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<serde_json::Value>,
}

/// A line worth posting: who said it, what, when, and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The line's id, to post it once.
    pub uuid: String,
    /// Whether the agent said it, rather than the person.
    pub agent: bool,
    /// What was said, cut to a readable length.
    pub text: String,
    /// When.
    pub at: Timestamp,
}

/// The text of a message's content: a string, or its text parts; none
/// for tool results, tool calls only, or text Claude Code adds (`<…>`).
fn text_of(content: &serde_json::Value) -> Option<String> {
    let text = match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => {
            if parts.iter().any(|p| p["type"] == "tool_result") {
                return None;
            }
            let texts: Vec<&str> = parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .collect();
            texts.join("\n")
        }
        _ => return None,
    };
    let text = text.trim();
    if text.is_empty() || text.starts_with('<') {
        return None;
    }
    let cut: String = text.chars().take(LONGEST).collect();
    Some(if cut.len() < text.len() {
        format!("{}…", cut.trim_end())
    } else {
        cut
    })
}

/// The lines worth posting in `lines` of a transcript, in order.
pub fn said(lines: &str) -> Vec<Said> {
    lines
        .lines()
        .filter_map(|line| serde_json::from_str::<Line>(line).ok())
        .filter(|l| l.is_meta != Some(true))
        .filter_map(|l| {
            let agent = match l.kind.as_deref() {
                Some("assistant") => true,
                Some("user") => false,
                _ => return None,
            };
            let text = text_of(l.message.as_ref()?.content.as_ref()?)?;
            Some(Said {
                uuid: l.uuid?,
                agent,
                text,
                at: l.timestamp?,
            })
        })
        .collect()
}

/// The end of the file at `path`: its last `bytes` from the first whole
/// line, and its length.
fn tail(path: &Path, bytes: u64) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let whole = if start > 0 {
        text.split_once('\n')
            .map_or(String::new(), |(_, rest)| rest.to_string())
    } else {
        text
    };
    Ok((whole, len))
}

impl Connector for ClaudeSessions {
    type Action = NoActions;
    type Signal = NoSignals;
    type Tab = NoTabs;

    fn name(&self) -> &str {
        "claude"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    /// Introduces the agent in each project with a session, then posts
    /// what is said as transcripts grow.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let config = self.config.clone();
        let projects = self.projects.clone();
        let me = self.me.clone();
        let agent = self.agent.clone();
        let held = self.held.clone();
        async move {
            let mut posted: HashSet<String> = HashSet::new();
            let mut sizes: Vec<u64> = vec![0; projects.len()];
            // Each session is its own member, as the peers know it: the
            // same id, and its name (`claude --name`) when it has one.
            let mut named: HashMap<MemberId, String> = HashMap::new();
            let mut joined: HashSet<(usize, MemberId)> = HashSet::new();
            // The session each project follows now: a newer one (a new
            // session, `/clear`) takes its place, and the old one leaves.
            let mut following: Vec<Option<MemberId>> = vec![None; projects.len()];
            loop {
                for (i, (project, path)) in projects.iter().enumerate() {
                    let held = |session: &str| held.as_ref().is_some_and(|h| h.holds(session));
                    let Some(file) = newest(&transcripts(&config, path), held) else {
                        continue;
                    };
                    let first = sizes[i] == 0;
                    let Ok((mut text, len)) = tail(&file, TAIL) else {
                        continue;
                    };
                    if len == sizes[i] {
                        continue;
                    }
                    // The first time, go back until there's enough to show.
                    let mut reach = TAIL;
                    while first && said(&text).len() < FIRST && reach < len.min(FIRST_TAIL) {
                        reach *= 4;
                        match tail(&file, reach) {
                            Ok((more, _)) => text = more,
                            Err(_) => break,
                        }
                    }
                    sizes[i] = len;
                    let session = file
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let id = MemberId::new(hooks::member_id("claude", &session));
                    if let Some(old) = following[i].replace(id.clone())
                        && old != id
                    {
                        joined.remove(&(i, old.clone()));
                        if !following.contains(&Some(old.clone())) {
                            // Coming back, it's upserted and joined again.
                            named.remove(&old);
                            out.emit(Emit::Event(DomainEvent::PresenceChanged {
                                member: old,
                                presence: Presence::Gone,
                                at: Timestamp::now(),
                            }))
                            .await;
                        }
                    }
                    let name = title(&text).unwrap_or_else(|| agent.name.clone());
                    if named.get(&id) != Some(&name) {
                        named.insert(id.clone(), name.clone());
                        out.emit(Emit::Event(DomainEvent::MemberUpserted {
                            member: Member {
                                id: id.clone(),
                                name,
                                kind: agent.kind.clone(),
                            },
                            at: Timestamp::now(),
                        }))
                        .await;
                    }
                    if joined.insert((i, id.clone())) {
                        out.emit(Emit::Event(DomainEvent::Joined {
                            project: project.clone(),
                            member: id.clone(),
                        }))
                        .await;
                    }
                    let mut new: Vec<Said> = said(&text)
                        .into_iter()
                        .filter(|s| !posted.contains(&s.uuid))
                        .collect();
                    if first {
                        let skip = new.len().saturating_sub(FIRST);
                        new.drain(..skip);
                    }
                    for line in new {
                        posted.insert(line.uuid.clone());
                        let from = if line.agent { id.clone() } else { me.clone() };
                        out.emit(Emit::PostAt {
                            about: About::Project(project.clone()),
                            content: Content::Chat(Chat {
                                from,
                                mentions: Vec::new(),
                                text: line.text,
                            }),
                            at: line.at,
                        })
                        .await;
                    }
                }
                tokio::time::sleep(POLL).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_and_replies_are_kept_and_the_rest_left_out() {
        let lines = [
            r#"{"type":"user","uuid":"a","timestamp":"2026-10-16T10:00:00Z","message":{"content":"segue com a parte 3"}}"#,
            r#"{"type":"assistant","uuid":"b","timestamp":"2026-10-16T10:00:05Z","message":{"content":[{"type":"text","text":"Vou nessa."},{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"assistant","uuid":"c","timestamp":"2026-10-16T10:00:06Z","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"user","uuid":"d","timestamp":"2026-10-16T10:00:07Z","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#,
            r#"{"type":"user","uuid":"e","timestamp":"2026-10-16T10:00:08Z","isMeta":true,"message":{"content":"caveat"}}"#,
            r#"{"type":"user","uuid":"f","timestamp":"2026-10-16T10:00:09Z","message":{"content":"<command-name>/focus</command-name>"}}"#,
            r#"{"type":"system","uuid":"g","timestamp":"2026-10-16T10:00:10Z"}"#,
            "not json",
        ]
        .join("\n");
        let got: Vec<(String, bool, String)> = said(&lines)
            .into_iter()
            .map(|s| (s.uuid, s.agent, s.text))
            .collect();
        assert_eq!(
            got,
            [
                ("a".to_string(), false, "segue com a parte 3".to_string()),
                ("b".to_string(), true, "Vou nessa.".to_string()),
            ]
        );
    }

    #[test]
    fn long_replies_are_cut() {
        let long = "x".repeat(LONGEST + 50);
        let line = format!(
            r#"{{"type":"assistant","uuid":"a","timestamp":"2026-10-16T10:00:00Z","message":{{"content":"{long}"}}}}"#
        );
        let text = &said(&line)[0].text;
        assert_eq!(text.chars().count(), LONGEST + 1);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn a_held_sessions_transcript_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("gc-newest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("terminal.jsonl"), "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("held.jsonl"), "").unwrap();
        assert_eq!(newest(&dir, |_| false), Some(dir.join("held.jsonl")));
        assert_eq!(
            newest(&dir, |session| session == "held"),
            Some(dir.join("terminal.jsonl")),
            "the newest one is held: the terminal's is followed"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
