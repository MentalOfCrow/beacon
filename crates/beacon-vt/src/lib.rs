//! Safe wrapper over libghostty-vt.
//!
//! All types here are `!Send`/`!Sync`: a terminal and everything derived
//! from it live on one thread (the pane's IO thread).

use beacon_vt_sys as sys;
use std::{ffi::c_void, fmt, ptr};

/// An error code returned by libghostty-vt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error(pub i32);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self.0 {
            sys::GHOSTTY_OUT_OF_MEMORY => "out of memory",
            sys::GHOSTTY_INVALID_VALUE => "invalid value",
            sys::GHOSTTY_OUT_OF_SPACE => "out of space",
            sys::GHOSTTY_NO_VALUE => "no value",
            sys::GHOSTTY_UNSUPPORTED => "unsupported",
            _ => "error",
        };
        write!(f, "libghostty-vt: {name} ({})", self.0)
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

fn check(r: sys::GhosttyResult) -> Result<()> {
    if r == sys::GHOSTTY_SUCCESS { Ok(()) } else { Err(Error(r)) }
}

/// 8-bit RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl From<sys::GhosttyColorRgb> for Rgb {
    fn from(c: sys::GhosttyColorRgb) -> Self {
        Rgb { r: c.r, g: c.g, b: c.b }
    }
}

/// Output format for [`Terminal::format`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Plain,
    /// VT sequences that recreate the screen (used as attach fallback).
    Vt,
    Html,
}

/// A terminal: parser plus screen state.
pub struct Terminal {
    raw: sys::GhosttyTerminal,
}

impl Terminal {
    pub fn new(cols: u16, rows: u16) -> Result<Self> {
        let mut raw: sys::GhosttyTerminal = ptr::null_mut();
        check(unsafe { sys::ghostty_terminal_new(ptr::null(), &mut raw, cols, rows) })?;
        Ok(Terminal { raw })
    }

    /// Feed bytes from the PTY.
    pub fn write(&mut self, bytes: &[u8]) {
        unsafe { sys::ghostty_terminal_vt_write(self.raw, bytes.as_ptr(), bytes.len()) }
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w_px: u32, cell_h_px: u32) -> Result<()> {
        check(unsafe { sys::ghostty_terminal_resize(self.raw, cols, rows, cell_w_px, cell_h_px) })
    }

    /// Render the terminal contents in the given format.
    pub fn format(&self, format: Format) -> Result<Vec<u8>> {
        let mut f: sys::GhosttyFormatter = ptr::null_mut();
        check(unsafe { sys::ghostty_formatter_terminal_new(ptr::null(), &mut f, self.raw) })?;
        let emit: sys::GhosttyFormatterFormat = match format {
            Format::Plain => sys::GHOSTTY_FORMATTER_FORMAT_PLAIN,
            Format::Vt => sys::GHOSTTY_FORMATTER_FORMAT_VT,
            Format::Html => sys::GHOSTTY_FORMATTER_FORMAT_HTML,
        };
        let result = (|| {
            check(unsafe {
                sys::ghostty_formatter_set(
                    f,
                    sys::GHOSTTY_FORMATTER_OPT_EMIT,
                    &emit as *const _ as *const c_void,
                )
            })?;
            let (mut p, mut len) = (ptr::null_mut::<u8>(), 0usize);
            check(unsafe { sys::ghostty_formatter_format_alloc(f, ptr::null(), &mut p, &mut len) })?;
            let out = if p.is_null() {
                Vec::new()
            } else {
                let v = unsafe { std::slice::from_raw_parts(p, len) }.to_vec();
                unsafe { sys::ghostty_free(ptr::null(), p, len) };
                v
            };
            Ok(out)
        })();
        unsafe { sys::ghostty_formatter_free(f) };
        result
    }

    pub fn plain_text(&self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.format(Format::Plain)?).into_owned())
    }

    pub fn as_raw(&self) -> sys::GhosttyTerminal {
        self.raw
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe { sys::ghostty_terminal_free(self.raw) }
    }
}

/// How much of the frame changed in the last [`RenderState::update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dirty {
    Clean,
    Partial,
    Full,
}

/// One cell as seen by a renderer.
#[derive(Debug)]
pub struct Cell<'a> {
    pub x: u16,
    pub y: u16,
    /// The grapheme cluster, empty for a blank cell.
    pub text: &'a str,
    /// `None` means "use the default colour".
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
}

/// A copy of everything needed to draw one frame.
pub struct RenderState {
    raw: sys::GhosttyRenderState,
    rows: sys::GhosttyRenderStateRowIterator,
    cells: sys::GhosttyRenderStateRowCells,
    scratch: Vec<u8>,
}

impl RenderState {
    pub fn new() -> Result<Self> {
        let mut raw: sys::GhosttyRenderState = ptr::null_mut();
        check(unsafe { sys::ghostty_render_state_new(ptr::null(), &mut raw) })?;
        let mut s = RenderState { raw, rows: ptr::null_mut(), cells: ptr::null_mut(), scratch: vec![0; 64] };
        check(unsafe { sys::ghostty_render_state_row_iterator_new(ptr::null(), &mut s.rows) })?;
        check(unsafe { sys::ghostty_render_state_row_cells_new(ptr::null(), &mut s.cells) })?;
        Ok(s)
    }

    /// Capture the terminal's current frame.
    pub fn update(&mut self, term: &Terminal) -> Result<()> {
        check(unsafe { sys::ghostty_render_state_update(self.raw, term.raw) })
    }

    fn get<T>(&self, what: sys::GhosttyRenderStateData, out: &mut T) -> Result<()> {
        check(unsafe { sys::ghostty_render_state_get(self.raw, what, out as *mut T as *mut c_void) })
    }

    pub fn size(&self) -> Result<(u16, u16)> {
        let (mut c, mut r) = (0u16, 0u16);
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_COLS, &mut c)?;
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_ROWS, &mut r)?;
        Ok((c, r))
    }

    pub fn dirty(&self) -> Result<Dirty> {
        let mut d: sys::GhosttyRenderStateDirty = 0;
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_DIRTY, &mut d)?;
        Ok(match d {
            sys::GHOSTTY_RENDER_STATE_DIRTY_FALSE => Dirty::Clean,
            sys::GHOSTTY_RENDER_STATE_DIRTY_PARTIAL => Dirty::Partial,
            _ => Dirty::Full,
        })
    }

    /// Default (background, foreground) colours of the captured frame.
    pub fn default_colors(&self) -> Result<(Rgb, Rgb)> {
        let mut bg = sys::GhosttyColorRgb::default();
        let mut fg = sys::GhosttyColorRgb::default();
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_COLOR_BACKGROUND, &mut bg)?;
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_COLOR_FOREGROUND, &mut fg)?;
        Ok((bg.into(), fg.into()))
    }

    /// Cursor position in the viewport, if it is visible there.
    pub fn cursor(&self) -> Result<Option<(u16, u16)>> {
        let (mut visible, mut in_view) = (false, false);
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE, &mut visible)?;
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_HAS_VALUE, &mut in_view)?;
        if !visible || !in_view {
            return Ok(None);
        }
        let (mut x, mut y) = (0u16, 0u16);
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_X, &mut x)?;
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_Y, &mut y)?;
        Ok(Some((x, y)))
    }

    /// Visit every cell of the captured frame, row by row.
    pub fn for_each_cell(&mut self, mut f: impl FnMut(Cell<'_>)) -> Result<()> {
        let mut rows = self.rows;
        self.get(sys::GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut rows)?;
        let mut y = 0u16;
        while unsafe { sys::ghostty_render_state_row_iterator_next(self.rows) } {
            let mut cells = self.cells;
            check(unsafe {
                sys::ghostty_render_state_row_get(
                    self.rows,
                    sys::GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                    &mut cells as *mut _ as *mut c_void,
                )
            })?;
            let mut x = 0u16;
            while unsafe { sys::ghostty_render_state_row_cells_next(self.cells) } {
                let len = self.cell_text()?;
                let fg = self.cell_color(sys::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR)?;
                let bg = self.cell_color(sys::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR)?;
                let text = std::str::from_utf8(&self.scratch[..len]).unwrap_or("\u{FFFD}");
                f(Cell { x, y, text, fg, bg });
                x += 1;
            }
            y += 1;
        }
        Ok(())
    }

    fn cell_text(&mut self) -> Result<usize> {
        loop {
            let mut buf = sys::GhosttyBuffer {
                ptr: self.scratch.as_mut_ptr(),
                cap: self.scratch.len(),
                len: 0,
            };
            let r = unsafe {
                sys::ghostty_render_state_row_cells_get(
                    self.cells,
                    sys::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
                    &mut buf as *mut _ as *mut c_void,
                )
            };
            if r == sys::GHOSTTY_OUT_OF_SPACE {
                self.scratch.resize(buf.len.max(self.scratch.len() * 2), 0);
                continue;
            }
            check(r)?;
            return Ok(buf.len);
        }
    }

    fn cell_color(&self, what: sys::GhosttyRenderStateRowCellsData) -> Result<Option<Rgb>> {
        let mut c = sys::GhosttyColorRgb::default();
        let r = unsafe {
            sys::ghostty_render_state_row_cells_get(self.cells, what, &mut c as *mut _ as *mut c_void)
        };
        if r == sys::GHOSTTY_NO_VALUE {
            return Ok(None);
        }
        check(r)?;
        Ok(Some(c.into()))
    }
}

impl Drop for RenderState {
    fn drop(&mut self) {
        unsafe {
            sys::ghostty_render_state_row_cells_free(self.cells);
            sys::ghostty_render_state_row_iterator_free(self.rows);
            sys::ghostty_render_state_free(self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats() {
        let mut t = Terminal::new(40, 5).unwrap();
        t.write(b"hello \x1b[31mred\x1b[0m\r\nsecond line");
        let text = t.plain_text().unwrap();
        assert_eq!(text, "hello red\nsecond line");
    }

    #[test]
    fn render_state_exposes_cells_and_colors() {
        let mut t = Terminal::new(20, 3).unwrap();
        t.write("a\x1b[38;2;10;20;30mb\x1b[48;2;1;2;3mç\x1b[0m".as_bytes());
        let mut rs = RenderState::new().unwrap();
        rs.update(&t).unwrap();
        assert_eq!(rs.size().unwrap(), (20, 3));
        assert_ne!(rs.dirty().unwrap(), Dirty::Clean);
        let mut seen = Vec::new();
        rs.for_each_cell(|c| {
            if !c.text.is_empty() {
                seen.push((c.x, c.y, c.text.to_string(), c.fg, c.bg));
            }
        })
        .unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0], (0, 0, "a".into(), None, None));
        assert_eq!(seen[1].3, Some(Rgb { r: 10, g: 20, b: 30 }));
        assert_eq!(seen[2].2, "ç");
        assert_eq!(seen[2].4, Some(Rgb { r: 1, g: 2, b: 3 }));
    }

    #[test]
    fn vt_replay_reproduces_screen() {
        let mut a = Terminal::new(30, 4).unwrap();
        a.write(b"\x1b[1;32mgreen\x1b[0m plain\r\nline2");
        let replay = a.format(Format::Vt).unwrap();
        let mut b = Terminal::new(30, 4).unwrap();
        b.write(&replay);
        assert_eq!(a.plain_text().unwrap(), b.plain_text().unwrap());
    }
}
