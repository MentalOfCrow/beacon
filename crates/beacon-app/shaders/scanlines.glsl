// Scanlines: faint lines across the screen, nothing else.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    float line = 0.9 + 0.1 * sin(fragCoord.y * 3.14159);
    fragColor = vec4(term.rgb * line, term.a);
}
