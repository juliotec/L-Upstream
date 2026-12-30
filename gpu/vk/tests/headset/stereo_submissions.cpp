// Which submissions are drawn for each eye, and which picture holds one for each (stereo_submissions.h, compiled whole). A correct run:
// each submission is drawn with the eyes of its own frame's head, also when it stops at a wait and goes on after the next frame's; a
// picture is shown an eye each only when its own submissions were drawn so; and with no head for 30 pictures the right eye's are left,
// to be made the left's before the first draw for both again.
#include "check.h"
#include "cut/stereo_submissions.inc"
using namespace lsvk::stereo;

namespace {
const Eyes kNone{};
Eyes head(uint64_t pose, float x = 0.0315f) { return {pose, {-x, x}}; }
/// The game's frames as the replay sees them: each frame's submissions, then its present, all numbered together
struct Game {
    Submissions s;
    uint64_t value = 0;
    int refills = 0;
    uint64_t submit(const Eyes& e) { return s.note(++value, e), value; }
    Eyes begins(uint64_t v) {
        const Submissions::Begun b = s.begins(v);
        refills += b.refill;
        return b.eyes;
    }
    bool present() { return s.picture(++value); }
    bool frame(const Eyes& e) {
        begins(submit(e)), begins(submit(e));
        return present();
    }
};
}  // namespace

TEST_CASE("a submission is drawn with the eyes of its own frame's head, a picture shown an eye each") {
    Game g;
    const uint64_t a = g.submit(head(7));
    CHECK(g.begins(a).pose == 7);
    CHECK((g.begins(a).x[0] == -0.0315f && g.begins(a).x[1] == 0.0315f));
    CHECK(g.present());
    CHECK_MESSAGE(!g.frame(kNone), "a frame with no head: one picture for both");
    CHECK_MESSAGE(g.frame(head(8)), "the next with one: an eye each again");
}
TEST_CASE("the next frame's submissions are replayed while one waits: it goes on with its own eyes") {
    Game g;
    const uint64_t first = g.submit(head(1, 0.030f));
    g.begins(first);
    const uint64_t second = g.submit(head(2, 0.035f));
    CHECK(g.begins(second).x[1] == 0.035f);
    CHECK_MESSAGE(g.begins(first).x[1] == 0.030f, "gone on after its wait");
}
TEST_CASE("the picture's number: a frame's submissions share it, and one that waited goes on with its own") {
    Game g;
    const uint64_t a = g.submit(head(1)), b = g.submit(head(1));
    g.begins(a);
    const uint64_t first = g.s.drawing();
    g.begins(b);
    CHECK(g.s.drawing() == first);
    ++g.value;   // (its present, taken in its turn and held: not shown yet)
    g.begins(g.submit(head(1)));
    CHECK_MESSAGE(g.s.drawing() != first, "the next picture, also with the same head");
    g.begins(b);
    CHECK_MESSAGE(g.s.drawing() == first, "gone on after its wait");
}
TEST_CASE("a held present, after the next frame's submissions were replayed, is judged by its own") {
    Game g;
    g.begins(g.submit(kNone));
    const uint64_t present = ++g.value;
    g.begins(g.submit(head(3)));
    CHECK_MESSAGE(!g.s.picture(present), "its own had no head");
    CHECK_MESSAGE(g.present(), "the next picture's had one");
}
TEST_CASE("a head noted at the submit and never drawn with: no picture for each eye") {
    Game g;
    g.submit(head(1));   // (left out: its replay never began)
    CHECK(!g.present());
}
TEST_CASE("a present with nothing submitted since the last shows that picture again") {
    Game g;
    CHECK(g.frame(head(1)));
    CHECK(g.present());
    CHECK(!g.frame(kNone));
    CHECK(!g.present());
}
TEST_CASE("with no head for 30 pictures the left eye's alone is drawn; the first submission with one asks for the right's back, once") {
    Game g;
    g.frame(head(1));
    for (int i = 0; i < Submissions::kOnceAfter; i++) {
        CHECK_MESSAGE(!g.s.once(), "picture ", i, " with no head: still drawn for both");
        g.frame(kNone);
    }
    CHECK_MESSAGE(!g.s.once(), "the 30th itself was");
    g.begins(g.submit(kNone));
    CHECK(g.s.once());
    CHECK(g.refills == 0);
    const uint64_t back = g.submit(head(2));
    CHECK(g.begins(back).pose == 2);
    CHECK_MESSAGE(!g.s.once(), "from the submission's first draw on");
    CHECK(g.refills == 1);
    g.begins(back), g.begins(g.submit(head(2)));
    CHECK_MESSAGE(g.refills == 1, "not again for the rest of the frame");
    CHECK(g.present());
}
TEST_CASE("a gap shorter than that costs no refill, and each gap is counted from its own start") {
    Game g;
    for (int gap = 0; gap < 3; gap++) {
        for (int i = 0; i < Submissions::kOnceAfter - 1; i++) g.frame(kNone);
        g.frame(head(1 + gap));
    }
    CHECK(g.refills == 0);
    CHECK(!g.s.once());
}
TEST_CASE("a number not noted, or let go long ago, has no head") {
    Game g;
    const uint64_t old = g.submit(head(5));
    for (int i = 0; i < 512; i++) g.submit(head(6));
    CHECK_MESSAGE(g.begins(old).pose == 0, "512 submissions later its place is another's");
    CHECK(g.begins(9999).pose == 0);
}
