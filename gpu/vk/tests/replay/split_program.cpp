// A draw's program bound a stage at a time (split_program.h): the stages joined at the draw under one serial for the same
// parts, a compute program bound between two draws leaving theirs, and a joined program forgotten with its part.
#include "check.h"
#include "src_rules.h"

#include "split_program.h"

#include <memory>
#include <string>
#include <utility>
#include <vector>

using namespace lsvk;

namespace {
nvn_prog prog(uint64_t serial, uint64_t data, uint32_t stages = 1) {
    nvn_prog p{};
    p.magic = 7, p.nstage = stages, p.serial = serial;
    for (uint32_t i = 0; i < stages; i++) p.sd[i] = {data + i, data + 0x100 + i};
    return p;
}
constexpr int32_t V = 1, F = 2, G = 4, TC = 8, TE = 16, C = 32, kWhole = 31;
} // namespace

TEST_CASE("only a graphics stage bound alone is a bind by stage") {
    for (const int32_t one : {V, F, G, TC, TE, 64, 128}) CHECK(SplitProgram::alone(one));
    for (const int32_t other : {0, V | F, kWhole, C, V | C, 256}) CHECK_FALSE(SplitProgram::alone(other));
}

TEST_CASE("a vertex and a fragment program bound alone are drawn as one, the same one each time") {
    SplitProgram s;
    const nvn_prog v = prog(11, 0x1000), f = prog(12, 0x2000), f2 = prog(13, 0x3000);
    s.bind(&v, V), s.bind(nullptr, TC), s.bind(nullptr, TE), s.bind(nullptr, G), s.bind(&f, F), s.bind(nullptr, C);
    const nvn_prog a = s.use(false);
    CHECK(a.nstage == 2);
    CHECK((a.sd[0].data == 0x1000 && a.sd[1].data == 0x2000));
    CHECK((a.serial & kJoinedSerial) != 0);
    s.bind(&f2, F);
    CHECK(s.use(false).serial != a.serial);
    s.bind(&f, F);
    CHECK(s.use(false).serial == a.serial);
    const auto parts = joined_programs.parts(a.serial);
    REQUIRE(parts.size() == 2);
    CHECK((parts[0].prog.serial == 11 && parts[1].prog.serial == 12));
    CHECK((parts[0].stages == V && parts[1].stages == F));
}

TEST_CASE("a compute program bound between leaves the draws' stages, and nothing bound is no program") {
    SplitProgram s;
    const nvn_prog v = prog(21, 0x1000), f = prog(22, 0x2000), c = prog(23, 0x4000);
    CHECK(s.use(false).serial == 0);
    s.bind(&v, V), s.bind(&f, F);
    const uint64_t draws = s.use(false).serial;
    s.bind(&c, C);
    CHECK(s.use(true).serial == 23);
    CHECK(s.use(false).serial == draws);
    s.bind(nullptr, C);
    CHECK(s.use(true).serial == 0);
    CHECK(s.use(false).serial == draws);
    s.bind(nullptr, F);
    CHECK(s.use(false).serial == 21);   // one program left: itself, not a joined one
    s.on = 1;
    CHECK(s.has(21));
    CHECK_FALSE(s.has(22));
    CHECK_FALSE(s.has(23));
}

TEST_CASE("a whole program bound among them replaces every stage it is bound at") {
    SplitProgram s;
    const nvn_prog v = prog(31, 0x1000), f = prog(32, 0x2000), whole = prog(33, 0x5000, 2);
    s.bind(&v, V), s.bind(&f, F), s.bind(&whole, kWhole);
    CHECK(s.use(false).serial == 33);
}

namespace {
struct Stage { int stage; bool header_only; uint64_t of; };   // (a code: its stage, and the program it is of)
/// The codes a draw of `s` has, each program's stages as given
std::vector<std::pair<int, uint64_t>> drawn(SplitProgram& s, const std::vector<std::pair<uint64_t, std::vector<int>>>& programs) {
    const auto codes = [&](uint64_t serial) {
        std::vector<std::shared_ptr<Stage>> v;
        for (const auto& [of, stages] : programs)
            for (const int st : stages)
                if (of == serial) v.push_back(std::make_shared<Stage>(Stage{st < 0 ? 0 : st, st < 0, of}));   // (-1: the output map)
        return v;
    };
    std::vector<std::shared_ptr<Stage>> v;
    const uint64_t serial = s.use(false).serial;
    if (serial & kJoinedSerial)
        for (const auto& p : joined_programs.parts(serial)) add_taken(v, codes(p.prog.serial), p.stages);
    else
        v = codes(serial);
    std::vector<std::pair<int, uint64_t>> out;
    for (const auto& c : v) out.emplace_back(c->header_only ? -1 : c->stage, c->of);
    return out;
}
using Drawn = std::vector<std::pair<int, uint64_t>>;
} // namespace

TEST_CASE("a program of two stages keeps the one that is not bound over") {
    const nvn_prog both = prog(51, 0x1000, 2), v = prog(52, 0x2000), f = prog(53, 0x3000);
    const std::vector<std::pair<uint64_t, std::vector<int>>> programs = {{51, {0, 1}}, {52, {0}}, {53, {1}}};
    for (const int32_t bound : {V | F, kWhole}) {
        CAPTURE(bound);
        SplitProgram s;
        s.bind(&both, bound);
        CHECK(drawn(s, programs) == Drawn{{0, 51}, {1, 51}});
        const uint64_t whole = s.use(false).serial;
        s.bind(&v, V);   // (another vertex program: its fragment stage stays)
        CHECK(drawn(s, programs) == Drawn{{0, 52}, {1, 51}});
        const uint64_t v_f = s.use(false).serial;
        s.bind(&both, bound), s.bind(&f, F);   // (another fragment program: its vertex stage stays)
        CHECK(drawn(s, programs) == Drawn{{0, 51}, {1, 53}});
        s.bind(&both, bound), s.bind(nullptr, F);   // (no fragment stage: its vertex stage alone)
        CHECK(drawn(s, programs) == Drawn{{0, 51}});
        const uint64_t v_only = s.use(false).serial;
        s.bind(&both, bound), s.bind(nullptr, V);
        CHECK(drawn(s, programs) == Drawn{{1, 51}});
        const uint64_t f_only = s.use(false).serial;
        CHECK((whole != v_f && whole != v_only && whole != f_only && v_only != f_only));   // (the choice is in what names it)
        s.bind(&both, bound), s.bind(nullptr, F);
        CHECK(s.use(false).serial == v_only);
    }
}

TEST_CASE("a program bound at one of its stages gives the draw that one") {
    SplitProgram s;
    const nvn_prog a = prog(61, 0x1000, 2), b = prog(62, 0x2000, 2);
    const std::vector<std::pair<uint64_t, std::vector<int>>> programs = {{61, {0, 1}}, {62, {0, 1}}};
    s.bind(&a, V);
    CHECK(drawn(s, programs) == Drawn{{0, 61}});
    s.bind(&b, F);
    CHECK(drawn(s, programs) == Drawn{{0, 61}, {1, 62}});
    const uint64_t ab = s.use(false).serial;
    s.bind(&b, V), s.bind(&a, F);
    CHECK(drawn(s, programs) == Drawn{{0, 62}, {1, 61}});
    CHECK(s.use(false).serial != ab);
}

TEST_CASE("a mesh program's output map goes with its mesh stage, and a whole vertex pipeline takes a mesh one's place") {
    SplitProgram s;
    const nvn_prog mesh = prog(71, 0x1000, 3), f = prog(72, 0x2000), whole = prog(73, 0x3000, 2);
    const std::vector<std::pair<uint64_t, std::vector<int>>> programs = {{71, {-1, 7, 1}}, {72, {1}}, {73, {0, 1}}};
    s.bind(&mesh, 128 | F);
    CHECK(drawn(s, programs) == Drawn{{-1, 71}, {7, 71}, {1, 71}});
    s.bind(&f, F);
    CHECK(drawn(s, programs) == Drawn{{1, 72}, {-1, 71}, {7, 71}});
    s.bind(&whole, kWhole);
    CHECK(s.use(false).serial == 73);
}

TEST_CASE("a program let go takes what it was joined into, and only that") {
    SplitProgram s;
    const nvn_prog v = prog(41, 0x1000), f = prog(42, 0x2000), g = prog(43, 0x3000);
    s.bind(&v, V), s.bind(&f, F);
    const uint64_t vf = s.use(false).serial;
    s.bind(&g, F);
    const uint64_t vg = s.use(false).serial;
    CHECK(joined_programs.with(41).size() == 2);
    joined_programs.forget(42);
    CHECK(joined_programs.parts(vf).empty());
    CHECK(joined_programs.parts(vg).size() == 2);
    CHECK(joined_programs.with(41) == std::vector<uint64_t>{vg});
    CHECK(joined_programs.with(42).empty());
}

TEST_CASE("every walk of the stream takes a draw's program before it reads it, and a joined program's code is its parts'") {
    const std::string replay = read_repo_file("gpu/vk/vk_replay.cpp"), shader = read_repo_file("gpu/vk/vk_shader.cpp");
    size_t n = 0;
    for (size_t at = 0; (at = replay.find("work_program(s, h.op,", at)) != std::string::npos; at++) n++;
    CHECK(n == 3);   // (the replay, the part plan's walk, the draws made ready ahead)
    size_t parts = 0;
    for (size_t at = 0; (at = shader.find("joined_programs.parts(prog.serial)", at)) != std::string::npos; at++) parts++;
    CHECK(parts == 2);   // (its code, and its headers alone)
    CHECK(src_has(shader, "add_taken(v, codes_of(part.prog), part.stages)"));
    CHECK(src_has(shader, "add_taken(v, codes_head_of(part.prog), part.stages)"));
    CHECK(src_has(shader, "joined_programs.forget(p->serial)"));
}
