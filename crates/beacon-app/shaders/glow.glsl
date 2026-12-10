// Glow: a soft light around the text; on a light background, a soft shade of its colour.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    vec3 sum = vec3(0.0);
    float total = 0.0;
    for (int x = -3; x <= 3; x++) {
        for (int y = -3; y <= 3; y++) {
            vec2 o = vec2(float(x), float(y));
            float w = exp(-dot(o, o) / 8.0);
            sum += texture(iChannel0, uv + o * 2.0 / iResolution.xy).rgb * w;
            total += w;
        }
    }
    vec3 blur = sum / total;
    vec4 back = texture(iChannel0, vec2(0.5) / iResolution.xy);
    // Light text glows; dark text on a light background casts its colour
    // around it instead.
    vec3 halo = max(blur - back.rgb, vec3(0.0));
    vec3 shade = max(back.rgb - blur, vec3(0.0)) * (1.0 - smoothstep(0.05, 0.3, length(term.rgb - back.rgb)));
    fragColor = vec4(clamp(term.rgb + halo * 0.7 - shade * 0.9, 0.0, 1.0), term.a);
}
