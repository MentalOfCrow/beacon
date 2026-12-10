// Digital rain: green streaks fall behind the text.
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
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 cell = vec2(11.0, 19.0);
    vec2 grid = floor(fragCoord / cell);
    float speed = 3.0 + hash(vec2(grid.x, 7.0)) * 9.0;
    float offset = hash(vec2(grid.x, 3.0)) * 40.0;
    // Each column has a head that falls, with a tail above it.
    float head = fract((grid.y / 40.0) + iTime * speed / 40.0 + offset);
    float tail = pow(head, 6.0);
    // The cells flicker like changing symbols.
    float glyph = step(0.35, hash(grid + floor(iTime * 6.0 + hash(grid) * 10.0)));
    vec2 inner = fract(fragCoord / cell);
    float dot_ = smoothstep(0.5, 0.2, length(inner - 0.5));
    vec3 rain = mix(vec3(0.05, 0.75, 0.3), vec3(0.75, 1.0, 0.85), pow(head, 40.0)) * tail * glyph * dot_;
    fragColor = behind(term, rain * 0.55);
}
