// The lists of a game's package that the renderer has bigger buffers for (game_lists.h says what they are; the programs'
// half is eden/shader_recompiler/ir_opt/list_pass.h). With no package, or one with no lists, every call here is one test.
#pragma once

#include "game_lists.h"
#include "vk_shader.h"

namespace lsvk::game_lists {

/// The running package's, from its start on. Null: none
extern const LsLists* given;
extern const LsListServices services;

/// The variant of the compute program with this code. Null: it has none
const LsVariant* variant_of(uint64_t code);
/// The key of a program's variant, or with own_lists false the program's: both can be in the caches
uint64_t variant_key(uint64_t stock, bool own_lists = true);
/// What the variants are made of, for the shader caches' stamp: 0 with no lists
uint64_t stamp();

/// The dispatches whose counts are at `indirect` run their variants, and `state` is what the package gave for them
bool taken(uint64_t indirect, LsState& state);
/// The draws whose counts are at `indirect` do: a variant wrote that list's records
bool filled(uint64_t indirect);

/// A list descriptor's buffer (shader_info.h IsListStorage): made, or made bigger, for a variant that fills it; for one that
/// reads it what there is. Null: the game's own is bound
VkDescriptorBufferInfo binding(uint64_t address, uint32_t encoded);
/// A program of the package's was dispatched, by its variant or not: the lists it stores to are the variant's or the game's
void dispatched(const NvnState& s, const Program& p, const LsVariant& variant, bool by_variant);
/// Once the package too is done with what that variant wrote: it is copied to a game's own that `drawn` found read, as much
/// as it has room for
void copy_out(VkCommandBuffer cmd, const NvnState& s, const Program& p);

/// A draw of a `filled` list, its program ready. The first whose program has no variant, and so reads the game's own records,
/// has them copied there before it (the open pass ends), and after each dispatch from then on
void drawn(VkCommandBuffer cmd, uint64_t indirect, const Program& p);

} // namespace lsvk::game_lists
