// Breathing: the whole pane slowly brightens and dims, a reminder to breathe.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    // In for four seconds, out for four.
    float breath = 0.5 + 0.5 * sin(iTime * 6.2832 / 8.0);
    vec2 v = uv * (1.0 - uv);
    float edge = 1.0 - pow(clamp(v.x * v.y * 16.0, 0.0, 1.0), 0.25);
    vec3 col = term.rgb + vec3(0.15, 0.35, 0.6) * edge * breath * 0.5 * term.a;
    fragColor = vec4(clamp(col, 0.0, 1.0), term.a);
}
