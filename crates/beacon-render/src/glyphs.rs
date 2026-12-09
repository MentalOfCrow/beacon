//! Glyph atlas: shapes and rasterises text on demand, and holds the
//! procedural sprites, in one shelf-packed RGBA texture.

use crate::{Instance, KIND_COLOR, KIND_MASK, sprites};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight};
use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 2048;

#[derive(Clone, Copy)]
struct GlyphQuad {
    dx: f32,
    dy: f32,
    w: f32,
    h: f32,
    uv: [f32; 4],
    kind: u32,
}

/// Cell size, baseline and line thickness, in physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub w: f32,
    pub h: f32,
    pub baseline: f32,
    /// Thickness of light box-drawing lines and underlines.
    pub line: f32,
}

#[derive(Hash, PartialEq, Eq)]
struct Key {
    text: String,
    bold: bool,
    italic: bool,
}

pub struct Glyphs {
    fonts: FontSystem,
    swash: SwashCache,
    font_px: f32,
    family: String,
    pub metrics: CellMetrics,
    cache: HashMap<Key, Vec<GlyphQuad>>,
    curly: Option<GlyphQuad>,
    pixels: Vec<u8>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    pub(crate) dirty: bool,
}

impl Glyphs {
    pub fn new(font_px: f32, family: &str) -> Self {
        let mut fonts = FontSystem::new();
        let cell_h = (font_px * 1.3).round();
        let mut buf = Buffer::new(&mut fonts, Metrics::new(font_px, cell_h));
        buf.set_text("M", &Attrs::new().family(Family::Name(family)), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut fonts, false);
        let (mut w, mut baseline) = (font_px * 0.6, font_px);
        if let Some(run) = buf.layout_runs().next() {
            baseline = run.line_y;
            if let Some(g) = run.glyphs.first() {
                w = g.w;
            }
        }
        Glyphs {
            fonts,
            swash: SwashCache::new(),
            font_px,
            family: family.to_string(),
            metrics: CellMetrics { w: w.round(), h: cell_h, baseline: baseline.round(), line: (font_px / 14.0).round().max(1.0) },
            cache: HashMap::new(),
            curly: None,
            pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize],
            shelf_x: 1,
            shelf_y: 1,
            shelf_h: 0,
            dirty: true,
        }
    }

    pub(crate) fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.shelf_x + w + 1 > ATLAS_SIZE {
            self.shelf_x = 1;
            self.shelf_y += self.shelf_h + 1;
            self.shelf_h = 0;
        }
        if self.shelf_y + h + 1 > ATLAS_SIZE {
            return None; // TODO: evict or grow when the atlas fills up
        }
        let at = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        self.dirty = true;
        Some(at)
    }

    fn uv(ax: u32, ay: u32, w: u32, h: u32) -> [f32; 4] {
        let a = ATLAS_SIZE as f32;
        [ax as f32 / a, ay as f32 / a, w as f32 / a, h as f32 / a]
    }

    /// Store an alpha mask; returns its quad positioned at the cell origin.
    fn insert_mask(&mut self, mask: &[u8], w: u32, h: u32) -> Option<GlyphQuad> {
        let (ax, ay) = self.alloc(w, h)?;
        for row in 0..h {
            for col in 0..w {
                let dst = (((ay + row) * ATLAS_SIZE + ax + col) * 4) as usize;
                self.pixels[dst..dst + 4].copy_from_slice(&[255, 255, 255, mask[(row * w + col) as usize]]);
            }
        }
        Some(GlyphQuad { dx: 0.0, dy: 0.0, w: w as f32, h: h as f32, uv: Self::uv(ax, ay, w, h), kind: KIND_MASK })
    }

    fn rasterize(&mut self, key: &Key) -> Vec<GlyphQuad> {
        // Box drawing and blocks: our own cell-sized sprites.
        let mut chars = key.text.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            let m = self.metrics;
            if let Some(mask) = sprites::sprite(ch, m.w as u32, m.h as u32, m.line as u32) {
                return self.insert_mask(&mask, m.w as u32, m.h as u32).into_iter().collect();
            }
        }

        let mut attrs = Attrs::new().family(Family::Name(&self.family));
        if key.bold {
            attrs = attrs.weight(Weight::BOLD);
        }
        if key.italic {
            attrs = attrs.style(Style::Italic);
        }
        let mut buf = Buffer::new(&mut self.fonts, Metrics::new(self.font_px, self.metrics.h));
        buf.set_text(&key.text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.fonts, false);
        let glyphs: Vec<_> = buf
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| g.physical((0.0, 0.0), 1.0)).collect::<Vec<_>>())
            .collect();
        let mut quads = Vec::new();
        for phys in glyphs {
            let Some(image) = self.swash.get_image(&mut self.fonts, phys.cache_key).clone() else { continue };
            let (w, h) = (image.placement.width, image.placement.height);
            if w == 0 || h == 0 {
                continue;
            }
            let Some((ax, ay)) = self.alloc(w, h) else { continue };
            let kind = if matches!(image.content, SwashContent::Color) { KIND_COLOR } else { KIND_MASK };
            for row in 0..h {
                for col in 0..w {
                    let dst = (((ay + row) * ATLAS_SIZE + ax + col) * 4) as usize;
                    let i = (row * w + col) as usize;
                    let px = match image.content {
                        SwashContent::Mask => [255, 255, 255, image.data[i]],
                        SwashContent::Color => [image.data[i * 4], image.data[i * 4 + 1], image.data[i * 4 + 2], image.data[i * 4 + 3]],
                        SwashContent::SubpixelMask => [255, 255, 255, image.data[i * 4 + 1]],
                    };
                    self.pixels[dst..dst + 4].copy_from_slice(&px);
                }
            }
            quads.push(GlyphQuad {
                dx: (phys.x + image.placement.left) as f32,
                dy: self.metrics.baseline + (phys.y - image.placement.top) as f32,
                w: w as f32,
                h: h as f32,
                uv: Self::uv(ax, ay, w, h),
                kind,
            });
        }
        quads
    }

    /// Append the quads for `text` drawn in the cell at pixel (x, y).
    pub fn push(&mut self, text: &str, bold: bool, italic: bool, x: f32, y: f32, color: [f32; 4], out: &mut Vec<Instance>) {
        // Avoid allocating a key on the hot path once the glyph is cached.
        let key = Key { text: text.to_string(), bold, italic };
        if !self.cache.contains_key(&key) {
            let quads = self.rasterize(&key);
            self.cache.insert(Key { text: text.to_string(), bold, italic }, quads);
        }
        for q in &self.cache[&key] {
            out.push(Instance { pos: [x + q.dx, y + q.dy], size: [q.w, q.h], uv_pos: [q.uv[0], q.uv[1]], uv_size: [q.uv[2], q.uv[3]], color, kind: q.kind });
        }
    }

    /// Append one cell-wide period of curly underline centred on `y_mid`.
    pub fn push_curly(&mut self, x: f32, y_mid: f32, color: [f32; 4], out: &mut Vec<Instance>) {
        if self.curly.is_none() {
            let (mask, h) = sprites::curly(self.metrics.w as u32, self.metrics.line as u32);
            self.curly = self.insert_mask(&mask, self.metrics.w as u32, h);
        }
        if let Some(q) = self.curly {
            out.push(Instance { pos: [x, (y_mid - q.h / 2.0).round()], size: [q.w, q.h], uv_pos: [q.uv[0], q.uv[1]], uv_size: [q.uv[2], q.uv[3]], color, kind: KIND_MASK });
        }
    }
}
