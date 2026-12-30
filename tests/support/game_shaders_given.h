// A check's own list of a game's shader programs (gpu/vk/game_shaders.h), given as the builder gives a game its package's, and
// the renderer's program_roles over the check's own Program (its key alone).
#pragma once
#include "check.h"
#include "gpu/vk/game_shaders.h"

namespace game_shaders = lsvk::game_shaders;

/// Set for the process: a check's static, made before the list's first use
struct GameShadersGiven : ScopedEnv {
  explicit GameShadersGiven(const char* list) : ScopedEnv("LONGSHOT_GAME_SHADERS", list) {}
};

template <class Program>
uint32_t program_roles(const Program& p) {
  return game_shaders::table().roles({p.key});
}
