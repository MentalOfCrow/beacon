// Reading line: the line the cursor is on is set off from the rest, to keep your place.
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
    // Lighter on a dark background, darker on a light one.
    vec4 back = texture(iChannel0, vec2(0.5) / iResolution.xy);
    float way = dot(back.rgb, vec3(0.3333)) > 0.5 * max(back.a, 0.001) ? -1.0 : 1.0;
    vec3 col = term.rgb + way * inside * vec3(0.05, 0.055, 0.07) * term.a;
    fragColor = vec4(clamp(col, 0.0, 1.0), term.a);
}
