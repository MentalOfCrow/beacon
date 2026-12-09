// Hologram: a blue, flickering projection.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    vec4 back = texture(iChannel0, vec2(0.5) / iResolution.xy);
    float signal = clamp(length(term.rgb - back.rgb) * 1.6, 0.0, 1.0);
    float lines = 0.75 + 0.25 * sin(fragCoord.y * 1.6 - iTime * 6.0);
    float flicker = 0.9 + 0.1 * hash(vec2(floor(iTime * 24.0), 2.0));
    float sweep = smoothstep(0.03, 0.0, abs(uv.y - fract(iTime * 0.25))) * 0.25;
    vec3 col = vec3(0.25, 0.8, 1.0) * (signal * lines * flicker + sweep) + vec3(0.0, 0.03, 0.06);
    fragColor = vec4(clamp(col, 0.0, 1.0) * term.a, term.a);
}
