// Cursor ripple: a ring spreads from the cursor each time it moves.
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
    float since = iTime - iTimeCursorChange;
    vec2 away = fragCoord - centre(iCurrentCursor);
    float d = length(away);
    float radius = since * 420.0;
    float fade = clamp(1.0 - since / 0.6, 0.0, 1.0);
    float ring = exp(-pow((d - radius) / 14.0, 2.0)) * fade;
    // The ring bends what is under it a little, and lights it.
    vec2 push = normalize(away + vec2(0.0001)) * ring * 5.0;
    vec4 term = texture(iChannel0, (fragCoord - push) / iResolution.xy);
    fragColor = vec4(clamp(term.rgb + iCurrentCursorColor.rgb * ring * 0.25 * term.a, 0.0, 1.0), term.a);
}
