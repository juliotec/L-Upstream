// What a graphics program's SPIR-V says of where its draws land, for draw_box.h: how its vertex stage works the position out, when
// that is a sum of products of constant buffer words with one vertex attribute (a rigid model through its matrices), and which
// textures its fragment stage reads at the fragment's own pixel only (gl_FragCoord times two constant buffer words). Read where the
// program cache writes or reads the SPIR-V (vk_progcache.cpp), not in the translator, whose bytes are part of its stamp. A form it
// does not know gives nothing, and the program's draws are ordered as before. Plain code over the words, no Vulkan.
#pragma once
#include <algorithm>
#include <array>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <string_view>
#include <utility>
#include <vector>

#include "spirv_operands.h"

namespace lsvk::draw_shape {

/// One step of a value: a constant, a word of a constant buffer, a component of the vertex attribute or of gl_FragCoord, or the sum
/// or product of two steps before it
struct Node {
    enum Op : uint8_t { Const, Bank, Attribute, FragCoord, Add, Mul } op = Const;
    bool varies = false;    // (an attribute or gl_FragCoord is in it)
    uint16_t depth = 0;     // (the roundings on its longest way)
    uint32_t a = 0, b = 0;  // (Bank: its number and word; Attribute, FragCoord: b the component; Add, Mul: the two steps)
    float value = 0;
};
struct BankUse { uint32_t bank = 0, words = 0; };   // (its first `words` words hold every one read)

struct Position {
    std::vector<Node> nodes;
    uint32_t out[4]{};       // (gl_Position's components, as the GPU gets them)
    uint32_t attribute = 0;  // (its location)
    std::vector<BankUse> banks;
    explicit operator bool() const { return !nodes.empty(); }
};
/// A texture read at the fragment's own place alone: its handle's constant buffer and byte offset (its descriptor's), and the words
/// gl_FragCoord's x and y are multiplied by
struct OwnRead { uint32_t handle_bank = 0, handle_offset = 0, bank = 0, word_x = 0, word_y = 0; };
struct Shape { Position position; std::vector<OwnRead> own; };

class Reader {
public:
    Reader(const std::vector<uint32_t>& spirv) : w(spirv.data()), n(spirv.size()) { ok = index(); }

    Position position() {
        Position p;
        if (!ok || !position_var || !walk_position()) return p;
        int32_t attribute = -1;
        std::vector<uint8_t> used(nodes.size(), 0);
        for (int i = 0; i < 4; i++) {
            if (place[(size_t)i] < 0) return p;
            used[(size_t)place[(size_t)i]] = 1;
        }
        for (size_t i = nodes.size(); i-- > 0;) {   // (a step's own are before it)
            Node& s = nodes[i];
            if (!used[i]) { s = {}; continue; }   // (no part of the position: a value stored over later, say. Its words are not asked for)
            if (s.op == Node::Add || s.op == Node::Mul) used[s.a] = used[s.b] = 1;
            if (s.op == Node::FragCoord) return p;
            if (s.op == Node::Mul && nodes[s.a].varies && nodes[s.b].varies) return p;
            if (s.op == Node::Attribute) {
                if (s.b > 2 || (attribute >= 0 && attribute != (int32_t)s.a)) return p;
                attribute = (int32_t)s.a;
            }
            if (s.op == Node::Bank) {
                auto it = std::find_if(p.banks.begin(), p.banks.end(), [&](const BankUse& u) { return u.bank == s.a; });
                if (it == p.banks.end()) it = p.banks.insert(it, {s.a, 0});
                it->words = std::max(it->words, s.b + 1);
            }
        }
        if (attribute < 0) return p;
        p.attribute = (uint32_t)attribute;
        for (int i = 0; i < 4; i++) p.out[i] = (uint32_t)place[(size_t)i];
        p.nodes = std::move(nodes);
        return p;
    }

    std::vector<OwnRead> own_reads() {
        std::vector<OwnRead> out;
        if (!ok || !fragcoord_var || textures.empty()) return out;
        std::vector<int32_t> of(def.size(), -1);   // (an id that holds texture i, or a part of it)
        for (size_t i = 0; i < textures.size(); i++) of[textures[i].first] = (int32_t)i;
        std::vector<uint8_t> state(textures.size(), 0);   // (1: read at its own pixel, 2: in another way too)
        std::vector<OwnRead> reads(textures.size());
        const std::vector<uint8_t> live = live_blocks();
        bool in = false, other = false;   // (in a block that runs; in a function the entry point may call)
        for (size_t at = first_function; at < n; at += length(at)) {
            const uint32_t op = opcode(at);
            if (op == 54) other = w[at + 2] != entry;            // OpFunction
            if (op == 248) in = other || live[w[at + 1]];        // OpLabel
            if (!in) continue;
            const char* const shape = spirv_operands::of(op);
            const bool result = shape && shape[0] == 'T';
            for (uint32_t k = result ? 3 : 1; k < length(at); k++) {
                const uint32_t id = w[at + k];
                if (id >= def.size() || of[id] < 0) continue;   // (a literal that looks like one only refuses)
                const size_t t = (size_t)of[id];
                if (k == 3 && (op == 61 || op == 100)) {   // OpLoad, OpImage
                    of[w[at + 2]] = (int32_t)t;
                    continue;
                }
                if (k == 3 && (op == 103 || op == 104 || op == 106)) continue;   // (its size and levels: no texel read)
                OwnRead r;
                if (k != 3 || !own_sample(at, op, r)) { state[t] = 2; continue; }
                OwnRead& was = reads[t];
                if (state[t] == 1 && (was.bank != r.bank || was.word_x != r.word_x || was.word_y != r.word_y)) state[t] = 2;
                if (!state[t]) state[t] = 1, was = r;
            }
        }
        // (one handle can have several variables of one name, a depth compare's beside a plain read's: every one of them, read alike)
        for (size_t i = 0; i < textures.size(); i++) {
            bool own = state[i] == 1 && handle_of_name(textures[i].second, reads[i]);
            for (size_t j = 0; j < textures.size() && own; j++)
                if (j != i && textures[j].second == textures[i].second)
                    own = state[j] == 1 && reads[j].bank == reads[i].bank && reads[j].word_x == reads[i].word_x && reads[j].word_y == reads[i].word_y;
            if (own) out.push_back(reads[i]);
        }
        return out;
    }

private:
    const uint32_t* w;
    size_t n;
    bool ok = false;
    std::vector<uint32_t> def;       // (each id's instruction, 0 none)
    std::vector<int32_t> known;      // (each id's step, -1 none, -2 not asked)
    std::vector<Node> nodes;
    std::vector<std::pair<uint32_t, uint32_t>> locations;      // (id, location)
    std::vector<std::pair<uint32_t, uint32_t>> banks;          // (a constant buffer's variable, its number)
    std::vector<std::pair<uint32_t, std::string_view>> textures;
    std::vector<std::pair<uint32_t, std::array<int32_t, 4>>> loads;       // (gl_Position as an instruction loaded it)
    uint32_t entry = 0, glsl = 0, position_var = 0, fragcoord_var = 0;
    size_t first_function = 0;
    std::array<int32_t, 4> place{-1, -1, -1, -1};

    uint32_t opcode(size_t at) const { return w[at] & 0xFFFFu; }
    uint32_t length(size_t at) const { return w[at] >> 16; }
    /// Its instruction when it is one of `op`'s with that many words or more
    const uint32_t* is(uint32_t id, uint32_t op, uint32_t words = 1) const {
        if (id >= def.size() || !def[id] || opcode(def[id]) != op || length(def[id]) < words) return nullptr;
        return w + def[id];
    }
    static uint32_t of_pair(const std::vector<std::pair<uint32_t, uint32_t>>& v, uint32_t id, uint32_t none = ~0u) {
        for (const auto& p : v)
            if (p.first == id) return p.second;
        return none;
    }
    static std::string_view text(const uint32_t* s, size_t words) {
        const char* const c = reinterpret_cast<const char*>(s);
        return {c, strnlen(c, words * 4)};
    }

    bool index() {
        if (n < 5 || w[0] != 0x07230203u || !w[3] || w[3] > (1u << 20)) return false;
        def.assign(w[3], 0), known.assign(w[3], -2);
        std::vector<std::pair<uint32_t, std::string_view>> names;
        std::vector<std::pair<uint32_t, uint32_t>> builtins;
        uint32_t entries = 0;
        for (size_t at = 5; at < n; at += length(at)) {
            const uint32_t len = length(at), op = opcode(at);
            if (!len || len > n - at) return false;
            if (const char* const s = spirv_operands::of(op)) {
                const uint32_t k = s[0] == 'T' ? 2 : s[0] == 'R' ? 1 : 0;
                if (k) {
                    if (len <= k || w[at + k] >= def.size()) return false;
                    def[w[at + k]] = (uint32_t)at;
                }
            } else {
                return false;
            }
            if (op == 15 && len > 3) entry = w[at + 2], entries++;                                   // OpEntryPoint
            else if (op == 11 && len > 2 && text(w + at + 2, len - 2) == "GLSL.std.450") glsl = w[at + 1];
            else if (op == 5 && len > 2) names.push_back({w[at + 1], text(w + at + 2, len - 2)});     // OpName
            else if (op == 71 && len == 4 && w[at + 2] == 30) locations.push_back({w[at + 1], w[at + 3]});
            else if (op == 71 && len == 4 && w[at + 2] == 11) builtins.push_back({w[at + 1], w[at + 3]});
            else if (op == 72 && len > 3 && w[at + 3] == 11) return false;   // (a block of built-ins: not the translator's)
            else if (op == 54 && !first_function) first_function = at;
        }
        if (entries != 1 || !is(entry, 54) || !first_function) return false;
        for (const auto& [id, b] : builtins) {
            const uint32_t* const v = is(id, 59, 4);
            if (!v) continue;
            if (v[3] == 1 && b == 15) fragcoord_var = id;
            if (v[3] == 3 && b == 0) position_var = id;
            else if (v[3] == 3 && b != 1 && b != 3) return false;   // (a layer or a viewport of its own; not a point's size, clip distances)
        }
        for (const auto& [id, name] : names) {
            const uint32_t* const v = is(id, 59, 4);
            if (!v) continue;
            uint32_t bank = 0;
            if (v[3] == 2 && name.size() > 1 && name[0] == 'c' && number(name.substr(1), 10, bank)) banks.push_back({id, bank});
            if (v[3] == 0) textures.push_back({id, name});
        }
        return true;
    }
    static bool number(std::string_view s, uint32_t base, uint32_t& v) {
        if (s.empty() || s.size() > 6) return false;
        v = 0;
        for (const char c : s) {
            const uint32_t digit = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : 99;
            if (digit >= base) return false;
            v = v * base + digit;
        }
        return true;
    }
    /// The handle in a texture's name (spirv_emit_context.cpp NameOf: fs_tex2_50, its constant buffer and offset). Not an array's
    static bool handle_of_name(std::string_view name, OwnRead& r) {
        constexpr std::string_view kTexture = "fs_tex";
        if (!name.starts_with(kTexture)) return false;
        name.remove_prefix(kTexture.size());
        const size_t cut = name.find('_');
        return cut != name.npos && number(name.substr(0, cut), 10, r.handle_bank) && number(name.substr(cut + 1), 16, r.handle_offset);
    }

    int32_t node(Node s) {
        if (nodes.size() >= 4096) return -1;
        nodes.push_back(s);
        return (int32_t)nodes.size() - 1;
    }
    int32_t constant(float v) { return node({.value = v}); }
    int32_t both(Node::Op op, int32_t a, int32_t b) {
        if (a < 0 || b < 0) return -1;
        const Node &x = nodes[(size_t)a], &y = nodes[(size_t)b];
        return node({op, x.varies || y.varies, (uint16_t)(std::max(x.depth, y.depth) + 1), (uint32_t)a, (uint32_t)b});
    }
    bool word32(uint32_t type) const {   // (a 32-bit float or integer)
        const uint32_t *f = is(type, 22, 3), *i = is(type, 21, 4);
        return (f && f[2] == 32) || (i && i[2] == 32);
    }
    bool float32(uint32_t type) const {
        const uint32_t* const f = is(type, 22, 3);
        return f && f[2] == 32;
    }
    bool index_value(uint32_t id, uint32_t& v) const {
        const uint32_t* const c = is(id, 43, 4);
        if (!c || !word32(c[1])) return false;
        v = c[3];
        return true;
    }
    int32_t input(uint32_t var, uint32_t component, uint32_t type) {
        if (component > 3 || !float32(type)) return -1;
        if (var == fragcoord_var) return node({Node::FragCoord, true, 0, 0, component});
        const uint32_t* const v = is(var, 59, 4);
        const uint32_t location = of_pair(locations, var);
        return v && v[3] == 1 && location != ~0u ? node({Node::Attribute, true, 0, location, component}) : -1;
    }
    int32_t load(const uint32_t* l) {   // (a 32-bit OpLoad)
        const uint32_t *chain = is(l[3], 65, 5), *v = chain ? is(chain[3], 59, 4) : nullptr;
        if (!v || !word32(l[1])) return -1;
        uint32_t first = 0, second = 0;
        if (!index_value(chain[4], first)) return -1;
        if (v[3] == 1) return (chain[0] >> 16) == 5 ? input(chain[3], first, l[1]) : -1;
        const uint32_t bank = of_pair(banks, chain[3]);
        if (bank == ~0u || (chain[0] >> 16) != 6 || first != 0 || !index_value(chain[5], second) || second >= 4096) return -1;
        // (an array of 32-bit words in the block's one member: the word's number is its index)
        const uint32_t *ptr = is(v[1], 32, 4), *block = ptr ? is(ptr[3], 30, 3) : nullptr, *array = block ? is(block[2], 28, 4) : nullptr;
        return array && word32(array[2]) ? node({Node::Bank, false, 0, bank, second}) : -1;
    }
    /// The step that gives a 32-bit value, -1 for one of another form
    int32_t value(uint32_t id, int deep = 0) {
        if (id >= known.size() || !def[id] || deep > 200) return -1;
        if (known[id] != -2) return known[id];
        known[id] = -1;
        const uint32_t* const i = w + def[id];
        const uint32_t op = i[0] & 0xFFFFu, len = i[0] >> 16;
        const auto arg = [&](uint32_t k) { return value(i[k], deep + 1); };
        int32_t v = -1;
        if (len < 3 || !word32(i[1])) return -1;
        const bool f = float32(i[1]);
        if (op == 43 && len == 4) {   // OpConstant
            float c;
            std::memcpy(&c, i + 3, 4);
            v = constant(c);
        } else if (op == 46) {
            v = constant(0);
        } else if (op == 61 && len > 3) {
            v = load(i);
        } else if ((op == 124 || op == 83) && len == 4) {   // OpBitcast, OpCopyObject
            v = arg(3);
        } else if (op == 81 && len == 5) {   // OpCompositeExtract
            v = component(i[3], i[4], deep + 1);
        } else if (f && op == 127 && len == 4) {   // OpFNegate
            v = both(Node::Mul, constant(-1), arg(3));
        } else if (f && len == 5 && op == 129) {
            v = both(Node::Add, arg(3), arg(4));
        } else if (f && len == 5 && op == 131) {   // OpFSub
            const int32_t a = arg(3);
            v = both(Node::Add, a, both(Node::Mul, constant(-1), arg(4)));
        } else if (f && len == 5 && op == 133) {
            v = both(Node::Mul, arg(3), arg(4));
        } else if (f && op == 12 && len == 8 && glsl && i[3] == glsl && i[4] == 50) {   // Fma
            const int32_t m = both(Node::Mul, arg(5), arg(6));
            v = both(Node::Add, m, arg(7));
        }
        return known[id] = v;
    }
    /// A component of a vector
    int32_t component(uint32_t id, uint32_t c, int deep = 0) {
        if (deep > 200 || c > 3) return -1;
        for (const auto& l : loads)
            if (l.first == id) return l.second[c];
        if (const uint32_t* const i = is(id, 80, 4); i || (is(id, 44, 4))) {   // OpCompositeConstruct, OpConstantComposite
            const uint32_t *k = i ? i : is(id, 44, 4), *type = is(k[1], 23, 4);
            return type && (k[0] >> 16) == 3 + type[3] && c < type[3] ? value(k[3 + c], deep + 1) : -1;
        }
        if (const uint32_t* const i = is(id, 82, 6)) return i[5] == c ? value(i[3], deep + 1) : component(i[4], c, deep + 1);
        if (const uint32_t* const i = is(id, 61, 4)) {
            const uint32_t *v = is(i[3], 59, 4), *type = is(i[1], 23, 4);
            return v && type && v[3] == 1 && c < type[3] ? input(i[3], c, type[2]) : -1;
        }
        return -1;
    }

    /// gl_Position's component behind a pointer: 0 to 3, 4 for all of it, -1 for another pointer, -2 for a component not known
    int32_t position_part(uint32_t pointer) const {
        if (pointer == position_var) return 4;
        const uint32_t* c = is(pointer, 65, 4);
        if (!c) c = is(pointer, 66, 4);
        if (!c || c[3] != position_var) return -1;
        uint32_t v = 0;
        return (c[0] >> 16) == 5 && index_value(c[4], v) && v < 4 ? (int32_t)v : -2;
    }
    size_t block(uint32_t label) const { return is(label, 248) ? def[label] : 0; }
    /// The blocks every run of the vertex stage goes through, in order: what each store leaves in gl_Position at the end
    bool walk_position() {
        size_t stores = 0, walked = 0, returns = 0;
        bool own = false;
        for (size_t at = first_function; at < n; at += length(at)) {
            const uint32_t op = opcode(at), len = length(at);
            if (op == 54) own = w[at + 2] == entry;
            if (own && (op == 253 || op == 254)) returns++;
            if (op == 62 && len > 2 && position_part(w[at + 1]) != -1) stores++;
            if (op == 57 || op == 63 || op == 64)   // (a call or a copy with a pointer to it)
                for (uint32_t k = 1; k < len; k++)
                    if (position_part(w[at + k]) != -1) return false;
        }
        if (returns != 1) return false;
        size_t at = def[entry];
        while (at < n && opcode(at) != 248) at += length(at);
        std::vector<uint8_t> seen(def.size(), 0);
        uint32_t merge = 0;
        for (; at < n;) {
            const uint32_t op = opcode(at), len = length(at);
            uint32_t next = 0;
            if (op == 248) {
                if (seen[w[at + 1]]++) return false;
                merge = 0;
            } else if (op == 62 && len > 2) {
                const int32_t part = position_part(w[at + 1]);
                if (part == -2) return false;
                if (part == 4)
                    for (uint32_t c = 0; c < 4; c++) place[c] = component(w[at + 2], c);
                else if (part >= 0) place[(size_t)part] = value(w[at + 2]);
                walked += part != -1;
            } else if (op == 61 && len > 3) {
                const int32_t part = position_part(w[at + 3]);
                if (part == 4) {
                    loads.push_back({w[at + 2], place});
                } else if (part != -1) {
                    known[w[at + 2]] = part >= 0 ? place[(size_t)part] : -1;
                }
            } else if ((op == 246 || op == 247) && len > 1) {   // OpLoopMerge, OpSelectionMerge
                merge = w[at + 1];
                if (op == 246) next = merge;
            } else if (op == 249 && len > 1) {
                next = w[at + 1];
            } else if (op == 250 && len > 3) {
                next = is(w[at + 1], 41) ? w[at + 2] : is(w[at + 1], 42) ? w[at + 3] : merge;
                if (!next) return false;
            } else if (op == 251) {
                if (!(next = merge)) return false;
            } else if (op == 253) {
                return walked == stores;
            } else if (op == 56) {
                return false;
            }
            if (!next) { at += len; continue; }
            if (!(at = block(next))) return false;
        }
        return false;
    }

    /// The entry point's blocks a run can reach: a branch on a constant is taken as it is written
    std::vector<uint8_t> live_blocks() const {
        std::vector<uint8_t> live(def.size(), 0);
        std::vector<uint32_t> todo;
        const auto reach = [&](uint32_t label) {
            if (block(label) && !live[label]) live[label] = 1, todo.push_back(label);
        };
        size_t at = def[entry];
        while (at < n && opcode(at) != 248) at += length(at);
        if (at < n) reach(w[at + 1]);
        while (!todo.empty()) {
            at = block(todo.back()), todo.pop_back();
            for (at += length(at); at < n && opcode(at) != 248 && opcode(at) != 56; at += length(at)) {
                const uint32_t op = opcode(at), len = length(at);
                if (op == 249 && len > 1) reach(w[at + 1]);
                if (op == 250 && len > 3) {
                    if (!is(w[at + 1], 42)) reach(w[at + 2]);
                    if (!is(w[at + 1], 41)) reach(w[at + 3]);
                }
                if (op == 251)   // (OpSwitch: its literals are read as labels too, which only keeps more)
                    for (uint32_t k = 2; k < len; k++) reach(w[at + k]);
            }
        }
        return live;
    }
    /// A plain sample of one level at gl_FragCoord.xy times two words of one constant buffer
    bool own_sample(size_t at, uint32_t op, OwnRead& r) {
        const uint32_t len = length(at);
        if (!(op == 87 && len == 5) && !(op == 88 && len == 7 && w[at + 5] == 2)) return false;   // (OpImageSample*Lod)
        const uint32_t *c = is(w[at + 4], 80, 5), *type = c ? is(c[1], 23, 4) : nullptr;
        if (!type || type[3] != 2) return false;
        uint32_t bank[2], word[2];
        for (uint32_t k = 0; k < 2; k++) {
            const int32_t v = component(w[at + 4], k);
            if (v < 0 || nodes[(size_t)v].op != Node::Mul) return false;
            const Node *a = &nodes[nodes[(size_t)v].a], *b = &nodes[nodes[(size_t)v].b];
            if (a->op != Node::FragCoord) std::swap(a, b);
            if (a->op != Node::FragCoord || a->b != k || b->op != Node::Bank) return false;
            bank[k] = b->a, word[k] = b->b;
        }
        if (bank[0] != bank[1]) return false;
        r.bank = bank[0], r.word_x = word[0], r.word_y = word[1];
        return true;
    }
};

inline Shape shape_of(const std::vector<uint32_t>& vertex, const std::vector<uint32_t>& fragment) {
    Shape s;
    s.own = Reader(fragment).own_reads();
    if (!s.own.empty()) s.position = Reader(vertex).position();
    return s;
}

} // namespace lsvk::draw_shape
