//! Draws the Beacon development icon and writes it as PNG files and a
//! Windows `.ico`. The icon is described here as shapes, so it can be
//! regenerated at any size and changed by editing numbers.
//!
//! The design uses the default theme's colours: a dark rounded tile, a
//! shell prompt (chevron and cursor), and a beacon sending out a signal.

use std::fs;
use std::io;
use std::path::Path;

/// Sizes stored in the `.ico`, smallest first.
const ICO_SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];
/// Sub-samples per pixel along each axis.
const SAMPLES: u32 = 4;

type Rgb = [f32; 3];

const fn hex(v: u32) -> Rgb {
    [((v >> 16) & 0xff) as f32 / 255.0, ((v >> 8) & 0xff) as f32 / 255.0, (v & 0xff) as f32 / 255.0]
}

const TILE_TOP: Rgb = hex(0x1b2747);
const TILE_BOTTOM: Rgb = hex(0x070b17);
const TEXT: Rgb = hex(0xd6deeb);
const ACCENT: Rgb = hex(0x82aaff);
const ACCENT_BRIGHT: Rgb = hex(0xb7cdff);

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Signed distance from a rounded rectangle centred at `c`.
fn rounded_rect(p: [f32; 2], c: [f32; 2], half: [f32; 2], radius: f32) -> f32 {
    let q = [(p[0] - c[0]).abs() - half[0] + radius, (p[1] - c[1]).abs() - half[1] + radius];
    (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2)).sqrt() + q[0].max(q[1]).min(0.0) - radius
}

/// Distance from the line segment `a`–`b`.
fn segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (pa, ba) = ([p[0] - a[0], p[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
    let t = ((pa[0] * ba[0] + pa[1] * ba[1]) / (ba[0] * ba[0] + ba[1] * ba[1])).clamp(0.0, 1.0);
    ((pa[0] - ba[0] * t).powi(2) + (pa[1] - ba[1] * t).powi(2)).sqrt()
}

/// The colour and opacity of the icon at a point of the unit square
/// (y grows downwards). `detail` is false for small sizes, where the
/// fine parts are left out and the rest drawn bolder.
fn sample(p: [f32; 2], detail: bool) -> (Rgb, f32) {
    let tile = rounded_rect(p, [0.5, 0.5], [0.46, 0.46], 0.22);
    if tile > 0.0 {
        return (TILE_BOTTOM, 0.0);
    }
    let mut color = mix(TILE_TOP, TILE_BOTTOM, p[1].powf(0.8));
    let mut over = |c: Rgb, a: f32| color = mix(color, c, a.clamp(0.0, 1.0));

    // A faint lighter rim just inside the edge.
    if detail && tile > -0.014 {
        over([1.0, 1.0, 1.0], 0.10);
    }

    // The beacon: a glow, a dot, and two arcs of signal towards the top right.
    let beacon = [0.685, 0.315];
    let d = ((p[0] - beacon[0]).powi(2) + (p[1] - beacon[1]).powi(2)).sqrt();
    over(ACCENT, 0.30 * (-(d / 0.20).powi(2)).exp());
    let toward = (p[0] - beacon[0] - (p[1] - beacon[1])) / (d.max(1e-6) * std::f32::consts::SQRT_2); // cosine of the angle to "up and right"
    let (ring, reach) = if detail { (0.017, 0.60) } else { (0.028, 0.45) };
    if toward > reach {
        if (d - 0.125).abs() < ring {
            over(ACCENT, 0.95);
        }
        if detail && (d - 0.205).abs() < ring {
            over(ACCENT, 0.55);
        }
    }
    if d < if detail { 0.055 } else { 0.075 } {
        over(ACCENT_BRIGHT, 1.0);
    }

    // The prompt: a chevron and a cursor.
    let stroke = if detail { 0.043 } else { 0.058 };
    let chevron = segment(p, [0.235, 0.405], [0.415, 0.560]).min(segment(p, [0.415, 0.560], [0.235, 0.715]));
    if chevron < stroke {
        over(TEXT, 1.0);
    }
    if rounded_rect(p, [0.615, 0.690], [0.115, stroke], stroke * 0.6) < 0.0 {
        over(ACCENT, 1.0);
    }
    (color, 1.0)
}

/// The icon at `size` pixels square, as RGBA with straight alpha.
pub fn render(size: u32) -> Vec<u8> {
    let detail = size >= 40;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let n = (size * SAMPLES) as f32;
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut alpha) = ([0.0f32; 3], 0.0f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let p = [((x * SAMPLES + sx) as f32 + 0.5) / n, ((y * SAMPLES + sy) as f32 + 0.5) / n];
                    let (c, a) = sample(p, detail);
                    for i in 0..3 {
                        sum[i] += c[i] * a;
                    }
                    alpha += a;
                }
            }
            let count = (SAMPLES * SAMPLES) as f32;
            for channel in sum {
                out.push(if alpha > 0.0 { (channel / alpha * 255.0).round() as u8 } else { 0 });
            }
            out.push((alpha / count * 255.0).round() as u8);
        }
    }
    out
}

fn png_bytes(size: u32, rgba: &[u8]) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(io::Error::other)?;
    writer.write_image_data(rgba).map_err(io::Error::other)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(bytes)
}

/// One image of an `.ico` in the classic bitmap form: a header, the
/// pixels bottom row first as BGRA, then an (unused) one-bit mask.
fn ico_bitmap(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(40u32.to_le_bytes());
    b.extend((size as i32).to_le_bytes());
    b.extend((size as i32 * 2).to_le_bytes()); // image and mask stacked
    b.extend(1u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend([0u8; 24]);
    for row in (0..size).rev() {
        for px in rgba[(row * size * 4) as usize..((row + 1) * size * 4) as usize].as_chunks::<4>().0 {
            b.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    let mask_row = (size as usize).div_ceil(32) * 4;
    b.resize(b.len() + mask_row * size as usize, 0);
    b
}

fn ico_bytes(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend([0u8, 0, 1, 0]);
    out.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in images {
        let edge = if *size >= 256 { 0 } else { *size as u8 }; // 0 means 256
        out.extend([edge, edge, 0, 0]);
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend(data);
    }
    out
}

/// Write `beacon.ico` and PNGs of the icon into `dir`.
pub fn write(dir: &Path) -> io::Result<Vec<String>> {
    fs::create_dir_all(dir)?;
    let mut written = Vec::new();
    let mut images = Vec::new();
    for size in ICO_SIZES {
        let rgba = render(size);
        // The largest image is stored as PNG, as Windows expects; the rest as bitmaps.
        images.push((size, if size >= 256 { png_bytes(size, &rgba)? } else { ico_bitmap(size, &rgba) }));
    }
    fs::write(dir.join("beacon.ico"), ico_bytes(&images))?;
    written.push("beacon.ico".to_string());
    for size in [32, 256, 1024] {
        let name = format!("beacon-{size}.png");
        fs::write(dir.join(&name), png_bytes(size, &render(size))?)?;
        written.push(name);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_opaque_inside_and_clear_at_the_corners() {
        for size in [16, 48, 256] {
            let rgba = render(size);
            let at = |x: u32, y: u32| &rgba[((y * size + x) * 4) as usize..][..4];
            assert_eq!(at(0, 0)[3], 0, "corner of {size}");
            assert_eq!(at(size / 2, size / 2)[3], 255, "centre of {size}");
            assert_eq!(rgba.len(), (size * size * 4) as usize);
        }
    }

    #[test]
    fn the_ico_lists_every_size() {
        let images: Vec<(u32, Vec<u8>)> = [16u32, 32].into_iter().map(|s| (s, ico_bitmap(s, &render(s)))).collect();
        let ico = ico_bytes(&images);
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!((ico[6], ico[22]), (16, 32));
        let first = u32::from_le_bytes(ico[18..22].try_into().unwrap()) as usize;
        assert_eq!(first, 6 + 32);
        assert_eq!(ico.len(), first + images[0].1.len() + images[1].1.len());
        // 16x16: header, 4 bytes a pixel, and a mask of one 32-bit word a row.
        assert_eq!(images[0].1.len(), 40 + 16 * 16 * 4 + 16 * 4);
    }
}
