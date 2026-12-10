// Cursor glow: a halo around the cursor, so it is never lost.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

// Distance from p to the line between a and b.
float segment(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.0001), 0.0, 1.0);
    return length(pa - ba * h);
}
vec2 centre(vec4 rect) {
    return vec2(rect.x + rect.z * 0.5, rect.y - rect.w * 0.5);
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    float d = length(fragCoord - centre(iCurrentCursor));
    float reach = iCurrentCursor.w * 3.0;
    float pulse = 0.75 + 0.25 * sin(iTime * 2.5);
    float halo = pow(clamp(1.0 - d / reach, 0.0, 1.0), 2.0) * 0.45 * pulse;
    // A light cursor is added as light; a dark one, on a light background, as a shade.
    vec3 c = iCurrentCursorColor.rgb;
    vec3 lit = term.rgb + c * halo * term.a;
    vec3 shaded = mix(term.rgb, c * term.a, halo * 0.6);
    fragColor = vec4(clamp(dot(c, vec3(0.3333)) > 0.5 ? lit : shaded, 0.0, 1.0), term.a);
}
