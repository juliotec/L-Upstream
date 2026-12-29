// The constants a command buffer pushes (nvnCommandBufferPushGraphicsConstants, PushComputeConstants), kept in the state its
// draws and dispatches are made with: NvnState's gfx_push and cs_push.
#pragma once
#include <algorithm>
#include <cstdint>
#include <cstring>

namespace lsvk {

/// The constant bank a graphics program reads what was pushed from, from its first byte. (A compute program has them in its
/// driver bank, c0 from 0x10: vk_bank.cpp.)
inline constexpr uint32_t kGraphicsPushBank = 24;

struct PushArea {
    uint8_t bytes[0x400]{};
    uint32_t n = 0;   // the end of the last byte pushed

    /// `size` bytes pushed at `offset`; whether a program now reads anything else. A push past the area is left out.
    bool push(uint32_t offset, uint32_t size, const uint8_t* src) {
        const uint64_t end = (uint64_t)offset + size;
        if (!size || end > sizeof bytes) return false;
        if (end <= n && !std::memcmp(bytes + offset, src, size)) return false;
        std::memcpy(bytes + offset, src, size);
        n = std::max(n, (uint32_t)end);
        return true;
    }
    /// The word at `offset`: 0 where nothing was pushed
    uint32_t word(uint32_t offset) const {
        uint32_t v = 0;
        if ((uint64_t)offset + 4 <= n) std::memcpy(&v, bytes + offset, 4);
        return v;
    }
};

} // namespace lsvk
