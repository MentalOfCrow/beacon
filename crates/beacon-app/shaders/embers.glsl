// Embers: sparks rise from the bottom of the pane.
//
// A Beacon built-in effect. The format is the one Ghostty and Shadertoy use:
// iChannel0 is the pane as drawn, with the origin at the bottom left. Copy
// this file to the shaders folder beside your settings to change it.

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
vec4 backdrop() {
    return texture(iChannel0, vec2(0.5) / iResolution.xy);
}
float ink(vec4 term, vec4 back) {
    return smoothstep(0.05, 0.3, length(term.rgb - back.rgb));
}
float lit(vec4 back) {
    return dot(back.rgb, vec3(0.3333)) > 0.5 * max(back.a, 0.001) ? -1.0 : 1.0;
}
// Put `fx` behind the text: added on a dark background, taken away on a light one.
vec4 behind(vec4 term, vec3 fx) {
    vec4 back = backdrop();
    return vec4(clamp(term.rgb + lit(back) * fx * (1.0 - ink(term, back)) * term.a, 0.0, 1.0), term.a);
}
float sparks(vec2 uv, float scale, float speed) {
    uv = uv * scale;
    uv.y -= iTime * speed;
    uv.x += sin(uv.y * 1.3 + scale) * 0.3;
    vec2 id = floor(uv);
    vec2 f = fract(uv) - 0.5;
    vec2 where = vec2(hash(id + 4.1), hash(id + 8.3)) - 0.5;
    float flickers = 0.5 + 0.5 * sin(iTime * 9.0 + hash(id) * 40.0);
    return smoothstep(0.07, 0.0, length(f - where * 0.6)) * step(0.7, hash(id)) * flickers;
}
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 term = texture(iChannel0, uv);
    vec2 p = fragCoord / iResolution.y;
    float s = sparks(p, 12.0, 1.4) + sparks(p + 4.0, 22.0, 0.9) * 0.6;
    // They cool and die out on the way up, over a glow at the bottom.
    float life = pow(1.0 - uv.y, 1.5);
    vec3 fire = mix(vec3(1.0, 0.25, 0.05), vec3(1.0, 0.8, 0.3), life);
    fragColor = behind(term, fire * s * life + vec3(0.35, 0.08, 0.0) * pow(1.0 - uv.y, 5.0) * 0.5);
}
