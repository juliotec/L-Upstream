// (longshot) The VRR range a screen announces in its EDID, for the toggle's hold under Streamline's DLSS Frame Gen
// (dlssg_pace.h toggle_for_floor, vk_dlssg.cpp). On HDMI the range is the HDMI Forum's vendor-specific data block
// (HF-VSDB, OUI C4-5D-D8) in a CTA-861 extension: VRRmin the low 6 bits of the block's 9th byte counting the OUI's first,
// VRRmax the two high bits of that byte then the 10th. VRRmax 0 is valid and leaves the top to the video mode, as Linux's
// amdgpu reads it ("drm/amd/display: Support HDMI VRRmax=0"); HDMI 2.1's own text, not public, was not read. On DisplayPort
// the range is DisplayID 2.0/2.1's Adaptive-Sync Data Block (tag 0x2B in an EDID 0x70 extension), where max refresh is
// encoded as max - 1. Base EDID 0xFD range limits are never used: fixed-refresh displays and screens with VRR off in their
// own menu still report non-zero bounds there. DisplayID section checksums are omitted (matching hdmi_forum's EDID check).
// Nothing of Windows here: gpu/vk/tests/dlssg/edid_vrr.cpp checks it on made-up EDIDs.
#pragma once

#include <cstddef>
#include <cstdint>

namespace lsvk::edid_vrr {

struct Range {
    int min_hz = 0, max_hz = 0;   // (min 0: none. max 0 with a min: no top of its own, the video mode's)
};

/// The HF-VSDB's VRR range of an EDID (its 128-byte blocks, the base one first): none without a CTA-861 extension holding
/// the block, with VRRmin 0 (the screen's VRR off), or with a VRRmax not 0 and not above VRRmin
inline Range hdmi_forum(const uint8_t* e, size_t n) {
    if (!e) return {};
    for (size_t b = 128; b + 128 <= n; b += 128) {
        const uint8_t* x = e + b;
        if (x[0] != 0x02) continue;   // (CTA-861)
        const size_t end = x[2] < 128 ? x[2] : 127;   // (the data blocks end where the detailed timings start)
        for (size_t i = 4; i < end;) {
            const int tag = x[i] >> 5, len = x[i] & 31;
            const uint8_t* p = x + i + 1;
            if (i + 1 + (size_t)len > end) break;   // (a block running into the detailed timings)
            if (tag == 3 && len >= 10 && (p[0] | p[1] << 8 | p[2] << 16) == 0xC45DD8) {
                const int lo = p[8] & 0x3F, hi = (p[8] >> 6) << 8 | p[9];
                if (lo > 0 && (hi == 0 || hi > lo)) return {lo, hi};
                return {};
            }
            i += 1 + (size_t)len;
        }
    }
    return {};
}

/// DisplayPort / eDP Adaptive-Sync range from DisplayID 2.0/2.1 extensions (tag 0x70, Adaptive-Sync Data Block 0x2B).
/// Prefers a native-panel descriptor (byte 0 bit 0) and rejects malformed section lengths (> 121 payload bytes) and
/// reserved operation modes (byte 0 bits 3:2 > 1). Per VESA DisplayID 2.0/2.1, max refresh is stored as max - 1.
/// Never falls back to base EDID 0xFD range limits.
inline Range displayport(const uint8_t* e, size_t n) {
    if (!e) return {};
    Range fallback;
    for (size_t b = 128; b + 128 <= n; b += 128) {
        const uint8_t* x = e + b;
        if (x[0] != 0x70 || (x[1] >> 4) != 2) continue;   // (DisplayID 2.x)
        if (x[2] > 121) continue;   // (5-byte header + <=121 payload + DisplayID checksum + EDID checksum == 128)
        const size_t end = 5 + (size_t)x[2];
        for (size_t i = 5; i + 3 <= end;) {
            const uint8_t tag = x[i], rev = x[i + 1], len = x[i + 2];
            if (i + 3 + (size_t)len > end) break;
            if (tag == 0x2B && len >= 6) {
                const size_t desc_bytes = (size_t)((rev >> 4) & 7) + 6;
                for (size_t d = 0; d + desc_bytes <= len; d += desc_bytes) {
                    const uint8_t* p = x + i + 3 + d;
                    const int op_mode = (p[0] >> 2) & 0x03;
                    if (op_mode > 1) continue;   // (reserved Adaptive-Sync operation mode)
                    const int lo = p[2];
                    const int hi = (((p[4] & 0x03) << 8) | p[3]) + 1;
                    if (lo > 0 && hi > lo) {
                        if (p[0] & 0x01) return {lo, hi};
                        if (!fallback.min_hz) fallback = {lo, hi};
                    }
                }
            }
            i += 3 + (size_t)len;
        }
    }
    return fallback;
}

}  // namespace lsvk::edid_vrr
