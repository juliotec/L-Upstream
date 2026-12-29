// DLSS 5's two back ends (vk_dlss.cpp nr_create_feature, nr_evaluate_feature, nr_release_feature, cut). With NVIDIA's
// file, NGX's own calls (a capability block, unsigned integers); with the FP16 file, the model's exports through the real
// forwarder (a block NGX allocates, signed integers, the model's own handle) and none of NGX's feature calls. Windows.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include "check.h"
#include "std_all.h"
namespace lsvk {
namespace dlss_nr { enum class Model { none, nvidia, fp16 }; enum class Issue { none }; }
namespace rec { enum { B_DIRECT }; inline void boundary(int) {} }
using VkCommandBuffer = void*;
struct LsNgxParams { int id; };
struct LsNgxFeature { int id; };
enum LsNgxResult : unsigned { LS_NGX_OK = 0x1, LS_NGX_FAIL = 0xBAD00000 };
std::string ngx;   // (what of NGX's was called, in order)
LsNgxParams block_ngx{1}, block_alloc{2};
LsNgxFeature handle_ngx{3};
LsNgxResult ngx_capabilities(LsNgxParams** p) { ngx += "caps "; *p = &block_ngx; return LS_NGX_OK; }
LsNgxResult ngx_new_params(LsNgxParams** p) { ngx += "alloc "; *p = &block_alloc; return LS_NGX_OK; }
void ngx_set_uint(LsNgxParams*, const char* k, unsigned v) { ngx += "UI:" + std::string(k) + "=" + std::to_string(v) + " "; }
void ngx_set_int(LsNgxParams*, const char* k, int v) { ngx += "I:" + std::string(k) + "=" + std::to_string(v) + " "; }
LsNgxResult ngx_create(VkCommandBuffer, unsigned f, LsNgxParams*, LsNgxFeature** h) {
    ngx += "create" + std::to_string(f) + " "; *h = &handle_ngx; return LS_NGX_OK;
}
LsNgxResult ngx_evaluate(VkCommandBuffer, const LsNgxFeature*, const LsNgxParams*) {
    ngx += "evaluate "; return LS_NGX_OK;
}
LsNgxResult ngx_release(LsNgxFeature*) { ngx += "release "; return LS_NGX_OK; }
struct State { dlss_nr::Model nr_model = dlss_nr::Model::none; };
State& st() { static State s; return s; }
// (the model's exports: what reached them, and from where)
std::string model;
int model_handle = 0;
extern "C" {
__attribute__((noinline)) int __cdecl fake_create(void* cmd, int f, void* p, void** h) {
    model += "create" + std::to_string(f) + (p == &block_alloc ? ":alloc" : ":?") + (cmd == (void*)0x9 ? "" : ":cmd?") + " ";
    *h = &model_handle; return 1;
}
__attribute__((noinline)) int __cdecl fake_evaluate(void*, void* h, void* p, void* cb) {
    model += std::string("evaluate") + (h == &model_handle && p == &block_alloc && !cb ? "" : ":?") + " "; return 1;
}
__attribute__((noinline)) int __cdecl fake_release(void* h) { model += std::string("release") + (h == &model_handle ? "" : ":?") + " "; return 1; }
}
#include "cut/nr_direct.inc"
#include "cut/nr_back_ends.inc"
} // namespace lsvk
using namespace lsvk;
TEST_CASE("DLSS 5's back ends: NGX's calls for NVIDIA's file, the model's through the forwarder for the FP16 one") {
    const char* argv[] = {nullptr, NR_FORWARDER};
    // NVIDIA's file: NGX's own calls, as before
    st().nr_model = dlss_nr::Model::nvidia;
    CHECK((!nr_direct()));
    LsNgxParams* p = nullptr;
    LsNgxFeature* h = nullptr;
    CHECK((nr_new_params(&p) == LS_NGX_OK && p == &block_ngx));
    nr_set_int(p, "DLSSNR.Width", 1712);
    CHECK((nr_create_feature((void*)0x9, p, &h) == LS_NGX_OK && h == &handle_ngx));
    CHECK((nr_evaluate_feature((void*)0x9, h, p) == LS_NGX_OK));
    nr_release_feature(h);
    CHECK((ngx == "caps UI:DLSSNR.Width=1712 create18 evaluate release " && model.empty()));
    // the FP16 file: the model's exports through the forwarder, and nothing of NGX's feature calls
    ngx.clear();
    st().nr_model = dlss_nr::Model::fp16;
    CHECK((nr_direct()));
    NrDirect& d = nrd();
    d.forwarder = LoadLibraryA(argv[1]);
    REQUIRE((d.forwarder));
    d.create = reinterpret_cast<NrDirect::Create>(reinterpret_cast<void*>(GetProcAddress(d.forwarder, "longshot_nr_create")));
    d.evaluate = reinterpret_cast<NrDirect::Evaluate>(reinterpret_cast<void*>(GetProcAddress(d.forwarder, "longshot_nr_evaluate")));
    d.release = reinterpret_cast<NrDirect::Release>(reinterpret_cast<void*>(GetProcAddress(d.forwarder, "longshot_nr_release")));
    REQUIRE((d.create && d.evaluate && d.release));
    d.model_create = (void*)fake_create, d.model_evaluate = (void*)fake_evaluate, d.model_release = (void*)fake_release;
    CHECK((nr_new_params(&p) == LS_NGX_OK && p == &block_alloc));
    nr_set_int(p, "DLSSNR.Width", 1712);
    CHECK((nr_create_feature((void*)0x9, p, &h) == LS_NGX_OK && (void*)h == &model_handle));
    CHECK((nr_evaluate_feature((void*)0x9, h, p) == LS_NGX_OK));
    nr_release_feature(h);
    CHECK((ngx == "alloc I:DLSSNR.Width=1712 "));
    CHECK((model == "create18:alloc evaluate release "));
    // (a model that says it made the feature but gives no handle: a failure, not a null feature)
    model_handle = 0;
    d.model_create = (void*)+[](void*, int, void*, void** out) -> int { *out = nullptr; return 1; };
    h = &handle_ngx;
    CHECK((nr_create_feature((void*)0x9, p, &h) == LS_NGX_FAIL && h == nullptr));
}
