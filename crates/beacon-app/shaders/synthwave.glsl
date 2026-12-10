// Synthwave: a glowing grid runs to the horizon behind the text.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

vec4 backdrop() {
    return texture(iChannel0, vec2(0.5) / iResolution.xy);
}
float ink(vec4 term, vec4 back) {
    return smoothstep(0.05, 0.3, length(term.rgb - back.rgb));
}
float lit(vec4 back) {
    return dot(back.rgb, vec3(0.3333)) > 0.5 * max(back.a, 0.001) ? -1.0 : 1.0;
}
// Put `fx` behind the text. A dark background has it added, as light. A
// light one is stained with its colour, as ink, and what of it has no
// colour darkens.
vec4 behind(vec4 term, vec3 fx) {
    vec4 back = backdrop();
    float keep = (1.0 - ink(term, back)) * term.a;
    if (lit(back) > 0.0) {
        return vec4(clamp(term.rgb + fx * keep, 0.0, 1.0), term.a);
    }
    float most = max(max(fx.r, fx.g), max(fx.b, 0.0001));
    float least = min(fx.r, min(fx.g, fx.b));
    vec3 stain = fx / most * (1.0 - 0.5 * least / most);
    return vec4(term.rgb * mix(vec3(1.0), stain, clamp(most * 1.5, 0.0, 1.0) * keep), term.a);
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    float horizon = 0.45;
    vec3 fx = vec3(0.0);
    if (uv.y < horizon) {
        // The floor: lines that come towards the viewer.
        float depth = 1.0 / (horizon - uv.y + 0.02);
        vec2 floor_ = vec2((uv.x - 0.5) * depth * 1.6, depth * 0.35 + iTime * 0.6);
        vec2 lines = abs(fract(floor_) - 0.5);
        float grid = smoothstep(0.06, 0.0, min(lines.x, lines.y) / (depth * 0.12 + 0.2));
        fx = vec3(0.9, 0.15, 0.75) * grid * smoothstep(0.0, 0.25, horizon - uv.y + 0.05);
    } else {
        // The sky: a striped sun going down.
        float aspect = iResolution.x / iResolution.y;
        float d = length(vec2((uv.x - 0.5) * aspect, uv.y - horizon - 0.02));
        float sun = smoothstep(0.26, 0.25, d) * step(0.35, fract(uv.y * 28.0 + iTime * 0.3) + (uv.y - horizon) * 2.2);
        fx = mix(vec3(1.0, 0.3, 0.5), vec3(1.0, 0.8, 0.2), (uv.y - horizon) * 3.0) * sun + vec3(0.25, 0.05, 0.35) * smoothstep(0.3, 0.0, uv.y - horizon) * 0.5;
    }
    fragColor = behind(term, fx * 0.4);
}
