//! Safe wrapper over libghostty-vt.
//!
//! All types here are `!Send`/`!Sync`: a terminal and everything derived
//! from it live on one thread (the pane's IO thread).

pub use beacon_vt_sys as sys;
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

    /// The window title set by the running program (OSC 0/2), if any.
    pub fn title(&self) -> Option<String> {
        let mut out = sys::GhosttyString { ptr: ptr::null(), len: 0 };
        let r = unsafe { sys::ghostty_terminal_get(self.raw, sys::GHOSTTY_TERMINAL_DATA_TITLE, &mut out as *mut _ as *mut c_void) };
        if r != sys::GHOSTTY_SUCCESS || out.ptr.is_null() || out.len == 0 {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(out.ptr, out.len) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn get<T>(&self, what: sys::GhosttyTerminalData, out: &mut T) -> bool {
        unsafe { sys::ghostty_terminal_get(self.raw, what, out as *mut T as *mut c_void) == sys::GHOSTTY_SUCCESS }
    }

    /// Scroll the viewport through the scrollback. Negative is up.
    pub fn scroll_rows(&mut self, delta: isize) {
        let mut b = sys::GhosttyTerminalScrollViewport { tag: sys::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA, ..Default::default() };
        b.value.delta = delta;
        unsafe { sys::ghostty_terminal_scroll_viewport(self.raw, b) };
    }

    /// Return the viewport to the live screen.
    pub fn scroll_to_bottom(&mut self) {
        let b = sys::GhosttyTerminalScrollViewport { tag: sys::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM, ..Default::default() };
        unsafe { sys::ghostty_terminal_scroll_viewport(self.raw, b) };
    }

    /// Scroll position: rows in total, the viewport's first row, and the
    /// viewport's height in rows.
    pub fn scrollbar(&self) -> Option<Scrollbar> {
        let mut sb = sys::GhosttyTerminalScrollbar { total: 0, offset: 0, len: 0 };
        self.get(sys::GHOSTTY_TERMINAL_DATA_SCROLLBAR, &mut sb).then_some(Scrollbar { total: sb.total, offset: sb.offset, len: sb.len })
    }

    /// Whether a DEC private mode (`CSI ? n h`) is set.
    pub fn dec_mode(&self, number: u16) -> bool {
        let mut q = sys::GhosttyTerminalModeConfig { mode: number & 0x7fff, value: false };
        self.get(sys::GHOSTTY_TERMINAL_DATA_MODE, &mut q) && q.value
    }

    /// Whether the running program asked for mouse events.
    pub fn mouse_tracking(&self) -> bool {
        let mut on = false;
        self.get(sys::GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, &mut on) && on
    }

    /// Whether the alternate screen (full-screen programs) is showing.
    pub fn alt_screen(&self) -> bool {
        let mut screen: sys::GhosttyTerminalScreen = sys::GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        self.get(sys::GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &mut screen) && screen == sys::GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }

    /// Bytes to send to the program for pasted `text`: unsafe control
    /// bytes are stripped, and the text is wrapped in bracketed-paste
    /// markers when the program enabled them.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        let bracketed = self.dec_mode(2004);
        let mut data = text.as_bytes().to_vec();
        let mut out = vec![0u8; data.len() + 16];
        let mut written = 0usize;
        let mut r = unsafe { sys::ghostty_paste_encode(data.as_mut_ptr().cast(), data.len(), bracketed, out.as_mut_ptr(), out.len(), &mut written) };
        if r == sys::GHOSTTY_OUT_OF_SPACE {
            out.resize(written, 0);
            r = unsafe { sys::ghostty_paste_encode(data.as_mut_ptr().cast(), data.len(), bracketed, out.as_mut_ptr(), out.len(), &mut written) };
        }
        if r != sys::GHOSTTY_SUCCESS {
            return Vec::new();
        }
        out.truncate(written);
        out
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

/// Underline style of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Text attributes of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: Underline,
    /// Explicit underline colour, when given as RGB.
    pub underline_color: Option<Rgb>,
}

impl CellStyle {
    fn from_raw(s: &sys::GhosttyStyle) -> Self {
        let f = s.flags;
        let has = |bit: u16| f & (1 << bit) != 0;
        let underline = match ((f >> 8) & 0x7) as sys::GhosttySgrUnderline {
            sys::GHOSTTY_SGR_UNDERLINE_SINGLE => Underline::Single,
            sys::GHOSTTY_SGR_UNDERLINE_DOUBLE => Underline::Double,
            sys::GHOSTTY_SGR_UNDERLINE_CURLY => Underline::Curly,
            sys::GHOSTTY_SGR_UNDERLINE_DOTTED => Underline::Dotted,
            sys::GHOSTTY_SGR_UNDERLINE_DASHED => Underline::Dashed,
            _ => Underline::None,
        };
        let underline_color = (s.underline_color.tag as u32 == sys::GHOSTTY_STYLE_COLOR_RGB as u32)
            .then(|| unsafe { s.underline_color.value.rgb }.into());
        CellStyle {
            bold: has(0),
            italic: has(1),
            faint: has(2),
            inverse: has(4),
            invisible: has(5),
            strikethrough: has(6),
            overline: has(7),
            underline,
            underline_color,
        }
    }
}

/// One cell as seen by a renderer.
#[derive(Debug)]
pub struct Cell<'a> {
    pub style: CellStyle,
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
                let style = self.cell_style()?;
                let text = std::str::from_utf8(&self.scratch[..len]).unwrap_or("\u{FFFD}");
                f(Cell { style, x, y, text, fg, bg });
                x += 1;
            }
            y += 1;
        }
        Ok(())
    }

    fn cell_style(&self) -> Result<CellStyle> {
        let mut styled = false;
        check(unsafe {
            sys::ghostty_render_state_row_cells_get(
                self.cells,
                sys::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_HAS_STYLING,
                &mut styled as *mut _ as *mut c_void,
            )
        })?;
        if !styled {
            return Ok(CellStyle::default());
        }
        let mut raw = sys::GhosttyStyle::default();
        check(unsafe {
            sys::ghostty_render_state_row_cells_get(
                self.cells,
                sys::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                &mut raw as *mut _ as *mut c_void,
            )
        })?;
        Ok(CellStyle::from_raw(&raw))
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

/// Whether a key went down, auto-repeated, or came up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    Repeat,
    Release,
}

/// Modifier bits for [`KeyInput`].
pub mod mods {
    pub const SHIFT: u16 = 1;
    pub const CTRL: u16 = 2;
    pub const ALT: u16 = 4;
    pub const SUPER: u16 = 8;
}

/// A key event in libghostty's terms.
#[derive(Debug, Clone, Copy)]
pub struct KeyInput<'a> {
    /// Physical key (`sys::GHOSTTY_KEY_*`).
    pub key: sys::GhosttyKey,
    pub action: KeyAction,
    pub mods: u16,
    /// Modifiers already used up to produce `text` (usually Shift).
    pub consumed_mods: u16,
    /// Text the key produced, without control characters.
    pub text: Option<&'a str>,
    /// The key's character with no modifiers held, or 0.
    pub unshifted: char,
}

/// Turns key events into the bytes the running program expects, following
/// the terminal's current modes (cursor keys, Kitty keyboard protocol, ...).
/// Scrollback position, in rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

impl Scrollbar {
    /// Whether the viewport shows the live screen.
    pub fn at_bottom(&self) -> bool {
        self.offset + self.len >= self.total
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    WheelUp,
    WheelDown,
}

/// A mouse event in pane pixels (origin at the pane's top-left corner).
#[derive(Clone, Copy, Debug)]
pub struct MouseInput {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    pub mods: u16,
    pub x: f32,
    pub y: f32,
    /// Whether any button is held down (for drag reporting).
    pub any_pressed: bool,
}

/// Pane size, cell size and padding, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct MouseGeometry {
    pub width: u32,
    pub height: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    pub padding: u32,
}

/// Turns mouse events into the bytes a program asked for via mouse
/// tracking modes. Keeps the last reported cell to avoid duplicate motion.
pub struct MouseEncoder {
    enc: sys::GhosttyMouseEncoder,
    ev: sys::GhosttyMouseEvent,
}

impl MouseEncoder {
    pub fn new() -> Result<Self> {
        let mut enc: sys::GhosttyMouseEncoder = ptr::null_mut();
        check(unsafe { sys::ghostty_mouse_encoder_new(ptr::null(), &mut enc) })?;
        let mut ev: sys::GhosttyMouseEvent = ptr::null_mut();
        if let Err(e) = check(unsafe { sys::ghostty_mouse_event_new(ptr::null(), &mut ev) }) {
            unsafe { sys::ghostty_mouse_encoder_free(enc) };
            return Err(e);
        }
        let track = true;
        unsafe { sys::ghostty_mouse_encoder_set(enc, sys::GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL, &track as *const bool as *const c_void) };
        Ok(MouseEncoder { enc, ev })
    }

    /// Append the encoding of `input` to `out`. Appends nothing when the
    /// program is not tracking this kind of event.
    pub fn encode(&mut self, term: &Terminal, geometry: MouseGeometry, input: &MouseInput, out: &mut Vec<u8>) -> Result<()> {
        let action = match input.action {
            MouseAction::Press => sys::GHOSTTY_MOUSE_ACTION_PRESS,
            MouseAction::Release => sys::GHOSTTY_MOUSE_ACTION_RELEASE,
            MouseAction::Motion => sys::GHOSTTY_MOUSE_ACTION_MOTION,
        };
        let size = sys::GhosttyMouseEncoderSize {
            size: std::mem::size_of::<sys::GhosttyMouseEncoderSize>(),
            screen_width: geometry.width,
            screen_height: geometry.height,
            cell_width: geometry.cell_width,
            cell_height: geometry.cell_height,
            padding_top: geometry.padding,
            padding_bottom: geometry.padding,
            padding_right: geometry.padding,
            padding_left: geometry.padding,
        };
        unsafe {
            check(sys::ghostty_mouse_encoder_set_from_terminal(self.enc, term.raw))?;
            check(sys::ghostty_mouse_encoder_set(self.enc, sys::GHOSTTY_MOUSE_ENCODER_OPT_SIZE, &size as *const _ as *const c_void))?;
            check(sys::ghostty_mouse_encoder_set(self.enc, sys::GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, &input.any_pressed as *const bool as *const c_void))?;
            check(sys::ghostty_mouse_event_set_action(self.ev, action))?;
            match input.button {
                None => check(sys::ghostty_mouse_event_clear_button(self.ev))?,
                Some(b) => check(sys::ghostty_mouse_event_set_button(
                    self.ev,
                    match b {
                        MouseButton::Left => sys::GHOSTTY_MOUSE_BUTTON_LEFT,
                        MouseButton::Right => sys::GHOSTTY_MOUSE_BUTTON_RIGHT,
                        MouseButton::Middle => sys::GHOSTTY_MOUSE_BUTTON_MIDDLE,
                        MouseButton::WheelUp => sys::GHOSTTY_MOUSE_BUTTON_FOUR,
                        MouseButton::WheelDown => sys::GHOSTTY_MOUSE_BUTTON_FIVE,
                    },
                ))?,
            }
            check(sys::ghostty_mouse_event_set_mods(self.ev, input.mods as sys::GhosttyMods))?;
            check(sys::ghostty_mouse_event_set_position(self.ev, sys::GhosttyMousePosition { x: input.x, y: input.y }))?;
        }
        let mut buf = [0u8; 64];
        let mut written = 0usize;
        check(unsafe { sys::ghostty_mouse_encoder_encode(self.enc, self.ev, buf.as_mut_ptr(), buf.len(), &mut written) })?;
        out.extend_from_slice(&buf[..written.min(buf.len())]);
        Ok(())
    }
}

impl Drop for MouseEncoder {
    fn drop(&mut self) {
        unsafe {
            sys::ghostty_mouse_event_free(self.ev);
            sys::ghostty_mouse_encoder_free(self.enc);
        }
    }
}

pub struct KeyEncoder {
    enc: sys::GhosttyKeyEncoder,
    ev: sys::GhosttyKeyEvent,
}

impl KeyEncoder {
    pub fn new() -> Result<Self> {
        let mut enc: sys::GhosttyKeyEncoder = ptr::null_mut();
        check(unsafe { sys::ghostty_key_encoder_new(ptr::null(), &mut enc) })?;
        let mut ev: sys::GhosttyKeyEvent = ptr::null_mut();
        if let Err(e) = check(unsafe { sys::ghostty_key_event_new(ptr::null(), &mut ev) }) {
            unsafe { sys::ghostty_key_encoder_free(enc) };
            return Err(e);
        }
        Ok(KeyEncoder { enc, ev })
    }

    /// Append the encoding of `input` to `out`. Appends nothing if the key
    /// produces no bytes in the terminal's current modes.
    pub fn encode(&mut self, term: &Terminal, input: &KeyInput<'_>, out: &mut Vec<u8>) -> Result<()> {
        let action = match input.action {
            KeyAction::Press => sys::GHOSTTY_KEY_ACTION_PRESS,
            KeyAction::Repeat => sys::GHOSTTY_KEY_ACTION_REPEAT,
            KeyAction::Release => sys::GHOSTTY_KEY_ACTION_RELEASE,
        };
        let text = input.text.unwrap_or("");
        unsafe {
            check(sys::ghostty_key_encoder_set_from_terminal(self.enc, term.raw))?;
            check(sys::ghostty_key_event_set_action(self.ev, action))?;
            check(sys::ghostty_key_event_set_key(self.ev, input.key))?;
            check(sys::ghostty_key_event_set_mods(self.ev, input.mods as sys::GhosttyMods))?;
            check(sys::ghostty_key_event_set_consumed_mods(self.ev, input.consumed_mods as sys::GhosttyMods))?;
            check(sys::ghostty_key_event_set_composing(self.ev, false))?;
            check(sys::ghostty_key_event_set_utf8(self.ev, sys::GhosttyString { ptr: text.as_ptr(), len: text.len() }))?;
            check(sys::ghostty_key_event_set_unshifted_codepoint(self.ev, input.unshifted as u32))?;
        }
        let mut buf = [0u8; 128];
        let mut heap = Vec::new();
        let mut written = 0usize;
        let mut r = unsafe { sys::ghostty_key_encoder_encode(self.enc, self.ev, buf.as_mut_ptr(), buf.len(), &mut written) };
        if r == sys::GHOSTTY_OUT_OF_SPACE {
            heap.resize(written.max(1024), 0);
            r = unsafe { sys::ghostty_key_encoder_encode(self.enc, self.ev, heap.as_mut_ptr(), heap.len(), &mut written) };
            check(r)?;
            out.extend_from_slice(&heap[..written]);
            return Ok(());
        }
        check(r)?;
        out.extend_from_slice(&buf[..written]);
        Ok(())
    }
}

impl Drop for KeyEncoder {
    fn drop(&mut self) {
        unsafe {
            sys::ghostty_key_event_free(self.ev);
            sys::ghostty_key_encoder_free(self.enc);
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
    fn scrollback_moves_the_viewport() {
        let mut t = Terminal::new(20, 4).unwrap();
        for i in 0..30 {
            t.write(format!("line {i}\r\n").as_bytes());
        }
        let live = t.scrollbar().unwrap();
        assert!(live.at_bottom() && live.total > live.len, "{live:?}");
        t.scroll_rows(-5);
        let up = t.scrollbar().unwrap();
        assert_eq!(up.offset + 5, live.offset);
        assert!(!up.at_bottom());
        t.scroll_to_bottom();
        assert!(t.scrollbar().unwrap().at_bottom());
    }

    #[test]
    fn paste_is_bracketed_only_when_requested() {
        let mut t = Terminal::new(20, 4).unwrap();
        assert_eq!(t.encode_paste("a\nb"), b"a\rb");
        assert_eq!(t.encode_paste("x\x1b[31my"), b"x [31my", "escape is neutralised");
        t.write(b"\x1b[?2004h");
        assert!(t.dec_mode(2004));
        assert_eq!(t.encode_paste("hi"), b"\x1b[200~hi\x1b[201~");
    }

    #[test]
    fn mouse_is_reported_only_when_tracked() {
        let mut t = Terminal::new(80, 24).unwrap();
        let mut enc = MouseEncoder::new().unwrap();
        let geo = MouseGeometry { width: 800, height: 480, cell_width: 10, cell_height: 20, padding: 0 };
        let click = MouseInput { action: MouseAction::Press, button: Some(MouseButton::Left), mods: 0, x: 25.0, y: 45.0, any_pressed: true };
        let mut out = Vec::new();
        enc.encode(&t, geo, &click, &mut out).unwrap();
        assert!(out.is_empty() && !t.mouse_tracking());
        t.write(b"\x1b[?1000h\x1b[?1006h");
        assert!(t.mouse_tracking());
        enc.encode(&t, geo, &click, &mut out).unwrap();
        assert_eq!(out, b"\x1b[<0;3;3M", "SGR press at column 3, row 3");
        out.clear();
        let wheel = MouseInput { action: MouseAction::Press, button: Some(MouseButton::WheelUp), ..click };
        enc.encode(&t, geo, &wheel, &mut out).unwrap();
        assert_eq!(out, b"\x1b[<64;3;3M");
        assert!(!t.alt_screen());
        t.write(b"\x1b[?1049h");
        assert!(t.alt_screen());
    }

    #[test]
    fn title_follows_osc() {
        let mut t = Terminal::new(20, 2).unwrap();
        assert_eq!(t.title(), None);
        t.write(b"\x1b]2;build: ok\x07");
        assert_eq!(t.title().as_deref(), Some("build: ok"));
    }

    #[test]
    fn styles_are_reported() {
        let mut t = Terminal::new(20, 2).unwrap();
        t.write(b"\x1b[1;3mA\x1b[0;4:3mB\x1b[0;7;9mC\x1b[0mD");
        let mut rs = RenderState::new().unwrap();
        rs.update(&t).unwrap();
        let mut styles = Vec::new();
        rs.for_each_cell(|c| {
            if !c.text.is_empty() {
                styles.push(c.style);
            }
        })
        .unwrap();
        assert!(styles[0].bold && styles[0].italic);
        assert_eq!(styles[1].underline, Underline::Curly);
        assert!(styles[2].inverse && styles[2].strikethrough);
        assert_eq!(styles[3], CellStyle::default());
    }

    fn enc(term: &Terminal, key: sys::GhosttyKey, mods: u16, text: Option<&str>, unshifted: char) -> Vec<u8> {
        let mut e = KeyEncoder::new().unwrap();
        let mut out = Vec::new();
        let input = KeyInput { key, action: KeyAction::Press, mods, consumed_mods: 0, text, unshifted };
        e.encode(term, &input, &mut out).unwrap();
        out
    }

    #[test]
    fn keys_follow_terminal_modes() {
        let mut t = Terminal::new(20, 2).unwrap();
        assert_eq!(enc(&t, sys::GHOSTTY_KEY_A, 0, Some("a"), 'a'), b"a");
        assert_eq!(enc(&t, sys::GHOSTTY_KEY_C, mods::CTRL, None, 'c'), b"\x03");
        assert_eq!(enc(&t, sys::GHOSTTY_KEY_ENTER, 0, None, '\0'), b"\r");
        assert_eq!(enc(&t, sys::GHOSTTY_KEY_ARROW_UP, 0, None, '\0'), b"\x1b[A");
        // Application cursor keys (DECCKM) change the arrow encoding.
        t.write(b"\x1b[?1h");
        assert_eq!(enc(&t, sys::GHOSTTY_KEY_ARROW_UP, 0, None, '\0'), b"\x1bOA");
        // Kitty keyboard protocol: Ctrl+C becomes a CSI u sequence.
        t.write(b"\x1b[?1l\x1b[>1u");
        assert_eq!(enc(&t, sys::GHOSTTY_KEY_C, mods::CTRL, None, 'c'), b"\x1b[99;5u");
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
