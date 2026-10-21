//! What the app counts about itself, for `/metrics`.
//!
//! Counting happens in `update` from what passes through it (events,
//! commands) and from what the runtime reports (each frame's drawing
//! time), so the model stays the only state and `update` stays pure.

use std::collections::BTreeMap;
use std::time::Duration;

use gc_domain::DomainEvent;

/// Counters and frame times since the app started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metrics {
    /// Domain events applied, by kind.
    pub events: BTreeMap<&'static str, u64>,
    /// Commands sent to connectors.
    pub commands: u64,
    /// Frames drawn.
    pub frames: u64,
    /// Time spent drawing, all frames together.
    pub drawing: Duration,
    /// The slowest frame.
    pub slowest: Duration,
    /// The latest frame.
    pub latest: Duration,
}

impl Metrics {
    /// Counts `event` by its kind.
    pub(crate) fn event(&mut self, event: &DomainEvent) {
        *self.events.entry(kind(event)).or_default() += 1;
    }

    /// Counts a frame that took `took` to draw.
    pub(crate) fn frame(&mut self, took: Duration) {
        self.frames += 1;
        self.drawing += took;
        self.slowest = self.slowest.max(took);
        self.latest = took;
    }

    /// The mean frame time, or zero before the first frame.
    pub fn mean_frame(&self) -> Duration {
        u32::try_from(self.frames)
            .ok()
            .filter(|n| *n > 0)
            .map_or(Duration::ZERO, |n| self.drawing / n)
    }
}

/// A domain event's kind, as `/metrics` counts it.
fn kind(event: &DomainEvent) -> &'static str {
    match event {
        DomainEvent::Snapshot(_) => "snapshot",
        DomainEvent::HostUpserted { .. } => "host",
        DomainEvent::ProjectUpserted { .. } => "project",
        DomainEvent::GroupUpserted { .. } => "group",
        DomainEvent::Signal { .. } => "signal",
        DomainEvent::Page { .. } => "page",
        DomainEvent::MemberUpserted { .. } => "member",
        DomainEvent::MemberInferred { .. } => "inferred",
        DomainEvent::Typing { .. } => "typing",
        DomainEvent::Joined { .. } => "joined",
        DomainEvent::PresenceChanged { .. } => "presence",
        DomainEvent::Posted(_) => "posted",
        DomainEvent::PermissionResolved { .. } => "decided",
        DomainEvent::PermissionWithdrawn { .. } => "withdrawn",
        DomainEvent::ToolFinished { .. } => "tool output",
        DomainEvent::Read { .. } => "read",
        DomainEvent::Asked(_) => "asked",
        DomainEvent::Answered { .. } => "answered",
        DomainEvent::RuntimeChanged { .. } => "runtime",
        DomainEvent::TaskChanged { .. } => "task",
        DomainEvent::ProcessesChanged { .. } => "processes",
        DomainEvent::WorktreesChanged { .. } => "worktrees",
        DomainEvent::SpendChanged { .. } => "spend",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_their_mean_slowest_and_latest() {
        let mut m = Metrics::default();
        assert_eq!(m.mean_frame(), Duration::ZERO);
        for ms in [2, 6, 1] {
            m.frame(Duration::from_millis(ms));
        }
        assert_eq!(m.frames, 3);
        assert_eq!(m.mean_frame(), Duration::from_millis(3));
        assert_eq!(m.slowest, Duration::from_millis(6));
        assert_eq!(m.latest, Duration::from_millis(1));
    }
}
