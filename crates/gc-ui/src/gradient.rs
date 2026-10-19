//! Horizontal color gradients as lipgloss draws them: one color per
//! grapheme, blended in CIELAB.

use palette::white_point::D65;
use palette::{Clamp, IntoColor, Lab, Mix, Okhsl, Srgb};
use ratatui::style::{Color, Style};
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;

/// `steps` colors from `from` to `to`, evenly spaced in CIELAB (D65) and
/// clamped back into sRGB, like `lipgloss.Blend1D` with two stops.
///
/// Asking for two steps or fewer returns the stops themselves.
///
/// ```
/// use gc_ui::gradient::blend;
/// use ratatui::style::Color;
///
/// let ramp = blend(29, Color::Rgb(0xFF, 0x60, 0xFF), Color::Rgb(0x6B, 0x50, 0xFF));
/// assert_eq!(ramp.len(), 29);
/// // The midpoint in CIELAB is a little lighter and pinker than RGB's #b558ff.
/// assert_eq!(ramp[14], Color::Rgb(0xBE, 0x58, 0xFF));
/// ```
///
/// # Panics
///
/// When a stop is not an RGB color.
pub fn blend(steps: usize, from: Color, to: Color) -> Vec<Color> {
    if steps <= 2 {
        return [from, to].into_iter().take(steps).collect();
    }
    let (a, b) = (lab(from), lab(to));
    (0..steps)
        .map(|i| {
            let mixed: Srgb<f64> = a.mix(b, i as f64 / (steps - 1) as f64).into_color();
            to_color(mixed.clamp())
        })
        .collect()
}

/// `text` as one span per grapheme, colored along the gradient.
pub fn spans(text: &str, from: Color, to: Color) -> Vec<Span<'static>> {
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    graphemes
        .iter()
        .zip(blend(graphemes.len(), from, to))
        .map(|(g, c)| Span::styled(g.to_string(), Style::new().fg(c)))
        .collect()
}

/// Two colors to blend from and to, the same every time for `name` and
/// most likely different for another: a project's own, for its
/// wordmark. Bright and saturated, like the theme's pair, a sixth of the
/// way round the hue circle apart.
///
/// ```
/// use gc_ui::gradient::pair;
///
/// assert_eq!(pair("airshell"), pair("airshell"));
/// assert_ne!(pair("airshell"), pair("claude-mesh"));
/// ```
pub fn pair(name: &str) -> (Color, Color) {
    // FNV-1a: stable across runs and builds, unlike std's hasher.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let hue = (hash % 360) as f64;
    let color = |hue: f64| {
        let rgb: Srgb<f64> = Okhsl::new(hue, 0.95, 0.68).into_color();
        to_color(rgb.clamp())
    };
    (color(hue), color(hue - 60.0))
}

/// CIELAB with the D65 white point in f64, as go-colorful computes it.
type Lab64 = Lab<D65, f64>;

fn lab(c: Color) -> Lab64 {
    let Color::Rgb(r, g, b) = c else {
        panic!("gradient stops must be RGB colors, got {c:?}");
    };
    Srgb::new(r, g, b).into_format::<f64>().into_color()
}

/// Rounds the way lipgloss ends up doing it: go-colorful widens to 16 bits
/// (`v * 65535 + 0.5`) and the terminal gets the top 8.
fn to_color(c: Srgb<f64>) -> Color {
    let channel = |v: f64| ((v * 65535.0 + 0.5) as u32 >> 8) as u8;
    Color::Rgb(channel(c.red), channel(c.green), channel(c.blue))
}
