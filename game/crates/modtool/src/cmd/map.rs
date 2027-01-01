//! `mod map FILE.blend [--out DIR] [--blender FILE]`: a map built in Blender written as what
//! the content module takes (docs/modding/content.md, "Build it in Blender"): one JSON whose lists are the definitions
//! of `longshot/content`'s calls (`ContentMapFile`), its ground and its look as `.glb` files, its pictures as PNG.
//!
//! The author's own Blender reads the scene ([`super::blender::scene`]); the definitions are made of it here
//! ([`make`]), and only what an export before wrote is replaced ([`files`]). It needs no catalog: a stand-in is
//! exported by what its properties say, and a file holding a catalog's data is refused.
//!
//! The result (`--output json`): `{"file", "made": {list: count}, "notes": [..]}`.

mod files;
mod glb;
mod make;
pub(crate) mod panel;
pub(crate) mod start;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use content::json::Json;
use serde_json::json;

use super::blender::{self, scene};
use super::vendor::real_dir;
use crate::args::Args;
use crate::cx::BuilderCx;
use crate::download::ScratchDir;
use crate::error::{Error, Result};
use crate::files::Shipped;
use crate::gamedata::ASSET;
use crate::out::Out;

/// Runs `mod map`.
pub(crate) fn run(args: &[OsString], cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse("map", args, &[], &["--out", "--blender"])?;
    let file =
        a.at_most("map", 1)?.first().map(PathBuf::from).ok_or_else(|| Error::Usage("mod map: FILE.blend".into()))?;
    let file = blend("map", &file)?;
    if !file.is_file() {
        return Err(Error::Failed(format!("{}: there is no such file", file.display())));
    }
    let absolute = |o: &str| std::path::absolute(o).map_err(|e| Error::io(o, e));
    let to = a.value("--out").map(absolute).transpose()?;
    let blender = blender::find(a.value("--blender").map(absolute).transpose()?)?;
    let scratch = ScratchDir::new(cx.cache_dir.join("tmp").join(format!("map-{}", std::process::id())))?;
    let wrong = |lines: &str| {
        let lines: Vec<&str> = lines.lines().collect();
        Error::Failed(format!("{} is not exported:\n  {}", file.display(), lines.join("\n  ")))
    };
    let (written, notes, made) = export(&file, to.as_deref(), &blender, scratch.path(), None).map_err(|e| match e {
        Wrong::Scene(lines) => wrong(&lines),
        Wrong::Run(e) => e,
    })?;
    for n in &notes {
        out.line(format!("note: {n}"));
    }
    if let Some(map) = there(&written)?.and_then(|text| files::made_by_us(&text)).filter(|d| d.get("like").is_some()) {
        content::plan::settings::summary(&map).into_iter().for_each(|said| out.line(said));
    }
    let counts: Vec<String> = made.iter().filter(|(_, n)| **n != 0).map(|(k, n)| format!("{n} {k}")).collect();
    out.line(format!("wrote {}: {}", written.display(), counts.join(", ")));
    out.result(json!({"file": written, "made": made, "notes": notes}));
    Ok(())
}

/// The whole path of a `.blend` a command was given.
fn blend(command: &str, file: &Path) -> Result<PathBuf> {
    if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("blend")) {
        return Err(Error::Usage(format!("mod {command} {}: a .blend file", file.display())));
    }
    std::path::absolute(file).map_err(|e| Error::io(file, e))
}

/// Why a map is not exported.
enum Wrong {
    /// What its author has to change, a line each.
    Scene(String),
    /// Blender, or a file.
    Run(Error),
}

impl From<Error> for Wrong {
    fn from(e: Error) -> Wrong {
        if let Error::Failed(lines) = e { Wrong::Scene(lines) } else { Wrong::Run(e) }
    }
}

/// What an export says: the JSON's path, its notes, and how many of each list it has.
type Exported = (PathBuf, Vec<String>, BTreeMap<&'static str, usize>);

/// Where the map of `file` goes, beside it or in the folder `to`: the folder, its mod's, and the map's name in it.
fn place(file: &Path, to: Option<&Path>) -> Result<(PathBuf, PathBuf, String), Wrong> {
    let out = real(to.or(file.parent()).unwrap_or(Path::new(".")));
    let root = out.ancestors().find(|d| d.join("mod.toml").is_file()).ok_or_else(|| {
        let out = out.display();
        Wrong::Scene(format!("{out} is in no mod's folder (no mod.toml above it): --out names one in your mod's"))
    })?;
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let in_names = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || !name.chars().all(in_names) {
        return Err(Wrong::Scene(format!("{name}.blend: a map's file is named with letters, digits, - and _")));
    }
    Ok((out.clone(), root.to_owned(), name.into_owned()))
}

/// The map of `file` written beside it, or in the folder `to` ([`write`]).
fn export(
    file: &Path,
    to: Option<&Path>,
    program: &Path,
    scratch: &Path,
    first: Option<Json>,
) -> Result<Exported, Wrong> {
    let (out, root, name) = place(file, to)?;
    let root = &*root;
    let of_mod = |p: &Path| {
        let parts = p.strip_prefix(root).unwrap_or(p).components();
        let names = parts.filter_map(|c| if let Component::Normal(n) = c { Some(n.to_string_lossy()) } else { None });
        names.collect::<Vec<_>>().join("/")
    };
    let folder = of_mod(&out.join(&*name));
    // (its path from the JSON, and its bytes, for `mod check` and `mod pack` to see that it was saved
    // since: read before Blender does, so that one saved meanwhile is another)
    let blend = real(file);
    let source = match there(&blend).map_err(Wrong::Run)?.filter(|_| blend.starts_with(root)) {
        Some(data) => {
            files::Source { name: files::from_folder(&of_mod(&out), &of_mod(&blend)), hash: Some(files::digest(&data)) }
        }
        None => files::Source { name: format!("{name}.blend"), hash: None },
    };

    let scene = scene::read(program, file, root, scratch).map_err(|e| match e {
        // (what Blender said as it stopped is no fault of the scene's)
        Error::Failed(why) if why.starts_with("Blender ended") => Wrong::Run(Error::Failed(why)),
        e => e.into(),
    })?;
    write(&scene, root, &folder, &source, first)
}

/// The bytes of what is at `path`; `None` when nothing is. What is there and does not read (no leave to, a folder, a
/// link to nothing) is an error: taken for nothing, it would be written over.
pub(crate) fn there(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound && path.symlink_metadata().is_err() => Ok(None),
        Err(e) => Err(Error::io(path, e)),
    }
}

/// The map of `scene` in the mod at `root`: its files in `folder` (a path in the mod), its JSON beside that. Everything
/// that is there already is read first: with one that does not read, nothing is written. With `first` the JSON is a new
/// file, which starts from what that has: one that is there is not written over.
fn write(
    scene: &scene::Scene,
    root: &Path,
    folder: &str,
    source: &files::Source,
    first: Option<Json>,
) -> Result<Exported, Wrong> {
    refuse_game_data(scene)?;
    let target = root.join(format!("{folder}.json"));
    let new = first.is_some();
    let old = match there(&target).map_err(Wrong::Run)?.filter(|_| !new) {
        Some(data) => Some(files::earlier(&data, &target.display().to_string())?),
        None => first,
    };
    let before = files::record(old.as_ref(), &source.name);
    let mut made = make::make(scene, folder).map_err(|bad| Wrong::Scene(bad.join("\n")))?;
    let mut found = BTreeMap::new();
    for path in made.files.keys().cloned().chain(files::of_before(before, folder)) {
        if let Some(data) = there(&root.join(&path)).map_err(Wrong::Run)? {
            found.insert(path, data);
        }
    }
    let found = |path: &str| found.get(path).cloned();
    let theirs = files::in_the_way(&made.files, before, &found);
    if !theirs.is_empty() {
        let one = |p: &String| format!("{p} is there and not as an export of this map wrote it: move it away");
        return Err(Wrong::Scene(theirs.iter().map(one).collect::<Vec<_>>().join("\n")));
    }
    for path in files::theirs_alike(&made.files, before, &found) {
        made.files.remove(&path);
    }
    let (doc, said) = files::merged(&made.doc, old.as_ref(), source, &made.files);
    made.notes.extend(said);
    let text = files::written(&doc).into_bytes();
    std::fs::create_dir_all(root.join(folder)).map_err(|e| Wrong::Run(Error::io(root.join(folder), e)))?;
    // (whole or not at all: beside it first, under a name no file there has, then in its place)
    let replace = |path: &Path, data: &[u8]| {
        build_base::fsx::write_replace(path, data).map_err(|e| Wrong::Run(Error::Failed(e.to_string())))
    };
    for (path, data) in &made.files {
        replace(&root.join(path), data)?;
    }
    if new {
        blender::start::create(&target, &text).map_err(Wrong::Run)?
    } else {
        replace(&target, &text)?
    }
    for path in files::left_over(before, &doc, &made.files, folder, &found) {
        let path = root.join(path);
        std::fs::remove_file(&path).map_err(|e| Wrong::Run(Error::io(&path, e)))?;
    }
    let count = |v: Option<&Json>| v.and_then(Json::as_array).map_or(0, <[Json]>::len);
    let mut counts: BTreeMap<_, _> = make::LISTS.iter().map(|l| (*l, count(doc.get(l)))).collect();
    counts.insert("water", count(doc.get("collision").and_then(|g| g.get("water"))));
    Ok((target, made.notes, counts))
}

/// The finding of a map whose .blend was saved since its export: a warning to its author, and no package is made of it
/// (`mod pack`), as its players would be given the map of before.
pub(crate) const CHANGED: &str = "map.changed";

/// The maps among a mod's files that were made before their .blend was last saved: each one's JSON, and what to do.
pub(crate) fn changed_since(dir: &Path, shipped: &[Shipped]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for f in shipped.iter().filter(|f| f.rel.ends_with(".json")) {
        let Ok(text) = std::fs::read(&f.path) else { continue };
        let Some(doc) = files::made_by_us(&text) else { continue };
        let folder = |p: &str| p.rsplit_once('/').map_or(String::new(), |(f, _)| f.to_owned());
        let unread = RefCell::new(Vec::new());
        let blend = |p: &str| {
            there(&dir.join(p)).unwrap_or_else(|e| {
                unread.borrow_mut().push(format!("whether {} is of {p} as it is now is not known: {e}", f.rel));
                None
            })
        };
        let changed = files::changed_since(&f.rel, &doc, &blend);
        out.extend(unread.take().into_iter().map(|what| (f.rel.clone(), what)));
        for blend in changed {
            let to = folder(&f.rel);
            let to = match &*to {
                _ if folder(&blend) == to => String::new(),
                "" => " --out .".to_owned(),
                to => format!(" --out {to}"),
            };
            let what = format!("{blend} was saved after {} was made: run `mod map {blend}{to}`", f.rel);
            out.push((f.rel.clone(), what));
        }
    }
    out
}

/// A file that holds a catalog's own data, which carries its mark, is not exported.
fn refuse_game_data(scene: &scene::Scene) -> Result<()> {
    let marked =
        |(_, name, keys): &&(String, String, Vec<String>)| name.contains(ASSET) || keys.iter().any(|k| k == ASSET);
    let found: Vec<String> =
        scene.blocks.iter().filter(marked).take(12).map(|(kind, name, _)| format!("{name} ({kind})")).collect();
    if found.is_empty() {
        return Ok(());
    }
    Err(Error::Failed(format!(
        "the game's own data is in this file (from a catalog), and a map never holds it. Delete it, and keep an empty with \
         the actor's name: {}",
        found.join(", ")
    )))
}

/// `path` with no link in it, as far as it is there: what Blender says of a picture's place is compared with it.
fn real(path: &Path) -> PathBuf {
    let there = path.ancestors().find_map(|a| {
        let (real, rest) = (real_dir(a).ok()?, path.strip_prefix(a).ok()?);
        // (joined with nothing, a file's path ends in a separator, and names no file)
        Some(if rest.as_os_str().is_empty() { real } else { real.join(rest) })
    });
    there.unwrap_or_else(|| path.to_owned())
}
