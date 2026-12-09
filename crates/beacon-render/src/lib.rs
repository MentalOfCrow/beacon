//! Terminal renderer.
//!
//! [`Painter`] turns a libghostty render state into draw instances;
//! [`Renderer`] draws them into an offscreen frame and runs the
//! post-process shader into the final target.

#[cfg(windows)]
mod dwrite;
mod glyphs;
mod gpu;
mod sprites;

pub use glyphs::{CellMetrics, Font, Fonts, Glyphs};
pub use gpu::{CursorInputs, CustomShader, PaneDraw, PaneSurface, Renderer, check_custom_shader};

use beacon_vt::{CellStyle, RenderState, Rgb, Underline};
use bytemuck::{Pod, Zeroable};

/// One instanced quad.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Instance {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub uv_pos: [f32; 2],
    pub uv_size: [f32; 2],
    pub color: [f32; 4],
    pub kind: u32,
    /// Pixels outside this rectangle (left, top, right, bottom) are not drawn.
    pub clip: [f32; 4],
}

/// The [`Instance::clip`] of a quad that is drawn whole.
pub const NO_CLIP: [f32; 4] = [-1e9, -1e9, 1e9, 1e9];

pub const KIND_SOLID: u32 = 0;
pub(crate) const KIND_MASK: u32 = 1;
pub(crate) const KIND_COLOR: u32 = 2;
/// A glyph with separate coverage for the red, green and blue sub-pixels.
/// Only the Windows rasteriser makes them so far.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const KIND_LCD: u32 = 5;
/// Filled rounded rectangle; `uv_pos` = (corner radius, unused).
pub const KIND_ROUNDED: u32 = 3;
/// Stroked rounded rectangle; `uv_pos` = (corner radius, stroke width).
pub const KIND_ROUNDED_STROKE: u32 = 4;

fn rgba(c: Rgb) -> [f32; 4] {
    [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, 1.0]
}

fn solid(x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) -> Instance {
    Instance { pos: [x, y], size: [w, h], uv_pos: [0.0; 2], uv_size: [0.0; 2], color, kind: KIND_SOLID, clip: NO_CLIP }
}

struct PaintCell {
    x: u16,
    y: u16,
    style: CellStyle,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    text: std::ops::Range<usize>,
}

/// Builds the instance list for one terminal frame.
pub struct Painter {
    pub glyphs: Glyphs,
    /// Background colour of selected cells.
    pub selection: beacon_vt::Rgb,
    pub instances: Vec<Instance>,
    /// Whether the pane being painted has the keyboard: without it the
    /// cursor is an outline and does not blink.
    pub focused: bool,
    /// The half of the blink a blinking cursor is in.
    pub cursor_on: bool,
    /// The cursor's colour; the text colour when not set.
    pub cursor: Option<beacon_vt::Rgb>,
    cells: Vec<PaintCell>,
    text: String,
}

impl Painter {
    /// `selection` is the background of selected cells; set it from the theme.
    pub fn new(font_px: f32, fonts: Fonts) -> Self {
        Painter { glyphs: Glyphs::new(font_px, fonts), selection: beacon_vt::Rgb { r: 0x2c, g: 0x44, b: 0x7a }, instances: Vec::new(), focused: true, cursor_on: true, cursor: None, cells: Vec::new(), text: String::new() }
    }

    /// Rebuild `instances` from `frame`, with the grid's top-left at
    /// `origin`. Returns the background colour to clear with.
    pub fn paint(&mut self, frame: &mut RenderState, origin: [f32; 2]) -> beacon_vt::Result<[f32; 3]> {
        self.instances.clear();
        self.cells.clear();
        self.text.clear();
        let (default_bg, default_fg) = frame.default_colors()?;
        let m = self.glyphs.metrics;

        let (cells, text, selection) = (&mut self.cells, &mut self.text, self.selection);
        frame.for_each_cell(|c| {
            if c.text.is_empty() && c.bg.is_none() && c.style == CellStyle::default() && !c.selected {
                return;
            }
            // Selected cells get the selection colour behind their own text colour.
            let (style, bg) = if c.selected { (CellStyle { inverse: false, ..c.style }, Some(selection)) } else { (c.style, c.bg) };
            let start = text.len();
            text.push_str(c.text);
            cells.push(PaintCell { x: c.x, y: c.y, style, fg: c.fg, bg, text: start..text.len() });
        })?;

        let pos = |c: &PaintCell| (origin[0] + c.x as f32 * m.w, origin[1] + c.y as f32 * m.h);

        // Pass 1: backgrounds, so glyphs that overhang a cell are not clipped.
        for c in &self.cells {
            let bg = if c.style.inverse { Some(c.fg.unwrap_or(default_fg)) } else { c.bg };
            if let Some(bg) = bg {
                let (x, y) = pos(c);
                self.instances.push(solid(x, y, m.w, m.h, rgba(bg)));
            }
        }

        // Pass 2: text and decorations.
        for c in &self.cells {
            let (x, y) = pos(c);
            let s = c.style;
            let mut fg = rgba(if s.inverse { c.bg.unwrap_or(default_bg) } else { c.fg.unwrap_or(default_fg) });
            if s.faint {
                fg[3] = 0.5;
            }
            let text = &self.text[c.text.clone()];
            if !s.invisible && !text.is_empty() && text != " " {
                self.glyphs.push(text, s.bold, s.italic, x, y, fg, &mut self.instances);
            }

            let t = m.line;
            let line_color = s.underline_color.map(rgba).unwrap_or(fg);
            let under_y = (m.baseline + t + 1.0).min(m.h - t);
            match s.underline {
                Underline::None => {}
                Underline::Single => self.instances.push(solid(x, y + under_y, m.w, t, line_color)),
                Underline::Double => {
                    let top = (under_y - t).min(m.h - 3.0 * t);
                    self.instances.push(solid(x, y + top, m.w, t, line_color));
                    self.instances.push(solid(x, y + top + 2.0 * t, m.w, t, line_color));
                }
                Underline::Curly => self.glyphs.push_curly(x, y + under_y + t, line_color, &mut self.instances),
                Underline::Dotted => {
                    let mut dx = 0.0;
                    while dx < m.w {
                        self.instances.push(solid(x + dx, y + under_y, t, t, line_color));
                        dx += 2.0 * t;
                    }
                }
                Underline::Dashed => {
                    let dash = (m.w * 0.6).round();
                    self.instances.push(solid(x, y + under_y, dash, t, line_color));
                }
            }
            if s.strikethrough {
                self.instances.push(solid(x, y + (m.baseline * 0.68).round(), m.w, t, fg));
            }
            if s.overline {
                self.instances.push(solid(x, y, m.w, t, fg));
            }
        }

        if let Some((cx, cy)) = frame.cursor()? {
            let (shape, blinking) = frame.cursor_look()?;
            let shape = if self.focused { shape } else { beacon_vt::CursorShape::Hollow };
            let (x, y) = (origin[0] + cx as f32 * m.w, origin[1] + cy as f32 * m.h);
            let color = |alpha: f32| {
                let c = rgba(self.cursor.unwrap_or(default_fg));
                [c[0], c[1], c[2], alpha]
            };
            // Thin shapes are a sixth of a cell wide, and never under 2 pixels.
            let thin = (m.w / 6.0).round().max(2.0);
            if !blinking || !self.focused || self.cursor_on {
                match shape {
                    beacon_vt::CursorShape::Block => self.instances.push(solid(x, y, m.w, m.h, color(0.6))),
                    beacon_vt::CursorShape::Bar => self.instances.push(solid(x, y, thin, m.h, color(0.9))),
                    beacon_vt::CursorShape::Underline => self.instances.push(solid(x, y + m.h - thin, m.w, thin, color(0.9))),
                    beacon_vt::CursorShape::Hollow => {
                        let t = m.line.max(1.0);
                        self.instances.extend([solid(x, y, m.w, t, color(0.7)), solid(x, y + m.h - t, m.w, t, color(0.7)), solid(x, y + t, t, m.h - 2.0 * t, color(0.7)), solid(x + m.w - t, y + t, t, m.h - 2.0 * t, color(0.7))]);
                    }
                }
            }
        }

        let c = rgba(default_bg);
        Ok([c[0], c[1], c[2]])
    }
}
