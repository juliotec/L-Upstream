// The replay uses bytes 0..31 for rescaling and render area, 48..95 for addresses and mesh fallback.
// Keep all three rows inside Vulkan's guaranteed 128 bytes, including on the mesh fallback.
#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>

namespace base_colour_push {
constexpr uint32_t first = 32, rest = 96, end = 128;
constexpr uint32_t offset(uint32_t i) { return i < 4 ? first + 4 * i : rest + 4 * (i - 4); }

inline void write(uint8_t* data, const float* colours) {
    std::memcpy(data + first, colours, 16);
    std::memcpy(data + rest, colours + 4, 32);
}
}   // namespace base_colour_push

/// A program's base colour layers (base_colour_spirv.h): up to four parts of its material, each a band of its colours that
/// takes a colour of its own. The bands' shapes are put in the patched program (a new shape is a new variant); the
/// colours are pushed at each draw, so a colour changes with no new shader. Nothing of Vulkan here.
struct BaseColour {
    static constexpr uint32_t kLayers = 4, kShape = 9;
    uint32_t layers = 0;
    /// Each layer's band: the part's brightness B, its hue direction (cos, sin), the cosines of the full and the zero-weight
    /// half-widths, the chroma ramp's floor and full (0..1 sRGB units), the lightness window's low and high
    float shape[kLayers][kShape]{};
    /// Each layer's colour, linear red, green, blue: the twelve pushed numbers. A red below 0 is the layer off (the game's
    /// own colour there); a layer not made is off
    float colour[kLayers * 3] = {-1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1};
    /// Of the layers' shapes and their number: which patched program draws them (never 0 once a layer is added)
    uint64_t shape_hash = 0;

    /// Whether any layer shows a colour: with none the part is drawn with the game's own program
    bool on() const {
        for (uint32_t i = 0; i < layers; i++)
            if (colour[3 * i] >= 0) return true;
        return false;
    }

    /// A hook's twelve numbers (gfx_programs.rs base_colour_tint: colour 0..2, then its band) as one more layer; false when
    /// the program has every layer it can take
    bool add(const float tint[12]) {
        if (layers == kLayers) return false;
        std::memcpy(shape[layers], tint + 3, sizeof shape[layers]);
        std::memcpy(colour + 3 * layers, tint, 12);
        layers++;
        uint64_t h = 0xcbf29ce484222325ull ^ layers;
        const auto* b = reinterpret_cast<const unsigned char*>(shape);
        for (size_t i = 0; i < layers * sizeof shape[0]; i++) h = (h ^ b[i]) * 0x100000001b3ull;
        shape_hash = h ? h : 1;
        return true;
    }
};
