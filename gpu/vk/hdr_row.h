// The Insert menu's HDR row (opts.hdr, game/mods/hdr) as the renderer goes by it: what the game is told of its display, whether
// the picture it presents is its own HDR10 one, and how long the HDR10 output outlives the row. No Vulkan and no game here:
// gpu/vk/tests/present/hdr_row.cpp runs it.
#pragma once

namespace lsvk::hdr_row {

/// The row's values. They are the saved ones: a new one goes at the end.
enum Row : int {
    off = 0,
    expanded = 1,    // the game's SDR picture, made HDR10
    native = 2,      // the game's own HDR
    automatic = 3,   // the game's own where it presents one, else expanded
};

/// What the picture on the screen is (LsRendererStatus.hdr_shown).
enum Shown : int { shown_sdr = 0, shown_expanded = 1, shown_native = 2 };

/// Whether the game, asking (nn::vi::QueryDisplayHdrStatus), is told of an HDR10 display. out: the output is HDR10.
constexpr bool tells_hdr10(int row, bool out) { return out && (row == native || row == automatic); }

/// Whether the game's own HDR may come with the row: what is made ready before the first frame.
constexpr bool may_be_native(int row) { return row == native || row == automatic; }

/// How many presents a game has to turn its picture to SDR after the row left its own HDR: one that never does is taken at the
/// player's word then.
constexpr int turning = 120;

/// The presented pictures, one after another.
struct GamePicture {
    bool pq = false;    // the last one held PQ codes
    int expanding = 0;  // the presents since the row went to Expanded, up to one past `turning`

    /// A picture presented. packed10: its format is RGB10A2, the one a game's HDR10 picture has; told: the game's last asking was
    /// answered with an HDR10 display. Asking is no proof (a game may ask and stay SDR), and neither is the format alone (an
    /// SDR picture can have 10 bits): both together are. Once such a picture came, those that follow in the format are the
    /// same until the game turns: it is told of an SDR display when it next asks, some frames after the row changed. With
    /// Native the player says it, as before there was an Auto; and with Expanded once the game had its time to turn, so that
    /// Expanded shows a 10-bit SDR picture Auto took for HDR.
    constexpr bool presented(int row, bool packed10, bool told) {
        expanding = row != expanded ? 0 : expanding > turning ? expanding : expanding + 1;
        pq = packed10 && expanding <= turning && (told || pq || row == native);
        return pq;
    }
};

/// The HDR10 output, kept a little while after the row went Off: the game's PQ pictures still on their way would be shown as
/// SDR ones, grey and flat, until it is told.
struct Leaving {
    static constexpr int most = turning;   // a game that never turns back does not hold the output for good
    int left = 0;

    /// A present. pq: its picture is the game's HDR10 one; out: the output is HDR10. True: the output stays.
    constexpr bool hold(int row, bool pq, bool out) {
        if (row != off || !out || !pq) return left = 0, false;
        if (!left) left = most + 2;   // (the first after the row went Off; 1 is a hold used up)
        if (left > 1) left--;
        return left > 1;
    }
};

}  // namespace lsvk::hdr_row
