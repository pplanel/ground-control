//! Buttons: actions as one-line pills, stacked a blank line apart.
//!
//! A pill has half-block ends, its icon, its label and its key:
//!
//! ```text
//! ▸ ▐ ↻ Re-run CI       gar ▌
//!
//!   ▐ ▶ Run a workflow  gaR ▌
//! ```
//!
//! The lit one sits on the brand gradient, blended in CIELAB as the
//! wordmark is: the focused button when the buttons have focus, the
//! primary one otherwise. The rest sit on a subtle background, their
//! label in the gradient instead. The focused one is also marked `▸` in
//! the gutter, so focus reads without colour. Every pill is as wide as
//! the widest needs, so they line up; when the area is narrower, labels
//! are cut first, then keys go.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::Widget;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::gradient;
use crate::text::truncate;
use crate::theme::Theme;

/// The left end of a pill: its right half lit.
const LEFT_CAP: &str = "▐";
/// The right end of a pill: its left half lit.
const RIGHT_CAP: &str = "▌";
/// Before the focused button.
const MARKER: &str = "▸";
/// The columns kept for the marker, whether it shows or not, so pills
/// don't move as focus comes and goes.
const GUTTER: u16 = 2;
/// The fewest columns of a label worth keeping a key for; below it the
/// key goes, and the label gets its room.
const SHORTEST_LABEL: usize = 3;

/// One button, as the app hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    /// What it does, such as `Re-run CI`.
    pub label: String,
    /// The keys that run it, such as `gar`, if any.
    pub key: Option<String>,
    /// Its glyph, already picked from the icon set, if any.
    pub icon: Option<&'static str>,
    /// Whether it is the main action, lit while no button has focus.
    pub primary: bool,
    /// Whether it has focus, which lights it and marks it.
    pub focused: bool,
}

/// Buttons stacked a blank line apart, by the rules in the module docs.
#[derive(Debug, Clone, Copy)]
pub struct Buttons<'a> {
    buttons: &'a [Button],
    theme: &'a Theme,
}

impl<'a> Buttons<'a> {
    /// `buttons` in `theme`.
    pub fn new(buttons: &'a [Button], theme: &'a Theme) -> Self {
        Self { buttons, theme }
    }

    /// The rows `count` buttons take: one each, a blank one between.
    ///
    /// ```
    /// use gc_ui::buttons::Buttons;
    ///
    /// assert_eq!(Buttons::height(3), 5);
    /// assert_eq!(Buttons::height(0), 0);
    /// ```
    pub fn height(count: usize) -> u16 {
        u16::try_from((count * 2).saturating_sub(1)).unwrap_or(u16::MAX)
    }
}

/// What a cell of a pill holds, which picks how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Padding.
    Space,
    /// The icon.
    Icon,
    /// The label.
    Label,
    /// The key.
    Key,
}

/// The inside of a pill (between its ends) `width` columns wide, as
/// pieces of text and what each is: the label cut to fit, and the key
/// left out when even a cut label wouldn't leave it room.
fn inside(button: &Button, width: usize) -> Vec<(String, Part)> {
    let mut head = vec![(" ".to_string(), Part::Space)];
    if let Some(icon) = button.icon {
        head.push((icon.to_string(), Part::Icon));
        head.push((" ".to_string(), Part::Space));
    }
    let head_width: usize = head.iter().map(|(t, _)| t.width()).sum();
    let label_width = button.label.width();
    // Two columns between the label and the key, one after the key.
    let keyed = button.key.as_ref().and_then(|key| {
        let room = width.checked_sub(head_width + 2 + key.width() + 1)?;
        (room >= label_width.min(SHORTEST_LABEL)).then_some((key, room))
    });
    let (label, tail) = match keyed {
        Some((key, room)) => (cut(&button.label, room), vec![(key.clone(), Part::Key)]),
        None => {
            let room = width.saturating_sub(head_width + 1);
            (cut(&button.label, room), Vec::new())
        }
    };
    let tail_width: usize = tail.iter().map(|(t, _): &(String, Part)| t.width()).sum();
    let pad = width.saturating_sub(head_width + label.width() + tail_width + 1);
    let mut pieces = head;
    pieces.push((label, Part::Label));
    pieces.push((" ".repeat(pad), Part::Space));
    pieces.extend(tail);
    pieces.push((" ".to_string(), Part::Space));
    pieces
}

/// `label` cut to `width` columns, with no space left before its `…`.
fn cut(label: &str, width: usize) -> String {
    let cut = truncate(label, width);
    match cut.strip_suffix('…') {
        Some(head) if cut != label => format!("{}…", head.trim_end()),
        _ => cut,
    }
}

/// How wide `button`'s pill would like to be, ends included.
fn natural(button: &Button) -> usize {
    let icon = button.icon.map_or(0, |i| i.width() + 1);
    let key = button.key.as_ref().map_or(0, |k| 2 + k.width());
    2 + 1 + icon + button.label.width() + key + 1
}

impl Buttons<'_> {
    /// Draws `button`'s pill `width` columns wide at `x`, `y`, lit or not.
    fn pill(&self, button: &Button, lit: bool, (x, y, width): (u16, u16, u16), buf: &mut Buffer) {
        let theme = self.theme;
        let width_cols = usize::from(width);
        let ramp = gradient::blend(width_cols, theme.secondary, theme.primary);
        let along = |i: usize| ramp.get(i).copied().unwrap_or(theme.primary);
        let ends = |i: usize| if lit { along(i) } else { theme.selection };
        buf.set_string(x, y, LEFT_CAP, Style::new().fg(ends(0)));
        let pieces = inside(button, width_cols.saturating_sub(2));
        let label_graphemes = pieces
            .iter()
            .find(|(_, part)| *part == Part::Label)
            .map_or(0, |(label, _)| label.graphemes(true).count());
        let label_ramp = gradient::blend(label_graphemes, theme.secondary, theme.primary);
        let mut column = 1;
        let mut in_label = 0;
        for (text, part) in &pieces {
            for grapheme in text.graphemes(true) {
                let background = if lit { along(column) } else { theme.selection };
                let foreground = match (lit, part) {
                    (true, Part::Key) => theme.hint,
                    (true, _) => theme.text_strong,
                    (false, Part::Icon) => theme.secondary,
                    (false, Part::Label) => label_ramp.get(in_label).copied().unwrap_or(theme.text),
                    (false, Part::Key | Part::Space) => theme.text_subtle,
                };
                let mut style = Style::new().fg(foreground).bg(background);
                if *part == Part::Label {
                    in_label += 1;
                    if lit {
                        style = style.add_modifier(Modifier::BOLD);
                    }
                }
                let at = x + u16::try_from(column).unwrap_or(u16::MAX);
                buf.set_string(at, y, grapheme, style);
                column += grapheme.width().max(1);
            }
        }
        let last = width_cols - 1;
        let at = x + u16::try_from(last).unwrap_or(u16::MAX);
        buf.set_string(at, y, RIGHT_CAP, Style::new().fg(ends(last)));
    }
}

impl Widget for Buttons<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let room = area.width.saturating_sub(GUTTER);
        let widest = self.buttons.iter().map(natural).max().unwrap_or(0);
        let width = room.min(u16::try_from(widest).unwrap_or(u16::MAX));
        // Two ends and a column between them, or nothing.
        if width < 3 {
            return;
        }
        let any_focused = self.buttons.iter().any(|b| b.focused);
        for (i, button) in self.buttons.iter().enumerate() {
            let Some(y) = u16::try_from(i * 2)
                .ok()
                .filter(|dy| *dy < area.height)
                .map(|dy| area.y + dy)
            else {
                break;
            };
            if button.focused {
                buf.set_string(area.x, y, MARKER, Style::new().fg(self.theme.secondary));
            }
            let lit = button.focused || (button.primary && !any_focused);
            self.pill(button, lit, (area.x + GUTTER, y, width), buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(label: &str, key: &str, icon: &'static str) -> Button {
        Button {
            label: label.into(),
            key: Some(key.into()),
            icon: Some(icon),
            primary: false,
            focused: false,
        }
    }

    fn github() -> Vec<Button> {
        vec![
            Button {
                primary: true,
                ..button("Re-run CI", "gar", "↻")
            },
            button("Run a workflow", "gaR", "▶"),
        ]
    }

    /// `buttons` drawn `width` columns wide, as text and as the buffer.
    fn drawn(buttons: &[Button], width: u16) -> (Vec<String>, Buffer) {
        let theme = Theme::default();
        let height = Buttons::height(buttons.len());
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        Buttons::new(buttons, &theme).render(buf.area, &mut buf);
        let lines = (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        (lines, buf)
    }

    #[test]
    fn pills_are_as_wide_as_the_widest_and_line_up() {
        let (lines, _) = drawn(&github(), 40);
        assert_eq!(
            lines,
            [
                "  ▐ ↻ Re-run CI       gar ▌",
                "",
                "  ▐ ▶ Run a workflow  gaR ▌",
            ]
        );
    }

    #[test]
    fn a_narrow_area_cuts_labels_first_then_drops_keys() {
        let (lines, _) = drawn(&github(), 20);
        assert_eq!(lines, ["  ▐ ↻ Re-run…  gar ▌", "", "  ▐ ▶ Run a…   gaR ▌"]);
        let (lines, _) = drawn(&github(), 13);
        assert_eq!(
            lines,
            ["  ▐ ↻ Re-r… ▌", "", "  ▐ ▶ Run…  ▌"],
            "no room for a key beside three columns of label"
        );
        let (lines, _) = drawn(&github(), 4);
        assert_eq!(lines, ["", "", ""], "too narrow for a pill");
    }

    #[test]
    fn the_primary_one_is_lit_and_the_rest_are_subtle() {
        let theme = Theme::default();
        let (_, buf) = drawn(&github(), 40);
        let ramp = gradient::blend(25, theme.secondary, theme.primary);
        assert_eq!(buf[(3, 0)].bg, ramp[1]);
        assert_eq!(
            buf[(2, 0)].fg,
            ramp[0],
            "its end takes the gradient's start"
        );
        assert_eq!(
            buf[(26, 0)].fg,
            ramp[24],
            "and its other end the gradient's end"
        );
        assert_eq!(buf[(3, 2)].bg, theme.selection);
        assert_eq!(buf[(2, 2)].fg, theme.selection);
        assert_eq!(
            buf[(6, 2)].fg,
            theme.secondary,
            "its label starts the gradient"
        );
    }

    #[test]
    fn the_focused_one_takes_the_gradient_and_the_marker() {
        let theme = Theme::default();
        let mut buttons = github();
        buttons[1].focused = true;
        let (lines, buf) = drawn(&buttons, 40);
        assert_eq!(lines[2], "▸ ▐ ▶ Run a workflow  gaR ▌");
        assert!(lines[0].starts_with("  ▐"), "no marker on the other");
        assert_eq!(buf[(3, 0)].bg, theme.selection, "the primary one dims");
        assert_ne!(buf[(3, 2)].bg, theme.selection);
        assert!(buf[(6, 2)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn without_an_icon_or_a_key_a_pill_is_its_label() {
        let plain = [Button {
            label: "Open".into(),
            key: None,
            icon: None,
            primary: false,
            focused: false,
        }];
        let (lines, _) = drawn(&plain, 30);
        assert_eq!(lines, ["  ▐ Open ▌"]);
    }
}
