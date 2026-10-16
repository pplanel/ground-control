//! Starting a holder, and being one.
//!
//! [`launch`] runs `ground-control hold`, which starts the holder proper
//! (`hold --inner`) and leaves at once. The holder is orphaned to launchd
//! the moment its launcher exits, and [`run`] starts by leaving the
//! launcher's session, so no terminal hangs up on it and nobody who
//! started it is its parent. It then owns the program until it ends.
//!
//! A program talks through a PTY ([`Kind::Pty`]: its screen is kept in an
//! emulator) or through pipes, one JSON value per line ([`Kind::Lines`]:
//! its output is kept as a log, as Claude Code's stream-json needs).
//!
//! One loop owns the program's state and every client, so whoever attaches
//! gets the state and then exactly the output that follows it. A PTY takes
//! the size of the client that attached, resized or typed last, as tmux's
//! `window-size latest` does.
//!
//! # Who may drive a program
//!
//! Anyone who can reach the socket can watch. Typing, resizing and killing
//! are refused to clients running inside a held program, so an agent can't
//! type into another, or into itself, and approve its own tool use. This
//! closes the easy and accidental way, not a determined one: under the same
//! user, a process can leave the tree (double fork) or edit files instead.
//! The real wall is running agents sandboxed, without access to the socket
//! directory, or as another user.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use jiff::Timestamp;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

use crate::client;
use crate::protocol::{FromHolder, HolderLink, Info, Kind, ToHolder};
use crate::screen::Screen;

/// How long a launcher waits for its holder's socket.
const READY: Duration = Duration::from_secs(3);
/// How long a holder waits for the last output once its program ends.
const LAST_OUTPUT: Duration = Duration::from_millis(200);
/// The most a line program's log keeps; older lines go first.
const LOG_LIMIT: usize = 32 * 1024 * 1024;

/// What to hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    /// The holder's name: letters, digits, `.`, `_` and `-`.
    pub name: String,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// Where it runs.
    pub cwd: PathBuf,
    /// Columns, until someone attaches.
    pub cols: u16,
    /// Rows, until someone attaches.
    pub rows: u16,
    /// What the program talks through.
    pub kind: Kind,
    /// A line written to the program's input as it starts (a newline is
    /// added), such as a protocol's greeting.
    pub first: Option<String>,
    /// Variables set for the program, beyond those it inherits.
    pub env: Vec<(String, String)>,
}

/// What can go wrong starting or running a holder.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The name can't be a socket's.
    #[error("{0:?} isn't a name: use letters, digits, '.', '_' and '-'")]
    Name(String),
    /// There's no program to run.
    #[error("no program to run")]
    NoCommand,
    /// A holder by that name is running.
    #[error("{0:?} is already running")]
    Taken(String),
    /// The holder didn't come up in time.
    #[error("{0:?} didn't start")]
    NotReady(String),
    /// The PTY or the program failed.
    #[error("pty: {0}")]
    Pty(String),
    /// The emulator failed.
    #[error(transparent)]
    Screen(#[from] crate::screen::Error),
    /// The socket or a file failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Spec {
    fn check(&self) -> Result<(), Error> {
        let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        if self.name.is_empty() || self.name.starts_with('.') || !self.name.chars().all(fine) {
            return Err(Error::Name(self.name.clone()));
        }
        if self.command.is_empty() {
            return Err(Error::NoCommand);
        }
        Ok(())
    }

    /// The arguments that make `binary` hold this.
    fn args(&self, inner: bool) -> Vec<String> {
        let mut args = vec!["hold".to_string()];
        if inner {
            args.push("--inner".into());
        }
        args.extend([
            "--cwd".into(),
            self.cwd.display().to_string(),
            "--cols".into(),
            self.cols.to_string(),
            "--rows".into(),
            self.rows.to_string(),
        ]);
        if self.kind == Kind::Lines {
            args.push("--lines".into());
        }
        if let Some(first) = &self.first {
            args.extend(["--first".into(), first.clone()]);
        }
        for (key, value) in &self.env {
            args.extend(["--env".into(), format!("{key}={value}")]);
        }
        args.extend([self.name.clone(), "--".into()]);
        args.extend(self.command.iter().cloned());
        args
    }
}

/// Starts a holder through `binary` (Ground Control's own) and waits for
/// it to be ready. For the app: the launcher it runs exits at once and is
/// reaped here, so the holder is never the app's child.
pub fn launch(binary: &Path, spec: &Spec) -> Result<(), Error> {
    spec.check()?;
    let status = Command::new(binary)
        .args(spec.args(false))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;
    if status.status.success() {
        Ok(())
    } else {
        Err(Error::Pty(
            String::from_utf8_lossy(&status.stderr).trim().to_string(),
        ))
    }
}

/// Being the launcher: starts the holder proper (`binary hold --inner`),
/// waits until its socket answers, and returns, so the holder is orphaned
/// when this process exits.
pub fn start(binary: &Path, dir: &Path, spec: &Spec) -> Result<(), Error> {
    spec.check()?;
    let socket = client::socket(dir, &spec.name);
    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        return Err(Error::Taken(spec.name.clone()));
    }
    Command::new(binary)
        .args(spec.args(true))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = std::time::Instant::now() + READY;
    while std::time::Instant::now() < deadline {
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(Error::NotReady(spec.name.clone()))
}

/// Being the holder: leaves the launcher's session, runs the program with
/// a socket in `dir` for `spec.name`, serves clients, and returns when the
/// program ends.
pub async fn run(dir: &Path, spec: Spec) -> Result<(), Error> {
    spec.check()?;
    // Fails only if this process already leads a group, which a spawned
    // child doesn't; either way there is nothing better to do.
    let _ = nix::unistd::setsid();
    std::fs::create_dir_all(dir)?;
    let path = client::socket(dir, &spec.name);
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Err(Error::Taken(spec.name.clone()));
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let _socket = Remove(path);
    serve(listener, spec).await
}

/// Removes the socket when the holder leaves, however it does.
struct Remove(PathBuf);

impl Drop for Remove {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A connected client.
struct Client {
    /// Where its messages go.
    tx: mpsc::UnboundedSender<FromHolder>,
    /// Its terminal's size once it has attached; until then it only gets
    /// [`FromHolder::Hello`].
    size: Option<(u16, u16)>,
    /// Whether it may type, resize and kill: not when it runs inside a
    /// held program. Unknown until checked, and no until then.
    trusted: bool,
}

/// What reaches the holder's loop from its clients.
enum Event {
    /// Whether the client may drive the program.
    Trust(u64, bool),
    /// A client said something; `None` when it left.
    Client(u64, Option<ToHolder>),
}

/// What the program's writer does, in order.
enum Job {
    /// Bytes for the program.
    Bytes(Vec<u8>),
    /// A new size (PTYs only).
    Resize(u16, u16),
    /// No more input: closing a pipe ends a line program cleanly.
    Close,
}

/// Where the program's input goes.
enum Writer {
    /// A PTY, which also takes sizes.
    Pty(pty_process::OwnedWritePty),
    /// A pipe.
    Pipe(tokio::process::ChildStdin),
}

/// What the holder keeps of the program, to give whoever attaches.
enum State {
    /// The screen.
    Screen(Screen),
    /// The output's whole lines, and the line being written.
    Log {
        /// Whole lines, oldest first.
        lines: Vec<u8>,
        /// The end of the output that isn't a whole line yet.
        partial: Vec<u8>,
    },
}

impl State {
    /// Takes in output: what to tell the program back, and what to pass on
    /// to clients (lines programs pass on only whole lines).
    fn feed(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        match self {
            Self::Screen(screen) => (screen.feed(bytes), bytes.to_vec()),
            Self::Log { lines, partial } => {
                partial.extend_from_slice(bytes);
                let Some(end) = partial.iter().rposition(|&b| b == b'\n') else {
                    return (Vec::new(), Vec::new());
                };
                let whole: Vec<u8> = partial.drain(..=end).collect();
                lines.extend_from_slice(&whole);
                if lines.len() > LOG_LIMIT {
                    let over = lines.len() - LOG_LIMIT;
                    let cut = lines[over..]
                        .iter()
                        .position(|&b| b == b'\n')
                        .map_or(lines.len(), |i| over + i + 1);
                    lines.drain(..cut);
                }
                (Vec::new(), whole)
            }
        }
    }

    /// What whoever attaches gets first.
    fn snapshot(&self) -> Result<Vec<u8>, Error> {
        match self {
            Self::Screen(screen) => Ok(screen.snapshot()?),
            Self::Log { lines, .. } => Ok(lines.clone()),
        }
    }

    /// Changes the size; what to tell the program about it.
    fn resize(&mut self, cols: u16, rows: u16) -> Result<Vec<u8>, Error> {
        match self {
            Self::Screen(screen) => Ok(screen.resize(cols, rows)?),
            Self::Log { .. } => Ok(Vec::new()),
        }
    }
}

/// The running program: its output, its input, itself, and its state.
struct Program {
    reader: Box<dyn AsyncRead + Unpin + Send>,
    writer: Writer,
    child: tokio::process::Child,
    state: State,
}

/// Starts `spec`'s program.
fn start_program(spec: &Spec) -> Result<Program, Error> {
    match spec.kind {
        Kind::Pty => {
            let pty = |e: pty_process::Error| Error::Pty(e.to_string());
            let (master, pts) = pty_process::open().map_err(pty)?;
            master
                .resize(pty_process::Size::new(spec.rows, spec.cols))
                .map_err(pty)?;
            let child = pty_process::Command::new(&spec.command[0])
                .args(&spec.command[1..])
                .current_dir(&spec.cwd)
                .env("TERM", "xterm-256color")
                .env("COLORTERM", "truecolor")
                .env("GROUND_CONTROL_TERM", &spec.name)
                .envs(spec.env.iter().map(|(k, v)| (k, v)))
                .spawn(pts)
                .map_err(pty)?;
            let (reader, writer) = master.into_split();
            Ok(Program {
                reader: Box::new(reader),
                writer: Writer::Pty(writer),
                child,
                state: State::Screen(Screen::new(spec.cols, spec.rows)?),
            })
        }
        Kind::Lines => {
            let mut child = tokio::process::Command::new(&spec.command[0])
                .args(&spec.command[1..])
                .current_dir(&spec.cwd)
                .env("GROUND_CONTROL_TERM", &spec.name)
                .env("GROUND_CONTROL_HEADLESS", "1")
                .envs(spec.env.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let missing = || Error::Pty("the program's pipes are missing".into());
            let reader = child.stdout.take().ok_or_else(missing)?;
            let writer = child.stdin.take().ok_or_else(missing)?;
            Ok(Program {
                reader: Box::new(reader),
                writer: Writer::Pipe(writer),
                child,
                state: State::Log {
                    lines: Vec::new(),
                    partial: Vec::new(),
                },
            })
        }
    }
}

/// Runs `spec`'s program and serves clients on `listener` until it ends.
pub async fn serve(listener: UnixListener, spec: Spec) -> Result<(), Error> {
    let Program {
        mut reader,
        writer,
        mut child,
        mut state,
    } = start_program(&spec)?;
    let info = Info {
        name: spec.name.clone(),
        kind: spec.kind,
        command: spec.command.clone(),
        cwd: spec.cwd.clone(),
        pid: child.id(),
        holder: std::process::id(),
        started: Timestamp::now(),
    };
    tracing::info!(name = %info.name, pid = ?info.pid, kind = ?info.kind, "holding");

    // Writing waits on the program reading, so it doesn't hold up the loop.
    let (jobs, mut pending) = mpsc::unbounded_channel::<Job>();
    tokio::spawn(async move {
        let mut writer = writer;
        while let Some(job) = pending.recv().await {
            let ok = match (&mut writer, job) {
                (Writer::Pty(w), Job::Bytes(bytes)) => w.write_all(&bytes).await.is_ok(),
                (Writer::Pipe(w), Job::Bytes(bytes)) => w.write_all(&bytes).await.is_ok(),
                (Writer::Pty(w), Job::Resize(cols, rows)) => {
                    w.resize(pty_process::Size::new(rows, cols)).is_ok()
                }
                (Writer::Pipe(_), Job::Resize(..)) => true,
                (_, Job::Close) => break,
            };
            if !ok {
                break;
            }
        }
    });
    if let Some(first) = &spec.first {
        let _ = jobs.send(Job::Bytes(format!("{first}\n").into_bytes()));
    }

    let (events, mut inbox) = mpsc::channel::<Event>(256);
    let mut size = (spec.cols, spec.rows);
    let mut clients: HashMap<u64, Client> = HashMap::new();
    let mut next = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    let mut open = true;
    let resize = |state: &mut State, to: (u16, u16), size: &mut (u16, u16)| {
        if to != *size {
            tracing::debug!(cols = to.0, rows = to.1, "resizing");
            *size = to;
            let _ = jobs.send(Job::Resize(to.0, to.1));
            let report = state.resize(to.0, to.1)?;
            if !report.is_empty() {
                let _ = jobs.send(Job::Bytes(report));
            }
        }
        Ok::<(), Error>(())
    };
    let code = loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let (tx, rx) = mpsc::unbounded_channel();
                let _ = tx.send(FromHolder::Hello(info.clone()));
                clients.insert(next, Client { tx, size: None, trusted: false });
                tokio::spawn(client_task(next, stream, rx, events.clone()));
                next += 1;
            }
            read = reader.read(&mut buf), if open => match read {
                Ok(n) if n > 0 => {
                    let (replies, out) = state.feed(&buf[..n]);
                    if !replies.is_empty() {
                        let _ = jobs.send(Job::Bytes(replies));
                    }
                    if !out.is_empty() {
                        broadcast(&clients, &out);
                    }
                }
                // macOS reports EIO once the program has closed the PTY.
                _ => open = false,
            },
            Some(event) = inbox.recv() => match event {
                Event::Trust(id, trusted) => {
                    if let Some(client) = clients.get_mut(&id) {
                        client.trusted = trusted;
                    }
                }
                Event::Client(id, None) => {
                    clients.remove(&id);
                }
                Event::Client(id, Some(message)) => {
                    let Some(client) = clients.get_mut(&id) else { continue };
                    let drives = matches!(
                        message,
                        ToHolder::Input(_) | ToHolder::Resize { .. } | ToHolder::Kill
                    );
                    if drives && !client.trusted {
                        tracing::warn!(name = %info.name, client = id, "refused: the client runs inside a held program");
                        continue;
                    }
                    match message {
                        ToHolder::Attach { cols, rows } => {
                            // Watching doesn't take the size; driving does.
                            client.size = Some((cols, rows));
                            if client.trusted {
                                resize(&mut state, (cols, rows), &mut size)?;
                            }
                            let _ = client.tx.send(FromHolder::Screen(state.snapshot()?));
                        }
                        ToHolder::Resize { cols, rows } => {
                            if client.size.is_some() {
                                client.size = Some((cols, rows));
                                resize(&mut state, (cols, rows), &mut size)?;
                            }
                        }
                        ToHolder::Input(bytes) => {
                            // Whoever types last sets the size, as tmux's `latest`.
                            if let Some(to) = client.size {
                                resize(&mut state, to, &mut size)?;
                            }
                            let _ = jobs.send(Job::Bytes(bytes));
                        }
                        ToHolder::Kill => {
                            end(spec.kind, child.id(), &jobs);
                        }
                    }
                }
            },
            status = child.wait() => {
                break status.ok().and_then(|s| s.code()).map_or(1, |c| c as u32);
            }
        }
    };
    // The program is gone; pass on what it wrote last.
    let deadline = tokio::time::sleep(LAST_OUTPUT);
    tokio::pin!(deadline);
    while open {
        tokio::select! {
            read = reader.read(&mut buf) => match read {
                Ok(n) if n > 0 => {
                    let (_, out) = state.feed(&buf[..n]);
                    if !out.is_empty() {
                        broadcast(&clients, &out);
                    }
                }
                _ => open = false,
            },
            () = &mut deadline => break,
        }
    }
    tracing::info!(name = %info.name, code, "program ended");
    for client in clients.values() {
        let _ = client.tx.send(FromHolder::Exited(code));
    }
    drop(clients);
    // Give the client tasks a moment to deliver it.
    tokio::time::sleep(Duration::from_millis(50)).await;
    Ok(())
}

/// How long a program has to end at each step of [`end`].
const GRACE: Duration = Duration::from_secs(3);

/// Ends the program as gently as it allows: a line program's input is
/// closed, so it finishes its turn and leaves (Claude Code records the
/// turn); then SIGTERM; then SIGKILL. Each step only if still needed.
fn end(kind: Kind, pid: Option<u32>, jobs: &mpsc::UnboundedSender<Job>) {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()).map(Pid::from_raw) else {
        return;
    };
    let alive = move || kill(pid, None).is_ok();
    tokio::spawn({
        let jobs = jobs.clone();
        async move {
            if kind == Kind::Lines {
                let _ = jobs.send(Job::Close);
                tokio::time::sleep(GRACE).await;
            }
            for signal in [Signal::SIGTERM, Signal::SIGKILL] {
                if !alive() {
                    return;
                }
                let _ = kill(pid, signal);
                tokio::time::sleep(GRACE).await;
            }
        }
    });
}

/// Sends the program's output to every attached client.
fn broadcast(clients: &HashMap<u64, Client>, bytes: &[u8]) {
    for client in clients.values() {
        if client.size.is_some() {
            let _ = client.tx.send(FromHolder::Output(bytes.to_vec()));
        }
    }
}

/// Carries one client's messages both ways until either side leaves.
/// What the holder says goes out at once; what the client says is read
/// only once the loop knows whether the client may drive the program, so
/// nothing it sends meanwhile is refused for want of an answer.
async fn client_task(
    id: u64,
    stream: UnixStream,
    mut outbox: mpsc::UnboundedReceiver<FromHolder>,
    events: mpsc::Sender<Event>,
) {
    let peer = stream.peer_cred().ok().and_then(|cred| cred.pid());
    let trust = async move {
        match peer {
            Some(pid) => !inside_held_program(pid).await,
            None => false,
        }
    };
    tokio::pin!(trust);
    let mut known = false;
    let mut link = HolderLink::new(stream);
    loop {
        tokio::select! {
            trusted = &mut trust, if !known => {
                known = true;
                if events.send(Event::Trust(id, trusted)).await.is_err() {
                    break;
                }
            }
            message = outbox.recv() => match message {
                Some(message) => {
                    let last = matches!(message, FromHolder::Exited(_));
                    if link.send(&message).await.is_err() || last {
                        break;
                    }
                }
                None => break,
            },
            message = link.recv(), if known => match message {
                Ok(Some(message)) => {
                    if events.send(Event::Client(id, Some(message))).await.is_err() {
                        break;
                    }
                }
                _ => break,
            },
        }
    }
    let _ = events.send(Event::Client(id, None)).await;
}

/// Whether process `pid` runs inside a held program: whether a holder is
/// among its ancestors. When that can't be told, it is taken to be.
async fn inside_held_program(pid: i32) -> bool {
    let Ok(out) = tokio::process::Command::new("/bin/ps")
        .args(["-A", "-o", "pid=,ppid=,command="])
        .output()
        .await
    else {
        return true;
    };
    let table = String::from_utf8_lossy(&out.stdout);
    let processes: HashMap<i32, (i32, &str)> = table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            let rest = line.trim_start();
            let command = rest
                .splitn(3, char::is_whitespace)
                .nth(2)
                .unwrap_or_default()
                .trim_start();
            Some((pid, (ppid, command)))
        })
        .collect();
    held_ancestor(&processes, pid)
}

/// Whether one of `pid`'s ancestors in `processes` (pid → parent and
/// command) is a holder.
///
/// ```text
/// launchd(1) ── hold --inner(10) ── zsh(11) ── claude(12) ── sh(13)
/// ```
/// 13 and 12 are inside held programs; 10 itself and an app started from a
/// terminal aren't.
fn held_ancestor(processes: &HashMap<i32, (i32, &str)>, pid: i32) -> bool {
    let mut at = pid;
    for _ in 0..64 {
        let Some(&(parent, _)) = processes.get(&at) else {
            return false;
        };
        if parent <= 1 {
            return false;
        }
        match processes.get(&parent) {
            Some((_, command)) if is_holder(command) => return true,
            Some(_) => at = parent,
            None => return false,
        }
    }
    true
}

/// Whether `command` is a holder's.
fn is_holder(command: &str) -> bool {
    let mut words = command.split_whitespace();
    words
        .next()
        .is_some_and(|program| program.ends_with("ground-control"))
        && words.next() == Some("hold")
        && words.next() == Some("--inner")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_inside_a_holder_are_told_apart() {
        let processes: HashMap<i32, (i32, &str)> = [
            (10, (1, "/x/ground-control hold --inner --cwd /s t1 -- zsh")),
            (11, (10, "zsh")),
            (12, (11, "claude")),
            (13, (12, "/bin/sh -c ground-control attach t2")),
            (20, (1, "/Applications/Ghostty.app/ghostty")),
            (21, (20, "zsh")),
            (22, (21, "ground-control")),
        ]
        .into_iter()
        .collect();
        assert!(held_ancestor(&processes, 13));
        assert!(held_ancestor(&processes, 11));
        assert!(!held_ancestor(&processes, 10));
        assert!(!held_ancestor(&processes, 22));
        assert!(!held_ancestor(&processes, 99));
    }

    #[test]
    fn a_log_passes_on_whole_lines_and_keeps_them() {
        let mut state = State::Log {
            lines: Vec::new(),
            partial: Vec::new(),
        };
        assert_eq!(state.feed(b"{\"a\":1}\n{\"b\"").1, b"{\"a\":1}\n");
        assert_eq!(state.feed(b":2}\n").1, b"{\"b\":2}\n");
        assert_eq!(state.snapshot().unwrap(), b"{\"a\":1}\n{\"b\":2}\n");
    }
}
