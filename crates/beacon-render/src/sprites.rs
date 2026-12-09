//! Procedural box-drawing and block-element sprites.
//!
//! Fonts draw these glyphs at their own size, which leaves gaps between
//! cells. Drawing them ourselves at the exact cell size makes lines and
//! blocks join seamlessly.

/// Arm weights for U+2500..=U+254F as [up, right, down, left]:
/// 0 none, 1 light, 2 heavy. Dashed variants are drawn solid for now.
#[rustfmt::skip]
const LINES: [[u8; 4]; 0x50] = [
    // 2500
    [0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0],[0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0],
    [0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0],[0,1,1,0],[0,2,1,0],[0,1,2,0],[0,2,2,0],
    // 2510
    [0,0,1,1],[0,0,1,2],[0,0,2,1],[0,0,2,2],[1,1,0,0],[1,2,0,0],[2,1,0,0],[2,2,0,0],
    [1,0,0,1],[1,0,0,2],[2,0,0,1],[2,0,0,2],[1,1,1,0],[1,2,1,0],[2,1,1,0],[1,1,2,0],
    // 2520
    [2,1,2,0],[2,2,1,0],[1,2,2,0],[2,2,2,0],[1,0,1,1],[1,0,1,2],[2,0,1,1],[1,0,2,1],
    [2,0,2,1],[2,0,1,2],[1,0,2,2],[2,0,2,2],[0,1,1,1],[0,1,1,2],[0,2,1,1],[0,2,1,2],
    // 2530
    [0,1,2,1],[0,1,2,2],[0,2,2,1],[0,2,2,2],[1,1,0,1],[1,1,0,2],[1,2,0,1],[1,2,0,2],
    [2,1,0,1],[2,1,0,2],[2,2,0,1],[2,2,0,2],[1,1,1,1],[1,1,1,2],[1,2,1,1],[1,2,1,2],
    // 2540
    [2,1,1,1],[1,1,2,1],[2,1,2,1],[2,1,1,2],[2,2,1,1],[1,1,2,2],[1,2,2,1],[2,2,1,2],
    [1,2,2,2],[2,1,2,2],[2,2,2,1],[2,2,2,2],[0,1,0,1],[0,2,0,2],[1,0,1,0],[2,0,2,0],
];

/// Half lines U+2574..=U+257F, same encoding.
#[rustfmt::skip]
const HALVES: [[u8; 4]; 12] = [
    [0,0,0,1],[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,2],[2,0,0,0],
    [0,2,0,0],[0,0,2,0],[0,2,0,1],[1,0,2,0],[0,1,0,2],[2,0,1,0],
];

struct Canvas {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Canvas { w, h, px: vec![0; (w * h) as usize] }
    }

    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, alpha: u8) {
        let (x0, x1) = (x0.clamp(0, self.w as i32), x1.clamp(0, self.w as i32));
        let (y0, y1) = (y0.clamp(0, self.h as i32), y1.clamp(0, self.h as i32));
        for y in y0..y1 {
            for x in x0..x1 {
                let p = &mut self.px[(y as u32 * self.w + x as u32) as usize];
                *p = (*p).max(alpha);
            }
        }
    }

    /// Fill the fraction rectangle [fx0, fx1) x [fy0, fy1) of the cell.
    fn frac(&mut self, fx0: f32, fy0: f32, fx1: f32, fy1: f32, alpha: u8) {
        let (w, h) = (self.w as f32, self.h as f32);
        self.rect((fx0 * w).round() as i32, (fy0 * h).round() as i32, (fx1 * w).round() as i32, (fy1 * h).round() as i32, alpha);
    }

    fn lines(&mut self, arms: [u8; 4], light: i32) {
        let (w, h) = (self.w as i32, self.h as i32);
        let t = |weight: u8| if weight == 2 { light * 2 } else { light };
        let [up, right, down, left] = arms;
        // Arms stop at the far edge of the crossing line so corners are square.
        let v_max = t(up.max(down));
        let h_max = t(left.max(right));
        if up > 0 {
            let tt = t(up);
            let end = if left > 0 || right > 0 { (h + h_max) / 2 } else { (h + tt) / 2 };
            self.rect((w - tt) / 2, 0, (w - tt) / 2 + tt, end, 255);
        }
        if down > 0 {
            let tt = t(down);
            let start = if left > 0 || right > 0 { (h - h_max) / 2 } else { (h - tt) / 2 };
            self.rect((w - tt) / 2, start, (w - tt) / 2 + tt, h, 255);
        }
        if left > 0 {
            let tt = t(left);
            let end = if up > 0 || down > 0 { (w - v_max) / 2 + v_max } else { (w + tt) / 2 };
            self.rect(0, (h - tt) / 2, end, (h - tt) / 2 + tt, 255);
        }
        if right > 0 {
            let tt = t(right);
            let start = if up > 0 || down > 0 { (w - v_max) / 2 } else { (w - tt) / 2 };
            self.rect(start, (h - tt) / 2, w, (h - tt) / 2 + tt, 255);
        }
    }

    /// Rounded corner joining a vertical and a horizontal light arm.
    fn arc(&mut self, down: bool, right: bool, light: i32) {
        let (w, h) = (self.w as f32, self.h as f32);
        let t = light as f32;
        // Line centres, matching where `lines` puts straight arms.
        let cx = ((self.w as i32 - light) / 2) as f32 + t / 2.0;
        let cy = ((self.h as i32 - light) / 2) as f32 + t / 2.0;
        let r = (w.min(h) / 2.0).floor();
        let ax = if right { cx + r } else { cx - r };
        let ay = if down { cy + r } else { cy - r };
        for py in 0..self.h {
            for px in 0..self.w {
                let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
                let in_x = if right { x <= ax } else { x >= ax };
                let in_y = if down { y <= ay } else { y >= ay };
                let cov = if in_x && in_y {
                    let d = ((x - ax).powi(2) + (y - ay).powi(2)).sqrt();
                    (t / 2.0 + 0.5 - (d - r).abs()).clamp(0.0, 1.0)
                } else if !in_y && (x - cx).abs() < t / 2.0 {
                    1.0 // straight vertical run to the cell edge
                } else if !in_x && (y - cy).abs() < t / 2.0 {
                    1.0 // straight horizontal run to the cell edge
                } else {
                    0.0
                };
                let p = &mut self.px[(py * self.w + px) as usize];
                *p = (*p).max((cov * 255.0) as u8);
            }
        }
    }
}

/// Alpha mask (`w * h` bytes) for a box-drawing or block character, or
/// `None` if we leave that character to the font.
pub fn sprite(ch: char, w: u32, h: u32, light: u32) -> Option<Vec<u8>> {
    let cp = ch as u32;
    let light = light.max(1) as i32;
    let mut c = Canvas::new(w, h);
    match cp {
        0x2500..=0x254F => c.lines(LINES[(cp - 0x2500) as usize], light),
        0x2574..=0x257F => c.lines(HALVES[(cp - 0x2574) as usize], light),
        0x256D => c.arc(true, true, light),
        0x256E => c.arc(true, false, light),
        0x256F => c.arc(false, false, light),
        0x2570 => c.arc(false, true, light),
        0x2580 => c.frac(0.0, 0.0, 1.0, 0.5, 255),
        0x2581..=0x2588 => c.frac(0.0, 1.0 - (cp - 0x2580) as f32 / 8.0, 1.0, 1.0, 255),
        0x2589..=0x258F => c.frac(0.0, 0.0, (0x2590 - cp) as f32 / 8.0, 1.0, 255),
        0x2590 => c.frac(0.5, 0.0, 1.0, 1.0, 255),
        0x2591 => c.frac(0.0, 0.0, 1.0, 1.0, 64),
        0x2592 => c.frac(0.0, 0.0, 1.0, 1.0, 128),
        0x2593 => c.frac(0.0, 0.0, 1.0, 1.0, 191),
        0x2594 => c.frac(0.0, 0.0, 1.0, 0.125, 255),
        0x2595 => c.frac(0.875, 0.0, 1.0, 1.0, 255),
        0x2596..=0x259F => {
            // Quadrant bits: 1 upper-left, 2 upper-right, 4 lower-left, 8 lower-right.
            const Q: [u8; 10] = [4, 8, 1, 1 | 4 | 8, 1 | 8, 1 | 2 | 4, 1 | 2 | 8, 2, 2 | 4, 2 | 4 | 8];
            let q = Q[(cp - 0x2596) as usize];
            for (bit, x, y) in [(1, 0.0, 0.0), (2, 0.5, 0.0), (4, 0.0, 0.5), (8, 0.5, 0.5)] {
                if q & bit != 0 {
                    c.frac(x, y, x + 0.5, y + 0.5, 255);
                }
            }
        }
        _ => return None, // double lines, diagonals: font for now
    }
    Some(c.px)
}

/// One period of a curly underline, `w` wide. Returns (mask, height).
pub fn curly(w: u32, light: u32) -> (Vec<u8>, u32) {
    let t = light.max(1) as f32;
    let amp = t.max(1.5);
    let h = (2.0 * amp + t).ceil() as u32 + 1;
    let mid = h as f32 / 2.0;
    let mut px = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let wave = mid + amp * (std::f32::consts::TAU * (x as f32 + 0.5) / w as f32).sin();
            let cov = (t / 2.0 + 0.5 - (y as f32 + 0.5 - wave).abs()).clamp(0.0, 1.0);
            px[(y * w + x) as usize] = (cov * 255.0) as u8;
        }
    }
    (px, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(mask: &[u8], w: u32, x: u32, y: u32) -> u8 {
        mask[(y * w + x) as usize]
    }

    #[test]
    fn horizontal_line_spans_the_cell() {
        let (w, h) = (9, 21);
        let m = sprite('─', w, h, 1).unwrap();
        assert!((0..w).all(|x| at(&m, w, x, 10) == 255));
        assert_eq!(m.iter().filter(|&&a| a > 0).count(), w as usize);
    }

    #[test]
    fn corner_touches_exactly_two_edges() {
        let (w, h) = (9, 21);
        let m = sprite('┌', w, h, 1).unwrap();
        assert_eq!(at(&m, w, w - 1, 10), 255, "reaches the right edge");
        assert_eq!(at(&m, w, 4, h - 1), 255, "reaches the bottom edge");
        assert!((0..w).all(|x| at(&m, w, x, 0) == 0), "nothing at the top");
        assert!((0..h).all(|y| at(&m, w, 0, y) == 0), "nothing at the left");
    }

    #[test]
    fn rounded_corner_meets_neighbours_at_the_line_centre() {
        let (w, h) = (9, 21);
        let m = sprite('╭', w, h, 1).unwrap();
        assert_eq!(at(&m, w, w - 1, 10), 255);
        assert_eq!(at(&m, w, 4, h - 1), 255);
    }

    #[test]
    fn blocks_fill_expected_fractions() {
        let (w, h) = (8, 16);
        let full = sprite('█', w, h, 1).unwrap();
        assert!(full.iter().all(|&a| a == 255));
        let lower_half = sprite('▄', w, h, 1).unwrap();
        assert_eq!(lower_half.iter().filter(|&&a| a == 255).count(), (w * h / 2) as usize);
        assert_eq!(at(&lower_half, w, 0, 0), 0);
        assert!(sprite('═', w, h, 1).is_none());
    }
}
