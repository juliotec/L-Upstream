// (gpu/vk/tests/dlssg/tests.cmake) gpu/vk/edid_vrr.h: the VRR range an HDMI or DisplayPort screen gives in its EDID,
// and dlssg_pace.h's toggle hold from its floor. Made-up EDIDs: HDMI HF-VSDB in CTA-861, DisplayID 2.0/2.1 Adaptive-Sync
// (tag 0x2B in 0x70 extension), and negative cases ensuring base 0xFD range limits are never used.
#include "gpu/vk/dlssg_pace.h"
#include "gpu/vk/edid_vrr.h"
#include "std_all.h"
using namespace lsvk;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "FAIL:%d %s\n", __LINE__, #x); std::exit(1); } } while (0)
struct Edid {
    std::vector<uint8_t> e = std::vector<uint8_t>(256, 0);
    size_t at = 132;   // (the next data block in the extension)
    Edid(int limits_min, int limits_max) {
        const uint8_t head[8] = {0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00};
        for (int i = 0; i < 8; i++) e[i] = head[i];
        e[126] = 1;   // (one extension)
        // (the base block's range limits, the 2nd descriptor)
        uint8_t* d = &e[72];
        d[3] = 0xFD, d[5] = (uint8_t)limits_min, d[6] = (uint8_t)limits_max;
        e[128] = 0x02, e[129] = 0x03;
        e[130] = (uint8_t)(at - 128);   // (the offset in the extension where the detailed timings start)
    }
    void block(int tag, std::vector<uint8_t> payload) {
        e[at++] = (uint8_t)(tag << 5 | payload.size());
        for (uint8_t b : payload) e[at++] = b;
        e[130] = (uint8_t)(at - 128);   // (the detailed timings start after the last data block)
    }
    void freesync(int lo, int hi) { block(3, {0x1A, 0x00, 0x00, 0x02, 0x00, (uint8_t)lo, (uint8_t)hi, 0x00}); }
    void hdmi_forum(int lo, int hi) {
        block(3, {0xD8, 0x5D, 0xC4, 0x01, 0x78, 0x00, 0x00, 0x00, (uint8_t)((hi >> 8) << 6 | lo), (uint8_t)(hi & 0xFF), 0x00});
    }
    edid_vrr::Range range() const { return edid_vrr::hdmi_forum(e.data(), e.size()); }
};
static std::vector<uint8_t> make_displayid_2b(uint8_t ver, uint8_t rev_byte,
                                              const std::vector<std::vector<uint8_t>>& descs,
                                              size_t extra_ext_before = 0) {
    const size_t desc_bytes = (size_t)((rev_byte >> 4) & 7) + 6;
    std::vector<uint8_t> e(256 + extra_ext_before * 128, 0);
    const uint8_t head[8] = {0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00};
    for (int i = 0; i < 8; i++) e[i] = head[i];
    e[126] = (uint8_t)(1 + extra_ext_before);
    const size_t base = 128 + extra_ext_before * 128;
    if (extra_ext_before) e[128] = 0x70, e[129] = 0x20, e[130] = 0;
    const size_t payload_len = descs.size() * desc_bytes;
    e[base] = 0x70;
    e[base + 1] = ver;
    e[base + 2] = (uint8_t)(3 + payload_len);
    e[base + 5] = 0x2B;
    e[base + 6] = rev_byte;
    e[base + 7] = (uint8_t)payload_len;
    size_t pos = base + 8;
    for (const auto& d : descs) {
        for (size_t i = 0; i < desc_bytes; i++) e[pos + i] = i < d.size() ? d[i] : 0;
        pos += desc_bytes;
    }
    return e;
}
static std::vector<uint8_t> sync_desc(uint8_t flags, int lo, int hi) {
    // VESA DisplayID 2.0/2.1 encodes max refresh as max - 1.
    const int enc_hi = hi - 1;
    return {flags, 0, (uint8_t)lo, (uint8_t)(enc_hi & 0xFF), (uint8_t)((enc_hi >> 8) & 0x03), 0};
}
static void edids() {
    // (the 48-240 Hz screen on HDMI: the HDMI Forum's block, after AMD's)
    Edid on(48, 240);
    on.block(2, {0x01, 0x02, 0x03});   // (a video data block)
    on.freesync(48, 240);
    on.hdmi_forum(48, 240);
    CHECK(on.range().min_hz == 48 && on.range().max_hz == 240);
    // (its VRR off in its menu: VRRmin 0 in the HDMI Forum's block, while range limits say 30 Hz and FreeSync 48: none)
    Edid off(30, 240);
    off.freesync(48, 240);
    off.hdmi_forum(0, 0);
    CHECK(off.range().min_hz == 0 && off.range().max_hz == 0);
    // (no HDMI Forum block: none, whatever range limits and FreeSync say)
    Edid none(40, 144);
    none.freesync(40, 144);
    CHECK(none.range().min_hz == 0);
    // (VRRmax over 255 Hz: its two high bits)
    Edid fast(40, 255);
    fast.hdmi_forum(40, 360);
    CHECK(fast.range().min_hz == 40 && fast.range().max_hz == 360);
    // (a VRRmax not 0 and not above VRRmin: none)
    Edid odd(48, 240);
    odd.hdmi_forum(48, 48);
    CHECK(odd.range().min_hz == 0);
    Edid below(48, 240);
    below.hdmi_forum(48, 40);
    CHECK(below.range().min_hz == 0);
    // (VRRmax 0: the floor, the top left to the video mode)
    Edid open(40, 144);
    open.hdmi_forum(40, 0);
    CHECK(open.range().min_hz == 40 && open.range().max_hz == 0);
    // (the base block alone, and a block cut short: none, nothing read past the end)
    CHECK(edid_vrr::hdmi_forum(on.e.data(), 128).min_hz == 0);
    CHECK(edid_vrr::hdmi_forum(on.e.data(), 200).min_hz == 0);
    CHECK(edid_vrr::hdmi_forum(nullptr, 256).min_hz == 0);
    CHECK(edid_vrr::displayport(nullptr, 256).min_hz == 0);
    // (an HDMI Forum block said longer than the extension holds, near its end: not read past it)
    Edid cut(48, 240);
    const uint8_t hf[4] = {(uint8_t)(3 << 5 | 31), 0xD8, 0x5D, 0xC4};
    for (int i = 0; i < 4; i++) cut.e[128 + 120 + i] = hf[i];
    cut.e[130] = 127;
    CHECK(cut.range().min_hz == 0);
    // (an HDMI Forum block running past where the data blocks end, into the detailed timings: not read)
    Edid over(48, 240);
    over.hdmi_forum(48, 240);
    over.e[130] = (uint8_t)(over.at - 128 - 2);
    CHECK(over.range().min_hz == 0);
    // (a DisplayID extension first is passed over, the CTA-861 one after it read)
    Edid later(48, 240);
    later.hdmi_forum(48, 240);
    later.e.resize(384, 0);
    later.e[126] = 2;
    for (size_t i = 128; i < 256; i++) later.e[i + 128] = later.e[i], later.e[i] = 0;
    later.e[128] = 0x70;   // (DisplayID)
    CHECK(later.range().min_hz == 48 && later.range().max_hz == 240);
    // (and an HDMI Forum block inside the DisplayID extension is not read)
    Edid displayid(48, 240);
    displayid.hdmi_forum(48, 240);
    displayid.e[128] = 0x70;
    CHECK(displayid.range().min_hz == 0);

    // DisplayPort / eDP VRR range: DisplayID 2.0/2.1 Adaptive-Sync (0x2B) only, max encoded as max - 1.
    {
        auto dp = make_displayid_2b(0x20, 0x00, {sync_desc(0x05, 48, 165)});   // native + FAVT+AVT (mode 1)
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 48 && r.max_hz == 165);
    }
    {
        // High refresh (> 255 Hz), Native preferred over non-native descriptor.
        auto dp = make_displayid_2b(0x21, 0x00, {sync_desc(0x04, 30, 144), sync_desc(0x05, 48, 360)});
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 48 && r.max_hz == 360);
    }
    {
        // All-non-native falls back to first valid descriptor (also FAVT-only mode 0 accepted).
        auto dp = make_displayid_2b(0x20, 0x00, {sync_desc(0x00, 48, 120)});
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 48 && r.max_hz == 120);
    }
    {
        // Descriptor stride > 6 bytes via rev bits [6:4] = 2 (stride = 8).
        auto dp = make_displayid_2b(0x20, 0x20, {sync_desc(0x04, 40, 144), sync_desc(0x05, 48, 240)});
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 48 && r.max_hz == 240);
    }
    {
        // Adaptive-Sync 0x2B in a second DisplayID extension block is still found.
        auto dp = make_displayid_2b(0x20, 0x00, {sync_desc(0x05, 48, 180)}, 1);
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 48 && r.max_hz == 180);
    }
    {
        // Reserved operation modes (bits 3:2 == 2 or 3) are rejected.
        auto dp = make_displayid_2b(0x20, 0x00, {sync_desc(0x09, 48, 165), sync_desc(0x0D, 48, 240)});
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 0 && r.max_hz == 0);
    }
    {
        // DisplayID 1.x (0x12) is ignored.
        auto dp = make_displayid_2b(0x12, 0x00, {sync_desc(0x05, 48, 165)});
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 0 && r.max_hz == 0);
    }
    {
        // Malformed DisplayID section length (> 121 payload bytes) is rejected, not clamped.
        auto dp = make_displayid_2b(0x20, 0x00, {sync_desc(0x05, 48, 165)});
        dp[130] = 122;
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 0 && r.max_hz == 0);
    }
    {
        // Truncated 0x2B block payload is rejected safely.
        auto dp = make_displayid_2b(0x20, 0x00, {sync_desc(0x05, 48, 165)});
        dp[135] = 12;
        const auto r = edid_vrr::displayport(dp.data(), dp.size());
        CHECK(r.min_hz == 0 && r.max_hz == 0);
    }
    {
        // Negative: base EDID 0xFD range limits are NEVER used as a VRR range (fixed-refresh / VRR-off safety).
        std::vector<uint8_t> dp_only(128, 0);
        uint8_t* d = &dp_only[72];
        d[3] = 0xFD, d[4] = 0x02, d[5] = 48, d[6] = 45;
        CHECK(edid_vrr::displayport(dp_only.data(), dp_only.size()).min_hz == 0);
        Edid hdmi_off(30, 240);
        hdmi_off.hdmi_forum(0, 0);
        CHECK(edid_vrr::displayport(hdmi_off.e.data(), hdmi_off.e.size()).min_hz == 0);
    }
}
static void floors() {
    using namespace dlssg_pace;
    // (48 Hz, the floor measured, gives the measured hold)
    static_assert(toggle_for_floor(kFloorMeasuredHz) == kToggleUs);
    static_assert(kFloorLowHz <= kFloorMeasuredHz && kFloorMeasuredHz <= kFloorHighHz);
    // (the hold leaves the screen longer than the floor's longest frame, the same margin as at 48 Hz, and longer than a
    // frame at 60 fps)
    for (int hz = kFloorLowHz; hz <= kFloorHighHz; hz++) {
        const int64_t us = toggle_for_floor(hz);
        CHECK(us > 1000000 / hz && us - 1000000 / hz == kToggleUs - 1000000 / kFloorMeasuredHz);
        CHECK(us * 1000 > kFrame60);
    }
    CHECK(toggle_for_floor(kFloorLowHz) > toggle_for_floor(kFloorHighHz));
    // (outside the floors near the one measured, and with none: 0, the caller keeps kToggleUs)
    for (int hz : {0, 1, 24, 30, 36, kFloorLowHz - 1, kFloorHighHz + 1, 60, 120})
        CHECK(toggle_for_floor(hz) == 0);
}
int main() {
    edids();
    floors();
    std::puts("PASS: HDMI HF-VSDB and DisplayID 2.x Adaptive-Sync (0x2B) VRR ranges are read (never 0xFD), "
              "and the toggle's hold follows its floor near 48 Hz (22 ms at 48 Hz)");
    return 0;
}
