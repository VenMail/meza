#version 460 core
// Meza's presence — the avatar field shader.
//
// A single continuous orb with organic breathing. Not a character, not a
// face. A soft gradient field with a low-frequency noise distortion that
// modulates with the breath. No rotation, no bounce, no overshoot — calm
// presence (docs/11-ui-ux-brief.md §5).

#include <flutter/runtime_effect.glsl>

// uSize: pixel size of the paint area (width, height).
uniform vec2 uSize;
// uBreath: 0..1 breath phase (sine-eased from Dart side).
uniform float uBreath;
// uSpeak: 0..1 speaking amplitude (currently: phoneme-independent).
uniform float uSpeak;
// uTime: seconds since widget mount. Slow movement only.
uniform float uTime;
// Gradient stops (RGB, alpha ignored).
uniform vec4 uColor0;
uniform vec4 uColor1;
uniform vec4 uColor2;

out vec4 fragColor;

// Cheap value-noise helpers. Good enough for a soft breathing field.
float hash(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    vec2 u = f * f * (3.0 - 2.0 * f);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

void main() {
    vec2 uv = FlutterFragCoord().xy / uSize;
    vec2 p = uv - 0.5;
    // Aspect-correct so the orb stays round.
    p.x *= uSize.x / uSize.y;
    float dist = length(p);

    // Breath modulates the effective radius, 0.92..1.08.
    float breathScale = 0.92 + uBreath * 0.16;
    float baseRadius = 0.42 * breathScale;

    // Gentle low-frequency field distortion — shifts the orb's contour so
    // it never looks like a plain circle.
    float n = vnoise(p * 3.0 + uTime * 0.12);
    float edge = baseRadius + 0.02 * (n - 0.5) + 0.015 * uSpeak;

    // Soft falloff from center to edge.
    float core = smoothstep(edge, edge * 0.4, dist);
    float halo = smoothstep(edge * 1.6, edge, dist);

    // Three-stop gradient from inner highlight to outer glow.
    vec3 grad = mix(
        uColor2.rgb,
        mix(uColor1.rgb, uColor0.rgb, smoothstep(0.0, edge, dist)),
        smoothstep(edge * 0.3, edge, dist)
    );

    vec3 rgb = grad * (0.65 + 0.35 * core);
    float alpha = clamp(core + halo * 0.35, 0.0, 1.0);

    fragColor = vec4(rgb, alpha);
}
