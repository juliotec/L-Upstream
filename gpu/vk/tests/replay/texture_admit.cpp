// The textures an operation has are admitted to the graphics card's memory before it is recorded (vk_replay.cpp texture_admit, cut):
// all of them, five for a game's own DLSS, not only as many as a copy has.
#include "doctest.h"
#include "std_all.h"

using VkCommandBuffer = int;
struct nvn_tex { uint64_t gpu; bool uploads; };
enum class DemandClass { Gather, Storage };
struct BufferDemand { uint64_t gpu = 0, size = 0; DemandClass cls = DemandClass::Gather; };
static bool on = true;
static std::vector<uint64_t> admitted;
static bool memory_admission_on() { return on; }
static bool texture_unswizzle_source(const nvn_tex* t, uint64_t* gpu, uint64_t* size) {
    if (!t || !t->uploads) return false;
    return *gpu = t->gpu, *size = 64, true;
}
static void op_admit(VkCommandBuffer& cmd, const BufferDemand* d, size_t n) {
    cmd++;
    for (size_t i = 0; i < n; i++) {
        CHECK(d[i].cls == DemandClass::Storage);
        admitted.push_back(d[i].gpu);
    }
}
#include "cut/texture_admit_fn.inc"

TEST_CASE("every texture of an operation is admitted") {
    const nvn_tex a{1, true}, b{2, true}, c{3, true}, d{4, true}, e{5, true}, kept{6, false};
    VkCommandBuffer cmd = 0;
    texture_admit(cmd, {&a, &b, &c, &d, &e});
    CHECK(admitted == std::vector<uint64_t>{1, 2, 3, 4, 5}); CHECK(cmd == 1);   // (at once)
    admitted.clear();
    texture_admit(cmd, {&a, nullptr, &kept, &d, nullptr});
    CHECK(admitted == std::vector<uint64_t>{1, 4});
    admitted.clear(), cmd = 0;
    texture_admit(cmd, {&kept, nullptr});
    on = false;
    texture_admit(cmd, {&a, &b});
    CHECK(admitted.empty()); CHECK(cmd == 0);
}
