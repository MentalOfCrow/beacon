// Old LCD: the dots of an early flat screen.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    // Each dot is three pixels wide: red, green and blue stripes with a gap under them.
    vec2 cell = fract(fragCoord / 3.0);
    vec3 stripe = vec3(step(cell.x, 0.34), step(0.33, cell.x) * step(cell.x, 0.67), step(0.66, cell.x));
    vec3 mask = mix(vec3(1.0), stripe * 1.9 + 0.35, 0.35) * mix(0.8, 1.0, step(0.34, cell.y));
    fragColor = vec4(clamp(term.rgb * mask, 0.0, 1.0), term.a);
}
