//! Beacon desktop application (early: one window, one pane).
//!
//!   beacon                       interactive window (F12 toggles the shader, for now)
//!   beacon --snapshot out.png    headless: run a command, render one frame, save it
//!     [--shader on|off] [--cmd "<command line>"] [--wait-ms N] [--size WxH]

mod keymap;

use beacon_pty::{Pty, SpawnOptions};
use beacon_render::{Painter, Renderer};
use beacon_vt::{KeyAction, KeyEncoder, KeyInput, RenderState, Terminal, mods};
use std::{
    io::{Read, Write},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, KeyCode, ModifiersState, PhysicalKey},
    platform::modifier_supplement::KeyEventExtModifierSupplement,
    window::{Window, WindowId},
};

const FONT_PX: f32 = 16.0;
const FONT_FAMILY: &str = "Cascadia Mono";
const PADDING: f32 = 8.0;

/// One shell: PTY, terminal state and the last captured frame.
struct Session {
    term: Terminal,
    frame: RenderState,
    keys: KeyEncoder,
    pty: Pty,
    writer: Box<dyn Write + Send>,
    rx: mpsc::Receiver<Vec<u8>>,
    grid: (u16, u16),
}

impl Session {
    fn spawn(cmd: &str, grid: (u16, u16), wake: impl Fn() + Send + 'static) -> Self {
        let mut pty = Pty::spawn(&SpawnOptions {
            command_line: cmd.into(),
            cwd: None,
            env: vec![("TERM".into(), "xterm-256color".into()), ("COLORTERM".into(), "truecolor".into())],
            cols: grid.0,
            rows: grid.1,
        })
        .expect("spawn shell");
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
        let mut term = Terminal::new(grid.0, grid.1).unwrap();
        // Default colours until themes exist.
        term.write(b"\x1b]10;#d6deeb\x07\x1b]11;#0b1020\x07");
        Session { term, frame: RenderState::new().unwrap(), keys: KeyEncoder::new().unwrap(), pty, writer, rx, grid }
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

    fn paint(&mut self, painter: &mut Painter) -> [f32; 3] {
        self.frame.update(&self.term).unwrap();
        painter.paint(&mut self.frame, [PADDING, PADDING]).unwrap()
    }

    fn key(&mut self, input: &KeyInput<'_>) {
        let mut bytes = Vec::new();
        if self.keys.encode(&self.term, input, &mut bytes).is_ok() && !bytes.is_empty() {
            let _ = self.writer.write_all(&bytes);
        }
    }
}

fn grid_for(size: (u32, u32), painter: &Painter) -> (u16, u16) {
    let m = painter.glyphs.metrics;
    let cols = ((size.0 as f32 - 2.0 * PADDING) / m.w).floor().max(2.0) as u16;
    let rows = ((size.1 as f32 - 2.0 * PADDING) / m.h).floor().max(1.0) as u16;
    (cols, rows)
}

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
    shader: bool,
    cmd: String,
    wait: Duration,
    size: (u32, u32),
    /// Bytes fed straight to the terminal, bypassing the PTY (renderer tests).
    feed: Option<Vec<u8>>,
}

fn snapshot(a: SnapshotArgs) {
    let t0 = Instant::now();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let (adapter, device, queue) = pollster::block_on(device(&instance, None));
    let info = adapter.get_info();
    let mut painter = Painter::new(FONT_PX, FONT_FAMILY);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&device, format, a.size);
    let grid = grid_for(a.size, &painter);
    let mut session = Session::spawn(&a.cmd, grid, || {});
    let setup = t0.elapsed();

    if let Some(bytes) = &a.feed {
        session.term.write(bytes);
    }
    let deadline = Instant::now() + if a.feed.is_some() { Duration::ZERO } else { a.wait };
    while Instant::now() < deadline {
        while let Ok(chunk) = session.rx.recv_timeout(Duration::from_millis(20)) {
            session.term.write(&chunk);
        }
        if session.pty.try_wait().ok().flatten().is_some() && session.rx.try_recv().is_err() {
            break;
        }
    }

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
    let clear = session.paint(&mut painter);
    let t1 = Instant::now();
    session.paint(&mut painter);
    let warm = t1.elapsed();
    renderer.draw(&device, &queue, &mut painter.glyphs, &painter.instances, clear, a.shader, 0.0, &view);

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
    let file = std::io::BufWriter::new(std::fs::File::create(&a.path).expect("create png"));
    let mut enc = png::Encoder::new(file, a.size.0, a.size.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&pixels).unwrap();

    println!("adapter: {} ({:?})", info.name, info.backend);
    println!("grid: {}x{}  cell: {:?}", grid.0, grid.1, painter.glyphs.metrics);
    println!("setup: {setup:?}  instances: {}  warm frame build: {warm:?}", painter.instances.len());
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
    painter: Painter,
    session: Session,
}

struct App {
    proxy: EventLoopProxy<()>,
    cmd: String,
    gfx: Option<Gfx>,
    modifiers: ModifiersState,
    shader_on: bool,
    started: Instant,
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
        if m & mods::SHIFT != 0 && t.chars().next() != Some(unshifted) {
            consumed |= mods::SHIFT;
        }
    }
    Some(KeyInput { key: keymap::ghostty_key(code), action, mods: m, consumed_mods: consumed, text, unshifted })
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let window = Arc::new(el.create_window(Window::default_attributes().with_title("Beacon").with_inner_size(winit::dpi::LogicalSize::new(1000.0, 640.0))).unwrap());
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window.clone()).unwrap();
        let (adapter, device, queue) = pollster::block_on(device(&instance, Some(&surface)));
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps.formats.iter().copied().find(|f| f.remove_srgb_suffix() == *f).unwrap_or(caps.formats[0]);
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).unwrap();
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);

        let painter = Painter::new(FONT_PX * window.scale_factor() as f32, FONT_FAMILY);
        let renderer = Renderer::new(&device, format, (config.width, config.height));
        let grid = grid_for((config.width, config.height), &painter);
        let proxy = self.proxy.clone();
        let session = Session::spawn(&self.cmd, grid, move || {
            let _ = proxy.send_event(());
        });
        self.gfx = Some(Gfx { window, surface, config, device, queue, renderer, painter, session });
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        let Some(g) = &mut self.gfx else { return };
        if g.session.pump() {
            g.window.request_redraw();
        }
        if g.session.pty.try_wait().ok().flatten().is_some() {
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
                g.renderer.resize(&g.device, (size.width, size.height));
                let m = g.painter.glyphs.metrics;
                g.session.resize(grid_for((size.width, size.height), &g.painter), (m.w as u32, m.h as u32));
                g.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed && event.physical_key == PhysicalKey::Code(KeyCode::F12) {
                    self.shader_on = !self.shader_on;
                    g.window.request_redraw();
                    return;
                }
                if let Some(input) = key_input(&event, self.modifiers) {
                    g.session.key(&input);
                }
            }
            WindowEvent::RedrawRequested => {
                g.session.pump();
                let clear = g.session.paint(&mut g.painter);
                let frame = match g.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    _ => {
                        g.surface.configure(&g.device, &g.config);
                        g.window.request_redraw();
                        return;
                    }
                };
                let view = frame.texture.create_view(&Default::default());
                g.renderer.draw(&g.device, &g.queue, &mut g.painter.glyphs, &g.painter.instances, clear, self.shader_on, self.started.elapsed().as_secs_f32(), &view);
                g.window.pre_present_notify();
                g.queue.present(frame);
                if self.shader_on {
                    g.window.request_redraw(); // the effect animates
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let cmd = get("--cmd").unwrap_or_else(|| "cmd.exe".into());

    if let Some(path) = get("--snapshot") {
        let size = get("--size").and_then(|s| s.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap()))).unwrap_or((1000, 640));
        snapshot(SnapshotArgs {
            path,
            shader: get("--shader").as_deref() == Some("on"),
            cmd,
            wait: Duration::from_millis(get("--wait-ms").and_then(|s| s.parse().ok()).unwrap_or(1500)),
            size,
            feed: get("--feed").map(|p| std::fs::read(p).expect("read --feed file")),
        });
        return;
    }

    let event_loop = EventLoop::<()>::with_user_event().build().unwrap();
    let mut app = App { proxy: event_loop.create_proxy(), cmd, gfx: None, modifiers: ModifiersState::empty(), shader_on: false, started: Instant::now() };
    event_loop.run_app(&mut app).unwrap();
}
