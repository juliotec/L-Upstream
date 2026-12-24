// (longshot, issue 2999) The slowest recording of a GPU pass timing report (vk_gprof.cpp, RX_VK_PASS_TIMING): what it spent its
// time on, against the usual (median) time of the same spans in the report's 600 presents. The report's means hide a game that
// runs well but for a burst of slow frames, and those have causes that look the same in a mean:
//  - a few spans long, the others at their usual time: the GPU stopped inside them (their own work, or the driver or another
//    program had the GPU);
//  - every span longer by about the same factor: the GPU itself ran slower (its clocks).
// Kept apart so the arithmetic is checked without a GPU (gpu/vk/tests/perf/pass_timing_slowest.cpp).
#pragma once

#include <algorithm>
#include <cstddef>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

namespace mkwvk::gprof_slowest {

/// A span is long at this many times its usual time, and this much over it (a barrier of 1 us that took 5 is not)
inline constexpr double kLongTimes = 3, kLongNs = 1e6;

struct Line {
    std::string label;
    double ns = 0, usual_ns = 0;
};
struct Report {
    double ns = 0;                          // (the recording, its first timestamp to its last; 0: none was timed)
    double long_ns = 0, long_usual_ns = 0;  // (its long spans)
    double rest_ns = 0, rest_usual_ns = 0;  // (all its others)
    size_t spans = 0;
    std::vector<Line> longs;                // (the furthest over their usual time first)
};

class Slowest {
    using Times = std::pair<const std::string, std::vector<float>>;   // (a label and each of its spans, ns)

public:
    /// A span of the recording being read
    void span(const std::string& label, double ns) {
        Times& t = *times_.try_emplace(label).first;
        t.second.push_back((float)ns);
        now_.emplace_back(&t, ns);
    }
    /// That recording's end, and what it took in all (0: it had no time of its own)
    void recording(double ns) {
        if (ns > ns_) ns_ = ns, slowest_.swap(now_);
        now_.clear();
    }
    /// The slowest recording since the last report; the next one starts from nothing
    Report report() {
        Report r;
        r.ns = ns_, r.spans = slowest_.size();
        std::unordered_map<const Times*, double> usual;
        for (const auto& [t, ns] : slowest_) {
            const auto [it, first] = usual.try_emplace(t, 0.0);
            if (first) it->second = median(t->second);
            const double u = it->second;
            if (ns >= kLongTimes * u && ns - u >= kLongNs) {
                r.long_ns += ns, r.long_usual_ns += u;
                r.longs.push_back({t->first, ns, u});
            } else {
                r.rest_ns += ns, r.rest_usual_ns += u;
            }
        }
        std::sort(r.longs.begin(), r.longs.end(),
                  [](const Line& a, const Line& b) { return a.ns - a.usual_ns > b.ns - b.usual_ns; });
        times_.clear(), slowest_.clear(), now_.clear();
        ns_ = 0;
        return r;
    }

private:
    static double median(std::vector<float>& v) {
        if (v.empty()) return 0;
        const auto mid = v.begin() + (std::ptrdiff_t)((v.size() - 1) / 2);
        std::nth_element(v.begin(), mid, v.end());
        return *mid;
    }
    std::unordered_map<std::string, std::vector<float>> times_;       // (its entries stay where they are until it is cleared)
    std::vector<std::pair<Times*, double>> now_, slowest_;
    double ns_ = 0;
};

} // namespace mkwvk::gprof_slowest
