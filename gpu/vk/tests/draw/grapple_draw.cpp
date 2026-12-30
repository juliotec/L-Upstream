// (longshot) The renderer's actual repeat path with an in-memory stream and
// descriptor recorder. No Vulkan device, game or external files needed.
#include "check.h"
#include "gpu/vk/grapple_chain.h"
#include "gpu/vk/launcher_fit.h"
#include "gpu/vk/launcher_parts.h"
#include <cstdint>
#include <cstring>
#include <vector>

namespace {
using grapple_chain::Pose;
using VkCommandBuffer = int;
using VkPrimitiveTopology = int;
enum { VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST = 2, VK_PIPELINE_BIND_POINT_GRAPHICS,
       VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER,
       NVN_FORMAT_RGBA16F, NVN_FORMAT_RGBA8UI, NVN_FORMAT_RGBA8, NVN_FORMAT_R8UI };
constexpr auto VK_NULL_HANDLE = 0;
struct VkDescriptorBufferInfo {
    int buffer;
    uint64_t offset, range;
};
struct VkWriteDescriptorSet {
    uint32_t dstBinding = 0;
    int descriptorType = 0, descriptorCount = 0;
    const VkDescriptorBufferInfo* pBufferInfo = nullptr;
};
namespace drawid_direct {
struct Record { uint32_t w[5] = {63,1,7,5,0}; };
}
struct Program {
    bool push = false, writes = false;
    int layout = 1;
    struct Decl { unsigned index, count; };
    struct Stage {
        int nvn_stage = 0;
        struct Info { std::vector<Decl> constant_buffer_descriptors{{0,1},{5,1},{6,1},{7,1}}; } info;
    };
    std::vector<Stage> stages{Stage{}};
};
struct nvn_va_st { int fmt = 0, stream = 0; unsigned offset = 0; };
struct NvnState {
    struct { unsigned stride = 0; } vstream[1]{};
    struct { uint64_t address = 0, size = 0; } vbuf[1]{};
    int nvattr = 7;
    nvn_va_st vattr[7]{{NVN_FORMAT_RGBA16F},{},{},{},{NVN_FORMAT_RGBA8},{},{NVN_FORMAT_RGBA8UI}};
    struct Slot { uint64_t addr = 0, size = 0; } ubo[1][5]{};
};
struct DrawArgs {
    int instances = 1;
    bool mesh = false, indexed = true, indirect = false;
    int count = 0, itype = 0, base_vertex = 0;
    uint64_t ibuf = 0;
};
struct Writer { const Program* prog = nullptr; std::array<VkWriteDescriptorSet,4> writes{}; } writer;
struct State { struct { bool valid = true; } desc; } current;
struct Push { int cmd = 0; } ps[1];
struct { struct { struct { uint64_t minUniformBufferOffsetAlignment = 256; } limits; } props; } dev;
struct Recording { int stream = 9; uint8_t mapped[32768]{}; } recording;
Recording* cur = &recording;
Pose input;
std::vector<uint64_t> offsets;
int reads, calls, refuses, pushes, pools;
bool refuse, rollover;
Recording next;
unsigned slot;
auto& dw() { return writer; }
auto& bound() { return current; }
auto* pushed() { return ps; }
bool writes_memory(const Program& p) { return p.writes; }

// Three synthetic vertices per indexed mesh. Only the six position bytes
// contribute to the catalogue key. Skin is checked separately by the fit.
struct Mesh {
    using Vertices = std::array<std::array<uint8_t,16>,3>;
    std::array<uint8_t,12> indices{0,1,2,2,1,0,1,0,2,2,0,1};
    Vertices vertices{};
    std::array<float,19> origin{};
    grapple_chain::Matrix body{1,0,0,0,0,1,0,0,0,0,1,-23.75f};
    static constexpr uint64_t ib = 3, vb = 4, ob = 5, bones = 6;
    void select(unsigned part) {
        vertices = {};
        for (auto& v : vertices) {
            v[1] = uint8_t(48 + part);   // distinct half-precision X per mesh
            if (part == 4) {
                v[4] = 192; v[5] = 205; // half-precision -23
                v[8] = 1;
                v[12] = 255;
            }
        }
        vertices[1][3] = 48;
        vertices[2][1] += 1;
    }
    template<class T> static bool copy(const T& value, void* dst, uint64_t n) {
        if (n != sizeof(value)) return false;
        std::memcpy(dst, &value, sizeof(value));
        return true;
    }
    bool read(uint64_t a, void* dst, uint64_t n) const {
        switch (a) {
            case ib: return copy(indices, dst, n);
            case vb: return copy(vertices, dst, n);
            case ob: return copy(origin, dst, n);
            case bones: return copy(body, dst, n);
            default: return false;
        }
    }
} mesh;
thread_local const uint64_t* grapple_parts = nullptr;
thread_local uint64_t launcher_recording = 0;
uint64_t scene = 0;
uint64_t texture_frame_no() { return scene; }
struct Texture {};
struct Targets {
    int n = 0;
    const Texture* depth = nullptr;
    const Texture* color[1]{};
    bool private_depth = false;
    unsigned depth_level = 0, depth_layer = 0, color_level[1]{}, color_layer[1]{};
    uint64_t rt_serial = 0;
};
bool ub_read(uint64_t a, void* dst, uint64_t n) {
    ++reads;
    if (a != 2) return mesh.read(a,dst,n);
    if (n != sizeof(input)) return false;
    std::memcpy(dst, &input, n);
    return true;
}
uint64_t stream_alloc(uint64_t size, uint64_t align) {
    CHECK(align == 256);
    return !refuse && size <= sizeof(cur->mapped)-256 ? 256 : UINT64_MAX;
}
void note(const VkWriteDescriptorSet& w) {
    REQUIRE(w.dstBinding == slot - 1);
    REQUIRE(w.descriptorType == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER);
    REQUIRE(w.descriptorCount == 1);
    REQUIRE(w.pBufferInfo != nullptr);
    const auto& buf = *w.pBufferInfo;
    REQUIRE(buf.buffer == recording.stream);
    REQUIRE(buf.range == sizeof(Pose));
    CHECK(buf.offset % 256 == 0);
    if (!offsets.empty()) CHECK(buf.offset >= offsets.back() + sizeof(Pose));
    offsets.push_back(buf.offset);
}
bool bind_descriptors(int, int, const Program& p) {
    REQUIRE(ps[0].cmd == 0);
    if (calls == refuses) return false;
    note(dw().writes[slot-1]);
    ++(p.push ? pushes : pools);
    if (p.push) ps[0].cmd = 1;
    return true;
}
bool drawid_indirect(int, const Program&, int, const drawid_direct::Record&) {
    if (rollover) cur = &next;
    return false;
}
void vkCmdDrawIndexed(int, unsigned count, unsigned n, unsigned start, int v, unsigned first) {
    CHECK(count == 63);
    CHECK(n == 1);
    CHECK(start == 7);
    CHECK(v == 5);
    CHECK(first == 0);
    ++calls;
}

#include "cut/grapple_skin.inc"

void reset(Program& p, NvnState& s, unsigned index) {
    cur = &recording;
    next.stream = 11;
    calls = reads = pushes = pools = 0;
    refuses = -1;
    refuse = rollover = false;
    offsets.clear();
    current.desc.valid = true;
    ps[0].cmd = 1;
    writer = {};
    writer.prog = &p;
    slot = index;
    s.ubo[0][index] = {2, sizeof(input)};
    auto& w = writer.writes[index-1];
    static VkDescriptorBufferInfo original{1, 0, sizeof(input)};
    w.pBufferInfo = &original;
    w.dstBinding = index-1;
    w.descriptorCount = 1;
    w.descriptorType = VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;
    input.fill({1,0,0,0,0,1,0,0,0,0,1,0});
    for (unsigned i = 1; i <= 30; ++i) input[i][11] -= 37;
}
bool draw(const Program& p, const NvnState& s) {
    GrappleDraw g;
    return grapple_draw(p, s, {}, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, g) &&
           grapple_sections(1, p, g, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, {});
}
} // namespace

TEST_CASE("The depth and colour programs get fresh chain matrices without changing the next draw") {
    for (bool push : {false,true}) {
        for (auto index : {3u,4u}) {
            Program p;
            NvnState s;
            p.push = push;
            reset(p,s,index);
            rollover = true;
            const auto pose = input;
            const auto* original = writer.writes[index-1].pBufferInfo;
            CHECK(draw(p,s));
            CHECK(reads == 1);
            CHECK(calls == 3);
            REQUIRE(offsets.size() == 3);
            CHECK(writer.writes[index-1].pBufferInfo == original);
            CHECK(input == pose);
            CHECK_FALSE(current.desc.valid);
            CHECK((push ? pushes : pools) == 3);
            // The first, second and third spans overlap two pairs of links.
            for (size_t i = 0; i < offsets.size(); ++i) {
                Pose piece;
                std::memcpy(piece.data(), recording.mapped + offsets[i], sizeof(piece));
                CHECK(std::abs(piece[60][11] + grapple_chain::kAdvance*float(i)) < .001f);
                CHECK(piece[60][10] == 1.f);
            }
        }
    }
}

TEST_CASE("Unrelated draws and unavailable resources keep the ordinary draw") {
    Program p;
    NvnState s;
    reset(p,s,3);
    p.writes = true;
    CHECK_FALSE(draw(p,s));
    p.writes = false;
    s.vattr[6].stream = 1;
    CHECK_FALSE(draw(p,s));
    s.vattr[6].stream = 0;
    p.stages[0].info.constant_buffer_descriptors[2].index = 8;
    CHECK_FALSE(draw(p,s));
    CHECK(reads == 0);
    reset(p,s,3);
    p.stages[0].info.constant_buffer_descriptors[2].index = 6;
    writer.prog = nullptr;
    CHECK_FALSE(draw(p,s));
    writer.prog = &p;
    refuse = true;
    CHECK_FALSE(draw(p,s));
    CHECK(calls == 0);
    CHECK(offsets.empty());
    CHECK(current.desc.valid);
    CHECK(ps[0].cmd == 1);
    reset(p,s,3);
    refuses = 0;
    CHECK_FALSE(draw(p,s));
    CHECK(calls == 0);
    CHECK(current.desc.valid);
    reset(p,s,3);
    const auto* original = writer.writes[2].pBufferInfo;
    refuses = 1;
    CHECK(draw(p,s));   // (do not draw the original over a span that already went out)
    CHECK(calls == 1);
    CHECK_FALSE(current.desc.valid);
    CHECK(writer.writes[2].pBufferInfo == original);
}

TEST_CASE("Only a direct skinned draw of the extended tool needs a private set") {
    Program p;
    NvnState s;
    reset(p,s,4);
    GrappleDraw g;
    DrawArgs d;
    auto match = [&] { return grapple_draw(p, s, d, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, g); };
    d.indirect = true;
    CHECK_FALSE(match());
    d.indirect = false;
    d.indexed = false;
    CHECK_FALSE(match());
    d.indexed = true;
    d.mesh = true;
    CHECK_FALSE(match());
    d.mesh = false;
    d.instances = 2;
    CHECK_FALSE(match());
    d.instances = 1;
    s.ubo[0][4].size -= 1;
    CHECK_FALSE(match());
    CHECK(reads == 0);
    s.ubo[0][4].size += 1;
    s.ubo[0][4].addr = 1;   // (unreadable)
    CHECK_FALSE(match());
    s.ubo[0][4].addr = 2;
    input.fill({1,0,0,0,0,1,0,0,0,0,1,0});
    CHECK_FALSE(match());
    CHECK(reads == 2);
    CHECK(offsets.empty());
    CHECK(current.desc.valid);
}

namespace {
struct LauncherTarget {
    int n = 0;
    bool depth = true, private_depth = false, color[1]{};
    unsigned depth_level = 0, depth_layer = 0, color_level[1]{}, color_layer[1]{};
};
}

TEST_CASE("A bare scene depth target is eligible for the same launcher fit as colour") {
    LauncherTarget at;
    CHECK(launcher_fit::accepts_pass(at));
    at.depth = false;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
    at.depth = true;
    at.private_depth = true;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
    at.private_depth = false;
    at.depth_layer = 1;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
    at.depth_layer = 0;
    at.depth_level = 1;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
    at.depth_level = 0;
    at.n = 1;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
    at.color[0] = true;
    CHECK(launcher_fit::accepts_pass(at));
    at.color_level[0] = 1;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
    at.color_level[0] = 0;
    at.color_layer[0] = 1;
    CHECK_FALSE(launcher_fit::accepts_pass(at));
}

TEST_CASE("The fitted launcher writes identical chain palettes in depth and colour") {
    using namespace grapple_chain;
    // The same mesh and physical launcher. Independent targets and descriptor
    // slots, with the launcher arriving late in one of the recordings.
    for (bool late_depth : {false,true}) {
        for (auto sample : {std::array{0.f,.770f},std::array{.438f,.756f},
                            std::array{16.988f,.193f},std::array{38.197f,-.534f}}) {
            std::vector<Pose> depth;
            for (bool colour : {false,true}) {
                LauncherTarget at;
                at.n = int(colour);
                at.color[0] = colour;
                Program p;
                NvnState s;
                p.push = colour;
                reset(p,s,colour?4u:3u);
                input.fill({1,0,0,0,0,1,0,0,0,0,1,0});
                for (unsigned j=1;j<=kMiddle;++j) input[j][11] -= sample[0];
                const Vec lip{0,0,-kLength-sample[0]-sample[1]};
                launcher_fit::Picture pic;
                GrappleDraw g;
                if (launcher_fit::accepts_pass(at)) {
                    g.launcher.target = &pic;
                    g.launcher.links = {{-kLength,{1},{255}},{-(kLength-.18f),{2},{255}}};
                }
                auto body = [&] { for (unsigned k=0;k<4;k++) pic.part(k,{lip}); };
                const bool late = colour!=late_depth;
                if (!late) body();
                REQUIRE(grapple_draw(p,s,{},VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,g));
                REQUIRE(grapple_sections(1,p,g,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,{}));
                if (late) body();
                REQUIRE(pic.waiting.empty());
                REQUIRE(!offsets.empty());
                std::vector<Pose> submitted(offsets.size());
                for (size_t j=0;j<offsets.size();j++)
                    std::memcpy(submitted[j].data(),recording.mapped+offsets[j],sizeof(Pose));
                const auto& last=submitted.back();
                const float end=std::min(joint(last[1],kLength)[2],joint(last[2],kLength-.18f)[2]);
                CHECK(std::abs(end-lip[2]+kOverlap/8)<.002f);
                if (!colour) depth=submitted;
                else {
                    REQUIRE(depth.size()==submitted.size());
                    for (size_t j=0;j<depth.size();j++)
                        CHECK(std::memcmp(depth[j].data(),submitted[j].data(),sizeof(Pose))==0);
                }
            }
        }
    }
}

TEST_CASE("A full experimental reach fits on both passes out and back") {
    using namespace grapple_chain;
    launcher_fit::FrameFit fits;
    uint64_t frame=0;
    for (float extra : {38.f, 46.f, 68.f, 91.f, 114.f, 137.f, 159.5f, 137.f, 68.f, 38.f}) {
        fits.advance(++frame);
        std::vector<Pose> depth;
        for (bool colour : {false,true}) {
            Program p;
            NvnState s;
            p.push=colour;
            reset(p,s,colour?4u:3u);
            input.fill({1,0,0,0,0,1,0,0,0,0,1,0});
            for(unsigned k=1;k<=kMiddle;k++) input[k][11]-=extra;
            const Vec lip{0,0,-kLength-extra-.193f};
            launcher_fit::Picture pic;
            GrappleDraw g;
            g.launcher.target=&pic;
            g.launcher.links={{-kLength,{1},{255}},{-(kLength-.18f),{2},{255}}};
            g.launcher.identity={&fits,frame,3,7,9};
            if(!colour) for(unsigned k=0;k<4;k++) pic.part(k,{lip});
            REQUIRE(grapple_draw(p,s,{},VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,g));
            REQUIRE(grapple_sections(1,p,g,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,{}));
            REQUIRE(pic.waiting.empty());
            REQUIRE(!offsets.empty());
            if(colour) REQUIRE(offsets.size()==depth.size());
            for(size_t j=0;j<offsets.size();j++) {
                Pose piece;
                std::memcpy(piece.data(),recording.mapped+offsets[j],sizeof(Pose));
                if(!colour) depth.push_back(piece);
                else CHECK(std::memcmp(piece.data(),depth.at(j).data(),sizeof(Pose))==0);
                if(j+1==offsets.size()) {
                    const float end=std::min(joint(piece[1],kLength)[2],joint(piece[2],kLength-.18f)[2]);
                    CHECK(std::abs(end-lip[2]+kOverlap/8)<.002f);
                }
            }
        }
    }
}

TEST_CASE("A completed Longshot fit survives a second pass that never draws the body") {
    using namespace grapple_chain;
    // The second pass gets the same mesh, pose and origin but no body draws.
    launcher_fit::FrameFit fits;
    for (bool body_late : {false,true}) {
        fits.advance(body_late ? 7 : 6);
        std::vector<Pose> depth;
        for (bool colour : {false,true}) {
            Program p;
            NvnState s;
            p.push=colour;
            reset(p,s,colour?4u:3u);
            input.fill({1,0,0,0,0,1,0,0,0,0,1,0});
            for(unsigned k=1;k<=kMiddle;k++) input[k][11]-=.438f;
            const Vec lip{0,0,-kLength-.438f-.756f};
            launcher_fit::Picture pic;
            GrappleDraw g;
            g.launcher.target=&pic;
            g.launcher.links={{-kLength,{1},{255}},{-(kLength-.18f),{2},{255}}};
            g.launcher.identity={&fits,fits.frame,3,7,9};
            const auto body=[&] { for(unsigned k=0;k<4;k++) pic.part(k,{lip}); };
            if(!colour&&!body_late) body();
            REQUIRE(grapple_draw(p,s,{},VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,g));
            REQUIRE(grapple_sections(1,p,g,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,{}));
            if(!colour&&body_late) body();
            REQUIRE(offsets.size()==2);
            for(size_t j=0;j<offsets.size();j++) {
                Pose piece;
                std::memcpy(piece.data(),recording.mapped+offsets[j],sizeof(Pose));
                if(!colour) depth.push_back(piece);
                else CHECK(std::memcmp(piece.data(),depth.at(j).data(),sizeof(Pose))==0);
            }
            if(colour) CHECK(pic.waiting.empty());
        }
    }
}

namespace {
// These rows are built independently of the matcher's indexed-read logic.
// Only one chain and four launcher pieces, in a single, zero-terminated table.
struct IndexedLauncher {
    Texture depth, colour;
    Targets at;
    NvnState s;
    DrawArgs d;
    Program p;
    std::array<uint64_t,6*12> rows{};
    IndexedLauncher() {
        ++scene;
        mesh = {};
        constexpr uint64_t seed = 14695981039346656037ULL;
        const auto append = [](uint64_t h, uint8_t b) { return (h ^ b) * 1099511628211ULL; };
        uint64_t ih = seed;
        for (auto i : mesh.indices) ih = append(ih, i);
        for (unsigned k = 0; k < 5; ++k) {
            mesh.select(k);
            uint64_t vh = seed;
            for (const auto& v : mesh.vertices)
                for (unsigned j = 0; j < 6; ++j) vh = append(vh, v[j]);
            const bool chain = k == 4;
            const uint64_t row[12] = {12,0,ih,vh,chain?3u:1u,k,0,0,8,12,16,chain?4u:1u};
            std::memcpy(&rows[k*12], row, sizeof(row));
        }
        grapple_parts = rows.data();
        at.depth = &depth;
        s.vattr[4].offset = 12;
        s.vattr[6].offset = 8;
        s.vstream[0].stride = 16;
        s.vbuf[0] = {Mesh::vb, sizeof(mesh.vertices)};
        s.ubo[0][1] = {Mesh::ob, sizeof(mesh.origin)};
        d.ibuf = Mesh::ib;
        d.count = int(mesh.indices.size());
    }
    ~IndexedLauncher() { grapple_parts = nullptr; }
    launcher_fit::Binding bind() {
        launcher_fit::Binding b;
        launcher_parts::bind(s,p,d,at,b);
        return b;
    }
    void body(bool ambiguous = false) {
        auto body_state = s;
        body_state.vattr[6].fmt = NVN_FORMAT_R8UI;
        body_state.ubo[0][3] = {Mesh::bones, sizeof(mesh.body)};
        body_state.ubo[0][4] = ambiguous ? body_state.ubo[0][3] : NvnState::Slot{};
        for (unsigned k = 0; k < 4; ++k) {
            mesh.select(k);
            launcher_fit::Binding b;
            launcher_parts::bind(body_state,p,d,at,b);
            CHECK(b.target == nullptr);
        }
        mesh.select(4);
    }
    void prepare(bool colour_pass) {
        at.n = int(colour_pass);
        at.color[0] = colour_pass ? &colour : nullptr;
        p.push = colour_pass;
        s.ubo[0][3] = s.ubo[0][4] = {};
        reset(p,s,colour_pass ? 4u : 3u);
        for (unsigned k = 1; k <= grapple_chain::kMiddle; ++k) input[k][11] = -.438f;
    }
    uint64_t submit() {
        GrappleDraw g;
        g.launcher = bind();
        REQUIRE(g.launcher.target != nullptr);
        REQUIRE(grapple_draw(p,s,d,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,g));
        REQUIRE(grapple_sections(1,p,g,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,{}));
        REQUIRE(offsets.size() == 2);
        return g.launcher.identity.skin;
    }
};
}

TEST_CASE("Only the indexed chain and unambiguous launcher draws bind") {
    IndexedLauncher kit;
    kit.prepare(false);
    grapple_parts = nullptr;
    CHECK(kit.bind().target == nullptr);
    grapple_parts = kit.rows.data();
    mesh.indices[1] = 2;
    CHECK(kit.bind().target == nullptr);
    mesh.indices[1] = 1;
    --kit.s.vbuf[0].size;
    CHECK(kit.bind().target == nullptr);
    ++kit.s.vbuf[0].size;
    mesh.vertices[1][0] ^= 1;
    CHECK(kit.bind().target == nullptr);
    mesh.select(4);
    mesh.vertices[2][12] = 0;
    CHECK(kit.bind().target == nullptr);
    mesh.select(4);
    const auto b = kit.bind();
    REQUIRE(b.target != nullptr);
    REQUIRE(b.links.size() == 3);
    CHECK(b.links[0].z == -grapple_chain::kLength);
    kit.body(true);
    CHECK(b.target->mask == 0);
    kit.body();
    REQUIRE(b.target->complete());
    CHECK(b.target->body.size() == 12);
}

TEST_CASE("A complete launcher remains available across recordings of its own pass only") {
    enum Case { Same, NewFrame, NewTarget, NewSerial, NewPass, MissingPiece };
    for (auto which : {Same, NewFrame, NewTarget, NewSerial, NewPass, MissingPiece}) {
        IndexedLauncher kit;
        kit.prepare(false);
        kit.body();
        if (which == MissingPiece) kit.bind().target->mask &= ~1u;
        ++launcher_recording;
        Texture other;
        if (which == NewFrame) ++scene;
        if (which == NewTarget) kit.at.depth = &other;
        if (which == NewSerial) ++kit.at.rt_serial;
        kit.prepare(which == NewPass);
        auto b = kit.bind();
        REQUIRE(b.target);
        if (which == Same) {
            REQUIRE_MESSAGE(b.target->complete(), "the same pass lost the complete launcher");
            kit.submit();
            Pose tail;
            std::memcpy(tail.data(), recording.mapped + offsets.back(), sizeof(tail));
            const float end = grapple_chain::joint(tail[1],grapple_chain::kLength)[2];
            CHECK(std::abs(end - mesh.body[11] + grapple_chain::kOverlap/8) < .002f);
        } else {
            CHECK(b.target->mask == 0);
        }
    }
}

TEST_CASE("A later colour launcher fits an earlier bodyless depth draw only while its exact recording is live") {
    enum Case { Immediate, Late, Flush, NextFrame, OtherOrigin, OtherSkin, OtherPose };
    for (auto which : {Immediate, Late, Flush, NextFrame, OtherOrigin, OtherSkin, OtherPose}) {
        IndexedLauncher kit;
        Recording depth;
        kit.prepare(false);
        cur = &depth;
        const auto depth_skin = kit.submit();
        const auto before = depth;
        const auto depth_offsets = offsets;
        if (which == Flush) ++launcher_recording;
        if (which == NextFrame) ++scene;
        kit.prepare(true);
        if (which == OtherOrigin) mesh.origin[16] = 1;
        if (which == OtherPose) input[0][3] = 1;
        if (which != Late) kit.body();
        // body() reselects the chain and resets all its vertex bytes. Change
        // a zero-weight joint afterwards to vary the key but keep the same lip.
        if (which == OtherSkin) mesh.vertices[0][9] = 2;
        const auto colour_skin = kit.submit();
        REQUIRE((colour_skin != depth_skin) == (which == OtherSkin));
        if (which == Late) kit.body();
        Pose tail;
        std::memcpy(tail.data(), recording.mapped + offsets.back(), sizeof(tail));
        const float end = grapple_chain::joint(tail[1],grapple_chain::kLength)[2];
        CHECK(std::abs(end - mesh.body[11] + grapple_chain::kOverlap/8) < .002f);
        if (which == Immediate || which == Late) {
            CHECK(std::memcmp(before.mapped, depth.mapped, sizeof(depth.mapped)) != 0);
            for (size_t j = 0; j < offsets.size(); ++j)
                CHECK(std::memcmp(depth.mapped + depth_offsets[j], recording.mapped + offsets[j], sizeof(Pose)) == 0);
        } else {
            CHECK(std::memcmp(before.mapped, depth.mapped, sizeof(depth.mapped)) == 0);
        }
    }
}

TEST_CASE("A fit is invalid across scene frames, meshes, origins and animated poses") {
    using namespace launcher_fit;
    FrameFit value;
    value.advance(10);
    FitIdentity part{&value,10,42,19,3};
    Pose p{};
    Anchor a{},out{};
    a.copies=2;
    CHECK(!part.get(p,{},out));
    part.put(p,{},a);
    CHECK(part.get(p,{},out));
    CHECK(out.copies==2);
    auto wrong=part;
    wrong.indices++;
    CHECK(!wrong.get(p,{},out));
    wrong=part;
    wrong.positions++;
    CHECK(!wrong.get(p,{},out));
    wrong=part;
    wrong.skin++;
    CHECK(!wrong.get(p,{},out));
    CHECK(!part.get(p,{0,0,.001f},out));
    p[1][11]+=.001f;
    CHECK(!part.get(p,{},out));
    value.advance(11);
    part.put(Pose{},{},a); // a late completion from the previous frame
    CHECK(!part.get(Pose{},{},out));
    part.frame=11;
    CHECK(!part.get(Pose{},{},out));
}
