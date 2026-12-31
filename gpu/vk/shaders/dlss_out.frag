#version 450
// (longshot) Graphics-pass counterpart of dlss_out.comp for Upscaler=Off onto DCC-compressed
// color targets: keeps RDNA2 hardware DCC active (no STORAGE_IMAGE shadow copy) and renders
// a single fullscreen triangle directly into COLOR_ATTACHMENT_OPTIMAL.
layout(set = 0, binding = 0) uniform sampler2D src;
layout(location = 0) out vec4 color;
layout(push_constant) uniform P { ivec2 size; } pc;
layout(constant_id = 0) const bool kSquare = true;
void main() {
    const ivec2 g = ivec2(gl_FragCoord.xy);
    vec3 c = all(equal(textureSize(src, 0), pc.size))
                 ? texelFetch(src, g, 0).rgb
                 : textureLod(src, gl_FragCoord.xy / vec2(pc.size), 0.0).rgb;
    c = max(c, vec3(0.0));
    if (kSquare) c *= c;
    color = vec4(c, 1.0);
}
