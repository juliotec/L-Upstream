// The present pacer without frame generation (present_pace.h) on made-up frames: the game held to its cap goes out within a
// millisecond of the period, a late frame moves the line, a game that cannot hold its cap stops it, a new cap lets it go;
// and the wiring: the presenter waits after the copy's fence, the host steps the game by its display queue (HOS_STEP_SHOWN).
#include "check.h"
#include "source_text.h"
#include "gpu/vk/present_pace.h"
using namespace mkwvk::present_pace;


constexpr int64_t kMs = 1000000, kUs = 1000;
constexpr int64_t kP60 = 1000000000 / 60;

// A jitter in [0, most], the same on every run
static uint32_t seed = 12345;
static int64_t jitter(int64_t most) {
    seed = seed * 1664525u + 1013904223u;
    return (int64_t)((seed >> 8) % (uint32_t)(most + 1));
}

struct Seen {
    int64_t least_wait = INT64_MAX, most_gap = 0, least_gap = INT64_MAX, last = 0, game_at = 0, at = 0;
    int gaps = 0, even = 0;   // (settled intervals, and those within 0.75 ms of the period)
};

// The game held to the cap at its acquire (a line `period` apart): its thread presents 0 to 1 ms after the acquire, the
// frame ready 3 to 3 + `spread` ms after that. `held`: a frame is never ready before the present before has gone out
// (the render thread's next hand-over waits for the presenter), as in the game
static Seen steady(Line& l, int64_t period, int64_t spread, int frames, int64_t& t0, bool held = false) {
    Seen s;
    for (int i = 0; i < frames; i++) {
        t0 += period;
        s.game_at = t0 + jitter(1 * kMs);
        int64_t now = s.game_at + 3 * kMs + jitter(spread);
        if (held && s.at) now = std::max(now, s.at + 300 * kUs);
        const int64_t at = due(l, now, s.game_at, 0, period);
        CHECK(at >= now);
        if (i >= frames / 2) {   // (settled)
            s.least_wait = std::min(s.least_wait, at - now);
            if (s.last) {
                s.most_gap = std::max(s.most_gap, at - s.last), s.least_gap = std::min(s.least_gap, at - s.last);
                s.gaps++, s.even += std::llabs(at - s.last - period) <= 750 * kUs;
            }
        }
        s.last = s.at = at;
    }
    return s;
}

TEST_CASE("the present pacer on made-up frames") {
    {   // (uncapped: at once, nothing counted)
        Line l;
        CHECK((due(l, 5 * kMs, 4 * kMs, 0, 0) == 5 * kMs && due(l, 6 * kMs, 5 * kMs, 0, 0) == 6 * kMs && l.paced == 0));
    }
    for (const bool held : {false, true}) {
        Line l;
        int64_t t0 = 0;
        const Seen s = steady(l, kP60, 6 * kMs, 4000, t0, held);
        CHECK((s.least_gap >= kP60 - kEarlierNs && s.most_gap <= kP60 + 2 * kMs && s.even * 100 >= s.gaps * 97));
        CHECK((s.least_wait == 0 && l.came_late < 4000 * 3 / 100));
        CHECK((l.restarts == 0 && l.stops == 0));
        CHECK(l.wait_ns / l.waited < 4 * kMs);
    }
    {   // (a frame late by less than a period: at once, and the line goes on from it)
        Line l;
        int64_t t0 = 0;
        const Seen s = steady(l, kP60, 2 * kMs, 200, t0);
        const int was = l.came_late;
        const int64_t game_at = s.game_at + kP60, late = l.place + l.offset + kP60 + 4 * kMs;
        CHECK(due(l, late, game_at, 0, kP60) == late);
        CHECK(due(l, late + 5 * kMs, game_at + kP60, 0, kP60) == late + kP60);
        CHECK((l.came_late == was + 1 && l.restarts == 0));
    }
    {   // (the game's present a period or more late, a load's hitch: the line goes on from it, as the host's queue does)
        Line l;
        int64_t t0 = 0;
        const Seen s = steady(l, kP60, 2 * kMs, 200, t0);
        const int64_t game_at = s.game_at + 3 * kP60, offset = l.offset;
        CHECK((due(l, game_at + offset - 1 * kMs, game_at, 0, kP60) == game_at + offset && l.place == game_at));
        CHECK(due(l, game_at + kP60 + offset - 2 * kMs, game_at + kP60, 0, kP60) == game_at + kP60 + offset);
    }
    {   // (the game's thread cannot hold its cap of 120 (its presents 9.5 ms apart): the line follows its presents, nothing
        Line l;
        const int64_t p = 1000000000 / 120;
        int64_t now = 0;
        for (int i = 0; i < 200; i++) {
            now += 9500 * kUs;
            CHECK(due(l, now, now - 3 * kMs, 0, p) == now);
        }
        CHECK((l.came_late == 0 && l.waited == 0 && !l.off));
    }
    {   // (the game's thread at its cap of 120 but the frames' work after it growing (the GPU cannot hold it): late after
        Line l;
        const int64_t p = 1000000000 / 120;
        int64_t now = 0, game_at = 0;
        for (int i = 0; i < 32; i++) game_at += p, now = game_at + 3 * kMs + i * kMs, due(l, now, game_at, 0, p);
        CHECK((l.off && l.stops == 1));
        for (int i = 0; i < 100; i++) {
            now += 9500 * kUs;
            CHECK(due(l, now, now - 3 * kMs, 0, p) == now);
        }
        CHECK(l.off);
        for (int i = 0; i < 2 * kCalm + 2 && l.off; i++) now += p, due(l, now, now - 3 * kMs, 0, p);
        CHECK(!l.off);
        const int64_t a = due(l, now + p - 1 * kMs, now + p - 3 * kMs, 0, p);
        const int64_t b = due(l, now + 2 * p - 2 * kMs, now + 2 * p - 3 * kMs, 0, p);
        CHECK(b - a == p);
    }
    {   // (a load: one frame handed over 200 ms after the game's present; the next ones as before: none waits a period)
        Line l;
        int64_t t0 = 0;
        const Seen s = steady(l, kP60, 2 * kMs, 200, t0);
        int64_t game_at = s.game_at + kP60;
        CHECK(due(l, game_at + 200 * kMs, game_at, 0, kP60) == game_at + 200 * kMs);
        for (int i = 0; i < 100; i++) {
            game_at += kP60;
            const int64_t now = game_at + 3 * kMs + jitter(2 * kMs);
            const int64_t at = due(l, now, game_at, 0, kP60);
            CHECK(at - now <= kP60);
            if (i > 20) CHECK(at - now <= 3 * kMs);
        }
    }
    {   // (the game's thread held in its present (the line holding a movie the host paces at 240): let go within 16
        Line l;
        int64_t t0 = 0;
        steady(l, kP60, 2 * kMs, 100, t0);
        int64_t game_at = t0, now = 0;
        for (int i = 0; i < 16 && !l.held; i++) game_at += kP60, now = game_at + 3 * kMs, due(l, now, game_at, 15 * kMs, kP60);
        CHECK(l.held);
        for (int i = 0; i < 200; i++) {
            game_at += 4167 * kUs, now = game_at + 2 * kMs;
            CHECK(due(l, now, game_at, 0, kP60) == now);
        }
        int i = 0;
        for (; i < 32 && l.held; i++) game_at += kP60, now = game_at + 3 * kMs, due(l, now, game_at, 0, kP60);
        CHECK((!l.held && i > 4));
        const int64_t a = due(l, game_at + kP60 + 3 * kMs, game_at + kP60, 0, kP60);
        const int64_t b = due(l, game_at + 2 * kP60 + 2 * kMs, game_at + 2 * kP60, 0, kP60);
        CHECK((b - a == kP60 && l.let_go > 16));
    }
    {   // (without Threaded rendering, own_thread_wait: the game's own thread waits 2 ms at its drain of the presenter. Its
        CHECK((own_thread_wait(2 * kMs, kP60, 0, kP60) == 0 && own_thread_wait(2 * kMs, 2 * kP60, kP60, 0) == 0));
        Line l;
        int64_t t0 = 0;
        steady(l, kP60, 2 * kMs, 100, t0);
        int64_t game_at = t0, last = t0;
        for (int i = 0; i < 200; i++) {
            game_at += kP60 + (i & 1) * 1000 * kUs - 500 * kUs;   // (a period apart, give or take 0.5 ms)
            due(l, game_at + 3 * kMs, game_at, own_thread_wait(2 * kMs, game_at, last, kP60), kP60);
            last = game_at;
        }
        CHECK((!l.held && l.let_go == 0));
        int i = 0;
        for (; i < 16 && !l.held; i++) {
            game_at += 18700 * kUs;
            due(l, game_at + 3 * kMs, game_at, own_thread_wait(2 * kMs, game_at, last, kP60), kP60);
            last = game_at;
        }
        CHECK(l.held);
    }
    for (const int cap : {30, 60, 120}) {   // (with Threaded rendering, `main_wait`: the game's present waits 6 ms for its main
        // thread, which writes each frame's data after it. Paced where the game holds its cap, its presents by turns 2.5 ms
        // early and late too; let go at 0.9 of its cap, and paced again back at it. The renderer's own wait beside it still
        // lets go at the cap (a movie held there, #73))
        const int64_t p = 1000000000 / cap;
        Line l;
        int64_t game_at = 0;
        const auto frame = [&](int64_t gap, int64_t renderer) {
            game_at += gap;
            due(l, game_at + 8 * kMs, game_at, 6 * kMs + renderer, p, 6 * kMs);
        };
        for (int i = 0; i < 200; i++) frame(p, 0);
        for (int i = 0; i < 200; i++) frame(p + (i & 1 ? 2500 : -2500) * kUs, 0);
        CHECK((!l.held && l.let_go == 0 && l.paced == 400));
        int i = 0;
        for (; i < 48 && !l.held; i++) frame(p * 10 / 9, 0);
        CHECK(l.held);
        for (i = 0; i < 64 && l.held; i++) frame(p, 0);
        CHECK(!l.held);
        for (i = 0; i < 32 && !l.held; i++) frame(p, 2 * kMs);
        CHECK(l.held);
    }
    for (const int cap : {30, 60, 120}) {   // (the same 6 ms at the cap, or 2 % under it, with the frames ready 1.5 periods after
        // the game's present: a whole one behind, where a held present keeps them (#4284). Let go, and for as long as they are
        // behind; paced again once they have caught up. As far behind without a wait for the main thread: paced)
        const int64_t p = 1000000000 / cap;
        Line l, gpu;
        int64_t game_at = 0;
        const auto frame = [&](int64_t gap, int64_t ready) { game_at += gap, due(l, game_at + ready, game_at, 6 * kMs, p, 6 * kMs); };
        for (int i = 0; i < 100; i++) frame(p, p * 4 / 5);
        CHECK((!l.held && l.let_go == 0));
        for (int i = 0; i < 48; i++) frame(p * 51 / 50, p * 3 / 2);
        CHECK(l.held);
        const int64_t paced = l.paced;
        for (int i = 0; i < 200; i++) frame(p * 51 / 50, p * 3 / 2);
        CHECK((l.held && l.paced == paced));
        for (int i = 0; i < 64; i++) frame(p, p * 4 / 5);
        CHECK((!l.held && l.paced > paced));
        for (int i = 1; i <= 200; i++) due(gpu, i * p + p * 3 / 2, i * p, 0, p, 0);
        CHECK((!gpu.held && gpu.let_go == 0));
    }
    {   // (from a held 60 with that wait: one hitch of 1 s leaves it pacing, presents 120 ms apart from then on do not)
        Line l;
        int64_t game_at = 0;
        const auto frames = [&](int n, int64_t gap) {
            for (int i = 0; i < n; i++) game_at += gap, due(l, game_at + 8 * kMs, game_at, 6 * kMs, kP60, 6 * kMs);
        };
        frames(100, kP60), frames(1, 1000 * kMs), frames(100, kP60);
        CHECK((!l.held && l.let_go == 0));
        frames(40, 120 * kMs);
        CHECK(l.held);
    }
    for (const int64_t wait : {int64_t(0), 6 * kMs}) {   // (a held 60 whose presents then come 2, 0.5 and 0.5 periods apart, as a
        // game catching up: paced, with the main thread's wait and without; no movie's faster rate)
        Line l;
        int64_t game_at = 0;
        for (int i = 0; i < 400; i++) game_at += i < 99 ? kP60 : i % 3 ? kP60 / 2 : 2 * kP60, due(l, game_at + 4 * kMs, game_at, wait, kP60, wait);
        CHECK((!l.held && l.let_go == 0));
    }
    {   // (a new cap starts the line again; uncapped forgets it; no game time known: the ready time stands for it)
        Line l;
        int64_t t0 = 0;
        steady(l, kP60, 2 * kMs, 100, t0);
        const int64_t now = l.place + l.offset + 2 * kMs;
        CHECK((due(l, now, now - 3 * kMs, 0, 1000000000 / 30) == now && l.restarts == 0));
        CHECK((due(l, now + 1 * kMs, now - 2 * kMs, 0, 0) == now + 1 * kMs && l.place == 0));
        CHECK((due(l, now + 2 * kMs, 0, 0, kP60) == now + 2 * kMs && due(l, now + 1 * kMs + kP60, 0, 0, kP60) == now + 2 * kMs + kP60));
    }
}

static std::string between(const std::string& t, const std::string& a, const std::string& b) {
    const size_t at = src_at(t, a);
    return t.substr(at, src_at(t, b, at) - at);
}

TEST_CASE("the presenter and the host follow the pacer") {
    const std::string replay = read_repo_file("gpu/vk/vk_replay.cpp");
    const std::string loop = between(replay, "void presenter_loop() {", "\nbool present_thread_on() {");
    CHECK(src_at(loop, "presenter_wait_copy(done)") < src_at(loop, "pace_present(game_at, game_wait, pace_period, main_wait);"));
    CHECK(src_at(loop, "pace_present(game_at, game_wait, pace_period, main_wait);") < src_at(loop, "vkQueuePresentKHR("));
    const std::string pace = between(replay, "void pace_present(int64_t game_at, int64_t game_wait, int64_t period, int64_t main_wait) {", "\nvoid presenter_loop() {");
    for (const char* n : {"present_pace::due(pace.line, now, game_at, game_wait,", "settings_now().frame_pacing",
                          "host->ab_value(\"RX_VK_PRESENT_PACE\", env)"})
        CHECK_MESSAGE(src_has(pace, n), n);
    for (const char* n : {"presenter.game_at = present_shown_at;", "presenter.game_wait = ", "presenter.pace_period = pace_cap_period();"})
        CHECK_MESSAGE(src_has(replay, n), n);
    CHECK_FALSE(src_has(pace + loop, "pace_cap_period()"));   // (read at the hand-over, not on the presenter thread)
    const std::string cap = between(replay, "int64_t pace_cap_period() {", "\n}\n");
    for (const char* n : {"framegen_on()", "VK_PRESENT_MODE_FIFO_KHR", "frame_rate_cap_now()"}) CHECK_MESSAGE(src_has(cap, n), n);
    const std::string shown = between(read_repo_file("host/nn_vi.c"), "void hos_vi_native_presented(", "\n}\n");
    CHECK(src_at(shown, "shown = shown_at[n & 15]") < src_at(shown, "realtime_step("));
    CHECK(src_has(shown, "const int64_t step_at = !no_pacing && hos_ab_value(\"HOS_STEP_SHOWN\", step_shown) ? shown : now;"));
    CHECK(src_has(shown, "realtime_step(step_at, cap);"));
}
