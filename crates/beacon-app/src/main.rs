//! Beacon desktop application.
//!
//!   beacon                       interactive window
//!   beacon --snapshot out.png    headless: render one frame of the whole window and save it
//!     [--cmd "<command line>"] [--wait-ms N] [--size WxH] [--tabs N] [--active N]
//!     [--hover X,Y] [--shader on|off] [--feed file] [--palette "query"] [--scroll rows] [--select c1,r1,c2,r2] [--split rdhjkl]
//!
//! Settings come from the config file (see config.example.toml);
//! `--config <file>` picks another one and `--config-path` prints the
//! default location. These flags override the file:
//!   --opacity 0.0..1.0           window and terminal background opacity
//!   --tab-opacity 0.0..1.0       opacity of the active tab's highlight
//!   --backdrop none|mica|acrylic|tabbed   what the OS draws behind it (Windows 11)
//!   --backend vulkan|dx12        override the graphics backend
//!   --pos X,Y                    initial window position (interactive only)
//!
//! Shortcuts (temporary, until keybindings are configurable):
//!   Ctrl+Shift+P command palette, Ctrl+Shift+T new tab,
//!   Ctrl+Shift+E split right, Ctrl+Shift+O split down, Alt+arrows move between
//!   panes, Ctrl+Shift+W close the pane (and the tab with its last pane), Ctrl+Tab / Ctrl+Shift+Tab switch,
//!   F12 toggle the post-process shader, Ctrl+Shift+C copy the selection,
//!   Ctrl+Shift+V or Shift+Insert paste, right-click copy (or paste if nothing is selected),
//!   Shift+PageUp / Shift+PageDown scroll. Hold Shift to keep the mouse from
//!   a program that tracks it.

mod config;
mod keymap;
mod panes;
mod shell;
mod theme;

use beacon_render::Renderer;
use beacon_vt::{KeyAction, KeyInput, mods};
use panes::{Dir, Move};
use shell::{Action, EditKey, Shell};
use config::Config;
use theme::Backdrop;
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    platform::modifier_supplement::KeyEventExtModifierSupplement,
    window::{CursorIcon, ResizeDirection, Window, WindowId},
};

async fn device(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: surface, ..Default::default() })
        .await
        .expect("no GPU adapter");
    let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.expect("no GPU device");
    (adapter, device, queue)
}

// ---------------------------------------------------------------- headless

struct SnapshotArgs {
    path: String,
    wait: Duration,
    size: (u32, u32),
    tabs: usize,
    active: Option<usize>,
    hover: Option<(f32, f32)>,
    /// Bytes fed straight to the active terminal, bypassing the PTY.
    feed: Option<Vec<u8>>,
    /// Open the command palette with this query typed in.
    palette: Option<String>,
    /// Rows to scroll up into the scrollback before the final frame.
    scroll: isize,
    /// Select from one viewport cell to another: col, row, col, row.
    select: Option<[u16; 4]>,
    /// Splits to make in the active tab: 'r' right, 'd' down, and
    /// 'h' 'j' 'k' 'l' to move focus left, down, up, right.
    split: String,
    config: Config,
}

fn snapshot(a: SnapshotArgs) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let (adapter, device, queue) = pollster::block_on(device(&instance, None));
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&device, format);
    let mut shell = Shell::new(&a.config, 1.0, Arc::new(|| {}));
    shell.new_tab(None);
    for _ in 1..a.tabs {
        shell.new_tab(None);
    }
    if let Some(i) = a.active {
        shell.select(i);
    }
    shell.pointer = a.hover;

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("snapshot"),
        size: wgpu::Extent3d { width: a.size.0, height: a.size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());

    // First frame sizes the terminals to the pane; then let the shells run.
    shell.render(&device, &queue, &mut renderer, &view, a.size, 0.0);
    for step in a.split.chars() {
        // Lay out between steps so directional focus sees real rectangles.
        shell.render(&device, &queue, &mut renderer, &view, a.size, 0.0);
        match step {
            'r' => shell.split(Dir::Right),
            'd' => shell.split(Dir::Down),
            'h' => shell.focus_move(Move::Left),
            'j' => shell.focus_move(Move::Down),
            'k' => shell.focus_move(Move::Up),
            'l' => shell.focus_move(Move::Right),
            other => panic!("unknown --split step {other}"),
        }
    }
    if let Some(bytes) = &a.feed {
        if let Some(s) = shell.active_session() {
            s.term.write(bytes);
        }
    } else {
        let deadline = Instant::now() + a.wait;
        while Instant::now() < deadline {
            shell.pump();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if a.scroll != 0
        && let Some(s) = shell.active_session()
    {
        s.term.scroll_rows(-a.scroll);
    }
    if let Some([c1, r1, c2, r2]) = a.select
        && let Some(s) = shell.active_session()
    {
        let m = (10.0, 21.0); // only the cell indices matter here
        let geometry = beacon_vt::SelectGeometry { columns: 500, cell_width: 10, padding_left: 0, height: 10_000 };
        let at = |c: u16, r: u16, dx: f32| beacon_vt::SelectPoint { col: c, row: r, x: c as f32 * m.0 + dx, y: r as f32 * m.1 + 5.0 };
        s.term.select_press(at(c1, r1, 1.0), 1);
        s.term.select_drag(at(c2, r2, 9.0), geometry, false);
        s.term.select_release(at(c2, r2, 9.0));
        println!("selected: {:?}", s.term.selection_text());
    }
    if let Some(query) = &a.palette {
        shell.toggle_palette();
        shell.text(query);
    }
    let t = Instant::now();
    shell.render(&device, &queue, &mut renderer, &view, a.size, 0.0);
    let frame_time = t.elapsed();

    let row = (a.size.0 * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (row * a.size.1) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(a.size.1) } },
        wgpu::Extent3d { width: a.size.0, height: a.size.1, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    let (tx, rx) = mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity((a.size.0 * a.size.1 * 4) as usize);
    for y in 0..a.size.1 {
        let s = (y * row) as usize;
        pixels.extend_from_slice(&data[s..s + (a.size.0 * 4) as usize]);
    }
    // The frame is premultiplied alpha; PNG stores straight alpha.
    for px in pixels.as_chunks_mut::<4>().0 {
        let alpha = px[3] as u32;
        if alpha > 0 && alpha < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(&a.path).expect("create png"));
    let mut enc = png::Encoder::new(file, a.size.0, a.size.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&pixels).unwrap();

    let info = adapter.get_info();
    println!("adapter: {} ({:?})  tabs: {}  frame (cpu side): {frame_time:?}", info.name, info.backend, shell.tabs.len());
    println!("wrote {}", a.path);
}

// ------------------------------------------------------------- interactive

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    shell: Shell,
}

struct App {
    proxy: EventLoopProxy<()>,
    config: Config,
    backend: Option<wgpu::Backends>,
    /// Initial window position in physical pixels, if given.
    position: Option<(i32, i32)>,
    gfx: Option<Gfx>,
    modifiers: ModifiersState,
    last_title_click: Option<Instant>,
    started: Instant,
}

fn mod_bits(modifiers: ModifiersState) -> u16 {
    let mut m = 0;
    for (on, bit) in [(modifiers.shift_key(), mods::SHIFT), (modifiers.control_key(), mods::CTRL), (modifiers.alt_key(), mods::ALT), (modifiers.super_key(), mods::SUPER)] {
        if on {
            m |= bit;
        }
    }
    m
}

fn copy_text(text: &str) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.set_text(text.to_owned());
    }
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok().filter(|t| !t.is_empty())
}

/// Translate a winit key event into libghostty's terms.
fn key_input<'a>(event: &'a winit::event::KeyEvent, modifiers: ModifiersState) -> Option<KeyInput<'a>> {
    let PhysicalKey::Code(code) = event.physical_key else { return None };
    let action = match (event.state, event.repeat) {
        (ElementState::Released, _) => KeyAction::Release,
        (ElementState::Pressed, true) => KeyAction::Repeat,
        (ElementState::Pressed, false) => KeyAction::Press,
    };
    // Control characters are the encoder's job, not text.
    let text = event.text.as_deref().filter(|t| t.chars().all(|c| !c.is_control()));
    let unshifted = match event.key_without_modifiers() {
        Key::Character(s) => s.chars().next().unwrap_or('\0'),
        _ => '\0',
    };
    let mut m = 0;
    for (on, bit) in [
        (modifiers.shift_key(), mods::SHIFT),
        (modifiers.control_key(), mods::CTRL),
        (modifiers.alt_key(), mods::ALT),
        (modifiers.super_key(), mods::SUPER),
    ] {
        if on {
            m |= bit;
        }
    }
    let mut consumed = 0;
    if let Some(t) = text {
        // AltGr arrives as Ctrl+Alt on Windows; when it produced text (for
        // example @ or # on a Turkish layout) it is not a shortcut.
        if m & (mods::CTRL | mods::ALT) == (mods::CTRL | mods::ALT) {
            m &= !(mods::CTRL | mods::ALT);
        }
        if m & mods::SHIFT != 0 && !t.starts_with(unshifted) {
            consumed |= mods::SHIFT;
        }
    }
    Some(KeyInput { key: keymap::ghostty_key(code), action, mods: m, consumed_mods: consumed, text, unshifted })
}

/// Which edge or corner of a borderless window the pointer is on.
fn resize_direction(pos: (f32, f32), size: (u32, u32), border: f32) -> Option<ResizeDirection> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (left, right) = (pos.0 < border, pos.0 >= w - border);
    let (top, bottom) = (pos.1 < border, pos.1 >= h - border);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (_, true, true, _) => ResizeDirection::NorthEast,
        (true, _, _, true) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::West,
        (_, true, ..) => ResizeDirection::East,
        (_, _, true, _) => ResizeDirection::North,
        (_, _, _, true) => ResizeDirection::South,
        _ => return None,
    })
}

fn resize_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::East | ResizeDirection::West => CursorIcon::EwResize,
        ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
    }
}

impl App {
    fn perform(&mut self, el: &ActiveEventLoop, action: Action) {
        let Some(g) = &mut self.gfx else { return };
        if action != Action::TogglePalette {
            g.shell.palette = None; // running anything dismisses the palette
        }
        match action {
            Action::TogglePalette => g.shell.toggle_palette(),
            Action::NextTab => g.shell.next_tab(1),
            Action::PrevTab => g.shell.next_tab(-1),
            Action::ToggleShader => g.shell.shader_on = !g.shell.shader_on,
            Action::NewTab => g.shell.new_tab(None),
            Action::SplitRight => g.shell.split(Dir::Right),
            Action::SplitDown => g.shell.split(Dir::Down),
            Action::ClosePane => g.shell.close_pane(),
            Action::FocusPane(towards) => g.shell.focus_move(towards),
            Action::SelectTab(i) => g.shell.select(i),
            Action::CloseTab(i) => g.shell.close_tab(i),
            Action::DragWindow => {
                let now = Instant::now();
                if self.last_title_click.is_some_and(|t| now - t < Duration::from_millis(400)) {
                    self.last_title_click = None;
                    g.window.set_maximized(!g.window.is_maximized());
                } else {
                    self.last_title_click = Some(now);
                    let _ = g.window.drag_window();
                }
            }
            Action::Minimize => g.window.set_minimized(true),
            Action::ToggleMaximize => g.window.set_maximized(!g.window.is_maximized()),
            Action::CloseWindow => el.exit(),
        }
        if g.shell.tabs.is_empty() {
            el.exit();
        }
        g.window.request_redraw();
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let look = self.config.window;
        let mut attrs = Window::default_attributes().with_title("Beacon").with_decorations(false).with_transparent(look.translucent()).with_inner_size(winit::dpi::LogicalSize::new(1100.0, 700.0));
        if let Some((x, y)) = self.position {
            attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        if let Some(backends) = self.backend {
            desc.backends = backends;
        }
        #[cfg(windows)]
        {
            use winit::platform::windows::{BackdropType, WindowAttributesExtWindows};
            attrs = attrs.with_undecorated_shadow(true);
            if look.translucent() {
                // Per-pixel alpha on Windows needs a DirectComposition swap
                // chain, which only the DX12 backend provides.
                attrs = attrs.with_no_redirection_bitmap(true).with_system_backdrop(match look.backdrop {
                    Backdrop::None => BackdropType::None,
                    Backdrop::Mica => BackdropType::MainWindow,
                    Backdrop::Acrylic => BackdropType::TransientWindow,
                    Backdrop::Tabbed => BackdropType::TabbedWindow,
                });
                if self.backend.is_none() {
                    desc.backends = wgpu::Backends::DX12;
                }
                desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
            }
        }
        let window = Arc::new(el.create_window(attrs).unwrap());
        window.set_ime_allowed(true);
        let instance = wgpu::Instance::new(desc);
        let surface = instance.create_surface(window.clone()).unwrap();
        let (adapter, device, queue) = pollster::block_on(device(&instance, Some(&surface)));
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps.formats.iter().copied().find(|f| f.remove_srgb_suffix() == *f).unwrap_or(caps.formats[0]);
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).unwrap();
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        let mut opacity = look.opacity.clamp(0.0, 1.0);
        if look.translucent() {
            if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
            } else {
                eprintln!("beacon: this graphics backend cannot present a translucent window (offers {:?}); drawing opaque", caps.alpha_modes);
                opacity = 1.0;
            }
        }
        if std::env::var_os("BEACON_DEBUG_GPU").is_some() {
            let info = adapter.get_info();
            eprintln!("gpu: {} ({:?})  format {:?}  alpha modes {:?}  using {:?}", info.name, info.backend, format, caps.alpha_modes, config.alpha_mode);
        }
        surface.configure(&device, &config);

        let renderer = Renderer::new(&device, format);
        let proxy = self.proxy.clone();
        let mut shell = Shell::new(
            &self.config,
            window.scale_factor() as f32,
            Arc::new(move || {
                let _ = proxy.send_event(());
            }),
        );
        shell.opacity = opacity;
        shell.new_tab(None);
        self.gfx = Some(Gfx { window, surface, config, device, queue, renderer, shell });
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        let Some(g) = &mut self.gfx else { return };
        if g.shell.pump() {
            g.window.request_redraw();
        }
        if g.shell.tabs.is_empty() {
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(g) = &mut self.gfx else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                g.config.width = size.width;
                g.config.height = size.height;
                g.surface.configure(&g.device, &g.config);
                g.shell.maximized = g.window.is_maximized();
                g.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let pos = (position.x as f32, position.y as f32);
                g.shell.pointer = Some(pos);
                let border = 6.0 * g.window.scale_factor() as f32;
                let dir = if g.window.is_maximized() { None } else { resize_direction(pos, (g.config.width, g.config.height), border) };
                let over_divider = g.shell.divider_hover().map(|d| if d == Dir::Right { CursorIcon::EwResize } else { CursorIcon::NsResize });
                g.window.set_cursor(dir.map(resize_cursor).or(over_divider).unwrap_or(CursorIcon::Default));
                g.shell.mouse(beacon_vt::MouseAction::Motion, None, mod_bits(self.modifiers));
                g.window.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                g.shell.pointer = None;
                g.window.request_redraw();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let Some(pos) = g.shell.pointer else { return };
                let border = 6.0 * g.window.scale_factor() as f32;
                if !g.window.is_maximized()
                    && let Some(dir) = resize_direction(pos, (g.config.width, g.config.height), border)
                {
                    let _ = g.window.drag_resize_window(dir);
                    return;
                }
                if let Some(action) = g.shell.action_at(pos.0, pos.1) {
                    self.perform(el, action);
                } else {
                    g.shell.mouse(beacon_vt::MouseAction::Press, Some(beacon_vt::MouseButton::Left), mod_bits(self.modifiers));
                    g.window.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => beacon_vt::MouseButton::Left,
                    MouseButton::Right => beacon_vt::MouseButton::Right,
                    MouseButton::Middle => beacon_vt::MouseButton::Middle,
                    _ => return,
                };
                let action = if state == ElementState::Pressed { beacon_vt::MouseAction::Press } else { beacon_vt::MouseAction::Release };
                let consumed = g.shell.mouse(action, Some(button), mod_bits(self.modifiers));
                // Right click: copy the selection, or paste when there is none.
                if !consumed && button == beacon_vt::MouseButton::Right && state == ElementState::Pressed && g.shell.pointer_in_pane() {
                    if let Some(text) = g.shell.selection_text() {
                        copy_text(&text);
                        g.shell.clear_selection();
                    } else if let Some(text) = clipboard_text() {
                        g.shell.paste(&text);
                    }
                }
                g.window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let rows = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * 3.0,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / g.shell.painter.glyphs.metrics.h,
                };
                g.shell.wheel(rows, mod_bits(self.modifiers));
                g.window.request_redraw();
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                g.shell.text(&text);
                g.window.request_redraw();
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                g.shell.preedit(&text);
                g.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let (ctrl, shift) = (self.modifiers.control_key(), self.modifiers.shift_key());
                if event.state == ElementState::Pressed && ctrl && shift && event.physical_key == PhysicalKey::Code(KeyCode::KeyP) {
                    self.perform(el, Action::TogglePalette);
                    return;
                }
                if g.shell.palette.is_some() {
                    // The palette has keyboard focus; nothing reaches the terminal.
                    if event.state != ElementState::Pressed {
                        return;
                    }
                    let key = match &event.logical_key {
                        Key::Named(NamedKey::Escape) => Some(EditKey::Escape),
                        Key::Named(NamedKey::Enter) => Some(EditKey::Enter),
                        Key::Named(NamedKey::ArrowUp) => Some(EditKey::Up),
                        Key::Named(NamedKey::ArrowDown) => Some(EditKey::Down),
                        Key::Named(NamedKey::ArrowLeft) => Some(EditKey::Left),
                        Key::Named(NamedKey::ArrowRight) => Some(EditKey::Right),
                        Key::Named(NamedKey::Home) => Some(EditKey::Home),
                        Key::Named(NamedKey::End) => Some(EditKey::End),
                        Key::Named(NamedKey::Backspace) => Some(EditKey::Backspace),
                        Key::Named(NamedKey::Delete) => Some(EditKey::Delete),
                        _ => None,
                    };
                    let mut action = None;
                    if let Some(key) = key {
                        action = g.shell.palette_key(key);
                    } else if let Some(text) = event.text.as_deref().filter(|t| t.chars().all(|c| !c.is_control())) {
                        g.shell.text(text);
                    }
                    g.window.request_redraw();
                    if let Some(action) = action {
                        self.perform(el, action);
                    }
                    return;
                }
                if event.state == ElementState::Pressed {
                    let shortcut = match event.physical_key {
                        PhysicalKey::Code(KeyCode::KeyT) if ctrl && shift => Some(Action::NewTab),
                        PhysicalKey::Code(KeyCode::KeyW) if ctrl && shift => Some(Action::ClosePane),
                        PhysicalKey::Code(KeyCode::KeyE) if ctrl && shift => Some(Action::SplitRight),
                        PhysicalKey::Code(KeyCode::KeyO) if ctrl && shift => Some(Action::SplitDown),
                        PhysicalKey::Code(code @ (KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown)) if self.modifiers.alt_key() && !ctrl && !shift => Some(Action::FocusPane(match code {
                            KeyCode::ArrowLeft => Move::Left,
                            KeyCode::ArrowRight => Move::Right,
                            KeyCode::ArrowUp => Move::Up,
                            _ => Move::Down,
                        })),
                        PhysicalKey::Code(KeyCode::KeyC) if ctrl && shift => {
                            if let Some(text) = g.shell.selection_text() {
                                copy_text(&text);
                            }
                            return;
                        }
                        PhysicalKey::Code(KeyCode::KeyV) if ctrl && shift => {
                            if let Some(text) = clipboard_text() {
                                g.shell.paste(&text);
                            }
                            return;
                        }
                        PhysicalKey::Code(KeyCode::Insert) if shift && !ctrl => {
                            if let Some(text) = clipboard_text() {
                                g.shell.paste(&text);
                            }
                            return;
                        }
                        PhysicalKey::Code(code @ (KeyCode::PageUp | KeyCode::PageDown)) if shift && !ctrl => {
                            g.shell.scroll_pages(if code == KeyCode::PageUp { -1 } else { 1 });
                            g.window.request_redraw();
                            return;
                        }
                        PhysicalKey::Code(KeyCode::Tab) if ctrl => {
                            g.shell.next_tab(if shift { -1 } else { 1 });
                            g.window.request_redraw();
                            return;
                        }
                        PhysicalKey::Code(KeyCode::F12) => {
                            g.shell.shader_on = !g.shell.shader_on;
                            g.window.request_redraw();
                            return;
                        }
                        _ => None,
                    };
                    if let Some(action) = shortcut {
                        self.perform(el, action);
                        return;
                    }
                }
                if let Some(input) = key_input(&event, self.modifiers)
                    && let Some(session) = g.shell.active_session()
                {
                    session.key(&input);
                }
            }
            WindowEvent::RedrawRequested => {
                g.shell.pump();
                let animating = g.shell.tick();
                let frame = match g.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    _ => {
                        g.surface.configure(&g.device, &g.config);
                        g.window.request_redraw();
                        return;
                    }
                };
                let view = frame.texture.create_view(&Default::default());
                g.shell.render(&g.device, &g.queue, &mut g.renderer, &view, (g.config.width, g.config.height), self.started.elapsed().as_secs_f32());
                g.window.pre_present_notify();
                g.queue.present(frame);
                if g.shell.shader_on || animating {
                    g.window.request_redraw(); // the effect animates, or a drag is autoscrolling
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let pair = |s: String, sep: char| s.split_once(sep).map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
    if args.iter().any(|a| a == "--config-path") {
        match Config::default_path() {
            Some(p) => println!("{}", p.display()),
            None => eprintln!("beacon: no configuration directory on this system"),
        }
        return;
    }
    // The file first, then command-line flags on top of it.
    let mut config = Config::load(get("--config").as_deref().map(std::path::Path::new));
    if let Some(cmd) = get("--cmd") {
        config.shell = cmd;
    }
    if let Some(v) = get("--opacity").and_then(|s| s.parse().ok()) {
        config.window.opacity = v;
    }
    if let Some(v) = get("--tab-opacity").and_then(|s| s.parse().ok()) {
        config.window.tab_opacity = v;
    }
    if let Some(s) = get("--backdrop") {
        config.window.backdrop = Backdrop::parse(&s).unwrap_or_else(|| panic!("unknown --backdrop {s}"));
    }
    if let Some(s) = get("--shader") {
        config.window.shader = s == "on";
    }
    config.normalize();
    let backend = get("--backend").map(|s| match s.as_str() {
        "vulkan" => wgpu::Backends::VULKAN,
        "dx12" => wgpu::Backends::DX12,
        other => panic!("unknown --backend {other}"),
    });

    if let Some(path) = get("--snapshot") {
        snapshot(SnapshotArgs {
            path,
            wait: Duration::from_millis(get("--wait-ms").and_then(|s| s.parse().ok()).unwrap_or(1500)),
            size: get("--size").and_then(|s| s.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap()))).unwrap_or((1100, 700)),
            tabs: get("--tabs").and_then(|s| s.parse().ok()).unwrap_or(1),
            active: get("--active").and_then(|s| s.parse().ok()),
            hover: get("--hover").and_then(|s| pair(s, ',')),
            feed: get("--feed").map(|p| std::fs::read(p).expect("read --feed file")),
            palette: get("--palette"),
            scroll: get("--scroll").and_then(|s| s.parse().ok()).unwrap_or(0),
            split: get("--split").unwrap_or_default(),
            select: get("--select").and_then(|s| {
                let v: Vec<u16> = s.split(',').filter_map(|n| n.parse().ok()).collect();
                <[u16; 4]>::try_from(v).ok()
            }),
            config,
        });
        return;
    }

    let event_loop = EventLoop::<()>::with_user_event().build().unwrap();
    let mut app = App { proxy: event_loop.create_proxy(), config, backend, position: get("--pos").and_then(|s| s.split_once(',').map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))), gfx: None, modifiers: ModifiersState::empty(), last_title_click: None, started: Instant::now() };
    event_loop.run_app(&mut app).unwrap();
}
