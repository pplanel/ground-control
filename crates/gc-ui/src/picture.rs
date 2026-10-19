//! Pictures, such as a project's logo, drawn in the terminal's own
//! graphics where it has them (kitty's, iTerm2's or sixel), else in
//! colored half blocks, which every terminal draws.
//!
//! [`Graphics`] says how this terminal draws pictures; the runtime finds
//! out by asking it, and until then (and in tests) it is half blocks.
//! A [`Picture`] is one made for that terminal at one size, ready to
//! draw: making one encodes it, so the app makes each once and keeps it.
//!
//! Kitty's graphics send a picture once, the first time it is drawn, and
//! then only refer to it. A terminal that didn't show it then, such as a
//! tmux pane out of sight, has nothing to refer to: such pictures are
//! made again when the terminal has focus back
//! ([`Graphics::sends_once`]).
//!
//! ```
//! use gc_domain::project::Logo;
//! use gc_ui::picture::Graphics;
//! use ratatui::buffer::Buffer;
//! use ratatui::layout::{Rect, Size};
//! use ratatui::widgets::Widget;
//!
//! let red = Logo::new(1, 1, vec![255, 0, 0, 255]).expect("a pixel");
//! let picture = Graphics::default()
//!     .picture(&red, Size::new(2, 1))
//!     .expect("a picture");
//! assert_eq!(picture.size(), Size::new(2, 1));
//! let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
//! (&picture).render(buf.area, &mut buf);
//! assert_eq!(buf[(0, 0)].fg, ratatui::style::Color::Rgb(255, 0, 0));
//! ```

use std::sync::Arc;

use gc_domain::project::Logo;
use image::imageops::FilterType;
use image::{DynamicImage, Rgba, RgbaImage};
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::Color;
use ratatui::widgets::Widget;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::protocol::halfblocks::Halfblocks;
use ratatui_image::{FontSize, Image, Resize};

/// A cell's size in pixels when the terminal didn't say: about a font's
/// shape, which is all half blocks need.
const CELL: FontSize = FontSize::new(10, 20);

/// How this terminal draws pictures: the graphics it speaks, if any, its
/// cells' size in pixels, and the background pictures are laid on.
#[derive(Debug, Clone)]
pub struct Graphics {
    /// What the terminal answered; `None` for half blocks.
    picker: Option<Picker>,
    background: Rgba<u8>,
}

/// Half blocks on black.
impl Default for Graphics {
    fn default() -> Self {
        Self {
            picker: None,
            background: Rgba([0, 0, 0, 255]),
        }
    }
}

impl Graphics {
    /// What `picker` found the terminal draws, pictures laid on
    /// `background` (an RGB color; others are black).
    pub fn new(picker: Picker, background: Color) -> Self {
        Self {
            picker: (picker.protocol_type() != ProtocolType::Halfblocks).then_some(picker),
            ..Self::default()
        }
        .on(background)
    }

    /// The same, pictures laid on `background`, so that what is
    /// transparent in them shows the screen's color, in half blocks too.
    pub fn on(mut self, background: Color) -> Self {
        if let Color::Rgb(r, g, b) = background {
            self.background = Rgba([r, g, b, 255]);
        }
        self
    }

    /// Whether pictures are sent to the terminal only once, as kitty's
    /// are, and must be made again for a terminal that may have missed
    /// them.
    pub fn sends_once(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(|p| p.protocol_type() == ProtocolType::Kitty)
    }

    /// `logo` as large as fits in `most` cells, its shape kept; `None`
    /// when it would take no cell or can't be encoded.
    pub fn picture(&self, logo: &Logo, most: Size) -> Option<Picture> {
        let image = self.laid_on_background(logo)?;
        let font = self.picker.as_ref().map_or(CELL, Picker::font_size);
        let resize = Resize::Scale(Some(FilterType::Triangle));
        let cells = resize.size_for(&image, font, most);
        if cells.width == 0 || cells.height == 0 {
            return None;
        }
        let image = resize.resize(&image, font, cells, Some(self.background));
        let protocol = match &self.picker {
            Some(picker) => picker.new_protocol(image, cells, Resize::Fit(None)),
            None => Halfblocks::new(image, cells).map(Protocol::Halfblocks),
        };
        protocol.ok().map(|p| Picture(Arc::new(p)))
    }

    /// `logo`'s pixels over the background, opaque.
    fn laid_on_background(&self, logo: &Logo) -> Option<DynamicImage> {
        let [br, bg, bb, _] = self.background.0;
        let pixels = logo
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = u16::from(p[3]);
                let over = |c: u8, under: u8| {
                    ((u16::from(c) * a + u16::from(under) * (255 - a) + 127) / 255) as u8
                };
                [over(p[0], br), over(p[1], bg), over(p[2], bb), 255]
            })
            .collect();
        RgbaImage::from_raw(logo.width(), logo.height(), pixels).map(DynamicImage::ImageRgba8)
    }
}

/// A picture made for this terminal at one size, ready to draw. Cheap to
/// clone; two are equal only if they are the same one.
#[derive(Clone)]
pub struct Picture(Arc<Protocol>);

impl Picture {
    /// The cells it takes.
    pub fn size(&self) -> Size {
        self.0.size()
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Picture {}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let size = self.size();
        write!(f, "Picture({}x{})", size.width, size.height)
    }
}

/// Draws it from the top left of the area, what doesn't fit cut.
impl Widget for &Picture {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Image::new(&self.0).allow_clipping(true).render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logo(width: u32, height: u32, pixel: [u8; 4]) -> Logo {
        let rgba = pixel.repeat((width * height) as usize);
        Logo::new(width, height, rgba).expect("pixels")
    }

    #[test]
    fn a_picture_keeps_its_shape_in_the_cells_it_may_take() {
        let graphics = Graphics::default();
        let square = graphics.picture(&logo(64, 64, [9; 4]), Size::new(32, 8));
        assert_eq!(square.map(|p| p.size()), Some(Size::new(16, 8)));
        let banner = graphics.picture(&logo(400, 100, [9; 4]), Size::new(32, 8));
        assert_eq!(banner.map(|p| p.size()), Some(Size::new(32, 4)));
        let icon = graphics.picture(&logo(64, 64, [9; 4]), Size::new(2, 1));
        assert_eq!(icon.map(|p| p.size()), Some(Size::new(2, 1)));
    }

    #[test]
    fn what_is_transparent_shows_the_background() {
        let graphics = Graphics::default().on(Color::Rgb(0x20, 0x1F, 0x26));
        let clear = graphics
            .picture(&logo(2, 2, [255, 255, 255, 0]), Size::new(1, 1))
            .expect("a picture");
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        (&clear).render(buf.area, &mut buf);
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(0x20, 0x1F, 0x26));
    }

    #[test]
    fn half_blocks_are_drawn_again_and_need_no_resending() {
        assert!(!Graphics::default().sends_once());
    }
}
