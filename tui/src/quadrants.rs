//! Images drawn with quadrant block characters, for terminals without a
//! graphics protocol (VTE terminals such as Ptyxis and GNOME Terminal have
//! none enabled). Each cell shows 2×2 pixels in two colours: twice the
//! horizontal detail of half blocks.

use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::Color;

/// Glyph for each set of foreground pixels: bit 0 top-left, 1 top-right,
/// 2 bottom-left, 3 bottom-right.
const GLYPHS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

#[derive(Clone, Copy, Debug)]
struct Quad {
    ch: char,
    fg: Color,
    bg: Color,
}

/// An image already converted to cells.
#[derive(Clone, Debug)]
pub struct Quadrants {
    size: Size,
    cells: Vec<Quad>,
}

/// How many cells an `iw`×`ih` image takes when fitted into `area`, keeping
/// its aspect for cells of `cell` pixels (width, height).
pub fn fit(iw: u32, ih: u32, area: Size, cell: (u16, u16)) -> Size {
    let (cw, ch) = (f64::from(cell.0.max(1)), f64::from(cell.1.max(1)));
    let (iw, ih) = (f64::from(iw.max(1)), f64::from(ih.max(1)));
    let scale = (f64::from(area.width) * cw / iw).min(f64::from(area.height) * ch / ih);
    let w = ((iw * scale / cw).round() as u16).clamp(1, area.width.max(1));
    let h = ((ih * scale / ch).round() as u16).clamp(1, area.height.max(1));
    Size::new(w, h)
}

impl Quadrants {
    /// Converts `image` to a grid of `size` cells.
    pub fn new(image: &DynamicImage, size: Size) -> Quadrants {
        let (w, h) = (u32::from(size.width.max(1)), u32::from(size.height.max(1)));
        let rgb = image
            .resize_exact(w * 2, h * 2, FilterType::Lanczos3)
            .to_rgb8();
        let cells = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| cell(&rgb, x, y))
            .collect();
        Quadrants { size, cells }
    }

    /// Draws the grid centred in `area`.
    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        let dx = area.width.saturating_sub(self.size.width) / 2;
        let dy = area.height.saturating_sub(self.size.height) / 2;
        for (i, q) in self.cells.iter().enumerate() {
            let x = (i % usize::from(self.size.width)) as u16;
            let y = (i / usize::from(self.size.width)) as u16;
            if x >= area.width || y >= area.height {
                continue;
            }
            if let Some(c) = buf.cell_mut((area.x + dx + x, area.y + dy + y)) {
                c.set_char(q.ch).set_fg(q.fg).set_bg(q.bg);
            }
        }
    }
}

/// The glyph and colours that best reproduce the 2×2 pixels of cell
/// (`cx`, `cy`): the split into two groups with the least squared error.
fn cell(img: &RgbImage, cx: u32, cy: u32) -> Quad {
    let px = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
        let p = img.get_pixel(cx * 2 + dx, cy * 2 + dy);
        [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
    });
    let mut best = (f32::MAX, 0, [0.0; 3], [0.0; 3]);
    for mask in 0..15usize {
        let (fg, bg, err) = split(&px, mask);
        if err < best.0 {
            best = (err, mask, fg, bg);
        }
    }
    Quad {
        ch: GLYPHS[best.1],
        fg: rgb(best.2),
        bg: rgb(best.3),
    }
}

/// Mean colours of the pixels in and out of `mask`, and the squared error
/// of painting the block with them.
fn split(px: &[[f32; 3]; 4], mask: usize) -> ([f32; 3], [f32; 3], f32) {
    let mut sum = [[0.0f32; 3]; 2];
    let mut n = [0.0f32; 2];
    for (i, p) in px.iter().enumerate() {
        let side = (mask >> i) & 1;
        n[side] += 1.0;
        for c in 0..3 {
            sum[side][c] += p[c];
        }
    }
    let mean = |s: usize| sum[s].map(|v| if n[s] == 0.0 { 0.0 } else { v / n[s] });
    let (bg, fg) = (mean(0), mean(1));
    let err = px
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let m = if (mask >> i) & 1 == 1 { fg } else { bg };
            (0..3).map(|c| (p[c] - m[c]).powi(2)).sum::<f32>()
        })
        .sum();
    (fg, bg, err)
}

fn rgb(c: [f32; 3]) -> Color {
    Color::Rgb(c[0].round() as u8, c[1].round() as u8, c[2].round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| Rgb(f(x, y))))
    }

    fn only_cell(img: &DynamicImage) -> Quad {
        Quadrants::new(img, Size::new(1, 1)).cells[0]
    }

    #[test]
    fn a_vertical_edge_is_a_left_half_block() {
        let q = only_cell(&image(2, 2, |x, _| if x == 0 { [255; 3] } else { [0; 3] }));
        assert_eq!(q.ch, '▌');
        assert_eq!(
            (q.fg, q.bg),
            (Color::Rgb(255, 255, 255), Color::Rgb(0, 0, 0))
        );
    }

    #[test]
    fn one_corner_pixel_is_a_quadrant_or_its_complement() {
        let red = Color::Rgb(200, 0, 0);
        let q = only_cell(&image(
            2,
            2,
            |x, y| if x + y == 2 { [200, 0, 0] } else { [0; 3] },
        ));
        // Same picture two ways: the red corner alone, or everything else.
        assert!(
            (q.ch == '▗' && q.fg == red) || (q.ch == '▛' && q.bg == red),
            "{q:?}"
        );
    }

    #[test]
    fn a_flat_colour_is_a_blank_cell_on_that_background() {
        let q = only_cell(&image(8, 8, |_, _| [10, 20, 30]));
        assert_eq!((q.ch, q.bg), (' ', Color::Rgb(10, 20, 30)));
    }

    #[test]
    fn fit_keeps_the_aspect_for_the_cell_shape() {
        assert_eq!(
            fit(100, 100, Size::new(80, 20), (10, 20)),
            Size::new(40, 20)
        );
        assert_eq!(fit(200, 100, Size::new(20, 20), (10, 20)), Size::new(20, 5));
        assert_eq!(fit(1, 1, Size::new(0, 0), (10, 20)), Size::new(1, 1));
    }

    #[test]
    fn render_centres_and_clips() {
        let q = Quadrants::new(&image(2, 2, |_, _| [9; 3]), Size::new(1, 1));
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 3));
        q.render(Rect::new(0, 0, 5, 3), &mut buf);
        assert_eq!(buf[(2, 1)].bg, Color::Rgb(9, 9, 9));
        assert_ne!(buf[(0, 0)].bg, Color::Rgb(9, 9, 9));
    }
}
