// draw_shape.h: what a program's SPIR-V says of its position and of the textures it reads at its own pixel, from modules written
// here in the translator's form, and the forms it must refuse. draw_box.h: the box of a rigid model's draw, by its program's steps,
// holds every pixel its triangles touch, worked out in floats as the program does, near and far, across the near plane, far from the
// world's origin; and which boxes let two draws share a pass.
#include "check.h"
#include "gpu/vk/draw_box.h"
#include "gpu/vk/draw_shape.h"
#include <array>
#include <map>
#include <random>
#include <string>
#include <vector>
using namespace lsvk::draw_box;
using lsvk::draw_shape::Reader;
using lsvk::draw_shape::Position;
using lsvk::draw_shape::OwnRead;

namespace {
constexpr Rect kScreen{0, 0, 1280, 720};
constexpr Port kPort{0, 0, 1280, 720};
struct Rng {
    std::mt19937 g{7};
    float operator()(float a, float b) { return a + (b - a) * ((float)(g() >> 8) / 16777216.0f); }
};
/// The matrices of the programs below: clip = proj * (view * (model * p) + view * origin)
struct Place { float view[12], proj[16], model[12], origin[3]; };
/// A camera somewhere in a large world and a model before it, its place split between its matrix and its origin half the time
Place scene(Rng& u, bool split) {
    Place m{};
    const float yaw = u(-3.2f, 3.2f), pitch = u(-1.4f, 1.4f), turn = u(-3.2f, 3.2f), size = u(0.2f, 3.0f), away = std::exp(u(-2, 8));
    const float cy = std::cos(yaw), sy = std::sin(yaw), cp = std::cos(pitch), sp = std::sin(pitch);
    const float r[9] = {cy, 0, sy, sy * sp, cp, -cy * sp, -sy * cp, sp, cy * cp};
    const float cam[3] = {u(-9000, 9000), u(-500, 500), u(-9000, 9000)};
    for (int i = 0; i < 3; i++) {
        float t = 0;
        for (int k = 0; k < 3; k++) m.view[i * 4 + k] = r[i * 3 + k], t -= r[i * 3 + k] * cam[k];
        m.view[i * 4 + 3] = t;
    }
    const float f = 1 / std::tan(u(0.4f, 1.2f) / 2), n = 0.1f, far = 20000;
    m.proj[0] = f * 9 / 16, m.proj[5] = f, m.proj[2] = u(-0.002f, 0.002f), m.proj[6] = u(-0.002f, 0.002f);
    m.proj[10] = -(far + n) / (far - n), m.proj[11] = -2 * far * n / (far - n), m.proj[14] = -1;
    const float mr[9] = {std::cos(turn) * size, 0, std::sin(turn) * size, 0, size, 0, -std::sin(turn) * size, 0, std::cos(turn) * size};
    for (int i = 0; i < 3; i++) {
        for (int k = 0; k < 3; k++) m.model[i * 4 + k] = mr[i * 3 + k];
        const float w = cam[i] + u(-1, 1) * away;
        m.model[i * 4 + 3] = split ? w - 1000 : w, m.origin[i] = split ? 1000.0f : 0.0f;
    }
    return m;
}
/// The vertex program's own steps, in its floats
std::array<float, 4> clip(const Place& m, const float p[3]) {
    float w[3], e[3];
    for (int i = 0; i < 3; i++) {
        const float* r = m.model + i * 4;
        w[i] = std::fma(p[2], r[2], std::fma(p[0], r[0], p[1] * r[1])) + r[3];
    }
    for (int i = 0; i < 3; i++) {
        const float* r = m.view + i * 4;
        const float o = std::fma(m.origin[2], r[2], std::fma(m.origin[0], r[0], m.origin[1] * r[1])) + r[3];
        e[i] = o + std::fma(w[2], r[2], std::fma(w[0], r[0], w[1] * r[1]));
    }
    std::array<float, 4> c{};
    for (int i = 0; i < 4; i++) {
        const float* r = m.proj + i * 4;
        c[(size_t)i] = std::fma(e[2], r[2], std::fma(e[0], r[0], e[1] * r[1])) + r[3];
    }
    return c;
}

/// A module in the translator's form
struct Module {
    std::vector<uint32_t> names, decorations, types, code;
    std::map<std::vector<uint32_t>, uint32_t> made;   // (a type or a constant once)
    uint32_t next = 1, entry = id();
    uint32_t glsl = id(), f32 = type(22, {32}), u32 = type(21, {32, 0}), v2 = type(23, {f32, 2}), v4 = type(23, {f32, 4});
    uint32_t yes = value(41, type(20, {}), {}), no = value(42, type(20, {}), {});
    uint32_t id() { return next++; }
    static void put(std::vector<uint32_t>& to, uint32_t op, std::vector<uint32_t> words) {
        to.push_back((uint32_t)(words.size() + 1) << 16 | op), to.insert(to.end(), words.begin(), words.end());
    }
    static std::vector<uint32_t> text(const std::string& t, std::vector<uint32_t> before = {}) {
        std::vector<uint32_t> w(t.size() / 4 + 1, 0);
        std::memcpy(w.data(), t.data(), t.size());
        before.insert(before.end(), w.begin(), w.end());
        return before;
    }
    uint32_t type(uint32_t op, std::vector<uint32_t> rest) {
        std::vector<uint32_t> k = rest;
        k.insert(k.begin(), op);
        uint32_t& t = made[k];
        if (!t) t = id(), rest.insert(rest.begin(), t), put(types, op, rest);
        return t;
    }
    uint32_t value(uint32_t op, uint32_t of, std::vector<uint32_t> rest) {
        std::vector<uint32_t> k = rest;
        k.insert(k.begin(), {op, of});
        uint32_t& t = made[k];
        if (!t) t = id(), rest.insert(rest.begin(), {of, t}), put(types, op, rest);
        return t;
    }
    uint32_t word(uint32_t v) { return value(43, u32, {v}); }
    uint32_t number(float v) { uint32_t b; std::memcpy(&b, &v, 4); return value(43, f32, {b}); }
    uint32_t variable(uint32_t storage, uint32_t of, const std::string& name) {
        const uint32_t v = id();
        put(types, 59, {type(32, {storage, of}), v, storage}), put(names, 5, text(name, {v}));
        return v;
    }
    uint32_t bank(uint32_t n) {
        return variable(2, type(30, {type(28, {f32, word(4096)})}), "c" + std::to_string(n));
    }
    void decorate(uint32_t v, uint32_t what, uint32_t with) { put(decorations, 71, {v, what, with}); }
    uint32_t op(uint32_t o, uint32_t t, std::vector<uint32_t> rest) {
        const uint32_t v = id();
        rest.insert(rest.begin(), {t, v}), put(code, o, rest);
        return v;
    }
    uint32_t read(uint32_t bank_var, uint32_t n) { return op(61, f32, {op(65, type(32, {2, f32}), {bank_var, word(0), word(n)})}); }
    uint32_t input(uint32_t var, uint32_t c) { return op(61, f32, {op(65, type(32, {1, f32}), {var, word(c)})}); }
    uint32_t mul(uint32_t a, uint32_t b) { return op(133, f32, {a, b}); }
    uint32_t add(uint32_t a, uint32_t b) { return op(129, f32, {a, b}); }
    uint32_t fma(uint32_t a, uint32_t b, uint32_t c) { return op(12, f32, {glsl, 50, a, b, c}); }
    void label(uint32_t l) { put(code, 248, {l}); }
    void go(uint32_t l) { put(code, 249, {l}); }
    void split(uint32_t cond, uint32_t yes_, uint32_t no_, uint32_t merge) { put(code, 247, {merge, 0}), put(code, 250, {cond, yes_, no_}); }
    std::vector<uint32_t> words(uint32_t stage) {
        std::vector<uint32_t> w{0x07230203u, 0x00010600u, 0, 0, 0};
        put(w, 11, text("GLSL.std.450", {glsl})), put(w, 15, text("main", {stage, entry}));
        const uint32_t none = type(19, {}), kind = type(33, {none});
        for (const auto* part : {&names, &decorations, &types}) w.insert(w.end(), part->begin(), part->end());
        put(w, 54, {none, entry, 0, kind});
        w.insert(w.end(), code.begin(), code.end());
        put(w, 56, {});
        w[3] = next;
        return w;
    }
};
enum Vertex { RIGID, IN_LIVE_BRANCH, IN_DEAD_BRANCH, SKIPS_A_BRANCH, TWO_ATTRIBUTES, SQUARED, W_OF_ATTRIBUTE, LAYER, TWO_RETURNS, FROM_A_PHI, STORED_OVER };
/// clip = proj * (view * (model * p) + view * origin), view and proj in c3 (words 0 and 28), model and origin in c4 (0 and 16), then
/// the depth from -w..w to 0..w: what the game's programs do, in their order
std::vector<uint32_t> vertex(Vertex kind) {
    Module m;
    const uint32_t c3 = m.bank(3), c4 = m.bank(4), pos = m.variable(3, m.v4, "gl_Position"), a0 = m.variable(1, m.v4, "in_attr0"),
                   a1 = m.variable(1, m.v4, "in_attr1"), out = m.type(32, {3, m.f32});
    m.decorate(pos, 11, 0), m.decorate(a0, 30, 0), m.decorate(a1, 30, 1);
    if (kind == LAYER) m.decorate(m.variable(3, m.u32, "gl_Layer"), 11, 9);
    m.label(m.id());
    uint32_t p[3], w[3], e[3], last = 0;
    for (uint32_t i = 0; i < 3; i++) p[i] = m.input(kind == TWO_ATTRIBUTES && i == 2 ? a1 : a0, kind == W_OF_ATTRIBUTE && i == 2 ? 3 : i);
    if (kind == SQUARED) p[1] = m.mul(p[1], p[0]);
    for (uint32_t i = 0; i < 3; i++) {
        const auto r = [&](uint32_t k) { return m.read(c4, i * 4 + k); };
        w[i] = m.add(m.fma(p[2], r(2), m.fma(p[0], r(0), m.mul(p[1], r(1)))), r(3));
    }
    if (kind == SKIPS_A_BRANCH || kind == FROM_A_PHI) {   // (a branch the position has no part in, or takes a value from)
        const uint32_t before = m.id(), in = m.id(), after = m.id();
        m.go(before), m.label(before);
        m.split(m.op(184, m.type(20, {}), {p[0], p[1]}), in, after, after);
        m.label(in);
        const uint32_t twice = m.add(w[1], w[1]);
        m.go(after), m.label(after);
        const uint32_t phi = m.op(245, m.f32, {w[1], before, twice, in});
        if (kind == FROM_A_PHI) w[1] = phi;
    }
    for (uint32_t i = 0; i < 3; i++) {
        const auto r = [&](uint32_t k) { return m.read(c3, i * 4 + k); };
        const auto o = [&](uint32_t k) { return m.read(c4, 16 + k); };
        const uint32_t from = m.add(m.fma(o(2), r(2), m.fma(o(0), r(0), m.mul(o(1), r(1)))), r(3));
        e[i] = m.add(from, m.fma(w[2], r(2), m.fma(w[0], r(0), m.mul(w[1], r(1)))));
    }
    if (kind == IN_LIVE_BRANCH || kind == IN_DEAD_BRANCH) {
        const uint32_t in = m.id();
        last = m.id();
        m.split(kind == IN_DEAD_BRANCH ? m.no : m.op(184, m.type(20, {}), {p[0], p[1]}), in, last, last);
        m.label(in);
        m.put(m.code, 62, {m.op(65, out, {pos, m.word(0)}), m.number(0)});
        m.go(last), m.label(last);
    }
    if (kind == TWO_RETURNS) {
        const uint32_t in = m.id(), after = m.id();
        m.split(m.op(184, m.type(20, {}), {p[0], p[1]}), in, after, after);
        m.label(in), m.put(m.code, 253, {}), m.label(after);
    }
    if (kind == STORED_OVER) m.put(m.code, 62, {m.op(65, out, {pos, m.word(0)}), m.read(m.bank(5), 900)});
    for (uint32_t i = 0; i < 4; i++) {
        const auto r = [&](uint32_t k) { return m.read(c3, 28 + i * 4 + k); };
        const uint32_t v = m.add(m.fma(e[2], r(2), m.fma(e[0], r(0), m.mul(e[1], r(1)))), r(3));
        m.put(m.code, 62, {m.op(65, out, {pos, m.word(i)}), v});
    }
    const uint32_t whole = m.op(61, m.v4, {pos}), z = m.op(81, m.f32, {whole, 2}), h = m.op(81, m.f32, {whole, 3});
    m.put(m.code, 62, {pos, m.op(82, m.v4, {m.mul(m.add(z, h), m.number(0.5f)), whole, 2})});
    m.put(m.code, 253, {});
    return m.words(0);
}
enum Fragment { OWN, GATHER, DEAD_GATHER, ALSO_ELSEWHERE, MOVED, SWAPPED, WITH_BIAS, AN_ARRAY, SIZE_TOO, TWIN_ELSEWHERE, TWIN };
/// c2 + 0x50's texture sampled at gl_FragCoord.xy * c3[74, 75], and c2 + 0x30's at another place
std::vector<uint32_t> fragment(Fragment kind) {
    Module m;
    const uint32_t image = m.type(25, {m.f32, 1, 0, 0, 0, 1, 0}), sampled = m.type(27, {image}), c3 = m.bank(3);
    const uint32_t at = m.variable(1, m.v4, "gl_FragCoord"), uv = m.variable(1, m.v4, "in_attr2"),
                   mine = m.variable(0, sampled, kind == AN_ARRAY ? "fs_tex2_50x4" : "fs_tex2_50"), other = m.variable(0, sampled, "fs_tex2_30");
    m.decorate(at, 11, 15), m.decorate(uv, 30, 2);
    m.label(m.id());
    uint32_t x = m.mul(m.input(at, kind == SWAPPED), m.read(c3, 74)), y = m.mul(m.input(at, kind != SWAPPED), m.read(c3, 75));
    if (kind == MOVED) x = m.add(x, m.number(0.01f));
    const uint32_t own = m.op(80, m.v2, {x, y}), away = m.op(80, m.v2, {m.input(uv, 0), m.input(uv, 1)});
    const auto texture = [&](uint32_t var) { return m.op(61, sampled, {var}); };
    if (kind == DEAD_GATHER || kind == GATHER) {
        const uint32_t in = m.id(), after = m.id();
        m.split(kind == DEAD_GATHER ? m.no : m.op(184, m.type(20, {}), {x, y}), in, after, after);
        m.label(in), m.op(96, m.v4, {texture(mine), own, m.word(0)}), m.go(after), m.label(after);
    }
    if (kind == WITH_BIAS) m.op(87, m.v4, {texture(mine), own, 1, m.number(1)});
    else m.op(87, m.v4, {texture(mine), own});
    m.op(88, m.v4, {texture(mine), own, 2, m.number(0)});
    if (kind == TWIN || kind == TWIN_ELSEWHERE)   // (a second variable on the handle)
        m.op(87, m.v4, {texture(m.variable(0, sampled, "fs_tex2_50")), kind == TWIN ? own : away});
    if (kind == ALSO_ELSEWHERE) m.op(87, m.v4, {texture(mine), away});
    if (kind == SIZE_TOO) m.op(103, m.v2, {m.op(100, image, {texture(mine)}), m.word(0)});
    m.op(87, m.v4, {texture(other), away});
    m.put(m.code, 253, {});
    return m.words(4);
}
/// The box of a model by the program's own steps
Rect box_of(const Position& program, const Place& m, const Bounds& b) {
    std::vector<Affine> steps;
    Affine at[4];
    const bool known = place(program, steps, at, [&](uint32_t bank, uint32_t n) {
        return bank == 4 ? (n < 12 ? m.model[n] : m.origin[n - 16]) : n < 12 ? m.view[n] : m.proj[n - 28];
    });
    return known ? of(at, b, kPort, kScreen, true) : kScreen;
}
}   // namespace

TEST_CASE("a position that is sums of products of constants and one attribute is read") {
    for (const Vertex kind : {RIGID, SKIPS_A_BRANCH, STORED_OVER}) {
        const Position p = Reader(vertex(kind)).position();
        INFO(kind);
        REQUIRE(p);
        CHECK(p.attribute == 0);
        REQUIRE(p.banks.size() == 2);
        for (const auto& b : p.banks) CHECK(b.words == (b.bank == 3 ? 44u : 19u));
        std::vector<Affine> steps;   // (and no word is asked for past those)
        Affine at[4];
        CHECK(place(p, steps, at, [&](uint32_t bank, uint32_t n) { CHECK((bank == 3 ? n < 44 : bank == 4 && n < 19)); return 1.0f; }));
    }
}

TEST_CASE("a position of another form is not") {
    for (const Vertex kind : {IN_LIVE_BRANCH, IN_DEAD_BRANCH, TWO_ATTRIBUTES, SQUARED, W_OF_ATTRIBUTE, LAYER, TWO_RETURNS, FROM_A_PHI}) {
        INFO(kind);
        CHECK(!Reader(vertex(kind)).position());
    }
    std::vector<uint32_t> cut = vertex(RIGID);
    for (cut.resize(cut.size() - 2); cut.size() > 1; cut.resize(cut.size() * 9 / 10)) CHECK(!Reader(cut).position());   // (its return missing, then more)
}

TEST_CASE("a texture read at the fragment's own pixel alone is told from the others") {
    for (const Fragment kind : {OWN, DEAD_GATHER, SIZE_TOO}) {
        const std::vector<OwnRead> r = Reader(fragment(kind)).own_reads();
        INFO(kind);
        REQUIRE(r.size() == 1);
        CHECK((r[0].handle_bank == 2 && r[0].handle_offset == 0x50 && r[0].bank == 3 && r[0].word_x == 74 && r[0].word_y == 75));
    }
    CHECK(Reader(fragment(TWIN)).own_reads().size() == 2);
    for (const Fragment kind : {TWIN_ELSEWHERE, GATHER, ALSO_ELSEWHERE, MOVED, SWAPPED, WITH_BIAS, AN_ARRAY}) {
        INFO(kind);
        CHECK(Reader(fragment(kind)).own_reads().empty());
    }
}

TEST_CASE("no pixel of a model's triangles is outside its box") {
    const Position program = Reader(vertex(RIGID)).position();
    REQUIRE(program);
    Rng u;
    long points = 0, outside = 0, part = 0;
    for (int it = 0; it < 60000; it++) {
        const Place m = scene(u, it & 1);
        const float size = std::exp(u(-2, 4));
        Bounds b;
        std::array<std::array<float, 4>, 24> c;
        for (auto& q : c) {
            const float p[3] = {u(-size, size), u(-size, size), u(-size, size)};
            REQUIRE(add(b, p));
            q = clip(m, p);
        }
        const Rect r = box_of(program, m, b);
        part += !empty(r) && (r.x0 > 0 || r.y0 > 0 || r.x1 < 1280 || r.y1 < 720);
        for (size_t t = 0; t < c.size(); t += 3)
            for (int s = 0; s < 12; s++) {
                double a = u(0, 1), e = u(0, 1), h[4];
                if (a + e > 1) a = 1 - a, e = 1 - e;
                if (s < 3) a = s == 1, e = s == 2;   // (its corners, then points inside)
                for (size_t k = 0; k < 4; k++) h[k] = c[t][k] + a * ((double)c[t + 1][k] - c[t][k]) + e * ((double)c[t + 2][k] - c[t][k]);
                if (h[2] + h[3] < 0 || h[3] <= 0 || std::fabs(h[0]) > h[3] || std::fabs(h[1]) > h[3] || h[2] > h[3]) continue;
                points++;
                const int x = std::min(1279, (int)((h[0] / h[3] + 1) * 640)), y = std::min(719, (int)((1 - h[1] / h[3]) * 360));
                outside += x < r.x0 || x >= r.x1 || y < r.y0 || y >= r.y1;
            }
    }
    CHECK(outside == 0);
    CHECK(points > 100000);
    CHECK(part > 2000);   // (boxes smaller than the screen: the whole screen for each would hold every point too)
}

TEST_CASE("16-bit floats are read exactly") {
    CHECK(half_float(0x3c00) == 1.0f);
    CHECK(half_float(0xc500) == -5.0f);
    CHECK(half_float(0x7bff) == 65504.0f);
    CHECK(half_float(0x0001) == 1.0f / 16777216.0f);
    CHECK(half_float(0x0400) == 1.0f / 16384.0f);
    CHECK(std::isinf(half_float(0x7c00)));
    CHECK(std::isnan(half_float(0x7e00)));
}

TEST_CASE("what has no bounds takes the whole target") {
    Rng u;
    Place m = scene(u, false);
    const Position program = Reader(vertex(RIGID)).position();
    CHECK(!empty(box_of(program, m, Bounds{})));
    Bounds b;
    const float bad[3] = {0, NAN, 0};
    CHECK(!add(b, bad));
    const float lo[3] = {-1e30f, -1e30f, -1e30f}, hi[3] = {1e30f, 1e30f, 1e30f};
    CHECK((add(b, lo) && add(b, hi)));
    Rect r = box_of(program, m, b);
    CHECK((r.x0 == 0 && r.y0 == 0 && r.x1 == 1280 && r.y1 == 720));
    const Affine at[4] = {{{0, 0, 0, 0}, {}}, {{0, 0, 0, 0}, {}}, {{0, 0, 0, 0.5}, {}}, {{0, 0, 0, 1}, {}}};   // (all at the middle)
    Bounds one;
    const float zero[3] = {0, 0, 0};
    CHECK(add(one, zero));
    CHECK(of(at, one, kPort, kScreen, true).x0 > 600);
    r = of(at, one, {0, 720, 1280, -720}, kScreen, true);   // (a viewport upside down)
    CHECK((r.x0 == 0 && r.y0 == 0 && r.x1 == 1280 && r.y1 == 720));
    CHECK(empty(of(at, one, kPort, {1400, 0, 1280, 720}, true)));   // (a scissor past the target)
    m.view[0] = NAN;
    r = box_of(program, m, b);
    CHECK((r.x0 == 0 && r.y0 == 0 && r.x1 == 1280 && r.y1 == 720));
}

TEST_CASE("a box takes the whole blocks it touches") {
    Rect r = blocks({17, 1, 33, 15});
    CHECK((r.x0 == 16 && r.y0 == 0 && r.x1 == 48 && r.y1 == 16));
    r = blocks({16, 0, 32, 16});   // (up to its blocks' edges, as a scissor can cut it: a filter reads a pixel past them)
    CHECK((r.x0 == 0 && r.y0 == -16 && r.x1 == 48 && r.y1 == 32));
    CHECK(meet(blocks({0, 0, 16, 16}), blocks({16, 0, 32, 16})));
    CHECK(empty(blocks({5, 5, 5, 9})));
}

TEST_CASE("draws share a pass while their boxes stay apart and every box is known") {
    Seen s;
    CHECK(s.free({0, 0, 10, 10}));
    s.add({0, 0, 10, 10});
    CHECK(s.free({10, 0, 20, 10}));    // (they share an edge, no pixel)
    CHECK(!s.free({9, 9, 20, 20}));
    CHECK(s.free({5, 5, 5, 9}));       // (a draw off the picture touches nothing)
    s.loose = true;
    CHECK(!s.free({100, 100, 110, 110}));
    s.clear();
    for (int i = 0; i < Seen::kMost; i++) s.add({i, 0, i + 1, 1});
    CHECK(!s.free({1000, 0, 1001, 1}));   // (full: the pass ends)
}
