//! Ex commands, typed after `:` as in vim.

use thiserror::Error;

/// A command from the `:` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExCommand {
    /// `:q`, `:quit`, `:qa`: leave Ground Control.
    Quit,
}

/// Why a command line didn't parse.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExError {
    /// The line named no command Ground Control knows.
    #[error("not a command: {0}")]
    Unknown(String),
}

impl ExCommand {
    /// The commands as help lists them: how to type each, and what it does.
    pub const HELP: &[(&str, &str)] = &[(":q", "quit")];

    /// Parses a command line, without its leading `:`.
    ///
    /// ```
    /// use gc_app::{ExCommand, ExError};
    ///
    /// assert_eq!(ExCommand::parse("q"), Ok(ExCommand::Quit));
    /// assert_eq!(ExCommand::parse("  quit "), Ok(ExCommand::Quit));
    /// assert_eq!(ExCommand::parse("frobnicate"), Err(ExError::Unknown("frobnicate".into())));
    /// ```
    pub fn parse(line: &str) -> Result<Self, ExError> {
        let name = line.split_whitespace().next().unwrap_or_default();
        match name {
            "q" | "quit" | "qa" | "qall" => Ok(Self::Quit),
            _ => Err(ExError::Unknown(name.to_string())),
        }
    }
}
