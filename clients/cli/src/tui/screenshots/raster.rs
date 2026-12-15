//! A pure-Rust rasteriser for ratatui buffers: every cell becomes a
//! background rectangle plus one glyph from the vendored `JetBrains Mono`
//! (Regular, or Bold for `Modifier::BOLD`), honouring fg/bg colours, dim and
//! reversed video. The symbols the TUI uses that the font lacks (the
//! braille spinner, `↻`, `⏵`, `↳`, `↵`, `ϟ`, `◑`, `♙`, `✻`) are drawn from
//! primitives so no frame ever shows a tofu box. So are the block elements
//! `▀`, `▄` and `█` (the welcome's logo): exact half and whole cell
//! rectangles, as a terminal draws them, so vertically adjacent cells meet
//! without a gap whatever the font's line height.

use std::collections::BTreeSet;
use std::path::Path;

use ab_glyph::{point, Font, FontVec, Glyph, GlyphId, PxScale, ScaleFont};
use image::{Rgb, RgbImage};
use ratatui::buffer::Buffer;
use ratatui::layout::Position;
use ratatui::style::{Color, Modifier};

use crate::theme::Token;

/// Font size in pixels (`PxScale` is the font's height, ascent to descent).
/// At 20px `JetBrains Mono` gives a 9×20 cell, so a 100×32 screen lands at
/// 900×640 before padding.
const FONT_PX: f32 = 20.0;
/// Bare margin around the screen, in pixels.
const PADDING: u32 = 12;

/// The terminal's own colours, which the design never paints (design spec
/// §4): `Token::Bg` behind every unpainted cell, `Token::Text` for text in
/// `Color::Reset`, and `Token::Accent` for the caret, drawn as a two-pixel
/// beam where the frame parked the cursor. Read from the theme the shots
/// were drawn with.
fn terminal(token: Token) -> Rgb<u8> {
    to_rgb(crate::theme::theme().get(token), Rgb([0, 0, 0]))
}

/// The 16 ANSI colours on a dark palette. The TUI paints almost everything
/// in `Color::Rgb`; these only cover what falls through (syntax colours in
/// code blocks, and a terminal-default here and there).
const ANSI: [Rgb<u8>; 16] = [
    Rgb([30, 33, 39]),    // black
    Rgb([224, 108, 117]), // red
    Rgb([152, 195, 121]), // green
    Rgb([229, 192, 123]), // yellow
    Rgb([97, 175, 239]),  // blue
    Rgb([198, 120, 221]), // magenta
    Rgb([86, 182, 194]),  // cyan
    Rgb([171, 178, 191]), // gray (ANSI "white")
    Rgb([92, 99, 112]),   // dark gray (bright black)
    Rgb([240, 128, 136]), // light red
    Rgb([170, 210, 140]), // light green
    Rgb([240, 208, 140]), // light yellow
    Rgb([120, 190, 250]), // light blue
    Rgb([215, 140, 235]), // light magenta
    Rgb([110, 200, 210]), // light cyan
    Rgb([255, 255, 255]), // white
];

/// The braille spinner frames, `⠋`…`⠏`: drawn from their dot bit patterns.
const BRAILLE_BASE: u32 = 0x2800;

pub(super) struct Rasterizer {
    regular: FontVec,
    bold: FontVec,
    scale: PxScale,
    cell_w: u32,
    cell_h: u32,
    ascent: f32,
}

/// One captured screen: the composed cell grid and where the caret sits.
pub(super) struct Shot {
    pub(super) buffer: Buffer,
    pub(super) cursor: Option<Position>,
}

impl Rasterizer {
    /// Load Regular + Bold from `dir` (the vendored `docs/assets/fonts`).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn load(dir: &Path) -> Result<Self, String> {
        let load = |name: &str| -> Result<FontVec, String> {
            let path = dir.join(name);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            FontVec::try_from_vec(bytes).map_err(|e| format!("{}: {e}", path.display()))
        };
        let regular = load("JetBrainsMono-Regular.ttf")?;
        let bold = load("JetBrainsMono-Bold.ttf")?;
        let scale = PxScale::from(FONT_PX);
        let scaled = regular.as_scaled(scale);
        let cell_w = scaled.h_advance(regular.glyph_id('M')).round() as u32;
        let cell_h = (scaled.ascent() - scaled.descent() + scaled.line_gap()).round() as u32;
        Ok(Self {
            ascent: scaled.ascent(),
            regular,
            bold,
            scale,
            cell_w,
            cell_h,
        })
    }

    /// Characters in `shots` that neither the font nor the primitive
    /// fallbacks can draw — reported by the harness so a new glyph in the
    /// TUI is noticed rather than silently blank.
    pub(super) fn undrawable(&self, shots: &[Shot]) -> BTreeSet<char> {
        let mut missing = BTreeSet::new();
        for shot in shots {
            for cell in shot.buffer.content() {
                for ch in cell.symbol().chars() {
                    if ch.is_whitespace() || has_fallback(ch) {
                        continue;
                    }
                    if self.regular.glyph_id(ch) == GlyphId(0) {
                        missing.insert(ch);
                    }
                }
            }
        }
        missing
    }

    pub(super) fn render(&self, shot: &Shot) -> RgbImage {
        let area = shot.buffer.area;
        let width = u32::from(area.width) * self.cell_w + 2 * PADDING;
        let height = u32::from(area.height) * self.cell_h + 2 * PADDING;
        let mut img = RgbImage::from_pixel(width, height, terminal(Token::Bg));

        // Backgrounds first, then glyphs: a glyph that overhangs its cell
        // (ticks, arrows) must not be clipped by the neighbour's fill.
        for y in 0..area.height {
            for x in 0..area.width {
                let cell = &shot.buffer[(x, y)];
                let (_, bg) = cell_colors(cell.fg, cell.bg, cell.modifier);
                if bg != terminal(Token::Bg) {
                    let (px, py) = self.origin(x, y);
                    fill_rect(&mut img, px, py, self.cell_w, self.cell_h, bg);
                }
            }
        }
        for y in 0..area.height {
            for x in 0..area.width {
                let cell = &shot.buffer[(x, y)];
                let symbol = cell.symbol();
                if symbol.trim().is_empty() {
                    continue;
                }
                let (fg, _) = cell_colors(cell.fg, cell.bg, cell.modifier);
                let (px, py) = self.origin(x, y);
                let bold = cell.modifier.contains(Modifier::BOLD);
                for ch in symbol.chars() {
                    self.draw_char(&mut img, ch, px, py, fg, bold);
                }
            }
        }
        if let Some(cursor) = shot.cursor {
            let (px, py) = self.origin(cursor.x, cursor.y);
            fill_rect(
                &mut img,
                px,
                py + 2,
                2,
                self.cell_h.saturating_sub(4),
                terminal(Token::Accent),
            );
        }
        img
    }

    fn origin(&self, x: u16, y: u16) -> (u32, u32) {
        (
            PADDING + u32::from(x) * self.cell_w,
            PADDING + u32::from(y) * self.cell_h,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn draw_char(&self, img: &mut RgbImage, ch: char, px: u32, py: u32, fg: Rgb<u8>, bold: bool) {
        if let Some((dy, height)) = block_rows(ch, self.cell_h) {
            fill_rect(img, px, py + dy, self.cell_w, height, fg);
            return;
        }
        let font = if bold { &self.bold } else { &self.regular };
        let id = font.glyph_id(ch);
        if id == GlyphId(0) {
            self.draw_fallback(img, ch, px, py, fg);
            return;
        }
        let glyph: Glyph =
            id.with_scale_and_position(self.scale, point(px as f32, py as f32 + self.ascent));
        let Some(outline) = font.outline_glyph(glyph) else {
            return;
        };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let x = bounds.min.x as i64 + i64::from(gx);
            let y = bounds.min.y as i64 + i64::from(gy);
            blend(img, x, y, fg, coverage);
        });
    }

    /// Primitive drawings for the symbols `JetBrains Mono` does not carry.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn draw_fallback(&self, img: &mut RgbImage, ch: char, px: u32, py: u32, fg: Rgb<u8>) {
        let w = self.cell_w as f32;
        let h = self.cell_h as f32;
        let at = |fraction_x: f32, fraction_y: f32| {
            (px as f32 + w * fraction_x, py as f32 + h * fraction_y)
        };
        match ch {
            '\u{2800}'..='\u{28FF}' => {
                let bits = u32::from(ch) - BRAILLE_BASE;
                // Dot k (bit k) sits at (row, column) per the braille layout.
                let dots = [
                    (0, 0),
                    (1, 0),
                    (2, 0),
                    (0, 1),
                    (1, 1),
                    (2, 1),
                    (3, 0),
                    (3, 1),
                ];
                for (bit, (row, col)) in dots.iter().enumerate() {
                    if bits & (1 << bit) != 0 {
                        let (cx, cy) = at(0.3 + 0.4 * (*col as f32), 0.22 + 0.19 * (*row as f32));
                        fill_disc(img, cx, cy, 1.3, fg);
                    }
                }
            }
            '↻' => {
                // Three quarters of a circle, clockwise from the top, and
                // an arrowhead where it ends.
                let (cx, cy) = at(0.5, 0.5);
                let r = w * 0.32;
                let point = |deg: f32| {
                    let rad = deg.to_radians();
                    (cx + r * rad.sin(), cy - r * rad.cos())
                };
                for step in 0..12 {
                    let (x0, y0) = point(90.0 + 22.5 * step as f32);
                    let (x1, y1) = point(90.0 + 22.5 * (step + 1) as f32);
                    line(img, x0, y0, x1, y1, 1.4, fg);
                }
                let (tip_x, tip_y) = point(90.0);
                triangle(
                    img,
                    (tip_x - w * 0.18, tip_y - h * 0.12),
                    (tip_x + w * 0.04, tip_y),
                    (tip_x - w * 0.18, tip_y + h * 0.12),
                    fg,
                );
            }
            'ϟ' => {
                // The lightning bolt: a zigzag with a stroke as thick as a
                // letter's.
                let (x0, y0) = at(0.62, 0.18);
                let (x1, y1) = at(0.32, 0.56);
                let (x2, y2) = at(0.66, 0.5);
                let (x3, y3) = at(0.38, 0.88);
                line(img, x0, y0, x1, y1, 1.8, fg);
                line(img, x1, y1, x2, y2, 1.8, fg);
                line(img, x2, y2, x3, y3, 1.8, fg);
            }
            '◑' => {
                // The ring with its right half filled, as the font draws
                // `◔` and `◕` with a quarter.
                let (cx, cy) = at(0.5, 0.58);
                let r = w * 0.42;
                ring(img, cx, cy, r, 1.3, fg);
                fill_right_half(img, cx, cy, r, fg);
            }
            '♙' => {
                // A pawn in outline: the head, the body, the foot.
                let (cx, head) = at(0.5, 0.3);
                ring(img, cx, head, w * 0.2, 1.2, fg);
                let (nl, neck) = at(0.36, 0.45);
                let (nr, _) = at(0.64, 0.45);
                let (bl, foot) = at(0.22, 0.78);
                let (br, _) = at(0.78, 0.78);
                line(img, nl, neck, bl, foot, 1.2, fg);
                line(img, nr, neck, br, foot, 1.2, fg);
                line(img, nl, neck, nr, neck, 1.2, fg);
                let (fl, base) = at(0.14, 0.86);
                let (fr, _) = at(0.86, 0.86);
                line(img, bl, foot, br, foot, 1.2, fg);
                line(img, fl, base, fr, base, 1.4, fg);
            }
            '✻' => {
                // Six spokes through the cell's middle.
                let (cx, cy) = at(0.5, 0.5);
                let r = w * 0.46;
                for spoke in 0..3 {
                    let rad = (spoke as f32 * 60.0).to_radians();
                    let (dx, dy) = (r * rad.sin(), -r * rad.cos());
                    line(img, cx - dx, cy - dy, cx + dx, cy + dy, 1.5, fg);
                }
            }
            '↳' => {
                let (x, top) = at(0.3, 0.15);
                let (right, mid) = at(0.9, 0.6);
                line(img, x, top, x, mid, 1.4, fg);
                line(img, x, mid, right - 2.0, mid, 1.4, fg);
                let (ax, _) = at(0.6, 0.0);
                let (_, ay) = at(0.0, 0.42);
                let (_, by) = at(0.0, 0.78);
                triangle(img, (ax, ay), (right, mid), (ax, by), fg);
            }
            '↵' => {
                let (right, top) = at(0.85, 0.2);
                let (left, mid) = at(0.15, 0.6);
                line(img, right, top, right, mid, 1.4, fg);
                line(img, right, mid, left + 2.0, mid, 1.4, fg);
                let (ax, _) = at(0.45, 0.0);
                let (_, ay) = at(0.0, 0.42);
                let (_, by) = at(0.0, 0.78);
                triangle(img, (ax, ay), (left, mid), (ax, by), fg);
            }
            '⏵' => {
                let (lx, ty) = at(0.2, 0.28);
                let (rx, my) = at(0.9, 0.5);
                let (_, by) = at(0.0, 0.72);
                triangle(img, (lx, ty), (rx, my), (lx, by), fg);
            }
            _ => {}
        }
    }
}

fn has_fallback(ch: char) -> bool {
    block_rows(ch, 0).is_some()
        || matches!(
            ch,
            '\u{2800}'..='\u{28FF}' | '↻' | '↳' | '↵' | '⏵' | 'ϟ' | '◑' | '♙' | '✻'
        )
}

/// The rows of a `cell_h`-pixel cell a block element fills, as `(offset,
/// height)`, across the cell's whole width: `▀` the upper half, `▄` the lower
/// half, `█` all of it. The halves split the cell at `cell_h / 2` so an upper
/// and a lower half always meet, with an odd height too.
fn block_rows(ch: char, cell_h: u32) -> Option<(u32, u32)> {
    let upper = cell_h / 2;
    match ch {
        '▀' => Some((0, upper)),
        '▄' => Some((upper, cell_h - upper)),
        '█' => Some((0, cell_h)),
        _ => None,
    }
}

/// Resolve a cell's (fg, bg) to concrete pixels: terminal defaults for
/// `Reset`, the dark palette for indexed colours, `Rgb` straight through;
/// then `DIM` darkens the foreground and `REVERSED` swaps the pair.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn cell_colors(fg: Color, bg: Color, modifier: Modifier) -> (Rgb<u8>, Rgb<u8>) {
    let mut fg = to_rgb(fg, terminal(Token::Text));
    let mut bg = to_rgb(bg, terminal(Token::Bg));
    if modifier.contains(Modifier::DIM) {
        fg = Rgb(fg.0.map(|c| (u16::from(c) * 7 / 10) as u8));
    }
    if modifier.contains(Modifier::REVERSED) {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn to_rgb(color: Color, default: Rgb<u8>) -> Rgb<u8> {
    match color {
        Color::Reset => default,
        Color::Rgb(r, g, b) => Rgb([r, g, b]),
        Color::Black => ANSI[0],
        Color::Red => ANSI[1],
        Color::Green => ANSI[2],
        Color::Yellow => ANSI[3],
        Color::Blue => ANSI[4],
        Color::Magenta => ANSI[5],
        Color::Cyan => ANSI[6],
        Color::Gray => ANSI[7],
        Color::DarkGray => ANSI[8],
        Color::LightRed => ANSI[9],
        Color::LightGreen => ANSI[10],
        Color::LightYellow => ANSI[11],
        Color::LightBlue => ANSI[12],
        Color::LightMagenta => ANSI[13],
        Color::LightCyan => ANSI[14],
        Color::White => ANSI[15],
        Color::Indexed(i) => indexed(i),
    }
}

/// The xterm 256-colour table beyond the first 16: a 6×6×6 cube, then a
/// 24-step grey ramp.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn indexed(i: u8) -> Rgb<u8> {
    match i {
        0..=15 => ANSI[usize::from(i)],
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Rgb([level(n / 36), level((n / 6) % 6), level(n % 6)])
        }
        232..=255 => {
            let v = 8 + (i - 232) * 10;
            Rgb([v, v, v])
        }
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn blend(img: &mut RgbImage, x: i64, y: i64, fg: Rgb<u8>, coverage: f32) {
    if coverage <= 0.0 || x < 0 || y < 0 {
        return;
    }
    let (x, y) = (x as u32, y as u32);
    if x >= img.width() || y >= img.height() {
        return;
    }
    let a = coverage.clamp(0.0, 1.0);
    let under = img.get_pixel(x, y).0;
    let mixed = [0, 1, 2].map(|i| {
        let over = f32::from(fg.0[i]);
        let base = f32::from(under[i]);
        (base + (over - base) * a).round() as u8
    });
    img.put_pixel(x, y, Rgb(mixed));
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn fill_rect(img: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, color: Rgb<u8>) {
    for py in y..(y + h).min(img.height()) {
        for px in x..(x + w).min(img.width()) {
            img.put_pixel(px, py, color);
        }
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn fill_disc(img: &mut RgbImage, cx: f32, cy: f32, r: f32, color: Rgb<u8>) {
    let x0 = (cx - r - 1.0).floor().max(0.0) as i64;
    let y0 = (cy - r - 1.0).floor().max(0.0) as i64;
    let x1 = (cx + r + 1.0).ceil() as i64;
    let y1 = (cy + r + 1.0).ceil() as i64;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            blend(img, x, y, color, (r + 0.5 - d).clamp(0.0, 1.0));
        }
    }
}

/// A circle's outline: a stroke of `thickness` pixels at radius `r`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn ring(img: &mut RgbImage, cx: f32, cy: f32, r: f32, thickness: f32, color: Rgb<u8>) {
    let point = |deg: f32| {
        let rad = deg.to_radians();
        (cx + r * rad.sin(), cy - r * rad.cos())
    };
    for step in 0..24 {
        let (x0, y0) = point(15.0 * step as f32);
        let (x1, y1) = point(15.0 * (step + 1) as f32);
        line(img, x0, y0, x1, y1, thickness, color);
    }
}

/// The right half of a disc: the pixels at or right of its centre line.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn fill_right_half(img: &mut RgbImage, cx: f32, cy: f32, r: f32, color: Rgb<u8>) {
    let (y0, y1) = ((cy - r).floor().max(0.0) as i64, (cy + r).ceil() as i64);
    for y in y0..=y1 {
        for x in cx.floor() as i64..=(cx + r).ceil() as i64 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if dx >= 0.0 {
                blend(img, x, y, color, (r + 0.5 - d).clamp(0.0, 1.0));
            }
        }
    }
}

/// An anti-aliased stroke of `thickness` pixels from (x0, y0) to (x1, y1).
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn line(img: &mut RgbImage, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: Rgb<u8>) {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = (dx * dx + dy * dy).sqrt().max(0.001);
    let half = thickness / 2.0;
    let min_x = (x0.min(x1) - half - 1.0).floor().max(0.0) as i64;
    let max_x = (x0.max(x1) + half + 1.0).ceil() as i64;
    let min_y = (y0.min(y1) - half - 1.0).floor().max(0.0) as i64;
    let max_y = (y0.max(y1) + half + 1.0).ceil() as i64;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance from the pixel centre to the segment.
            let t = (((px - x0) * dx + (py - y0) * dy) / (len * len)).clamp(0.0, 1.0);
            let (cx, cy) = (x0 + t * dx, y0 + t * dy);
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            blend(img, x, y, color, (half + 0.5 - d).clamp(0.0, 1.0));
        }
    }
}

/// A filled triangle, one sample per pixel centre.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn triangle(img: &mut RgbImage, a: (f32, f32), b: (f32, f32), c: (f32, f32), color: Rgb<u8>) {
    let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i64;
    let max_x = a.0.max(b.0).max(c.0).ceil() as i64;
    let min_y = a.1.min(b.1).min(c.1).floor().max(0.0) as i64;
    let max_y = a.1.max(b.1).max(c.1).ceil() as i64;
    let edge = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            let (w0, w1, w2) = (edge(a, b, p), edge(b, c, p), edge(c, a, p));
            let inside =
                (w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0) || (w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0);
            if inside {
                blend(img, x, y, color, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use ratatui::layout::Rect;

    use super::super::rasterizer;
    use super::*;

    /// `▀`, `▄` and `█` are exact cell rectangles in their cell's foreground:
    /// the upper half, the lower half and the whole cell, with no gap
    /// between a cell's halves or between rows, and the rest of the cell
    /// left to the background.
    #[test]
    fn block_elements_fill_exact_halves_of_their_cells() {
        use ratatui::style::{Color, Style};
        let raster = rasterizer();
        let (w, h) = (raster.cell_w, raster.cell_h);
        // Two rows: `▀▄█` over `█▀▄`, in a colour no theme paints.
        let ink = Color::Rgb(250, 10, 120);
        let mut buffer = Buffer::empty(Rect::new(0, 0, 3, 2));
        buffer.set_string(0, 0, "▀▄█", Style::default().fg(ink));
        buffer.set_string(0, 1, "█▀▄", Style::default().fg(ink));
        let img = raster.render(&Shot {
            buffer,
            cursor: None,
        });
        let (ink, back) = (Rgb([250, 10, 120]), img.get_pixel(0, 0).to_owned());
        let origin = |col: u32, row: u32| (PADDING + col * w, PADDING + row * h);
        let half = block_rows('▀', h).unwrap().1;
        // Every pixel of a cell is the ink or the background, per its glyph:
        // `(upper half, lower half)` filled.
        let cells = [
            ((0, 0), (true, false)),
            ((1, 0), (false, true)),
            ((2, 0), (true, true)),
            ((0, 1), (true, true)),
            ((1, 1), (true, false)),
            ((2, 1), (false, true)),
        ];
        for ((col, row), (upper, lower)) in cells {
            let (x0, y0) = origin(col, row);
            for y in 0..h {
                for x in 0..w {
                    let filled = if y < half { upper } else { lower };
                    let want = if filled { ink } else { back };
                    assert_eq!(
                        *img.get_pixel(x0 + x, y0 + y),
                        want,
                        "cell ({col}, {row}) pixel ({x}, {y})"
                    );
                }
            }
        }
        // The two halves split any cell height with no row left over.
        for height in [19, 20, 21] {
            let (_, upper) = block_rows('▀', height).unwrap();
            let (offset, lower) = block_rows('▄', height).unwrap();
            assert_eq!((offset, upper + lower), (upper, height));
        }
        assert_eq!(block_rows('a', h), None);
    }
}
