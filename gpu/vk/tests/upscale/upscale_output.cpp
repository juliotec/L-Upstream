// Where the upscale stand-in writes when the package names its output (vk_draw.cpp upscale_stub, cut: upout_stub).
// The destination's IDENTITY at every taker -- vkCmdBlitImage, texture_written, typed_upscale, fixed_share_upscale,
// movie_upscale and route_publish -- not merely that something was written. A game can bind its 4096x11264 R8 font
// atlas beside its 3840x2160 picture in the same pass; the largest-bound-image rule of the day stretched the
// scene over the atlas and erased the glyph coverage its text draws multiply by (an image of the picture's shape now
// comes first; these cases cover both rules and where they disagree) (a package's shaders.txt: upscale-output
// e0aecd990ba0f86c slot=1). Each case is its own process: the package table (game_shaders::table()) and the stubs'
// globals are read once into statics, and the asserts end it.
#undef NDEBUG
#include "game_shaders_given.h"
#include "self_run.h"
#include "std_all.h"
#include <cassert>

using VkCommandBuffer = uintptr_t;
using VkImage = uintptr_t;
using VkImageView = uintptr_t;
constexpr VkImageView VK_NULL_HANDLE = 0;
using VkPhysicalDevice = uintptr_t;
using VkFormat = uint32_t;
using VkFormatFeatureFlags = uint32_t;
using VkImageAspectFlags = uint32_t;
using VkImageType = uint32_t;
using VkImageViewType = uint32_t;
constexpr uint32_t VK_IMAGE_VIEW_TYPE_2D = 1;
using VkSampleCountFlagBits = uint32_t;
using VkImageLayout = uint32_t;
using VkFilter = uint32_t;
constexpr uint32_t VK_FORMAT_UNDEFINED = 0, VK_FORMAT_R8_UNORM = 9, VK_FORMAT_B10G11R11_UFLOAT_PACK32 = 122,
                   VK_FORMAT_E5B9G9R9_UFLOAT_PACK32 = 123, VK_FORMAT_R8G8B8A8_UNORM = 37,
                   VK_FORMAT_R16G16B16A16_SFLOAT = 97;
constexpr uint32_t VK_IMAGE_TYPE_2D = 1, VK_IMAGE_ASPECT_COLOR_BIT = 1, VK_SAMPLE_COUNT_1_BIT = 1,
                   VK_IMAGE_LAYOUT_GENERAL = 1, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL = 2,
                   VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL = 5, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL = 6,
                   VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL = 7, VK_FILTER_LINEAR = 1;
constexpr uint32_t VK_FORMAT_FEATURE_BLIT_SRC_BIT = 1, VK_FORMAT_FEATURE_BLIT_DST_BIT = 2,
                   VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT = 4,
                   VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT = 8, VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT = 16;
struct VkFormatProperties {
    VkFormatFeatureFlags optimalTilingFeatures{};
};
struct Subresource {
    uint32_t aspectMask{}, mipLevel{}, baseArrayLayer{}, layerCount{};
};
struct Offset {
    int32_t x{}, y{}, z{};
};
struct VkImageBlit {
    Subresource srcSubresource;
    Offset srcOffsets[2];
    Subresource dstSubresource;
    Offset dstOffsets[2];
};
constexpr int NVN_FORMAT_RGB9E5F = 64, NVN_FORMAT_R11G11B10F = 63;
constexpr unsigned NVN_TEXTURE_SWIZZLE_R = 2, NVN_TEXTURE_SWIZZLE_G = 3, NVN_TEXTURE_SWIZZLE_B = 4;
struct Desc {
    int target = 2, format = 64;
    unsigned width = 64, height = 32, depth = 1;
    unsigned swizzle_r = 2, swizzle_g = 3, swizzle_b = 4;
};
struct nvn_tex {
    Desc d;
    uint64_t gpu = 10, serial = 99;
};
struct nvn_view {};
struct NvnState {
    uint64_t tex[6][32]{}, sep_tex[6][128]{}, img[6][32]{};
    struct { uint64_t serial = 7; struct { uint64_t data = 9; } sd[6]; } prog;
    bool has_prog = true;
};
struct Texture {
    VkImage image = (VkImage)11;
    VkFormat format = VK_FORMAT_B10G11R11_UFLOAT_PACK32;
    unsigned width = 64, height = 32, depth = 1, layers = 1, levels = 1, skip = 0;
    VkImageType type = VK_IMAGE_TYPE_2D;
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    uint8_t eyes = 1;
    bool bc = false;
    VkSampleCountFlagBits samples = VK_SAMPLE_COUNT_1_BIT;
    bool color_dcc = false, dcc_shadow_live = false, dcc_sampled_after_write = false;
    VkImage dcc_shadow_image = 0;
    VkImageLayout layout = VK_IMAGE_LAYOUT_GENERAL;
};
namespace color_dcc {
inline bool shadow_discard_allowed(bool, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, VkImageLayout) { return false; }
}
bool is_dcc_color_texture(const Texture* t) { return t && t->color_dcc; }
bool texture_dcc_shadow_direct_sample_on() { return true; }
void texture_dcc_shadow_enter(VkCommandBuffer, Texture*, bool, bool = true, bool = false) {}
void texture_transition_layout(VkCommandBuffer, Texture* t, VkImageLayout l, bool = false) { t->layout = l; }
namespace upscale_route { enum class Route { Network, StandIn, Blit, Engine, Stretch }; }
namespace upscaler_rows { enum { GAME = 0, FSR3 = 1 }; }
enum class ViewUse { Sample, Storage };

// --- the pass's images: each with its own identity (its binding handle, its gpu address, its VkImage) ---
struct Pic {
    const char* name = "?";
    unsigned id = 0;   // (the handle in s.img/s.tex: its low bits are what texture_of is asked for)
    Texture t{};
    nvn_tex n{};
};
static Pic pics[6];
static int npics = 0;
static Pic& pic_add(const char* name, unsigned id, unsigned w, unsigned h, VkFormat fmt, int nvn_format) {
    assert(npics < 6);
    Pic& p = pics[npics++];
    p.name = name;
    p.id = id;
    p.t.image = (VkImage)(100 + id);
    p.t.format = fmt;
    p.t.width = w;
    p.t.height = h;
    p.n.d.target = 2;
    p.n.d.format = nvn_format;
    p.n.d.width = w;
    p.n.d.height = h;
    p.n.gpu = 1000 + id;
    p.n.serial = 500 + id;
    return p;
}
static Pic* pic_of_image(VkImage im) {
    for (int i = 0; i < npics; i++) if (pics[i].t.image == im) return &pics[i];
    return nullptr;
}
static const char* pic_name(const Texture* t) {
    for (int i = 0; i < npics; i++) if (&pics[i].t == t) return pics[i].name;
    return "?";
}
static VkImageView view_of(const Pic& p) { return (VkImageView)(300 + p.id); }

// --- what each taker was given: the destination's identity, not merely a count ---
static unsigned blits = 0, writes = 0, typed_calls = 0, share_calls = 0, movie_calls = 0, views = 0, routes = 0,
                unbound_logs = 0, full_size_logs = 0, notes = 0;
static Texture *blit_src = nullptr, *blit_dst = nullptr, *written_pic = nullptr, *typed_out = nullptr, *movie_out = nullptr;
static const Texture *share_in = nullptr, *share_out = nullptr, *route_in = nullptr, *route_out = nullptr;
static Offset blit_dst_extent{};
static VkImageView typed_in_view = 0, typed_out_view = 0, share_in_view = 0, share_out_view = 0;
static uint64_t movie_in_h = 0, movie_out_h = 0, noted_serial = 0, noted_code = 0, unbound_key = 0;
static uint32_t unbound_slot = 0, route_level = 99;
static upscale_route::Route route_kind = upscale_route::Route::Blit;
static bool route_known = false;
static bool share_ok = true, typed_ok = true, movie_ok = true, row_on = true;
static uint32_t cs_img_slots = 2, cs_tex_slots = 1;
static NvnState state;
static struct { VkPhysicalDevice physical{}; } dev;
thread_local Texture* stub_picture = nullptr;
thread_local Texture* stub_input = nullptr;
thread_local VkImageView stub_input_view = VK_NULL_HANDLE;
thread_local VkFormat stub_input_format = VK_FORMAT_UNDEFINED;

void cs_slot_counts(const NvnState&, uint32_t* t, uint32_t* i, uint32_t* sep = nullptr) {
    *t = cs_tex_slots;
    *i = cs_img_slots;
    if (sep) *sep = 0;
}
bool texture_of(int h, nvn_tex* t, nvn_view* v, bool* hv) {
    for (int i = 0; i < npics; i++) {
        if (pics[i].id == (unsigned)h) {
            *t = pics[i].n;
            *v = {};
            *hv = false;
            return true;
        }
    }
    return false;
}
Texture* texture_get(const nvn_tex* t, bool, bool = false) {
    for (int i = 0; i < npics; i++) if (pics[i].n.gpu == t->gpu) return &pics[i].t;
    return nullptr;
}
void vkGetPhysicalDeviceFormatProperties(VkPhysicalDevice, VkFormat, VkFormatProperties* p) {
    p->optimalTilingFeatures = VK_FORMAT_FEATURE_BLIT_SRC_BIT | VK_FORMAT_FEATURE_BLIT_DST_BIT |
                               VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT |
                               VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT | VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT;
}
void end_pass(VkCommandBuffer) {}
void full_barrier(VkCommandBuffer) {}
void logf(const char* format, ...) {
    if (std::strstr(format, "names its upscale output as image slot")) {
        unbound_logs++;
        va_list ap;
        va_start(ap, format);
        unbound_key = va_arg(ap, unsigned long long);
        unbound_slot = va_arg(ap, unsigned);
        va_end(ap);
    }
    if (std::strstr(format, "full-size network %016llx is drawn by the typed fallback")) full_size_logs++;
}
void texture_written(Texture* t) {
    written_pic = t;
    writes++;
}
bool dump_on() { return false; }
void dump_image(VkCommandBuffer, Texture*, unsigned, unsigned, const char*) {}
bool movie_upscale(VkCommandBuffer, uint64_t in_h, uint64_t out_h, Texture* dst) {
    movie_in_h = in_h;
    movie_out_h = out_h;
    movie_out = dst;
    movie_calls++;
    return movie_ok;
}
VkImageView texture_view(Texture* t, const nvn_tex*, const nvn_view* v, VkImageViewType type, ViewUse use,
                         VkFormat* f, VkFormat forced = VK_FORMAT_UNDEFINED) {
    assert(!v && type == VK_IMAGE_VIEW_TYPE_2D && f);
    const Pic* p = nullptr;
    for (int i = 0; i < npics; i++) if (&pics[i].t == t) p = &pics[i];
    assert(p);
    *f = forced ? forced : (use == ViewUse::Sample ? (VkFormat)VK_FORMAT_E5B9G9R9_UFLOAT_PACK32 : t->format);
    views++;
    return view_of(*p);
}
static bool typed_upscale(VkCommandBuffer, VkImageView input, VkImageView output, Texture* t, uint32_t level,
                          uint64_t, const char*, bool, VkImageLayout = VK_IMAGE_LAYOUT_GENERAL) {
    assert(level == 0);
    typed_in_view = input;
    typed_out_view = output;
    typed_out = t;
    typed_calls++;
    return typed_ok;
}
static bool fixed_share_upscale(VkCommandBuffer, VkImageView input, VkImageView output, const Texture* in, Texture* out,
                                VkImageLayout = VK_IMAGE_LAYOUT_GENERAL) {
    share_in_view = input;
    share_out_view = output;
    share_in = in;
    share_out = out;
    share_calls++;
    return share_ok;
}
void vkCmdBlitImage(VkCommandBuffer, VkImage a, VkImageLayout al, VkImage b, VkImageLayout bl, uint32_t n,
                    const VkImageBlit* r, VkFilter filter) {
    assert(al == VK_IMAGE_LAYOUT_GENERAL && bl == VK_IMAGE_LAYOUT_GENERAL && n == 1 && filter == VK_FILTER_LINEAR);
    Pic* pa = pic_of_image(a);
    Pic* pb = pic_of_image(b);
    assert(pa && pb);
    assert(r->srcSubresource.mipLevel == 0 && r->dstSubresource.mipLevel == 0);
    assert(r->srcOffsets[1].x == (int32_t)pa->t.width && r->srcOffsets[1].y == (int32_t)pa->t.height &&
           r->dstOffsets[1].x == (int32_t)pb->t.width && r->dstOffsets[1].y == (int32_t)pb->t.height);
    blit_src = &pa->t;
    blit_dst = &pb->t;
    blit_dst_extent = r->dstOffsets[1];
    blits++;
}
static void route_publish(upscale_route::Route route, bool known, const Texture* in, const Texture* out, uint32_t level,
                          int = 0, bool = false) {
    route_kind = route;
    route_known = known;
    route_in = in;
    route_out = out;
    route_level = level;
    routes++;
}
bool temporal_wanted() { return false; }
bool temporal_spatial() { return false; }
namespace fsr3_inputs { bool wanted() { return false; } }
bool world_depth_wanted() { return false; }
void temporal_world_depth(VkCommandBuffer, bool, const Texture*, const Texture*, uint32_t) {
    assert(false && "the World roots' depth is not asked here");
}
static bool temporal_rejected_network(VkCommandBuffer, uint64_t, Texture*, const nvn_tex*, Texture*, const nvn_tex*) {
    return false;   // (no engine wants this network here)
}
bool scene_rgba16f() { return false; }
static const Texture* given_picture = nullptr;   // (what the game's own DLSS made this frame)
bool temporal_was_given(const Texture* t) { return t && t == given_picture; }
static bool scene_takers_no_engine() { return false; }
static bool temporal_sharpen_pair(VkFormat, VkFormat) { return false; }
static void temporal_note_picture(const Texture*, uint32_t) {}
bool skip_tail_on() { return row_on; }
void skip_tail_note_upscale(uint64_t serial, uint64_t code) { notes++, noted_serial = serial, noted_code = code; }

static void reset() {
    npics = 0;
    state = NvnState{};
    blits = writes = typed_calls = share_calls = movie_calls = views = routes = 0;
    unbound_logs = full_size_logs = notes = 0;
    blit_src = blit_dst = written_pic = typed_out = movie_out = nullptr;
    share_in = share_out = route_in = route_out = nullptr;
    typed_in_view = typed_out_view = share_in_view = share_out_view = 0;
    blit_dst_extent = {};
    movie_in_h = movie_out_h = noted_serial = noted_code = unbound_key = 0;
    unbound_slot = 0;
    route_level = 99;
    given_picture = nullptr;
    route_kind = upscale_route::Route::Blit;
    route_known = false;
    share_ok = typed_ok = movie_ok = row_on = true;
    cs_img_slots = 2;
    cs_tex_slots = 1;
}

// --- the code under test, cut out of the renderer (cuts.toml: upout_stub) ---
bool gameplay_network(uint64_t key);
#include "cut/upout_stub.inc"

#define WANT(ok, code, ...)                                       \
    do {                                                          \
        if (!(ok)) {                                              \
            std::printf("RED: %s: ", mode.c_str());               \
            std::printf(__VA_ARGS__);                             \
            std::printf("\n");                                    \
            return code;                                          \
        }                                                         \
    } while (0)

static int run_case(const std::string& mode) {
    reset();
    const uint64_t NAMED = 0xe0aecd990ba0f86cULL;     // (an upscale network whose package names its output)
    const uint64_t FULL = 0x9dc98871eb7fc101ULL;   // (a full-size gameplay network, as upscale_fallback.cpp's 9dc)
    const uint64_t S42 = 0x19346f9c9299279eULL, S33 = 0x0775215f8da720e6ULL;   // (the 42% and 33% fixed shares)
    auto bind = [&](unsigned slot, const Pic& p) { state.img[5][slot] = p.id; };
    auto sample = [&](unsigned slot, const Pic& p) { state.tex[5][slot] = p.id; };
    struct Trio { Pic* big; Pic* picture; Pic* scene; };
    const auto atlas_pass=[&](unsigned bw, unsigned bh, VkFormat bfmt, const char* bname) -> Trio {
        Pic& big = pic_add(bname, 1, bw, bh, bfmt, NVN_FORMAT_R11G11B10F);
        Pic& picture = pic_add("picture", 2, 3840, 2160, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        Pic& scene = pic_add("scene", 3, 1920, 1080, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        bind(0, big);
        bind(1, picture);
        sample(0, scene);
        return Trio{&big, &picture, &scene};
    };

    // The two-image case: the atlas is larger than the picture, slot=1 names the picture. The blit, the
    // written texture and the published route must all be the picture, never the atlas.
    if (mode == "atlas") {
        const Trio p = atlas_pass(4096, 11264, VK_FORMAT_R8_UNORM, "font atlas");
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(blits == 1, 2, "%u blits, want 1", blits);
        WANT(blit_dst == &p.picture->t && blit_src == &p.scene->t, 3,
             "the blit wrote %s from %s, want the picture from the scene", pic_name(blit_dst), pic_name(blit_src));
        WANT(blit_dst != &p.big->t, 4, "the stretch went over the font atlas");
        WANT(blit_dst_extent.x == 3840 && blit_dst_extent.y == 2160, 5,
             "the blit's destination extent is %dx%d, want 3840x2160", blit_dst_extent.x, blit_dst_extent.y);
        WANT(writes == 1 && written_pic == &p.picture->t, 6,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(typed_calls == 0 && share_calls == 0 && movie_calls == 0, 7, "a path other than the blit drew");
        WANT(routes == 1 && route_kind == upscale_route::Route::Blit && route_out == &p.picture->t &&
             route_in == &p.scene->t && !route_known && route_level == 0, 8,
             "route_publish got %s as the destination, want the picture", pic_name(route_out));
        WANT(unbound_logs == 0 && notes == 0, 9, "the named slot was reported unbound, or another program's pass noted");
        std::printf("PASS: %s: the stretch goes to the named picture, the atlas is untouched\n", mode.c_str());
        return 0;
    }

    // The same two-image pass, but the scene is RGB9E5: the typed fallback draws it. Its output view and texture,
    // the written texture and the route must all be the named picture.
    if (mode == "atlas-typed") {
        const Trio p = atlas_pass(4096, 11264, VK_FORMAT_R8_UNORM, "font atlas");
        p.scene->n.d.format = NVN_FORMAT_RGB9E5F;
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(typed_calls == 1 && typed_out == &p.picture->t, 2,
             "the typed fallback wrote %s, want the picture", pic_name(typed_out));
        WANT(typed_in_view == view_of(*p.scene) && typed_out_view == view_of(*p.picture), 3,
             "the typed fallback's views are not the scene's and the picture's");
        WANT(writes == 1 && written_pic == &p.picture->t, 4,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(blits == 0 && share_calls == 0 && movie_calls == 0, 5, "a path other than the typed fallback drew");
        WANT(routes == 1 && route_kind == upscale_route::Route::StandIn && route_out == &p.picture->t &&
             route_in == &p.scene->t && !route_known && route_level == 0, 6,
             "route_publish got %s as the destination, want the picture", pic_name(route_out));
        WANT(unbound_logs == 0, 7, "the named slot was reported unbound");
        std::printf("PASS: %s: the typed fallback writes the named picture\n", mode.c_str());
        return 0;
    }

    // A wrong same-aspect distractor: 5120x2880 is 16:9 and larger than the picture, so the largest-image rule and
    // an aspect heuristic would both take it. The named slot must still win.
    if (mode == "distractor") {
        const Trio p = atlas_pass(5120, 2880, VK_FORMAT_B10G11R11_UFLOAT_PACK32, "same-aspect distractor");
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(blits == 1 && blit_dst == &p.picture->t && blit_src == &p.scene->t, 2,
             "the blit wrote %s, want the picture (not the larger same-aspect distractor)", pic_name(blit_dst));
        WANT(blit_dst != &p.big->t, 3, "the stretch went over the distractor");
        WANT(writes == 1 && written_pic == &p.picture->t, 4,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(routes == 1 && route_kind == upscale_route::Route::Blit && route_out == &p.picture->t, 5,
             "route_publish got %s as the destination, want the picture", pic_name(route_out));
        WANT(unbound_logs == 0, 6, "the named slot was reported unbound");
        std::printf("PASS: %s: the named picture beats the larger same-aspect distractor\n", mode.c_str());
        return 0;
    }

    // A movie pass with a same-size candidate: the largest-image rule keeps the first of equals (slot 0), so only
    // the named slot picks the picture. The movie path writes it and publishes no route.
    if (mode == "movie-tie") {
        Pic& cand = pic_add("same-size candidate", 1, 1920, 1080, VK_FORMAT_R8G8B8A8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& picture = pic_add("movie picture", 2, 1920, 1080, VK_FORMAT_R8G8B8A8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& scene = pic_add("scene", 3, 960, 540, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        bind(0, cand);
        bind(1, picture);
        sample(0, scene);
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(movie_calls == 1 && movie_out == &picture.t, 2,
             "the movie path wrote %s, want the named picture", pic_name(movie_out));
        WANT(movie_in_h == scene.id && movie_out_h == picture.id, 3,
             "the movie path's handles are %llu -> %llu, want the scene's into the picture's",
             (unsigned long long)movie_in_h, (unsigned long long)movie_out_h);
        WANT(writes == 1 && written_pic == &picture.t, 4,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(blits == 0 && typed_calls == 0 && share_calls == 0, 5, "a path other than the movie path drew");
        WANT(routes == 0, 6, "the movie path published a route");
        WANT(unbound_logs == 0 && notes == 0, 7, "the named slot was reported unbound, or a movie's pass noted");
        std::printf("PASS: %s: the movie path writes the named picture, not the same-size candidate\n", mode.c_str());
        return 0;
    }

    // A movie pass with a legitimately differently shaped output: 1440x1080 (4:3) from a 16:9 scene, beside a larger
    // 2560x1440 distractor. Naming carries the odd shape past the largest-image rule.
    if (mode == "movie-shaped") {
        Pic& big = pic_add("larger distractor", 1, 2560, 1440, VK_FORMAT_R8G8B8A8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& picture = pic_add("4:3 movie picture", 2, 1440, 1080, VK_FORMAT_R8G8B8A8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& scene = pic_add("scene", 3, 960, 540, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        bind(0, big);
        bind(1, picture);
        sample(0, scene);
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(movie_calls == 1 && movie_out == &picture.t && movie_out != &big.t, 2,
             "the movie path wrote %s, want the named 4:3 picture", pic_name(movie_out));
        WANT(writes == 1 && written_pic == &picture.t, 3,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(blits == 0 && typed_calls == 0 && share_calls == 0 && routes == 0, 4,
             "a path other than the movie path drew, or a route was published");
        WANT(unbound_logs == 0, 5, "the named slot was reported unbound");
        std::printf("PASS: %s: the movie path writes the named differently shaped picture\n", mode.c_str());
        return 0;
    }

    // The full-size gameplay network at 100% (input the picture's own size) and at 83%: the typed fallback draws it
    // into the named picture, the route is a known stand-in, and Skip Upscaler Wait notes it.
    if (mode == "full-100" || mode == "full-83") {
        Pic& atlas = pic_add("font atlas", 1, 4096, 11264, VK_FORMAT_R8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& picture = pic_add("picture", 2, 2560, 1440, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        const unsigned iw = mode == "full-100" ? 2560 : 2125, ih = mode == "full-100" ? 1440 : 1195;
        Pic& input = pic_add("3D", 3, iw, ih, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_RGB9E5F);
        bind(0, atlas);
        bind(1, picture);
        sample(0, input);
        GameShadersGiven given("upscaler-full 9dc98871eb7fc101;upscale-output 9dc98871eb7fc101 slot=1");
        const bool done = upscale_stub(0, state, FULL);
        WANT(done, 1, "the dispatch was left out");
        WANT(typed_calls == 1 && typed_out == &picture.t, 2,
             "the typed fallback wrote %s, want the named picture", pic_name(typed_out));
        WANT(typed_in_view == view_of(input) && typed_out_view == view_of(picture), 3,
             "the typed fallback's views are not the 3D's and the picture's");
        WANT(writes == 1 && written_pic == &picture.t && blits == 0, 4,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(routes == 1 && route_kind == upscale_route::Route::StandIn && route_known &&
             route_out == &picture.t && route_in == &input.t && route_level == 0, 5,
             "route_publish got %s (known=%d), want the named picture as a known stand-in", pic_name(route_out), (int)route_known);
        WANT(full_size_logs == 1, 6, "the full-size typed-fallback log did not fire once (%u)", full_size_logs);
        WANT(notes == 1 && noted_serial == 7 && noted_code == 9, 7,
             "Skip Upscaler Wait did not note the gameplay upscale (notes %u)", notes);
        WANT(unbound_logs == 0, 8, "the named slot was reported unbound");
        std::printf("PASS: %s: the full-size network draws into the named picture\n", mode.c_str());
        return 0;
    }

    // 100 % Render resolution in a game with a DLSS of its own: it makes the picture at the output's size, and a network, no known one,
    // carries it on into the image the interface is drawn on. Left out, that image kept the frame before's, and the
    // interface piled up on itself (RX 580: letters and glows drawn solid). By the picture the game's DLSS made, and by the
    // package's line; a program with neither, reading and writing images of one size, is no upscale and stays left out.
    if (mode == "same-size-given" || mode == "same-size-named" || mode == "same-size-other") {
        const Trio p = atlas_pass(4096, 11264, VK_FORMAT_R8_UNORM, "font atlas");
        p.scene->t.width = p.scene->n.d.width = 3840;
        p.scene->t.height = p.scene->n.d.height = 2160;
        if (mode == "same-size-given") given_picture = &p.scene->t;
        GameShadersGiven given(mode == "same-size-named" ? "upscale-output e0aecd990ba0f86c slot=1" : "");
        const bool done = upscale_stub(0, state, NAMED);
        if (mode == "same-size-other") {
            WANT(!done && writes == 0 && blits == 0 && typed_calls == 0, 1, "a program that is no upscale was drawn as one");
            std::printf("PASS: %s: left out\n", mode.c_str());
            return 0;
        }
        WANT(done, 1, "the pass was left out: the picture keeps the frame before's");
        WANT(blits == 1 && blit_dst == &p.picture->t && blit_src == &p.scene->t, 2,
             "the blit wrote %s, want the picture", pic_name(blit_dst));
        WANT(writes == 1 && written_pic == &p.picture->t, 3, "texture_written got %s, want the picture", pic_name(written_pic));
        std::printf("PASS: %s: the picture is written\n", mode.c_str());
        return 0;
    }

    // A named slot beyond the pass's own bindings: it must log and leave the dispatch out, not write elsewhere.
    if (mode == "slot-unbound") {
        Pic& atlas = pic_add("font atlas", 1, 4096, 11264, VK_FORMAT_R8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& scene = pic_add("scene", 3, 1920, 1080, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        bind(0, atlas);
        sample(0, scene);
        cs_img_slots = 1;   // (slot 1 is beyond the pass's own image bindings)
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(unbound_logs == 1 && unbound_key == NAMED && unbound_slot == 1, 1,
             "the unbound named slot is not logged (logs %u)", unbound_logs);
        WANT(!done, 2, "the dispatch was drawn though its named slot is not bound");
        WANT(writes == 0 && blits == 0 && typed_calls == 0 && share_calls == 0 && movie_calls == 0 && routes == 0, 3,
             "the dispatch wrote %s instead of being left out", pic_name(written_pic ? written_pic : blit_dst));
        std::printf("PASS: %s: the unbound named slot logs and leaves the dispatch out\n", mode.c_str());
        return 0;
    }

    // A named slot whose handle is 0 (unbound) though the pass has two image slots: same log-and-skip requirement.
    if (mode == "slot-zero") {
        Pic& atlas = pic_add("font atlas", 1, 4096, 11264, VK_FORMAT_R8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& scene = pic_add("scene", 3, 1920, 1080, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        bind(0, atlas);
        sample(0, scene);   // (img slot 1 stays unbound: handle 0)
        cs_img_slots = 2;
        GameShadersGiven given("upscale-output e0aecd990ba0f86c slot=1");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(unbound_logs == 1 && unbound_key == NAMED && unbound_slot == 1, 1,
             "the unbound named slot is not logged (logs %u)", unbound_logs);
        WANT(!done, 2, "the dispatch was drawn though its named slot is not bound");
        WANT(writes == 0 && blits == 0 && typed_calls == 0 && share_calls == 0 && movie_calls == 0 && routes == 0, 3,
             "the dispatch wrote %s instead of being left out", pic_name(written_pic ? written_pic : blit_dst));
        std::printf("PASS: %s: the zero-handle named slot logs and leaves the dispatch out\n", mode.c_str());
        return 0;
    }

    // A line that names no slot is refused by the parser (Table::wrong), and slot=1 parses to the value the stub reads.
    if (mode == "slot-missing") {
        const auto bad = game_shaders::parse("upscale-output e0aecd990ba0f86c");
        WANT(bad.wrong.size() == 1 && bad.find(game_shaders::Role::UpscaleOutput, NAMED) == nullptr, 1,
             "a line without slot= was taken");
        const auto good = game_shaders::parse("upscale-output e0aecd990ba0f86c slot=1");
        WANT(good.wrong.empty(), 2, "the package's own line was refused");
        const auto* e = good.find(game_shaders::Role::UpscaleOutput, NAMED);
        WANT(e && e->values.size() == 1 && e->values[0] == 1.0f, 3,
             "slot=1 did not parse to the value the stub reads");
        std::printf("PASS: %s: a value-less line is refused; slot=1 parses to 1\n", mode.c_str());
        return 0;
    }

    // The fixed-share control at 42% (2.4x) and 33% (3x): EASU refuses beyond 2x a side, so the typed fallback draws
    // the named picture; the share's own upscale is offered the named picture first, and the route is an unknown stand-in.
    if (mode == "share-42" || mode == "share-33") {
        Pic& atlas = pic_add("font atlas", 1, 4096, 11264, VK_FORMAT_R8_UNORM, NVN_FORMAT_R11G11B10F);
        Pic& picture = pic_add("picture", 2, 1920, 1080, VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_R11G11B10F);
        Pic& scene = pic_add("scene", 3, mode == "share-42" ? 800 : 640, mode == "share-42" ? 450 : 360,
                             VK_FORMAT_B10G11R11_UFLOAT_PACK32, NVN_FORMAT_RGB9E5F);
        bind(0, atlas);
        bind(1, picture);
        sample(0, scene);
        share_ok = false;   // (EASU refuses beyond 2x a side: 42% is 2.4x, 33% 3x -- upscalers.md)
        GameShadersGiven given(mode == "share-42"
            ? "upscaler-share 19346f9c9299279e at=5;upscale-output 19346f9c9299279e slot=1"
            : "upscaler-share 0775215f8da720e6 at=4;upscale-output 0775215f8da720e6 slot=1");
        const bool done = upscale_stub(0, state, mode == "share-42" ? S42 : S33);
        WANT(done, 1, "the dispatch was left out");
        WANT(share_calls == 1 && share_out == &picture.t && share_in == &scene.t, 2,
             "the fixed share's own upscale was offered %s, want the named picture", pic_name(share_out));
        WANT(share_in_view == view_of(scene) && share_out_view == view_of(picture), 3,
             "the fixed share's views are not the scene's and the picture's");
        WANT(typed_calls == 1 && typed_out == &picture.t, 4,
             "the linear stretch wrote %s, want the named picture", pic_name(typed_out));
        WANT(writes == 1 && written_pic == &picture.t && blits == 0, 5,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(routes == 1 && route_kind == upscale_route::Route::StandIn && !route_known &&
             route_out == &picture.t && route_in == &scene.t && route_level == 0, 6,
             "route_publish got %s, want the named picture as an unknown stand-in", pic_name(route_out));
        WANT(notes == 1, 7, "Skip Upscaler Wait did not note the fixed share's upscale (notes %u)", notes);
        WANT(unbound_logs == 0, 8, "the named slot was reported unbound");
        std::printf("PASS: %s: the fixed share draws into the named picture\n", mode.c_str());
        return 0;
    }

    // With no such line in the package, the shape rule chooses: an image whose shape matches a sampled picture's comes
    // before a larger one that does not. The atlas is larger than the picture but not its shape, so the picture
    // wins and the atlas keeps its letters. This pins the fallback the package line overrides.
    if (mode == "no-line") {
        const Trio p = atlas_pass(4096, 11264, VK_FORMAT_R8_UNORM, "font atlas");
        GameShadersGiven given("");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(blits == 1 && blit_dst == &p.picture->t && blit_src == &p.scene->t, 2,
             "without the package line the shape rule chooses: the blit wrote %s, want the picture", pic_name(blit_dst));
        WANT(writes == 1 && written_pic == &p.picture->t, 3,
             "texture_written got %s, want the picture", pic_name(written_pic));
        WANT(routes == 1 && route_kind == upscale_route::Route::Blit && route_out == &p.picture->t, 4,
             "route_publish got %s as the destination, want the picture", pic_name(route_out));
        WANT(unbound_logs == 0, 5, "a named slot was reported though the package names none");
        std::printf("PASS: %s: with no package line the shape rule picks the picture over the larger atlas\n",
                    mode.c_str());
        return 0;
    }

    // What the shape rule cannot tell apart: two bindings of the picture's own shape, the wrong one larger. The
    // heuristic takes the larger of the matching shapes, which here is not where the network writes. This case records
    // the limit as it stands, because the package line is how a game says which one it is: the distractor case above
    // names the same pass and gets the picture.
    if (mode == "shape-tie") {
        const Trio p = atlas_pass(5120, 2880, VK_FORMAT_B10G11R11_UFLOAT_PACK32, "same-shape distractor");
        GameShadersGiven given("");
        const bool done = upscale_stub(0, state, NAMED);
        WANT(done, 1, "the dispatch was left out");
        WANT(blits == 1 && blit_dst == &p.big->t, 2,
             "with two images of the picture's shape the larger one is written: got %s", pic_name(blit_dst));
        WANT(writes == 1 && written_pic == &p.big->t, 3,
             "texture_written got %s, want the larger same-shape image", pic_name(written_pic));
        std::printf("PASS: %s: two images of the same shape, and the heuristic takes the larger (the package line settles this)\n",
                    mode.c_str());
        return 0;
    }

    std::printf("RED: %s: no such case\n", mode.c_str());
    return 99;
}

TEST_CASE("upscale_output: the stand-in writes where the package names") {
    for (const char* c : {"atlas", "atlas-typed", "distractor", "movie-tie", "movie-shaped", "full-100", "full-83",
                          "same-size-given", "same-size-named", "same-size-other", "slot-unbound", "slot-zero", "slot-missing", "share-42", "share-33", "no-line", "shape-tie"}) {
        CAPTURE(c);
        const SelfRun r = run_self(c);
        CAPTURE(r.out);
        CHECK(r.status == 0);
    }
}
LS_SELF_MAIN(run_case)
