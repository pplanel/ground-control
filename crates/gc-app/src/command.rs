//! Commands, typed in the command bar after `/`.

use thiserror::Error;

/// A command from the bar, written as `/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommand {
    /// `/q`, `/quit`: leave Ground Control.
    Quit,
}

/// Why a command line didn't parse.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CommandError {
    /// The line named no command Ground Control knows.
    #[error("not a command: {0}")]
    Unknown(String),
}

impl SlashCommand {
    /// The commands as help lists them: how to type each, and what it does.
    pub const HELP: &[(&str, &str)] = &[("/quit", "quit")];

    /// Parses a command, without its leading `/`.
    ///
    /// ```
    /// use gc_app::{SlashCommand, CommandError};
    ///
    /// assert_eq!(SlashCommand::parse("q"), Ok(SlashCommand::Quit));
    /// assert_eq!(SlashCommand::parse("  quit "), Ok(SlashCommand::Quit));
    /// assert_eq!(SlashCommand::parse("frobnicate"), Err(CommandError::Unknown("frobnicate".into())));
    /// ```
    pub fn parse(line: &str) -> Result<Self, CommandError> {
        let name = line.split_whitespace().next().unwrap_or_default();
        match name {
            "q" | "quit" | "qa" | "qall" => Ok(Self::Quit),
            _ => Err(CommandError::Unknown(name.to_string())),
        }
    }
}
