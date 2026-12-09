//! GPU side of the spike: glyph atlas, cell pipeline, post-process pipeline.

use bytemuck::{Pod, Zeroable};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent};
use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 2048;
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Instance {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub uv_pos: [f32; 2],
    pub uv_size: [f32; 2],
    pub color: [f32; 4],
    pub kind: u32,
}

pub const KIND_SOLID: u32 = 0;
const KIND_MASK: u32 = 1;
const KIND_COLOR: u32 = 2;

#[derive(Clone, Copy)]
struct GlyphQuad {
    dx: f32,
    dy: f32,
    w: f32,
    h: f32,
    uv: [f32; 4],
    kind: u32,
}

/// Cell size and baseline, in physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub w: f32,
    pub h: f32,
    pub baseline: f32,
}

/// Shapes and rasterises graphemes on demand into a shelf-packed atlas.
pub struct Glyphs {
    fonts: FontSystem,
    swash: SwashCache,
    font_px: f32,
    family: String,
    pub metrics: CellMetrics,
    cache: HashMap<String, Vec<GlyphQuad>>,
    pixels: Vec<u8>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    pub dirty: bool,
}

impl Glyphs {
    pub fn new(font_px: f32, family: &str) -> Self {
        let mut fonts = FontSystem::new();
        let cell_h = (font_px * 1.3).round();
        let mut buf = Buffer::new(&mut fonts, Metrics::new(font_px, cell_h));
        buf.set_text("M", &Attrs::new().family(Family::Name(family)), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut fonts, false);
        let (mut w, mut baseline) = (font_px * 0.6, font_px);
        if let Some(run) = buf.layout_runs().next() {
            baseline = run.line_y;
            if let Some(g) = run.glyphs.first() {
                w = g.w;
            }
        }
        Glyphs {
            fonts,
            swash: SwashCache::new(),
            font_px,
            family: family.to_string(),
            metrics: CellMetrics { w: w.round(), h: cell_h, baseline: baseline.round() },
            cache: HashMap::new(),
            pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize],
            shelf_x: 1,
            shelf_y: 1,
            shelf_h: 0,
            dirty: true,
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.shelf_x + w + 1 > ATLAS_SIZE {
            self.shelf_x = 1;
            self.shelf_y += self.shelf_h + 1;
            self.shelf_h = 0;
        }
        if self.shelf_y + h + 1 > ATLAS_SIZE {
            return None; // Atlas full; the real renderer will evict or grow.
        }
        let at = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        Some(at)
    }

    fn rasterize(&mut self, text: &str) -> Vec<GlyphQuad> {
        let mut buf = Buffer::new(&mut self.fonts, Metrics::new(self.font_px, self.metrics.h));
        buf.set_text(text, &Attrs::new().family(Family::Name(&self.family)), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.fonts, false);
        let keys: Vec<_> = buf
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| g.physical((0.0, 0.0), 1.0)).collect::<Vec<_>>())
            .collect();
        let mut quads = Vec::new();
        for phys in keys {
            let Some(image) = self.swash.get_image(&mut self.fonts, phys.cache_key).clone() else { continue };
            let (w, h) = (image.placement.width, image.placement.height);
            if w == 0 || h == 0 {
                continue;
            }
            let Some((ax, ay)) = self.alloc(w, h) else { continue };
            let kind = match image.content {
                SwashContent::Color => KIND_COLOR,
                _ => KIND_MASK,
            };
            for row in 0..h {
                for col in 0..w {
                    let dst = (((ay + row) * ATLAS_SIZE + ax + col) * 4) as usize;
                    let px = match image.content {
                        SwashContent::Mask => [255, 255, 255, image.data[(row * w + col) as usize]],
                        SwashContent::Color => {
                            let s = ((row * w + col) * 4) as usize;
                            [image.data[s], image.data[s + 1], image.data[s + 2], image.data[s + 3]]
                        }
                        SwashContent::SubpixelMask => {
                            let s = ((row * w + col) * 4) as usize;
                            [255, 255, 255, image.data[s + 1]]
                        }
                    };
                    self.pixels[dst..dst + 4].copy_from_slice(&px);
                }
            }
            self.dirty = true;
            let a = ATLAS_SIZE as f32;
            quads.push(GlyphQuad {
                dx: (phys.x + image.placement.left) as f32,
                dy: self.metrics.baseline + (phys.y - image.placement.top) as f32,
                w: w as f32,
                h: h as f32,
                uv: [ax as f32 / a, ay as f32 / a, w as f32 / a, h as f32 / a],
                kind,
            });
        }
        quads
    }

    /// Append the quads for `text` drawn in the cell at pixel (x, y).
    pub fn push(&mut self, text: &str, x: f32, y: f32, color: [f32; 4], out: &mut Vec<Instance>) {
        if !self.cache.contains_key(text) {
            let quads = self.rasterize(text);
            self.cache.insert(text.to_string(), quads);
        }
        for q in &self.cache[text] {
            out.push(Instance {
                pos: [x + q.dx, y + q.dy],
                size: [q.w, q.h],
                uv_pos: [q.uv[0], q.uv[1]],
                uv_size: [q.uv[2], q.uv[3]],
                color,
                kind: q.kind,
            });
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    screen: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniform {
    resolution: [f32; 2],
    time: f32,
    mode: f32,
}

pub struct Renderer {
    cell_pipeline: wgpu::RenderPipeline,
    cell_bind: wgpu::BindGroup,
    globals: wgpu::Buffer,
    atlas: wgpu::Texture,
    instances: wgpu::Buffer,
    instance_cap: usize,
    post_pipeline: wgpu::RenderPipeline,
    post_layout: wgpu::BindGroupLayout,
    post_uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    offscreen: wgpu::TextureView,
    post_bind: wgpu::BindGroup,
    size: (u32, u32),
}

fn make_offscreen(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("terminal offscreen"),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn texture_entries(first: u32) -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        wgpu::BindGroupLayoutEntry {
            binding: first,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: first + 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

impl Renderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, size: (u32, u32)) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // --- cell pipeline ---
        let [t0, t1] = texture_entries(1);
        let cell_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cell"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX), t0, t1],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyph atlas"),
            size: wgpu::Extent3d { width: ATLAS_SIZE, height: ATLAS_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let atlas_view = atlas.create_view(&Default::default());
        let cell_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cell"),
            layout: &cell_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&atlas_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let cell_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cell.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cell.wgsl").into()),
        });
        let cell_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cell"),
            bind_group_layouts: &[Some(&cell_layout)],
            ..Default::default()
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2, 4 => Float32x4, 5 => Uint32];
        let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let cell_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cell"),
            layout: Some(&cell_pl),
            vertex: wgpu::VertexState {
                module: &cell_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                })],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &cell_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: OFFSCREEN_FORMAT, blend: Some(premultiplied), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let instance_cap = 16 * 1024;
        let instances = Self::make_instances(device, instance_cap);

        // --- post pipeline ---
        let [p0, p1] = texture_entries(1);
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT), p0, p1],
        });
        let post_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post uniform"),
            size: std::mem::size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("post.wgsl").into()),
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&post_layout)],
            ..Default::default()
        });
        let post_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post"),
            layout: Some(&post_pl),
            vertex: wgpu::VertexState { module: &post_shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: target_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let offscreen = make_offscreen(device, size);
        let post_bind = Self::make_post_bind(device, &post_layout, &post_uniform, &offscreen, &sampler);

        Renderer { cell_pipeline, cell_bind, globals, atlas, instances, instance_cap, post_pipeline, post_layout, post_uniform, sampler, offscreen, post_bind, size }
    }

    fn make_instances(device: &wgpu::Device, cap: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (cap * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn make_post_bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, uniform: &wgpu::Buffer, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        self.size = size;
        self.offscreen = make_offscreen(device, size);
        self.post_bind = Self::make_post_bind(device, &self.post_layout, &self.post_uniform, &self.offscreen, &self.sampler);
    }

    /// Draw `instances` to the offscreen frame, then post-process into `target`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, glyphs: &mut Glyphs, instances: &[Instance], clear: [f32; 3], shader_on: bool, time: f32, target: &wgpu::TextureView) {
        if glyphs.dirty {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &self.atlas, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                glyphs.pixels(),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ATLAS_SIZE * 4), rows_per_image: Some(ATLAS_SIZE) },
                wgpu::Extent3d { width: ATLAS_SIZE, height: ATLAS_SIZE, depth_or_array_layers: 1 },
            );
            glyphs.dirty = false;
        }
        if instances.len() > self.instance_cap {
            self.instance_cap = instances.len().next_power_of_two();
            self.instances = Self::make_instances(device, self.instance_cap);
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(instances));
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&Globals { screen: [w, h], _pad: [0.0; 2] }));
        queue.write_buffer(&self.post_uniform, 0, bytemuck::bytes_of(&PostUniform { resolution: [w, h], time, mode: if shader_on { 1.0 } else { 0.0 } }));

        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cells"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.offscreen,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: clear[0] as f64, g: clear[1] as f64, b: clear[2] as f64, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.cell_pipeline);
            pass.set_bind_group(0, &self.cell_bind, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..4, 0..instances.len() as u32);
        }
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.post_pipeline);
            pass.set_bind_group(0, &self.post_bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}
