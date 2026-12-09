// Reading line: the line the cursor is on is lit, to keep your place.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    // The cursor's rectangle: x, y of its top-left corner (y from the bottom), width, height.
    float top = iCurrentCursor.y;
    float bottom = iCurrentCursor.y - iCurrentCursor.w;
    float inside = step(bottom, fragCoord.y) * step(fragCoord.y, top);
    vec3 col = term.rgb + inside * vec3(0.05, 0.055, 0.07) * term.a;
    fragColor = vec4(clamp(col, 0.0, 1.0), term.a);
}
