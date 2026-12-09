// Post-process pass over the rendered terminal. Input and output are
// premultiplied alpha, so a translucent pane stays translucent. `mode` 0 = passthrough,
// 1 = CRT effect (curvature, chromatic aberration, scanlines, vignette).
struct Post { resolution: vec2<f32>, time: f32, mode: f32 };
@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var frame: texture_2d<f32>;
@group(0) @binding(2) var frame_sampler: sampler;

struct VsOut { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> VsOut {
    let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    out.clip = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(p.x, 1.0 - p.y);
    return out;
}

fn curve(uv: vec2<f32>) -> vec2<f32> {
    let c = uv * 2.0 - 1.0;
    let off = c.yx * c.yx * vec2<f32>(0.022, 0.03);
    return (c + c * off) * 0.5 + 0.5;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    if post.mode < 0.5 {
        return textureSampleLevel(frame, frame_sampler, in.uv, 0.0);
    }
    // Colours are premultiplied; the pane's own alpha (window opacity) is kept.
    let uv = curve(in.uv);
    let alpha = textureSampleLevel(frame, frame_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).a;
    if uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 {
        return vec4<f32>(0.0, 0.0, 0.0, alpha);
    }
    let shift = vec2<f32>(1.2 / post.resolution.x, 0.0);
    let r = textureSampleLevel(frame, frame_sampler, uv + shift, 0.0).r;
    let g = textureSampleLevel(frame, frame_sampler, uv, 0.0).g;
    let b = textureSampleLevel(frame, frame_sampler, uv - shift, 0.0).b;
    var col = vec3<f32>(r, g, b);
    // Soft glow from a few neighbouring taps.
    var glow = vec3<f32>(0.0);
    for (var i = -2; i <= 2; i++) {
        for (var j = -2; j <= 2; j++) {
            glow += textureSampleLevel(frame, frame_sampler, uv + vec2<f32>(f32(i), f32(j)) * 2.0 / post.resolution, 0.0).rgb;
        }
    }
    col += glow / 25.0 * 0.35;
    let scan = 0.88 + 0.12 * sin(uv.y * post.resolution.y * 3.14159 / 1.5 + post.time * 2.0);
    col *= scan;
    let v = uv * (1.0 - uv);
    col *= pow(clamp(v.x * v.y * 18.0, 0.0, 1.0), 0.22);
    return vec4<f32>(col, alpha);
}
