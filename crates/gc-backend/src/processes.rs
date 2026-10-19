//! The processes under each agent's own, as `ps` sees them: what a
//! session started (a build, a server, a background command) and how
//! much CPU it takes.
//!
//! Sources that know an agent's process ([`crate::claude::Held`],
//! [`crate::hooks::AgentHooks`]) put it in [`Roots`]; [`Processes`] reads
//! `ps -Ao pid,ppid,pcpu,etime,command` every few seconds, only while
//! there are roots, and reports each agent's tree when it changes, and an
//! empty one once the agent is gone.
//!
//! Memory is asked for too (`rss`), but macOS refuses it to a process
//! without an entitlement (`ps: rss: requires entitlement`); there,
//! [`Process::memory`] is `None`. What `ps` prints is parsed by plain
//! functions, so they are tested without running it.
//!
//! ```
//! use gc_backend::processes::{rows, tree};
//!
//! let text = "  40     1   0.0    01:00 gc-term hold liet\n  41    40  12.5    00:59 claude -p\n  52    41   0.0       03 cargo test\n  60     1   0.0       10 vim\n";
//! let now = "2026-10-19T08:00:00Z".parse().unwrap();
//! let under = tree(&rows(text, false), 41, now);
//! let pids: Vec<u32> = under.iter().map(|p| p.pid).collect();
//! assert_eq!(pids, [41, 52]);
//! assert_eq!(under[0].cpu, 125);
//! assert_eq!(under[1].depth, 1);
//! ```

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::MemberId;
use gc_domain::runtime::Process;
use jiff::{SignedDuration, Timestamp};

use crate::connector::{Connector, Emit, NoActions, NoPages, NoSignals, Outbox};

/// The agents whose processes are watched, each by its own process id.
/// Shared: the sources that know the agents fill it, [`Processes`] reads
/// it.
#[derive(Debug, Clone, Default)]
pub struct Roots(Arc<Mutex<BTreeMap<MemberId, u32>>>);

impl Roots {
    /// Watches the processes under `pid`, agent `member`'s own.
    pub fn watch(&self, member: MemberId, pid: u32) {
        self.0.lock().unwrap().insert(member, pid);
    }

    /// Stops watching agent `member`'s processes: it's gone.
    pub fn forget(&self, member: &MemberId) {
        self.0.lock().unwrap().remove(member);
    }

    /// The agents watched now, with their processes' ids.
    pub fn all(&self) -> BTreeMap<MemberId, u32> {
        self.0.lock().unwrap().clone()
    }
}

/// One line of `ps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its id.
    pub pid: u32,
    /// Its parent's id.
    pub parent: u32,
    /// CPU, in tenths of a percent.
    pub cpu: u32,
    /// Resident memory in KiB, when asked for.
    pub memory: Option<u64>,
    /// How long it has run.
    pub elapsed: Duration,
    /// Its command line.
    pub command: String,
}

/// The processes `ps -Ao pid=,ppid=,pcpu=[,rss=],etime=,command=` printed,
/// with `rss` when `memory`; a line that doesn't read so is left out.
pub fn rows(text: &str, memory: bool) -> Vec<Row> {
    text.lines()
        .filter_map(|line| {
            let mut rest = line.trim_start();
            let mut field = || {
                let (word, after) = rest.split_once(char::is_whitespace)?;
                rest = after.trim_start();
                Some(word)
            };
            let pid = field()?.parse().ok()?;
            let parent = field()?.parse().ok()?;
            let cpu = tenths(field()?)?;
            let kib = if memory {
                Some(field()?.parse().ok()?)
            } else {
                None
            };
            let elapsed = elapsed(field()?)?;
            Some(Row {
                pid,
                parent,
                cpu,
                memory: kib,
                elapsed,
                command: rest.trim_end().to_string(),
            })
        })
        .collect()
}

/// `12.5` as 125 tenths.
fn tenths(percent: &str) -> Option<u32> {
    let (whole, fraction) = percent.split_once('.').unwrap_or((percent, "0"));
    let whole: u32 = whole.parse().ok()?;
    let tenth: u32 = fraction.get(..1).unwrap_or("0").parse().ok()?;
    Some(whole * 10 + tenth)
}

/// `ps`'s elapsed time, `[[dd-]hh:]mm:ss`.
///
/// ```
/// use gc_backend::processes::elapsed;
/// use std::time::Duration;
///
/// assert_eq!(elapsed("03"), Some(Duration::from_secs(3)));
/// assert_eq!(elapsed("01:02"), Some(Duration::from_secs(62)));
/// assert_eq!(elapsed("02-13:27:18"), Some(Duration::from_secs(2 * 86_400 + 13 * 3_600 + 27 * 60 + 18)));
/// assert_eq!(elapsed("soon"), None);
/// ```
pub fn elapsed(text: &str) -> Option<Duration> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, text),
    };
    let mut seconds = 0;
    for part in clock.split(':') {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    Some(Duration::from_secs(days * 86_400 + seconds))
}

/// Process `root` and those under it among `rows`, each after its
/// parent, as of `now`; none when `root` isn't there.
pub fn tree(rows: &[Row], root: u32, now: Timestamp) -> Vec<Process> {
    let mut children: HashMap<u32, Vec<&Row>> = HashMap::new();
    for row in rows {
        children.entry(row.parent).or_default().push(row);
    }
    let mut found = Vec::new();
    let mut stack: Vec<(&Row, u32)> = rows
        .iter()
        .filter(|row| row.pid == root)
        .map(|row| (row, 0))
        .collect();
    while let Some((row, depth)) = stack.pop() {
        let ran = SignedDuration::try_from(row.elapsed).unwrap_or_default();
        found.push(Process {
            pid: row.pid,
            parent: row.parent,
            depth,
            command: row.command.clone(),
            cpu: row.cpu,
            started: now - ran,
            memory: row.memory,
        });
        // A process is its own parent only at the root of everything.
        let under = children.get(&row.pid).into_iter().flatten();
        let mut under: Vec<&Row> = under.filter(|c| c.pid != row.pid).copied().collect();
        under.sort_by_key(|c| std::cmp::Reverse(c.pid));
        stack.extend(under.into_iter().map(|c| (c, depth + 1)));
    }
    found
}

/// Reports the processes under the agents in [`Roots`].
#[derive(Debug, Clone)]
pub struct Processes {
    roots: Roots,
    every: Duration,
}

impl Processes {
    /// Reads the processes under `roots` `every` so often.
    pub fn new(roots: Roots, every: Duration) -> Self {
        Self { roots, every }
    }
}

impl Connector for Processes {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "processes"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let roots = self.roots.clone();
        let every = self.every;
        async move {
            let mut ticks = tokio::time::interval(every);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut reader = Reader::default();
            loop {
                ticks.tick().await;
                let roots = roots.all();
                let text = if roots.is_empty() {
                    String::new()
                } else {
                    reader.ps().await.unwrap_or_default()
                };
                let now = Timestamp::now();
                for (member, processes) in reader.changes(&roots, &text, now) {
                    out.emit(Emit::Event(DomainEvent::ProcessesChanged {
                        member,
                        processes,
                        at: now,
                    }))
                    .await;
                }
            }
        }
    }
}

/// Reads `ps` and keeps what was told, to tell only changes.
#[derive(Debug, Default)]
struct Reader {
    /// Whether `ps` refused memory (`rss`), so it's no longer asked.
    no_memory: bool,
    /// When each process was first seen to start: `ps` says how long it
    /// has run, to the second, so the start it gives wobbles.
    started: HashMap<u32, Timestamp>,
    /// Each agent's tree as last told.
    told: BTreeMap<MemberId, Vec<Process>>,
}

impl Reader {
    /// What `ps` prints, with memory while it gives it.
    async fn ps(&mut self) -> Option<String> {
        if !self.no_memory {
            let with = run_ps("pid=,ppid=,pcpu=,rss=,etime=,command=").await?;
            if with.status.success() {
                return Some(String::from_utf8_lossy(&with.stdout).into_owned());
            }
            tracing::info!(
                why = %String::from_utf8_lossy(&with.stderr).trim(),
                "processes: no memory from ps"
            );
            self.no_memory = true;
        }
        let without = run_ps("pid=,ppid=,pcpu=,etime=,command=").await?;
        without
            .status
            .success()
            .then(|| String::from_utf8_lossy(&without.stdout).into_owned())
    }

    /// The trees that changed for `roots`, from `ps`'s `text` read at
    /// `now`: each agent's, and an empty one for each agent no longer
    /// watched.
    fn changes(
        &mut self,
        roots: &BTreeMap<MemberId, u32>,
        text: &str,
        now: Timestamp,
    ) -> Vec<(MemberId, Vec<Process>)> {
        let rows = rows(text, !self.no_memory);
        self.started
            .retain(|pid, _| rows.iter().any(|r| r.pid == *pid));
        let mut changed = Vec::new();
        for (member, root) in roots {
            let mut processes = tree(&rows, *root, now);
            for process in &mut processes {
                process.started = *self.started.entry(process.pid).or_insert(process.started);
            }
            if self.told.get(member) != Some(&processes) {
                self.told.insert(member.clone(), processes.clone());
                changed.push((member.clone(), processes));
            }
        }
        let gone: Vec<MemberId> = self
            .told
            .keys()
            .filter(|member| !roots.contains_key(*member))
            .cloned()
            .collect();
        for member in gone {
            self.told.remove(&member);
            changed.push((member, Vec::new()));
        }
        changed
    }
}

/// Runs `ps` for every process, printing `columns` without headers or
/// truncation.
async fn run_ps(columns: &str) -> Option<std::process::Output> {
    tokio::process::Command::new("ps")
        .args(["-ww", "-A", "-o", columns])
        .output()
        .await
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Timestamp {
        "2026-10-19T08:00:00Z".parse().unwrap()
    }

    // As `ps` printed it on macOS, trimmed to the processes involved.
    const PS: &str = "    1     0   0.0 02-13:27:57 (launchd)
 9100     1   0.0    05:00 /Users/pplanel/.cargo/bin/ground-control hold claude-ground-control-1
 9101  9100   3.4    04:59 claude -p --input-format stream-json --output-format stream-json --verbose
 9150  9101   0.0    01:10 /bin/zsh -c sleep 300; echo bg-done
 9151  9150   0.0    01:10 sleep 300
 9160  9101  97.3       12 cargo test --workspace
 9200     1   0.1    10:00 vim
";

    #[test]
    fn a_tree_lists_the_agent_then_what_it_started_depth_first() {
        let tree = tree(&rows(PS, false), 9101, now());
        let shape: Vec<(u32, u32)> = tree.iter().map(|p| (p.pid, p.depth)).collect();
        assert_eq!(shape, [(9101, 0), (9150, 1), (9151, 2), (9160, 1)]);
        assert_eq!(tree[3].command, "cargo test --workspace");
        assert_eq!(tree[3].cpu, 973);
        assert_eq!(tree[3].started, "2026-10-19T07:59:48Z".parse().unwrap());
        assert_eq!(tree[0].memory, None);
        assert!(super::tree(&rows(PS, false), 4242, now()).is_empty());
    }

    #[test]
    fn memory_reads_where_ps_gives_it() {
        let text = " 41 1 0.5 2048 00:10 claude -p\n";
        assert_eq!(rows(text, true)[0].memory, Some(2048));
        assert!(rows("garbage line\n", false).is_empty());
    }

    #[test]
    fn only_changes_are_told_and_a_gone_agent_is_told_empty() {
        let liet = MemberId::new("claude:liet");
        let roots: BTreeMap<MemberId, u32> = [(liet.clone(), 9101)].into();
        let mut reader = Reader {
            no_memory: true,
            ..Reader::default()
        };
        let first = reader.changes(&roots, PS, now());
        assert_eq!(first.len(), 1);
        // A moment later `ps` says each ran a second longer: their starts
        // as first seen stay.
        let later = PS
            .replace("04:59", "05:00")
            .replace("01:10", "01:11")
            .replace("       12", "       13");
        let again = reader.changes(&roots, &later, now() + SignedDuration::from_millis(1400));
        assert!(again.is_empty(), "{again:?}");
        let gone = reader.changes(&BTreeMap::new(), "", now());
        assert_eq!(gone, [(liet, Vec::new())]);
        assert!(reader.changes(&BTreeMap::new(), "", now()).is_empty());
    }
}
