//! Spike 3: a live shell in a wgpu window with a post-process shader.
//!
//!   beacon-spike-render                      interactive window (F1 toggles the shader)
//!   beacon-spike-render --snapshot out.png   headless: run, render one frame, save it
//!     [--shader on|off] [--cmd "<command line>"] [--wait-ms N] [--size WxH]

mod render;

use beacon_pty::{Pty, SpawnOptions};
use beacon_vt::{RenderState, Rgb, Terminal};
use render::{Glyphs, Instance, KIND_SOLID, Renderer};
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
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

const FONT_PX: f32 = 16.0;
const FONT_FAMILY: &str = "Cascadia Mono";
const PADDING: f32 = 8.0;

fn rgba(c: Rgb) -> [f32; 4] {
    [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, 1.0]
}

/// One shell: PTY, terminal state and the last captured frame.
struct Session {
    term: Terminal,
    frame: RenderState,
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
        // Colours the shell did not choose: a dark theme.
        term.write(b"\x1b]10;#d6deeb\x07\x1b]11;#0b1020\x07");
        Session { term, frame: RenderState::new().unwrap(), pty, writer, rx, grid }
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

    /// Build draw instances for the current frame. Returns the clear colour.
    fn build(&mut self, glyphs: &mut Glyphs, out: &mut Vec<Instance>) -> [f32; 3] {
        out.clear();
        self.frame.update(&self.term).unwrap();
        let (bg, fg) = self.frame.default_colors().unwrap();
        let m = glyphs.metrics;
        let mut text_runs: Vec<(String, f32, f32, [f32; 4])> = Vec::new();
        self.frame
            .for_each_cell(|c| {
                let (x, y) = (PADDING + c.x as f32 * m.w, PADDING + c.y as f32 * m.h);
                if let Some(b) = c.bg {
                    out.push(Instance { pos: [x, y], size: [m.w, m.h], uv_pos: [0.0; 2], uv_size: [0.0; 2], color: rgba(b), kind: KIND_SOLID });
                }
                if !c.text.is_empty() && c.text != " " {
                    text_runs.push((c.text.to_string(), x, y, rgba(c.fg.unwrap_or(fg))));
                }
            })
            .unwrap();
        for (text, x, y, color) in text_runs {
            glyphs.push(&text, x, y, color, out);
        }
        if let Some((cx, cy)) = self.frame.cursor().unwrap() {
            let mut color = rgba(fg);
            color[3] = 0.6;
            out.push(Instance {
                pos: [PADDING + cx as f32 * m.w, PADDING + cy as f32 * m.h],
                size: [m.w, m.h],
                uv_pos: [0.0; 2],
                uv_size: [0.0; 2],
                color,
                kind: KIND_SOLID,
            });
        }
        let c = rgba(bg);
        [c[0], c[1], c[2]]
    }
}

fn grid_for(size: (u32, u32), glyphs: &Glyphs) -> (u16, u16) {
    let m = glyphs.metrics;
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
}

fn snapshot(a: SnapshotArgs) {
    let t0 = Instant::now();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let (adapter, device, queue) = pollster::block_on(device(&instance, None));
    let info = adapter.get_info();
    let mut glyphs = Glyphs::new(FONT_PX, FONT_FAMILY);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&device, format, a.size);
    let grid = grid_for(a.size, &glyphs);
    let mut session = Session::spawn(&a.cmd, grid, || {});
    let setup = t0.elapsed();

    let deadline = Instant::now() + a.wait;
    let mut bytes = 0usize;
    while Instant::now() < deadline {
        while let Ok(chunk) = session.rx.recv_timeout(Duration::from_millis(20)) {
            bytes += chunk.len();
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
    let mut instances = Vec::new();
    let t1 = Instant::now();
    let clear = session.build(&mut glyphs, &mut instances);
    let build_cold = t1.elapsed();
    let t2 = Instant::now();
    session.build(&mut glyphs, &mut instances);
    let build_warm = t2.elapsed();
    renderer.draw(&device, &queue, &mut glyphs, &instances, clear, a.shader, 0.0, &view);

    // Read back.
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
    println!("grid: {}x{}  cell: {:?}", grid.0, grid.1, glyphs.metrics);
    println!("setup (gpu + fonts + spawn): {setup:?}");
    println!("pty bytes: {bytes}  instances: {}", instances.len());
    println!("frame build cold: {build_cold:?}  warm: {build_warm:?}");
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
    glyphs: Glyphs,
    session: Session,
    instances: Vec<Instance>,
}

struct App {
    proxy: EventLoopProxy<()>,
    cmd: String,
    gfx: Option<Gfx>,
    shader_on: bool,
    started: Instant,
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let window = Arc::new(
            el.create_window(Window::default_attributes().with_title("Beacon render spike (F1: shader)").with_inner_size(winit::dpi::LogicalSize::new(1000.0, 640.0)))
                .unwrap(),
        );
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

        let glyphs = Glyphs::new(FONT_PX * window.scale_factor() as f32, FONT_FAMILY);
        let renderer = Renderer::new(&device, format, (config.width, config.height));
        let grid = grid_for((config.width, config.height), &glyphs);
        let proxy = self.proxy.clone();
        let session = Session::spawn(&self.cmd, grid, move || {
            let _ = proxy.send_event(());
        });
        self.gfx = Some(Gfx { window, surface, config, device, queue, renderer, glyphs, session, instances: Vec::new() });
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
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                g.config.width = size.width;
                g.config.height = size.height;
                g.surface.configure(&g.device, &g.config);
                g.renderer.resize(&g.device, (size.width, size.height));
                let m = g.glyphs.metrics;
                g.session.resize(grid_for((size.width, size.height), &g.glyphs), (m.w as u32, m.h as u32));
                g.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                // Placeholder input mapping; the real one uses libghostty's key encoder.
                let bytes: Option<Vec<u8>> = match &event.logical_key {
                    Key::Named(NamedKey::F1) => {
                        self.shader_on = !self.shader_on;
                        g.window.request_redraw();
                        None
                    }
                    Key::Named(NamedKey::Enter) => Some(b"\r".to_vec()),
                    Key::Named(NamedKey::Backspace) => Some(b"\x7f".to_vec()),
                    Key::Named(NamedKey::Tab) => Some(b"\t".to_vec()),
                    Key::Named(NamedKey::Escape) => Some(b"\x1b".to_vec()),
                    Key::Named(NamedKey::ArrowUp) => Some(b"\x1b[A".to_vec()),
                    Key::Named(NamedKey::ArrowDown) => Some(b"\x1b[B".to_vec()),
                    Key::Named(NamedKey::ArrowRight) => Some(b"\x1b[C".to_vec()),
                    Key::Named(NamedKey::ArrowLeft) => Some(b"\x1b[D".to_vec()),
                    _ => event.text.as_ref().map(|t| t.as_bytes().to_vec()),
                };
                if let Some(b) = bytes {
                    let _ = g.session.writer.write_all(&b);
                }
            }
            WindowEvent::RedrawRequested => {
                g.session.pump();
                let clear = g.session.build(&mut g.glyphs, &mut g.instances);
                let frame = match g.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    _ => {
                        g.surface.configure(&g.device, &g.config);
                        g.window.request_redraw();
                        return;
                    }
                };
                let view = frame.texture.create_view(&Default::default());
                g.renderer.draw(&g.device, &g.queue, &mut g.glyphs, &g.instances, clear, self.shader_on, self.started.elapsed().as_secs_f32(), &view);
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
        let size = get("--size")
            .and_then(|s| s.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())))
            .unwrap_or((1000, 640));
        snapshot(SnapshotArgs {
            path,
            shader: get("--shader").as_deref() == Some("on"),
            cmd,
            wait: Duration::from_millis(get("--wait-ms").and_then(|s| s.parse().ok()).unwrap_or(1500)),
            size,
        });
        return;
    }

    let event_loop = EventLoop::<()>::with_user_event().build().unwrap();
    let mut app = App { proxy: event_loop.create_proxy(), cmd, gfx: None, shader_on: true, started: Instant::now() };
    event_loop.run_app(&mut app).unwrap();
}
