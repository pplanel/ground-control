//! Starting a holder, and being one.
//!
//! [`launch`] runs `ground-control hold`, which starts the holder proper
//! (`hold --inner`) and leaves at once. The holder is orphaned to launchd
//! the moment its launcher exits, and [`run`] starts by leaving the
//! launcher's session, so no terminal hangs up on it and nobody who
//! started it is its parent. It then owns the program's PTY until the
//! program ends.
//!
//! One loop owns the screen and every client, so whoever attaches gets the
//! screen and then exactly the output that follows it. The PTY takes the
//! size of the client that attached, resized or typed last, as tmux's
//! `window-size latest` does.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use jiff::Timestamp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

use crate::client;
use crate::protocol::{FromHolder, HolderLink, Info, ToHolder};
use crate::screen::Screen;

/// How long a launcher waits for its holder's socket.
const READY: Duration = Duration::from_secs(3);
/// How long a holder waits for the last output once its program ends.
const LAST_OUTPUT: Duration = Duration::from_millis(200);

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
            self.name.clone(),
            "--".into(),
        ]);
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

/// A connected client.
struct Client {
    /// Where its messages go.
    tx: mpsc::UnboundedSender<FromHolder>,
    /// Its terminal's size once it has attached; until then it only gets
    /// [`FromHolder::Hello`].
    size: Option<(u16, u16)>,
}

/// What reaches the holder's loop from its clients.
enum Event {
    /// A client said something; `None` when it left.
    Client(u64, Option<ToHolder>),
}

/// Being the holder: leaves the launcher's session, runs the program on a
/// PTY in `dir`'s socket for `spec.name`, serves clients, and returns when
/// the program ends.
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

/// What the PTY's writer does, in order.
enum ToPty {
    /// Bytes for the program.
    Bytes(Vec<u8>),
    /// A new size.
    Resize(u16, u16),
}

/// Runs `spec`'s program and serves clients on `listener` until it ends.
pub async fn serve(listener: UnixListener, spec: Spec) -> Result<(), Error> {
    let pty = |e: pty_process::Error| Error::Pty(e.to_string());
    let mut size = (spec.cols, spec.rows);
    let (master, pts) = pty_process::open().map_err(pty)?;
    master
        .resize(pty_process::Size::new(size.1, size.0))
        .map_err(pty)?;
    let mut child = pty_process::Command::new(&spec.command[0])
        .args(&spec.command[1..])
        .current_dir(&spec.cwd)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("GROUND_CONTROL_TERM", &spec.name)
        .spawn(pts)
        .map_err(pty)?;
    let info = Info {
        name: spec.name.clone(),
        command: spec.command.clone(),
        cwd: spec.cwd.clone(),
        pid: child.id(),
        holder: std::process::id(),
        started: Timestamp::now(),
    };
    tracing::info!(name = %info.name, pid = ?info.pid, "holding");

    let (mut reader, writer) = master.into_split();
    // Writing waits on the program reading, so it doesn't hold up the loop.
    let (to_pty, mut pty_inbox) = mpsc::unbounded_channel::<ToPty>();
    tokio::spawn(async move {
        let mut writer = writer;
        while let Some(job) = pty_inbox.recv().await {
            let ok = match job {
                ToPty::Bytes(bytes) => writer.write_all(&bytes).await.is_ok(),
                ToPty::Resize(cols, rows) => {
                    writer.resize(pty_process::Size::new(rows, cols)).is_ok()
                }
            };
            if !ok {
                break;
            }
        }
    });

    let (events, mut inbox) = mpsc::channel::<Event>(256);
    let mut screen = Screen::new(size.0, size.1)?;
    let mut clients: HashMap<u64, Client> = HashMap::new();
    let mut next = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    let mut open = true;
    let resize = |screen: &mut Screen, to: (u16, u16), size: &mut (u16, u16)| {
        if to != *size {
            tracing::debug!(cols = to.0, rows = to.1, "resizing");
            *size = to;
            let _ = to_pty.send(ToPty::Resize(to.0, to.1));
            let report = screen.resize(to.0, to.1)?;
            if !report.is_empty() {
                let _ = to_pty.send(ToPty::Bytes(report));
            }
        }
        Ok::<(), crate::screen::Error>(())
    };
    let code = loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let (tx, rx) = mpsc::unbounded_channel();
                let _ = tx.send(FromHolder::Hello(info.clone()));
                clients.insert(next, Client { tx, size: None });
                tokio::spawn(client_task(next, stream, rx, events.clone()));
                next += 1;
            }
            read = reader.read(&mut buf), if open => match read {
                Ok(n) if n > 0 => {
                    let replies = screen.feed(&buf[..n]);
                    if !replies.is_empty() {
                        let _ = to_pty.send(ToPty::Bytes(replies));
                    }
                    broadcast(&clients, &buf[..n]);
                }
                // macOS reports EIO once the program has closed the PTY.
                _ => open = false,
            },
            Some(Event::Client(id, message)) = inbox.recv() => match message {
                None => {
                    clients.remove(&id);
                }
                Some(ToHolder::Attach { cols, rows }) => {
                    resize(&mut screen, (cols, rows), &mut size)?;
                    if let Some(client) = clients.get_mut(&id) {
                        let _ = client.tx.send(FromHolder::Screen(screen.snapshot()?));
                        client.size = Some((cols, rows));
                    }
                }
                Some(ToHolder::Resize { cols, rows }) => {
                    if let Some(client) = clients.get_mut(&id).filter(|c| c.size.is_some()) {
                        client.size = Some((cols, rows));
                        resize(&mut screen, (cols, rows), &mut size)?;
                    }
                }
                Some(ToHolder::Input(bytes)) => {
                    // Whoever types last sets the size, as tmux's `latest`.
                    if let Some(to) = clients.get(&id).and_then(|c| c.size) {
                        resize(&mut screen, to, &mut size)?;
                    }
                    let _ = to_pty.send(ToPty::Bytes(bytes));
                }
                Some(ToHolder::Kill) => {
                    let _ = child.start_kill();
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
                    screen.feed(&buf[..n]);
                    broadcast(&clients, &buf[..n]);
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

/// Sends the program's output to every attached client.
fn broadcast(clients: &HashMap<u64, Client>, bytes: &[u8]) {
    for client in clients.values() {
        if client.size.is_some() {
            let _ = client.tx.send(FromHolder::Output(bytes.to_vec()));
        }
    }
}

/// Carries one client's messages both ways until either side leaves.
async fn client_task(
    id: u64,
    stream: UnixStream,
    mut outbox: mpsc::UnboundedReceiver<FromHolder>,
    events: mpsc::Sender<Event>,
) {
    let mut link = HolderLink::new(stream);
    loop {
        tokio::select! {
            message = outbox.recv() => match message {
                Some(message) => {
                    let last = matches!(message, FromHolder::Exited(_));
                    if link.send(&message).await.is_err() || last {
                        break;
                    }
                }
                None => break,
            },
            message = link.recv() => match message {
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
