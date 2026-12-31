#version 450
// (longshot) The world layer's models' fragments (gpu/vk/vk_world_layer.cpp draw_models): the part's base colour (its factor,
// its texture sampled as linear colour), its alpha as the part's mode takes it (opaque, masked at its cutoff, blended), lit
// by one light from above (not the game's lights: an overlay object, the spec's 10.1) through its normal, metallic-roughness
// and occlusion maps, its own light added, then tested against the scene's depth at its pixel as world.frag tests the shapes
// (the same bias; hidden, or a third of its alpha, by its occlude mode).
layout(set = 0, binding = 1) uniform sampler2D tex;     // (the part's base colour texture, or a white texel)
layout(set = 0, binding = 4) uniform sampler2D normal_map;      // (its maps, each a white texel when it has none:
layout(set = 0, binding = 5) uniform sampler2D metal_rough_map; //  data, sampled as it is; the emissive one colour)
layout(set = 0, binding = 6) uniform sampler2D emissive_map;
layout(set = 0, binding = 7) uniform sampler2D occlusion_map;
layout(set = 0, binding = 2) uniform sampler2D depth;   // (the scene's depth, its depth aspect; texelFetch only)
struct D {   // (model.vert's)
    vec4 r0, r1, r2, base, d;
    uvec4 e;
    vec4 m;
    vec4 glow;
};
layout(std430, set = 0, binding = 3) readonly buffer Draws { D draws[]; };
layout(push_constant) uniform P {
    layout(row_major) mat4 vp;
    vec4 js;      // jitter, the picture's size (px)
    vec4 proj;    // p00, p11, the depth model's a and b: device depth = a + b / distance
    vec4 scene;   // the scene's depth size (texels), the picture's lines / 1080
    uint draw;
    float eye[3];   // the camera's place in the world
} pc;
layout(location = 0) in vec4 v_color;
layout(location = 1) in vec2 v_uv;
layout(location = 2) in float v_dist;
layout(location = 3) in vec3 v_normal;
layout(location = 4) flat in uint v_flags;
layout(location = 5) flat in vec2 v_alpha;
layout(location = 6) in vec3 v_world;
layout(location = 7) in vec4 v_tangent;
layout(location = 8) in float v_vertex_a;   // the vertex colour's alpha, the material's (glTF COLOR_0)
layout(location = 0) out vec4 color;

const vec3 kLight = vec3(0.3119, 0.8733, 0.3743);   // (normalize(0.35, 0.98, 0.42): from above, a little to the side)

float bias(float dist) { return 0.05 + 0.004 * dist; }

// (a highlight's lobe, cos^power of the angle to the half way: none at or past 90 degrees. Not pow(max(c, 0), power): pow is
// exp2(power * log2(c)), and at roughness 1 the power is 0, so 0 * -inf made NaN where the half way is at 90 degrees or past,
// black specks on the matte parts that, drawn first, stayed under the parts drawn over them: their blend keeps
// NaN * (1 - alpha), NaN even at alpha 1)
float lobe(float c, float power) { return c > 0.0 ? pow(c, power) : 0.0; }

void main() {
    vec3 rgb = v_color.rgb;
    // (the vertex's alpha is the material's, before its mode: a MASK part cut by it, an OPAQUE one left whole)
    float a = v_alpha.x * v_vertex_a;
    if ((v_flags & 16u) != 0u) {
        const vec4 t = texture(tex, v_uv);
        rgb *= t.rgb;
        a *= t.a;
    }
    // (its maps, each read under its flag alone, one for the whole part, and before the mask's discard: a read's mip comes
    // from the pixels beside it, so all of them have to get here)
    const uint f = v_flags;
    vec2 bump = vec2(0.5), metal_rough = vec2(1.0);
    float occluded = 1.0;
    vec3 glows = vec3(1.0);
    if ((f & 32u) != 0u) bump = texture(normal_map, v_uv).rg;
    if ((f & 64u) != 0u) metal_rough = texture(metal_rough_map, v_uv).gb;   // (roughness, metal)
    if ((f & 128u) != 0u) glows = texture(emissive_map, v_uv).rgb;
    if ((f & 256u) != 0u) occluded = texture(occlusion_map, v_uv).r;
    const uint mode = (v_flags >> 2) & 3u;
    if (mode == 1u && a < v_alpha.y) discard;
    if (mode != 2u) a = 1.0;
    // (two-sided: a face seen from behind is lit as its other side)
    vec3 n = normalize(v_normal);
    if (!gl_FrontFacing) n = -n;
    const uint di = pc.draw;
    const vec4 dm = draws[di].m;
    const vec3 toward = kLight, sun = vec3(0.55), sky = vec3(0.45);   // (its light: the way toward it, its sun, its ambient)
    // (its normal map: tangent space, x along +u, y the bitangent (normal x tangent x handedness), z out; a two-channel
    // map's z made again from x and y, then its scale on x and y alone, as glTF says)
    if ((f & 32u) != 0u && dot(v_tangent.xyz, v_tangent.xyz) > 1e-8) {
        vec3 t = normalize(v_tangent.xyz - n * dot(n, v_tangent.xyz));
        const vec3 b = cross(n, t) * (v_tangent.w < 0.0 ? -1.0 : 1.0);
        const vec2 xy = bump * 2.0 - 1.0;
        const vec3 tn = vec3(xy * dm.x, sqrt(max(1.0 - dot(xy, xy), 0.0)));
        n = normalize(t * tn.x + b * tn.y + n * tn.z);
    }
    const float occlusion = mix(1.0, occluded, dm.w);
    vec3 diffuse = sky * occlusion + sun * max(dot(n, toward), 0.0);
    // (shiny: highlights of its sun, and the sky's reflection; else matte)
    const bool shiny = (f & 512u) != 0u;
    const float metal = dm.y * metal_rough.y, rough = clamp(dm.z * metal_rough.x, 0.05, 1.0);
    const vec3 view = normalize(vec3(pc.eye[0], pc.eye[1], pc.eye[2]) - v_world);
    const float power = 2.0 / max(rough * rough * rough * rough, 1e-4) - 2.0;   // (Blinn-Phong of the roughness)
    const float norm = (power + 8.0) / 25.13274;                              // ((power + 8) / 8 pi)
    vec3 shine = vec3(0.0);
    if (shiny) shine += sun * norm * lobe(dot(n, normalize(toward + view)), power) * max(dot(n, toward), 0.0);
    if (shiny) {
        const vec3 base = rgb;
        const vec3 f0 = mix(vec3(0.04), base, metal);
        const float nv = max(dot(n, view), 0.0);
        const vec3 fresnel = f0 + (1.0 - f0) * pow(1.0 - nv, 5.0) * (1.0 - rough);
        // (the sky it reflects: the ambient's colour, brighter toward the zenith and the sun, dimmer below)
        const vec3 r = reflect(-view, n);
        const vec3 mirrored = sky * (0.6 + 0.6 * max(r.y, 0.0)) + sun * 0.5 * pow(max(dot(r, toward), 0.0), 8.0);
        rgb = base * (1.0 - metal) * diffuse + fresnel * (shine + mirrored * occlusion * (1.0 - rough) * (1.0 - rough));
    } else {
        rgb *= diffuse;
    }
    // (its own light)
    rgb += draws[di].glow.rgb * glows;
    a *= v_color.a;
    const uint occlude = v_flags & 3u;
    if (occlude != 2u) {
        const ivec2 at = clamp(ivec2(floor(gl_FragCoord.xy / pc.js.zw * pc.scene.xy)), ivec2(0), ivec2(pc.scene.xy) - 1);
        const float d = texelFetch(depth, at, 0).r;
        const float den = d - pc.proj.z;
        const float v = abs(den) < 1e-12 ? 1e30 : pc.proj.w / den;
        const float scene = v > 0.0 ? v : 1e30;
        if (scene < v_dist - bias(v_dist)) a *= occlude == 1u ? 1.0 / 3.0 : 0.0;
    }
    if (a < 0.002) discard;
    color = vec4(rgb, a);
}
