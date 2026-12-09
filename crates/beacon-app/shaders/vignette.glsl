// Vignette: the corners fade, the middle stays clear.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    vec2 v = uv * (1.0 - uv);
    float shade = pow(clamp(v.x * v.y * 16.0, 0.0, 1.0), 0.3);
    fragColor = vec4(term.rgb * mix(0.55, 1.0, shade), term.a);
}
