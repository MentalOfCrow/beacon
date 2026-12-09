//! The Windows glyph rasteriser: DirectWrite turns glyph outlines into
//! pixel coverage, so text is hinted and anti-aliased the way the rest
//! of the system's text is, including ClearType when it is enabled.
//!
//! Shaping and layout stay with cosmic-text; this only takes a font, a
//! glyph number, a size and a sub-pixel offset and returns coverage.

use cosmic_text::{CacheKey, CacheKeyFlags, fontdb};
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{HSTRING, Interface};

/// Coverage of one glyph. `data` holds one byte per pixel, or three
/// (red, green and blue sub-pixels, in screen order) when `lcd` is set.
pub struct Coverage {
    /// Offset of the left edge from the pen position.
    pub left: i32,
    /// Distance from the baseline up to the top edge.
    pub top: i32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    pub lcd: bool,
}

pub enum Outcome {
    Image(Coverage),
    /// The glyph has no pixels (a space, for instance).
    Blank,
    /// Not something this rasteriser draws: a colour font, or a font
    /// that is not a file on disk. The caller's fallback handles it.
    Unsupported,
}

pub struct DWrite {
    resources: IDWriteFactory6,
    factory: IDWriteFactory3,
    faces: HashMap<(fontdb::ID, u16, bool), Option<IDWriteFontFace>>,
    /// The system's text gamma and contrast settings, used when blending.
    pub gamma: f32,
    pub contrast: f32,
    pub gray_contrast: f32,
    /// How much colour ClearType may use, 0 (none) to 1.
    cleartype_level: f32,
    /// Sub-pixels run blue-green-red on this display.
    bgr: bool,
    /// Whether the system uses sub-pixel (ClearType) text at all.
    pub lcd_available: bool,
}

impl DWrite {
    pub fn new() -> Option<Self> {
        // SAFETY: plain COM calls on objects we own; every result is checked.
        unsafe {
            let resources: IDWriteFactory6 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let factory: IDWriteFactory3 = resources.cast().ok()?;
            let params = factory.CreateRenderingParams().ok()?;
            let geometry = params.GetPixelGeometry();
            let cleartype_level = params.GetClearTypeLevel();
            let gray_contrast = params.cast::<IDWriteRenderingParams1>().map(|p| p.GetGrayscaleEnhancedContrast()).unwrap_or(1.0);
            Some(DWrite {
                resources,
                factory,
                faces: HashMap::new(),
                gamma: params.GetGamma().clamp(1.0, 2.2),
                contrast: params.GetEnhancedContrast().clamp(0.0, 2.0),
                gray_contrast: gray_contrast.clamp(0.0, 2.0),
                cleartype_level: cleartype_level.clamp(0.0, 1.0),
                bgr: geometry == DWRITE_PIXEL_GEOMETRY_BGR,
                lcd_available: geometry != DWRITE_PIXEL_GEOMETRY_FLAT && cleartype_level > 0.0,
            })
        }
    }

    /// The DirectWrite face for a font, at the weight asked for when the
    /// font is variable. None if it cannot or should not be used.
    fn face(&mut self, db: &fontdb::Database, key: &CacheKey) -> Option<IDWriteFontFace> {
        let oblique = key.flags.contains(CacheKeyFlags::FAKE_ITALIC);
        let id = (key.font_id, key.font_weight.0, oblique);
        if let Some(face) = self.faces.get(&id) {
            return face.clone();
        }
        let face = self.load(db, key, oblique);
        self.faces.insert(id, face.clone());
        face
    }

    fn load(&self, db: &fontdb::Database, key: &CacheKey, oblique: bool) -> Option<IDWriteFontFace> {
        let info = db.face(key.font_id)?;
        let path = match &info.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => path,
            fontdb::Source::Binary(_) => return None,
        };
        // SAFETY: plain COM calls on objects we own; every result is checked.
        unsafe {
            let file = self.resources.CreateFontFileReference(&HSTRING::from(path.as_os_str()), None).ok()?;
            let resource = self.resources.CreateFontResource(&file, info.index).ok()?;
            let simulations = if oblique { DWRITE_FONT_SIMULATIONS_OBLIQUE } else { DWRITE_FONT_SIMULATIONS_NONE };
            // The shaper sets only the weight axis, so set the same here
            // and leave every other axis at the font's default.
            let weight = [DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT, value: f32::from(key.font_weight.0) }];
            let axes: &[DWRITE_FONT_AXIS_VALUE] = if resource.HasVariations().as_bool() { &weight } else { &[] };
            let face = resource.CreateFontFace(simulations, axes).ok()?;
            if face.IsColorFont().as_bool() {
                return None; // emoji and other colour glyphs keep their own path
            }
            face.cast().ok()
        }
    }

    /// Rasterise one glyph. With `lcd` the result has sub-pixel coverage.
    pub fn raster(&mut self, db: &fontdb::Database, key: CacheKey, lcd: bool) -> Outcome {
        let Some(face) = self.face(db, &key) else { return Outcome::Unsupported };
        let lcd = lcd && self.lcd_available;
        let (indices, advances, offsets) = ([key.glyph_id], [0.0f32], [DWRITE_GLYPH_OFFSET::default()]);
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(face)),
            fontEmSize: f32::from_bits(key.font_size_bits),
            glyphCount: 1,
            glyphIndices: indices.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            glyphOffsets: offsets.as_ptr(),
            isSideways: false.into(),
            bidiLevel: 0,
        };
        let (antialias, texture, bytes) = if lcd { (DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE, DWRITE_TEXTURE_CLEARTYPE_3x1, 3) } else { (DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, DWRITE_TEXTURE_ALIASED_1x1, 1) };
        // SAFETY: `run` points at arrays that outlive the call, and its
        // font face is released exactly once, right after.
        let analysis = unsafe {
            let analysis = self.factory.CreateGlyphRunAnalysis(&run, None, DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL, DWRITE_GRID_FIT_MODE_DEFAULT, antialias, key.x_bin.as_float(), key.y_bin.as_float());
            ManuallyDrop::drop(&mut run.fontFace);
            analysis
        };
        let Ok(analysis) = analysis else { return Outcome::Unsupported };
        // SAFETY: the buffer is sized for the bounds DirectWrite reported.
        unsafe {
            let Ok(bounds) = analysis.GetAlphaTextureBounds(texture) else { return Outcome::Unsupported };
            let (w, h) = ((bounds.right - bounds.left).max(0) as u32, (bounds.bottom - bounds.top).max(0) as u32);
            if w == 0 || h == 0 {
                return Outcome::Blank;
            }
            let mut data = vec![0u8; (w * h) as usize * bytes];
            if analysis.CreateAlphaTexture(texture, &bounds, &mut data).is_err() {
                return Outcome::Unsupported;
            }
            if lcd {
                for px in data.as_chunks_mut::<3>().0 {
                    if self.bgr {
                        px.swap(0, 2);
                    }
                    // Pull the colour fringes towards grey by the system's ClearType level.
                    let grey = (u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])) as f32 / 3.0;
                    for c in px {
                        *c = (grey + (f32::from(*c) - grey) * self.cleartype_level).round() as u8;
                    }
                }
            }
            Outcome::Image(Coverage { left: bounds.left, top: -bounds.top, w, h, data, lcd })
        }
    }
}
