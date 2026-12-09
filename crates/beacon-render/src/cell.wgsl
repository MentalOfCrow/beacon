// Draws instanced quads: solid fills, mask glyphs, colour glyphs, and
// rounded rectangles (filled or stroked) for the UI layer.
struct Globals { screen: vec2<f32>, _pad: vec2<f32> };
@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct Instance {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    // Glyph kinds: atlas rectangle. Rounded kinds: uv_pos = (radius, stroke width).
    @location(2) uv_pos: vec2<f32>,
    @location(3) uv_size: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) kind: u32,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) kind: u32,
    @location(3) local: vec2<f32>,
    @location(4) @interpolate(flat) size: vec2<f32>,
    @location(5) @interpolate(flat) params: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
    let px = inst.pos + corner * inst.size;
    var out: VsOut;
    out.clip = vec4<f32>(px.x / globals.screen.x * 2.0 - 1.0, 1.0 - px.y / globals.screen.y * 2.0, 0.0, 1.0);
    out.uv = inst.uv_pos + corner * inst.uv_size;
    out.color = inst.color;
    out.kind = inst.kind;
    out.local = corner * inst.size;
    out.size = inst.size;
    out.params = inst.uv_pos;
    return out;
}

fn rounded_distance(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    // Output is premultiplied alpha.
    if in.kind == 0u {
        return vec4<f32>(in.color.rgb * in.color.a, in.color.a);
    }
    if in.kind >= 3u {
        let half = in.size * 0.5;
        let d = rounded_distance(in.local - half, half, min(in.params.x, min(half.x, half.y)));
        var a = clamp(0.5 - d, 0.0, 1.0);
        if in.kind == 4u {
            a *= clamp(0.5 + d + in.params.y, 0.0, 1.0);
        }
        a *= in.color.a;
        return vec4<f32>(in.color.rgb * a, a);
    }
    let t = textureSampleLevel(atlas, atlas_sampler, in.uv, 0.0);
    if in.kind == 1u {
        let a = t.a * in.color.a;
        return vec4<f32>(in.color.rgb * a, a);
    }
    return vec4<f32>(t.rgb * t.a, t.a);
}
