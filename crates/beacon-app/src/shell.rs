//! The window's contents: tabs, their sessions, the chrome UI tree, the
//! command palette, and frame composition. Independent of the windowing
//! library so the same code renders on screen and headlessly.

use crate::{config::Config, theme::Theme};
use beacon_pty::{Pty, SpawnOptions};
use beacon_render::{Font, Instance, PaneDraw, PaneSurface, Painter, Renderer};
use beacon_ui::{self as ui, El, Frame, Id, TextInput};
use beacon_vt::{KeyEncoder, KeyInput, RenderState, Terminal};
use std::{
    io::{Read, Write},
    sync::{Arc, mpsc},
    thread,
};

/// Most palette rows shown at once.
const PALETTE_ROWS: usize = 9;

// Element ids.
const ID_NEW_TAB: Id = 1;
const ID_DRAG: Id = 2;
const ID_MINIMIZE: Id = 3;
const ID_MAXIMIZE: Id = 4;
const ID_CLOSE: Id = 5;
const ID_PANE: Id = 6;
const ID_SCRIM: Id = 7;
const ID_PALETTE: Id = 8;
const ID_TAB: Id = 1_000;
const ID_TAB_CLOSE: Id = 2_000_000;
const ID_PALETTE_ITEM: Id = 3_000_000;

/// Something the user asked for, by click, shortcut or palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    NewTab,
    SelectTab(usize),
    CloseTab(usize),
    NextTab,
    PrevTab,
    ToggleShader,
    TogglePalette,
    DragWindow,
    Minimize,
    ToggleMaximize,
    CloseWindow,
}

/// Editing and navigation keys the palette understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKey {
    Up,
    Down,
    Enter,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
}

/// One shell: PTY, terminal state and the last captured frame.
pub struct Session {
    pub term: Terminal,
    frame: RenderState,
    keys: KeyEncoder,
    pub pty: Pty,
    writer: Box<dyn Write + Send>,
    rx: mpsc::Receiver<Vec<u8>>,
    grid: (u16, u16),
}

impl Session {
    fn spawn(cmd: &str, grid: (u16, u16), theme: &Theme, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
        let mut pty = Pty::spawn(&SpawnOptions {
            command_line: cmd.into(),
            cwd: None,
            env: vec![("TERM".into(), "xterm-256color".into()), ("COLORTERM".into(), "truecolor".into())],
            cols: grid.0,
            rows: grid.1,
        })?;
        let mut reader = pty.take_reader().unwrap();
        let writer = pty.take_writer().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
                wake();
            }
        });
        let mut term = Terminal::new(grid.0, grid.1).map_err(std::io::Error::other)?;
        term.write(format!("\x1b]10;#{:06x}\x07\x1b]11;#{:06x}\x07", theme.term_fg, theme.term_bg).as_bytes());
        Ok(Session { term, frame: RenderState::new().map_err(std::io::Error::other)?, keys: KeyEncoder::new().map_err(std::io::Error::other)?, pty, writer, rx, grid })
    }

    /// Feed pending PTY output to the terminal. Returns true if any arrived.
    fn pump(&mut self) -> bool {
        let mut any = false;
        while let Ok(chunk) = self.rx.try_recv() {
            self.term.write(&chunk);
            any = true;
        }
        any
    }

    fn resize(&mut self, grid: (u16, u16), cell: (u32, u32)) {
        if grid != self.grid && grid.0 > 0 && grid.1 > 0 {
            self.grid = grid;
            let _ = self.pty.resize(grid.0, grid.1);
            let _ = self.term.resize(grid.0, grid.1, cell.0, cell.1);
        }
    }

    pub fn key(&mut self, input: &KeyInput<'_>) {
        let mut bytes = Vec::new();
        if self.keys.encode(&self.term, input, &mut bytes).is_ok() && !bytes.is_empty() {
            let _ = self.writer.write_all(&bytes);
        }
    }

    /// Send text that did not come from a key press (input method commit).
    fn text(&mut self, text: &str) {
        let _ = self.writer.write_all(text.as_bytes());
    }
}

pub struct Tab {
    pub session: Session,
    number: usize,
}

impl Tab {
    fn title(&self) -> String {
        let raw = self.session.term.title().unwrap_or_else(|| format!("Terminal {}", self.number));
        // Show the last path component of titles such as C:\WINDOWS\system32\cmd.exe.
        raw.rsplit(['\\', '/']).next().filter(|s| !s.is_empty()).unwrap_or(&raw).to_string()
    }
}

#[derive(Default)]
pub struct Palette {
    pub input: TextInput,
    selected: usize,
}

struct Entry {
    label: String,
    hint: &'static str,
    action: Action,
}

/// Every word of the query appears somewhere in the label, ignoring case.
fn matches(query: &str, label: &str) -> bool {
    let label = label.to_lowercase();
    query.split_whitespace().all(|word| label.contains(&word.to_lowercase()))
}

pub struct Shell {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub painter: Painter,
    pub theme: Theme,
    pub palette: Option<Palette>,
    pane: Option<PaneSurface>,
    chrome: Vec<Instance>,
    overlay: Vec<Instance>,
    frame: Frame,
    overlay_frame: Frame,
    pub pointer: Option<(f32, f32)>,
    pub shader_on: bool,
    /// Opacity of the window and terminal background, 0.0 to 1.0.
    pub opacity: f32,
    /// Opacity of the active tab's highlight, 0.0 to 1.0.
    pub tab_opacity: f32,
    pub maximized: bool,
    /// Physical pixels per logical pixel.
    scale: f32,
    /// Space between the pane's edge and the terminal grid, logical pixels.
    padding: f32,
    size: (u32, u32),
    default_cmd: String,
    wake: Arc<dyn Fn() + Send + Sync>,
    next_number: usize,
}

impl Shell {
    pub fn new(config: &Config, scale: f32, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Shell {
            tabs: Vec::new(),
            active: 0,
            painter: Painter::new(config.font.size * scale, config.fonts()),
            theme: config.theme(),
            palette: None,
            pane: None,
            chrome: Vec::new(),
            overlay: Vec::new(),
            frame: Frame::default(),
            overlay_frame: Frame::default(),
            pointer: None,
            shader_on: config.window.shader,
            opacity: config.window.opacity,
            tab_opacity: config.window.tab_opacity,
            maximized: false,
            scale,
            padding: config.window.padding,
            size: (0, 0),
            default_cmd: config.shell.clone(),
            wake,
            next_number: 1,
        }
    }

    pub fn new_tab(&mut self, cmd: Option<&str>) {
        let grid = self.tabs.get(self.active).map(|t| t.session.grid).unwrap_or((80, 24));
        match Session::spawn(cmd.unwrap_or(&self.default_cmd), grid, &self.theme, self.wake.clone()) {
            Ok(session) => {
                self.tabs.push(Tab { session, number: self.next_number });
                self.next_number += 1;
                self.active = self.tabs.len() - 1;
            }
            Err(e) => eprintln!("beacon: could not start shell: {e}"),
        }
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        let _ = tab.session.pty.kill();
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    pub fn next_tab(&mut self, step: isize) {
        let n = self.tabs.len() as isize;
        if n > 0 {
            self.active = (self.active as isize + step).rem_euclid(n) as usize;
        }
    }

    pub fn active_session(&mut self) -> Option<&mut Session> {
        self.tabs.get_mut(self.active).map(|t| &mut t.session)
    }

    /// Read output from every tab and drop tabs whose shell exited.
    /// Returns true if anything changed on screen.
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        for tab in &mut self.tabs {
            changed |= tab.session.pump();
        }
        let exited: Vec<usize> = self.tabs.iter().enumerate().filter(|(_, t)| t.session.pty.try_wait().ok().flatten().is_some()).map(|(i, _)| i).collect();
        for i in exited.into_iter().rev() {
            self.close_tab(i);
            changed = true;
        }
        changed
    }

    // ------------------------------------------------------------ palette

    pub fn toggle_palette(&mut self) {
        self.palette = if self.palette.is_some() { None } else { Some(Palette::default()) };
    }

    /// The commands matching `query`, in display order.
    fn entries(&self, query: &str) -> Vec<Entry> {
        let fixed = [
            ("New tab", "Ctrl+Shift+T", Action::NewTab),
            ("Close tab", "Ctrl+Shift+W", Action::CloseTab(self.active)),
            ("Next tab", "Ctrl+Tab", Action::NextTab),
            ("Previous tab", "Ctrl+Shift+Tab", Action::PrevTab),
            (if self.shader_on { "Turn shader effect off" } else { "Turn shader effect on" }, "F12", Action::ToggleShader),
            (if self.maximized { "Restore window" } else { "Maximize window" }, "", Action::ToggleMaximize),
            ("Minimize window", "", Action::Minimize),
            ("Quit Beacon", "", Action::CloseWindow),
        ];
        let mut all: Vec<Entry> = fixed.into_iter().map(|(label, hint, action)| Entry { label: label.into(), hint, action }).collect();
        all.extend(self.tabs.iter().enumerate().map(|(i, tab)| Entry { label: format!("Go to tab {}: {}", i + 1, tab.title()), hint: "", action: Action::SelectTab(i) }));
        all.retain(|e| matches(query, &e.label));
        all
    }

    /// Text typed or committed by an input method: goes to the palette
    /// when it is open, otherwise to the active terminal.
    pub fn text(&mut self, text: &str) {
        if let Some(p) = &mut self.palette {
            p.input.insert(text);
            p.selected = 0;
        } else if let Some(s) = self.active_session() {
            s.text(text);
        }
    }

    /// Text an input method is still composing (palette only for now).
    pub fn preedit(&mut self, text: &str) {
        if let Some(p) = &mut self.palette {
            p.input.preedit = text.to_string();
        }
    }

    /// Handle a key while the palette is open. Returns the action to run.
    pub fn palette_key(&mut self, key: EditKey) -> Option<Action> {
        let query = self.palette.as_ref()?.input.text().to_string();
        let entries = self.entries(&query);
        let p = self.palette.as_mut()?;
        let n = entries.len().max(1);
        match key {
            EditKey::Escape => return Some(Action::TogglePalette),
            EditKey::Enter => return entries.get(p.selected).map(|e| e.action),
            EditKey::Up => p.selected = (p.selected + n - 1) % n,
            EditKey::Down => p.selected = (p.selected + 1) % n,
            EditKey::Left => p.input.left(),
            EditKey::Right => p.input.right(),
            EditKey::Home => p.input.home(),
            EditKey::End => p.input.end(),
            EditKey::Backspace => {
                p.input.backspace();
                p.selected = 0;
            }
            EditKey::Delete => {
                p.input.delete();
                p.selected = 0;
            }
        }
        None
    }

    /// The action under a point, from the last rendered frame. While the
    /// palette is open it is modal: the chrome behind it does not respond.
    pub fn action_at(&self, x: f32, y: f32) -> Option<Action> {
        if let Some(p) = &self.palette {
            return match self.overlay_frame.hit(x, y)? {
                ID_SCRIM => Some(Action::TogglePalette),
                id if id >= ID_PALETTE_ITEM => self.entries(p.input.text()).get((id - ID_PALETTE_ITEM) as usize).map(|e| e.action),
                _ => None,
            };
        }
        Some(match self.frame.hit(x, y)? {
            ID_NEW_TAB => Action::NewTab,
            ID_DRAG => Action::DragWindow,
            ID_MINIMIZE => Action::Minimize,
            ID_MAXIMIZE => Action::ToggleMaximize,
            ID_CLOSE => Action::CloseWindow,
            id if id >= ID_TAB_CLOSE => Action::CloseTab((id - ID_TAB_CLOSE) as usize),
            id if id >= ID_TAB => Action::SelectTab((id - ID_TAB) as usize),
            _ => return None,
        })
    }

    // -------------------------------------------------------------- trees

    fn icon(&self, glyph: &str, px: f32, color: ui::Color) -> El {
        ui::text(glyph, px * self.scale, color).font(Font::Icons)
    }

    fn chrome_tree(&self) -> El {
        let (s, t) = (self.scale, &self.theme);

        // Fit the tabs between the fixed parts of the bar. When they get
        // crowded, inactive tabs lose their close button; when even that
        // is not enough, show the tabs around the active one and a count
        // of the rest.
        let n = self.tabs.len();
        let gap = 4.0 * s;
        let mut avail = self.size.0 as f32 - 244.0 * s;
        let compact = avail / (n.max(1) as f32) < 110.0 * s;
        // The active tab keeps room for some of its title and its close button.
        let active_extra = if compact { 52.0 * s } else { 0.0 };
        avail -= active_extra;
        let min_w = if compact { 48.0 * s } else { 72.0 * s };
        let fits = |space: f32| (((space + gap) / (min_w + gap)).floor().max(1.0)) as usize;
        let visible = if n <= fits(avail) { n } else { fits(avail - 40.0 * s).min(n) };
        let first = (self.active + 1).saturating_sub(visible).min(n - visible);

        let tab_bg = [t.tab_active[0], t.tab_active[1], t.tab_active[2], self.tab_opacity];
        let tabs = self.tabs.iter().enumerate().skip(first).take(visible).map(|(i, tab)| {
            let active = i == self.active;
            let mut el = ui::row()
                .id(ID_TAB + i as Id)
                .h(30.0 * s)
                .shrink()
                .min_w(if active { min_w + active_extra } else { min_w })
                .max_w(220.0 * s)
                .pad(if compact { 10.0 * s } else { 12.0 * s }, 0.0)
                .gap(if compact { 6.0 * s } else { 10.0 * s })
                .radius(7.0 * s)
                .hover_bg(if active { tab_bg } else { t.hover })
                .child(El::default().w(6.0 * s).h(6.0 * s).radius(3.0 * s).bg(if active { t.accent } else { [t.text_dim[0], t.text_dim[1], t.text_dim[2], 0.5] }))
                .child(ui::text(tab.title(), 12.5 * s, if active { t.text } else { t.text_dim }).truncate());
            if active || !compact {
                el = el.child(ui::row().id(ID_TAB_CLOSE + i as Id).w(18.0 * s).h(18.0 * s).center().radius(4.0 * s).hover_bg(t.hover_strong).child(self.icon("\u{E8BB}", 8.0, t.text_dim)));
            }
            if active {
                el = el.bg(tab_bg);
            }
            el
        });
        let hidden = n - visible;
        let more = (hidden > 0).then(|| ui::row().w(36.0 * s).h(30.0 * s).center().child(ui::text(format!("+{hidden}"), 12.0 * s, t.text_dim)));

        let window_button = |id: Id, glyph: &str, hover: ui::Color| ui::row().id(id).w(46.0 * s).fill_h().center().hover_bg(hover).hover_fg(t.text).child(self.icon(glyph, 10.0, t.text_dim));

        let title_bar = ui::row()
            .h(40.0 * s)
            .gap(4.0 * s)
            .child(El::default().w(4.0 * s))
            .children(tabs)
            .children(more)
            .child(ui::row().id(ID_NEW_TAB).w(30.0 * s).h(30.0 * s).center().radius(7.0 * s).hover_bg(t.hover).child(self.icon("\u{E710}", 10.0, t.text_dim)))
            .child(ui::spacer().min_w(48.0 * s).fill_h().id(ID_DRAG))
            .child(window_button(ID_MINIMIZE, "\u{E921}", t.hover))
            .child(window_button(ID_MAXIMIZE, if self.maximized { "\u{E923}" } else { "\u{E922}" }, t.hover))
            .child(window_button(ID_CLOSE, "\u{E8BB}", t.danger));

        ui::col().bg([t.chrome[0], t.chrome[1], t.chrome[2], self.opacity]).child(title_bar).child(ui::slot(ID_PANE))
    }

    fn palette_tree(&self, p: &Palette) -> El {
        let (s, t) = (self.scale, &self.theme);
        let entries = self.entries(p.input.text());
        let width = (560.0 * s).min(self.size.0 as f32 - 32.0 * s).max(120.0 * s);

        let mut field = ui::row().h(48.0 * s).pad(16.0 * s, 0.0).child(self.icon("\u{E721}", 13.0, t.text_dim)).child(El::default().w(12.0 * s));
        let empty = p.input.text().is_empty() && p.input.preedit.is_empty();
        if !p.input.before_caret().is_empty() {
            field = field.child(ui::text(p.input.before_caret(), 14.0 * s, t.text));
        }
        if !p.input.preedit.is_empty() {
            field = field.child(ui::text(p.input.preedit.as_str(), 14.0 * s, t.accent));
        }
        field = field.child(El::default().w((1.5 * s).round().max(1.0)).h(18.0 * s).bg(t.accent));
        if empty {
            field = field.child(El::default().w(2.0 * s)).child(ui::text("Type a command", 14.0 * s, t.text_dim).truncate());
        } else if !p.input.after_caret().is_empty() {
            field = field.child(ui::text(p.input.after_caret(), 14.0 * s, t.text).truncate());
        }

        // As many rows as the window has room for; keep the selected one in view.
        let room = ((self.size.1 as f32 - 150.0 * s) / (36.0 * s)).floor().max(1.0) as usize;
        let shown = PALETTE_ROWS.min(room);
        let first = (p.selected + 1).saturating_sub(shown);
        let rows = entries.iter().enumerate().skip(first).take(shown).map(|(i, e)| {
            let mut row = ui::row().id(ID_PALETTE_ITEM + i as Id).h(34.0 * s).pad(12.0 * s, 0.0).gap(12.0 * s).radius(6.0 * s).hover_bg(t.hover).child(ui::text(e.label.as_str(), 13.0 * s, t.text).truncate()).child(ui::spacer());
            if !e.hint.is_empty() {
                row = row.child(ui::text(e.hint, 11.5 * s, t.text_dim));
            }
            if i == p.selected {
                row = row.bg(t.selected);
            }
            row
        });
        let mut list = ui::col().pad(6.0 * s, 6.0 * s).gap(2.0 * s).children(rows);
        if entries.is_empty() {
            list = list.child(ui::row().h(34.0 * s).pad(12.0 * s, 0.0).child(ui::text("No matching commands", 13.0 * s, t.text_dim)));
        }

        let panel = ui::col().id(ID_PALETTE).w(width).bg(t.panel).radius(10.0 * s).border(1.0, t.panel_border).child(field).child(El::default().h(1.0).bg(t.panel_border)).child(list);
        ui::col().id(ID_SCRIM).align_center().bg(t.scrim).child(El::default().h(72.0 * s)).child(panel)
    }

    /// Draw the whole window into `target`.
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, renderer: &mut Renderer, target: &wgpu::TextureView, size: (u32, u32), time: f32) {
        self.size = size;
        let window = (size.0 as f32, size.1 as f32);

        // 1. Chrome and, above it, the palette: layout, paint, hit maps.
        let tree = self.chrome_tree();
        self.chrome.clear();
        let chrome_pointer = if self.palette.is_some() { None } else { self.pointer };
        self.frame = ui::render(&tree, window, chrome_pointer, &mut self.painter.glyphs, &mut self.chrome);
        self.overlay.clear();
        self.overlay_frame = Frame::default();
        if let Some(p) = &self.palette {
            let tree = self.palette_tree(p);
            self.overlay_frame = ui::render(&tree, window, self.pointer, &mut self.painter.glyphs, &mut self.overlay);
        }
        let pane_rect = self.frame.slot(ID_PANE).unwrap_or_default();
        let pane_size = (pane_rect.w.max(1.0) as u32, pane_rect.h.max(1.0) as u32);

        // 2. Active terminal: fit the grid to the pane and paint its cells.
        let pad = (self.padding * self.scale).round();
        let m = self.painter.glyphs.metrics;
        let chrome = [self.theme.chrome[0], self.theme.chrome[1], self.theme.chrome[2]];
        let mut clear = chrome;
        let mut have_pane = false;
        if let Some(tab) = self.tabs.get_mut(self.active) {
            let cols = ((pane_rect.w - 2.0 * pad) / m.w).floor().max(2.0) as u16;
            let rows = ((pane_rect.h - 2.0 * pad) / m.h).floor().max(1.0) as u16;
            tab.session.resize((cols, rows), (m.w as u32, m.h as u32));
            if tab.session.frame.update(&tab.session.term).is_ok()
                && let Ok(bg) = self.painter.paint(&mut tab.session.frame, [pad, pad])
            {
                clear = bg;
                have_pane = true;
            }
        }

        // 3. GPU: glyphs, pane texture, then the window.
        renderer.upload_atlas(queue, &mut self.painter.glyphs);
        let pane = self.pane.get_or_insert_with(|| renderer.create_pane(device, pane_size));
        if have_pane {
            renderer.render_pane(device, queue, pane, pane_size, &self.painter.instances, clear, self.opacity);
        }
        let panes = if have_pane { vec![PaneDraw { surface: pane, rect: [pane_rect.x, pane_rect.y, pane_rect.w, pane_rect.h], shader: self.shader_on }] } else { Vec::new() };
        renderer.compose(device, queue, target, size, &self.chrome, &panes, &self.overlay, time);
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn palette_filter_matches_all_words_in_any_order() {
        assert!(matches("", "New tab"));
        assert!(matches("tab new", "New tab"));
        assert!(matches("SHAD", "Turn shader effect on"));
        assert!(!matches("tab quit", "New tab"));
    }
}
