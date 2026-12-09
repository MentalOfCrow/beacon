// Spotlight: the pane dims away from the cursor.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec4 term = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 cursor = vec2(iCurrentCursor.x + iCurrentCursor.z * 0.5, iCurrentCursor.y - iCurrentCursor.w * 0.5);
    float d = length(fragCoord - cursor) / iResolution.y;
    float light = mix(0.55, 1.0, smoothstep(0.75, 0.1, d));
    fragColor = vec4(term.rgb * light, term.a);
}
