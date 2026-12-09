// Rainbow text: the text takes the colours of a slowly moving rainbow.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    vec4 back = texture(iChannel0, vec2(0.5) / iResolution.xy);
    float text = smoothstep(0.05, 0.3, length(term.rgb - back.rgb));
    vec3 hue = 0.5 + 0.5 * cos(6.2832 * (uv.x * 0.8 + uv.y * 0.4 - iTime * 0.15) + vec3(0.0, 2.1, 4.2));
    // Keep each letter's own brightness; only its colour changes.
    float bright = max(term.r, max(term.g, term.b));
    vec3 col = mix(term.rgb, hue * bright, text * 0.85);
    fragColor = vec4(col, term.a);
}
