//! The author's own Blender, for the commands that run a script in it: found, and the stand-ins' script every one of
//! them shares (`blender/stand_ins.py`: the game's objects as plain boxes with their names, the author's catalog shown in
//! their place and never saved).

use std::path::PathBuf;

/// The stand-ins' script: the name another script imports it by, and its text.
pub(crate) const STAND_INS: (&str, &str) = ("stand_ins.py", include_str!("blender/stand_ins.py"));

/// Blender's program: `named`, else the one on the PATH, else where its installers put it (the newest).
pub(crate) fn find(named: Option<PathBuf>) -> crate::error::Result<PathBuf> {
    let none = "Blender is not found (blender.org, 4.2 or later): --blender names its program";
    named.or_else(installed).ok_or_else(|| crate::error::Error::Missing(none.into()))
}

fn installed() -> Option<PathBuf> {
    let name = if cfg!(windows) { "blender.exe" } else { "blender" };
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(found) = std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()) {
        return Some(found);
    }
    let mac = PathBuf::from("/Applications/Blender.app/Contents/MacOS/Blender");
    if mac.is_file() {
        return Some(mac);
    }
    let all = PathBuf::from(std::env::var_os("ProgramFiles")?).join("Blender Foundation");
    let mut all: Vec<PathBuf> =
        std::fs::read_dir(all).ok()?.flatten().map(|e| e.path().join(name)).filter(|p| p.is_file()).collect();
    all.sort();
    all.pop()
}
