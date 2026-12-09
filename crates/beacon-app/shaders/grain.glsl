// Film grain: a fine moving grain, like film.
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
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    float n = hash(fragCoord + fract(iTime) * 97.0) - 0.5;
    fragColor = vec4(clamp(term.rgb + n * 0.07 * term.a, 0.0, 1.0), term.a);
}
