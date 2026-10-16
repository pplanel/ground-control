//! `ground-control hold`, `attach` and `terms`: programs kept by holders,
//! from the command line.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use color_eyre::Result;
use color_eyre::eyre::eyre;
use gc_term::client;
use gc_term::holder::{self, Spec};
use gc_term::protocol::{FromHolder, Kind, ToHolder};
use jiff::Timestamp;
use ratatui::crossterm::terminal;
use tokio::signal::unix::{SignalKind, signal};

/// The key that detaches: `ctrl-\`.
const DETACH: u8 = 0x1c;

/// Where holders keep their sockets.
fn dir() -> Result<PathBuf> {
    client::default_dir().ok_or_else(|| eyre!("no HOME to keep sockets in"))
}

/// `hold`: starts a holder for `spec` and returns once it answers, or,
/// with `inner`, is that holder until its program ends.
pub async fn hold(spec: Spec, inner: bool) -> Result<()> {
    let dir = dir()?;
    if inner {
        holder::run(&dir, spec).await?;
        return Ok(());
    }
    let binary = std::env::current_exe()?.canonicalize()?;
    holder::start(&binary, &dir, &spec)?;
    println!(
        "holding {name} · ground-control attach {name}",
        name = spec.name
    );
    Ok(())
}

/// `terms`: the holders running, one per line.
pub async fn list() -> Result<()> {
    let held = client::list(&dir()?).await;
    if held.is_empty() {
        println!("nothing held");
    }
    let now = Timestamp::now();
    for info in held {
        let age = now.since(info.started).map_or(String::new(), |span| {
            let secs = span.get_seconds();
            match secs {
                ..60 => format!("{secs}s"),
                60..3600 => format!("{}m", secs / 60),
                _ => format!("{}h", secs / 3600),
            }
        });
        println!(
            "{:<16} {:>6} {:>4}  {}  ({})",
            info.name,
            info.pid.map_or("-".into(), |p| p.to_string()),
            age,
            info.command.join(" "),
            info.cwd.display(),
        );
    }
    Ok(())
}

/// `kill`: ends `name`'s program, and with it its holder.
pub async fn kill(name: &str) -> Result<()> {
    if !client::socket(&dir()?, name).exists() {
        println!("{name} isn't running (ground-control terms lists what is)");
        return Ok(());
    }
    let (_, mut link) = client::connect(&dir()?, name)
        .await
        .map_err(|e| eyre!("{name}: {e}"))?;
    link.send(&ToHolder::Kill).await?;
    // The holder says how the program ended, then leaves.
    while let Some(message) = link.recv().await? {
        if let FromHolder::Exited(code) = message {
            println!("{name} ended ({code})");
            break;
        }
    }
    Ok(())
}

/// `attach`: shows `name`'s program in this terminal and sends it what is
/// typed, until `ctrl-\` detaches or the program ends.
pub async fn attach(name: &str) -> Result<()> {
    let (_, mut link) = client::connect(&dir()?, name)
        .await
        .map_err(|e| eyre!("{name}: {e}"))?;
    let (cols, rows) = terminal::size()?;
    // Raw mode and the alternate screen, so leaving gives the shell back
    // as it was.
    terminal::enable_raw_mode()?;
    let mut out = std::io::stdout();
    write!(out, "\x1b[?1049h\x1b[H\x1b[2J")?;
    out.flush()?;
    let ended = session(&mut link, cols, rows, &mut out).await;
    // Undo what the program may have turned on, then leave.
    write!(
        out,
        "\x1b[0m\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[<u\x1b[?1049l"
    )?;
    out.flush()?;
    terminal::disable_raw_mode()?;
    match ended? {
        Some(code) => println!("{name} ended ({code})"),
        None => println!("detached from {name}"),
    }
    Ok(())
}

/// Carries one attachment; the program's exit code if it ended, none if
/// detached.
async fn session(
    link: &mut gc_term::protocol::ClientLink<tokio::net::UnixStream>,
    cols: u16,
    rows: u16,
    out: &mut std::io::Stdout,
) -> Result<Option<u32>> {
    link.send(&ToHolder::Attach { cols, rows }).await?;
    // Standard input blocks, so it is read on a thread of its own.
    let (typed, mut keys) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || typed.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut resized = signal(SignalKind::window_change())?;
    loop {
        tokio::select! {
            message = link.recv() => match message? {
                Some(FromHolder::Screen(bytes)) => {
                    out.write_all(b"\x1b[H\x1b[2J")?;
                    out.write_all(&bytes)?;
                    out.flush()?;
                }
                Some(FromHolder::Output(bytes)) => {
                    out.write_all(&bytes)?;
                    out.flush()?;
                }
                Some(FromHolder::Exited(code)) => return Ok(Some(code)),
                Some(FromHolder::Hello(_)) => {}
                None => return Err(eyre!("the holder went away")),
            },
            Some(bytes) = keys.recv() => {
                if let Some(at) = bytes.iter().position(|&b| b == DETACH) {
                    if at > 0 {
                        link.send(&ToHolder::Input(bytes[..at].to_vec())).await?;
                    }
                    return Ok(None);
                }
                link.send(&ToHolder::Input(bytes)).await?;
            }
            _ = resized.recv() => {
                let (cols, rows) = terminal::size()?;
                link.send(&ToHolder::Resize { cols, rows }).await?;
            }
        }
    }
}

/// The spec for `hold`, from its arguments.
pub fn spec(
    name: String,
    cwd: Option<&Path>,
    (cols, rows): (u16, u16),
    (lines, first): (bool, Option<String>),
    env: &[String],
    command: Vec<String>,
) -> Result<Spec> {
    let env = env
        .iter()
        .map(|pair| {
            pair.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .ok_or_else(|| eyre!("--env takes KEY=VALUE, not {pair:?}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let cwd = match cwd {
        Some(dir) => dir.canonicalize()?,
        None => std::env::current_dir()?,
    };
    Ok(Spec {
        name,
        command,
        cwd,
        cols,
        rows,
        kind: if lines { Kind::Lines } else { Kind::Pty },
        first,
        env,
    })
}
