// The HDR row's Auto (gpu/vk/hdr_row.h): the game's own HDR where it presents one, else the SDR picture expanded; with no wrong
// picture before that is known and just after a change of the row; the three older values as they were.
#include "check.h"
#include "../../hdr_row.h"

using namespace lsvk::hdr_row;

TEST_CASE("the game is told of an HDR10 display with Native and Auto, on an HDR10 output only") {
    for (const int row : {off, expanded, native, automatic}) {
        CHECK_FALSE(tells_hdr10(row, false));
        CHECK(tells_hdr10(row, true) == (row == native || row == automatic));
        CHECK(may_be_native(row) == (row == native || row == automatic));
    }
}

TEST_CASE("Auto takes a picture for the game's own HDR only in its format and once the game was told") {
    GamePicture p;
    CHECK_FALSE(p.presented(automatic, false, false));   // a game that never asks
    CHECK_FALSE(p.presented(automatic, true, false));    // and one whose SDR picture has 10 bits
    CHECK_FALSE(p.presented(automatic, false, true));    // told, its last SDR pictures still coming; or it has no HDR
    CHECK(p.presented(automatic, true, true));
}

TEST_CASE("the game's HDR10 pictures stay HDR10 ones until it turns") {
    GamePicture p;
    REQUIRE(p.presented(automatic, true, true));
    CHECK(p.presented(expanded, true, false));        // the row changed, the game told of SDR, its picture not yet turned
    CHECK_FALSE(p.presented(expanded, false, false));
    CHECK_FALSE(p.presented(expanded, true, false));   // (10 bits again, but not as HDR)
}

TEST_CASE("Expanded shows a 10-bit SDR picture Auto took for HDR, once the game had its time to turn") {
    for (const bool told : {false, true}) {   // (told: a game that asks once and never again)
        GamePicture p;
        REQUIRE(p.presented(automatic, true, true));
        int kept = 0;
        while (p.presented(expanded, true, told)) REQUIRE(++kept <= turning);
        CHECK(kept == turning);
        for (int i = 0; i < 2 * turning; i++) REQUIRE_FALSE(p.presented(expanded, true, told));
        CHECK(p.presented(automatic, true, true));   // (and Auto again has the game's own)
        CHECK(p.presented(expanded, true, told));    // (with the whole time again)
    }
}

TEST_CASE("Native goes by the format alone, as it did") {
    GamePicture p;
    CHECK(p.presented(native, true, false));
    CHECK_FALSE(p.presented(native, false, true));
}

TEST_CASE("Off keeps the HDR10 output while the game's HDR10 pictures come, and not for good") {
    Leaving l;
    CHECK_FALSE(l.hold(automatic, true, true));
    CHECK(l.hold(off, true, true));
    CHECK_FALSE(l.hold(off, false, true));   // the game turned
    CHECK_FALSE(l.hold(off, true, false));   // an SDR output is not made HDR10 for it
    int held = 0;
    while (l.hold(off, true, true)) REQUIRE(++held <= Leaving::most);
    CHECK(held == Leaving::most);
    CHECK_FALSE(l.hold(off, true, true));   // (and does not start again)
    CHECK_FALSE(l.hold(native, true, true));
    CHECK(l.hold(off, true, true));
}
