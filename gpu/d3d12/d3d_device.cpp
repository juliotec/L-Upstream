// (longshot) The Direct3D 12 back end's device: the adapter, the device, one direct queue and its timeline, the command lists.
// docs/d3d12.md, sections 6 and 10. The debug layer, DRED, markers and the capture tools are d3d_diag.cpp's.
#include "d3d_internal.h"
#include "d3d_options.h"   // (the GPU device row)
#include "d3d_recorder.h"

#include "../../host/hos_report_prefixes.h"
#include "../../host/long_path.h"
#include "../vk/perf_report.h"   // (a lost device's event: the performance summary's last)
#include "../vk/vk_fps.h"   // (the FPS counter's Breakdown: its GPU waits and GPU time)

#include <algorithm>
#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>

// (the DLL's entry, called before its static destructors run at a detach: when the process ends (lpvReserved not null),
// the Refs those destructors would release are left to the process's end, d3d_internal.h process_ending)
extern "C" BOOL WINAPI DllMain(HINSTANCE, DWORD reason, LPVOID reserved) {
    if (reason == DLL_PROCESS_DETACH && reserved) d3d::process_ending = true;
    return TRUE;
}

namespace d3d {

const LsVkHost* host;
Device dev;
ViewHeap rtv_heap, dsv_heap;

void logf(const char* fmt, ...) {
    char b[2048];
    va_list a;
    va_start(a, fmt);
    vsnprintf(b, sizeof b, fmt, a);
    va_end(a);
    if (host && host->log) host->log(b);
}
void log_long(const std::string& text) {
    // (the host cuts a line at 1 KB: a longer one goes in pieces of at most 960 bytes, cut after a "; ", the later ones marked)
    constexpr size_t kPiece = 960;
    size_t at = 0;
    bool first = true;
    while (at < text.size()) {
        size_t n = std::min(kPiece, text.size() - at);
        if (at + n < text.size()) {
            const size_t cut = text.rfind("; ", at + n - 1);
            if (cut != std::string::npos && cut > at) n = cut + 2 - at;
        }
        logf("%s%.*s", first ? "" : "d3d12:   ... ", (int)n, text.c_str() + at);
        at += n;
        first = false;
    }
}
bool env_on(const char* name) {
    const char* e = getenv(name);
    return e && *e && strcmp(e, "0") != 0;
}
int env_int(const char* name, int otherwise) {
    const char* e = getenv(name);
    return e && *e ? atoi(e) : otherwise;
}
void thread_named(const wchar_t* what) {
    SetThreadDescription(GetCurrentThread(), (std::wstring(L"ls_vk d3d12 ") + what).c_str());
}
std::string narrow(const wchar_t* text) {
    const int n = WideCharToMultiByte(CP_UTF8, 0, text, -1, nullptr, 0, nullptr, nullptr);
    if (n <= 1) return {};
    std::string s((size_t)n - 1, '\0');
    WideCharToMultiByte(CP_UTF8, 0, text, -1, s.data(), n, nullptr, nullptr);
    return s;
}
std::wstring widen(const char* text) {
    const int n = MultiByteToWideChar(CP_UTF8, 0, text, -1, nullptr, 0);
    if (n <= 1) return {};
    std::wstring s((size_t)n - 1, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, text, -1, s.data(), n);
    return s;
}
std::wstring load_path(const std::wstring& path) {
    if (path.size() < 240) return path;
    std::wstring full(32768, L'\0'), out(32768, L'\0');
    const DWORD n = GetFullPathNameW(path.c_str(), (DWORD)full.size(), full.data(), nullptr);   // (no . or .. under \\?\)
    if (!n || n >= full.size() || !long_path(full.c_str(), out.data(), out.size())) return path;
    out.resize(wcslen(out.c_str()));
    return out;
}
std::wstring module_path(HMODULE module) {
    std::wstring p(32768, L'\0');   // (Windows' longest: a path over MAX_PATH came back cut short, and read as a whole one)
    const DWORD n = GetModuleFileNameW(module, p.data(), (DWORD)p.size());
    p.resize(n < p.size() ? n : 0);
    return p;
}

template <class T>
static void move_ref(Ref<T>& to, Ref<T>& from) {
    to.reset();
    to.p = from.p;
    from.p = nullptr;
}

std::atomic<bool> playing{false};

/// The game ended and why said, as the Vulkan back end ends one (gpu/vk/vk_replay.cpp device_lost, replay_fatal): nothing sent
/// to a removed device runs any more, so going on is a frozen picture. The crash window reads the line by its prefix
/// (host/hos_report_prefixes.h). Ended at once: the driver's and Intel's threads may hold what a clean exit waits for
[[noreturn]] static void end_lost(HRESULT why) {
    char line[300];
    snprintf(line, sizeof line, HOS_REPORT_FATAL_PREFIX " the GPU device was lost (Direct3D 12, %#x%s): the driver stopped or "
             "reset the GPU, and nothing sent to it runs any more", (unsigned)why,
             why == DXGI_ERROR_DEVICE_HUNG ? ", the GPU hung" : why == DXGI_ERROR_DEVICE_RESET ? ", the GPU was reset"
             : why == DXGI_ERROR_DRIVER_INTERNAL_ERROR ? ", an error in the driver" : "");
    logf("%s", line);
    if (host && host->log_flush) host->log_flush();
    fprintf(stderr, "%s\n", line);
    fflush(stderr);
    TerminateProcess(GetCurrentProcess(), 3);
    std::_Exit(3);   // (not reached)
}

bool device_ok(HRESULT hr, const char* what) {
    static std::atomic<bool> said{false};
    if (SUCCEEDED(hr)) return true;
    const HRESULT why = dev.dev ? dev.dev->GetDeviceRemovedReason() : S_OK;
    if (FAILED(why)) {
        if (!dev.lost.exchange(true)) {
            logf("d3d12: device lost: %s failed (%#lx): the device was removed (%#lx)", what, (unsigned long)hr, (unsigned long)why);
            dred_report();
            if (host && host->log_flush) host->log_flush();
            // (the performance summary's last, with the lost device, once: nothing more is drawn, so nothing more is measured)
            lsvk::perf_report_final(lsvk::perf_report::kDeviceLost);
            lsvk::perf_measure.store(false, std::memory_order_relaxed);
            said = true;
        }
        if (playing && said) end_lost(why);   // (another thread's report still being written: that thread ends it)
        return false;
    }
    static std::atomic<int> logged{0};
    if (logged++ < 64) logf("d3d12: %s failed (%#lx)", what, (unsigned long)hr);
    return false;
}

bool ViewHeap::create(D3D12_DESCRIPTOR_HEAP_TYPE type, UINT n) {
    D3D12_DESCRIPTOR_HEAP_DESC d{};
    d.Type = type;
    d.NumDescriptors = n;
    if (!device_ok(dev.dev->CreateDescriptorHeap(&d, IID_PPV_ARGS(heap.put())), "CreateDescriptorHeap")) return false;
    step = dev.dev->GetDescriptorHandleIncrementSize(type);
    count = n;
    return true;
}
bool ViewHeap::alloc(D3D12_CPU_DESCRIPTOR_HANDLE* out) {
    UINT i;
    if (!free_slots.empty()) {
        i = free_slots.back();
        free_slots.pop_back();
    } else if (heap && next < count) {
        i = next++;
    } else {
        return false;
    }
    *out = cpu_start(heap.get());
    out->ptr += (SIZE_T)i * step;
    changes++;
    return true;
}
void ViewHeap::release(D3D12_CPU_DESCRIPTOR_HANDLE h) {
    if (!heap || !h.ptr) return;
    free_slots.push_back((UINT)((h.ptr - cpu_start(heap.get()).ptr) / step));
}

// ---- command lists: a pool, each with its own allocator, taken again once the GPU is past it ----
namespace {
struct Slot {
    Ref<ID3D12CommandAllocator> alloc;
    Ref<ID3D12GraphicsCommandList> list;
    ID3D12GraphicsCommandList* proxy = nullptr;   // (what packs its calls, made the first time it takes it)
    ID3D12GraphicsCommandList* now = nullptr;     // (open: what its calls go through, the proxy or the list)
    uint64_t done_at = 0;
    UINT index = 0;        // (its place in slots: its two timestamps', the GPU time's)
    bool timed = false;    // (a timestamp at its start and end: the Breakdown showed when it opened)
    bool unread = false;   // (they are resolved, not read yet)
};
constexpr size_t kSlots = 64;   // (the most: all in flight, the oldest is waited for)

std::vector<std::unique_ptr<Slot>> slots;
Slot* open_slot;
std::atomic<int64_t> submitted_ns{0};   // (ExecuteCommandLists' time)

// The FPS counter's GPU time (vk_fps.cpp gpu_time_ns): a timestamp at each list's start and end while the Breakdown shows,
// resolved into a readback buffer as the list closes, two a slot, and read once the GPU is past the list (cmd, as it looks for
// a slot). The GPU runs the lists of its one queue in turn: their sum is its time, the gaps between them left out
Ref<ID3D12QueryHeap> gt_heap;
Ref<ID3D12Resource> gt_read;
const uint64_t* gt_map;
uint64_t gt_hz;
bool gt_tried;
std::atomic<int64_t> gt_ns{0};

bool gpu_time_ready() {
    if (gt_tried) return gt_map != nullptr;
    gt_tried = true;
    D3D12_QUERY_HEAP_DESC qd{};
    qd.Type = D3D12_QUERY_HEAP_TYPE_TIMESTAMP;
    qd.Count = 2 * (UINT)kSlots;
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_READBACK;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rd.Width = 16ull * kSlots;
    rd.Height = 1, rd.DepthOrArraySize = 1, rd.MipLevels = 1;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    void* p = nullptr;
    const D3D12_RANGE all{0, (SIZE_T)rd.Width};
    if (!device_ok(dev.dev->CreateQueryHeap(&qd, IID_PPV_ARGS(gt_heap.put())), "CreateQueryHeap (the FPS counter's GPU time)") ||
        !device_ok(dev.dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                    IID_PPV_ARGS(gt_read.put())),
                   "CreateCommittedResource (the FPS counter's GPU time)") ||
        FAILED(gt_read->Map(0, &all, &p)) || FAILED(dev.queue->GetTimestampFrequency(&gt_hz)) || !gt_hz) {
        logf("d3d12: the FPS counter's GPU time: no timestamps on this queue, none shown");
        gt_heap.reset(), gt_read.reset();
        return false;
    }
    gt_map = static_cast<const uint64_t*>(p);
    name_object(gt_heap.get(), "the FPS counter's GPU time: timestamps");
    name_object(gt_read.get(), "the FPS counter's GPU time: their readback");
    return true;
}

/// (cmd) A slot's GPU time, the GPU past it
void gpu_time_read(Slot& s) {
    if (!s.unread) return;
    s.unread = false;
    const uint64_t a = gt_map[2 * s.index], b = gt_map[2 * s.index + 1];
    if (b > a) gt_ns.fetch_add((int64_t)((double)(b - a) * 1e9 / (double)gt_hz), std::memory_order_relaxed);
}
}  // namespace

int64_t gpu_time_total() { return gt_ns.load(std::memory_order_relaxed); }
int64_t submit_ns() { return submitted_ns.load(std::memory_order_relaxed); }

ID3D12GraphicsCommandList* cmd() {
    if (mesh_batch_pending) mesh_batch_emit();   // (first: what comes after its draws in the stream comes after them here)
    if (open_slot) return open_slot->now;
    if (dev.lost) return nullptr;
    const uint64_t done = dev.fence->GetCompletedValue();
    Slot* s = nullptr;
    for (auto& x : slots)
        if (x->done_at <= done) {
            gpu_time_read(*x);   // (the GPU past it: its time, if it was timed)
            if (!s) s = x.get();
        }
    if (!s && slots.size() >= kSlots) {   // (all in flight: the oldest, once the GPU is past it)
        s = slots[0].get();
        for (auto& x : slots)
            if (x->done_at < s->done_at) s = x.get();
        // (the frame trace's slot_wait_ms; the FPS counter's GPU wait, as the rings' waits: slot_wait_ns)
        const int64_t t0 = work_clock();
        gpu_wait(s->done_at, true);
        work_add(kWorkSlotWait, work_clock() - t0);
        gpu_time_read(*s);
    }
    if (!s) {
        auto n = std::make_unique<Slot>();
        n->index = (UINT)slots.size();
        if (!device_ok(dev.dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(n->alloc.put())),
                       "CreateCommandAllocator") ||
            !device_ok(dev.dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, n->alloc.get(), nullptr,
                                                  IID_PPV_ARGS(n->list.put())),
                       "CreateCommandList"))
            return nullptr;
        n->list->Close();
        name_object(n->alloc.get(), "replay list %zu's allocator", slots.size());
        name_object(n->list.get(), "replay list %zu", slots.size());
        diag_list_named(n->list.get(), ("replay list " + std::to_string(slots.size())).c_str());
        s = n.get();
        slots.push_back(std::move(n));
    }
    // (the recorder takes the list, its proxy packing the calls, the resets first; else they are made here)
    bool rec = recorder_list_opens();
    if (rec && !s->proxy && !(s->proxy = recorder_proxy(s->list.get()))) rec = recorder_list_opens();   // (it cannot: off)
    if (rec) {
        ID3D12CommandAllocator* a = s->alloc.get();
        ID3D12GraphicsCommandList* l = s->list.get();
        rec::Pack(0).call([a, l] {
            if (device_ok(a->Reset(), "ID3D12CommandAllocator::Reset"))
                device_ok(l->Reset(a, nullptr), "ID3D12GraphicsCommandList::Reset");
        });
        recorder_memo_forget(s->proxy);   // (the list reset past the proxy: it holds nothing of what its memo knew)
        s->now = s->proxy;
    } else {
        if (!device_ok(s->alloc->Reset(), "ID3D12CommandAllocator::Reset") ||
            !device_ok(s->list->Reset(s->alloc.get(), nullptr), "ID3D12GraphicsCommandList::Reset"))
            return nullptr;
        s->now = s->list.get();
    }
    s->timed = lsvk::fps_breakdown_on() && gpu_time_ready();   // (the FPS counter's GPU time: the list's start)
    if (s->timed) s->now->EndQuery(gt_heap.get(), D3D12_QUERY_TYPE_TIMESTAMP, 2 * s->index);
    open_slot = s;
    diag_list_opened(s->now);   // (the open pass's event and timer go on in it)
    return s->now;
}

ID3D12GraphicsCommandList* cmd_direct() {
    ID3D12GraphicsCommandList* l = cmd();
    if (!l || l == open_slot->list.get()) return l;
    rec::settle();   // (all the proxy packed made on it first)
    recorder_memo_forget(l);   // (what is recorded on the list itself, the proxy does not see)
    return open_slot->list.get();
}

ID3D12GraphicsCommandList* cmd_open() {
    if (mesh_batch_pending) mesh_batch_emit();   // (a batch waiting opens the list it is recorded on)
    return open_slot ? open_slot->now : nullptr;
}

uint64_t cmd_flush() {
    if (mesh_batch_pending) mesh_batch_emit();   // (on the list sent: its views and copies are that list's)
    if (Slot* s = open_slot) {
        const int64_t sent_at = work_clock();   // (the frame trace's lists and send_ms: the list closed, its copies back, sent)
        draws_list_closing(s->now);                    // (the bounce's live copies back to their pools)
        diag_list_closing(s->now, dev.signaled + 1);   // (its events end, its timestamps resolve)
        if (s->timed) {   // (the FPS counter's GPU time: the list's end, both resolved for cmd to read)
            s->now->EndQuery(gt_heap.get(), D3D12_QUERY_TYPE_TIMESTAMP, 2 * s->index + 1);
            s->now->ResolveQueryData(gt_heap.get(), D3D12_QUERY_TYPE_TIMESTAMP, 2 * s->index, 2, gt_read.get(), 16ull * s->index);
            s->unread = true;
        }
        open_slot = nullptr;
        if (s->now != s->list.get()) {
            // (the recorder's: closed, executed and signaled there, in turn, its value taken here; signaled whatever came of the
            // rest, so that no wait on the value is left forever)
            if (!dev.lost) {
                ID3D12GraphicsCommandList* l = s->list.get();
                const uint64_t v = ++dev.signaled;
                rec::Pack(0).call([l, v] {
                    if (device_ok(l->Close(), "ID3D12GraphicsCommandList::Close") && !dev.lost) {
                        ID3D12CommandList* lists[] = {l};
                        diag_list_executing(v);   // (RX_D3D12_GPU_TIMES: its submit, here)
                        const int64_t t0 = lsvk::fps_clock();   // (the FPS counter's Dev line Submits)
                        dev.queue->ExecuteCommandLists(1, lists);
                        submitted_ns.fetch_add(lsvk::fps_clock() - t0, std::memory_order_relaxed);
                    }
                    device_ok(dev.queue->Signal(dev.fence.get(), v), "ID3D12CommandQueue::Signal");
                });
                rec::publish();
            }
        } else if (device_ok(s->list->Close(), "ID3D12GraphicsCommandList::Close") && !dev.lost) {
            ID3D12CommandList* lists[] = {s->list.get()};
            const int64_t t0 = lsvk::fps_clock();   // (the FPS counter's Dev line Submits)
            dev.queue->ExecuteCommandLists(1, lists);
            submitted_ns.fetch_add(lsvk::fps_clock() - t0, std::memory_order_relaxed);
            if (device_ok(dev.queue->Signal(dev.fence.get(), dev.signaled + 1), "ID3D12CommandQueue::Signal")) dev.signaled++;
        }
        s->done_at = dev.signaled;
        rings_flushed(dev.signaled);
        debug_messages();
        work_add(kWorkSend, work_clock() - sent_at);
    }
    return dev.signaled;
}

void gpu_wait(uint64_t value, bool slot) {
    if (!dev.fence || dev.fence->GetCompletedValue() >= value) return;
    lsvk::FpsRtWait rt(lsvk::fps_stats::kRtGpu);   // (on the watcher: the FPS counter's render thread waits for the GPU)
    const int64_t t0 = lsvk::fps_breakdown_on() ? lsvk::fps_clock() : 0;
    dev.fence->SetEventOnCompletion(value, nullptr);   // (no event: blocks until then; a removed device ends it)
    if (t0) lsvk::fps_wait(slot ? (int)lsvk::fps_stats::kGpuWait : lsvk::fps_gpu_wait_kind(), lsvk::fps_clock() - t0);
}

/// What the draws need that the GPU or its driver has not, in words, or null: the unbounded tables' resource binding tier 3,
/// the shaders' model 6.6 (the views indexed in the heap), and GPU upload heaps (resizable BAR), where the storage buffers'
/// snapshots and guest memory's page table are: without them the shaders read zeros. And an Intel GPU, unless any_vendor
/// (RX_D3D12_ANY_VENDOR=1): this back end has played on Intel Arc alone since the port, and its earlier heads hung on an
/// RTX 3070 and an RX 9070 XT. The builder answers the same (build-driver d3d12_gpu.rs `lacks_on`)
const char* device_lacks(int binding_tier, uint32_t shader_model_minor, bool gpu_upload_heaps, uint32_t vendor,
                         bool any_vendor, int* why) {
    const auto said = [why](int code, const char* text) {
        if (why) *why = code;
        return text;
    };
    if (vendor != 0x8086 && !any_vendor)
        return said(LS_RENDERER_NOT_INTEL,
                    "an Intel GPU, the only ones it is tested on (RX_D3D12_ANY_VENDOR=1 tries it on this one)");
    if (binding_tier < 3) return said(LS_RENDERER_OLD_DRIVER, "resource binding tier 3");
    if (shader_model_minor < 6) return said(LS_RENDERER_OLD_DRIVER, "shader model 6.6");
    if (!gpu_upload_heaps)
        return said(LS_RENDERER_NO_REBAR, "GPU upload heaps (resizable BAR turned on, and Windows 11)");
    return nullptr;
}

/// device_lacks of a device just made, asked of Windows
const char* asked_lacks(ID3D12Device* d, uint32_t vendor) {
    D3D12_FEATURE_DATA_D3D12_OPTIONS o0{};
    D3D12_FEATURE_DATA_D3D12_OPTIONS16 o16{};
    D3D12_FEATURE_DATA_SHADER_MODEL sm{(D3D_SHADER_MODEL)0x66};   // (a runtime or a driver with less: its own, or not at all)
    d->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, &o0, sizeof o0);
    d->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, &o16, sizeof o16);
    if (FAILED(d->CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, &sm, sizeof sm))) sm.HighestShaderModel = (D3D_SHADER_MODEL)0x60;
    return device_lacks((int)o0.ResourceBindingTier, (uint32_t)sm.HighestShaderModel & 15, o16.GPUUploadHeapSupported != FALSE,
                        vendor, env_on("RX_D3D12_ANY_VENDOR"), nullptr);
}

/// Auto's card among the adapters (GPU device row at Auto, no RX_D3D12_ADAPTER), as a place in them: the first this back end
/// can start on, but past the first only a card with its own memory, so a laptop's integrated Intel GPU is never taken over
/// the card the game would play on. None: the first, whose lack is then said. The builder answers the same (build-driver
/// d3d12_gpu.rs `chosen`)
int auto_adapter(const std::vector<bool>& starts, const std::vector<uint64_t>& own_memory) {
    for (size_t i = 0; i < starts.size(); i++)
        if (starts[i] && (!i || own_memory[i] >= 1ull << 30)) return (int)i;
    return 0;
}

/// The adapters to try, best first, as places in names (the high-performance one first): those whose name has `want`
/// (RX_D3D12_ADAPTER) alone when it is set; else the GPU device row's (id, the saved card's; menu, its place, for one saved
/// with no id), then the others, so a card taken out or one that does not start leaves the game Auto's
std::vector<int> adapter_order(const std::vector<std::string>& names, const std::vector<lsvk::gpu_choice::Card>& cards,
                               const char* want, int menu, const char* id, bool* automatic) {
    if (automatic) *automatic = false;
    namespace gc = lsvk::gpu_choice;
    std::vector<int> order;
    if (want && *want) {
        for (size_t i = 0; i < names.size(); i++)
            if (names[i].find(want) != std::string::npos) order.push_back((int)i);
        return order;
    }
    const std::string saved(id, strcspn(id, " \t\r\n"));
    const int chosen = gc::menu_device(saved.empty() ? menu : gc::menu_of_card(cards, saved), (int)cards.size());
    if (chosen >= 0) order.push_back(chosen);
    else if (automatic) *automatic = true;
    for (int i = 0; i < (int)names.size(); i++)
        if (i != chosen) order.push_back(i);
    return order;
}

int start_refused;

bool device_create() {
    diag_before_device();
    if (FAILED(CreateDXGIFactory2(debug_level() > 0 ? DXGI_CREATE_FACTORY_DEBUG : 0, IID_PPV_ARGS(dev.factory.put()))) &&
        FAILED(CreateDXGIFactory2(0, IID_PPV_ARGS(dev.factory.put())))) {
        logf("d3d12: no DXGI factory: this back end draws nothing");
        return false;
    }
    // (the adapter: the high-performance one first, the discrete card; RX_D3D12_ADAPTER=<text>: the first whose name has it)
    const char* want = getenv("RX_D3D12_ADAPTER");
    // else the GPU device row's, told by its PCI ids as Vulkan's is (gpu/vk/gpu_choice.h), and the rest after it
    std::deque<Ref<IDXGIAdapter1>> adapters;   // (a Ref stays where it is made)
    for (UINT i = 0;; i++) {
        Ref<IDXGIAdapter1> a;
        // (DXGI_ERROR_NOT_FOUND past the last; any other error would come for every number after it too)
        if (FAILED(dev.factory->EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IID_PPV_ARGS(a.put())))) break;
        DXGI_ADAPTER_DESC1 desc{};
        if (!a || FAILED(a->GetDesc1(&desc)) || (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE)) continue;
        // (asked with no device made: the row lists the cards that can play)
        if (FAILED(D3D12CreateDevice(a.get(), D3D_FEATURE_LEVEL_12_0, __uuidof(ID3D12Device), nullptr))) {
            logf("d3d12: %s makes no Direct3D 12 device of feature level 12_0", narrow(desc.Description).c_str());
            continue;
        }
        dev.gpu_names.push_back(narrow(desc.Description));
        dev.gpu_cards.push_back({desc.VendorId, desc.DeviceId});
        move_ref(adapters.emplace_back(), a);
    }
    const LsSettings& rows = settings_at_start();
    bool automatic = false;
    std::vector<int> order =
        adapter_order(dev.gpu_names, dev.gpu_cards, want, rows.gpu_device, rows.gpu_device_id, &automatic);
    if (automatic && order.size() > 1) {   // (an NVIDIA or AMD card before an Arc: Auto goes on to the Arc)
        std::vector<bool> starts;
        std::vector<uint64_t> own_memory;
        for (Ref<IDXGIAdapter1>& a : adapters) {
            DXGI_ADAPTER_DESC1 desc{};
            Ref<ID3D12Device> d;
            starts.push_back(SUCCEEDED(a->GetDesc1(&desc)) &&
                             SUCCEEDED(D3D12CreateDevice(a.get(), D3D_FEATURE_LEVEL_12_0, IID_PPV_ARGS(d.put()))) &&
                             !asked_lacks(d.get(), desc.VendorId));
            own_memory.push_back(desc.DedicatedVideoMemory);
        }
        const int first = auto_adapter(starts, own_memory);
        std::stable_partition(order.begin(), order.end(), [first](int i) { return i == first; });
        if (first) logf("d3d12: Auto takes %s: this back end does not start on %s", dev.gpu_names[(size_t)first].c_str(),
                        dev.gpu_names[0].c_str());
    }
    for (const int i : order) {
        Ref<IDXGIAdapter1>& a = adapters[(size_t)i];
        DXGI_ADAPTER_DESC1 desc{};
        if (FAILED(a->GetDesc1(&desc))) continue;
        const std::string& name = dev.gpu_names[(size_t)i];
        Ref<ID3D12Device> d;
        if (FAILED(D3D12CreateDevice(a.get(), D3D_FEATURE_LEVEL_12_0, IID_PPV_ARGS(d.put())))) {
            logf("d3d12: %s makes no Direct3D 12 device of feature level 12_0", name.c_str());
            continue;
        }
        move_ref(dev.adapter, a);
        move_ref(dev.dev, d);
        dev.name = name;
        dev.vendor = desc.VendorId;
        dev.device_id = desc.DeviceId;
        LARGE_INTEGER umd{};
        if (SUCCEEDED(dev.adapter->CheckInterfaceSupport(__uuidof(IDXGIDevice), &umd))) {
            char v[64];
            snprintf(v, sizeof v, "%u.%u.%u.%u", (unsigned)HIWORD(umd.HighPart), (unsigned)LOWORD(umd.HighPart),
                     (unsigned)HIWORD(umd.LowPart), (unsigned)LOWORD(umd.LowPart));
            dev.driver = v;
        }
        break;
    }
    if (!dev.dev) {
        logf("d3d12: no adapter%s%s makes a Direct3D 12 device: this back end draws nothing", want && *want ? " named " : "",
             want && *want ? want : "");
        return false;
    }
    D3D12_COMMAND_QUEUE_DESC q{};
    q.Type = D3D12_COMMAND_LIST_TYPE_DIRECT;
    if (!device_ok(dev.dev->CreateCommandQueue(&q, IID_PPV_ARGS(dev.queue.put())), "CreateCommandQueue") ||
        !device_ok(dev.dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(dev.fence.put())), "CreateFence") ||
        !rtv_heap.create(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 4096) || !dsv_heap.create(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1024))
        return false;
    {
        Ref<IDXGIFactory5> f5;
        BOOL allow = FALSE;
        if (SUCCEEDED(dev.factory->QueryInterface(IID_PPV_ARGS(f5.put()))) &&
            SUCCEEDED(f5->CheckFeatureSupport(DXGI_FEATURE_PRESENT_ALLOW_TEARING, &allow, sizeof allow)))
            dev.tearing = allow != FALSE;
    }
    diag_device_made();
    // (what the later milestones need: the shader model, binding tier, wave sizes, mesh shaders, enhanced barriers)
    D3D12_FEATURE_DATA_SHADER_MODEL sm{(D3D_SHADER_MODEL)0x69};
    while (FAILED(dev.dev->CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, &sm, sizeof sm)) && sm.HighestShaderModel > 0x60)
        sm.HighestShaderModel = (D3D_SHADER_MODEL)(sm.HighestShaderModel - 1);
    D3D12_FEATURE_DATA_D3D12_OPTIONS o0{};
    D3D12_FEATURE_DATA_D3D12_OPTIONS1 o1{};
    D3D12_FEATURE_DATA_D3D12_OPTIONS7 o7{};
    D3D12_FEATURE_DATA_D3D12_OPTIONS12 o12{};
    dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, &o0, sizeof o0);
    dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS1, &o1, sizeof o1);
    dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, &o7, sizeof o7);
    dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, &o12, sizeof o12);
    D3D12_FEATURE_DATA_D3D12_OPTIONS4 o4{};
    dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS4, &o4, sizeof o4);
    dev.caps.shader_model_minor = (uint32_t)sm.HighestShaderModel & 15;
    dev.caps.binding_tier = (int)o0.ResourceBindingTier;
    dev.caps.fp64 = o0.DoublePrecisionFloatShaderOps != FALSE;
    dev.caps.fp16 = o4.Native16BitShaderOpsSupported != FALSE;
    dev.caps.int64 = o1.Int64ShaderOps != FALSE;
    // (64-bit atomics on raw buffers, the storage buffers': shader model 6.6 has them wherever it has 64-bit integers)
    dev.caps.int64_atomics = dev.caps.int64 && dev.caps.shader_model_minor >= 6;
    dev.caps.vp_rt_index_any = o0.VPAndRTArrayIndexFromAnyShaderFeedingRasterizerSupportedWithoutGSEmulation != FALSE;
    dev.caps.wave_min = o1.WaveLaneCountMin;
    dev.caps.wave_max = o1.WaveLaneCountMax;
    // (relaxed format casting: a texture also viewed in other formats of its bits per texel, listed when it is made. target_for's
    // R11G11B10F and RGBA8 render targets that take storage: a shader stores 32-bit integers over them. RX_D3D12_NO_CASTING=1: none)
    dev.caps.enhanced_barriers = o12.EnhancedBarriersSupported != FALSE;
    dev.caps.relaxed_casting = o12.RelaxedFormatCastingSupported != FALSE && !env_on("RX_D3D12_NO_CASTING") &&
                               SUCCEEDED(dev.dev->QueryInterface(IID_PPV_ARGS(dev.dev10.put())));
    // (variable rate shading: the start-up log's tier)
    D3D12_FEATURE_DATA_D3D12_OPTIONS6 o6{};
    if (SUCCEEDED(dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS6, &o6, sizeof o6))) {
        dev.caps.vrs_tier = (int)o6.VariableShadingRateTier;
        dev.caps.vrs_4x = o6.AdditionalShadingRatesSupported != FALSE;
    }
    // (mesh shaders, whose shader model is 6.5: told to Auto (this PC), d3d_menu.cpp; mesh programs are drawn by the
    // fallback either way, docs/d3d12.md section 7)
    dev.caps.mesh_shaders = o7.MeshShaderTier >= D3D12_MESH_SHADER_TIER_1 && dev.caps.shader_model_minor >= 5;
    logf("d3d12: shaders: fp64 %d, fp16 %d, int64 %d, int64 atomics %d, viewport and layer index from any stage %d, mesh shaders %d",
         dev.caps.fp64, dev.caps.fp16, dev.caps.int64, dev.caps.int64_atomics, dev.caps.vp_rt_index_any, dev.caps.mesh_shaders);
    logf("d3d12: %s (vendor %#x, device %#x), driver %s: shader model %d.%d, binding tier %d, waves of %u to %u lanes, mesh "
         "shader tier %d, variable shading rate tier %d%s, enhanced barriers %s, relaxed format casting %s, tearing %s",
         dev.name.c_str(), dev.vendor, dev.device_id, dev.driver.empty() ? "?" : dev.driver.c_str(), sm.HighestShaderModel >> 4,
         sm.HighestShaderModel & 15, (int)o0.ResourceBindingTier, o1.WaveLaneCountMin, o1.WaveLaneCountMax,
         (int)o7.MeshShaderTier, dev.caps.vrs_tier, dev.caps.vrs_4x ? " (4x4 too)" : "", o12.EnhancedBarriersSupported ? "yes" : "no",
         dev.caps.relaxed_casting ? "yes" : (o12.RelaxedFormatCastingSupported ? "off" : "no"), dev.tearing ? "yes" : "no");
    logf("report: gpu %s, Direct3D 12 driver %s", dev.name.c_str(), dev.driver.empty() ? "?" : dev.driver.c_str());
    // (what the draws cannot do without: where one is missing this back end does not start, and the host starts Vulkan)
    D3D12_FEATURE_DATA_D3D12_OPTIONS16 o16{};
    dev.dev->CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, &o16, sizeof o16);
    if (const char* lacks = device_lacks(dev.caps.binding_tier, dev.caps.shader_model_minor, o16.GPUUploadHeapSupported != FALSE,
                                         dev.vendor, env_on("RX_D3D12_ANY_VENDOR"), &start_refused)) {
        logf("d3d12: this back end does not start: it needs %s", lacks);
        return false;
    }
    if (!heap_once_fits()) {   // (known here, before the game has any memory: the host starts Vulkan)
        logf("d3d12: this back end does not start: too little system memory (RX_D3D12_HEAP_ONCE=0 starts it, and the game may crash as an area loads)");
        start_refused = LS_RENDERER_LOW_MEMORY;
        return false;
    }
    return true;
}

}  // namespace d3d
