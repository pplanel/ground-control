//! What a holder and its clients say to each other.
//!
//! Frames are length-delimited and encoded with postcard. On connecting, a
//! client hears [`FromHolder::Hello`]. After [`ToHolder::Attach`] it gets
//! the screen once ([`FromHolder::Screen`]) and then the program's output
//! as it comes ([`FromHolder::Output`]); writing both to a terminal shows
//! the program live. Detaching is closing the connection.

use std::path::PathBuf;

use futures::{SinkExt, StreamExt};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::codec::{Framed, LengthDelimitedCodec};

/// What a client asks of a holder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToHolder {
    /// Start receiving the screen and the output, at this size. The
    /// program takes the size of whoever attached last.
    Attach {
        /// Columns.
        cols: u16,
        /// Rows.
        rows: u16,
    },
    /// Bytes typed, for the program.
    Input(Vec<u8>),
    /// The client's terminal changed size.
    Resize {
        /// Columns.
        cols: u16,
        /// Rows.
        rows: u16,
    },
    /// End the program.
    Kill,
}

/// What a holder tells its clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FromHolder {
    /// Who this is, sent first to every client.
    Hello(Info),
    /// What the program has shown so far, sent once on attaching: the
    /// screen as VT sequences, or every line (see [`Kind`]).
    Screen(Vec<u8>),
    /// The program's output since.
    Output(Vec<u8>),
    /// The program ended, with this exit code; the holder leaves too.
    Exited(u32),
}

/// What a held program talks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A PTY: the program is a terminal program, and what it shows is a
    /// screen ([`FromHolder::Screen`] is the screen as VT sequences).
    Pty,
    /// Pipes, one JSON value per line, such as Claude Code's stream-json:
    /// [`FromHolder::Screen`] is every line so far, and
    /// [`FromHolder::Output`] carries whole lines only.
    Lines,
}

/// What a holder holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    /// The holder's name, also its socket's.
    pub name: String,
    /// What the program talks through.
    pub kind: Kind,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// Where the program runs.
    pub cwd: PathBuf,
    /// The program's process id.
    pub pid: Option<u32>,
    /// The holder's process id.
    pub holder: u32,
    /// When the program started.
    pub started: Timestamp,
}

/// What can go wrong talking to a holder.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The socket failed.
    #[error("socket: {0}")]
    Io(#[from] std::io::Error),
    /// A frame didn't decode.
    #[error("bad frame: {0}")]
    Frame(#[from] postcard::Error),
}

/// One end of a connection, sending `Out` and receiving `In`.
#[derive(Debug)]
pub struct Link<S, Out, In> {
    framed: Framed<S, LengthDelimitedCodec>,
    _types: std::marker::PhantomData<fn(Out) -> In>,
}

impl<S, Out, In> Link<S, Out, In>
where
    S: AsyncRead + AsyncWrite + Unpin,
    Out: Serialize,
    In: for<'de> Deserialize<'de>,
{
    /// Frames `stream`.
    pub fn new(stream: S) -> Self {
        Self {
            framed: Framed::new(stream, LengthDelimitedCodec::new()),
            _types: std::marker::PhantomData,
        }
    }

    /// Sends one message.
    pub async fn send(&mut self, message: &Out) -> Result<(), Error> {
        let bytes = postcard::to_stdvec(message)?;
        self.framed
            .send(tokio_util::bytes::Bytes::from(bytes))
            .await?;
        Ok(())
    }

    /// The next message, or none once the other end has gone.
    pub async fn recv(&mut self) -> Result<Option<In>, Error> {
        match self.framed.next().await {
            Some(frame) => Ok(Some(postcard::from_bytes(&frame?)?)),
            None => Ok(None),
        }
    }
}

/// A client's end.
pub type ClientLink<S> = Link<S, ToHolder, FromHolder>;
/// A holder's end.
pub type HolderLink<S> = Link<S, FromHolder, ToHolder>;
