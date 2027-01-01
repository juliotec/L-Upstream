//! The author's own Blender, for the commands that run a script in it: found, and run with a question it answers. The
//! scripts only read what is in a file (`blender/scene.py`: a scene as plain data, read here by [`scene`]), or build what
//! they are told (`blender/start.py`: the description of [`start`]), or show it while the author works ([`open`]); what it
//! means, what is wrong with it and what is made of it is the commands', in Rust. One is shared by every script that shows
//! the game's objects (`blender/stand_ins.py`): plain boxes with their names, the author's catalog shown in their place and
//! never saved.

pub(crate) mod scene;
pub(crate) mod start;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::error::{Error, Result};
use crate::out::Out;

/// The stand-ins' script: the name another script imports it by, and its text.
pub(crate) const STAND_INS: (&str, &str) = ("stand_ins.py", include_str!("blender/stand_ins.py"));

/// The scripts of the author's own window: the one Blender runs, and those it imports.
const WINDOW: [(&str, &str); 3] =
    [("open.py", include_str!("blender/open.py")), ("settings.py", include_str!("blender/settings.py")), STAND_INS];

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

/// `program` run in the background on `file` (or on nothing), with the first of `scripts` (each a name and its text;
/// the others are there for it to import) and the question `ask`, an object, to which `"result"` is added: the file the
/// script writes its answer to. The answer. The scripts and the files the answer names are in `scratch`.
pub(crate) fn job(
    program: &Path,
    scripts: &[(&str, &str)],
    file: Option<&Path>,
    mut ask: Value,
    scratch: &Path,
) -> Result<Value> {
    let at = |name: &str| scratch.join(name);
    ask["result"] = Value::String(at("result.json").to_string_lossy().into_owned());
    for (name, text) in scripts.iter().copied().chain([("ask.json", ask.to_string().as_str())]) {
        std::fs::write(at(name), text).map_err(|e| Error::io(at(name), e))?;
    }
    // (an earlier job's answer is none of this one's)
    let _ = std::fs::remove_file(at("result.json"));
    // (as it comes: none of the author's add-ons or start-up scripts, which could change what is exported; and none of
    // the scripts a .blend holds, for they are passed between people)
    let ran = Command::new(program)
        .args(["--background", "--factory-startup", "--disable-autoexec"])
        .args(file)
        .arg("--python")
        .arg(at(scripts.first().map_or("", |(name, _)| name)))
        .arg("--")
        .arg(at("ask.json"))
        .output()
        .map_err(|e| Error::Failed(format!("{}: did not start: {e}", program.display())))?;
    std::fs::read(at("result.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| Error::Failed(format!("Blender ended with no answer ({}):\n{}", ran.status, last_lines(&ran))))
}

/// The author's own Blender on `file`, with their settings and add-ons and all that Longshot adds to it in one tab
/// (`blender/open.py`), until they close it. `ask` is what the tab shows; the scripts are in `scratch`.
pub(crate) fn open(program: &Path, file: &Path, ask: &Value, scratch: &Path, out: &mut Out) -> Result<()> {
    let asked = ("ask.json", &*ask.to_string());
    for (name, text) in WINDOW.into_iter().chain([asked]) {
        let at = scratch.join(name);
        std::fs::write(&at, text).map_err(|e| Error::io(at, e))?;
    }
    out.line(format!("{} is open in Blender: N in the 3D view, then the Longshot tab", file.display()));
    // (what it says goes where our own notes do: the script warns there of what a save should not hold)
    let ours = || std::process::Stdio::from(std::io::stderr());
    let mut run = Command::new(program);
    run.arg(file).arg("--python").arg(scratch.join(WINDOW[0].0)).arg("--").arg(scratch.join(asked.0));
    let ended = run.stdout(ours()).stderr(ours()).status();
    let ended = ended.map_err(|e| Error::Failed(format!("{}: did not start: {e}", program.display())))?;
    if ended.success() {
        return Ok(());
    }
    let program = program.display();
    Err(Error::Failed(format!("{program}: ended with an error ({ended}): what it said is above")))
}

/// The oldest Blender the scripts run in.
const OLDEST: [u64; 2] = [4, 2];

/// A script's answer, unless it says that it failed, or that this Blender is too old for it.
pub(crate) fn answered(said: &Value) -> Result<()> {
    let number = |i: usize| said["blender"][i].as_u64().unwrap_or_default();
    if [number(0), number(1)] < OLDEST {
        let version = said["version"].as_str().unwrap_or_default();
        return Err(Error::Failed(format!("Blender {version} is too old: 4.2 or later")));
    }
    said["fault"].as_str().map_or(Ok(()), |fault| Err(Error::Failed(fault.to_owned())))
}

/// The end of what Blender said, for a run that gave no answer.
fn last_lines(ran: &std::process::Output) -> String {
    let all = [&*ran.stdout, b"\n", &*ran.stderr].concat();
    let text = String::from_utf8_lossy(&all);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;

    #[test]
    fn an_earlier_jobs_answer_is_not_this_ones() {
        let s = Scratch::new("blender-job");
        s.write("result.json", r#"{"of": "the job before"}"#);
        // (a program that takes none of these options, and ends: this test's own)
        let program = std::env::current_exe().expect("this program");
        let ran = job(&program, &[("a.py", "")], None, serde_json::json!({}), s.path());
        assert!(matches!(&ran, Err(Error::Failed(why)) if why.starts_with("Blender ended with no answer")), "{ran:?}");
    }
}
