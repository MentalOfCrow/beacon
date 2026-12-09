// Heat haze: the air shimmers, rising from the bottom.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
float noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    float n = noise(vec2(uv.x * 40.0, uv.y * 25.0 - iTime * 2.5)) - 0.5;
    // Strongest near the bottom, gone by the top.
    float strength = pow(1.0 - uv.y, 2.0) * 3.0;
    fragColor = texture(iChannel0, uv + vec2(n * strength, 0.0) / iResolution.xy);
}
