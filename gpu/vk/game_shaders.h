// (longshot) The running game's own shader programs, as its package lists them (games/<id>/shaders.txt). A game's program is known
// by its key alone, so what the renderer does for one is a ROLE here, and the package says which of its programs have it
// (docs/dev/reference/game-shaders.md: each role, its values, how a key is found). The builder hands the list to the game in
// LONGSHOT_GAME_SHADERS at every start (build_core::game_env). None (a game with no package, a tool): no program has a role.
//
// A line: <role> <key, 16 hex digits> [<value>=<number>[:<number>...]]..., the values in the role's order, all of them; # begins a
// comment. A number is decimal, or hex after 0x. A line that is none is left out and said (Table::wrong).
// The role own:<tag> is for the package's own rendering (games/<id>/renderer/, game_renderer.h): the tag and the values are its own
// words, and the renderer only tells it of the program.
#pragma once

#include <algorithm>
#include <bit>
#include <cstdint>
#include <cstdlib>
#include <initializer_list>
#include <iterator>
#include <string>
#include <string_view>
#include <vector>

namespace lsvk::game_shaders {

// R(the role, its word, its values ("name:2" has two numbers), whether it changes the program's translation)
#define LS_SHADER_ROLES(R)                                                                                          \
    R(Upscaler, "upscaler", "", true)                                                                               \
    R(UpscalerFull, "upscaler-full", "", true)                                                                      \
    R(UpscalerShare, "upscaler-share", "at", false)                                                                 \
    R(UpscaleOutput, "upscale-output", "slot", false)                                                               \
    R(LinearInput, "linear-input", "", false)                                                                       \
    R(AaEdges, "aa-edges", "", false)                                                                               \
    R(AaWeights, "aa-weights", "", false)                                                                           \
    R(FinalPass, "final-pass", "", false)                                                                           \
    R(MotionCapture, "motion-capture", "", false)                                                                   \
    R(MeshCapture, "mesh-capture", "", false)                                                                       \
    R(FlowWater, "flow-water", "map time:2 strength:2 rate:2 foam foam-strength:2 foam-rate:2 foam-scale:2", false) \
    R(UvScroll, "uv-scroll", "time:2 speed-a:2 speed-b:2", false)                                                   \
    R(LightMask, "light-mask", "light rays", false)                                                                 \
    R(FallingLeaves, "falling-leaves", "", false)                                                                   \
    R(TerrainLayer, "terrain-layer", "height", false)                                                               \
    R(Gem, "gem", "", false)                                                                                        \
    R(SkipWithoutView, "skip-without-view", "", false)                                                              \
    R(NewPass, "new-pass", "", false)                                                                               \
    R(Unoptimized, "unoptimized", "", false)                                                                        \
    R(InlineLoads, "inline-loads", "", true)                                                                        \
    R(Letters, "letters", "coverage border", true)                                                                  \
    R(MeshNoCull, "mesh-no-cull", "", true)                                                                         \
    R(Own, "own", "", true)                                                                                           \
    R(FogTemporal, "fog-temporal", "", false)                                                                         \
    R(Ssao, "ssao", "", false)

enum class Role : uint8_t {
#define R(id, word, values, translated) id,
    LS_SHADER_ROLES(R)
#undef R
};
struct RoleInfo {
    std::string_view word, values;
    bool translated;
};
inline constexpr RoleInfo kRoles[] = {
#define R(id, word, values, translated) {word, values, translated},
    LS_SHADER_ROLES(R)
#undef R
};
/// Roles as a set of bits. The top one is the program's own (vk_shader.h program_roles)
constexpr uint32_t bit(Role r) { return 1u << (uint32_t)r; }
static_assert(std::size(kRoles) <= 31);
/// The networks a gameplay frame's own upscale is, but the Render resolution row's fixed shares
inline constexpr uint32_t kGameplayUpscale = bit(Role::Upscaler) | bit(Role::UpscalerFull);

struct Entry {
    uint64_t key;
    std::vector<float> values;
    std::string tag{};   // (Role::Own's: the package's word)
};

struct Table {
    std::vector<Entry> programs[std::size(kRoles)];   // (by role, as the file has them)
    std::vector<std::string> wrong;                   // (the lines left out)

    const std::vector<Entry>& of(Role role) const { return programs[(size_t)role]; }
    /// The program `key` in that role (null: it has not)
    const Entry* find(Role role, uint64_t key) const {
        for (const Entry& e : of(role))
            if (e.key == key) return &e;
        return nullptr;
    }
    /// The roles of the program with these keys: its own and its stages' code's (0: none)
    uint32_t roles(std::initializer_list<uint64_t> keys) const {
        uint32_t r = 0;
        for (size_t i = 0; i < std::size(kRoles); i++)
            for (const uint64_t k : keys)
                if (find((Role)i, k)) r |= bit((Role)i);
        return r;
    }
    /// The package's own line of the program with these keys (null: it has none)
    const Entry* own(std::initializer_list<uint64_t> keys) const {
        for (const uint64_t k : keys)
            if (const Entry* e = k ? find(Role::Own, k) : nullptr) return e;
        return nullptr;
    }
    size_t size() const {
        size_t n = 0;
        for (const auto& p : programs) n += p.size();
        return n;
    }
    /// What of the list a program's translation depends on (0: nothing), for the program cache's stamp
    uint64_t translation() const {
        uint64_t h = 0;
        for (size_t i = 0; i < std::size(kRoles); i++) {
            if (!kRoles[i].translated) continue;
            for (const Entry& e : programs[i]) {
                if (!h) h = 0xcbf29ce484222325ull;
                for (const uint64_t v : {(uint64_t)i, e.key}) h = (h ^ v) * 1099511628211ull;
                for (const float v : e.values) h = (h ^ std::bit_cast<uint32_t>(v)) * 1099511628211ull;
                for (const char c : e.tag) h = (h ^ (uint8_t)c) * 1099511628211ull;
            }
        }
        return h;
    }
};

namespace detail {
/// The text up to the next space, taken off its front
inline std::string_view word(std::string_view& s) {
    s.remove_prefix(std::min(s.find_first_not_of(" \t\r"), s.size()));
    const std::string_view w = s.substr(0, s.find_first_of(" \t\r"));
    s.remove_prefix(w.size());
    return w;
}
/// `left` numbers with : between them, into out
inline bool numbers(const std::string& text, int left, std::vector<float>& out) {
    const char* p = text.c_str();
    for (; left; left--) {
        char* end = nullptr;
        out.push_back(std::strtof(p, &end));
        if (end == p || *end != (left > 1 ? ':' : '\0')) return false;
        p = end + 1;
    }
    return true;
}
/// "<name>=<number>[:<number>...]" for a role's value `want`, its numbers into out
inline bool value(std::string_view text, std::string_view want, std::vector<float>& out) {
    const size_t colon = want.find(':');
    const std::string_view name = want.substr(0, colon);
    if (text.size() <= name.size() || !text.starts_with(name) || text[name.size()] != '=') return false;
    return numbers(std::string(text.substr(name.size() + 1)), colon == want.npos ? 1 : want[colon + 1] - '0', out);
}
inline bool line(std::string_view s, Table& t) {
    std::string_view role = word(s);
    const std::string_view key = word(s);
    Entry e{};
    if (role.starts_with("own:")) e.tag = role.substr(4), role = "own";
    if (e.tag.empty() == (role == "own")) return false;   // (own with no tag)
    size_t at = 0;
    while (at < std::size(kRoles) && kRoles[at].word != role) at++;
    if (at == std::size(kRoles) || key.size() != 16 || key.find_first_not_of("0123456789abcdef") != key.npos) return false;
    e.key = std::strtoull(std::string(key).c_str(), nullptr, 16);
    for (std::string_view values = kRoles[at].values, want; !(want = word(values)).empty();)
        if (!value(word(s), want, e.values)) return false;
    if (role == "own")
        for (std::string_view v; !(v = word(s)).empty();)
            if (const size_t at = v.find('='); at == v.npos || !at || !numbers(std::string(v.substr(at + 1)), 1, e.values)) return false;
    if (!e.key || !word(s).empty()) return false;
    t.programs[at].push_back(std::move(e));
    return true;
}
} // namespace detail

/// The list `text`: a package's file, or that file's lines with ; between them, as the builder hands it over
inline Table parse(std::string_view text) {
    Table t;
    while (!text.empty()) {
        std::string_view s = text.substr(0, text.find_first_of("#;\n"));
        text.remove_prefix(s.size());
        if (text.starts_with('#')) text.remove_prefix(std::min(text.find('\n'), text.size()));
        else if (!text.empty()) text.remove_prefix(1);
        if (s.find_first_not_of(" \t\r") != s.npos && !detail::line(s, t)) t.wrong.emplace_back(s);
    }
    return t;
}

/// The running game's
inline const Table& table() {
    static const Table t = [] {
        const char* text = std::getenv("LONGSHOT_GAME_SHADERS");
        return parse(text ? text : "");
    }();
    return t;
}

} // namespace lsvk::game_shaders
