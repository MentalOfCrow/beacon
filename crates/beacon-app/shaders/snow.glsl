// Snowfall: snow falls behind the text.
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
float flakes(vec2 uv, float scale, float speed) {
    uv = uv * scale;
    uv.y += iTime * speed;
    uv.x += sin(uv.y * 0.6 + scale) * 0.4;
    vec2 id = floor(uv);
    vec2 f = fract(uv) - 0.5;
    vec2 where = vec2(hash(id + 2.3), hash(id + 5.9)) - 0.5;
    return smoothstep(0.09, 0.0, length(f - where * 0.6)) * step(0.55, hash(id));
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 uv = fragCoord / iResolution.y;
    float s = flakes(uv, 9.0, 1.2) + flakes(uv + 3.0, 16.0, 0.8) * 0.7 + flakes(uv + 7.0, 28.0, 0.5) * 0.5;
    fragColor = behind(term, vec3(0.9, 0.95, 1.0) * s * 0.7);
}
