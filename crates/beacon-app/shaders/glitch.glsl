// Glitch: now and then the picture tears and its colours split.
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
    // A burst every few seconds, for a fraction of a second.
    float beat = floor(iTime * 8.0);
    float burst = step(0.93, hash(vec2(beat, 1.0)));
    float band = floor(uv.y * 24.0);
    float torn = step(0.6, hash(vec2(band, beat))) * burst;
    float shift = (hash(vec2(band, beat + 3.0)) - 0.5) * 0.06 * torn;
    float split = (1.5 + 6.0 * burst) / iResolution.x;
    vec4 mid = texture(iChannel0, uv + vec2(shift, 0.0));
    float r = texture(iChannel0, uv + vec2(shift + split, 0.0)).r;
    float b = texture(iChannel0, uv + vec2(shift - split, 0.0)).b;
    fragColor = vec4(mix(mid.r, r, burst), mid.g, mix(mid.b, b, burst), mid.a);
}
