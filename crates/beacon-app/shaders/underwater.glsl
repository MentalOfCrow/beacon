// Underwater: the screen sways as if seen through water.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec2 sway = vec2(sin(uv.y * 18.0 + iTime * 1.6), cos(uv.x * 14.0 + iTime * 1.3)) * 1.6 / iResolution.xy;
    vec4 term = texture(iChannel0, uv + sway);
    // Light dancing on the surface above.
    float caustic = pow(0.5 + 0.5 * sin(uv.x * 30.0 + sin(uv.y * 20.0 + iTime) * 2.0 + iTime * 0.8), 6.0);
    vec3 col = term.rgb * vec3(0.8, 0.95, 1.05) + vec3(0.1, 0.25, 0.3) * caustic * 0.1 * term.a;
    fragColor = vec4(clamp(col, 0.0, 1.0), term.a);
}
