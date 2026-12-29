// A draw's program bound a stage at a time (nvnCommandBufferBindProgram with one stage's bit): some engines keep a program a
// stage, bind a vertex one and a fragment one for a draw, and expect both to stand while a compute program is bound and run.
// NvnState keeps what each stage has (SplitProgram), and a draw or a dispatch takes its program from there (use). The stages of
// a draw joined are a program of their own to the renderer: the parts' stages after one another, with a serial that stands for
// those parts and for the stages taken from each (joined_programs), so everything kept by a program's serial works on it as it
// is. A part may have more stages than the draw takes from it (a vertex and a fragment program bound together, then another
// vertex one over it): only the stages it is bound at are read of its code (stage_taken).
// A game that binds whole programs never turns this on: its binds and draws are as they were.
#pragma once
#include <algorithm>
#include <array>
#include <cstdint>
#include <mutex>
#include <unordered_map>
#include <vector>

#include "../render/rx_nvn.h"

namespace lsvk {

inline constexpr int kSplitStages = 8, kSplitCompute = 5;   // (the bits of a bind's stages: vk_state.h's kNvnStages)
inline constexpr uint32_t kSplitVertexPipe = 0x1f;          // (vertex, fragment, geometry, both tessellation stages)
inline constexpr uint32_t kSplitMeshStage = 7, kSplitGraphics = 0xff & ~(1u << kSplitCompute);
inline constexpr uint64_t kJoinedSerial = 1ull << 63;       // (set in a joined program's serial, and in no other's)

/// A program and the stages (a bind's bits) a draw takes from it
struct JoinedPart {
    nvn_prog prog;
    uint32_t stages = 0;
};

/// Whether a part taken at `stages` gives the draw its code of this stage. A mesh program's output map (header_only: a header with
/// no code) goes with its mesh stage
inline bool stage_taken(int stage, bool header_only, uint32_t stages) {
    return stages >> (header_only ? (int)kSplitMeshStage : stage & 31) & 1;
}
/// `from`, a part's code, added to `v`: the stages the draw takes
template <class Codes>
void add_taken(Codes& v, const Codes& from, uint32_t stages) {
    for (const auto& c : from)
        if (stage_taken(c->stage, c->header_only, stages)) v.push_back(c);
}

/// The joined programs by their parts, and the parts by the joined program's serial
class JoinedPrograms {
    using Key = std::array<std::array<uint64_t, 2>, kSplitStages>;   // (each part's serial and the stages taken from it)

public:
    /// `parts` joined (n: one or more, each program once), the same serial for the same parts taken at the same stages. The sd are
    /// every stage of the parts, the ones not taken too: they name the program, its code is read by part
    nvn_prog join(const JoinedPart* parts, int n) {
        nvn_prog out{};
        Key of{};
        out.magic = parts[0].prog.magic;
        for (int i = 0; i < n; i++) {
            const nvn_prog& p = parts[i].prog;
            of[i] = {p.serial, parts[i].stages};
            for (uint32_t k = 0; k < p.nstage && k < 6 && out.nstage < 6; k++) out.sd[out.nstage++] = p.sd[k];
        }
        std::lock_guard lk(mu);
        auto [it, fresh] = by_parts.try_emplace(of, 0);
        if (fresh) {
            it->second = kJoinedSerial | ++last;
            auto& p = by_serial[it->second];
            for (int i = 0; i < n; i++) p.push_back(parts[i]), by_part[of[i][0]].push_back(it->second);
        }
        out.serial = it->second;
        return out;
    }
    /// A joined program's parts (none: a program of the game's own)
    std::vector<JoinedPart> parts(uint64_t serial) {
        if (!(serial & kJoinedSerial)) return {};
        std::lock_guard lk(mu);
        const auto it = by_serial.find(serial);
        return it == by_serial.end() ? std::vector<JoinedPart>{} : it->second;
    }
    /// The joined programs with this part
    std::vector<uint64_t> with(uint64_t part) {
        std::lock_guard lk(mu);
        const auto it = by_part.find(part);
        return it == by_part.end() ? std::vector<uint64_t>{} : it->second;
    }
    /// What `part` was joined into is forgotten: the game let it go, and no recording has it any more (its serial is never given
    /// out again). Until then they stay known, and are drawn with the parts' code kept for those recordings (program_keep)
    void forget(uint64_t part) {
        std::lock_guard lk(mu);
        const auto it = by_part.find(part);
        if (it == by_part.end()) return;
        const std::vector<uint64_t> gone = std::move(it->second);
        by_part.erase(it);
        for (const uint64_t serial : gone) {
            const auto j = by_serial.find(serial);
            if (j == by_serial.end()) continue;
            Key of{};
            for (size_t i = 0; i < j->second.size(); i++) {
                of[i] = {j->second[i].prog.serial, j->second[i].stages};
                if (const auto k = by_part.find(of[i][0]); k != by_part.end()) std::erase(k->second, serial);
            }
            by_parts.erase(of), by_serial.erase(j);
        }
    }

private:
    struct Hash {
        size_t operator()(const Key& a) const {
            uint64_t h = 0;
            for (const auto& part : a)
                for (const uint64_t v : part) h = (h ^ v) * 0x9E3779B97F4A7C15ull, h ^= h >> 32;
            return (size_t)h;
        }
    };
    std::mutex mu;
    std::unordered_map<Key, uint64_t, Hash> by_parts;
    std::unordered_map<uint64_t, std::vector<JoinedPart>> by_serial;
    std::unordered_map<uint64_t, std::vector<uint64_t>> by_part;
    uint64_t last = 0;
};
inline JoinedPrograms joined_programs;

/// What each stage has bound, once a game has bound a graphics stage alone
struct SplitProgram {
    nvn_prog part[kSplitStages]{};   // (by stage; a program bound at several is at each of them. serial 0: nothing)
    uint32_t at[kSplitStages]{};     // (the stages of the bind that put it there)
    nvn_prog graphics{};             // the graphics stages joined, while `joined` stands
    uint32_t on = 0, joined = 0;
    int32_t whole = 0, pad = 0;      // (not on: the stages the state's program was bound at)

    /// Whether a bind of these stages is one of a graphics stage alone
    static bool alone(int32_t stages) {
        const uint32_t s = (uint32_t)stages & ~(1u << kSplitCompute);
        return s && s < 1u << kSplitStages && !(s & (s - 1)) && (uint32_t)stages == s;
    }
    /// `prog` (null: nothing) bound at `stages`. All five of the vertex pipeline's: every graphics stage, a mesh pipeline's too
    void bind(const nvn_prog* prog, int32_t stages) {
        uint32_t of = (uint32_t)stages;
        if ((of & kSplitVertexPipe) == kSplitVertexPipe) of |= kSplitGraphics;
        const bool some = prog && prog->nstage;
        for (int i = 0; i < kSplitStages; i++) {
            if (!(of >> i & 1)) continue;
            part[i] = some ? *prog : nvn_prog{};
            at[i] = some ? of & kSplitGraphics : 0;
            if (i != kSplitCompute) joined = 0;
        }
    }
    /// The program a dispatch (compute) or a draw is made with; serial 0: none
    const nvn_prog& use(bool compute) {
        if (compute) return part[kSplitCompute];
        if (joined) return graphics;
        JoinedPart have[kSplitStages];   // (each program once, in the order of its first stage)
        int n = 0;
        for (int i = 0; i < kSplitStages; i++) {
            if (i == kSplitCompute || !part[i].serial) continue;
            int k = 0;
            while (k < n && have[k].prog.serial != part[i].serial) k++;
            if (k == n) have[n++].prog = part[i];
            have[k].stages |= 1u << i;
        }
        graphics = n == 0 ? nvn_prog{} : n == 1 && all_of(have[0]) ? have[0].prog : joined_programs.join(have, n);
        joined = 1;
        return graphics;
    }
    /// Whether a draw surely takes all this program has, so it is drawn as itself: bound at every graphics stage, or a program
    /// of one stage with none of its bind's stages taken since
    bool all_of(const JoinedPart& p) const {
        if (p.stages == kSplitGraphics) return true;
        if (p.prog.nstage != 1) return false;
        for (int i = 0; i < kSplitStages; i++)
            if (p.stages >> i & 1 && at[i] != p.stages) return false;
        return true;
    }
    bool has(uint64_t serial) const {
        return on && std::any_of(part, part + kSplitStages, [serial](const nvn_prog& p) { return p.serial == serial; });
    }
};

} // namespace lsvk
