//! The window's contents: tabs, their sessions, the chrome UI tree, and
//! frame composition. Independent of the windowing library so the same
//! code renders on screen and headlessly.

use beacon_pty::{Pty, SpawnOptions};
use beacon_render::{Font, Fonts, Instance, PaneDraw, PaneSurface, Painter, Renderer};
use beacon_ui::{self as ui, El, Frame, Id, rgb, rgba};
use beacon_vt::{KeyEncoder, KeyInput, RenderState, Terminal};
use std::{
    io::{Read, Write},
    sync::{Arc, mpsc},
    thread,
};

const FONT_PX: f32 = 16.0;
/// Space between the pane's edge and the terminal grid, in logical pixels.
const PANE_PAD: f32 = 10.0;

// Theme (until themes are configurable).
const CHROME: ui::Color = rgb(0x070b17);
const TERM_BG: &str = "#0b1020";
const TERM_FG: &str = "#d6deeb";
const TAB_ACTIVE: ui::Color = rgb(0x1a2238);
const HOVER: ui::Color = rgba(0xffffff, 0.07);
const TEXT: ui::Color = rgb(0xd6deeb);
const TEXT_DIM: ui::Color = rgb(0x7a86a8);
const ACCENT: ui::Color = rgb(0x82aaff);
const DANGER: ui::Color = rgb(0xe5484d);

// Element ids.
const ID_NEW_TAB: Id = 1;
const ID_DRAG: Id = 2;
const ID_MINIMIZE: Id = 3;
const ID_MAXIMIZE: Id = 4;
const ID_CLOSE: Id = 5;
const ID_PANE: Id = 6;
const ID_TAB: Id = 1_000;
const ID_TAB_CLOSE: Id = 2_000_000;

/// What a click on the chrome means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    NewTab,
    SelectTab(usize),
    CloseTab(usize),
    DragWindow,
    Minimize,
    ToggleMaximize,
    CloseWindow,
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
    fn spawn(cmd: &str, grid: (u16, u16), wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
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
        term.write(format!("\x1b]10;{TERM_FG}\x07\x1b]11;{TERM_BG}\x07").as_bytes());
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
}

pub struct Tab {
    pub session: Session,
    number: usize,
}

impl Tab {
    fn title(&self) -> String {
        let raw = self.session.term.title().unwrap_or_else(|| format!("Terminal {}", self.number));
        // Show the last path component of long titles such as C:\WINDOWS\system32\cmd.exe.
        let short = raw.rsplit(['\\', '/']).next().filter(|s| !s.is_empty()).unwrap_or(&raw);
        let mut out: String = short.chars().take(28).collect();
        if short.chars().count() > 28 {
            out.push('…');
        }
        out
    }
}

pub struct Shell {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub painter: Painter,
    pane: Option<PaneSurface>,
    chrome: Vec<Instance>,
    frame: Frame,
    pub pointer: Option<(f32, f32)>,
    pub shader_on: bool,
    pub maximized: bool,
    /// Physical pixels per logical pixel.
    scale: f32,
    default_cmd: String,
    wake: Arc<dyn Fn() + Send + Sync>,
    next_number: usize,
}

impl Shell {
    pub fn new(default_cmd: String, scale: f32, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Shell {
            tabs: Vec::new(),
            active: 0,
            painter: Painter::new(FONT_PX * scale, Fonts::platform_default()),
            pane: None,
            chrome: Vec::new(),
            frame: Frame::default(),
            pointer: None,
            shader_on: false,
            maximized: false,
            scale,
            default_cmd,
            wake,
            next_number: 1,
        }
    }

    pub fn new_tab(&mut self, cmd: Option<&str>) {
        let grid = self.tabs.get(self.active).map(|t| t.session.grid).unwrap_or((80, 24));
        match Session::spawn(cmd.unwrap_or(&self.default_cmd), grid, self.wake.clone()) {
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

    /// The chrome action under a point, from the last rendered frame.
    pub fn action_at(&self, x: f32, y: f32) -> Option<Action> {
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

    fn tree(&self) -> El {
        let s = self.scale;
        let icon = |glyph: &str, px: f32, color| ui::text(glyph, px * s, color).font(Font::Icons);

        let tabs = self.tabs.iter().enumerate().map(|(i, tab)| {
            let active = i == self.active;
            let mut el = ui::row()
                .id(ID_TAB + i as Id)
                .h(30.0 * s)
                .pad(12.0 * s, 0.0)
                .gap(10.0 * s)
                .radius(7.0 * s)
                .hover_bg(if active { TAB_ACTIVE } else { HOVER })
                .child(ui::El::default().w(6.0 * s).h(6.0 * s).radius(3.0 * s).bg(if active { ACCENT } else { rgba(0x7a86a8, 0.5) }))
                .child(ui::text(tab.title(), 12.5 * s, if active { TEXT } else { TEXT_DIM }))
                .child(ui::row().id(ID_TAB_CLOSE + i as Id).w(18.0 * s).h(18.0 * s).center().radius(4.0 * s).hover_bg(rgba(0xffffff, 0.12)).child(icon("\u{E8BB}", 8.0, TEXT_DIM)));
            if active {
                el = el.bg(TAB_ACTIVE);
            }
            el
        });

        let window_button = |id: Id, glyph: &str, hover: ui::Color| ui::row().id(id).w(46.0 * s).fill_h().center().hover_bg(hover).hover_fg(TEXT).child(icon(glyph, 10.0, TEXT_DIM));

        let title_bar = ui::row()
            .h(40.0 * s)
            .gap(4.0 * s)
            .child(ui::El::default().w(4.0 * s))
            .children(tabs)
            .child(ui::row().id(ID_NEW_TAB).w(30.0 * s).h(30.0 * s).center().radius(7.0 * s).hover_bg(HOVER).child(icon("\u{E710}", 10.0, TEXT_DIM)))
            .child(ui::spacer().fill_h().id(ID_DRAG))
            .child(window_button(ID_MINIMIZE, "\u{E921}", HOVER))
            .child(window_button(ID_MAXIMIZE, if self.maximized { "\u{E923}" } else { "\u{E922}" }, HOVER))
            .child(window_button(ID_CLOSE, "\u{E8BB}", DANGER));

        ui::col().bg(CHROME).child(title_bar).child(ui::slot(ID_PANE))
    }

    /// Draw the whole window into `target`.
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, renderer: &mut Renderer, target: &wgpu::TextureView, size: (u32, u32), time: f32) {
        // 1. Chrome: layout, paint, hit map.
        let tree = self.tree();
        self.chrome.clear();
        self.frame = ui::render(&tree, (size.0 as f32, size.1 as f32), self.pointer, &mut self.painter.glyphs, &mut self.chrome);
        let pane_rect = self.frame.slot(ID_PANE).unwrap_or_default();
        let pane_size = (pane_rect.w.max(1.0) as u32, pane_rect.h.max(1.0) as u32);

        // 2. Active terminal: fit the grid to the pane and paint its cells.
        let pad = (PANE_PAD * self.scale).round();
        let m = self.painter.glyphs.metrics;
        let mut clear = [CHROME[0], CHROME[1], CHROME[2]];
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
            renderer.render_pane(device, queue, pane, pane_size, &self.painter.instances, clear);
        }
        let panes = if have_pane { vec![PaneDraw { surface: pane, rect: [pane_rect.x, pane_rect.y, pane_rect.w, pane_rect.h], shader: self.shader_on }] } else { Vec::new() };
        renderer.compose(device, queue, target, size, [CHROME[0], CHROME[1], CHROME[2]], &self.chrome, &panes, &[], time);
    }
}
