//! GPU pipelines.
//!
//! Each terminal pane is drawn into its own offscreen texture
//! ([`PaneSurface`]). The window frame is then composed in one pass: UI
//! quads, each pane's texture through the post-process shader, then
//! overlay quads on top.

use crate::{
    Instance,
    glyphs::{ATLAS_SIZE, Glyphs},
};
use bytemuck::{Pod, Zeroable};

const PANE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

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

/// A growable instance buffer with its own screen-size uniform.
struct Layer {
    globals: wgpu::Buffer,
    bind: wgpu::BindGroup,
    instances: wgpu::Buffer,
    cap: usize,
}

impl Layer {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, atlas: &wgpu::TextureView, sampler: &wgpu::Sampler) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(atlas) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        let cap = 4096;
        Layer { globals, bind, instances: Self::buffer(device, cap), cap }
    }

    fn buffer(device: &wgpu::Device, cap: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (cap * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, screen: (u32, u32), parts: &[&[Instance]]) {
        let total: usize = parts.iter().map(|p| p.len()).sum();
        if total > self.cap {
            self.cap = total.next_power_of_two();
            self.instances = Self::buffer(device, self.cap);
        }
        let mut offset = 0u64;
        for part in parts {
            queue.write_buffer(&self.instances, offset, bytemuck::cast_slice(part));
            offset += std::mem::size_of_val(*part) as u64;
        }
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&Globals { screen: [screen.0 as f32, screen.1 as f32], _pad: [0.0; 2] }));
    }
}

/// Offscreen target for one terminal pane.
pub struct PaneSurface {
    layer: Layer,
    view: wgpu::TextureView,
    post_uniform: wgpu::Buffer,
    post_bind: wgpu::BindGroup,
    size: (u32, u32),
}

impl PaneSurface {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// Where and how to composite a pane into the window.
pub struct PaneDraw<'a> {
    pub surface: &'a PaneSurface,
    /// Destination rectangle in window pixels: x, y, w, h.
    pub rect: [f32; 4],
    pub shader: bool,
}

pub struct Renderer {
    cell_pane: wgpu::RenderPipeline,
    cell_window: wgpu::RenderPipeline,
    cell_layout: wgpu::BindGroupLayout,
    post_pipeline: wgpu::RenderPipeline,
    post_layout: wgpu::BindGroupLayout,
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    ui: Layer,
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

/// `clear` is premultiplied RGBA.
fn color_attachment<'a>(view: &'a wgpu::TextureView, clear: [f32; 4]) -> Option<wgpu::RenderPassColorAttachment<'a>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color { r: clear[0] as f64, g: clear[1] as f64, b: clear[2] as f64, a: clear[3] as f64 }),
            store: wgpu::StoreOp::Store,
        },
    })
}

impl Renderer {
    pub fn new(device: &wgpu::Device, window_format: wgpu::TextureFormat) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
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

        let [t0, t1] = texture_entries(1);
        let cell_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cell"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX), t0, t1],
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
        let cell_pipeline = |format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let cell_pane = cell_pipeline(PANE_FORMAT);
        let cell_window = cell_pipeline(window_format);

        let [p0, p1] = texture_entries(1);
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT), p0, p1],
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
                targets: &[Some(wgpu::ColorTargetState { format: window_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let ui = Layer::new(device, &cell_layout, &atlas_view, &sampler);
        Renderer { cell_pane, cell_window, cell_layout, post_pipeline, post_layout, atlas, atlas_view, sampler, ui }
    }

    fn pane_target(&self, device: &wgpu::Device, post_uniform: &wgpu::Buffer, size: (u32, u32)) -> (wgpu::TextureView, wgpu::BindGroup) {
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("pane"),
                size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: PANE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: &self.post_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: post_uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        (view, bind)
    }

    pub fn create_pane(&self, device: &wgpu::Device, size: (u32, u32)) -> PaneSurface {
        let post_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post uniform"),
            size: std::mem::size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (view, post_bind) = self.pane_target(device, &post_uniform, size);
        PaneSurface { layer: Layer::new(device, &self.cell_layout, &self.atlas_view, &self.sampler), view, post_uniform, post_bind, size }
    }

    /// Upload new glyphs. Call once per frame after all instances are built
    /// and before any drawing.
    pub fn upload_atlas(&self, queue: &wgpu::Queue, glyphs: &mut Glyphs) {
        if glyphs.dirty {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &self.atlas, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                glyphs.pixels(),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ATLAS_SIZE * 4), rows_per_image: Some(ATLAS_SIZE) },
                wgpu::Extent3d { width: ATLAS_SIZE, height: ATLAS_SIZE, depth_or_array_layers: 1 },
            );
            glyphs.dirty = false;
        }
    }

    /// Draw a pane's cells into its offscreen texture, resizing it if needed.
    /// `opacity` applies to the default background only: text and cells
    /// with their own background colour stay solid.
    #[allow(clippy::too_many_arguments)]
    pub fn render_pane(&self, device: &wgpu::Device, queue: &wgpu::Queue, pane: &mut PaneSurface, size: (u32, u32), instances: &[Instance], clear: [f32; 3], opacity: f32) {
        let clear = [clear[0] * opacity, clear[1] * opacity, clear[2] * opacity, opacity];
        let size = (size.0.max(1), size.1.max(1));
        if size != pane.size {
            let (view, bind) = self.pane_target(device, &pane.post_uniform, size);
            pane.view = view;
            pane.post_bind = bind;
            pane.size = size;
        }
        pane.layer.upload(device, queue, size, &[instances]);
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pane"),
                color_attachments: &[color_attachment(&pane.view, clear)],
                ..Default::default()
            });
            pass.set_pipeline(&self.cell_pane);
            pass.set_bind_group(0, &pane.layer.bind, &[]);
            pass.set_vertex_buffer(0, pane.layer.instances.slice(..));
            pass.draw(0..4, 0..instances.len() as u32);
        }
        queue.submit([enc.finish()]);
    }

    /// Compose the window: `ui` quads, then panes, then `overlay` quads.
    /// The target starts fully transparent; whatever is drawn decides how
    /// much of the desktop shows through.
    #[allow(clippy::too_many_arguments)]
    pub fn compose(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        ui: &[Instance],
        panes: &[PaneDraw<'_>],
        overlay: &[Instance],
        time: f32,
    ) {
        self.ui.upload(device, queue, target_size, &[ui, overlay]);
        for p in panes {
            let (w, h) = p.surface.size;
            queue.write_buffer(&p.surface.post_uniform, 0, bytemuck::bytes_of(&PostUniform { resolution: [w as f32, h as f32], time, mode: if p.shader { 1.0 } else { 0.0 } }));
        }
        let (tw, th) = (target_size.0 as f32, target_size.1 as f32);
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[color_attachment(target, [0.0; 4])],
                ..Default::default()
            });
            pass.set_pipeline(&self.cell_window);
            pass.set_bind_group(0, &self.ui.bind, &[]);
            pass.set_vertex_buffer(0, self.ui.instances.slice(..));
            pass.draw(0..4, 0..ui.len() as u32);

            pass.set_pipeline(&self.post_pipeline);
            for p in panes {
                let x = p.rect[0].clamp(0.0, tw);
                let y = p.rect[1].clamp(0.0, th);
                let w = p.rect[2].min(tw - x);
                let h = p.rect[3].min(th - y);
                if w < 1.0 || h < 1.0 {
                    continue;
                }
                pass.set_viewport(x, y, w, h, 0.0, 1.0);
                pass.set_bind_group(0, &p.surface.post_bind, &[]);
                pass.draw(0..3, 0..1);
            }

            if !overlay.is_empty() {
                pass.set_viewport(0.0, 0.0, tw, th, 0.0, 1.0);
                pass.set_pipeline(&self.cell_window);
                pass.set_bind_group(0, &self.ui.bind, &[]);
                pass.set_vertex_buffer(0, self.ui.instances.slice(..));
                pass.draw(0..4, ui.len() as u32..(ui.len() + overlay.len()) as u32);
            }
        }
        queue.submit([enc.finish()]);
    }
}
