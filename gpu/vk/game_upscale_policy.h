/* Shared Game's own gameplay upscaling path policy (vk_shader.cpp, vk_draw.cpp, settings/caps.cpp). */
#pragma once

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstring>

#include "game_shaders.h"

namespace lsvk::game_upscale_policy {

/// The network the game's own upscale is at Render resolution twelfth `twelfth` (0 = Auto, 4..=12 = 33%..=100%): the effective one
/// (options.h effective_resolution_id), not the saved row, so Auto under host DRS is its stop and Game's own snapped steps count.
/// A fixed share's own, the full-size one from 83% (Game's own snaps 83% and 92% to 100%), else the one of any other size (75%,
/// Auto). 0: the game's package names none
inline uint64_t gameplay_key_for_resolution(int twelfth) {
    using game_shaders::Role;
    for (const auto& e : game_shaders::table().of(Role::UpscalerShare))
        if (e.values[0] == (float)twelfth) return e.key;
    const auto& others = game_shaders::table().of(twelfth >= 10 ? Role::UpscalerFull : Role::Upscaler);
    return others.empty() ? 0 : others[0].key;
}

inline bool key_matches_list(const char* list, const char* hex_key) {
    if (!list || !hex_key) return false;
    for (const char* q = list; *q;) {
        const char* e = q;
        while (*e && *e != ',') e++;
        const size_t n = (size_t)(e - q);
        if (n > 0 && *q != '-' && std::strncmp(hex_key, q, n) == 0) return true;
        q = *e ? e + 1 : e;
    }
    return false;
}

inline bool key_matches_uint64(const char* list, uint64_t key) {
    char hex[24];
    std::snprintf(hex, sizeof hex, "%016llx", (unsigned long long)key);
    return key_matches_list(list, hex);
}

/// Whether network `key` runs where networks are left out: RX_VK_NETWORK_KEEP's, or the game's own gameplay ones
inline bool key_kept(uint64_t key, const char* env_network_keep) {
    if (!env_network_keep) return game_shaders::table().roles({key}) & game_shaders::kGameplayUpscale;
    return std::strcmp(env_network_keep, "all") == 0 || key_matches_uint64(env_network_keep, key);
}

/// Whether the TAAU stand-in (vk_draw.cpp taau_stand_in) takes network `key`'s place: RX_VK_TAAU_KEYS's, or, where the GPU runs it
/// slowly or not at all, the game's spatial upscale
inline bool taau_takes(uint64_t key, const char* env_taau_keys, bool mma_software, bool no_f16) {
    if (env_taau_keys) return key_matches_uint64(env_taau_keys, key);
    // (a network's, whose input is encoded: a game that scales linear light has a plain shader for it)
    return (mma_software || no_f16) && game_shaders::table().find(game_shaders::Role::Upscaler, key) &&
           !game_shaders::table().find(game_shaders::Role::LinearInput, key);
}

/// Gameplay upscaling path for `Game's own` at the active resolution key.
enum class Path : uint8_t {
    Native = 0,     // native cooperative-matrix / WMMA16 network
    Software = 1,   // game's network running on software matrix multiplies
    Fallback = 2,   // network left out (upscale_stub) or replaced at dispatch (taau_stand_in)
};

struct Inputs {
    bool native_mma = false;
    bool mma_software = false;
    bool networks_left_out = false;
    bool mma_wmma16 = false;
    bool wmma16_fits = true;   // (false: this program failed the fit check when it was translated, in this run or an earlier one)
    bool cached_left_out = false;
    bool no_f16 = false;
    bool shader_f16 = false;
    bool push_descriptor = true;
    const char* env_network_keep = nullptr;
    const char* env_taau_keys = nullptr;
};

/// vk_shader.cpp's gate: whether a cooperative-matrix network is left out (causing upscale_stub fallback)
inline bool network_left_out(bool kept, const Inputs& in) {
    return (!kept && (in.mma_software || (in.networks_left_out && !(in.mma_wmma16 && in.wmma16_fits)))) ||
           in.no_f16 || !in.shader_f16;
}

/// Whether vk_shader.cpp leaves the cooperative-matrix network `key` out (causing upscale_stub fallback).
inline bool shader_leaves_out(uint64_t key, const Inputs& in) {
    return !in.native_mma || in.cached_left_out || network_left_out(key_kept(key, in.env_network_keep), in);
}

/// Whether vk_draw.cpp taau_stand_in replaces `key` at dispatch time.
inline bool taau_replaces(uint64_t key, const Inputs& in) {
    return in.push_descriptor && taau_takes(key, in.env_taau_keys, in.mma_software, in.no_f16);
}

/// Exact renderer path classification for gameplay network `key`.
inline Path classify(uint64_t key, const Inputs& in) {
    if (shader_leaves_out(key, in) || taau_replaces(key, in)) return Path::Fallback;
    if (in.mma_software || (in.mma_wmma16 && !in.wmma16_fits)) return Path::Software;
    return Path::Native;
}

/// Exact renderer decision for whether gameplay network `key` falls back instead of running the game's own network.
inline bool uses_fallback(uint64_t key, const Inputs& in) {
    return classify(key, in) == Path::Fallback;
}

} // namespace lsvk::game_upscale_policy
