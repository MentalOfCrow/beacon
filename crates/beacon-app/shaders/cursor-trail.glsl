// Cursor trail: the cursor leaves a fading streak where it jumps from.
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
    float since = iTime - iTimeCursorChange;
    float fade = clamp(1.0 - since / 0.35, 0.0, 1.0);
    vec2 from = centre(iPreviousCursor);
    vec2 to = centre(iCurrentCursor);
    // The tail catches up with the head as it fades.
    vec2 tail = mix(from, to, 1.0 - fade);
    float d = segment(fragCoord, tail, to);
    float width = iCurrentCursor.w * 0.45;
    float streak = smoothstep(width, 0.0, d) * fade * fade;
    vec3 col = mix(term.rgb, iCurrentCursorColor.rgb * term.a, streak * 0.6);
    fragColor = vec4(col, term.a);
}
