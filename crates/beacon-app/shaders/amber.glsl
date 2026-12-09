// Amber monitor: everything in the amber of an old monitor.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

vec3 TINT = vec3(1.0, 0.69, 0.2);
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    vec4 back = texture(iChannel0, vec2(0.5) / iResolution.xy);
    // How much each point stands out from the background, as one brightness.
    float here = length(term.rgb - back.rgb);
    float near = 0.0;
    for (int x = -2; x <= 2; x++) {
        for (int y = -2; y <= 2; y++) {
            near += length(texture(iChannel0, uv + vec2(float(x), float(y)) * 2.0 / iResolution.xy).rgb - back.rgb);
        }
    }
    float glow = clamp(here * 0.9 + near / 25.0 * 0.5, 0.0, 1.0);
    float line = 0.88 + 0.12 * sin(fragCoord.y * 3.14159);
    vec3 col = (TINT * 0.05 + TINT * glow) * line;
    fragColor = vec4(col * term.a, term.a);
}
