#version 460
layout(set = 1, binding = 0) uniform sampler2D scene;
layout(set = 1, binding = 1, std140) uniform Material {
    vec4 p0, p1, p2, p3, p4, p5, p6, p7;
    vec4 tint, axisX, axisY, axisZ, camera;
} m;
layout(location = 8) in vec4 localPosition;
layout(location = 0) out vec4 colour;

void main() {
    vec2 uv = gl_FragCoord.xy / vec2(textureSize(scene, 0));
    vec3 behind = texture(scene, uv).rgb;
    float band = 0.75 + 0.25 * sin(12.0 * localPosition.y);
    colour = vec4(mix(behind, m.p0.rgb, band * clamp(m.p0.a, 0.0, 1.0)), 1.0);
}
