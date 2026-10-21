//! Agents talking among themselves in a project's room until a problem is
//! solved: what each of them hears of the others, and when they stop.
//!
//! In a project's room every agent hears you, and, through Matrix, what
//! the agents on the other Macs say there; each answers in the room, so
//! the others hear it in turn. Three rules keep that from running away:
//!
//! - an agent with nothing to add answers [`PASS`], and that line is
//!   dropped, so agreeing doesn't set everyone off again;
//! - an agent that sees the problem solved ends with [`RESOLVED`] and a
//!   summary, and the others stop hearing each other;
//! - after [`Turns::max`] lines by agents with none of yours between
//!   (the `matrix.max_turns` setting), they stop hearing each other too.
//!
//! Whatever stopped them, your next line in the room starts them again.
//! Every Ground Control counts the same lines of the same room, so they
//! stop together.

use std::collections::HashMap;

use gc_domain::id::ProjectId;

/// What an agent answers when it has nothing to add.
pub const PASS: &str = "[pass]";

/// What an agent ends with when the problem is solved.
pub const RESOLVED: &str = "[resolvido]";

/// Whether `text` is an agent passing: [`PASS`], alone.
///
/// ```
/// use gc_backend::council::passes;
///
/// assert!(passes(" [PASS]\n"));
/// assert!(!passes("[pass] but one thing"));
/// ```
pub fn passes(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case(PASS)
}

/// Whether `text` says the problem is solved: it has [`RESOLVED`].
///
/// ```
/// use gc_backend::council::resolves;
///
/// assert!(resolves("Fechado: era o DNS. [Resolvido]"));
/// assert!(!resolves("quase resolvido"));
/// ```
pub fn resolves(text: &str) -> bool {
    text.to_lowercase().contains(RESOLVED)
}

/// What an agent hears of `text`, said by the agent `from` in `project`'s
/// room: who said it and where, then the rules.
///
/// ```
/// use gc_backend::council::heard;
/// use gc_domain::id::ProjectId;
///
/// let line = heard("Thufir", &ProjectId::new("ground-control"), "é o DNS");
/// assert!(line.starts_with("Thufir, in the ground-control room: é o DNS"));
/// assert!(line.contains("[pass]") && line.contains("[resolvido]"));
/// ```
pub fn heard(from: &str, project: &ProjectId, text: &str) -> String {
    format!(
        "{from}, in the {project} room: {text}\n\n(Another agent said this in the room, where \
         Pedro and the other agents read it too: what you say goes to all of them. If you have \
         nothing to add, answer {PASS} alone. When the problem is solved, end with {RESOLVED} \
         and a short summary.)"
    )
}

/// What to do with an agent's line in a room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hear {
    /// The other agents hear it.
    Deliver,
    /// Nobody hears it: they stopped, and wait for you.
    Quiet,
    /// Nobody hears it, and they stop here, for this reason.
    Stop(Stopped),
}

/// Why agents stopped hearing each other in a room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// An agent said the problem is solved.
    Resolved,
    /// They said [`Turns::max`] lines with none of yours between.
    Paused,
}

impl Stopped {
    /// What the room says about it.
    pub fn says(self, max: u32) -> String {
        match self {
            Self::Resolved => "An agent marked it resolved: they wait for you now.".into(),
            Self::Paused => {
                format!("{max} lines by agents without one of yours: they wait for you now.")
            }
        }
    }
}

/// Lines by agents since your last one, per room.
#[derive(Debug, Clone)]
pub struct Turns {
    max: u32,
    rooms: HashMap<ProjectId, Room>,
}

/// A room's count.
#[derive(Debug, Clone, Copy, Default)]
struct Room {
    lines: u32,
    stopped: bool,
}

impl Turns {
    /// Up to `max` lines by agents between yours (at least one).
    pub fn new(max: u32) -> Self {
        Self {
            max: max.max(1),
            rooms: HashMap::new(),
        }
    }

    /// How many lines by agents between yours.
    pub fn max(&self) -> u32 {
        self.max
    }

    /// You wrote in `project`'s room: the agents may talk again.
    pub fn yours(&mut self, project: &ProjectId) {
        self.rooms.remove(project);
    }

    /// An agent said `text` in `project`'s room: whether the others hear
    /// it.
    ///
    /// ```
    /// use gc_backend::council::{Hear, Stopped, Turns};
    /// use gc_domain::id::ProjectId;
    ///
    /// let gc = ProjectId::new("ground-control");
    /// let mut turns = Turns::new(2);
    /// assert_eq!(turns.agent(&gc, "acho que é o DNS"), Hear::Deliver);
    /// assert_eq!(turns.agent(&gc, "não, é o cert"), Hear::Stop(Stopped::Paused));
    /// assert_eq!(turns.agent(&gc, "mas…"), Hear::Quiet);
    /// turns.yours(&gc);
    /// assert_eq!(turns.agent(&gc, "era o cert. [resolvido]"), Hear::Stop(Stopped::Resolved));
    /// ```
    pub fn agent(&mut self, project: &ProjectId, text: &str) -> Hear {
        let room = self.rooms.entry(project.clone()).or_default();
        if room.stopped {
            return Hear::Quiet;
        }
        room.lines += 1;
        if resolves(text) {
            room.stopped = true;
            Hear::Stop(Stopped::Resolved)
        } else if room.lines >= self.max {
            room.stopped = true;
            Hear::Stop(Stopped::Paused)
        } else {
            Hear::Deliver
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_room_counts_its_own_lines() {
        let (a, b) = (ProjectId::new("a"), ProjectId::new("b"));
        let mut turns = Turns::new(2);
        assert_eq!(turns.agent(&a, "1"), Hear::Deliver);
        assert_eq!(turns.agent(&b, "1"), Hear::Deliver, "b has its own count");
        assert_eq!(turns.agent(&a, "2"), Hear::Stop(Stopped::Paused));
        assert_eq!(turns.agent(&b, "2"), Hear::Stop(Stopped::Paused));
    }

    #[test]
    fn a_max_of_zero_is_one() {
        let gc = ProjectId::new("gc");
        let mut turns = Turns::new(0);
        assert_eq!(turns.max(), 1);
        assert_eq!(turns.agent(&gc, "x"), Hear::Stop(Stopped::Paused));
    }
}
