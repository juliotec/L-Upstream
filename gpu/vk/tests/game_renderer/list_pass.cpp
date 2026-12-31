// The variants of a game's programs that use lists with more room (ir_opt/list_pass.h), on synthetic programs: one that is
// given a list and fills two, one that draws one.
#include "check.h"
#include "gpu/vk/compat/longshot_env.h"
#include "std_all.h"
#include <array>
#include <numbers>
#include "shader_recompiler/frontend/ir/program.h"
#include "shader_recompiler/object_pool.h"
#include "shader_recompiler/ir_opt/list_pass.h"

using namespace Shader;
#define REQ(x) REQUIRE((x))

namespace {
const LsList kLists[] = {{"in", 16, 8, 143360}, {"out", 16, 48, 138240}};
const LsRecords kFills[] = {{0, LS_LIST_READ, 1, 0}, {1, 0x60, 0, 10}, {1, 0x70, 0, 10}}, kReads[] = {{1, LS_LIST_READ, 0, 0}};
const LsPoint kPoint{3, 64, 392, 396};
const LsVariant kVariants[] = {{"fills", kFills, 3, &kPoint}, {nullptr, kReads, 1, nullptr}};
const LsLists kAll{"variant", kLists, 2, kVariants, 2};

constexpr u32 kMask = 0xffffffc0u;
// (the constant bank 0 words the programs read: the lists' addresses, low and high halves)
const std::map<u32, u32> kC0 = {{0x40, 0x10000000u}, {0x44, 0x2u}, {0x50, 0x10400000u}, {0x54, 0x2u},
                                {0x60, 0x20000000u}, {0x64, 0x3u}, {0x70, 0x30000000u}, {0x74, 0x3u}};
constexpr u32 kCount = 5;   // what every atomic and every other unknown returns, for the addresses worked out below
constexpr u32 kInRoom = 300000, kOutRoom = 250000, kEndRoom = 180000;   // (what the renderer's buffers hold)

struct Prog {
    ObjectPool<IR::Inst> insts{512};
    ObjectPool<IR::Block> blocks{4};
    IR::Program program;
    IR::Block* block = nullptr;
    Prog(Stage stage, std::vector<StorageBufferDescriptor> descs) {
        block = blocks.Create(insts);
        program.blocks.push_back(block);
        program.post_order_blocks.push_back(block);
        program.stage = stage;
        for (const auto& d : descs) program.info.storage_buffers_descriptors.push_back(d);
    }
    IR::Inst* E(IR::Opcode op, std::initializer_list<IR::Value> args) { return &*block->PrependNewInst(block->end(), op, args); }
    static IR::Value V(u32 v) { return IR::Value{v}; }
    static IR::Value V(IR::Inst* i) { return IR::Value{i}; }
    IR::Inst* Cbuf(u32 off) { return E(IR::Opcode::GetCbufU32, {V(0u), V(off)}); }
    IR::Inst* Base(u32 off) { return E(IR::Opcode::BitwiseAnd32, {V(Cbuf(off)), V(kMask)}); }
    /// A header access's offset, as the storage buffer pass writes it: ISub32(c0 word + at, c0 word & mask)
    IR::Inst* Header(u32 off, u32 at) {
        IR::Inst* x = Cbuf(off);
        if (at) x = E(IR::Opcode::IAdd32, {V(x), V(at)});
        return E(IR::Opcode::ISub32, {V(x), V(Base(off))});
    }
    /// A record's: ISub32(c0 word + index (+ extra), c0 word & mask)
    IR::Inst* Record(u32 off, IR::Inst* index, u32 extra) {
        IR::Inst* x = E(IR::Opcode::IAdd32, {V(Cbuf(off)), V(index)});
        if (extra) x = E(IR::Opcode::IAdd32, {V(x), V(extra)});
        return E(IR::Opcode::ISub32, {V(x), V(Base(off))});
    }
    std::vector<IR::Inst*> All(IR::Opcode op) const {
        std::vector<IR::Inst*> r;
        for (IR::Inst& i : block->Instructions())
            if (i.GetOpcode() == op) r.push_back(&i);
        return r;
    }
    const std::vector<StorageBufferDescriptor> Descs() const {
        return {program.info.storage_buffers_descriptors.begin(), program.info.storage_buffers_descriptors.end()};
    }
};

std::string Move(Prog& p, const LsVariant& variant) { return Optimization::MoveLists(p.program, kAll, variant); }

/// The value an instruction computes, for the few opcodes these programs use (an atomic or a load: kCount)
u64 Eval(IR::Value v) {
    v = v.Resolve();
    if (v.IsImmediate()) return v.Type() == IR::Type::U64 ? v.U64() : v.U32();
    const IR::Inst* i = v.InstRecursive();
    const auto a = [i](size_t n) { return Eval(i->Arg(n)); };
    switch (i->GetOpcode()) {
    case IR::Opcode::GetCbufU32: return a(0) == 0 ? kC0.at(static_cast<u32>(a(1))) : kCount;
    case IR::Opcode::GetCbufU32x2: return kC0.at(static_cast<u32>(a(1))) | u64{kC0.at(static_cast<u32>(a(1)) + 4)} << 32;
    case IR::Opcode::CompositeExtractU32x2: return a(1) == 0 ? a(0) & 0xffffffffu : a(0) >> 32;
    case IR::Opcode::CompositeConstructU32x2: return (a(0) & 0xffffffffu) | (a(1) << 32);
    case IR::Opcode::PackUint2x32: return a(0);
    case IR::Opcode::IAdd32: return (a(0) + a(1)) & 0xffffffffu;
    case IR::Opcode::ISub32: return (a(0) - a(1)) & 0xffffffffu;
    case IR::Opcode::IMul32: return (a(0) * a(1)) & 0xffffffffu;
    case IR::Opcode::BitwiseAnd32: return a(0) & a(1);
    case IR::Opcode::UMin32: return std::min(a(0), a(1));
    case IR::Opcode::UMax32: return std::max(a(0), a(1));
    case IR::Opcode::UDiv32: return a(1) ? a(0) / a(1) : 0;
    case IR::Opcode::StorageBufferLength:
        switch (a(0)) {
        case 1: return 64 + kOutRoom * 48;   // (the mesh program's own list)
        case 3: return 64 + kInRoom * 8;     // (the compute program's three)
        case 4: return 64 + kOutRoom * 48;
        case 5: return 64 + kEndRoom * 48;
        default: return 0;
        }
    case IR::Opcode::IAdd64: return a(0) + a(1);
    default: return kCount;
    }
}

bool IsList(const StorageBufferDescriptor& d, u32 at, u32 list, bool made) {
    return IsListStorage(d) && StorageOffset(d) == at && ListStorageList(d.cbuf_offset) == list && d.is_written == made &&
           ((d.cbuf_offset & kListStorageMade) != 0) == made;
}

// ---- a compute program that is given one list and fills two ----
enum class Pool { Good, NineWrites, GuardAfter, SharedCap, CountTwice };
struct Fills : Prog {
    IR::Inst *count_in, *in_a, *in_b, *in_guard, *cap2, *cap1, *g0, *g1;
    std::vector<u64> out_addresses;   // the game's addresses of the first list's records, in program order
    explicit Fills(Pool s) : Prog(Stage::Compute, {{0, 0x40, 1, false}, {0, 0x60, 1, true}, {0, 0x70, 1, true}}) {
        using O = IR::Opcode;
        count_in = E(O::LoadStorage32, {V(0u), V(Header(0x40, 12))});
        if (s == Pool::CountTwice) E(O::LoadStorage32, {V(0u), V(Header(0x40, 12))});
        in_guard = E(O::Identity, {V(kLists[0].records - 1)});
        IR::Inst* i = E(O::ISub32, {V(in_guard), V(E(O::GetCbufU32, {V(3u), V(0u)}))});
        in_a = E(O::LoadStorage32, {V(0u), V(Record(0x40, i, 0))});
        in_b = E(O::LoadStorage32, {V(0u), V(Record(0x40, i, 4))});
        IR::Inst* n2 = E(O::StorageAtomicIAdd32, {V(1u), V(Header(0x60, 4)), V(1u)});
        cap2 = E(O::UMin32, {V(n2), V(kLists[1].records)});
        E(O::StorageAtomicUMax32, {V(1u), V(Header(0x60, 0)), V(E(O::IAdd32, {V(cap2), V(31u)}))});
        IR::Inst* n1 = E(O::StorageAtomicIAdd32, {V(2u), V(Header(0x70, 4)), V(1u)});
        cap1 = E(O::UMin32, {V(n1), V(kLists[1].records)});
        E(O::StorageAtomicUMax32, {V(2u), V(Header(0x70, 0)), V(E(O::IAdd32, {V(s == Pool::SharedCap ? cap2 : cap1), V(31u)}))});
        if (s != Pool::GuardAfter) g0 = E(O::Identity, {V(kLists[1].records)});
        // the first list's ten records: 48 bytes each, the slot from the counter; two through IAdd64(address, #8), one 64-bit
        IR::Inst* slot2 = E(O::IMul32, {V(n2), V(48u)});
        for (u32 k = 0; k < (s == Pool::NineWrites ? 9u : 10u); k++) {
            IR::Inst* at = E(O::IAdd32, {V(slot2), V(k < 8 ? 4 * k : 0u)});
            IR::Inst* lo;
            if (k == 1) lo = E(O::IAdd32, {V(E(O::CompositeExtractU32x2, {V(E(O::GetCbufU32x2, {V(0u), V(0x60u)})), V(0u)})), V(at)});
            else if (k == 5) lo = E(O::IAdd32, {V(at), V(Cbuf(0x60))});
            else lo = E(O::IAdd32, {V(Cbuf(0x60)), V(at)});
            IR::Inst* a = E(O::PackUint2x32, {V(E(O::CompositeConstructU32x2, {V(lo), V(Cbuf(0x64))}))});
            if (k >= 8) a = E(O::IAdd64, {V(a), IR::Value{u64{8 + 4 * (k - 8)}}});
            if (k == 3) E(O::WriteGlobal64, {V(a), V(E(O::CompositeConstructU32x2, {V(in_a), V(in_b)}))});
            else E(O::WriteGlobal32, {V(a), V(k & 1 ? in_b : in_a)});
            out_addresses.push_back(Eval(V(a)));
            if (s == Pool::GuardAfter && k == 0) g0 = E(O::Identity, {V(kLists[1].records)});
        }
        g1 = E(O::Identity, {V(kLists[1].records)});
        // the second's ten, after its guard
        IR::Inst* slot1 = E(O::IMul32, {V(E(O::ISub32, {V(g1), V(n1)})), V(48u)});
        for (u32 k = 0; k < 10; k++) {
            IR::Inst* lo = E(O::IAdd32, {V(Cbuf(0x70)), V(E(O::IAdd32, {V(slot1), V(4 * k)}))});
            E(O::WriteGlobal32, {V(E(O::PackUint2x32, {V(E(O::CompositeConstructU32x2, {V(lo), V(Cbuf(0x74))}))})), V(in_a)});
        }
    }
    int GlobalWrites(u32 base) {
        int n = 0;
        for (IR::Opcode op : {IR::Opcode::WriteGlobal32, IR::Opcode::WriteGlobal64})
            for (IR::Inst* w : All(op))
                if ((Eval(w->Arg(0)) >> 32) == kC0.at(base + 4) && (Eval(w->Arg(0)) & 0xf0000000u) == kC0.at(base)) n++;
        return n;
    }
    bool Untouched() {
        return Descs().size() == 3 && cap2->Arg(1).U32() == kLists[1].records && cap1->Arg(1).U32() == kLists[1].records &&
               g0->Arg(0).U32() == kLists[1].records && g1->Arg(0).U32() == kLists[1].records &&
               in_guard->Arg(0).U32() == kLists[0].records - 1 && in_a->Arg(0).U32() == 0 && in_b->Arg(0).U32() == 0 &&
               GlobalWrites(0x60) == static_cast<int>(out_addresses.size()) && GlobalWrites(0x70) == 10 &&
               All(IR::Opcode::WriteStorage32).empty() && All(IR::Opcode::WriteStorage64).empty();
    }
    bool Moved() {
        const auto d = Descs();
        REQ(d.size() == 6 && IsList(d[3], 0x40, 0, true) && IsList(d[4], 0x60, 1, true) && IsList(d[5], 0x70, 1, true));
        REQ(in_a->Arg(0).U32() == 3 && in_b->Arg(0).U32() == 3 && count_in->Arg(0).U32() == 0);
        REQ(Eval(cap2->Arg(1)) == kOutRoom && Eval(cap1->Arg(1)) == kEndRoom);
        REQ(Eval(g0->Arg(0)) == kOutRoom && Eval(g1->Arg(0)) == kEndRoom);
        REQ(Eval(in_guard->Arg(0)) == kInRoom - 1);
        REQ(All(IR::Opcode::StorageBufferLength).size() == 5);
        REQ(GlobalWrites(0x60) == 0 && GlobalWrites(0x70) == 0);
        // the first list's records in the renderer's, each at its place in the game's: its address less the list's
        std::vector<u64> written;
        size_t wide = 0;
        for (IR::Inst& w : block->Instructions()) {
            const IR::Opcode op = w.GetOpcode();
            if (op != IR::Opcode::WriteStorage32 && op != IR::Opcode::WriteStorage64) continue;
            REQ(w.Arg(0).U32() == 4 || w.Arg(0).U32() == 5);
            const u32 base = w.Arg(0).U32() == 4 ? 0x60 : 0x70;
            written.push_back(Eval(w.Arg(1)) + (u64{kC0.at(base + 4)} << 32 | kC0.at(base)));
            wide += op == IR::Opcode::WriteStorage64;
        }
        REQ(std::equal(out_addresses.begin(), out_addresses.end(), written.begin()));
        REQ(written.size() == 20 && wide == 1);
        return true;
    }
};

// ---- a mesh program that draws one of them ----
enum class Reader { Good, TwoGuards, Writes };
struct Reads : Prog {
    IR::Inst *count, *guard, *r1, *r2;
    explicit Reads(Reader s) : Prog(Stage::Mesh, {{0, 0x60, 1, false}}) {
        using O = IR::Opcode;
        count = E(O::LoadStorage32, {V(0u), V(Header(0x60, 12))});
        guard = E(O::Identity, {V(kLists[1].records)});
        if (s == Reader::TwoGuards) E(O::Identity, {V(kLists[1].records)});
        IR::Inst* slot = E(O::IMul32, {V(E(O::ISub32, {V(guard), V(count)})), V(48u)});
        r1 = E(O::LoadStorage32, {V(0u), V(Record(0x60, slot, 0))});
        r2 = E(O::LoadStorage64, {V(0u), V(Record(0x60, slot, 16))});
        if (s == Reader::Writes) E(O::WriteStorage32, {V(0u), V(Record(0x60, slot, 4)), V(r1)});
    }
    bool Untouched() const {
        return Descs().size() == 1 && guard->Arg(0).U32() == kLists[1].records && r1->Arg(0).U32() == 0 && r2->Arg(0).U32() == 0;
    }
    bool Moved() const {
        const auto d = Descs();
        return d.size() == 2 && IsList(d[1], 0x60, 1, false) && Eval(guard->Arg(0)) == kOutRoom &&
               All(IR::Opcode::StorageBufferLength).size() == 1 &&
               r1->Arg(0).U32() == 1 && r2->Arg(0).U32() == 1 && count->Arg(0).U32() == 0;
    }
};

/// The floats the program's view and distance tests come to
float EvalF(IR::Value value, const std::map<u32, float>& view, const std::array<float, 3>& point) {
    value = value.Resolve();
    if (value.IsImmediate()) return value.Type() == IR::Type::U1 ? value.U1() : value.F32();
    const IR::Inst* inst = value.InstRecursive();
    const auto arg = [&](size_t index) { return EvalF(inst->Arg(index), view, point); };
    switch (inst->GetOpcode()) {
    case IR::Opcode::GetCbufF32: return view.at(inst->Arg(1).U32());
    case IR::Opcode::LoadStorage32:
        REQ(inst->Arg(0).U32() == 3);
        return point.at(inst->Arg(1).U32() / 4);
    case IR::Opcode::BitCastF32U32: return arg(0);
    case IR::Opcode::FPAdd32: return arg(0) + arg(1);
    case IR::Opcode::FPMul32: return arg(0) * arg(1);
    case IR::Opcode::FPFma32: return std::fma(arg(0), arg(1), arg(2));
    case IR::Opcode::FPRecip32: return 1.0f / arg(0);
    case IR::Opcode::FPOrdGreaterThan32: return arg(0) > arg(1);
    default: std::abort();
    }
}

} // namespace

TEST_CASE("a distance is measured from the list's point, and the tests that share its terms keep the camera's") {
    using O = IR::Opcode;
    Fills p{Pool::Good};
    const auto c3 = [&](u32 offset) { return p.V(p.E(O::GetCbufF32, {p.V(3u), p.V(offset)})); };
    // Both share camera-relative coordinates in the game's program
    const auto x = p.V(p.E(O::FPAdd32, {IR::Value{8.0f}, c3(64)}));
    const auto y = p.V(p.E(O::FPAdd32, {IR::Value{0.0f}, c3(68)}));
    const auto z = p.V(p.E(O::FPAdd32, {IR::Value{8.0f}, c3(72)}));
    const auto side = p.V(p.E(O::FPMul32, {x, c3(1216)}));
    const auto plane = p.V(p.E(O::FPFma32, {z, c3(1224), side}));
    const auto outside = p.V(p.E(O::FPOrdGreaterThan32, {plane, IR::Value{0.0f}}));
    const auto y2 = p.V(p.E(O::FPMul32, {y, y}));
    const auto xy2 = p.V(p.E(O::FPFma32, {x, x, y2}));
    const auto xyz2 = p.V(p.E(O::FPFma32, {z, z, xy2}));
    const auto inverse = p.V(p.E(O::FPRecip32, {xyz2}));
    const auto distance = p.V(p.E(O::FPFma32, {inverse, c3(392), c3(396)}));

    REQ(Move(p, kVariants[0]).empty());
    const std::array point{-1.0f, 0.0f, -3.0f};
    std::map<u32, float> view{{64, -2.0f}, {68, 0.0f}, {72, 0.0f}, {392, 1.0f}, {396, 0.0f}, {1216, 1.0f}};
    for (float ratio : {4.0f / 3, 16.0f / 10, 16.0f / 9, 21.0f / 9, 32.0f / 9}) {
        for (float lens : {0.5f, 1.0f, 1.5f}) {
            const float horizontal_slope = ratio * std::tan(lens * 55.0f * std::numbers::pi_v<float> / 360.0f);
            view[1224] = -horizontal_slope;
            REQ(static_cast<bool>(EvalF(outside, view, point)) == (6.0f > 8.0f * horizontal_slope));
            REQ(std::abs(EvalF(distance, view, point) - 1.0f / 74.0f) < 1e-6f);
        }
    }
    // The camera moves without changing the point's distance, and the view goes with it
    view[1224] = -0.8f;
    REQ(!EvalF(outside, view, point));
    view[64] = 0.0f;
    REQ(EvalF(outside, view, point));
    REQ(std::abs(EvalF(distance, view, point) - 1.0f / 74.0f) < 1e-6f);
}

TEST_CASE("a program that uses the lists as the package says gets the renderer's, and any other is left as it is") {
    {
        Fills p{Pool::Good};
        REQ(Move(p, kVariants[0]).empty());
        REQ(p.Moved());
    }
    for (const Pool s : {Pool::NineWrites, Pool::GuardAfter, Pool::SharedCap, Pool::CountTwice}) {
        Fills p{s};
        REQ(!Move(p, kVariants[0]).empty());
        REQ(p.Untouched());
    }
    {
        Reads p{Reader::Good};
        REQ(Move(p, kVariants[1]).empty());
        REQ(p.Moved());
    }
    for (const Reader s : {Reader::TwoGuards, Reader::Writes}) {
        Reads p{s};
        REQ(!Move(p, kVariants[1]).empty());
        REQ(p.Untouched());
    }
}
