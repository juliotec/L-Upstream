// The texel route's encoder workgroup rows (vk_texture.cpp bc3t_rows, cut): 8 rows (64 lanes) where the GPU's subgroup is 64 wide
// or on NVIDIA (2 warps/CTA), else 4 (32 lanes); RX_VK_ASTC_BC_ROWS=4|8 overrides it.
#include "self_run.h"

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

static struct {
    uint32_t subgroup_size = 32;
    struct { uint32_t vendorID = 0; } props;
} dev;

#include "cut/tex_bc3t_rows.inc"

static int run_case(const char* name) {
    if (!std::strcmp(name, "nv32")) {
        dev.props.vendorID = 0x10DE, dev.subgroup_size = 32;
    } else if (!std::strcmp(name, "amd32")) {
        dev.props.vendorID = 0x1002, dev.subgroup_size = 32;
    } else if (!std::strcmp(name, "amd64")) {
        dev.props.vendorID = 0x1002, dev.subgroup_size = 64;
    } else if (!std::strcmp(name, "intel32")) {
        dev.props.vendorID = 0x8086, dev.subgroup_size = 32;
    } else {
        return 2;
    }
    std::printf("%u\n", bc3t_rows());
    return 0;
}
LS_SELF_MAIN(run_case)

TEST_CASE("bc3t_rows picks 8 on 64-wide subgroups and NVIDIA, else 4, with env override") {
    const struct {
        const char* gpu;
        const char* env;
        const char* want;
    } cases[] = {
        {"nv32", nullptr, "8"},
        {"nv32", "4", "4"},
        {"nv32", "8", "8"},
        {"nv32", "6", "8"},
        {"amd32", nullptr, "4"},
        {"amd32", "8", "8"},
        {"amd64", nullptr, "8"},
        {"intel32", nullptr, "4"},
    };
    for (const auto& c : cases) {
        ScopedEnv e("RX_VK_ASTC_BC_ROWS", c.env);
        const SelfRun r = run_self(c.gpu);
        CAPTURE(c.gpu);
        CAPTURE(c.env ? c.env : "(unset)");
        REQUIRE(r.status == 0);
        CHECK(r.out.substr(0, r.out.find('\n')) == c.want);
    }
}
