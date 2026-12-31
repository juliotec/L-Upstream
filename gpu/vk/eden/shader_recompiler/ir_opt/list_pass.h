// SPDX-License-Identifier: GPL-3.0-or-later
// (longshot) The variants of a game's programs whose lists have more room than the game's (gpu/vk/game_lists.h: which lists
// and how a program uses them is the running game's package's to say; vk_game_lists.cpp has the buffers).
//
// A list's header stays where the game has it: the game resets it and starts its work from it. The records move:
//  - a program that fills a list or is given one stores to a new storage descriptor, one of the renderer's own
//    (shader_info.h IsListStorage), bound to a buffer found by the guest address the game's descriptor names;
//  - a program that reads one loads through another, bound to that buffer when there is one and to the game's own otherwise;
//  - every room comes from the descriptor's length at run time, so a list that grew or could not is held to what it has.
// Every edit is checked first: a program that does not look as the package says is left as it is.
#pragma once

#include <algorithm>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "game_lists.h"
#include "shader_recompiler/frontend/ir/basic_block.h"
#include "shader_recompiler/frontend/ir/program.h"
#include "shader_recompiler/frontend/ir/value.h"
#include "shader_recompiler/shader_info.h"

namespace Shader::Optimization {
namespace list_detail {

static_assert(ListStorageList(ListStorageOffset(0, LS_MOST_LISTS - 1, true)) == LS_MOST_LISTS - 1, "a descriptor names any list");
inline constexpr u32 kBeside = 64;   // (a list's bytes beside its records)

/// The constant-bank word an address's low half comes from: c0+offset, through GetCbufU32 or GetCbufU32x2's first half
inline std::optional<u32> CbufLo(IR::Value v) {
    v = v.Resolve();
    if (v.IsImmediate()) return std::nullopt;
    const IR::Inst* inst = v.InstRecursive();
    const auto c0_imm = [](const IR::Inst* g) -> std::optional<u32> {
        const IR::Value bank = g->Arg(0).Resolve(), off = g->Arg(1).Resolve();
        if (!bank.IsImmediate() || bank.U32() != 0 || !off.IsImmediate()) return std::nullopt;
        return off.U32();
    };
    if (inst->GetOpcode() == IR::Opcode::GetCbufU32) return c0_imm(inst);
    if (inst->GetOpcode() == IR::Opcode::CompositeExtractU32x2) {
        const IR::Value idx = inst->Arg(1).Resolve();
        const IR::Value g = inst->Arg(0).Resolve();
        if (!idx.IsImmediate() || idx.U32() != 0 || g.IsImmediate()) return std::nullopt;
        if (g.InstRecursive()->GetOpcode() == IR::Opcode::GetCbufU32x2) return c0_imm(g.InstRecursive());
    }
    return std::nullopt;
}

/// A storage access's offset, as the storage buffer pass writes it: ISub32(address low half, BitwiseAnd32(c0 word, mask)).
/// A header access's address is the c0 word plus constants; a record's anything else
struct Offset {
    bool ok = false;
    u32 orig = 0;      // the descriptor's c0 offset the base comes from
    u32 mask = 0;
    bool header = false;
    u32 header_at = 0;
};
inline Offset ClassifyOffset(IR::Value v) {
    Offset o;
    v = v.Resolve();
    if (v.IsImmediate()) return o;
    const IR::Inst* sub = v.InstRecursive();
    if (sub->GetOpcode() != IR::Opcode::ISub32) return o;
    const IR::Value m = sub->Arg(1).Resolve();
    if (m.IsImmediate() || m.InstRecursive()->GetOpcode() != IR::Opcode::BitwiseAnd32) return o;
    const IR::Inst* and_inst = m.InstRecursive();
    const IR::Value mask = and_inst->Arg(1).Resolve();
    const std::optional<u32> orig = CbufLo(and_inst->Arg(0));
    if (!mask.IsImmediate() || !orig) return o;
    IR::Value x = sub->Arg(0).Resolve();
    u32 acc = 0;
    while (!x.IsImmediate() && x.InstRecursive()->GetOpcode() == IR::Opcode::IAdd32 &&
           x.InstRecursive()->Arg(1).Resolve().IsImmediate()) {
        acc += x.InstRecursive()->Arg(1).Resolve().U32();
        x = x.InstRecursive()->Arg(0).Resolve();
    }
    const std::optional<u32> lo = CbufLo(x);
    o.ok = true, o.orig = *orig, o.mask = mask.U32();
    o.header = lo && *lo == *orig;
    o.header_at = o.header ? acc : 0;
    return o;
}

enum class Kind { Load, Write, Atomic, Other };
inline Kind StorageKind(IR::Opcode op) {
    switch (op) {
    case IR::Opcode::LoadStorageU8: case IR::Opcode::LoadStorageS8: case IR::Opcode::LoadStorageU16:
    case IR::Opcode::LoadStorageS16: case IR::Opcode::LoadStorage32: case IR::Opcode::LoadStorage64:
    case IR::Opcode::LoadStorage128:
        return Kind::Load;
    case IR::Opcode::WriteStorageU8: case IR::Opcode::WriteStorageS8: case IR::Opcode::WriteStorageU16:
    case IR::Opcode::WriteStorageS16: case IR::Opcode::WriteStorage32: case IR::Opcode::WriteStorage64:
    case IR::Opcode::WriteStorage128:
        return Kind::Write;
    default:
        break;
    }
    const std::string_view name{IR::NameOf(op)};
    if (name.starts_with("StorageAtomic")) return Kind::Atomic;
    return Kind::Other;
}
inline IR::Type StorageType(IR::Opcode op) {
    switch (op) {
    case IR::Opcode::LoadStorage64: case IR::Opcode::WriteStorage64: return IR::Type::U32x2;
    case IR::Opcode::LoadStorage128: case IR::Opcode::WriteStorage128: return IR::Type::U32x4;
    default: return IR::Type::U32;
    }
}

/// What a program does through one storage binding
struct Binding {
    std::vector<IR::Inst*> record_loads, record_writes;
    std::vector<IR::Inst*> header_loads, header_atomics;
    int count_loads = 0;
    bool odd = false;   // an access of another form, or a record atomic, or another base
    IR::Inst* umax = nullptr;   // the header's group count (StorageAtomicUMax32 at +0)
};
inline std::vector<Binding> Bindings(IR::Program& program, const Info& info) {
    std::vector<Binding> b(info.storage_buffers_descriptors.size());
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions()) {
            const Kind kind = StorageKind(inst.GetOpcode());
            if (kind == Kind::Other) continue;
            const IR::Value bv = inst.Arg(0).Resolve();
            if (!bv.IsImmediate() || bv.U32() >= b.size()) {
                for (Binding& x : b) x.odd = true;   // (a binding not known here: touch nothing)
                continue;
            }
            Binding& x = b[bv.U32()];
            const Offset o = ClassifyOffset(inst.Arg(1));
            if (!o.ok || o.orig != info.storage_buffers_descriptors[bv.U32()].cbuf_offset) {
                x.odd = true;
                continue;
            }
            if (o.header) {
                if (kind == Kind::Load) {
                    x.header_loads.push_back(&inst);
                    if (o.header_at == 12 && inst.GetOpcode() == IR::Opcode::LoadStorage32) x.count_loads++;
                } else if (kind == Kind::Atomic) {
                    x.header_atomics.push_back(&inst);
                    if (inst.GetOpcode() == IR::Opcode::StorageAtomicUMax32 && o.header_at == 0) x.umax = &inst;
                } else {
                    x.odd = true;
                }
            } else if (kind == Kind::Load) {
                x.record_loads.push_back(&inst);
            } else if (kind == Kind::Write) {
                x.record_writes.push_back(&inst);
            } else {
                x.odd = true;
            }
        }
    return b;
}

/// The instructions `Identity #imm` and `UMin32 x, #imm`, in program order
inline std::vector<IR::Inst*> Identities(IR::Program& program, u32 imm) {
    std::vector<IR::Inst*> r;
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions())
            if (inst.GetOpcode() == IR::Opcode::Identity && inst.Arg(0).IsImmediate() && inst.Arg(0).U32() == imm)
                r.push_back(&inst);
    return r;
}
inline std::vector<IR::Inst*> UMins(IR::Program& program, u32 imm) {
    std::vector<IR::Inst*> r;
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions())
            if (inst.GetOpcode() == IR::Opcode::UMin32 && inst.Arg(1).IsImmediate() && inst.Arg(1).U32() == imm) r.push_back(&inst);
    return r;
}
/// Whether `from`'s value is computed from `target` (through at most `depth` instructions, not through a phi)
inline bool ComesFrom(IR::Value from, const IR::Inst* target, int depth, std::vector<const IR::Inst*>& seen) {
    from = from.Resolve();
    if (from.IsImmediate()) return false;
    const IR::Inst* inst = from.InstRecursive();
    if (inst == target) return true;
    if (depth == 0 || inst->GetOpcode() == IR::Opcode::Phi) return false;
    if (std::find(seen.begin(), seen.end(), inst) != seen.end()) return false;
    seen.push_back(inst);
    for (size_t i = 0; i < inst->NumArgs(); i++)
        if (ComesFrom(inst->Arg(i), target, depth - 1, seen)) return true;
    return false;
}
inline bool ComesFrom(IR::Value from, const IR::Inst* target, int depth) {
    std::vector<const IR::Inst*> seen;
    return ComesFrom(from, target, depth, seen);
}

/// Index of each instruction in program order
inline size_t OrderOf(IR::Program& program, const IR::Inst* target) {
    size_t n = 0;
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions()) {
            if (&inst == target) return n;
            n++;
        }
    return SIZE_MAX;
}

/// A list descriptor (shader_info.h IsListStorage) put before the tables (count > 1): the SPIR-V back end numbers its single
/// buffers by their place among the single ones (spirv_emit_context.cpp DefineSsbos), the IR by their place in the list, which
/// agree while the tables come last. Its index, or nullopt when there is no room or a binding past it is in use
inline std::optional<u32> AddList(Info& info, u32 orig, const LsRecords& use, bool made, u32 used_bindings) {
    auto& descs = info.storage_buffers_descriptors;
    if (descs.size() >= Info::MAX_SSBOS) return std::nullopt;
    size_t at = 0;
    while (at < descs.size() && descs[at].count <= 1) at++;
    if (used_bindings > at) return std::nullopt;
    descs.insert(descs.begin() + static_cast<std::ptrdiff_t>(at),
                 StorageBufferDescriptor{
                     .cbuf_index = 0,
                     .cbuf_offset = ListStorageOffset(orig, use.list, made),
                     .count = 1,
                     .is_written = made,
                 });
    return static_cast<u32>(at);
}
inline u32 UsedBindings(IR::Program& program) {
    u32 n = 0;
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions())
            if (StorageKind(inst.GetOpcode()) != Kind::Other && inst.Arg(0).IsImmediate()) n = std::max(n, inst.Arg(0).U32() + 1);
    return n;
}

/// The whole records in a bound list descriptor: its range less the address's place in it (a binding begins at an aligned
/// address) and what a list has beside its records. The game's own buffer bound there gives its own room back
inline IR::Value RuntimeRoom(IR::Program& program, IR::Inst* before, u32 binding, u32 orig, u32 mask, u32 stride, u32 less) {
    IR::Block* owner = nullptr;
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions())
            if (&inst == before) owner = block;
    if (!owner) return IR::Value{0u};
    const IR::Block::iterator at = owner->Instructions().iterator_to(*before);
    const auto add = [&](IR::Opcode op, std::initializer_list<IR::Value> args) -> IR::Value {
        return IR::Value{&*owner->PrependNewInst(at, op, args)};
    };
    const IR::Value length = add(IR::Opcode::StorageBufferLength, {IR::Value{binding}});
    const IR::Value low = add(IR::Opcode::GetCbufU32, {IR::Value{0u}, IR::Value{orig}});
    const IR::Value unaligned = add(IR::Opcode::BitwiseAnd32, {low, IR::Value{~mask}});
    const IR::Value prefix = add(IR::Opcode::IAdd32, {unaligned, IR::Value{kBeside}});
    const IR::Value at_least_prefix = add(IR::Opcode::UMax32, {length, prefix});
    const IR::Value bytes = add(IR::Opcode::ISub32, {at_least_prefix, prefix});
    IR::Value room = add(IR::Opcode::UDiv32, {bytes, IR::Value{stride}});
    if (less) {
        room = add(IR::Opcode::UMax32, {room, IR::Value{less}});
        room = add(IR::Opcode::ISub32, {room, IR::Value{less}});
    }
    program.info.used_storage_buffer_types |= IR::Type::U32;
    return room;
}

// ---- LsPoint: a distance measured from another point ----

inline bool IsWord(IR::Value value, u32 bank, u32 offset) {
    value = value.Resolve();
    if (value.IsImmediate()) return false;
    const auto* inst = value.InstRecursive();
    return inst->GetOpcode() == IR::Opcode::GetCbufF32 && inst->Arg(0).IsImmediate() && inst->Arg(0).U32() == bank &&
           inst->Arg(1).IsImmediate() && inst->Arg(1).U32() == offset;
}
struct Term {
    IR::Value value;
    u32 axes;   // (which of the point's words it is made of)
};
/// `value` made again before `at` with the point's three words read from the list's buffer
inline Term CopyFromPoint(IR::Block& block, IR::Block::iterator at, IR::Value value, const LsPoint& point, u32 list,
                          std::vector<std::pair<const IR::Inst*, Term>>& copies, int depth) {
    value = value.Resolve();
    if (value.IsImmediate() || depth == 0) return {value, 0};
    const auto* inst = value.InstRecursive();
    const auto found = std::find_if(copies.begin(), copies.end(), [inst](const auto& copy) { return copy.first == inst; });
    if (found != copies.end()) return found->second;
    using O = IR::Opcode;
    switch (inst->GetOpcode()) {
    case O::GetCbufF32:
        for (u32 axis = 0; axis < 3; ++axis) {
            if (!IsWord(value, point.bank, point.from + 4 * axis)) continue;
            const auto load = block.PrependNewInst(at, O::LoadStorage32, {IR::Value{list}, IR::Value{4 * axis}});
            const auto word = block.PrependNewInst(at, O::BitCastF32U32, {IR::Value{&*load}});
            const Term term{IR::Value{&*word}, 1u << axis};
            copies.emplace_back(inst, term);
            return term;
        }
        return {value, 0};
    case O::FPAdd32:
    case O::FPMul32:
    case O::FPFma32:
    case O::FPRecip32:
    case O::BitCastF32U32:
    case O::BitCastU32F32:
    case O::BitwiseXor32: break;
    default: return {value, 0};
    }
    IR::Value args[3];
    u32 axes = 0;
    for (size_t i = 0; i < inst->NumArgs(); ++i) {
        const Term arg = CopyFromPoint(block, at, inst->Arg(i), point, list, copies, depth - 1);
        args[i] = arg.value;
        axes |= arg.axes;
    }
    if (!axes) return {value, 0};
    const auto copy = block.PrependNewInst(at, *inst);
    for (size_t i = 0; i < inst->NumArgs(); ++i) copy->SetArg(i, args[i]);
    const Term term{IR::Value{&*copy}, axes};
    copies.emplace_back(inst, term);
    return term;
}
/// The distance is copied, not changed where it is: a program may share the differences it is made of with other tests
inline void MeasureFromPoint(IR::Program& program, const LsPoint& point, u32 list) {
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions()) {
            if (inst.GetOpcode() != IR::Opcode::FPFma32 || !IsWord(inst.Arg(1), point.bank, point.scale) ||
                !IsWord(inst.Arg(2), point.bank, point.bias)) continue;
            const auto at = block->Instructions().iterator_to(inst);
            std::vector<std::pair<const IR::Inst*, Term>> copies;
            const Term distance = CopyFromPoint(*block, at, inst.Arg(0), point, list, copies, 16);
            if (distance.axes == 0b111) inst.SetArg(0, distance.value);
        }
}

// ---- the pass ----

struct GlobalWrite {
    IR::Block* block;
    IR::Inst* inst;
    IR::Value lo;
    u32 extra;   // (the constant added to a record's address for its later words)
};
/// One use of a list, as the program has it
struct Found {
    const LsRecords* use;
    const LsList* list;
    u32 orig = 0, mask = 0;
    IR::Inst *guard = nullptr, *count = nullptr;   // (the compare with the room; the header's group count held to it)
    std::vector<IR::Inst*> loads;
    std::vector<GlobalWrite> stores;
    u32 room() const { return list->records - use->less; }
};

inline std::string FindRead(Found& f, std::vector<Binding>& bindings, const Info& info) {
    const Binding* read = nullptr;
    for (size_t i = 0; i < bindings.size(); i++) {
        const auto& d = info.storage_buffers_descriptors[i];
        Binding& x = bindings[i];
        if (d.count != 1 || d.cbuf_index != 0 || x.odd) continue;
        if (f.use->at != LS_LIST_READ && d.cbuf_offset != f.use->at) continue;
        if (x.count_loads != 1 || x.record_loads.empty() || !x.record_writes.empty() || !x.header_atomics.empty()) continue;
        if (read) return "two lists read";
        read = &x, f.orig = d.cbuf_offset;
    }
    if (!read) return "no list read";
    const Offset records = ClassifyOffset(read->record_loads[0]->Arg(1));
    if (!records.ok) return "a read list's record offset is not as expected";
    f.mask = records.mask, f.loads = read->record_loads;
    return {};
}

/// The header of a list that is filled: the binding whose group count is a StorageAtomicUMax32 at its start
inline std::string FindFilled(IR::Program& program, Found& f, std::vector<Binding>& bindings, const Info& info) {
    const Binding* header = nullptr;
    for (size_t i = 0; i < bindings.size(); i++) {
        const auto& d = info.storage_buffers_descriptors[i];
        if (d.cbuf_index == 0 && d.count == 1 && d.cbuf_offset == f.use->at) header = &bindings[i];
    }
    if (!header) return "a filled list was not found";
    if (header->odd || !header->record_loads.empty() || !header->record_writes.empty() || !header->umax)
        return "a filled list's header is not as expected";
    f.orig = f.use->at;
    for (IR::Inst* a : header->header_atomics) f.mask = ClassifyOffset(a->Arg(1)).mask;
    if (!f.mask) return "no mask";
    for (IR::Inst* u : UMins(program, f.list->records))
        if (ComesFrom(header->umax->Arg(2), u, 16)) {
            if (f.count) return "a filled list's count is held twice";
            f.count = u;
        }
    return f.count ? "" : "a filled list's count was not found";
}

/// The records' stores: WriteGlobal through PackUint2x32(CompositeConstructU32x2(lo, hi)), lo = IAdd32(the c0 word's low, x),
/// some through IAdd64(that, a constant inside the record). Stores to an address of c0 that is no list of the package's, and
/// one through a pointer chosen before (both halves a phi), stay on the game's. Any other: the program is not known
inline std::string FindStores(IR::Program& program, std::vector<Found>& uses) {
    for (IR::Block* block : program.blocks)
        for (IR::Inst& inst : block->Instructions()) {
            const IR::Opcode op = inst.GetOpcode();
            if (op != IR::Opcode::WriteGlobal32 && op != IR::Opcode::WriteGlobal64) continue;
            IR::Value a = inst.Arg(0).Resolve();
            u64 extra = 0;
            if (!a.IsImmediate() && a.InstRecursive()->GetOpcode() == IR::Opcode::IAdd64) {
                const IR::Value k = a.InstRecursive()->Arg(1).Resolve();
                if (!k.IsImmediate() || k.Type() != IR::Type::U64) return "a store of another form";
                extra = k.U64();
                a = a.InstRecursive()->Arg(0).Resolve();
            }
            if (a.IsImmediate() || a.InstRecursive()->GetOpcode() != IR::Opcode::PackUint2x32) return "a store of another form";
            const IR::Value c = a.InstRecursive()->Arg(0).Resolve();
            if (c.IsImmediate() || c.InstRecursive()->GetOpcode() != IR::Opcode::CompositeConstructU32x2) return "a store of another form";
            const IR::Value lo = c.InstRecursive()->Arg(0).Resolve(), hi = c.InstRecursive()->Arg(1).Resolve();
            const auto phi = [](IR::Value v) { return !v.IsImmediate() && v.InstRecursive()->GetOpcode() == IR::Opcode::Phi; };
            if (phi(lo) && phi(hi) && !extra) continue;
            std::optional<u32> base;
            if (!lo.IsImmediate() && lo.InstRecursive()->GetOpcode() == IR::Opcode::IAdd32) {
                base = CbufLo(lo.InstRecursive()->Arg(0));
                if (!base) base = CbufLo(lo.InstRecursive()->Arg(1));
            }
            if (!base) return "a store to an address not known";
            for (Found& f : uses)
                if (f.use->stores && f.use->at == *base) {
                    if (extra >= f.list->stride) return "a store past its record";
                    f.stores.push_back({block, &inst, lo, static_cast<u32>(extra)});
                }
        }
    for (const Found& f : uses)
        if (f.stores.size() != f.use->stores) return "a filled list's stores are not as expected";
    return {};
}

/// The compare with the room that lets a list's stores run: the last one before them, and none between them
inline std::string FindGuards(IR::Program& program, std::vector<Found>& uses) {
    for (Found& f : uses) {
        const std::vector<IR::Inst*> guards = Identities(program, f.room());
        const auto same = std::count_if(uses.begin(), uses.end(), [&](const Found& o) { return o.room() == f.room(); });
        if (guards.size() != static_cast<size_t>(same)) return "the compares with a list's room are not as expected";
        if (!f.use->stores) {
            if (same != 1) return "a read list's room is another's too";
            f.guard = guards[0];
            continue;
        }
        size_t first = SIZE_MAX, last = 0;
        for (const GlobalWrite& w : f.stores) {
            const size_t at = OrderOf(program, w.inst);
            first = std::min(first, at), last = std::max(last, at);
        }
        for (IR::Inst* g : guards) {
            const size_t at = OrderOf(program, g);
            if (at < first) f.guard = g;
            else if (at < last) return "a compare with a list's room is among its stores";
        }
        if (!f.guard) return "a filled list's stores have no compare with its room before them";
    }
    for (const Found& f : uses)
        for (const Found& o : uses)
            if (&f != &o && (f.guard == o.guard || (f.count && f.count == o.count))) return "two lists share a compare with their room";
    return {};
}

inline void MoveLoads(Info& info, const Found& f, u32 binding) {
    for (IR::Inst* inst : f.loads) {
        inst->SetArg(0, IR::Value{binding});
        info.used_storage_buffer_types |= StorageType(inst->GetOpcode());
    }
}
inline void MoveStores(Info& info, const Found& f, u32 binding) {
    for (const GlobalWrite& w : f.stores) {
        const IR::Block::iterator it = w.block->Instructions().iterator_to(*w.inst);
        const auto add = [&](IR::Opcode op, std::initializer_list<IR::Value> args) { return IR::Value{&*w.block->PrependNewInst(it, op, args)}; };
        const IR::Value lo = w.extra ? add(IR::Opcode::IAdd32, {w.lo, IR::Value{w.extra}}) : w.lo;
        const IR::Value word = add(IR::Opcode::GetCbufU32, {IR::Value{0u}, IR::Value{f.orig}});
        const IR::Value base = add(IR::Opcode::BitwiseAnd32, {word, IR::Value{f.mask}});
        const IR::Value offset = add(IR::Opcode::ISub32, {lo, base});
        const bool wide = w.inst->GetOpcode() == IR::Opcode::WriteGlobal64;
        add(wide ? IR::Opcode::WriteStorage64 : IR::Opcode::WriteStorage32, {IR::Value{binding}, offset, w.inst->Arg(1)});
        info.used_storage_buffer_types |= wide ? IR::Type::U32x2 : IR::Type::U32;
        w.inst->Invalidate();
    }
}

} // namespace list_detail

/// Makes the program `variant`'s: "" when it is, else why the program was left as it is
inline std::string MoveLists(IR::Program& program, const LsLists& lists, const LsVariant& variant) {
    using namespace list_detail;
    Info& info = program.info;
    std::vector<Found> uses;
    for (u32 i = 0; i < variant.records_n; i++) uses.push_back({&variant.records[i], &lists.lists[variant.records[i].list]});
    // (the cheap question first: a mesh program with no such constant is none of the package's)
    for (const Found& f : uses)
        if (Identities(program, f.room()).empty()) return "no compare with a list's room";
    std::vector<Binding> bindings = Bindings(program, info);
    for (Found& f : uses)
        if (std::string why = f.use->stores ? FindFilled(program, f, bindings, info) : FindRead(f, bindings, info); !why.empty()) return why;
    const bool fills = std::any_of(uses.begin(), uses.end(), [](const Found& f) { return f.use->stores != 0; });
    if (fills)
        if (std::string why = FindStores(program, uses); !why.empty()) return why;
    if (std::string why = FindGuards(program, uses); !why.empty()) return why;

    const auto before = info.storage_buffers_descriptors;
    const u32 used = UsedBindings(program);
    std::vector<u32> bound;
    for (const Found& f : uses) {
        const auto at = AddList(info, f.orig, *f.use, variant.tag != nullptr, used);
        if (!at) return info.storage_buffers_descriptors = before, "no room for a descriptor";
        bound.push_back(*at);
    }
    for (size_t i = 0; i < uses.size(); i++) {
        const Found& f = uses[i];
        MoveLoads(info, f, bound[i]);
        MoveStores(info, f, bound[i]);
        const auto room = [&](IR::Inst* at, u32 less) { return RuntimeRoom(program, at, bound[i], f.orig, f.mask, f.list->stride, less); };
        if (f.count) f.count->SetArg(1, room(f.count, 0));
        f.guard->SetArg(0, room(f.guard, f.use->less));
        if (variant.point && !f.use->stores) MeasureFromPoint(program, *variant.point, bound[i]);
    }
    return {};
}

} // namespace Shader::Optimization
