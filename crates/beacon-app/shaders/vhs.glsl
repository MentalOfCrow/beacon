// VHS tape: colour bleed, a rolling band of noise, a tired picture.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    // A band of tracking noise rolls up the screen.
    float roll = fract(iTime * 0.13);
    float band = smoothstep(0.06, 0.0, abs(uv.y - roll));
    float jitter = (hash(vec2(floor(fragCoord.y * 0.5), floor(iTime * 30.0))) - 0.5) * (0.0015 + band * 0.02);
    vec2 at = uv + vec2(jitter, 0.0);
    vec4 mid = texture(iChannel0, at);
    float bleed = 1.5 / iResolution.x;
    vec3 col = vec3(texture(iChannel0, at + vec2(bleed, 0.0)).r, mid.g, texture(iChannel0, at - vec2(bleed, 0.0)).b);
    float snow = hash(fragCoord + floor(iTime * 30.0)) * band * 0.35;
    col = col * (0.92 + 0.08 * sin(fragCoord.y * 3.14159)) + snow * mid.a;
    fragColor = vec4(clamp(col, 0.0, 1.0), mid.a);
}
