// (longshot, issues 3587, 3622, 3642, 3906, 4181, 4483) What each recording sent to the GPU holds, kept on the CPU alone, so a lost
// device's or a hung GPU's log names the work the GPU stopped in with no switch set. RX_VK_CHECKPOINTS names the very draw, but it
// marks every draw on the GPU: it is off for players, and their logs gave a submission's number and nothing of what it drew.
//
// The replay notes each draw, dispatch and copy where the checkpoints' marker goes (op, vk_draw.cpp), and at each recording's
// submit where its own begin and end (part). The recordings' timeline (vk_replay.cpp rec_timeline) counts the recordings the GPU
// finished, so the first one past that count is the one it was on. It is a recording's precision, not a draw's: a few hundred
// draws. Several reports of one hang are read together: the program in all of them.
//
// The writers take turns (the replay's lock); a note another thread made at the same moment could be lost, and only a name is
// then missing. Any thread reads and none waits: a report made while the replay goes on may miss or misread the newest entries.
// The log's lines begin "vk: GPU work:", not "vk: device lost:", which makes the host write a crash record
// (host/hos_report_prefixes.h): the GPU hang watch says them of a stall too, and a stall can pass.
// Standard library only: gpu/vk/tests/fatal/work_trail.cpp
#pragma once
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <string>
#include <utility>
#include <vector>

namespace mkwvk::work_trail {

constexpr uint32_t kOps = 1u << 15;     // (~8 frames of a heavy area's draws; at most 3 or 4 are ever on their way)
constexpr uint32_t kParts = 1u << 8;    // (more than the recordings' slots, so every unfinished one is here)
constexpr uint32_t kSaid = 4;           // (the unfinished recordings said, those with nothing in them aside)
constexpr size_t kLine = 500;           // (a list's line at most: the log cuts one at 1023 characters)
constexpr int kLines = 4;               // (a list's lines at most)

struct Op {
    std::atomic<uint64_t> key{0};
    std::atomic<char> kind{0};
};
struct Part {
    std::atomic<uint64_t> seq{0}, submission{0}, frame{0}, dlss_job{0};
    std::atomic<uint32_t> first{0}, end{0};   // (its ops: [first, end) of the count, which wraps)
    std::atomic<bool> tail{false};
};
/// The run's first native task or mesh draw of a kind: noted as it is drawn, its recording and frame at that recording's submit
struct FirstMesh {
    std::atomic<bool> drawn{false};
    std::atomic<uint64_t> seq{0}, frame{0};
};

struct Trail {
    Op ops[kOps];
    Part parts[kParts];
    FirstMesh first_mesh[2];             // (direct, indirect)
    std::atomic<uint32_t> n{0};          // (the ops noted)
    std::atomic<uint32_t> part_from{0};  // (where the recording being made begins)
    std::atomic<uint64_t> last{0};       // (the newest recording noted)
    std::atomic<uint64_t> dlss_job{0};   // (the newest job of async DLSS a recording waits for; 0: none ever did)
    std::atomic<uint64_t> seen{0}, dlss_seen{0};   // (the GPU's count and async DLSS's, as the hang watch last read them)
    std::atomic<bool> stuck{false};      // (the GPU's count was the same a read before, with work after it)

    /// A draw, dispatch or copy recorded: vk_draw.cpp's checkpoint kinds and keys
    void op(uint64_t key, char kind) {
        const uint32_t i = n.load(std::memory_order_relaxed);
        Op& o = ops[i & (kOps - 1)];
        o.key.store(key, std::memory_order_relaxed);
        o.kind.store(kind, std::memory_order_relaxed);
        n.store(i + 1, std::memory_order_release);   // (no locked add: the writers take turns, and this runs at every draw)
    }
    /// A task or mesh draw recorded for the GPU's own mesh shaders (the compute path's are not): only the first of its kind is kept
    void mesh(bool indirect) {
        std::atomic<bool>& drawn = first_mesh[indirect].drawn;
        if (!drawn.load(std::memory_order_relaxed)) drawn.store(true, std::memory_order_relaxed);
    }
    /// Recording seq is submitted: the ops since the one before are its own. job: the async DLSS job it waits for on the GPU (0:
    /// none), tail: it is part of a frame's end held back for that job (vk_replay.cpp frame_tail)
    void part(uint64_t seq, uint64_t submission, uint64_t frame, uint64_t job, bool tail) {
        const uint32_t end = n.load(std::memory_order_relaxed);
        Part& p = parts[seq & (kParts - 1)];
        p.seq.store(0, std::memory_order_release);
        p.submission.store(submission, std::memory_order_relaxed);
        p.frame.store(frame, std::memory_order_relaxed);
        p.dlss_job.store(job, std::memory_order_relaxed);
        p.tail.store(tail, std::memory_order_relaxed);
        p.first.store(part_from.load(std::memory_order_relaxed), std::memory_order_relaxed);
        p.end.store(end, std::memory_order_relaxed);
        p.seq.store(seq, std::memory_order_release);
        part_from.store(end, std::memory_order_relaxed);
        for (FirstMesh& m : first_mesh)
            if (m.drawn.load(std::memory_order_relaxed) && !m.seq.load(std::memory_order_relaxed))
                m.frame.store(frame, std::memory_order_relaxed), m.seq.store(seq, std::memory_order_release);
        if (job) dlss_job.store(job, std::memory_order_release);
        last.store(seq, std::memory_order_release);
    }
    /// The GPU's count, read by the hang watch once a second while the device is well. A count past what was sent is a lost
    /// device's (some drivers signal everything then) and is not taken
    void saw(uint64_t done) {
        const uint64_t sent = last.load(std::memory_order_acquire);
        if (done > sent) return;
        stuck.store(done < sent && done == seen.load(std::memory_order_relaxed), std::memory_order_relaxed);
        seen.store(done, std::memory_order_relaxed);
    }
};
inline Trail trail;

/// What the report goes by: the recordings the GPU finished, and whether that is where it stopped
struct Reached {
    uint64_t done = 0;
    bool sure = false;
};
/// now: the count as the driver answers it (ok: it answered). A device that is not lost is believed. A lost one's count is taken where it
/// lies between what was seen and what was sent; everything sent finished, or less than was seen, is no true answer, and the hang
/// watch's count stands instead: sure when the GPU had stood still by then (a hang), not when the loss came between two reads (a fault)
inline Reached reached(const Trail& t, bool lost, bool ok, uint64_t now) {
    const uint64_t seen = t.seen.load(std::memory_order_relaxed), sent = t.last.load(std::memory_order_acquire);
    if (ok && now >= seen && (now < sent || (!lost && now == sent))) return {now, true};
    return {seen, t.stuck.load(std::memory_order_relaxed) && seen < sent};
}

/// `items` in order as lines of at most kLine characters, each with its count ("x12"); past kLines lines, how many are left
inline void list(std::vector<std::string>& out, const char* head, const std::vector<std::pair<std::string, uint32_t>>& items) {
    std::string line;
    int lines = 0;
    for (size_t i = 0; i < items.size(); i++) {
        std::string s = items[i].first;
        if (items[i].second > 1) s += " x" + std::to_string(items[i].second);
        if (!line.empty() && line.size() + s.size() + 2 > kLine) {
            out.push_back(std::string(head) + line);
            line.clear();
            if (++lines == kLines) {
                out.push_back(std::string(head) + "and " + std::to_string(items.size() - i) + " more");
                return;
            }
        }
        line += (line.empty() ? "" : ", ") + s;
    }
    if (!line.empty()) out.push_back(std::string(head) + line);
}

/// The report's lines. lost: the device is lost (else the GPU only stands still); ok, now: the recordings' count as the driver answers
/// it; batched: several recordings go out in one submit, and the count moves at its end alone. name(kind, key): how work that is
/// neither a draw nor a dispatch is called
template <class Name>
std::vector<std::string> report(const Trail& t, bool lost, bool ok, uint64_t now, bool batched, Name&& name) {
    std::vector<std::string> out;
    const uint64_t sent = t.last.load(std::memory_order_acquire);
    if (!sent) return out;
    const Reached r = reached(t, lost, ok, now);
    char s[480];
    if (!r.sure) {
        std::snprintf(s, sizeof s, "vk: GPU work: the recording the GPU was on is not known: %llu of %llu were finished when last read, up to a "
                      "second before, and it had not stood still", (unsigned long long)r.done, (unsigned long long)sent);
        out.push_back(s);
        return out;
    }
    if (r.done >= sent) {
        std::snprintf(s, sizeof s, "vk: GPU work: all %llu recordings are finished: what is left was sent outside them (a frame's copy to the "
                      "window, a memory bind)", (unsigned long long)sent);
        out.push_back(s);
        return out;
    }
    std::snprintf(s, sizeof s, "vk: GPU work: the GPU finished recording %llu of %llu and stopped in the next%s, or in a frame's copy to the "
                  "window sent between them", (unsigned long long)r.done, (unsigned long long)sent,
                  batched ? " or one sent with it (batched submits)" : "");
    out.push_back(s);
    bool listed = false;   // (the stopped recording's work listed: the ones after it by their counts alone)
    // (the game's first submissions of a frame hold no work, six or so in a row: one line for a run of them, or they would be all it says)
    uint64_t empty_from = 0;
    const auto empties = [&](uint64_t to) {
        if (!empty_from) return;
        if (empty_from == to) std::snprintf(s, sizeof s, "vk:   recording %llu: no draw or dispatch", (unsigned long long)to);
        else std::snprintf(s, sizeof s, "vk:   recordings %llu to %llu: no draw or dispatch", (unsigned long long)empty_from,
                           (unsigned long long)to);
        out.push_back(s);
        empty_from = 0;
    };
    uint32_t said = 0;
    for (uint64_t seq = r.done + 1; seq <= sent && seq <= r.done + kParts && said < kSaid; seq++) {
        const Part& p = t.parts[seq & (kParts - 1)];
        const uint32_t first = p.first.load(std::memory_order_relaxed), end = p.end.load(std::memory_order_relaxed);
        if (p.seq.load(std::memory_order_acquire) != seq || t.n.load(std::memory_order_acquire) - first > kOps) {
            empties(seq - 1);
            std::snprintf(s, sizeof s, "vk:   recording %llu: its work is no longer kept", (unsigned long long)seq);
            out.push_back(s);
            said++;
            continue;
        }
        const uint64_t job = p.dlss_job.load(std::memory_order_relaxed);
        const bool tail = p.tail.load(std::memory_order_relaxed);
        if (first == end && !job && !tail) {
            if (!empty_from) empty_from = seq;
            continue;
        }
        empties(seq - 1);
        said++;
        uint32_t draws = 0, dispatches = 0, others = 0;
        std::vector<std::pair<std::string, uint32_t>> work, programs;   // (all but the draws, in order; the draws, by program)
        std::vector<std::pair<uint64_t, uint32_t>> drawn;
        for (uint32_t i = first; i != end; i++) {
            const Op& o = t.ops[i & (kOps - 1)];
            const uint64_t key = o.key.load(std::memory_order_relaxed);
            const char kind = o.kind.load(std::memory_order_relaxed);
            if (kind == 'd') {
                draws++;
                const auto it = std::find_if(drawn.begin(), drawn.end(), [&](const auto& d) { return d.first == key; });
                if (it == drawn.end()) drawn.emplace_back(key, 1);
                else it->second++;
                continue;
            }
            std::string what;
            if (kind == 'c' || kind == 'i') {
                dispatches++;
                std::snprintf(s, sizeof s, "%016llx%s", (unsigned long long)key, kind == 'i' ? " (indirect)" : "");
                what = s;
            } else {
                others++;
                what = name(kind, key);
            }
            if (!work.empty() && work.back().first == what) work.back().second++;
            else work.emplace_back(std::move(what), 1);
        }
        char dlss[160] = "";
        if (job) std::snprintf(dlss, sizeof dlss, "; it waits for async DLSS job %llu (%llu done when last read)", (unsigned long long)job,
                               (unsigned long long)t.dlss_seen.load(std::memory_order_relaxed));
        std::snprintf(s, sizeof s, "vk:   recording %llu (submission %llu, frame %llu): %u draws of %u programs, %u dispatches, %u other%s%s",
                      (unsigned long long)seq, (unsigned long long)p.submission.load(std::memory_order_relaxed),
                      (unsigned long long)p.frame.load(std::memory_order_relaxed), draws, (unsigned)drawn.size(), dispatches, others, dlss,
                      tail ? "; held back for DLSS, so the ones after it may have run first" : "");
        out.push_back(s);
        if (listed) continue;
        listed = !tail && first != end;   // (behind a held one the GPU may have stopped in the first that went past it: that one's work too)
        for (const auto& [key, count] : drawn) {
            std::snprintf(s, sizeof s, "%016llx", (unsigned long long)key);
            programs.emplace_back(s, count);
        }
        list(out, "vk:     drew: ", programs);
        list(out, "vk:     dispatches and other work, in order: ", work);
    }
    empties(std::min<uint64_t>(sent, r.done + kParts));
    return out;
}

/// Whether the GPU ever finished a native mesh draw in this run, as one line ("" before the first recording). After a GPU timeout or
/// a hibernation AMD's Windows driver can fail them in every new process until the PC restarts, while ordinary draws work (issues
/// 3582, 3978, 4104). Direct and indirect apart: in 3978's test the direct one finished having drawn nothing, and the next,
/// indirect one lost the device. So a loss within a few frames of the first ones, on every start, reads like that
/// state, one thousands of frames after them does not. lost, ok, now: as report()
inline std::string mesh_line(const Trail& t, bool lost, bool ok, uint64_t now) {
    const uint64_t sent = t.last.load(std::memory_order_acquire);
    if (!sent) return "";
    const uint64_t newest = t.parts[sent & (kParts - 1)].frame.load(std::memory_order_relaxed);
    const Reached r = reached(t, lost, ok, now);
    std::string line = "vk: GPU work: native mesh draws: ";
    for (int i = 0; i < 2; i++) {
        const char* kind = i ? "indirect" : "direct";
        const uint64_t seq = t.first_mesh[i].seq.load(std::memory_order_acquire), frame = t.first_mesh[i].frame.load(std::memory_order_relaxed);
        char s[240];
        if (!seq) std::snprintf(s, sizeof s, "no %s one recorded", kind);
        else
            std::snprintf(s, sizeof s, "the first %s one is in recording %llu (frame %llu, %llu before the newest), %s", kind,
                          (unsigned long long)seq, (unsigned long long)frame, (unsigned long long)(newest > frame ? newest - frame : 0),
                          r.done >= seq ? "finished" : r.sure ? "not finished" : "not finished when last read, up to a second before");
        line += (i ? "; " : "") + std::string(s);
    }
    return line;
}

}   // namespace mkwvk::work_trail
