// FlatMap (gpu/vk/flat_map.h), behind the replay's per-draw caches (handle_hits, picks, a thread's pipelines), answers as
// std::unordered_map did on keys shaped like the replay's, through growth and clears; texture_view_of, built over each,
// makes the same views, asks its stubs the same things in the same order.
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan_core.h>
#include "check.h"
#include "source_text.h"
#include "std_all.h"
#include <random>
#include <utility>
#include "color_dcc.h"
#include "flat_map.h"
#include "compat/longshot_env.h"   // (env_on, env_value_off: RX_VK_LOG_HITS, RX_VK_EXACT_STALE)

enum class ViewUse { Sample, Attachment, Storage };
struct Texture {
    uint32_t id = 0;
    VkImage image = VK_NULL_HANDLE;
    VkImage dcc_shadow_image = VK_NULL_HANDLE;
    bool color_dcc = false;
    bool dcc_shadow_live = false;
};   // (its creation number, as vk_texture.h's)
struct nvn_tex {
    struct { int target, format; uint32_t width, height, depth, levels; } d;
    uint64_t gpu;
};
struct nvn_view { bool set_format, set_target; int format, target; uint32_t level; };

std::string trace;   // what the stubs were asked, in order
uint32_t versions[4096];
uint64_t destroy_gen = 1;
uint64_t shadow_gen = 1;
bool storage_reads_req = false;
bool shadow_direct_sample = true;
const Texture* active_rt_tex = nullptr;
uint32_t epoch = 1;
Texture textures[4096];
void note(const char* what, uint64_t a, uint64_t b = 0) {
    char line[96];
    snprintf(line, sizeof line, "%s %llx %llx;", what, (unsigned long long)a, (unsigned long long)b);
    trace += line;
}
uint32_t texture_slot_version(int id) { return versions[id & 4095]; }
uint64_t texture_destroy_generation() { return destroy_gen; }
uint64_t texture_pack_generation() { return 1; }   // (no texture pack: vk_texture.cpp's, which never moves then)
uint64_t texture_dcc_shadow_gen_fast() { return shadow_gen; }
bool texture_dcc_any_shadow_live() { return true; }
bool texture_color_dcc_on_fast() { return true; }
bool texture_dcc_storage_reads() { return storage_reads_req; }
bool texture_dcc_view_uses_shadow(const Texture* tex, ViewUse use) {
    if (!tex || !tex->color_dcc || !tex->dcc_shadow_image) return false;
    if (use == ViewUse::Storage) return true;
    return use == ViewUse::Sample && tex->dcc_shadow_live && shadow_direct_sample && tex != active_rt_tex;
}
bool texture_dcc_handle_hit_valid(const Texture* tex, ViewUse use, bool req_storage_reads, bool cached_color_dcc,
                                  bool cached_dcc_shadow, bool cached_storage_reads, uint64_t cached_shadow_gen,
                                  uint64_t cur_shadow_gen, VkImage cached_backing) {
    const lsvk::color_dcc::HandleHitCheck hc{
        tex != nullptr,
        tex && tex->color_dcc,
        tex && tex->dcc_shadow_image != VK_NULL_HANDLE,
        tex && tex->dcc_shadow_live,
        shadow_direct_sample,
        tex && tex == active_rt_tex,
        use == ViewUse::Sample,
        use == ViewUse::Storage,
        req_storage_reads,
        cached_color_dcc,
        cached_dcc_shadow,
        cached_storage_reads,
        cached_shadow_gen,
        cur_shadow_gen,
        cached_backing,
        tex ? tex->image : VK_NULL_HANDLE,
        tex ? tex->dcc_shadow_image : VK_NULL_HANDLE,
    };
    return lsvk::color_dcc::handle_hit_valid(hc);
}
uint32_t texture_epoch() { return epoch; }
// (RX_VK_EXACT_STALE: whether the texture a handle resolved to is still there since that generation; either answer, in
// the trace, so both maps must ask it alike)
bool texture_still_resolved(uint32_t id, uint64_t since, uint64_t now) {
    note("still_resolved", id, since << 32 | now);
    return (id + since + now) % 3 != 0;
}
void logf(const char*, ...) {}
bool texture_touch_quick(Texture* t, bool sampling) {
    note("touch_quick", (uint64_t)t->id, sampling);
    return (t->id + epoch) % 3 != 0;
}
void texture_touch(Texture* t, bool sampling) { note("touch", (uint64_t)t->id, sampling); }
bool texture_of(int id, nvn_tex* t, nvn_view* v, bool* has_view) {
    note("texture_of", (uint64_t)id, versions[id & 4095]);
    if (id % 17 == 0) return false;
    *t = {};
    t->d.width = 64, t->gpu = (uint64_t)id << 12;
    *v = {};
    v->level = id % 4;
    *has_view = id % 2;
    return true;
}
Texture* texture_get(const nvn_tex* t, bool for_sampling) {
    note("texture_get", t->gpu, for_sampling);
    const uint64_t id = t->gpu >> 12;
    if (id % 13 == 0) return nullptr;
    textures[id & 4095].id = (uint32_t)id;
    if (!textures[id & 4095].image) textures[id & 4095].image = (VkImage)(uintptr_t)(0x100000 + id);
    return &textures[id & 4095];
}
VkImageView texture_view(Texture* tex, const nvn_tex*, const nvn_view* v, VkImageViewType want, ViewUse use, VkFormat* last,
                         VkFormat storage_as) {
    const bool use_shadow = texture_dcc_view_uses_shadow(tex, use);
    note("texture_view", (uint64_t)tex->id, (uint64_t)want << 8 | (uint64_t)use << 4 | (v != nullptr));
    *last = storage_as;
    if ((tex->id + (int)want) % 11 == 0) return VK_NULL_HANDLE;
    return (VkImageView)(uintptr_t)(((uint64_t)tex->id << 16 | (uint64_t)want << 8 | (uint64_t)use << 4) + destroy_gen * 0x1000000 +
                                    (uint64_t)storage_as * 0x100000000ull + versions[tex->id & 4095] * 0x10000000000ull +
                                    (use_shadow ? 0x800000000000ull + shadow_gen * 0x1000000000000ull : 0ull) +
                                    (use == ViewUse::Storage && storage_reads_req ? 0x400000000000ull : 0ull));
}
uint32_t view_level(const nvn_view* v) { return v->level; }
uint32_t image_level(Texture*, uint32_t level) { return level + 1; }
namespace old_impl {
template <class K, class V> using FlatMap = std::unordered_map<K, V>;
VkFormat last_view_format = VK_FORMAT_UNDEFINED;
#include "cut/flat_texture_view_of.inc"
}
namespace new_impl {
VkFormat last_view_format = VK_FORMAT_UNDEFINED;
#include "cut/flat_texture_view_of.inc"
}

template <class A, class B>
void same_maps(A& a, B& b, uint64_t key, int line) {
    auto x = a.find(key);
    auto y = b.find(key);
    if ((x == a.end()) != (y == b.end()) || a.size() != b.size()) {
        FAIL("maps differ at key ", key, " (line ", line, ")");
    }
    if (x != a.end() && !(x->second == y->second)) {
        FAIL("values differ at key ", key, " (line ", line, ")");
    }
}

struct Pick {
    const void* p = nullptr;
    std::vector<uint32_t> handles;
    bool operator==(const Pick& o) const { return p == o.p && handles == o.handles; }
};

template <class V, class Make>
void map_against_std(std::mt19937_64& r, uint64_t (*key)(std::mt19937_64&), Make make, size_t cap, int ops) {
    std::unordered_map<uint64_t, V> a;
    FlatMap<uint64_t, V> b;
    for (int i = 0; i < ops; i++) {
        const uint64_t k = key(r);
        switch (r() % 8) {
        case 0: case 1: case 2:
            same_maps(a, b, k, __LINE__);
            break;
        case 3: {   // (texture_view_of: a search, then the entry written whether it was there or not)
            const V v = make(r);
            a[k] = v, b[k] = v;
            break;
        }
        case 4: {   // (program_for: the entry made empty on a miss, then filled in through the reference)
            V& x = a[k];
            V& y = b[k];
            REQUIRE_MESSAGE(x == y, "operator[] differs");
            const V v = make(r);
            x = v, y = v;
            break;
        }
        default: {
            auto x = a.find(k);
            auto y = b.find(k);
            if (x != a.end() && y != b.end()) {
                const V v = make(r);
                x->second = v, y->second = v;
            }
            break;
        }
        }
        if (a.size() > cap) a.clear();
        if (b.size() > cap) (i & 1 ? b.clear() : b.reset());   // (either empties it: reset keeps the array)
        same_maps(a, b, k, __LINE__);
    }
    REQUIRE_MESSAGE(a.size() == b.size(), "sizes differ");
    for (const auto& [k, v] : a) same_maps(a, b, k, __LINE__);
}

uint64_t texture_key(std::mt19937_64& r) {
    return (r() % 3000) | (r() % 8) << 20 | (r() % 3) << 28 | (uint64_t)(r() % 4 ? 0 : 37 + r() % 70) << 32;
}
uint64_t hash_key(std::mt19937_64& r) { return r() % 4 ? (r() % 900) * 0x9E3779B97F4A7C15ull ^ 0x5EED : r(); }
uint64_t slot_key(std::mt19937_64& r) { return r() % 4096; }
uint64_t dense_key(std::mt19937_64& r) { return r() % 2 ? r() % 64 : (r() % 64) << 40; }   // (the same low bits)

TEST_CASE("FlatMap answers as std::unordered_map, and texture_view_of the same over either") {
    std::mt19937_64 r(2107);
    {   // (clear gives a big array back; reset, as c1_at's at every recording's start, keeps it and empties it)
        FlatMap<uintptr_t, int> m;
        for (uintptr_t i = 1; i <= 10000; i++) m[i << 8] = (int)i;
        const size_t big = m.capacity();
        m.reset();
        CHECK_MESSAGE(!(m.size() || m.capacity() != big || m.find(5 << 8)), "reset did not empty and keep");
        for (uintptr_t i = 1; i <= 10000; i++) m[i << 8] = (int)i + 1;
        CHECK_MESSAGE(!(m.capacity() != big || m.find(77 << 8)->second != 78), "refilled after reset: wrong");
        m.clear();
        CHECK_MESSAGE(!(m.size() || m.capacity() || m.find(5 << 8)), "clear kept a big array");
        m[3] = 4;
        m.clear();
        CHECK_MESSAGE(m.capacity() == 16, "clear gave a small array back");
    }
    map_against_std<uint64_t>(r, texture_key, [](std::mt19937_64& g) { return g(); }, 2048, 400000);
    map_against_std<uint64_t>(r, hash_key, [](std::mt19937_64& g) { return g(); }, 1 << 30, 200000);
    map_against_std<std::pair<uint32_t, uint8_t>>(r, slot_key, [](std::mt19937_64& g) {
        return std::pair<uint32_t, uint8_t>((uint32_t)g(), (uint8_t)g());
    }, 1 << 30, 200000);
    map_against_std<uint64_t>(r, dense_key, [](std::mt19937_64& g) { return g(); }, 1 << 30, 100000);
    map_against_std<Pick>(r, hash_key, [](std::mt19937_64& g) {
        Pick p;
        p.p = (const void*)(uintptr_t)(g() % 50 * 16);
        for (int i = (int)(g() % 6); i > 0; i--) p.handles.push_back((uint32_t)g());
        return p;
    }, 600, 200000);

    // the replay's own code, over each map
    for (int step = 0; step < 300000; step++) {
        const uint64_t what = r() % 1000;
        if (what < 6) {
            versions[r() % 4096]++;
        } else if (what < 8) {
            destroy_gen++;
        } else if (what < 12) {
            epoch++;
            if (old_impl::handle_hits().size() > 1024) old_impl::handle_hits().clear();
            if (new_impl::handle_hits().size() > 1024) new_impl::handle_hits().clear();
        } else {
            const uint32_t handle = (uint32_t)(r() % 3000 + 1) | (uint32_t)(r() % 8) << 20;
            const VkImageViewType want = (VkImageViewType)(r() % 4);
            const ViewUse use = (ViewUse)(r() % 3);
            const VkFormat as = r() % 4 ? VK_FORMAT_UNDEFINED : VK_FORMAT_R32_UINT;
            Texture* ta = nullptr;
            Texture* tb = nullptr;
            uint32_t la = 7, lb = 7;
            trace.clear();
            const VkImageView va = old_impl::texture_view_of(handle, want, use, as, &ta, &la);
            const std::string sa = trace;
            trace.clear();
            const VkImageView vb = new_impl::texture_view_of(handle, want, use, as, &tb, &lb);
            if (va != vb || ta != tb || la != lb || sa != trace) {
                FAIL("texture_view_of(", handle, ") differs at step ", step, ": [", sa, "] against [", trace, "]");
            }
        }
    }
    CHECK(old_impl::handle_hits().size() == new_impl::handle_hits().size());
}

TEST_CASE("texture_view_of handle_hits invalidates cached views across DCC shadow, active-RT, and storage-read changes") {
    new_impl::handle_hits().clear();
    const uint32_t id = 42;
    Texture& t = textures[id];
    t = {};
    t.id = id;
    t.image = (VkImage)(uintptr_t)0xA000;
    t.dcc_shadow_image = (VkImage)(uintptr_t)0xB000;
    t.color_dcc = true;
    t.dcc_shadow_live = false;
    shadow_gen = 10;
    storage_reads_req = false;
    shadow_direct_sample = true;
    active_rt_tex = nullptr;

    // 1) Initial sampled lookup returns main-image view and caches it.
    Texture* out = nullptr;
    trace.clear();
    const VkImageView v_main = new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Sample, VK_FORMAT_UNDEFINED, &out);
    REQUIRE(v_main != VK_NULL_HANDLE);
    CHECK(out == &t);
    CHECK(trace.find("texture_view") != std::string::npos);

    // Repeating with unchanged state hits the cache (no texture_view call).
    trace.clear();
    const VkImageView v_main_hit = new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Sample, VK_FORMAT_UNDEFINED, &out);
    CHECK(v_main_hit == v_main);
    CHECK(trace.find("texture_view") == std::string::npos);

    // 2) Shadow becomes live + shadow_gen bumps: sampled lookup MUST miss and return the shadow view (not stale main view).
    t.dcc_shadow_live = true;
    shadow_gen++;
    trace.clear();
    const VkImageView v_shadow = new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Sample, VK_FORMAT_UNDEFINED, &out);
    CHECK(v_shadow != v_main);
    CHECK(trace.find("texture_view") != std::string::npos);

    // 3) Binding the texture as an active render target excludes direct shadow sampling -> MUST miss and return main view.
    active_rt_tex = &t;
    trace.clear();
    const VkImageView v_rt = new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Sample, VK_FORMAT_UNDEFINED, &out);
    CHECK(v_rt == v_main);
    CHECK(trace.find("texture_view") != std::string::npos);
    active_rt_tex = nullptr;

    // 4) Storage write-only vs storage read access use distinct cache keys and miss when read requires dropping DCC (!live).
    t.dcc_shadow_live = false;
    shadow_gen++;
    storage_reads_req = false;
    trace.clear();
    const VkImageView v_sto_wo = new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Storage, VK_FORMAT_UNDEFINED, &out);
    CHECK(trace.find("texture_view") != std::string::npos);
    storage_reads_req = true;
    trace.clear();
    const VkImageView v_sto_rw = new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Storage, VK_FORMAT_UNDEFINED, &out);
    CHECK(v_sto_rw != v_sto_wo);
    CHECK(trace.find("texture_view") != std::string::npos);
    // Subsequent storage-read lookup while !live MUST STILL miss (never serve cached shadow view without giving drop_color_dcc a chance).
    trace.clear();
    (void)new_impl::texture_view_of(id, VK_IMAGE_VIEW_TYPE_2D, ViewUse::Storage, VK_FORMAT_UNDEFINED, &out);
    CHECK(trace.find("texture_view") != std::string::npos);

    storage_reads_req = false;
    t.color_dcc = false;
    t.dcc_shadow_image = VK_NULL_HANDLE;
}
