//! Motion: short transitions, and the switch that turns them off.
//!
//! Effects (from tachyonfx) run over what was just drawn, so widgets know
//! nothing about them. The runtime starts one when something worth easing
//! happens, such as changing screens, and keeps drawing frames only while
//! one runs. With motion off (`--reduced-motion`), nothing ever runs.

use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use tachyonfx::{Effect, Interpolation, fx};

use crate::theme::Theme;

/// How long a screen takes to fade in.
const SCREEN_IN_MS: u32 = 220;

/// The transitions running, if motion is on.
pub struct Motion {
    enabled: bool,
    effect: Option<Effect>,
}

impl std::fmt::Debug for Motion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Motion")
            .field("enabled", &self.enabled)
            .field("running", &self.running())
            .finish()
    }
}

impl Motion {
    /// Motion, on or off.
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            effect: None,
        }
    }

    /// A new screen came up: it fades in from the background.
    pub fn screen_changed(&mut self, theme: &Theme) {
        if self.enabled {
            let timer = (SCREEN_IN_MS, Interpolation::QuadOut);
            self.effect = Some(fx::fade_from(theme.background, theme.background, timer));
        }
    }

    /// Whether a transition is running, so frames keep coming.
    pub fn running(&self) -> bool {
        self.effect.as_ref().is_some_and(Effect::running)
    }

    /// Runs the transition over what was just drawn in `area` of `buf`,
    /// `elapsed` since the last frame.
    pub fn apply(&mut self, elapsed: Duration, buf: &mut Buffer, area: Rect) {
        if let Some(effect) = &mut self.effect {
            effect.process(elapsed.into(), buf, area);
            if effect.done() {
                self.effect = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_fades_in_and_then_stops() {
        let theme = Theme::default();
        let mut motion = Motion::new(true);
        motion.screen_changed(&theme);
        assert!(motion.running());
        let area = Rect::new(0, 0, 4, 1);
        let mut buf = Buffer::empty(area);
        motion.apply(Duration::from_millis(100), &mut buf, area);
        assert!(motion.running(), "still easing at 100 ms");
        motion.apply(Duration::from_millis(200), &mut buf, area);
        assert!(!motion.running(), "done after 220 ms");
    }

    #[test]
    fn with_motion_off_nothing_runs() {
        let mut motion = Motion::new(false);
        motion.screen_changed(&Theme::default());
        assert!(!motion.running());
    }
}
