//! Which GPU the Direct3D 12 back end takes in a game folder, and whether it can play on it, as
//! gpu/d3d12/d3d_device.cpp decides it: the launch, the shader preparation and the preparation's record all go by this one
//! answer. Windows is asked in a process of the builder's own ([`PROBE_ARG`]), as the Vulkan cache's probe is, so a driver
//! that fails or hangs does not take the builder with it.

use crate::shaders::{gpu_settings, row_number, saved_row};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The builder's private subcommand that lists the adapters ([`adapters`]), one line of JSON.
pub const PROBE_ARG: &str = "--probe-direct3d12-adapters";

/// A GPU that makes a Direct3D 12 device, in the order the back end looks at them (the high-performance one first).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    /// Its name, as Windows says it.
    pub name: String,
    /// Its maker's PCI id.
    pub vendor: u32,
    /// Its model's PCI id.
    pub device: u32,
    /// The card's PCI subsystem id.
    pub subsystem: u32,
    /// The chip's revision.
    pub revision: u32,
    /// Its driver's version, as DXGI says it.
    pub driver: String,
    /// What the back end needs that it has not (d3d_device.cpp `device_lacks`): the game starts Vulkan instead.
    pub lacks: Option<String>,
    /// Whether it has memory of its own, 1 GiB at least (a card, not a GPU in the processor: d3d_device.cpp `auto_adapter`).
    pub own_memory: bool,
    /// Whether Windows lets a process hold too little system memory for this GPU ([`MEMORY`]). As the probe found it; in what
    /// [`listed`] gives, part of `lacks` where the back end minds ([`minding_memory`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub short_of_memory: bool,
}

/// The system memory the back end needs past what is used (d3d_memory.cpp `heap_once_fits`, `kLeast`).
#[cfg_attr(not(windows), allow(dead_code, reason = "Windows alone is asked"))]
const MEMORY: u64 = 9 << 30;

/// Whether `budget` with `used` of it taken is too little (0: a GPU with no memory apart, which the back end does not ask).
#[cfg_attr(not(windows), allow(dead_code, reason = "Windows alone is asked"))]
fn short(used: u64, budget: u64) -> bool {
    budget != 0 && budget < used + MEMORY
}

/// `all` with what [`MEMORY`] decides in their `lacks`: where the back end opens the game's memory once (d3d_memory.cpp
/// `heap_once`: `RX_D3D12_HEAP_ONCE`, on for Intel alone when unset, and not with `RX_D3D12_NO_INPLACE`).
fn minding_memory(mut all: Vec<Adapter>, get: &impl Fn(&str) -> Option<String>) -> Vec<Adapter> {
    if !all.iter().any(|a| a.short_of_memory) {
        return all;
    }
    let once = get("RX_D3D12_HEAP_ONCE").filter(|v| !v.is_empty());
    let in_place = !on(get("RX_D3D12_NO_INPLACE").as_deref());
    for a in &mut all {
        let minds = in_place && once.as_deref().map_or(a.vendor == INTEL, |v| on(Some(v)));
        if std::mem::take(&mut a.short_of_memory) && minds && a.lacks.is_none() {
            a.lacks = Some("more system memory than Windows lets the game hold for the GPU".into());
        }
    }
    all
}

/// The maker the back end starts on without `RX_D3D12_ANY_VENDOR` (d3d_device.cpp `device_lacks`): Intel. It is tested on
/// Intel Arc alone, and its earlier heads hung on an RTX 3070 and an RX 9070 XT.
const INTEL: u32 = 0x8086;

/// Whether a switch's value is on as the game reads a bool one (d3d_device.cpp `env_on`): set, not empty, not 0.
fn on(v: Option<&str>) -> bool {
    v.is_some_and(|v| !v.is_empty() && v != "0")
}

/// What the back end needs that `a` has not (d3d_device.cpp `device_lacks`): an Intel GPU unless `any_vendor`
/// (`RX_D3D12_ANY_VENDOR=1`), then Windows' answer.
fn lacks_on(a: &Adapter, any_vendor: bool) -> Option<&str> {
    (a.vendor != INTEL && !any_vendor).then_some("an Intel GPU").or(a.lacks.as_deref())
}

/// Whether the game in `folder` with `profile` can play on Direct3D 12 on this PC once its Renderer row asks: the GPU device
/// row at Auto starts it ([`auto`]: an Intel GPU with what it needs, or any with `RX_D3D12_ANY_VENDOR=1`), or Windows gave no
/// answer and the start decides. A build takes Intel's frame generation for it only then (crate::build). Not short of memory
/// ([`minding_memory`]): what is free as the game is built says nothing of a later start.
pub fn offered(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> bool {
    offered_on(probed().as_deref(), on(switch(folder, profile, get, "RX_D3D12_ANY_VENDOR").as_deref()))
}
fn offered_on(all: Option<&[Adapter]>, any_vendor: bool) -> bool {
    all.is_none_or(|all| auto(all, any_vendor).is_some_and(|a| lacks_on(a, any_vendor).is_none()))
}

/// Auto's adapter (d3d_device.cpp `auto_adapter`): the first the back end can start on, but past the first only a card with
/// its own memory; none: the first, whose lack is then said.
fn auto(all: &[Adapter], any_vendor: bool) -> Option<&Adapter> {
    all.iter()
        .enumerate()
        .find(|(i, a)| lacks_on(a, any_vendor).is_none() && (*i == 0 || a.own_memory))
        .map(|(_, a)| a)
        .or_else(|| all.first())
}

/// The adapter the back end takes (d3d_device.cpp `adapter_order`, gpu/vk/gpu_choice.h): the first whose name has `want`
/// (`RX_D3D12_ADAPTER`); else the GPU device row's, by its saved id, or its place when none was saved; else [`auto`]'s.
fn chosen<'a>(
    all: &'a [Adapter],
    want: Option<&str>,
    menu: usize,
    card: &str,
    any_vendor: bool,
) -> Option<&'a Adapter> {
    if let Some(want) = want.filter(|w| !w.is_empty()) {
        return all.iter().find(|a| a.name.contains(want));
    }
    let card = card.split([' ', '\t', '\r', '\n']).next().unwrap_or("");
    let row = if card.is_empty() { menu.checked_sub(1).and_then(|i| all.get(i)) } else { of_card(all, card) };
    row.or_else(|| auto(all, any_vendor))
}

/// The adapter a saved card id names, `<vendor>:<device>:<n>` in hex, hex and decimal: the same model's n-th, or its last
/// when there are fewer now.
fn of_card<'a>(all: &'a [Adapter], card: &str) -> Option<&'a Adapter> {
    let mut parts = card.split(':');
    let mut hex = || u32::from_str_radix(parts.next()?, 16).ok();
    let (vendor, device) = (hex()?, hex()?);
    let n: usize = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let same: Vec<&Adapter> = all.iter().filter(|a| a.vendor == vendor && a.device == device).collect();
    same.get(n).or(same.last()).copied()
}

/// What the back end does on this PC with the settings and switches of a start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// It plays on this GPU.
    On(Adapter),
    /// It does not start here, and the game starts Vulkan.
    Vulkan,
    /// Windows was not asked, or gave no answer.
    Unknown,
}

fn start_on(
    all: Option<&[Adapter]>,
    want: Option<&str>,
    any_vendor: bool,
    row: impl FnOnce() -> (usize, String),
) -> Start {
    let Some(all) = all else { return Start::Unknown };
    let (menu, card) = if want.is_some_and(|w| !w.is_empty()) { (0, String::new()) } else { row() };
    match chosen(all, want, menu, &card, any_vendor) {
        Some(a) if lacks_on(a, any_vendor).is_none() => Start::On(a.clone()),
        _ => Start::Vulkan,
    }
}

/// A switch as the game started in `folder` with `profile` has it: `get` (the environment and the builder's own), else the
/// file of switches, which a build's `get` does not read (the profile's `longshot_env.txt`, else the game folder's).
pub(crate) fn switch(
    folder: &Path,
    profile: Option<&Path>,
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
) -> Option<String> {
    get(name).or_else(|| {
        let real = |k: &str| match k {
            "LONGSHOT_PROFILE" => profile.map(|p| folder.join(p).into_os_string()),
            _ => get(k).map(Into::into),
        };
        build_core::game_env::resolve(&real, folder, Some(folder)).get(name).map(str::to_owned)
    })
}

/// [`Start`] for the game in `folder` with `profile`.
pub(crate) fn start(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> Start {
    let want = switch(folder, profile, get, "RX_D3D12_ADAPTER");
    let any_vendor = on(switch(folder, profile, get, "RX_D3D12_ANY_VENDOR").as_deref());
    let all = listed(&|k: &str| switch(folder, profile, get, k));
    start_on(all.as_deref(), want.as_deref(), any_vendor, || {
        let (mut menu, mut card) = gpu_settings(folder, profile.map(|p| folder.join(p)).as_deref());
        // (--set's row for one start wins over the saved one, its card's id with it)
        if let Some(n) = set_row(folder, profile, get, "gpu_device", &[]) {
            (menu, card) = (n, String::new());
        }
        (menu, card)
    })
}

/// Graphics row `key` as `--set` (`LONGSHOT_SET`) gives it for one start.
fn set_row(
    folder: &Path,
    profile: Option<&Path>,
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
    names: &[&str],
) -> Option<usize> {
    let (entries, _) = api::settings::run_entries::parse(&switch(folder, profile, get, "LONGSHOT_SET")?);
    row_number(entries.get(&("system/graphics".to_owned(), key.to_owned()))?, names)
        .and_then(|n| usize::try_from(n).ok())
}

/// The Renderer row's choices as the game saves them, by their numbers (game/mods/graphics/mod.toml `renderer`).
const RENDERERS: [&str; 2] = ["vulkan-default", "direct3d-12-experimental"];

/// Whether the Insert menu's Renderer row, as the game in `folder` starts with `profile`, is at Direct3D 12 (its value 1):
/// what a start goes by where no switch chooses the renderer (host/rx_backend.c `d3d12_chosen`).
pub(crate) fn row_chooses(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> bool {
    set_row(folder, profile, get, "renderer", &RENDERERS)
        .unwrap_or_else(|| saved_row(folder, profile.map(|p| folder.join(p)).as_deref(), "renderer", &RENDERERS).0)
        == 1
}

/// The adapters, with the switches `get` gives ([`minding_memory`]).
fn listed(get: &impl Fn(&str) -> Option<String>) -> Option<Vec<Adapter>> {
    probed().map(|all| minding_memory(all, get))
}

/// The adapters, asked again once the answer is a minute old (a build asks several times; a driver may be updated).
#[cfg(windows)]
fn probed() -> Option<Vec<Adapter>> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type Answer = Option<Vec<Adapter>>;
    static LAST: Mutex<Option<(Instant, Answer)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, answer)) = &*last
        && at.elapsed() < Duration::from_secs(60)
    {
        return answer.clone();
    }
    let answer = crate::shaders::own_probe(&[PROBE_ARG]).and_then(|line| serde_json::from_str(&line).ok());
    *last = Some((Instant::now(), answer.clone()));
    answer
}
#[cfg(not(windows))]
fn probed() -> Option<Vec<Adapter>> {
    None
}

/// The adapters as Windows lists them, asked here ([`PROBE_ARG`]'s process).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn adapters() -> Option<Vec<Adapter>> {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS,
        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory6,
    };
    use windows::core::Interface;
    // SAFETY: plain calls of DXGI and Direct3D 12 through their bindings, each result checked before it is used.
    let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.ok()?;
    let mut all = Vec::new();
    for i in 0.. {
        // SAFETY: as above.
        let Ok(a) =
            (unsafe { factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) })
        else {
            break;
        };
        // SAFETY: as above.
        let Ok(desc) = (unsafe { a.GetDesc1() }) else { continue };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: as above; `device` outlives the call.
        if unsafe { D3D12CreateDevice(&a, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            continue;
        }
        let Some(device) = device else { continue };
        // SAFETY: as above.
        let driver = unsafe { a.CheckInterfaceSupport(&IDXGIDevice::IID) }.unwrap_or(0) as u64;
        let end = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
        all.push(Adapter {
            name: String::from_utf16_lossy(&desc.Description[..end]),
            vendor: desc.VendorId,
            device: desc.DeviceId,
            subsystem: desc.SubSysId,
            revision: desc.Revision,
            driver: format!(
                "{}.{}.{}.{}",
                driver >> 48,
                (driver >> 32) & 0xffff,
                (driver >> 16) & 0xffff,
                driver & 0xffff
            ),
            lacks: lacks(&device).map(str::to_owned),
            own_memory: desc.DedicatedVideoMemory >= 1 << 30,
            short_of_memory: short_of_memory(&a),
        });
    }
    Some(all)
}

/// d3d_memory.cpp `heap_once_fits`, asked as d3d_present.cpp `system_memory_use` does; no answer: not short.
#[cfg(windows)]
#[allow(unsafe_code)]
fn short_of_memory(adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1) -> bool {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
    };
    use windows::core::Interface;
    let Ok(adapter) = adapter.cast::<IDXGIAdapter3>() else { return false };
    let mut m = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: `m` is the structure the call fills, and outlives it.
    let asked = unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut m) };
    asked.is_ok() && short(m.CurrentUsage, m.Budget)
}

/// d3d_device.cpp `device_lacks`.
#[cfg(windows)]
#[allow(unsafe_code)]
fn lacks(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> Option<&'static str> {
    use windows::Win32::Graphics::Direct3D12::{
        D3D_SHADER_MODEL, D3D12_FEATURE, D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_D3D12_OPTIONS16,
        D3D12_FEATURE_DATA_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS16, D3D12_FEATURE_DATA_SHADER_MODEL,
        D3D12_FEATURE_SHADER_MODEL,
    };
    fn ask<T>(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device, what: D3D12_FEATURE, data: &mut T) -> bool {
        // SAFETY: `data` is the structure `what` is answered in, its size given with it.
        unsafe { device.CheckFeatureSupport(what, (&raw mut *data).cast(), size_of::<T>() as u32) }.is_ok()
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    if !ask(device, D3D12_FEATURE_D3D12_OPTIONS, &mut options) || options.ResourceBindingTier.0 < 3 {
        return Some("resource binding tier 3");
    }
    // (6.6 asked for: a runtime or a driver with less answers with its own, or not at all)
    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL(0x66) };
    if !ask(device, D3D12_FEATURE_SHADER_MODEL, &mut model) || model.HighestShaderModel.0 < 0x66 {
        return Some("shader model 6.6");
    }
    let mut heaps = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    if !ask(device, D3D12_FEATURE_D3D12_OPTIONS16, &mut heaps) || !heaps.GPUUploadHeapSupported.as_bool() {
        return Some("GPU upload heaps (resizable BAR turned on, and Windows 11)");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, vendor: u32, device: u32) -> Adapter {
        Adapter { name: name.into(), vendor, device, driver: "32.0.1.2".into(), own_memory: true, ..Adapter::default() }
    }

    #[test]
    fn the_gpu_is_the_one_the_back_end_takes() {
        let all = [
            card("NVIDIA GeForce RTX 4070", 0x10de, 0x2786),
            card("Intel(R) Arc(TM) A750 Graphics", 0x8086, 0x56a1),
            card("Intel(R) Arc(TM) A750 Graphics", 0x8086, 0x56a1),
        ];
        let is = |want: Option<&str>, menu, id: &str| {
            chosen(&all, want, menu, id, true).map(|a| all.iter().position(|b| std::ptr::eq(a, b)).unwrap())
        };
        assert_eq!(is(None, 0, ""), Some(0), "Auto: the high-performance one");
        assert_eq!(is(None, 2, ""), Some(1), "a place, with no card saved");
        assert_eq!(is(None, 9, ""), Some(0), "a place past them: Auto");
        assert_eq!(is(None, 1, "8086:56a1:1"), Some(2), "the saved card wins over its place");
        assert_eq!(is(None, 1, "8086:56a1:5"), Some(2), "the same model's last");
        assert_eq!(is(None, 2, "1002:7480:0"), Some(0), "a card taken out: Auto");
        assert_eq!(is(Some("Arc"), 1, "10de:2786:0"), Some(1), "RX_D3D12_ADAPTER wins over the row");
        assert_eq!(is(Some("Radeon"), 0, ""), None, "and takes no other");
    }

    #[test]
    fn a_gpu_the_back_end_cannot_start_on_plays_vulkan() {
        let mut all = [card("A", INTEL, 1), card("B", INTEL, 2)];
        let row = |n| move || (n, String::new());
        assert_eq!(start_on(Some(&all), None, false, row(0)), Start::On(all[0].clone()));
        all[0].lacks = Some("shader model 6.6".into());
        assert_eq!(
            start_on(Some(&all), None, false, row(0)),
            Start::On(all[1].clone()),
            "Auto goes on to the next card"
        );
        assert_eq!(start_on(Some(&all), None, false, row(1)), Start::Vulkan, "a card chosen: no other in its place");
        all[1].own_memory = false;
        assert_eq!(start_on(Some(&all), None, false, row(0)), Start::Vulkan, "nor a GPU in the processor for Auto");
        all[1].own_memory = true;
        assert_eq!(start_on(Some(&all), None, false, row(2)), Start::On(all[1].clone()));
        assert_eq!(start_on(Some(&all), Some("C"), false, row(2)), Start::Vulkan, "none of that name");
        assert_eq!(start_on(Some(&[]), None, false, row(0)), Start::Vulkan);
        assert_eq!(start_on(None, None, false, row(0)), Start::Unknown);
    }

    /// Too little system memory plays Vulkan, as the back end's own check answers, unless a switch turns that off.
    #[test]
    fn too_little_system_memory_plays_vulkan() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../gpu/d3d12/d3d_memory.cpp");
        let least = format!("constexpr uint64_t kLeast = {}ull << 30;", MEMORY >> 30);
        assert!(std::fs::read_to_string(source).unwrap().contains(&least), "d3d_memory.cpp asks for another amount");
        assert!(!short(0, MEMORY) && short(1, MEMORY) && short(0, MEMORY - 1), "what is used counts");
        assert!(!short(0, 0), "a GPU with no memory apart is not asked");

        let arc = Adapter { short_of_memory: true, ..card("Intel(R) Arc(TM) A750 Graphics", INTEL, 0x56a1) };
        let with = |a: &Adapter, set: &[(&str, &str)]| {
            let get = |k: &str| set.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_owned());
            minding_memory(vec![a.clone()], &get)
        };
        let row = || (0, String::new());
        assert_eq!(start_on(Some(&with(&arc, &[])), None, false, row), Start::Vulkan);
        assert!(!offered_on(Some(&with(&arc, &[])), false));
        assert!(
            offered_on(Some(std::slice::from_ref(&arc)), false),
            "as offered asks: the build takes frame generation"
        );
        let plenty = Adapter { short_of_memory: false, ..arc.clone() };
        for off in [("RX_D3D12_HEAP_ONCE", "0"), ("RX_D3D12_NO_INPLACE", "1")] {
            // (the record's key is as on a PC with plenty)
            assert_eq!(with(&arc, &[off]), std::slice::from_ref(&plenty), "{off:?}");
        }
        assert_eq!(with(&plenty, &[]), std::slice::from_ref(&plenty));
        let other = Adapter { vendor: 0x1002, ..arc };
        assert!(with(&other, &[])[0].lacks.is_none(), "another maker's: off there unless asked");
        assert!(with(&other, &[("RX_D3D12_HEAP_ONCE", "1")])[0].lacks.is_some());
    }

    #[test]
    fn it_starts_on_intel_alone_unless_any_vendor() {
        let all = [
            card("NVIDIA GeForce RTX 4070", 0x10de, 0x2786),
            card("AMD Radeon RX 9070 XT", 0x1002, 0x7550),
            card("Intel(R) Arc(TM) A750 Graphics", INTEL, 0x56a1),
        ];
        let row = |n| move || (n, String::new());
        assert_eq!(start_on(Some(&all), None, false, row(1)), Start::Vulkan, "NVIDIA: Vulkan");
        assert_eq!(start_on(Some(&all), None, false, row(2)), Start::Vulkan, "AMD: Vulkan");
        assert_eq!(start_on(Some(&all), None, false, row(3)), Start::On(all[2].clone()), "Intel: Direct3D 12");
        assert_eq!(
            start_on(Some(&all), None, true, row(1)),
            Start::On(all[0].clone()),
            "NVIDIA with RX_D3D12_ANY_VENDOR=1"
        );
        assert_eq!(
            start_on(Some(&all), None, true, row(2)),
            Start::On(all[1].clone()),
            "AMD with RX_D3D12_ANY_VENDOR=1"
        );

        assert!(offered_on(Some(&all), false), "an Arc after an NVIDIA card: Auto takes it");
        assert_eq!(start_on(Some(&all), None, false, row(0)), Start::On(all[2].clone()), "and so does the start");
        assert!(!offered_on(Some(&all[..2]), false), "no Intel GPU");
        assert!(offered_on(Some(&all[..2]), true), "but with RX_D3D12_ANY_VENDOR=1");
        let mut arc = all[2].clone();
        arc.lacks = Some("GPU upload heaps".into());
        assert!(!offered_on(Some(&[arc]), false), "an Arc without GPU upload heaps");
        assert!(offered_on(None, false), "Windows gave no answer: offered, and the start decides");
        assert!(!offered_on(Some(&[]), false), "no GPU");

        assert!(
            on(Some("1")) && on(Some("yes")) && !on(Some("0")) && !on(Some("")) && !on(None),
            "as the game reads it"
        );
    }

    #[test]
    fn the_renderer_row_is_the_saved_one_unless_set_for_one_start() {
        let d = crate::scratch("d3d12-row");
        let profile = d.join("profile");
        std::fs::create_dir_all(profile.join("settings")).unwrap();
        let none = |_: &str| None;
        assert!(!row_chooses(&d, Some(&profile), &none), "nothing saved: Vulkan");
        let save = |v: &str| {
            let text = format!("[\"system/graphics\"]\nrenderer = {v}\n");
            std::fs::write(profile.join("settings/settings.toml"), text).unwrap();
        };
        save("1");
        assert!(row_chooses(&d, Some(&profile), &none));
        let set =
            |v: &'static str| move |k: &str| (k == "LONGSHOT_SET").then(|| format!("system/graphics:renderer={v}"));
        assert!(!row_chooses(&d, Some(&profile), &set("0")), "--set's row wins for one start");
        save("0");
        assert!(!row_chooses(&d, Some(&profile), &none) && row_chooses(&d, Some(&profile), &set("1")));
        // (the game saves a choice by its name)
        save("\"direct3d-12-experimental\"");
        assert!(row_chooses(&d, Some(&profile), &none), "the row as the game writes it");
        assert!(!row_chooses(&d, Some(&profile), &set("vulkan-default")));
        save("\"vulkan-default\"");
        assert!(!row_chooses(&d, Some(&profile), &none));
        assert!(row_chooses(&d, Some(&profile), &set("direct3d-12-experimental")));
    }

    #[test]
    fn the_renderer_rows_names_are_the_declared_choices() {
        let toml = std::fs::read_to_string(
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../..")).join("game/mods/graphics/mod.toml"),
        )
        .unwrap();
        let mods: toml::Table = toml.parse().unwrap();
        let row = mods["settings"].as_array().unwrap().iter().find(|s| s["id"].as_str() == Some("renderer")).unwrap();
        let names: Vec<String> = row["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| api::settings::decl::choice_name(o.as_str().unwrap()))
            .collect();
        assert_eq!(names, RENDERERS);
    }

    #[test]
    fn a_build_reads_the_switches_the_game_starts_with() {
        let d = crate::scratch("d3d12-switches");
        let profile = d.join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("longshot_env.txt"), "RX_D3D12=0\n").unwrap();
        let none = |_: &str| None;
        assert_eq!(switch(&d, Some(&profile), &none, "RX_D3D12").as_deref(), Some("0"));
        assert_eq!(switch(&d, None, &none, "RX_D3D12"), None);
        let set = |k: &str| (k == "RX_D3D12").then(|| "1".to_string());
        assert_eq!(switch(&d, Some(&profile), &set, "RX_D3D12").as_deref(), Some("1"), "the environment first");
    }
}
