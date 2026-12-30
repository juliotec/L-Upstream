// (longshot) A synthetic chain. The points in link space check actual coverage,
// including the seam, the grip, and the next frame after the hook retracts.
#include "check.h"
#include "gpu/vk/grapple_chain.h"
#include "gpu/vk/launcher_fit.h"

#include <limits>

using namespace grapple_chain;

namespace {
Pose extended(float distance, float angle = 0.f) {
    Pose p{};
    const float sn = std::sin(angle), cs = std::cos(angle);
    const Matrix m{cs, 0, sn, 32, 0, 1, 0, -11, -sn, 0, cs, 7};
    p.fill(m);
    for (unsigned i = 1; i <= kMiddle; ++i) {
        p[i][3] -= distance*sn;
        p[i][11] -= distance*cs;
    }
    return p;
}

Vec point(const Matrix& m, float rest) {
    return difference(column(m, 3), times(column(m, 2), rest));
}
} // namespace

TEST_CASE("A reach change leaves a short chain, an inward fold and unrelated draws alone") {
    CHECK(plan(extended(0)).copies == 0);
    CHECK(plan(extended(-3)).copies == 0);
    CHECK(plan(extended(std::numeric_limits<float>::quiet_NaN())).copies == 0);
    CHECK(plan(extended(std::numeric_limits<float>::infinity())).copies == 0);
    CHECK(plan(extended(1.e20f)).copies == 0);
    auto malformed = extended(8);
    malformed[10][3] += 1;
    CHECK(plan(malformed).copies == 0);
    malformed = extended(8);
    malformed[31][3] += 1;
    CHECK(plan(malformed).copies == 0);
    malformed = extended(8);
    malformed[16][5] = 2;
    CHECK(plan(malformed).copies == 0);
    malformed = extended(8);
    malformed[5][6] = std::numeric_limits<float>::quiet_NaN();
    CHECK(plan(malformed).copies == 0);
}

TEST_CASE("All active spans meet, with the original spacing and the original link sizes") {
    for (float angle : {0.f, 1.f, -1.9f}) {
        for (float distance : {0.5f, 4.f, 22.99f, 23.01f, 38.5f, 171.f, 43.f, 1.f}) {
            const auto pose = extended(distance, angle);
            const Run run = plan(pose);
            REQUIRE(run.copies == 1 + (unsigned)std::ceil(distance/kAdvance));
            CHECK(std::abs(run.extra - distance) < .001f);
            const Vec origin = point(pose[0], 0);
            const Vec direction = times(column(pose[0], 2), -1.f);
            Vec end = origin;
            for (unsigned j = 0; j < run.copies; ++j) {
                Pose piece;
                section(pose, run, j, piece);
                CHECK(close(point(piece[0], j ? kOverlap : 0.f), end, .001f));
                for (unsigned i = 0; i < kMatrices; ++i) {
                    for (unsigned axis = 0; axis < 3; ++axis)
                        REQUIRE(column(piece[i], axis) == column(pose[i], axis));
                    if (i > kJoints) CHECK(piece[i] == pose[i]);
                }
                for (unsigned i = 1; i <= kJoints; ++i) {
                    const float rest = i*kStep;
                    const float want = std::min(kLength + distance, j*kAdvance + rest);
                    end = point(piece[kJoints + 1 - i], rest);
                    REQUIRE(close(difference(end, origin), times(direction, want), .001f));
                }
            }
            CHECK(close(difference(end, origin), times(direction, distance + kLength), .001f));
            CHECK(pose == extended(distance, angle));
        }
    }
}

TEST_CASE("A whole number of spans uses no additional piece at the grip") {
    CHECK(plan(extended(kAdvance)).copies == 2);
    CHECK(plan(extended(2*kAdvance)).copies == 3);
    CHECK(plan(extended(3*kAdvance)).copies == 4);
}

TEST_CASE("During a fast return, joint drift never opens a seam between two spans") {
    auto pose = extended(35);
    // The animation moves the attachment a little during reversal. Copying these
    // translations verbatim on each draw accumulates an error at every join.
    pose[kJoints][3] += .25f;
    pose[1][11] += .17f;
    pose[kMiddle][3] -= .02f;
    pose[kMiddle][11] += .006f;
    auto run = plan(pose);
    REQUIRE(run.copies == 3);
    Pose first, second, third;
    section(pose, run, 0, first);
    section(pose, run, 1, second);
    section(pose, run, 2, third);
    CHECK(close(point(first[1], kLength), point(second[0], kOverlap), .001f));
    CHECK(close(point(second[1], kLength), point(third[0], kOverlap), .001f));
    CHECK(close(point(third[1], kLength), point(pose[1], kLength), .001f));
    for (unsigned i = 0; i <= kJoints; ++i) {
        for (unsigned a = 0; a < 3; ++a) {
            const auto v = column(second[i], a);
            CHECK(std::abs(dot(v, v) - 1.f) < .00001f);
            CHECK(std::abs(dot(v, column(second[i], (a+1)%3))) < .00001f);
        }
    }
    CHECK(close(point(first[kJoints], kStep), point(pose[kJoints], kStep), .001f));
    const auto delta = difference(point(second[kMiddle], kStep*31), point(first[kMiddle], kStep*31));
    CHECK(std::abs(std::sqrt(dot(delta, delta)) - kAdvance) < .001f);
}

TEST_CASE("Two interlocking pairs cover the end of a repeated draw") {
    const auto pose = extended(38);
    const auto run = plan(pose);
    REQUIRE(run.copies == 3);
    Pose first, second;
    section(pose, run, 0, first);
    section(pose, run, 1, second);
    // End fragments disappear early at the lower detail levels. A butt
    // joint between the two full-size skeletons leaves daylight between them.
    const float pair = 2.f * kLength / 384;
    CHECK(close(point(first[1], kLength), point(second[0], 2*pair), .001f));
}

TEST_CASE("The grip starts folding before the extended middle closes") {
    // At a reversal only the last few joints at the grip have turned.
    auto pose = extended(2.2f);
    const float replacement = 1.6f;
    const auto hand = point(extended(replacement)[1], kLength);
    pose[1][0] = pose[1][10] = -1;
    pose[1][11] = hand[2] - kLength;
    const auto run = plan(pose);
    REQUIRE(run.copies == 2);
    Pose last;
    section(pose, run, 1, last);
    CHECK(close(point(last[1], kLength), hand, .001f));
    CHECK(last[1][10] == 1.f);
    auto invalid = pose;
    invalid[1][11] += 100;
    CHECK(plan(invalid).copies == 0);
    invalid = pose;
    invalid[12][10] = -1;
    CHECK(plan(invalid).copies == 0);
}

TEST_CASE("A full shot and return only pay for the visible run") {
    for (float d : {.015f, .5f, kAdvance - .001f, kAdvance + .001f, 50.f, 450.f, 2400.f, 32.f, 2.f, .2f}) {
        auto pose = extended(d, -.82f);
        const auto run = plan(pose);
        REQUIRE(run.copies == 1 + (unsigned)std::ceil(d / kAdvance));
        Pose last;
        section(pose, run, run.copies-1, last);
        CHECK(close(point(last[1], kLength), point(pose[1], kLength), .001f));
        CHECK(close(column(last[30], 2), column(pose[30], 2), .00001f));
    }
    CHECK(plan(extended(0)).copies == 0);
}

TEST_CASE("During a real pull the hand can move by more than one joint between samples") {
    auto pose = extended(5.35f);
    pose[43][7] -= .414f;
    const auto run = plan(pose);
    REQUIRE(run.copies == 2);
    Pose first;
    section(pose, run, 0, first);
    CHECK(close(point(first[43], 18*kStep), point(pose[60], 18*kStep), .001f));
    pose[43][7] -= 2;
    CHECK(plan(pose).copies == 0);
}

TEST_CASE("The last link meets the moving launcher from first repeat to the Longshot turn") {
    using namespace launcher_fit;
    // One point at the joint and a link that can overhang the folded end.
    std::vector<Skin> links{{-kLength,{1},{255}},{-(kLength-.18f),{2},{255}}};
    for (float extra:{.438f,16.988f,22.938f,38.197f,46.f,91.f,137.f,159.5f,68.f,17.f,.042f}) {
        const auto p=extended(extra,.25f);
        const auto run=plan(p);
        REQUIRE(run.copies>0);
        const Vec offset{20,13,-30};
        const auto h=add(offset,run.head);
        for (float residual:{.756f,.193f,-.534f}) {
            float wanted=kLength+extra+residual;
            Vec front=add(h,times(run.axis,wanted-kStep));
            Anchor a{};
            REQUIRE(fit(p,run,offset,{add(front,times(run.axis,.4f)),front},links,a));
            REQUIRE(a.copies<=reserve(run));
            Pose last{};
            make(p,run,a,a.copies-1,last);
            float reach=std::max(dot(difference(point(last[1],kLength),run.head),run.axis),
                                 dot(difference(point(last[2],kLength-.18f),run.head),run.axis))+kStep;
            CHECK(reach>=wanted);
            CHECK(reach<wanted+.04f);
            Pose initial{};
            make(p,run,a,0,initial);
            CHECK(close(point(initial[kJoints],kStep),run.head,.001f));
            CHECK(!fit(p,run,offset,{add(front,Vec{4,5,6})},links,a));
            CHECK(!fit(p,run,offset,{},links,a));
        }
    }
}

TEST_CASE("The launcher can lead the first repeat, missing anchors preserve the submitted chain") {
    using namespace launcher_fit;
    auto p=extended(0);
    Run r{};
    Anchor a{};
    const std::vector<Skin> links{{-kLength,{1},{255}}};
    const auto end=point(p[1],kLength);
    CHECK(!fit(p,r,{}, {add(end,Vec{0,0,.4f})},links,a));
    Pose q{};
    make(p,r,a,0,q);
    CHECK(q==p);
    REQUIRE(fit(p,r,{}, {add(end,Vec{0,0,-.770f})},links,a));
    CHECK(a.copies==2);
    make(p,r,a,1,q);
    CHECK(std::abs(point(q[1],kLength)[2]-end[2]+.8f)<.01f);
    p[1][10]=-1.f;
    make(p,r,a,1,q);
    CHECK(std::isfinite(q[1][0]));
    CHECK(std::abs(point(q[1],kLength)[2]-end[2]+.8f)<.01f);
    make(p,r,a,2,q);
    CHECK(close(point(q[1],kLength),point(q[kJoints],kStep),.001f));
}

TEST_CASE("A later launcher fills only the private stream of the matching picture") {
    using namespace launcher_fit;
    Pose p=extended(.438f);
    Run r=plan(p);
    Picture target;
    Binding b{&target,{},{{-kLength,{1},{255}}}};
    Pose slices[2]{};
    b.queue(p,r,reinterpret_cast<uint8_t*>(slices),sizeof(Pose),2);
    Vec front=add(point(p[1],kLength),{0,0,-.756f});
    for (unsigned i:{3,0,2,2}) target.part(i,{front});
    CHECK(!target.complete());
    CHECK(slices[1]==Pose{});
    target.part(1,{front});
    REQUIRE(target.complete());
    CHECK(target.waiting.empty());
    CHECK(close(point(slices[1][1],kLength),add(front,{0,0,-.03f}),.002f));
    CHECK(!Binding{}.near_span(p));
}
