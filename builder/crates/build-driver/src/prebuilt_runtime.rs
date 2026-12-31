//! A runtime built with no game in it (`longshot-packager compile --runtime <dir>`), for every player's game module: the
//! executable and the renderer's module, on Windows the Direct3D 12 back end's too with Mesa's shader compiler, which it
//! loads, and [`MANIFEST`], which says what they are. The host's libraries (FFmpeg, SDL,
//! OpenXR's loader) are not among them: every build takes those from tools.lock's.
//!
//! [`write`] makes the folder and reads it back with [`open`], as the builder that carries it does ([`chosen`]), so a
//! release whose runtime does not fit its own builder stops where it is made.

use build_base::key::sha256_file;
use build_core::{Error, IoContext, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The manifest's file, in the runtime's folder.
pub const MANIFEST: &str = "runtime.json";

/// The manifest's format.
const FORMAT: u32 = 1;

/// The CPU level a runtime for every player is built at.
pub const CPU: &str = "x86-64-v3";

/// For development: a folder whose runtime a build is made over, in place of the one its tree carries ([`carried`]).
pub const SWITCH: &str = "LONGSHOT_PREBUILT_RUNTIME";

/// What a prebuilt runtime says in its `hello` for the stamp of the builder that built the game: it is every builder's.
/// Whose game the folder is, its record says ([`crate::folder::Record::runtime`]).
pub const STAMP: &str = "prebuilt";

/// The folder [`SWITCH`] names now, if any: what the record keeps, so a play after it changed builds again. An on or off
/// word names none (nightlies had the runtime behind `1`).
pub fn switch(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    let v = get(SWITCH)?.trim().to_string();
    (!v.is_empty() && build_core::switch(&v).is_none()).then_some(v)
}

/// Where the tree a release carries holds the runtime for its platform (`longshot-packager release sources --add`,
/// each file by its name). A checkout never has it.
pub fn carried(root: &Path, windows: bool) -> PathBuf {
    root.join("prebuilt_runtime").join(platform(windows))
}

/// The runtime a build from the tree at `root` is made over, checked, and its manifest: the one in the folder `named`
/// ([`switch`]), else the one the tree carries. `None`: the tree carries none (a checkout, a commit's source), and
/// everything is compiled here.
pub fn chosen(root: &Path, windows: bool, named: Option<&str>) -> Result<Option<(PathBuf, Manifest)>> {
    let dir = named.map_or_else(|| carried(root, windows), PathBuf::from);
    // (none carried is no folder at all: one there without its manifest is a damaged runtime, which `open` refuses)
    if named.is_none() && !dir.try_exists().at(&dir)? {
        return Ok(None);
    }
    let m = open(&dir, windows)?;
    Ok(Some((dir, m)))
}

/// One of the runtime's files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    /// Its bytes.
    pub size: u64,
    /// Its SHA-256.
    pub sha256: String,
}

/// What a runtime is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// [`FORMAT`].
    pub format: u32,
    /// The version its log's first line says.
    pub version: String,
    /// `windows-x64` or `linux-x64`.
    pub platform: String,
    /// The CPU level of its code.
    pub cpu: String,
    /// The game module's ABI it speaks (builder/rt/a64.h A64_MODULE_ABI).
    pub module_abi: u32,
    /// Its files, by name.
    pub files: BTreeMap<String, File>,
}

impl Manifest {
    /// Whether it has the Direct3D 12 back end (Windows).
    pub fn has_d3d12(&self) -> bool {
        self.files.contains_key(build_compile::D3D12_MODULE)
    }
}

/// Writes the runtime `files` (as the links left them) into `dir`, an earlier runtime's there replaced.
pub fn write(dir: &Path, files: &[&Path], windows: bool, version: String, cpu: String) -> Result<Manifest> {
    std::fs::create_dir_all(dir).at(dir)?;
    let at = dir.join(MANIFEST);
    // (gone first: a write stopped half-way leaves no manifest over other files)
    build_base::fsx::remove_file(&at)?;
    let mut m = Manifest {
        format: FORMAT,
        version,
        platform: platform(windows).into(),
        cpu,
        module_abi: lift::whole::module_abi_here(),
        files: BTreeMap::new(),
    };
    for from in files {
        let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let to = dir.join(&name);
        std::fs::copy(from, &to).at(&to)?;
        let (sha256, size) = sha256_file(&to).at(&to)?;
        m.files.insert(name, File { size, sha256 });
    }
    let mut text = serde_json::to_vec_pretty(&m).map_err(|e| Error::format(MANIFEST, e.to_string()))?;
    text.push(b'\n');
    std::fs::write(&at, text).at(&at)?;
    open(dir, windows)
}

/// The runtime in `dir`, for this builder's game modules on Windows or Linux: refused when it is of another format,
/// platform or module ABI, or a file is not the one the manifest names.
pub fn open(dir: &Path, windows: bool) -> Result<Manifest> {
    let at = dir.join(MANIFEST);
    let bad = |why: String| Error::format(at.display().to_string(), why);
    let text = std::fs::read(&at).at(&at)?;
    let m: Manifest = serde_json::from_slice(&text).map_err(|e| bad(e.to_string()))?;
    let here = lift::whole::module_abi_here();
    if m.format != FORMAT {
        return Err(bad(format!("format {}, this builder reads {FORMAT}", m.format)));
    }
    if m.platform != platform(windows) {
        return Err(bad(format!("a runtime for {}, not {}", m.platform, platform(windows))));
    }
    if m.module_abi != here {
        return Err(bad(format!(
            "it speaks the game module's ABI {}, this builder's lift writes {here}",
            m.module_abi
        )));
    }
    let exe = build_core::game_layout::program_name(windows);
    // (Windows: the Direct3D 12 back end too, so that no release goes out without it and drops it from a player's game)
    for name in [exe, renderer(windows)].into_iter().chain(windows.then_some(build_compile::D3D12_MODULE)) {
        if !m.files.contains_key(name) {
            return Err(bad(format!("it has no {name}")));
        }
    }
    if m.has_d3d12() && !m.files.contains_key(crate::runtimes::MESA_NAME) {
        return Err(bad(format!(
            "it has no {}, which {} loads",
            crate::runtimes::MESA_NAME,
            build_compile::D3D12_MODULE
        )));
    }
    for (name, f) in &m.files {
        if Path::new(name).file_name().is_none_or(|n| n != name.as_str()) {
            return Err(bad(format!("{name:?} is no file's name")));
        }
        let path = dir.join(name);
        if sha256_file(&path).at(&path)? != (f.sha256.clone(), f.size) {
            return Err(bad(format!("{name} is not the file it names")));
        }
    }
    Ok(m)
}

fn renderer(windows: bool) -> &'static str {
    if windows { "longshot_vk.dll" } else { "longshot_vk.so" }
}

fn platform(windows: bool) -> &'static str {
    if windows { "windows-x64" } else { "linux-x64" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runtime_is_read_back_and_one_that_does_not_fit_is_refused() {
        let d = crate::scratch("prebuilt-runtime");
        let (exe, vk) = (build_core::game_layout::program_name(true), renderer(true));
        std::fs::write(d.join(exe), "the executable").unwrap();
        std::fs::write(d.join(vk), "the renderer").unwrap();
        // (the Direct3D 12 back end, and the compiler it loads)
        let (d3d12, mesa) = (d.join(build_compile::D3D12_MODULE), d.join(crate::runtimes::MESA_NAME));
        std::fs::write(&d3d12, "the other renderer").unwrap();
        std::fs::write(&mesa, "its compiler").unwrap();
        let (out, from) = (d.join("out"), [d.join(exe), d.join(vk), d3d12, mesa]);
        let make = |files: &[&Path]| write(&out, files, true, "v1".into(), CPU.into());
        let m = make(&[&from[0], &from[1], &from[2], &from[3]]).unwrap();
        assert_eq!((m.platform.as_str(), m.files.len(), m.files[exe].size), ("windows-x64", 4, 14));
        assert!(m.has_d3d12());
        assert_eq!(open(&out, true).unwrap(), m);
        let refused = |why: &str| {
            let e = open(&out, true).unwrap_err().to_string();
            assert!(e.contains(why), "{why}: {e}");
        };
        assert!(open(&out, false).unwrap_err().to_string().contains("not linux-x64"));
        let put = |m: &Manifest| std::fs::write(out.join(MANIFEST), serde_json::to_vec(m).unwrap()).unwrap();
        put(&Manifest { module_abi: m.module_abi + 1, ..m.clone() });
        refused("the game module's ABI");
        put(&Manifest { format: FORMAT + 1, ..m.clone() });
        refused("format");
        let mut out_of_it = m.clone();
        out_of_it.files.insert("../x".into(), m.files[exe].clone());
        put(&out_of_it);
        refused("no file's name");
        put(&m);
        std::fs::write(out.join(vk), "another file").unwrap();
        refused("is not the file it names");
        // (a Windows release never without the Direct3D 12 back end, nor that without the compiler it loads)
        std::fs::write(d.join(vk), "the renderer").unwrap();
        let lacks = |files: &[&Path], name: &str| {
            let e = make(files).unwrap_err().to_string();
            assert!(e.contains(&format!("it has no {name}")), "{name}: {e}");
        };
        lacks(&[&from[0], &from[1], &from[2]], crate::runtimes::MESA_NAME);
        lacks(&[&from[0], &from[1]], build_compile::D3D12_MODULE);
        lacks(&[&from[0]], vk);
    }

    #[test]
    fn a_tree_s_own_runtime_is_taken_or_a_named_folder_s() {
        let set = |v: &'static str| switch(move |n| (n == SWITCH).then(|| v.to_string()));
        assert_eq!((switch(|_| None), set(""), set("0"), set("off")), (None, None, None, None));
        assert_eq!((set(" 1 "), set("on"), set(" /a/b ")), (None, None, Some("/a/b".into())));

        let d = crate::scratch("prebuilt-runtime-chosen");
        let (exe, vk) = (d.join(build_core::game_layout::program_name(false)), d.join(renderer(false)));
        std::fs::write(&exe, "the executable").unwrap();
        std::fs::write(&vk, "the renderer").unwrap();
        assert!(chosen(&d, false, None).unwrap().is_none(), "none carried: compiled here");
        assert!(chosen(&d, false, Some(&d.display().to_string())).is_err(), "a folder named that has none");
        let at = carried(&d, false);
        let m = write(&at, &[&exe, &vk], false, "v1".into(), CPU.into()).unwrap();
        assert_eq!(chosen(&d, false, None).unwrap(), Some((at.clone(), m.clone())));
        assert!(chosen(&d, true, None).unwrap().is_none(), "another platform's");
        assert_eq!(chosen(Path::new("/none"), false, Some(&at.display().to_string())).unwrap(), Some((at.clone(), m)));
        std::fs::write(at.join(renderer(false)), "damaged").unwrap();
        assert!(chosen(&d, false, None).is_err(), "a damaged one stops the build");
        std::fs::remove_file(at.join(MANIFEST)).unwrap();
        assert!(chosen(&d, false, None).is_err(), "one without its manifest is not taken for none");
    }
}
