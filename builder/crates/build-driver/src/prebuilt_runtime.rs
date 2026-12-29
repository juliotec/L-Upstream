//! A runtime built with no game in it (`longshot-packager compile --runtime <dir>`), for every player's game module: the
//! executable and the renderer's module, and [`MANIFEST`], which says what they are. The host's libraries (FFmpeg, SDL,
//! OpenXR's loader) are not among them: every build takes those from tools.lock's.
//!
//! [`write`] makes the folder and reads it back with [`open`], as a builder that carries it will, so a release whose
//! runtime does not fit its own builder stops where it is made.

use build_base::key::sha256_file;
use build_core::{Error, IoContext, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The manifest's file, in the runtime's folder.
pub const MANIFEST: &str = "runtime.json";

/// The manifest's format.
const FORMAT: u32 = 1;

/// The CPU level a runtime for every player is built at.
pub const CPU: &str = "x86-64-v3";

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
    for name in [exe, renderer(windows)] {
        if !m.files.contains_key(name) {
            return Err(bad(format!("it has no {name}")));
        }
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
        let (out, from) = (d.join("out"), [d.join(exe), d.join(vk)]);
        let make = |files: &[&Path]| write(&out, files, true, "v1".into(), CPU.into());
        let m = make(&[&from[0], &from[1]]).unwrap();
        assert_eq!((m.platform.as_str(), m.files.len(), m.files[exe].size), ("windows-x64", 2, 14));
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
        assert!(make(&[&from[0]]).unwrap_err().to_string().contains("it has no"), "the renderer missing");
    }
}
