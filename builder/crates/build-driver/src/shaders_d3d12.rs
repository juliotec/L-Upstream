//! The record of the Direct3D 12 back end's shader preparation (gpu/d3d12/d3d_prepare.cpp), apart from the Vulkan one's
//! ([`crate::shaders::Record`]): what it was made from and how much it left, so a game folder whose back end changed is
//! prepared for the one it plays on, and one prepared already is not prepared again at each start. It is in the game
//! folder's `cache/`, as that back end's caches are: they are no part of the shared shader cache folder.

use crate::d3d12_gpu::{self, Start};
use crate::shaders::{D3D12_MODULE, chooses_d3d12, d3d12_driver_id, gpu_settings};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The record, in the game folder.
const RECORD: &str = "cache/longshot_d3d12_prepared.json";
/// The key of the last preparation that failed, in the game folder.
const FAILED: &str = "cache/longshot_d3d12_prepare_failed.txt";
/// The program cache the preparation fills, then the pipelines made from it (gpu/d3d12/d3d_progcache.cpp, d3d_pipestore.cpp).
const PROGRAMS: &str = "cache/longshot_d3d12_programs.bin";
const PIPELINES: &str = "cache/longshot_d3d12_pipelines.bin";

/// A preparation that got to its end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// Of the files below and the driver.
    key: String,
    /// The program cache's size then: the game only adds to it, and starts it over, shorter, when it is of no use.
    programs: u64,
    /// Each file it was made from: its name, size, write time (ns since 1970) and SHA-1, which is taken again only when
    /// the size or the time moved.
    files: Vec<(String, u64, u64, String)>,
}

/// Whether the game in `folder`, started with `profile`, plays on the Direct3D 12 back end: the folder has it, a switch
/// (the environment's, `get`, or the file of switches') or else the Renderer row chooses it, and the GPU it takes can run it.
pub(crate) fn plays(
    folder: &Path,
    profile: Option<&Path>,
    windows: bool,
    get: &impl Fn(&str) -> Option<String>,
) -> bool {
    plays_where(folder, profile, windows, get, || d3d12_gpu::start(folder, profile, get))
}

fn plays_where(
    folder: &Path,
    profile: Option<&Path>,
    windows: bool,
    get: &impl Fn(&str) -> Option<String>,
    start: impl FnOnce() -> Start,
) -> bool {
    windows && folder.join(D3D12_MODULE).is_file() && chosen_where(folder, profile, get, start)
}

/// [`plays`], the folder's back end not looked at: a build that is making it.
pub(crate) fn chosen(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> bool {
    chosen_where(folder, profile, get, || d3d12_gpu::start(folder, profile, get))
}

fn chosen_where(
    folder: &Path,
    profile: Option<&Path>,
    get: &impl Fn(&str) -> Option<String>,
    start: impl FnOnce() -> Start,
) -> bool {
    let switches = |k: &str| d3d12_gpu::switch(folder, profile, get, k);
    chooses_d3d12(&switches, || d3d12_gpu::row_chooses(folder, profile, get)) && start() != Start::Vulkan
}

/// The GPU the game in `folder` plays on with `profile`'s settings, and its driver: the adapter the back end takes.
/// Where Windows did not say, each adapter's driver and what chooses among them.
fn driver_of(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> Option<String> {
    match d3d12_gpu::start(folder, profile, get) {
        Start::On(adapter) => serde_json::to_string(&adapter).ok(),
        _ => d3d12_driver_id(|| gpu_settings(folder, profile), &|k| d3d12_gpu::switch(folder, profile, get, k)),
    }
}

/// What the preparation is made from: the back end, Mesa's compiler and the game's shader list.
fn inputs(folder: &Path) -> [(&'static str, PathBuf); 3] {
    [
        (D3D12_MODULE, folder.join(D3D12_MODULE)),
        ("spirv_to_dxil.dll", folder.join("spirv_to_dxil.dll")),
        ("longshot_shaders.bin", build_core::game_layout::data(folder).join("longshot_shaders.bin")),
    ]
}

fn read(folder: &Path) -> Record {
    std::fs::read(folder.join(RECORD)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The record a preparation made now would leave, for `driver`; `None` when one of its files is missing.
fn now(folder: &Path, driver: &str, last: &Record) -> Option<Record> {
    let mut key = build_base::key::Key::new();
    key.text("driver", driver);
    let mut files = Vec::new();
    for (name, path) in inputs(folder) {
        let meta = std::fs::metadata(&path).ok()?;
        let time = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
        let had = last.files.iter().find(|f| f.0 == name && f.1 == meta.len() && f.2 == time);
        let sha = had.map_or_else(|| build_base::key::file_sha1(&path).ok(), |f| Some(f.3.clone()))?;
        key.text(name, &sha);
        files.push((name.to_string(), meta.len(), time, sha));
    }
    let programs = std::fs::metadata(folder.join(PROGRAMS)).map_or(0, |m| m.len());
    Some(Record { key: key.hex(), programs, files })
}

fn kept_for(folder: &Path, driver: &str) -> bool {
    let last = read(folder);
    last.programs > 0
        && folder.join(PIPELINES).is_file()
        && now(folder, driver, &last).is_some_and(|n| n.key == last.key && n.programs >= last.programs)
}

/// Whether the folder's last preparation still stands: the same back end, compiler, shader list and driver, and its
/// caches there.
pub(crate) fn kept(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> bool {
    driver_of(folder, profile, get).is_some_and(|d| kept_for(folder, &d))
}

/// Whether a build would prepare now: not kept, and not tried for these very inputs and failed.
pub(crate) fn would_prepare(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) -> bool {
    let Some(driver) = driver_of(folder, profile, get) else { return true };
    if kept_for(folder, &driver) {
        return false;
    }
    let key = now(folder, &driver, &read(folder)).map(|n| n.key);
    key.is_none_or(|k| std::fs::read_to_string(folder.join(FAILED)).map_or(true, |f| f.trim() != k))
}

/// A preparation that got to its end, recorded (best effort: without it the next build prepares again, which only looks
/// up what is kept).
pub(crate) fn remember(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) {
    if let Some(d) = driver_of(folder, profile, get) {
        remember_for(folder, &d);
    }
}

fn remember_for(folder: &Path, driver: &str) {
    if let Some(text) = now(folder, driver, &Record::default()).and_then(|rec| serde_json::to_vec(&rec).ok()) {
        let _ = build_base::fsx::write_if_changed(&folder.join(RECORD), &text);
        let _ = std::fs::remove_file(folder.join(FAILED));
    }
}

/// The record let go before a preparation starts: one stopped half-way must not count.
pub(crate) fn forget(folder: &Path) {
    let _ = std::fs::remove_file(folder.join(RECORD));
}

/// A preparation that failed for these inputs, noted: not tried again at each start.
pub(crate) fn note_failed(folder: &Path, profile: Option<&Path>, get: &impl Fn(&str) -> Option<String>) {
    if let Some(d) = driver_of(folder, profile, get) {
        note_failed_for(folder, &d);
    }
}

fn note_failed_for(folder: &Path, driver: &str) {
    if let Some(rec) = now(folder, driver, &Record::default()) {
        let _ = std::fs::create_dir_all(folder.join("cache"));
        let _ = build_base::fsx::write_if_changed(&folder.join(FAILED), rec.key.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = crate::scratch(name);
        std::fs::create_dir_all(d.join("cache")).unwrap();
        let put = |p: PathBuf, b: &[u8]| std::fs::write(p, b).unwrap();
        put(d.join(D3D12_MODULE), b"back end");
        put(d.join("spirv_to_dxil.dll"), b"mesa");
        let list = build_core::game_layout::data(&d).join("longshot_shaders.bin");
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        put(list, b"HKSEED01");
        put(d.join(PROGRAMS), b"programs");
        put(d.join(PIPELINES), b"pipelines");
        d
    }

    #[test]
    fn a_preparation_is_kept_until_its_back_end_its_driver_or_its_caches_change() {
        let d = folder("d3d12-record");
        let none = |_: &str| None;
        let on = || Start::On(d3d12_gpu::Adapter::default());
        let row = |k: &str| (k == "LONGSHOT_SET").then(|| "system/graphics:renderer=1".to_string());
        assert!(!plays_where(&d, None, true, &none, on), "built in, the Renderer row at Vulkan: Vulkan's prepared");
        assert!(plays_where(&d, None, true, &row, on) && !plays_where(&d, None, false, &row, on));
        assert!(plays_where(&d, None, true, &row, || Start::Unknown));
        assert!(!plays_where(&d, None, true, &row, || Start::Vulkan), "a GPU it cannot start on: Vulkan's prepared");
        let vulkan = |k: &str| (k == "RX_D3D12").then(|| "0".to_string());
        assert!(!plays_where(&d, None, true, &vulkan, on), "Vulkan chosen: its shaders prepared");
        let profile = d.join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("longshot_env.txt"), "RX_D3D12=0\n").unwrap();
        assert!(!plays_where(&d, Some(&profile), true, &row, on), "chosen in the file the launch reads");
        assert!(!kept_for(&d, "driver 1"), "never prepared: the Vulkan preparation's record says nothing of this one");
        remember_for(&d, "driver 1");
        assert!(kept_for(&d, "driver 1"));
        assert!(!kept_for(&d, "driver 2"), "another driver");
        // (the game adds programs in play; a cache started over is shorter)
        std::fs::write(d.join(PROGRAMS), b"programs and more").unwrap();
        assert!(kept_for(&d, "driver 1"));
        std::fs::write(d.join(PROGRAMS), b"new").unwrap();
        assert!(!kept_for(&d, "driver 1"));
        std::fs::write(d.join(PROGRAMS), b"programs").unwrap();
        std::fs::write(d.join(D3D12_MODULE), b"another back end").unwrap();
        assert!(!kept_for(&d, "driver 1"));
        remember_for(&d, "driver 1");
        assert!(kept_for(&d, "driver 1"));
        std::fs::remove_file(d.join(PIPELINES)).unwrap();
        assert!(!kept_for(&d, "driver 1"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_preparation_stopped_half_way_does_not_count_and_a_failed_one_is_noted_for_its_inputs() {
        let d = folder("d3d12-record-failed");
        remember_for(&d, "driver 1");
        forget(&d);
        assert!(!kept_for(&d, "driver 1"));
        note_failed_for(&d, "driver 1");
        let noted = std::fs::read_to_string(d.join(FAILED)).unwrap();
        assert_eq!(Some(&noted), now(&d, "driver 1", &Record::default()).map(|n| n.key).as_ref());
        assert_ne!(Some(&noted), now(&d, "driver 2", &Record::default()).map(|n| n.key).as_ref());
        remember_for(&d, "driver 1");
        assert!(!d.join(FAILED).exists(), "prepared since");
        std::fs::remove_dir_all(d).unwrap();
    }
}
