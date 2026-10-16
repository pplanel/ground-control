//! Finding holders and talking to them.
//!
//! Holders are found by their sockets: one per holder, named after it, in
//! one directory. There is no server to ask; a socket nobody answers on is
//! left over from a holder that died, and listing removes it.

use std::path::{Path, PathBuf};

use tokio::net::UnixStream;

use crate::protocol::{ClientLink, Error, FromHolder, Info};

/// How long a holder has to say who it is.
const HELLO: std::time::Duration = std::time::Duration::from_secs(3);

/// Where holders keep their sockets: `$XDG_STATE_HOME/ground-control/pty`,
/// or `~/.local/state/ground-control/pty`.
pub fn default_dir() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("ground-control").join("pty"))
}

/// The socket of the holder called `name` in `dir`.
///
/// ```
/// use std::path::Path;
/// use gc_term::client::socket;
///
/// assert_eq!(socket(Path::new("/s"), "claude-1"), Path::new("/s/claude-1.sock"));
/// ```
pub fn socket(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.sock"))
}

/// Connects to the holder called `name` in `dir`: who it is, and the link
/// to attach over.
pub async fn connect(dir: &Path, name: &str) -> Result<(Info, ClientLink<UnixStream>), Error> {
    let stream = UnixStream::connect(socket(dir, name)).await?;
    let mut link = ClientLink::new(stream);
    let silent = || Error::Io(std::io::Error::other("the holder didn't say hello"));
    match tokio::time::timeout(HELLO, link.recv()).await {
        Ok(Ok(Some(FromHolder::Hello(info)))) => Ok((info, link)),
        Ok(Err(e)) => Err(e),
        _ => Err(silent()),
    }
}

/// The holders running in `dir`, by name. Sockets nobody answers on are
/// removed.
pub async fn list(dir: &Path) -> Vec<Info> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".sock")
                .map(str::to_string)
        })
        .collect();
    names.sort();
    let mut held = Vec::new();
    for name in names {
        match connect(dir, &name).await {
            Ok((info, _)) => held.push(info),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                let _ = std::fs::remove_file(socket(dir, &name));
            }
            // Something else answers there, or nothing says hello: not
            // a holder, but not surely dead either.
            Err(_) => {}
        }
    }
    held
}
