// #1606: upscalers check saved scene depth/color textures by per-ID destruction (texture_still_resolved) rather than
// the global texture_destroy_generation counter, so destroying unrelated textures (or deferring ASTC uploads) does not
// invalidate live scene inputs. Cuts the real gone_note and texture_still_resolved from gpu/vk/vk_texture.cpp and the
// real camera save + depth guard from gpu/vk/vk_fsr3_inputs.cpp.
#include "check.h"
#include "source_text.h"
#include <atomic>
#include <cstdint>
#include <cstring>
#include <string>

namespace {
uint64_t destroy_gen = 1;
#include "cut/tomb_gone_note.inc"
#include "cut/tomb_still_resolved.inc"

uint64_t texture_destroy_generation() { return destroy_gen; }
uint64_t fake_frame = 10;
uint64_t texture_frame_no() { return fake_frame; }
const char* last_fail = nullptr;
bool fail(const char* why) {
    last_fail = why;
    return false;
}

struct Texture {
    uint32_t id = 0;
    uint32_t width = 1280;
    uint32_t height = 720;
};
struct Camera {
    uint32_t width = 0, height = 0;
    Texture* depth = nullptr;
    uint32_t depth_id = 0;
    uint64_t depth_gen = 0;
    uint64_t frame = 0;
    bool valid = false;
};

void reset_tracker() {
    destroy_gen = 1;
    fake_frame = 10;
    last_fail = nullptr;
    gone_all_gen.store(0, std::memory_order_relaxed);
    for (auto& slot : gone_id_gen) slot.store(0, std::memory_order_relaxed);
}

Camera save_camera(Texture* depth) {
    Camera k{};
    const uint32_t width = 1280, height = 720;
    const uint64_t now = fake_frame;
#include "cut/tomb_fsr3_save.inc"
    return k;
}

bool check_camera(const Camera& cam) {
    last_fail = nullptr;
#include "cut/tomb_fsr3_guard.inc"
    return true;
}
}  // namespace

TEST_CASE("texture_still_resolved tracks destruction per texture id") {
    reset_tracker();
    const uint64_t saved = destroy_gen;

    // 1. Alive id at the same generation stays valid.
    CHECK(texture_still_resolved(42, saved, destroy_gen));

    // 2. Unrelated texture destroyed -> alive id stays valid.
    gone_note(7);
    CHECK(texture_still_resolved(42, saved, destroy_gen));
    CHECK(!texture_still_resolved(7, saved, destroy_gen));

    // 3. ASTC deferral placeholder bump (id == 0) -> alive id stays valid, id 0 is always invalid.
    gone_note(0);
    CHECK(texture_still_resolved(42, saved, destroy_gen));
    CHECK(!texture_still_resolved(0, saved, destroy_gen));
    CHECK(!texture_still_resolved(0, destroy_gen, destroy_gen));

    // 4. Target id destroyed -> invalid.
    gone_note(42);
    CHECK(!texture_still_resolved(42, saved, destroy_gen));

    // 5. since > now -> invalid.
    CHECK(!texture_still_resolved(99, destroy_gen + 1, destroy_gen));

    // 6. kGoneAll invalidates everything saved before it.
    reset_tracker();
    const uint64_t before_all = destroy_gen;
    gone_note(kGoneAll);
    CHECK(!texture_still_resolved(42, before_all, destroy_gen));
    CHECK(texture_still_resolved(42, destroy_gen, destroy_gen));

    // 7. Ring overflow (now - since >= 32768) conservatively returns invalid.
    reset_tracker();
    const uint64_t old = destroy_gen;
    for (int i = 0; i < 32768; i++) gone_note(1000000u + (uint32_t)i);
    CHECK(!texture_still_resolved(42, old, destroy_gen));
}

TEST_CASE("vk_fsr3_inputs camera save and guard survive unrelated texture destructions") {
    reset_tracker();
    Texture depth{42};
    const Camera cam = save_camera(&depth);
    CHECK(check_camera(cam));

    // Unrelated texture destroyed -> saved depth remains usable.
    gone_note(7);
    CHECK(check_camera(cam));

    // ASTC deferral placeholder bump (id == 0) -> saved depth remains usable.
    gone_note(0);
    CHECK(check_camera(cam));

    // Saved depth itself destroyed -> rejected with the expected reason.
    gone_note(42);
    CHECK(!check_camera(cam));
    REQUIRE(last_fail != nullptr);
    CHECK(std::strcmp(last_fail, "the scene depth may be gone") == 0);

    // Zero id is conservatively rejected.
    Texture no_id{0};
    const Camera zero_cam = save_camera(&no_id);
    CHECK(!check_camera(zero_cam));
}

TEST_CASE("all upscaler saved-texture guards use texture_still_resolved") {
    const std::string fsr3 = read_repo_file("gpu/vk/vk_fsr3_inputs.cpp");
    const std::string prepare = src_block(fsr3, "bool prepare(");
    CHECK(src_has(prepare, "!texture_still_resolved(cam.depth_id, cam.depth_gen, texture_destroy_generation())"));
    CHECK(!src_has(prepare, "cam.depth_gen != texture_destroy_generation()"));

    const std::string reactive = read_repo_file("gpu/vk/vk_reactive.cpp");
    const std::string mask = src_block(reactive, "bool mask(");
    CHECK(src_has(mask, "!texture_still_resolved(s.scene_id, s.scene_gen, texture_destroy_generation())"));
    CHECK(!src_has(mask, "s.scene_gen != texture_destroy_generation()"));

    const std::string temporal = read_repo_file("gpu/vk/vk_temporal.cpp");
    for (const char* fn : {"void fg_inputs(", "bool draw_engine("}) {
        CAPTURE(fn);
        const std::string body = src_block(temporal, fn);
        CHECK(src_has(body, "!texture_still_resolved(cam.depth_id, cam.depth_gen, texture_destroy_generation())"));
        CHECK(!src_has(body, "cam.depth_gen != texture_destroy_generation()"));
    }
    for (const char* fn : {"void temporal_world_depth(", "bool temporal_world_scene(", "bool temporal_scene_depth("}) {
        CAPTURE(fn);
        const std::string body = src_block(temporal, fn);
        CHECK(src_has(body, "!texture_still_resolved(c.depth_id, c.depth_gen, texture_destroy_generation())"));
        CHECK(!src_has(body, "c.depth_gen != texture_destroy_generation()"));
    }
}
