// Rain: rain streaks down behind the text.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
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
float drops(vec2 uv, float scale, float speed) {
    uv.x += uv.y * 0.12;
    vec2 g = vec2(uv.x * scale, uv.y * scale * 0.12 + iTime * speed);
    vec2 id = floor(g);
    vec2 f = fract(g);
    float lane = hash(vec2(id.x, 11.0));
    f.y = fract(f.y + lane);
    float line = smoothstep(0.06, 0.0, abs(f.x - 0.5)) * smoothstep(0.0, 0.5, f.y) * smoothstep(1.0, 0.7, f.y);
    return line * step(0.8, hash(vec2(id.x, floor(g.y + lane))));
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 uv = fragCoord / iResolution.y;
    float r = drops(uv, 60.0, 2.2) + drops(uv + 2.0, 95.0, 1.6) * 0.6;
    fragColor = behind(term, vec3(0.55, 0.7, 0.9) * r * 0.45);
}
