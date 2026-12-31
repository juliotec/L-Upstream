// Unit tests for gpu/vk/wave64_policy.h (RX_VK_FRAG_WAVE64) and two-pass PrepareBar progress through start_steps.
#include "check.h"
#include "std_all.h"
#include "gpu/vk/start_steps.h"
#include "gpu/vk/vk_progress.h"
#include "gpu/vk/wave64_policy.h"

using namespace wave64_policy;

TEST_CASE("frag_unpin respects enable flag, subgroup usage, and word/Phi caps") {
    FragInfo ok{};
    ok.words = 12000;
    ok.phis = 200;
    ok.lane_free = true;
    ok.sees_lanes = false;

    CHECK(frag_unpin(true, ok));
    CHECK(!frag_unpin(false, ok));

    // Exact cap boundaries pass; +1 stays pinned.
    FragInfo at_cap = ok;
    at_cap.words = kFragMaxWords;
    at_cap.phis = kFragMaxPhis;
    CHECK(frag_unpin(true, at_cap));

    FragInfo over_words = at_cap;
    over_words.words = kFragMaxWords + 1;
    CHECK(!frag_unpin(true, over_words));

    FragInfo over_phis = at_cap;
    over_phis.phis = kFragMaxPhis + 1;
    CHECK(!frag_unpin(true, over_phis));

    // Unscanned stages (words == 0) never unpin.
    FragInfo unscanned = ok;
    unscanned.words = 0;
    CHECK(!frag_unpin(true, unscanned));

    // Any subgroup / quad / lane-sensitive stage stays pinned.
    FragInfo not_lane_free = ok;
    not_lane_free.lane_free = false;
    CHECK(!frag_unpin(true, not_lane_free));

    FragInfo sees = ok;
    sees.sees_lanes = true;
    CHECK(!frag_unpin(true, sees));
}

TEST_CASE("pin_policy_tag and coverage versioning separate legacy, Wave64, and policy revisions") {
    CHECK(pin_policy_tag(false) == 0u);
    const uint32_t tag1 = pin_policy_tag(true, 1u);
    const uint32_t tag2 = pin_policy_tag(true, 2u);
    CHECK(tag1 != 0u);
    CHECK(tag2 != 0u);
    CHECK(tag1 != tag2);

    // Legacy marker (policy_tag == 0) keeps raw coverage verbatim.
    CHECK(encode_coverage(1u, 0u) == 1u);
    CHECK(encode_coverage(0x123456789abcdef0ull, 0u) == 0x123456789abcdef0ull);

    // Non-legacy marker encodes magic + tag in top 32 bits and preserves low 32 bits.
    constexpr uint64_t kFb = 0x46414c4c4241434eull;
    const uint64_t cov_w64_every = encode_coverage(1u, tag1);
    const uint64_t cov_w64_every_fb = encode_coverage(1u ^ kFb, tag1);
    const uint64_t cov_w64_listed = encode_coverage(0xabcde0ull, tag1);

    // Legacy marker does not cover Wave64 policy, and Wave64 marker does not cover legacy policy.
    CHECK(!coverage_matches(3, 1u, 1u, true, false, tag1, 1u, false, kFb));
    CHECK(!coverage_matches(2, 0u, 1u, false, false, tag1, 1u, false, kFb));
    CHECK(!coverage_matches(3, cov_w64_every, 1u, true, false, 0u, 1u, false, kFb));

    // Matching tag covers same policy, fails on bumped revision.
    CHECK(coverage_matches(3, cov_w64_every, 1u, true, false, tag1, 1u, false, kFb));
    CHECK(!coverage_matches(3, cov_w64_every, 1u, true, false, tag2, 1u, false, kFb));

    // Prepare-only fallback requirement is still enforced inside tagged markers.
    CHECK(!coverage_matches(3, cov_w64_every, 1u ^ kFb, true, true, tag1, 1u, true, kFb));
    CHECK(coverage_matches(3, cov_w64_every_fb, 1u ^ kFb, true, true, tag1, 1u, true, kFb));
    CHECK(coverage_matches(3, cov_w64_listed, 0xabcde0ull, false, true, tag1, 1u, false, kFb));
    CHECK(!coverage_matches(3, cov_w64_listed, 0x999990ull, false, true, tag1, 1u, false, kFb));
}

TEST_CASE("start_steps two-pass start-mode warm advances PrepareBar smoothly when second pass is estimated") {
    static lsvk::PrepareBar bar;
    static std::vector<double> second_pass_fracs;
    static bool in_second = false;
    auto tick = +[](size_t done, size_t total) {
        bar.at(2, done, total);
        if (in_second) second_pass_fracs.push_back(bar.fraction());
    };

    // With the second pass estimated (39,000 warm + 39,000 resident), warm ends near 50% and pass 2 moves to 100%.
    bar = lsvk::PrepareBar{};
    bar.skip(0), bar.skip(1), bar.guess(2, 1);
    second_pass_fracs.clear();
    in_second = false;

    constexpr size_t kWarm = 39000, kSecond = 39000;
    start_steps::begin(tick, true, kSecond);
    for (size_t d = 0; d <= kWarm; d += 3900) start_steps::warm(d, kWarm);
    const double after_warm = bar.fraction();
    CHECK(after_warm < 0.60);
    CHECK(after_warm > 0.40);

    in_second = true;
    for (size_t d = 0; d <= kSecond; d += 3900) start_steps::create(d, kSecond);
    start_steps::end();
    in_second = false;

    REQUIRE(second_pass_fracs.size() >= 10);
    CHECK(second_pass_fracs.front() < 0.60);
    CHECK(second_pass_fracs[second_pass_fracs.size() / 2] > after_warm + 0.15);
    CHECK(second_pass_fracs.back() >= 0.999);
}
