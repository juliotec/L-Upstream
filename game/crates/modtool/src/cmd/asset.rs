//! `mod asset <extract|diff|edit|status|to-patch|files|json> [path...] [--mod DIR] [--force] [--patch FILE] [--from
//! PATH]`: a mod's changed game files as asset patches (`romfs/<game path>.lspatch`, `content::binpatch`;
//! docs/modding/files.md#asset-patches), made from copies of the player's own game files edited in the mod's
//! `extracted-assets/`.
//!
//! - `extract <path>...`: the game's file, decompressed when it is a `.zs`, written to `extracted-assets/<path>` (its
//!   `.zs` left off) to edit: with the mod's patch of it (or its whole copy) applied, when it has one.
//! - `diff [path...]`: each edited file of `extracted-assets/` (or those named) made the patch `romfs/<path>.lspatch`
//!   against the game's file; a file the same as the game's again has its patch removed.
//! - `diff <path> --from <game path> [--from ...]`: the file made the patch of several files, or a new file's: each
//!   `--from` a game file, or `mine:<path>`, the file another asset patch of the mod's makes. The patch names them, and
//!   a later `diff` of the path takes them from it. When the file is one other patches of the mod name, those are made
//!   again from the new one, the files they make as before.
//! - `edit <path>...`: `extracted-assets/<path>` made again from the game's file and the mod's patch (or whole copy).
//! - `status`: every patch and whole game file in the mod's `romfs/`, whether what each patch was made from is the
//!   player's game's (each source's own state, for one that names them), and the extracted files whose edits no patch holds yet.
//! - `to-patch <path>...`: a whole game file the mod ships in `romfs/` made a patch, and the whole file removed.
//! - `files [prefix]`: the game's paths in the RomFS (those under `prefix`), to find a file to extract; no mod needed.
//! - `json <path>`: a BYML file of the game's as JSON (the mod API's reader, at `mod data`'s whole-document limit);
//!   no mod needed.
//!
//! `extract <path> --patch FILE.json` (any number of them, one path) is a preview: the file as `extract` has it, with
//! those typed patches' ops applied too, in order, for working out a patch against the file it changes (its `target` is
//! not read). It is written to `extracted-assets/.preview/<path>`, never over the copy being edited, and each preview
//! writes over the last: `diff` and `status` leave the folder out, so a typed patch's changes are never saved in an
//! asset patch as well (the game would apply them twice). The BYML kinds only (`ops`, `rows`, `placements`, `flags`,
//! `rails`): a text archive's, an event flow's or the sound links' patch is refused. An op that is not applied, or a
//! `"where"` that matches nothing, is an error naming each, and nothing is written.
//!
//! Only files directly in the RomFS are read, not a pack's members (`Pack/Actor/*.pack.zs`'s).
//!
//! A path is the file's path in the RomFS, with or without its `.zs` (`UI/Title.bntx` or `UI/Title.bntx.zs`); a path
//! under `extracted-assets/` or `romfs/` is taken too. The game's files are read where `mod data` reads them.
//!
//! `extracted-assets/` holds the game's data: a `.gitignore` of its own (`*`, which git takes over any rule above it)
//! keeps it out of git, and nothing ships it (`crate::files`). No pristine copy is kept: the original is the player's
//! game, read again each time, so it is never stale after a game update (`status` says so for a patch made from the
//! old file).
//!
//! The result (`--output json`): `{"files": [{"path", "action" | "state", ...}]}`.

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use build_assets::romfs::Romfs;
use build_assets::zs::Decoder;
use content::asset_patch::{Files, Found, Recent, Resolver, problems};
use content::binpatch::{self, Given, Kind};
use content::layers;
use content::patch::{Patch, PatchKind, PatchUse};
use serde_json::{Value, json};

use crate::args::Args;
use crate::asset_patches::Index;
use crate::cx::{BuilderCx, OutputMode};
use crate::error::{Error, Result};
use crate::out::Out;

/// The folder of the copies to edit, in the mod's folder.
pub(crate) const EXTRACTED: &str = "extracted-assets";
/// The `.gitignore` in it that keeps every file of it out of git, itself too.
const IGNORE_ALL: &str =
    "# mod asset's copies of your game's files: never committed or shipped (docs/modding/tools.md#asset)\n*\n";
/// The folder of `extract --patch`'s previews, in `extracted-assets/` (a dot name: no file of the game's, so `diff` and
/// `status` leave it out).
const PREVIEW: &str = ".preview";

/// Runs `mod asset`.
pub(crate) fn run(args: &[OsString], cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse("asset", args, &["--force"], &["--mod", "--patch", "--from"])?;
    let Some((sub, paths)) = a.plain.split_first() else {
        return Err(Error::Usage(
            "mod asset <extract|diff|edit|status|to-patch|files|json> [path...] [--mod DIR]".into(),
        ));
    };
    // (the options checked against the subcommand before anything is read)
    if a.values("--patch").next().is_some() && sub != "extract" {
        return Err(Error::Usage(format!("mod asset {sub}: --patch is extract's")));
    }
    let from: Vec<&str> = a.values("--from").collect();
    if !from.is_empty() && (sub != "diff" || paths.len() != 1) {
        return Err(Error::Usage("mod asset diff <path> --from <game path>: --from is diff's, of one path".into()));
    }
    // (the game's files alone: no mod folder read)
    match sub.as_str() {
        "files" => return files(&Game::open(cx)?, paths, out),
        "json" => return game_json(&Game::open(cx)?, paths, out),
        _ => {}
    }
    let patches = typed_patches(&a)?;
    if !patches.is_empty() && paths.len() > 1 {
        return Err(Error::Usage("mod asset extract --patch: one path, the file the patches change".into()));
    }
    let dir = PathBuf::from(a.value("--mod").unwrap_or("."));
    if !api::manifest::file::has(&dir) && !["romfs", "romfslite", "romfs_ext"].iter().any(|d| dir.join(d).is_dir()) {
        return Err(Error::Failed(format!(
            "{}: not a mod's folder (no mod.toml, no romfs/, romfslite/ or romfs_ext/)",
            dir.display()
        )));
    }
    let need = |what: &str| {
        if paths.is_empty() {
            Err(Error::Usage(format!("mod asset {what} <path>...: the game files' paths in the RomFS")))
        } else {
            Ok(())
        }
    };
    let game = Game::open(cx)?;
    let m = Mod { dir };
    let rows = match sub.as_str() {
        "extract" => {
            need("extract")?;
            m.ignore_extracted()?;
            if patches.is_empty() {
                each(paths, |p| m.extract(&game, p, a.has("--force"), "extracted"))?
            } else {
                each(paths, |p| m.preview(&game, p, a.has("--force"), &patches))?
            }
        }
        "edit" => {
            need("edit")?;
            m.ignore_extracted()?;
            each(paths, |p| m.extract(&game, p, a.has("--force"), "rebuilt"))?
        }
        "diff" => {
            if paths.is_empty() {
                m.diff_all(&game)?
            } else {
                let mut rows = Vec::new();
                let mut own = m.own(&game)?;
                for p in paths {
                    rows.extend(m.diff(&game, &mut own, p, &from)?);
                }
                rows
            }
        }
        "to-patch" => {
            need("to-patch")?;
            each(paths, |p| m.to_patch(&game, p))?
        }
        "status" | "list" => {
            a.at_most("asset status", 1)?;
            m.status(&game)?
        }
        other => {
            return Err(Error::Usage(format!(
                "mod asset {other}: the subcommands are extract, diff, edit, status, to-patch, files and json"
            )));
        }
    };
    for r in &rows {
        let path = r["path"].as_str().unwrap_or_default();
        let what = r["action"].as_str().or(r["state"].as_str()).unwrap_or_default();
        let note = r["note"].as_str().map(|n| format!(" ({n})")).unwrap_or_default();
        out.line(format!("{path}: {what}{note}"));
    }
    if rows.is_empty() {
        out.line("nothing to do: no asset patches, whole game files or edited files");
    }
    let failed = rows.iter().filter(|r| r["action"] == "failed").count();
    out.result(json!({"files": rows}));
    if failed > 0 {
        return Err(Error::Failed(format!("{failed} of the files not saved (above)")));
    }
    Ok(())
}

/// Each path done in turn: every row, or the first error.
fn each(paths: &[String], mut f: impl FnMut(&str) -> Result<Value>) -> Result<Vec<Value>> {
    paths.iter().map(|p| f(p)).collect()
}

/// `files [prefix]`: the game's paths in the RomFS, sorted, those under `prefix` (a folder or a name's start).
fn files(game: &Game, paths: &[String], out: &mut Out) -> Result<()> {
    if paths.len() > 1 {
        return Err(Error::Usage(format!("mod asset files: unexpected argument {}", paths[1])));
    }
    let prefix = paths.first().map(|p| p.replace('\\', "/")).unwrap_or_default();
    let mut all = game.romfs.files().map_err(|e| Error::Failed(format!("the game's files: {e}")))?;
    all.retain(|f| f.starts_with(&prefix));
    all.sort();
    // (in JSON mode the result has them)
    if out.mode() == OutputMode::Text {
        for f in &all {
            out.line(f.clone());
        }
    }
    if all.is_empty() {
        out.line(format!("no game file's path starts with {prefix}"));
    }
    out.result(json!({"files": all}));
    Ok(())
}

/// `json <path>`: the game's BYML file as JSON, by the mod API's reader (`content.read`'s), at `mod data`'s limit for a
/// whole document (a big table or map is over the scripts' own).
fn game_json(game: &Game, paths: &[String], out: &mut Out) -> Result<()> {
    let [given] = paths else {
        return Err(Error::Usage("mod asset json <path>: one BYML file's path in the RomFS".into()));
    };
    let rel = game.path_of(given)?;
    let text = content::read::doc_json_max(&game.plain(&rel)?, super::data::DOC_JSON)
        .map_err(|e| Error::Failed(format!("{rel}: {e}")))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| Error::Failed(format!("{rel}: {e}")))?;
    if out.mode() == OutputMode::Text {
        out.line(serde_json::to_string_pretty(&value).unwrap_or(text));
    }
    out.result(json!({"path": rel, "document": value}));
    Ok(())
}

/// `--patch`'s files read as typed patches, in the order given (each with its name, for the errors).
fn typed_patches(a: &Args) -> Result<Vec<(String, Patch)>> {
    a.values("--patch")
        .map(|f| {
            let text = std::fs::read(f).map_err(|e| Error::io(Path::new(f), e))?;
            let p = Patch::parse(&text).map_err(|e| Error::Failed(format!("{f}: {e}")))?;
            let what = match p.kind {
                PatchKind::Texts => "a text archive",
                PatchKind::Flow => "an event flow",
                PatchKind::Links => "the sound links",
                PatchKind::Keys | PatchKind::Rows | PatchKind::Placements | PatchKind::Flags | PatchKind::Rails => {
                    return Ok((f.to_owned(), p));
                }
            };
            Err(Error::Failed(format!(
                "{f}: a \"{}\" patch changes {what}, not a BYML file: the preview takes the BYML kinds (ops, rows, \
                 placements, flags, rails)",
                p.kind.key()
            )))
        })
        .collect()
}

/// `data` (a BYML file, `rel` its path) with `patches`' ops applied in order. An error naming each op not applied, and
/// each `"where"` that matched nothing, when there is any, so nothing is written that only some of the ops made.
fn typed(data: &[u8], rel: &str, patches: &[(String, Patch)]) -> Result<Vec<u8>> {
    let mut doc = content::byml::Document::read(data).map_err(|e| {
        Error::Failed(format!("{rel}: not a BYML file, the only kind a patch is previewed on here ({e:?})"))
    })?;
    let uses: Vec<PatchUse<'_>> = patches.iter().map(|(_, p)| PatchUse { patch: p, layer: 0 }).collect();
    let done = content::patch::apply(&mut doc, &uses);
    // (a "where" that matched nothing is no failure to the game, which logs it; a preview of it is a mistyped selector)
    let mut each: Vec<(usize, usize, String)> = done
        .failures
        .iter()
        .map(|f| (f.patch, f.op, format!("{}: op {} not applied: {}", patches[f.patch].0, f.op + 1, f.why)))
        .chain(
            done.unmatched
                .iter()
                .map(|&(u, op)| (u, op, format!("{}: op {} matched nothing (its \"where\")", patches[u].0, op + 1))),
        )
        .collect();
    if !each.is_empty() {
        each.sort_by_key(|e| (e.0, e.1));
        let each: Vec<String> = each.into_iter().map(|e| e.2).collect();
        return Err(Error::Failed(format!(
            "{rel}: {} op(s) not applied, so nothing is written: {}",
            each.len(),
            each.join("; ")
        )));
    }
    doc.write().map_err(|e| Error::Failed(format!("{rel}: {e:?}")))
}

/// The player's game files, and a decoder of their `.zs`.
struct Game {
    romfs: Box<dyn Romfs>,
    decoder: RefCell<Decoder>,
    /// Every path, listed when one is not there as spelled.
    paths: OnceCell<Vec<String>>,
}

/// A path as given: with `/`, and what it is under in the mod's folder and a patch's suffix taken off.
fn plain_path(given: &str) -> Result<String> {
    let mut p = given.replace('\\', "/");
    for prefix in [EXTRACTED, "romfs", "romfslite"] {
        if let Some(rest) = p.strip_prefix(prefix).and_then(|r| r.strip_prefix('/')) {
            p = rest.to_owned();
        }
    }
    if let Some(stem) = binpatch::target_of(&p) {
        p = stem.to_owned();
    }
    if p.is_empty() || p.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
        return Err(Error::Usage(format!("mod asset: {given}: not a path in the RomFS")));
    }
    Ok(p)
}

impl Game {
    fn open(cx: &BuilderCx<'_>) -> Result<Game> {
        let romfs = super::data::open_romfs(cx)?;
        let decoder = super::data::decoder(romfs.as_ref())?;
        Ok(Game { romfs, decoder: RefCell::new(decoder), paths: OnceCell::new() })
    }

    /// The game's path for a path as given: the RomFS path, `.zs` added when the game has it so.
    fn path_of(&self, given: &str) -> Result<String> {
        let p = plain_path(given)?;
        if self.romfs.has(&p) {
            return Ok(p);
        }
        let zs = format!("{p}.zs");
        if self.romfs.has(&zs) {
            return Ok(zs);
        }
        Err(Error::Failed(format!(
            "{given}: the game has no such file (nor {zs}) directly in the RomFS; a file inside a pack is not read"
        )))
    }

    /// The game's path that is `rel` in any case, as the game takes it.
    fn spelled(&self, rel: &str) -> Option<String> {
        if self.romfs.has(rel) {
            return Some(rel.to_owned());
        }
        let all = self.paths.get_or_init(|| self.romfs.files().unwrap_or_default());
        all.iter().find(|p| p.eq_ignore_ascii_case(rel)).cloned()
    }

    /// The game's file, decompressed; `None` when the game has none at the path.
    fn original(&self, rel: &str) -> Result<Option<Vec<u8>>> {
        if self.romfs.has(rel) { self.plain(rel).map(Some) } else { Ok(None) }
    }

    /// The game's file, decompressed.
    fn plain(&self, rel: &str) -> Result<Vec<u8>> {
        let raw = self.romfs.read(rel).map_err(|e| Error::Failed(format!("{rel}: {e}")))?;
        self.unpack(&raw, rel)
    }

    fn unpack(&self, raw: &[u8], rel: &str) -> Result<Vec<u8>> {
        if !is_zs(rel) {
            return Ok(raw.to_vec());
        }
        self.decoder.borrow_mut().unpack(raw, rel).map_err(|e| Error::Failed(e.to_string()))
    }
}

fn is_zs(rel: &str) -> bool {
    rel.to_ascii_lowercase().ends_with(".zs")
}

/// The extracted copy's path in the RomFS's terms: the game path without its `.zs`.
fn plain_rel(rel: &str) -> &str {
    if is_zs(rel) { &rel[..rel.len() - 3] } else { rel }
}

/// The path that the copy at `copy` is of, to give to [`Mod::path_of`]: one whose copy still ends in `.zs` has two.
fn of_copy(copy: &str) -> String {
    if is_zs(copy) { format!("{copy}.zs") } else { copy.to_owned() }
}

/// What to do with `copy`, one that is no file's as its name ends in `.zs`.
fn stray_zs(copy: &str) -> String {
    let plain = plain_rel(copy);
    format!("a copy is the file decompressed, its name without the .zs: put it there as {plain}, or remove this one")
}

/// The mod's asset patches as they are now, over the game's files: the files they make, by the game's own rules
/// ([`content::asset_patch`]).
struct Own<'a> {
    game: &'a Game,
    dir: &'a Path,
    index: Index,
    made: RefCell<Resolver<Weak<Vec<u8>>>>,
    recent: Recent,
}

impl<'a> Own<'a> {
    fn new(game: &'a Game, dir: &'a Path, index: Index) -> Own<'a> {
        Own { game, dir, index, made: RefCell::default(), recent: Recent::default() }
    }

    /// The same patches, as if the mod shipped no file whole: what each makes, though a whole file is served in its
    /// place, or in that of one it is made from.
    fn patched(&self) -> Own<'a> {
        Own::new(self.game, self.dir, Index { patches: self.index.patches.clone(), whole: BTreeSet::new() })
    }

    /// The file the mod's patch of `key` makes: why not, when not.
    fn bytes(&self, key: &str) -> std::result::Result<Rc<Vec<u8>>, String> {
        self.made.borrow_mut().bytes(self, 0, key)
    }

    fn head(&self, key: &str) -> Option<Rc<binpatch::Head>> {
        self.made.borrow_mut().head(self, 0, key)
    }

    /// The mod's own paths the patch of `key` names, by key.
    fn links(&self, key: &str) -> Vec<String> {
        let own = |s: &binpatch::Source| (s.kind == Kind::Mine).then(|| layers::key(&s.path));
        self.head(key).map(|h| h.sources.iter().filter_map(own).collect()).unwrap_or_default()
    }

    /// The patches that name the file of `key`, by their own keys.
    fn made_of(&self, key: &str) -> Vec<String> {
        self.index.patches.keys().filter(|k| self.links(k).iter().any(|l| l == key)).cloned().collect()
    }

    /// The patches made from the file of `key`, through others too, each after those made from it, and `key` last.
    fn over(&self, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        // (a stack of its own: a patch is put in order once every one made from it is)
        let mut todo = vec![(key.to_owned(), false)];
        while let Some((k, done)) = todo.pop() {
            if done {
                out.push(k);
            } else if seen.insert(k.clone()) {
                todo.push((k.clone(), true));
                todo.extend(self.made_of(&k).into_iter().map(|d| (d, false)));
            }
        }
        out
    }

    /// The patch at `file` in the mod was written, the one of `key` the game applies now.
    fn wrote(&mut self, key: &str, file: String) {
        self.index.patches.insert(key.to_owned(), file);
        self.made.get_mut().changed(0, key);
    }

    /// The mod's path as given: one it has a patch of, with or without its `.zs`.
    fn path_of(&self, p: &str) -> Option<String> {
        [p.to_owned(), format!("{p}.zs")].iter().find_map(|p| self.index.rel(&layers::key(p))).map(str::to_owned)
    }

    /// The other file whose copy to edit is `rel`'s too, as the copy's name leaves a `.zs` off: the game's or one the mod
    /// has a patch of.
    fn twin(&self, rel: &str) -> Option<String> {
        let other = if is_zs(rel) { plain_rel(rel).to_owned() } else { format!("{rel}.zs") };
        // (two `.zs`: the path with one of them has a copy of another name)
        if is_zs(rel) && is_zs(&other) {
            return None;
        }
        if let Some(mine) = self.index.rel(&layers::key(&other)) {
            return Some(mine.to_owned());
        }
        // (the game's own files have no such pair, so only one that is new needs its every path, in any case)
        if self.game.romfs.has(rel) {
            return self.game.romfs.has(&other).then_some(other);
        }
        self.game.spelled(&other)
    }

    /// A source's bytes, read now.
    fn source(&self, kind: Kind, path: &str) -> std::result::Result<Rc<Vec<u8>>, String> {
        match kind {
            Kind::Mine => self.bytes(&layers::key(path)),
            Kind::Game => self.game(path).map(Rc::new).ok_or_else(|| format!("the game has no {path}")),
        }
    }

    /// The patch that makes `result` of the sources named, `with` in the place of the mod's file of its key.
    fn patch_from(
        &self,
        rel: &str,
        sources: &[(Kind, String)],
        with: Option<(&str, &[u8])>,
        result: &[u8],
    ) -> Result<Vec<u8>> {
        let mut data = Vec::with_capacity(sources.len());
        for (i, (kind, path)) in sources.iter().enumerate() {
            data.push(match with {
                Some((key, new)) if *kind == Kind::Mine && layers::key(path) == key => Rc::new(new.to_vec()),
                _ => self
                    .source(*kind, path)
                    .map_err(|why| Error::Failed(format!("{rel}: its source {}, {path}: {why}", i + 1)))?,
            });
        }
        let given: Vec<Given<'_>> =
            sources.iter().zip(&data).map(|((kind, path), d)| Given { kind: *kind, path, data: d }).collect();
        binpatch::make_from(&given, result).map_err(|e| Error::Failed(format!("{rel}: {e}")))
    }

    /// Whether `patch` makes `result` of the sources named, as they are now.
    fn makes(&self, sources: &[(Kind, String)], patch: &[u8], result: &[u8]) -> bool {
        let data: std::result::Result<Vec<_>, String> = sources.iter().map(|(k, p)| self.source(*k, p)).collect();
        let Ok(data) = data else { return false };
        let data: Vec<&[u8]> = data.iter().map(|d| d.as_slice()).collect();
        binpatch::apply_from(&data, patch).is_ok_and(|d| d == result)
    }

    /// The patches the game applies at `keys`, `new` ones (by key) in the place of those there: what [`problems`]
    /// reads.
    fn with(&self, keys: &BTreeSet<String>, new: &[(String, String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
        let kept = keys.iter().filter(|k| !new.iter().any(|n| n.0 == **k));
        let kept = kept.filter_map(|k| Some((self.index.rel(k)?.to_owned(), self.patch(0, k)?)));
        kept.chain(new.iter().map(|(_, rel, p)| (rel.clone(), p.clone()))).collect()
    }
}

impl Files for Own<'_> {
    type Made = Weak<Vec<u8>>;
    fn find(&self, _layer: usize, key: &str) -> Found {
        Found { patch: self.index.rel(key).map(str::to_owned), whole: self.index.whole.contains(key) }
    }
    fn patch(&self, _layer: usize, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(self.index.patches.get(key)?)).ok()
    }
    fn game(&self, rel: &str) -> Option<Vec<u8>> {
        self.game.plain(&self.game.spelled(rel)?).ok()
    }
    fn keep(&self, _rel: &str, _patch: &[u8], data: Rc<Vec<u8>>) -> std::result::Result<Weak<Vec<u8>>, String> {
        Ok(self.recent.keep(data))
    }
    fn load(&self, _rel: &str, made: &Weak<Vec<u8>>) -> Option<Rc<Vec<u8>>> {
        made.upgrade()
    }
}

/// The mod's folder.
struct Mod {
    dir: PathBuf,
}

impl Mod {
    /// The mod's asset patches as they are on disk now.
    fn own<'a>(&'a self, game: &'a Game) -> Result<Own<'a>> {
        let mut files = Vec::new();
        for top in ["romfs", "romfslite"] {
            if self.dir.join(top).is_dir() {
                walk(&self.dir.join(top), top, &mut files)?;
            }
        }
        Ok(Own::new(game, &self.dir, Index::of(files.iter().map(String::as_str))))
    }

    /// The path in the RomFS of a path as given: the game's ([`Game::path_of`]), else one the mod has an asset patch
    /// of; with `new`, else the path itself, for a file that is new.
    fn path_of(&self, own: &Own<'_>, given: &str, new: bool) -> Result<String> {
        let p = plain_path(given)?;
        // (a copy's own path, `extracted-assets/A.zs`: `A.zs.zs`'s copy, where the mod has a patch of that)
        if given.replace('\\', "/").starts_with(&format!("{EXTRACTED}/"))
            && is_zs(&p)
            && !is_zs(plain_rel(&p))
            && let Some(rel) = own.index.rel(&layers::key(&of_copy(&p)))
        {
            return Ok(rel.to_owned());
        }
        if !own.game.romfs.has(&p)
            && let Some(rel) = own.index.rel(&layers::key(&p))
        {
            return Ok(rel.to_owned());
        }
        match own.game.path_of(given) {
            Ok(rel) => Ok(rel),
            Err(why) => match own.path_of(&p) {
                Some(rel) => Ok(rel),
                None if new => content::plan::new_path_ok(&p)
                    .map(|()| p.clone())
                    .map_err(|why| Error::Usage(format!("mod asset diff: {p} {why}"))),
                None => Err(why),
            },
        }
    }

    /// The mod's patch of `rel` the game applies: `romfs/`'s, else `romfslite/`'s (a layer's `romfs/` over its
    /// `romfslite/`, as the loader takes them), its suffix in any case; else where a new one goes, `romfs/`.
    fn patch_path(&self, rel: &str) -> Result<PathBuf> {
        let name = format!("{rel}{}", binpatch::EXTENSION);
        Ok(self.patch_paths(rel)?.into_iter().next().unwrap_or_else(|| self.dir.join("romfs").join(&name)))
    }

    /// Every patch the mod has of `rel`, the one the game applies first, found as the loader finds them: each file of
    /// `romfs/`, then of `romfslite/`, whose path [`binpatch::target_of`] names a path of the same key as `rel` (any
    /// case, the loader's [`content::layers::key`]); in each root, the last by path first (the loader's walk goes by
    /// name order and keeps a path's last). A folder that cannot be read is an error, never taken as holding none.
    fn patch_paths(&self, rel: &str) -> Result<Vec<PathBuf>> {
        let want = content::layers::key(rel);
        let mut out = Vec::new();
        for top in ["romfs", "romfslite"] {
            let root = self.dir.join(top);
            let mut files = Vec::new();
            if !root.is_dir() {
                continue;
            }
            walk(&root, "", &mut files)?;
            let mut found: Vec<String> = files
                .into_iter()
                .filter(|f| binpatch::target_of(f).is_some_and(|t| content::layers::key(t) == want))
                .collect();
            found.sort_by(|a, b| b.as_bytes().cmp(a.as_bytes()));
            out.extend(found.into_iter().map(|f| root.join(f)));
        }
        Ok(out)
    }

    /// `paths` removed, all or none: each moved aside first (a name the loader takes for no patch), moved back when
    /// one cannot be, and the moved ones then deleted. A file moved aside that cannot be deleted is left under its
    /// aside name, which serves nothing. When one cannot be moved back, the error names it and its aside name.
    fn remove_all(&self, paths: &[PathBuf]) -> Result<()> {
        self.remove_all_with(paths, move_aside, move_back)
    }

    /// [`Mod::remove_all`], its moves made by `aside` and `back`.
    fn remove_all_with(
        &self,
        paths: &[PathBuf],
        aside: impl Fn(&Path, &str) -> std::io::Result<PathBuf>,
        back: impl Fn(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<()> {
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match aside(p, &name) {
                Ok(to) => moved.push((p.clone(), to)),
                Err(e) => {
                    let stuck: Vec<String> = moved
                        .iter()
                        .rev()
                        .filter_map(|(from, at)| {
                            back(at, from).err().map(|why| {
                                format!("{} is left as {} ({why})", shown(&self.dir, from), shown(&self.dir, at))
                            })
                        })
                        .collect();
                    let what = if stuck.is_empty() {
                        "no patch of it was removed".to_owned()
                    } else {
                        format!(
                            "and some could not be put back, so they are not applied: {}; rename each back by hand",
                            stuck.join(", ")
                        )
                    };
                    return Err(Error::Failed(format!("{}: cannot be removed ({e}): {what}", shown(&self.dir, p))));
                }
            }
        }
        for (_, at) in &moved {
            let _ = std::fs::remove_file(at);
        }
        Ok(())
    }

    /// The mod's whole copy of `rel`, as the game serves it: `romfs/`'s over `romfslite/`'s. `romfs/<rel>` when it
    /// has none.
    fn whole_path(&self, rel: &str) -> PathBuf {
        let romfs = self.dir.join("romfs").join(rel);
        let lite = self.dir.join("romfslite").join(rel);
        if !romfs.is_file() && lite.is_file() { lite } else { romfs }
    }
    /// The copy to edit of `rel`; an error where it would be another file's too ([`Own::twin`]).
    fn extracted_path(&self, own: &Own<'_>, rel: &str) -> Result<PathBuf> {
        let plain = plain_rel(rel);
        match own.twin(rel) {
            None => Ok(self.dir.join(EXTRACTED).join(plain)),
            Some(other) => {
                // (the patch there of the one that is not the game's: a new file's, or one misnamed)
                let new = [rel, &other].into_iter().filter(|p| own.game.spelled(p).is_none());
                let there = new.filter_map(|p| own.index.patches.get(&layers::key(p))).next();
                let or = there.map(|f| format!(", or rename or remove its patch, {f}")).unwrap_or_default();
                Err(Error::Failed(format!(
                    "{rel}: {other} has the same copy to edit, {EXTRACTED}/{plain}, so an edit cannot be told to be of \
                     one or the other: give the mod's new file another name{or}"
                )))
            }
        }
    }

    /// `extracted-assets/` kept out of git by a `.gitignore` of its own, `*`: git takes a deeper `.gitignore`'s
    /// rules over every one above it (the mod's, a repository's, the global excludes), so whatever those say, no file
    /// in the folder is ever added, and the mod's own `.gitignore` is never parsed or rewritten. Written before any
    /// game data, and again when it was changed.
    ///
    /// A deeper `.gitignore` inside the folder would take precedence over that `*` for its files: one is refused
    /// before any copy is written.
    ///
    /// No ignore rule keeps out a file git already tracks: where git is installed and the mod is in a work tree, a
    /// tracked file under the folder is refused too (`git ls-files`), before any copy. Without git, nothing tracks.
    fn ignore_extracted(&self) -> Result<()> {
        // (whether the mod is in a work tree by git's exit status alone, never its words, which are translated; no git,
        // or no work tree, is nothing to check. In one, git failing to list, a damaged index say, is refused)
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&self.dir)
                .env("LC_ALL", "C")
                .env_remove("LANGUAGE")
                .output()
        };
        let o = match git(&["rev-parse", "--is-inside-work-tree"]) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(Error::Failed(format!("git cannot run ({e}): {EXTRACTED}/ is not written"))),
            // (git failing where a repository is, one it rejects for its owner say, is refused: only a folder with no
            // `.git` in it or above it is taken as no work tree)
            Ok(o) if !o.status.success() && in_repository(&self.dir) => {
                return Err(Error::Failed(format!(
                    "git cannot read the repository this mod is in, so whether git tracks {EXTRACTED}/ is not known: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                )));
            }
            Ok(o) if !o.status.success() || o.stdout.trim_ascii() != b"true" => None,
            Ok(_) => match git(&["ls-files", "-z", "--", EXTRACTED]) {
                Ok(o) if o.status.success() => Some(o),
                Ok(o) => {
                    return Err(Error::Failed(format!(
                        "git ls-files failed, so whether git tracks {EXTRACTED}/ is not known: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    )));
                }
                Err(e) => return Err(Error::Failed(format!("git cannot run ({e}): {EXTRACTED}/ is not written"))),
            },
        };
        if let Some(o) = o
            && let Some(first) = o.stdout.split(|&c| c == 0).find(|n| !n.is_empty())
        {
            return Err(Error::Failed(format!(
                "{}: git tracks it, so your game's files would be committed: run `git rm --cached -r {EXTRACTED}` (and \
                 commit that) first",
                String::from_utf8_lossy(first)
            )));
        }
        let dir = self.dir.join(EXTRACTED);
        let path = dir.join(".gitignore");
        no_link_in(&self.dir, &path)?;
        if dir.is_dir() {
            let mut all = Vec::new();
            walk(&dir, "", &mut all)?;
            if let Some(nested) = all.iter().find(|f| f.contains('/') && f.rsplit('/').next() == Some(".gitignore")) {
                return Err(Error::Failed(format!(
                    "{EXTRACTED}/{nested}: a .gitignore inside {EXTRACTED}/ could let git take your game's files: \
                     remove it"
                )));
            }
        }
        if std::fs::read(&path).is_ok_and(|b| b == IGNORE_ALL.as_bytes()) {
            return Ok(());
        }
        write(&path, IGNORE_ALL.as_bytes())
    }

    /// The file the mod makes of the game's at `rel` (decompressed), as the game serves it: its whole copy (which the
    /// game serves over its patch), else its patch applied, else `None` (the game's own). The patch's error when it
    /// is of another version of the game's file.
    fn modded(&self, own: &Own<'_>, rel: &str, original: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        self.modded_or_stale(own, rel, original)?.map_err(Error::Failed)
    }

    /// [`Mod::modded`], a patch made from another version of the game's file told apart (the inner `Err`, its
    /// message) from every other error (a file that cannot be read, a damaged patch or copy, a patch whose sources are
    /// not those it names: the outer one).
    fn modded_or_stale(
        &self,
        own: &Own<'_>,
        rel: &str,
        original: Option<&[u8]>,
    ) -> Result<std::result::Result<Option<Vec<u8>>, String>> {
        let whole = self.whole_path(rel);
        if whole.is_file() {
            let raw = std::fs::read(&whole).map_err(|e| Error::io(&whole, e))?;
            return own.game.unpack(&raw, rel).map(|d| Ok(Some(d)));
        }
        let patch = self.patch_path(rel)?;
        if patch.is_file() {
            let bytes = std::fs::read(&patch).map_err(|e| Error::io(&patch, e))?;
            let what = |e: &dyn std::fmt::Display| format!("{}: {e}", shown(&self.dir, &patch));
            let head = binpatch::head(&bytes).map_err(|e| Error::Failed(what(&e)))?;
            if head.names_sources() {
                // (nothing to fall back on: its file is no change of the game's at the path, and no `--force` makes it
                // one)
                let made = own.bytes(&layers::key(rel));
                return made.map(|d| Ok(Some(d.to_vec()))).map_err(|why| Error::Failed(what(&why)));
            }
            let Some(original) = original else {
                return Err(Error::Failed(what(&format!("the game has no {rel}, which it was made from"))));
            };
            return match binpatch::apply(original, &bytes) {
                Ok(d) => Ok(Ok(Some(d))),
                Err(e @ binpatch::Error::OtherOriginal { .. }) => Ok(Err(what(&e))),
                Err(e) => Err(Error::Failed(what(&e))),
            };
        }
        Ok(Ok(None))
    }

    /// The file to edit or preview, and what it is: what the mod makes of the game's ([`Mod::modded`]), or the game's
    /// own, also when the mod's patch is of another version of it (only with `force`: an error without).
    fn start(&self, own: &Own<'_>, rel: &str, force: bool) -> Result<(Vec<u8>, Start)> {
        let original = own.game.original(rel)?;
        // (a patch of another version of the game's file, after an update: with --force the new file is extracted, the
        // old patch kept until `diff` writes the new one)
        // (only a patch of another version falls back; a damaged patch or copy, or one that cannot be read, is an error)
        let (data, what) = match self.modded_or_stale(own, rel, original.as_deref())? {
            Ok(Some(d)) => (Some(d), Start::Modded),
            Ok(None) => (original, Start::Game),
            Err(_) if force => (original, Start::Stale),
            Err(why) => {
                return Err(Error::Failed(format!(
                    "{why}; --force extracts this game's file to edit again, the old patch kept until `mod asset diff`"
                )));
            }
        };
        data.map(|d| (d, what))
            .ok_or_else(|| Error::Failed(format!("{rel}: neither the game nor the mod has the file")))
    }

    /// `extract --patch`: the file with `patches` applied on what the mod makes of it, written to the previews' folder
    /// over any preview there: never the copy being edited, nor taken for one by `diff` and `status`.
    fn preview(&self, game: &Game, given: &str, force: bool, patches: &[(String, Patch)]) -> Result<Value> {
        let own = self.own(game)?;
        let rel = self.path_of(&own, given, false)?;
        let (data, what) = self.start(&own, &rel, force)?;
        let made = typed(&data, &rel, patches)?;
        let target = self.dir.join(EXTRACTED).join(PREVIEW).join(plain_rel(&rel));
        no_link_in(&self.dir, &target)?;
        write(&target, &made)?;
        let note = match what {
            Start::Stale => {
                "this game's file with the typed patches applied; the mod's asset patch was made from another version \
                 and is left out"
            }
            Start::Modded => "the game's file with the mod's changes, then the typed patches applied",
            Start::Game => "the game's file with the typed patches applied",
        };
        Ok(json!({"path": shown(&self.dir, &target), "action": "previewed", "note": note, "game_path": rel}))
    }

    /// `extract` and `edit`: the copy to edit written (`action` the row's word).
    fn extract(&self, game: &Game, given: &str, force: bool, action: &str) -> Result<Value> {
        let own = self.own(game)?;
        let rel = self.path_of(&own, given, false)?;
        let target = self.extracted_path(&own, &rel)?;
        let (data, what) = self.start(&own, &rel, force)?;
        if target.is_file() && !force {
            let now = std::fs::read(&target).map_err(|e| Error::io(&target, e))?;
            if now != data {
                return Err(Error::Failed(format!(
                    "{}: it has edits no patch holds yet: `mod asset diff` saves them, --force writes over them",
                    shown(&self.dir, &target)
                )));
            }
        }
        no_link_in(&self.dir, &target)?;
        write(&target, &data)?;
        let from = match what {
            Start::Stale => {
                "this game's file: the mod's patch was made from another version; make your edits again, then diff"
            }
            Start::Modded if !game.romfs.has(&rel) => "the mod's own file, made from those its patch names",
            Start::Modded => "the game's file with the mod's changes",
            Start::Game => "the game's file",
        };
        Ok(json!({"path": shown(&self.dir, &target), "action": action, "note": from, "game_path": rel}))
    }

    /// Every copy under `extracted-assets/`, as paths there (dot files left out).
    fn extracted_files(&self) -> Result<Vec<String>> {
        let root = self.dir.join(EXTRACTED);
        if !root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        walk(&root, "", &mut out)?;
        // (its own .gitignore and a write's temporary file are not the game's: no name of the RomFS starts with `.`)
        out.retain(|p| !p.split('/').any(|c| c.starts_with('.')));
        out.sort();
        Ok(out.into_iter().map(|p| format!("{EXTRACTED}/{p}")).collect())
    }

    /// `diff` with no path: every extracted file, one that another's patch names before that one, as it is then made
    /// from what this saves. One that cannot be saved is said and the others still are.
    fn diff_all(&self, game: &Game) -> Result<Vec<Value>> {
        let mut own = self.own(game)?;
        let files = self.extracted_files()?;
        let keys: Vec<Option<String>> =
            files.iter().map(|f| self.path_of(&own, &of_copy(f), false).ok().map(|rel| layers::key(&rel))).collect();
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        for i in 0..files.len() {
            // (each after what it names, by a stack of its own: a file is put in order once everything over it is)
            let mut todo = vec![(i, false)];
            while let Some((i, done)) = todo.pop() {
                if done {
                    order.push(i);
                } else if seen.insert(i) {
                    todo.push((i, true));
                    let links = keys[i].as_deref().map(|k| own.links(k)).unwrap_or_default();
                    let at = |l: &String| keys.iter().position(|k| k.as_ref() == Some(l));
                    todo.extend(links.iter().filter_map(at).map(|i| (i, false)));
                }
            }
        }
        let mut rows = Vec::new();
        for i in order {
            if keys[i].is_none() && is_zs(&files[i]) {
                rows.push(json!({"path": files[i], "action": "failed", "note": stray_zs(&files[i])}));
                continue;
            }
            match self.diff(game, &mut own, &of_copy(&files[i]), &[]) {
                Ok(r) => rows.extend(r),
                Err(e) => rows.push(json!({"path": files[i], "action": "failed", "note": e.to_string()})),
            }
        }
        Ok(rows)
    }

    /// The files `--from` names: a game file, or `mine:<path>`, one the mod has an asset patch of.
    fn sources_of(&self, own: &Own<'_>, from: &[&str]) -> Result<Vec<(Kind, String)>> {
        from.iter()
            .map(|f| match f.strip_prefix("mine:") {
                Some(p) => own.path_of(&plain_path(p)?).map(|rel| (Kind::Mine, rel)).ok_or_else(|| {
                    Error::Failed(format!("--from {f}: the mod has no asset patch of {p}: `mod asset diff` it first"))
                }),
                None => own.game.path_of(f).map(|rel| (Kind::Game, rel)),
            })
            .collect()
    }

    /// `diff`: one extracted file saved as its patch, made from the files `from` names, else from those the patch there
    /// names, else from the game's file at the path. The patches of the mod's made from this file are made again from
    /// the new one, so that they still apply: the files they make are as before. `own` is the mod's patches, kept as
    /// this writes them.
    fn diff<'a>(&'a self, game: &'a Game, own: &mut Own<'a>, given: &str, from: &[&str]) -> Result<Vec<Value>> {
        let rel = self.path_of(own, given, !from.is_empty()).map_err(|e| match e {
            Error::Failed(why) => Error::Failed(format!(
                "{why}: a new file's patch names what it is made from, `mod asset diff <path> --from <game path>`"
            )),
            e => e,
        })?;
        let key = layers::key(&rel);
        let target = self.extracted_path(own, &rel)?;
        let edited = std::fs::read(&target).map_err(|e| Error::io(&target, e))?;
        let original = game.original(&rel)?;
        let patch_path = self.patch_path(&rel)?;
        let shown_patch = shown(&self.dir, &patch_path);
        let whole = self.whole_path(&rel).is_file().then(|| {
            let or = if original.is_some() { ", or `mod asset to-patch`" } else { "" };
            format!("romfs/{rel} ships the whole file too, and it is served: remove it{or}")
        });
        if original.as_ref() == Some(&edited) {
            // (every patch of it, not the one applied alone: another, romfslite/'s or another spelling's, would be
            // applied in its place)
            let all = self.patch_paths(&rel)?;
            if !all.is_empty() {
                if let Some(other) = own.made_of(&key).iter().find_map(|k| own.index.patches.get(k)) {
                    return Err(Error::Failed(format!(
                        "{rel}: it is the game's file again, but its patch is kept: {other} names it; make that one from \
                         the game's file first (`mod asset diff <path> --from {rel}`)"
                    )));
                }
                self.remove_all(&all)?;
                own.index.patches.remove(&key);
                own.made.get_mut().changed(0, &key);
                let names: Vec<String> = all.iter().map(|p| shown(&self.dir, p)).collect();
                return Ok(vec![json!({"path": shown_patch, "action": "removed", "removed": names,
                    "note": format!("the file is the game's again; removed {}", names.join(", "))})]);
            }
            return Ok(vec![
                json!({"path": shown(&self.dir, &target), "action": "unchanged", "note": "the game's file"}),
            ]);
        }
        let before = std::fs::read(&patch_path).ok();
        let head = before.as_deref().and_then(|p| binpatch::head(p).ok());
        let named = head.as_ref().filter(|h| h.names_sources());
        let sources = match (from.is_empty(), named, &original) {
            (false, ..) => self.sources_of(own, from)?,
            (true, Some(h), _) => h.sources.iter().map(|s| (s.kind, s.path.clone())).collect(),
            (true, None, Some(_)) => vec![(Kind::Game, rel.clone())],
            (true, None, None) => {
                return Err(Error::Failed(format!(
                    "{rel}: the game has no such file, and its patch does not say what it is made from: `mod asset diff \
                     {rel} --from <game path>` makes one that does"
                )));
            }
        };
        // (the game's own file at the path, alone: the patch every Longshot reads)
        let plain = original.as_ref().filter(|_| *sources == [(Kind::Game, rel.clone())]);
        let patch = match plain {
            Some(o) => binpatch::make(o, &edited).map_err(|e| Error::Failed(format!("{rel}: {e}")))?,
            None => own.patch_from(&rel, &sources, None, &edited)?,
        };
        let new = binpatch::head(&patch).map_err(|e| Error::Failed(format!("{rel}: {e}")))?;
        // (the same sources and result: only the bytes between may differ, an older version's or another tool's)
        let same_names = |h: &binpatch::Head| {
            h.version == new.version
                && h.sources.len() == new.sources.len()
                && h.sources
                    .iter()
                    .zip(&new.sources)
                    .all(|(a, b)| a.kind == b.kind && a.path.eq_ignore_ascii_case(&b.path))
        };
        let same_result = |h: &binpatch::Head| (h.result_len, h.result_sha) == (new.result_len, new.result_sha);
        let old = head.as_ref().filter(|h| same_names(h) && same_result(h));
        let moved = old.and_then(|h| h.sources.iter().zip(&new.sources).find(|(a, b)| a.sha != b.sha));
        if old.is_some() && moved.is_none() && before.is_some_and(|p| own.makes(&sources, &p, &edited)) {
            return Ok(vec![json!({"path": shown_patch, "action": "unchanged", "note": whole})]);
        }
        let mut writes = Vec::new();
        let mut after = Vec::new();
        // (those not applied before this, and what is made from them: this leaves them so)
        let mut left = BTreeSet::new();
        // (each after those made from it, and this patch last: a save cut short, by a power cut say, leaves this patch
        // the old one, from which every one not written yet is made again by the next `diff`)
        let over = own.over(&key);
        // (what they make now, this file's old patch still there to make it from: a whole file served in the place of
        // one does not hide it, as the patch, once written over, could never make it again)
        let patched = own.patched();
        for k in over.iter().filter(|k| **k != key) {
            let (Some(h), Some(file)) = (own.head(k), own.index.patches.get(k)) else { continue };
            let names = h.sources.iter().find(|s| s.kind == Kind::Mine && layers::key(&s.path) == key);
            if names.is_none_or(|s| (s.len, s.sha) == (new.result_len, new.result_sha)) {
                continue;
            }
            let made = match patched.bytes(k) {
                Ok(d) => d,
                Err(why) => {
                    after.push(json!({"path": file, "action": "left",
                        "note": format!("it names {rel}, and was not applied before this either: {why}")}));
                    left.extend(own.over(k));
                    continue;
                }
            };
            let its_rel = own.index.rel(k).unwrap_or(k).to_owned();
            let from: Vec<(Kind, String)> = h.sources.iter().map(|s| (s.kind, s.path.clone())).collect();
            let again = patched.patch_from(&its_rel, &from, Some((&key, &edited)), &made)?;
            after.push(json!({"path": file, "action": "remade", "bytes": again.len(),
                "note": format!("made again from the new {rel}: its file is as before, without the new edit")}));
            writes.push((k.clone(), its_rel, again));
        }
        let bytes = patch.len();
        writes.push((key.clone(), rel.clone(), patch));
        // (nothing is written that the game would refuse: a file made from itself through others, or through too many.
        // Only this patch, those made from it and all they are made from can tell)
        let mut near = BTreeSet::new();
        let mut todo = over;
        todo.extend(new.sources.iter().filter(|s| s.kind == Kind::Mine).map(|s| layers::key(&s.path)));
        while let Some(k) = todo.pop() {
            if !near.contains(&k) {
                todo.extend(own.links(&k));
                near.insert(k);
            }
        }
        let is_whole = |k: &str| k != key && own.index.whole.contains(k);
        let was = problems(&own.with(&near, &[]), &is_whole);
        for (bad, why) in problems(&own.with(&near, &writes), &is_whole) {
            if bad == rel || !(was.iter().any(|w| w.0 == bad) || left.contains(&layers::key(&bad))) {
                return Err(Error::Failed(format!("{rel}: not saved: the game would not apply {bad}'s patch: {why}")));
            }
        }
        let files: Vec<(String, String, Vec<u8>)> = writes
            .into_iter()
            .map(|(k, _, p)| (if k == key { shown_patch.clone() } else { own.index.patches[&k].clone() }, k, p))
            .collect();
        let paths: Vec<(PathBuf, &[u8])> = files.iter().map(|(f, _, p)| (self.dir.join(f), p.as_slice())).collect();
        if let Err(e) = write_all(&paths) {
            // (one that could not be put back is the new one)
            if let Ok(now) = self.own(game) {
                *own = now;
            }
            return Err(e);
        }
        for (file, k, _) in files {
            own.wrote(&k, file);
        }
        let moved = moved.filter(|_| new.names_sources()).map(|(_, s)| {
            format!(
                "made from the {} there is now, its content as before: what changed in that file is not in it",
                s.path
            )
        });
        let note = whole.or(moved).unwrap_or_else(|| format!("{bytes} bytes"));
        let mut rows = vec![json!({"path": shown_patch, "action": "written", "note": note, "bytes": bytes})];
        rows.append(&mut after);
        Ok(rows)
    }

    /// `to-patch`: a whole game file of the mod's made a patch.
    fn to_patch(&self, game: &Game, given: &str) -> Result<Value> {
        let rel = game.path_of(given)?;
        let whole = self.whole_path(&rel);
        if !whole.is_file() {
            return Err(Error::Failed(format!("{rel}: the mod ships no such file in romfs/ or romfslite/")));
        }
        let raw = std::fs::read(&whole).map_err(|e| Error::io(&whole, e))?;
        let edited = game.unpack(&raw, &rel)?;
        let original = game.plain(&rel)?;
        let patch_path = self.patch_path(&rel)?;
        if edited == original {
            std::fs::remove_file(&whole).map_err(|e| Error::io(&whole, e))?;
            return Ok(json!({"path": shown(&self.dir, &whole), "action": "removed",
                "note": "the game's own file, unchanged: nothing to patch"}));
        }
        let patch = binpatch::make(&original, &edited).map_err(|e| Error::Failed(format!("{rel}: {e}")))?;
        // (one that names the file the patch there makes would no longer apply. `diff` makes it again, from the file as
        // it was, which the whole one hides here)
        let own = self.own(game)?;
        let key = layers::key(&rel);
        let sum = (edited.len() as u64, binpatch::sha256(&edited));
        for k in own.made_of(&key) {
            let head = own.head(&k);
            let named =
                head.iter().flat_map(|h| &h.sources).find(|s| s.kind == Kind::Mine && layers::key(&s.path) == key);
            if named.is_some_and(|s| (s.len, s.sha) != sum) {
                let other = &own.index.patches[&k];
                return Err(Error::Failed(format!(
                    "{rel}: {other} is made from the mod's {rel} as it was before this file: `mod asset extract {rel}`, \
                     remove the whole file, then `mod asset diff {rel}`, which makes that patch again too"
                )));
            }
        }
        write(&patch_path, &patch)?;
        std::fs::remove_file(&whole).map_err(|e| Error::io(&whole, e))?;
        Ok(json!({"path": shown(&self.dir, &patch_path), "action": "written",
            "note": format!("{} bytes, in the place of the whole file's {}", patch.len(), raw.len()), "bytes": patch.len()}))
    }

    /// `status`: the mod's patches, whole game files and unsaved edits.
    fn status(&self, game: &Game) -> Result<Vec<Value>> {
        let own = self.own(game)?;
        let mut rows = Vec::new();
        for top in ["romfs", "romfslite"] {
            let root = self.dir.join(top);
            let mut files = Vec::new();
            if root.is_dir() {
                walk(&root, "", &mut files)?;
            }
            files.sort();
            for f in &files {
                let shown_f = format!("{top}/{f}");
                if let Some(rel) = binpatch::target_of(f) {
                    let bytes = std::fs::read(root.join(f)).map_err(|e| Error::io(root.join(f), e))?;
                    let applied = self.patch_path(rel)?;
                    let state = match binpatch::head(&bytes) {
                        Err(e) => json!({"path": shown_f, "state": "damaged", "note": e.to_string()}),
                        Ok(_) if self.whole_path(rel).is_file() => {
                            json!({"path": shown_f, "state": "patch: not served",
                            "note": format!("the mod ships {rel} whole too, which the game serves")})
                        }
                        Ok(_) if applied != root.join(f) => json!({"path": shown_f,
                            "state": "patch: not served",
                            "note": format!("{} is applied instead", shown(&self.dir, &applied))}),
                        Ok(h) if h.names_sources() => {
                            let sources: Vec<Value> = (h.sources.iter().enumerate())
                                .map(|(i, s)| json!({"from": s.what(), "path": s.path, "state": source_state(&own, &h, i)}))
                                .collect();
                            let from: Vec<String> = h.sources.iter().map(binpatch::Source::what).collect();
                            match own.bytes(&layers::key(rel)) {
                                Ok(_) => json!({"path": shown_f, "state": "patch: matches your game",
                                    "note": format!("made from {}", from.join(", ")), "sources": sources}),
                                Err(why) => {
                                    json!({"path": shown_f, "state": "patch: not applied", "note": why, "sources": sources})
                                }
                            }
                        }
                        Ok(_) if !game.romfs.has(rel) => json!({"path": shown_f, "state": "no game file",
                            "note": format!("the game has no {rel}: it applies only onto a file your content module makes \
                                there (an alias's copy), which is not checked here")}),
                        Ok(h) if h.fits(&game.plain(rel)?) => {
                            json!({"path": shown_f, "state": "patch: matches your game"})
                        }
                        Ok(_) => {
                            json!({"path": shown_f, "state": "patch: made from another version of the game's file",
                            "note": "`mod asset extract --force` writes this game's file to edit again, then `mod asset diff`"})
                        }
                    };
                    rows.push(state);
                } else if game.romfs.has(f) {
                    rows.push(json!({"path": shown_f, "state": "whole game file",
                        "note": format!("`mod asset to-patch {f}` makes it a patch")}));
                }
            }
        }
        for e in self.extracted_files()? {
            let Ok(rel) = self.path_of(&own, &of_copy(&e), false) else {
                let new = "`mod asset diff <path> --from <game path>` makes it a new file of the mod's";
                let note = if is_zs(&e) { stray_zs(&e) } else { new.to_owned() };
                rows.push(json!({"path": e, "state": "no game file", "note": note}));
                continue;
            };
            let target = match self.extracted_path(&own, &rel) {
                Ok(t) => t,
                Err(why) => {
                    rows.push(json!({"path": e, "state": "the copy of one of two files", "note": why.to_string()}));
                    continue;
                }
            };
            let original = game.original(&rel)?;
            let now = std::fs::read(&target).map_err(|e| Error::io(&target, e))?;
            let saved = match self.modded(&own, &rel, original.as_deref()) {
                Ok(m) => m.or(original).is_some_and(|d| d == now),
                Err(_) => false,
            };
            rows.push(json!({"path": e, "state": if saved { "saved" } else { "unsaved changes" },
                "note": (!saved).then_some("`mod asset diff` saves them")}));
        }
        Ok(rows)
    }
}

/// What [`Mod::start`] gives.
#[derive(Clone, Copy)]
enum Start {
    /// The game's file.
    Game,
    /// What the mod makes at the path.
    Modded,
    /// The game's file, the mod's patch made from another version of it.
    Stale,
}

/// How a patch's source `i` is now: `status`'s word for it.
fn source_state(own: &Own<'_>, h: &binpatch::Head, i: usize) -> String {
    let s = &h.sources[i];
    match own.source(s.kind, &s.path) {
        Err(why) => why,
        Ok(d) if h.check_source(i, d.len() as u64, binpatch::sha256(&d)).is_ok() => "matches".to_owned(),
        Ok(_) => "another version".to_owned(),
    }
}

/// A path shown from the mod's folder, with `/`.
fn shown(dir: &Path, p: &Path) -> String {
    p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// `data` written at `path`, its folders made: whole or not at all, a file there before kept until the new one is
/// complete (written beside it, then moved over it, so another name of that file, a hard link, keeps the old one).
pub(crate) fn write(path: &Path, data: &[u8]) -> Result<()> {
    write_all(&[(path.to_owned(), data)])
}

/// Several files written, all or none, each as [`write`] writes one: every one complete beside its place, and the ones
/// there before kept beside too, before the first is moved there, in the order given. When one cannot be moved (another
/// program has the file there open, say), those moved before it are put back as they were; the error names one that
/// cannot be, and where its old one is.
fn write_all(files: &[(PathBuf, &[u8])]) -> Result<()> {
    write_all_with(files, |a, b| std::fs::hard_link(a, b), |a, b| std::fs::rename(a, b))
}

/// [`write_all`], its links made by `link` and its moves by `rename`.
fn write_all_with(
    files: &[(PathBuf, &[u8])],
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    let mut beside: Vec<PathBuf> = Vec::with_capacity(files.len());
    let mut old: Vec<Option<PathBuf>> = Vec::with_capacity(files.len());
    let mut done = files.iter().enumerate().try_for_each(|(i, (path, data))| {
        beside.push(write_beside(path, data)?);
        // (the last needs none: once it is moved, all are)
        if i + 1 < files.len() {
            old.push(keep_beside(path, &link)?);
        }
        Ok(())
    });
    let mut moved = 0;
    if done.is_ok() {
        done = files.iter().zip(&beside).try_for_each(|((path, _), tmp)| {
            rename(tmp, path).map_err(|e| Error::io(path, e))?;
            moved += 1;
            Ok(())
        });
    }
    if let Err(why) = &done {
        let mut stuck = Vec::new();
        for ((path, _), old) in files[..moved].iter().zip(&mut old).rev() {
            let back = match &*old {
                Some(o) => rename(o, path),
                None => std::fs::remove_file(path),
            };
            if let Err(e) = back {
                // (kept: the only copy of it)
                let at = old.take().map(|o| format!(", its old one kept as {}", o.display())).unwrap_or_default();
                stuck.push(format!("{} is the new one ({e}){at}", path.display()));
            }
        }
        if !stuck.is_empty() {
            done = Err(Error::Failed(format!(
                "{why}; and some could not be put back, so they may not be applied: {}; rename each old one back by hand",
                stuck.join("; ")
            )));
        }
        moved = 0;
    }
    for tmp in beside[moved..].iter().chain(old.iter().flatten()) {
        let _ = std::fs::remove_file(tmp);
    }
    done
}

/// The file at `path` kept under a new name beside it, `path` left as it is: linked by `link`, or copied where the file
/// system makes no links. `None` where there is no file.
fn keep_beside(path: &Path, link: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<Option<PathBuf>> {
    let to = name_beside(path, "old");
    match link(path, &to) {
        Ok(()) => Ok(Some(to)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => write_beside(path, &std::fs::read(path).map_err(|e| Error::io(path, e))?).map(Some),
    }
}

/// A new name beside `path`, for a file of this process's: `.<name>.<pid>-<time>.<ext>`.
fn name_beside(path: &Path, ext: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    path.with_file_name(format!(".{name}.{}-{nanos}.{ext}", std::process::id()))
}

/// `data` written whole to a new file beside `path`, its folders made: that file's path.
fn write_beside(path: &Path, data: &[u8]) -> Result<PathBuf> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| Error::io(d, e))?;
    }
    // (a name of its own beside it, made new: never a file already there)
    let tmp = name_beside(path, "tmp");
    // (a name already there is not this write's: the error, and nothing removed)
    let mut file =
        std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| Error::io(&tmp, e))?;
    let done = std::io::Write::write_all(&mut file, data).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::io(path, e));
    }
    Ok(tmp)
}

/// `p` moved to a new name beside it (`.<name>.<pid>.<n>.removed`, the first `n` free) that the loader takes for no
/// patch, never over a file, however it came to be there: linked there, which fails where the name is taken, then its
/// own name removed; where the file system makes no hard links (FAT, exFAT), renamed by a move that refuses a name
/// taken ([`rename_noreplace`]). Where neither can be made, the error, `p` left as it was.
fn move_aside(p: &Path, name: &str) -> std::io::Result<PathBuf> {
    move_aside_with(p, name, |a, b| std::fs::hard_link(a, b), rename_noreplace)
}

/// [`move_aside`], its link made by `link` and its move by `rename`.
fn move_aside_with(
    p: &Path,
    name: &str,
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    for n in 0u32..10_000 {
        let to = p.with_file_name(format!(".{name}.{}.{n}.removed", std::process::id()));
        match link(p, &to) {
            Ok(()) => {
                if let Err(e) = std::fs::remove_file(p) {
                    let _ = std::fs::remove_file(&to);
                    return Err(e);
                }
                return Ok(to);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => match rename(p, &to) {
                Ok(()) => return Ok(to),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            },
        }
    }
    Err(std::io::Error::other("no free name to move it aside to"))
}

/// A file moved aside put back under its name, never over a file that has the name now: linked back, else moved by
/// [`rename_noreplace`]. The error where it could not be.
fn move_back(at: &Path, from: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(at, from) {
        Ok(()) => {
            let _ = std::fs::remove_file(at);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => rename_noreplace(at, from),
    }
}

/// `from` renamed `to` only where nothing has the name `to`, in one step (AlreadyExists where it does): Linux's
/// `renameat2(RENAME_NOREPLACE)`, macOS's `renamex_np(RENAME_EXCL)`, Windows's `MoveFileExW` without
/// `MOVEFILE_REPLACE_EXISTING`. Elsewhere, or where the file system refuses the flag (some FUSE drivers), an error
/// and `from` left as it was.
#[allow(unsafe_code)]
fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios"))]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let c = |p: &Path| {
            std::ffi::CString::new(p.as_os_str().as_bytes())
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "a NUL in the path"))
        };
        let (f, t) = (c(from)?, c(to)?);
        // SAFETY: two NUL-terminated paths that live through the call.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let r =
            unsafe { libc::renameat2(libc::AT_FDCWD, f.as_ptr(), libc::AT_FDCWD, t.as_ptr(), libc::RENAME_NOREPLACE) };
        // SAFETY: as above.
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let r = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
        if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        }
        let w = |p: &Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let (f, t) = (w(from), w(to));
        // SAFETY: two NUL-terminated wide paths that live through the call; flags 0: never replace, same volume only.
        if unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
    {
        let _ = (from, to);
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no rename that refuses a name taken here"))
    }
}

/// `path`, under the mod's `extracted-assets/`, reached through no link: each folder from `extracted-assets/` itself
/// down to `path`, and `path`, that exists is no symbolic link (nor junction), so a write there stays in the folder
/// and never lands in a file git tracks elsewhere.
fn no_link_in(dir: &Path, path: &Path) -> Result<()> {
    let root = dir.join(EXTRACTED);
    let rest = path.strip_prefix(&root).unwrap_or(Path::new(""));
    let mut at = root.clone();
    let check = |p: &Path| match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() || is_junction(&m) => Err(Error::Failed(format!(
            "{}: a link: {EXTRACTED}/ and the folders in it must be real folders, so your game's files stay in it",
            shown(dir, p)
        ))),
        _ => Ok(()),
    };
    check(&at)?;
    for c in rest.components() {
        at.push(c);
        check(&at)?;
    }
    Ok(())
}

#[cfg(windows)]
fn is_junction(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    m.file_attributes() & 0x400 != 0 // (FILE_ATTRIBUTE_REPARSE_POINT)
}
#[cfg(not(windows))]
fn is_junction(_: &std::fs::Metadata) -> bool {
    false
}

/// Whether `dir` is in a git repository by what is on disk, not git's word: `GIT_DIR` set, or a `.git` (a folder, or
/// a worktree's file) in it or any folder above it.
fn in_repository(dir: &Path) -> bool {
    if std::env::var_os("GIT_DIR").is_some() {
        return true;
    }
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.ancestors().any(|d| std::fs::symlink_metadata(d.join(".git")).is_ok())
}

/// The files under `dir` (`rel` its path), links left out.
fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
    for e in std::fs::read_dir(dir).map_err(|e| Error::io(dir, e))? {
        let e = e.map_err(|e| Error::io(dir, e))?;
        let name = e.file_name().to_string_lossy().into_owned();
        let sub = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let kind = e.file_type().map_err(|err| Error::io(e.path(), err))?;
        if kind.is_dir() {
            walk(&e.path(), &sub, out)?;
        } else if kind.is_file() {
            out.push(sub);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use content::binpatch::{self, Given, Kind};

    use crate::testing::{FakeBuilder, Scratch};

    /// Made-up "game" bytes: a table of rows.
    fn table() -> Vec<u8> {
        (0..20_000u32).flat_map(|i| [b'R', b'o', b'w', (i % 251) as u8]).collect()
    }

    /// A made-up game (one `.zs` file and one plain one) and a mod folder.
    fn setup(name: &str) -> (Scratch, FakeBuilder, std::path::PathBuf) {
        let v = Scratch::new(name);
        v.write("game/romfs/Data/Table.bin.zs", build_assets::zs::compress(&table()));
        v.write("game/romfs/UI/Plain.txt", "plain game text");
        v.write("mod/mod.toml", "id = \"a/b\"\nversion = \"1.0.0\"\n");
        let mut b = FakeBuilder::new(name);
        b.version_dir = Some(v.path().join("game"));
        let m = v.path().join("mod");
        (v, b, m)
    }

    #[test]
    fn extract_edit_diff_and_status() {
        let (_v, b, m) = setup("asset");
        let md = m.to_string_lossy().into_owned();
        let run = |args: &[&str]| {
            let mut all = vec!["asset"];
            all.extend_from_slice(args);
            all.extend_from_slice(&["--mod", &md]);
            let (r, text) = b.run(&all);
            assert!(r.is_ok(), "{args:?}: {text}");
            text
        };
        run(&["extract", "Data/Table.bin", "UI/Plain.txt"]);
        let copy = m.join("extracted-assets/Data/Table.bin");
        assert_eq!(std::fs::read(&copy).unwrap(), table(), "decompressed, its .zs left off");
        assert_eq!(std::fs::read_to_string(m.join("extracted-assets/.gitignore")).unwrap(), super::IGNORE_ALL);
        assert!(!crate::files::shipped(&m).unwrap().iter().any(|f| f.rel.starts_with("extracted-assets")));

        // (nothing edited: no patch)
        assert!(run(&["diff"]).contains("unchanged"));
        assert!(!m.join("romfs").exists());

        let mut edited = table();
        edited[4000..4004].copy_from_slice(b"MOD!");
        std::fs::write(&copy, &edited).unwrap();
        assert!(run(&["status"]).contains("unsaved changes"));
        assert!(run(&["diff"]).contains("written"));
        let patch = m.join("romfs/Data/Table.bin.zs.lspatch");
        assert!(std::fs::metadata(&patch).unwrap().len() < 300, "a small edit, a small patch");
        let status = run(&["status"]);
        assert!(status.contains("patch: matches your game") && status.contains("saved"), "{status}");
        assert!(run(&["diff"]).contains("unchanged"));

        // (edit: the copy made again from the game and the patch; an unsaved edit is not written over)
        std::fs::write(&copy, b"scribbled").unwrap();
        let (r, _) = b.run(&["asset", "edit", "Data/Table.bin", "--mod", &md]);
        assert!(r.is_err(), "unsaved edits are kept");
        run(&["edit", "Data/Table.bin", "--force"]);
        assert_eq!(std::fs::read(&copy).unwrap(), edited);

        // (the game's own again: the patch removed)
        std::fs::write(&copy, table()).unwrap();
        assert!(run(&["diff", "Data/Table.bin.zs"]).contains("removed"));
        assert!(!patch.exists());
    }

    /// A made-up BYML file of the game's: `{"Name": "Old", "Speed": 3}`.
    fn list() -> Vec<u8> {
        use content::byml::{Dict, Document, Node};
        let mut d = Dict::new();
        d.insert("Name", Node::String(b"Old".to_vec()));
        d.insert("Speed", Node::Int(3));
        Document { big_endian: false, version: 7, root: Some(Node::Dict(d)) }.write().unwrap()
    }

    /// `files` lists the game's paths under a prefix and `json` shows a BYML file, with no mod folder: they read
    /// the game's files only. In JSON mode what they show is in the result alone, not in the notes again.
    #[test]
    fn the_game_s_paths_and_a_byml_file_as_json_need_no_mod() {
        let (v, mut b, _m) = setup("asset-files");
        v.write("game/romfs/Data/List.byml.zs", build_assets::zs::compress(&list()));
        let (r, text) = b.run(&["asset", "files", "Data/"]);
        assert!(r.is_ok(), "{text}");
        assert!(text.contains("Data/List.byml.zs") && text.contains("Data/Table.bin.zs"), "{text}");
        assert!(!text.contains("UI/Plain.txt"), "only those under the prefix: {text}");
        let (r, text) = b.run(&["asset", "json", "Data/List.byml"]);
        assert!(r.is_ok(), "{text}");
        assert!(text.contains("\"Name\"") && text.contains("Old") && text.contains("\"Speed\""), "{text}");
        let (r, text) = b.run(&["asset", "json", "Data/Table.bin"]);
        assert!(r.is_err(), "not a BYML file: {text}");
        b.output = crate::cx::OutputMode::Json;
        let (_, text) = b.run(&["asset", "files", "Data/"]);
        assert_eq!(text.matches("Data/List.byml.zs").count(), 1, "{text}");
        let (_, text) = b.run(&["asset", "json", "Data/List.byml"]);
        assert_eq!(text.matches("Old").count(), 1, "{text}");
    }

    /// A document's JSON past the scripts' limit (256 KiB) is shown whole, at `mod data`'s.
    #[test]
    fn json_shows_a_document_past_the_scripts_limit() {
        use content::byml::{Document, Node};
        let (v, b, _m) = setup("asset-json-big");
        let big = Node::Array(vec![Node::Int(1_000_000); 60_000]);
        let doc = Document { big_endian: false, version: 7, root: Some(big) }.write().unwrap();
        v.write("game/romfs/Data/Big.byml", doc);
        let (r, text) = b.run(&["asset", "json", "Data/Big.byml"]);
        assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
        assert_eq!(text.matches("1000000").count(), 60_000, "every value");
    }

    /// A mod beside a game with [`list`] as `Data/List.byml.zs`, for the previews: `run` gives a command's outcome, its
    /// error's words (empty when done) and what it printed; `patch` writes a typed patch's file.
    struct Previews {
        v: Scratch,
        b: FakeBuilder,
        m: std::path::PathBuf,
    }

    impl Previews {
        fn new(name: &str) -> Previews {
            let (v, b, m) = setup(name);
            v.write("game/romfs/Data/List.byml.zs", build_assets::zs::compress(&list()));
            Previews { v, b, m }
        }
        fn run(&self, args: &[&str]) -> (bool, String, String) {
            let md = self.m.to_string_lossy().into_owned();
            let mut all = vec!["asset"];
            all.extend_from_slice(args);
            all.extend_from_slice(&["--mod", &md]);
            let (r, text) = self.b.run(&all);
            (r.is_ok(), r.err().map(|e| e.to_string()).unwrap_or_default(), text)
        }
        fn ok(&self, args: &[&str]) -> String {
            let (ok, why, text) = self.run(args);
            assert!(ok, "{args:?}: {why}\n{text}");
            text
        }
        fn refused(&self, args: &[&str]) -> String {
            let (ok, why, text) = self.run(args);
            assert!(!ok, "{args:?} is refused: {text}");
            why
        }
        fn patch(&self, name: &str, ops: &str) -> String {
            let p = self.v.path().join(name);
            std::fs::write(&p, format!(r#"{{"target": "Data/List.byml.zs", {ops}}}"#)).unwrap();
            p.to_string_lossy().into_owned()
        }
        fn preview(&self) -> std::path::PathBuf {
            self.m.join("extracted-assets/.preview/Data/List.byml")
        }
        fn json(path: &std::path::Path) -> serde_json::Value {
            serde_json::from_str(&content::read::doc_json(&std::fs::read(path).unwrap()).unwrap()).unwrap()
        }
    }

    /// `extract --patch` writes the file with the typed patches' ops applied. An op that is not applied, or a
    /// `"where"` that matches nothing (no failure to the game, which logs it, but a mistyped selector here), is an
    /// error naming it, and nothing is written.
    #[test]
    fn a_preview_is_written_only_when_every_op_applies() {
        let p = Previews::new("asset-typed");
        let good = p.patch("good.json", r#""ops": [{"op": "set", "path": "Name", "value": "New"}]"#);
        let bad = p.patch(
            "bad.json",
            r#""ops": [{"op": "set", "path": "Speed", "value": 5}, {"op": "remove", "path": "Missing"}]"#,
        );
        let nowhere = p.patch(
            "nowhere.json",
            r#""placements": [{"op": "set", "where": {"actor": "Obj_Nope*"}, "path": "Gyaml", "value": "X"}]"#,
        );
        let why = p.refused(&["extract", "Data/List.byml", "--patch", &good, "--patch", &bad]);
        assert!(why.contains("bad.json: op 2 not applied"), "{why}");
        let why = p.refused(&["extract", "Data/List.byml", "--patch", &nowhere]);
        assert!(why.contains("nowhere.json: op 1 matched nothing"), "{why}");
        assert!(!p.preview().exists(), "nothing that only some of the ops made");

        p.ok(&["extract", "Data/List.byml", "--patch", &good]);
        assert_eq!(Previews::json(&p.preview()), serde_json::json!({"Name": "New", "Speed": 3}));
    }

    /// What a preview does not take is refused: `--patch` on another subcommand (before a patch file is read), more
    /// than one path (a later one's failure would leave the earlier ones written), a patch that is not applied to BYML,
    /// and a file that is not BYML.
    #[test]
    fn a_preview_is_of_one_byml_file_and_extract_s_alone() {
        let p = Previews::new("asset-typed-refused");
        for sub in [&["files"][..], &["json", "Data/List.byml"], &["diff"], &["edit", "Data/List.byml"]] {
            let mut all = sub.to_vec();
            all.extend_from_slice(&["--patch", "no-such.json"]);
            let why = p.refused(&all);
            assert!(why.contains("--patch is extract's"), "{sub:?}: {why}");
        }
        let good = p.patch("good.json", r#""ops": [{"op": "set", "path": "Name", "value": "New"}]"#);
        let why = p.refused(&["extract", "Data/List.byml", "UI/Plain.txt", "--patch", &good]);
        assert!(why.contains("one path"), "{why}");
        let flow = p.patch("flow.json", r#""flow": [{"op": "params", "event": "Event1", "set": {"Count": 2}}]"#);
        let why = p.refused(&["extract", "Data/List.byml", "--patch", &flow]);
        assert!(why.contains("flow.json") && why.contains("an event flow, not a BYML file"), "{why}");
        let why = p.refused(&["extract", "UI/Plain.txt", "--patch", &good]);
        assert!(why.contains("UI/Plain.txt: not a BYML file"), "{why}");
        assert!(!p.m.join("extracted-assets/.preview").exists(), "nothing written");
    }

    /// #4505 review 8672: a preview is apart from the copy being edited. Previewed again it is written over, made from
    /// the same file each time (a relative op is not applied on the last preview); the modder's copy and its unsaved
    /// edits are left as they are; and `diff` and `status` never take it for one, so its changes, which the game makes
    /// itself from the typed patch, are in no asset patch.
    #[test]
    fn a_preview_is_made_again_and_never_saved_as_an_asset_patch() {
        let p = Previews::new("asset-preview");
        let add = p.patch("add.json", r#""ops": [{"op": "set", "path": "Speed", "value": {"$add": 1}}]"#);
        for _ in 0..2 {
            p.ok(&["extract", "Data/List.byml", "--patch", &add]);
            assert_eq!(Previews::json(&p.preview())["Speed"], 4, "added once");
        }
        let text = p.ok(&["diff"]) + &p.ok(&["status"]);
        assert!(text.contains("nothing to do") && !text.contains("List"), "{text}");
        assert!(!p.m.join("romfs").exists(), "no asset patch");

        // (beside a copy with unsaved edits)
        p.ok(&["extract", "Data/List.byml"]);
        let copy = p.m.join("extracted-assets/Data/List.byml");
        let mut doc = content::byml::Document::read(&std::fs::read(&copy).unwrap()).unwrap();
        doc.root.as_mut().unwrap().as_dict_mut().unwrap().set("Name", content::byml::Node::String(b"Mine".to_vec()));
        let edited = doc.write().unwrap();
        assert_ne!(edited, list(), "an edit to keep");
        std::fs::write(&copy, &edited).unwrap();
        p.ok(&["extract", "Data/List.byml", "--patch", &add]);
        assert_eq!(std::fs::read(&copy).unwrap(), edited, "the copy as it was");
        p.ok(&["diff"]);
        // (the edits saved: the next preview starts from them, and the patch holds them alone)
        p.ok(&["extract", "Data/List.byml", "--patch", &add]);
        assert_eq!(Previews::json(&p.preview()), serde_json::json!({"Name": "Mine", "Speed": 4}));
        p.ok(&["edit", "Data/List.byml", "--force"]);
        assert_eq!(std::fs::read(&copy).unwrap(), edited, "the asset patch holds the edits, not the preview's");
    }

    /// With `--force`, a preview over an asset patch made from another version of the game's file says it left that
    /// patch out; without, it is refused.
    #[test]
    fn a_preview_says_when_the_mod_s_asset_patch_is_left_out() {
        let p = Previews::new("asset-preview-stale");
        p.ok(&["extract", "Data/List.byml"]);
        let doc = |name: &str, speed: i32| {
            use content::byml::{Dict, Document, Node};
            let mut d = Dict::new();
            d.insert("Name", Node::String(name.as_bytes().to_vec()));
            d.insert("Speed", Node::Int(speed));
            Document { big_endian: false, version: 7, root: Some(Node::Dict(d)) }.write().unwrap()
        };
        std::fs::write(p.m.join("extracted-assets/Data/List.byml"), doc("Mine", 3)).unwrap();
        p.ok(&["diff"]);
        p.v.write("game/romfs/Data/List.byml.zs", build_assets::zs::compress(&doc("Updated", 7)));
        let add = p.patch("add.json", r#""ops": [{"op": "set", "path": "Speed", "value": {"$add": 1}}]"#);
        assert!(p.refused(&["extract", "Data/List.byml", "--patch", &add]).contains("another version"));
        let text = p.ok(&["extract", "Data/List.byml", "--patch", &add, "--force"]);
        assert!(text.contains("another version") && text.contains("left out"), "{text}");
        assert_eq!(Previews::json(&p.preview()), serde_json::json!({"Name": "Updated", "Speed": 8}));
    }

    #[test]
    fn a_whole_file_becomes_a_patch_and_a_game_update_is_seen() {
        let (v, b, m) = setup("asset-to-patch");
        let md = m.to_string_lossy().into_owned();
        let mut edited = table();
        edited[10] = 0;
        v.write("mod/romfs/Data/Table.bin.zs", build_assets::zs::compress(&edited));
        let (r, text) = b.run(&["asset", "status", "--mod", &md]);
        assert!(r.is_ok() && text.contains("whole game file"), "{text}");
        let (r, text) = b.run(&["asset", "to-patch", "romfs/Data/Table.bin.zs", "--mod", &md]);
        assert!(r.is_ok(), "{text}");
        assert!(!m.join("romfs/Data/Table.bin.zs").exists());
        // (extract starts from the mod's changes)
        let (r, _) = b.run(&["asset", "extract", "Data/Table.bin", "--mod", &md]);
        assert!(r.is_ok());
        assert_eq!(std::fs::read(m.join("extracted-assets/Data/Table.bin")).unwrap(), edited);
        // (the game updated: the patch's original is not this game's file)
        let mut updated = table();
        updated[50_000] ^= 1;
        v.write("game/romfs/Data/Table.bin.zs", build_assets::zs::compress(&updated));
        let (r, text) = b.run(&["asset", "status", "--mod", &md]);
        assert!(r.is_ok() && text.contains("another version"), "{text}");
        // (extract --force: this game's file to edit again, the old patch kept)
        let (r, text) = b.run(&["asset", "extract", "Data/Table.bin", "--force", "--mod", &md]);
        assert!(r.is_ok() && text.contains("another version"), "{text}");
        assert_eq!(std::fs::read(m.join("extracted-assets/Data/Table.bin")).unwrap(), updated);
        assert!(m.join("romfs/Data/Table.bin.zs.lspatch").is_file());
        let (r, text) = b.run(&["asset", "edit", "Data/Table.bin", "--mod", &md]);
        assert!(r.is_err_and(|e| e.to_string().contains("another version")), "{text}");
        // (a damaged patch is an error, --force or not: never the game's file in its place)
        let p = m.join("romfs/Data/Table.bin.zs.lspatch");
        let mut bad = std::fs::read(&p).unwrap();
        bad[8] = 9;
        std::fs::write(&p, &bad).unwrap();
        let (r, _) = b.run(&["asset", "extract", "Data/Table.bin", "--force", "--mod", &md]);
        assert!(r.is_err_and(|e| !e.to_string().contains("another version")));
        // (paths that are not the game's)
        assert!(b.run(&["asset", "extract", "../x", "--mod", &md]).0.is_err());
        assert!(b.run(&["asset", "extract", "No/Such.bin", "--mod", &md]).0.is_err());
    }

    /// A mod whose files are made from several of the game's: `Data/Table.bin.zs` and `UI/Plain.txt`.
    struct Several(Previews);

    impl Several {
        fn new(name: &str) -> Several {
            Several(Previews::new(name))
        }
        fn copy(&self, rel: &str, data: &[u8]) {
            self.0.v.write(&format!("mod/extracted-assets/{rel}"), data);
        }
        fn copied(&self, rel: &str) -> Vec<u8> {
            std::fs::read(self.0.m.join("extracted-assets").join(rel)).unwrap()
        }
        fn head(&self, rel: &str) -> content::binpatch::Head {
            let p = std::fs::read(self.0.m.join("romfs").join(format!("{rel}.lspatch"))).unwrap();
            content::binpatch::head(&p).unwrap()
        }
        fn status(&self, path: &str) -> String {
            let text = self.0.ok(&["status"]);
            text.lines().find(|l| l.contains(path)).unwrap_or_else(|| panic!("{path}: {text}")).to_owned()
        }
    }

    #[test]
    fn a_new_file_is_made_from_several_and_another_from_it() {
        let s = Several::new("asset-from");
        let first = [&table()[..40_000], b"plain game text", b"mine"].concat();
        s.copy("Data/New.bin", &first);
        // (a plain diff says how, and does the rest)
        s.copy("UI/Plain.txt", b"plain game text, edited");
        let (ok, why, text) = s.0.run(&["diff"]);
        assert!(!ok && why.contains("1 of the files not saved") && text.contains("--from <game path>"), "{why} {text}");
        assert!(s.0.m.join("romfs/UI/Plain.txt.lspatch").exists());

        let text = s.0.ok(&["diff", "Data/New.bin.zs", "--from", "Data/Table.bin", "--from", "UI/Plain.txt"]);
        assert!(text.contains("romfs/Data/New.bin.zs.lspatch: written"), "{text}");
        let h = s.head("Data/New.bin.zs");
        assert_eq!(
            h.sources.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(),
            ["Data/Table.bin.zs", "UI/Plain.txt"]
        );
        assert!(s.status("New.bin.zs.lspatch").contains("matches your game (made from the game's Data/Table.bin.zs, "));
        assert!(s.status("extracted-assets/Data/New.bin").contains(": saved"));

        // (another from it; then the copies again, by the patches alone)
        let second = [b"second", &first[..]].concat();
        s.copy("Data/Next.bin", &second);
        s.0.ok(&["diff", "Data/Next.bin", "--from", "mine:Data/New.bin"]);
        std::fs::remove_dir_all(s.0.m.join("extracted-assets")).unwrap();
        s.0.ok(&["extract", "Data/New.bin", "Data/Next.bin"]);
        assert_eq!((s.copied("Data/New.bin"), s.copied("Data/Next.bin")), (first.clone(), second.clone()));
        assert!(!s.0.ok(&["diff"]).contains("written"), "nothing edited");

        // (the first edited: the second's file is as it was, made from the new one)
        let mut edited = first.clone();
        edited[7] = b'!';
        s.copy("Data/New.bin", &edited);
        let text = s.0.ok(&["diff", "Data/New.bin"]);
        assert!(text.contains("Next.bin.lspatch: remade") && text.contains("without the new edit"), "{text}");
        assert!(s.status("Next.bin.lspatch").contains("matches your game"));
        s.0.ok(&["extract", "Data/Next.bin"]);
        assert_eq!(s.copied("Data/Next.bin"), second);
        // (both edited, and saved at once)
        edited[8] = b'?';
        let next = [b"both", &edited[..]].concat();
        s.copy("Data/New.bin", &edited);
        s.copy("Data/Next.bin", &next);
        s.0.ok(&["diff"]);
        s.0.ok(&["edit", "Data/New.bin", "Data/Next.bin", "--force"]);
        assert_eq!((s.copied("Data/New.bin"), s.copied("Data/Next.bin")), (edited.clone(), next));

        // (--from in the place of what the patch names)
        s.0.ok(&["diff", "Data/New.bin", "--from", "UI/Plain.txt"]);
        assert_eq!(s.head("Data/New.bin.zs").sources.len(), 1);
    }

    /// docs/modding/examples/made-from-two: its patches are those its README's commands make of the made-up game
    /// files here (LONGSHOT_WRITE_VECTORS=1 writes them).
    #[test]
    fn the_example_made_from_two_is_what_its_readme_says() {
        let s = Several::new("asset-example");
        let stone = "A grey stone, cold and flat, left beside the path long ago.\n";
        let moss = "Green moss, soft and damp, that grows on the north side.\n";
        s.0.v.write("game/romfs/Example/Stone.txt", stone);
        s.0.v.write("game/romfs/Example/Moss.txt", moss);
        let one = format!("{stone}{moss}");
        s.copy("Example/MossyStone.txt", one.as_bytes());
        s.copy("Example/MossyWall.txt", format!("{one}{one}{one}").as_bytes());
        let from = ["--from", "Example/Stone.txt", "--from", "Example/Moss.txt"];
        s.0.ok(&[&["diff", "Example/MossyStone.txt"][..], &from].concat());
        s.0.ok(&["diff", "Example/MossyWall.txt", "--from", "mine:Example/MossyStone.txt"]);
        let example =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/examples/made-from-two");
        for name in ["romfs/Example/MossyStone.txt.lspatch", "romfs/Example/MossyWall.txt.lspatch"] {
            let made = std::fs::read(s.0.m.join(name)).unwrap();
            if std::env::var_os("LONGSHOT_WRITE_VECTORS").is_some() {
                std::fs::create_dir_all(example.join("romfs/Example")).unwrap();
                std::fs::write(example.join(name), &made).unwrap();
            }
            assert_eq!(std::fs::read(example.join(name)).unwrap(), made, "{name}");
        }
    }

    #[test]
    fn a_game_update_of_a_source_is_named_and_no_copy_lost() {
        let s = Several::new("asset-from-update");
        let first = [&table()[..40_000], b"plain game text"].concat();
        s.copy("Data/New.bin", &first);
        s.0.ok(&["diff", "Data/New.bin", "--from", "Data/Table.bin", "--from", "UI/Plain.txt"]);
        s.copy("Data/Next.bin", &first[9..]);
        s.0.ok(&["diff", "Data/Next.bin", "--from", "mine:Data/New.bin"]);
        s.0.v.write("game/romfs/UI/Plain.txt", "plain game text, updated");
        let line = s.status("New.bin.lspatch");
        assert!(line.contains("not applied (its source 2, the game's UI/Plain.txt, is another version"), "{line}");
        assert!(s.status("Next.bin.lspatch").contains("this mod's Data/New.bin, was not made"));
        let mine = [b"edited", &first[..]].concat();
        s.copy("Data/New.bin", &mine);
        for force in [&[][..], &["--force"]] {
            let why = s.0.refused(&[&["extract", "Data/New.bin"], force].concat());
            assert!(why.contains("UI/Plain.txt, is another version"), "{why}");
        }
        assert_eq!(s.copied("Data/New.bin"), mine, "the copy is left as it is");
        // (saved again from the files as they are)
        s.copy("Data/New.bin", &first);
        let text = s.0.ok(&["diff", "Data/New.bin"]);
        assert!(text.contains("made from the UI/Plain.txt there is now, its content as before"), "{text}");
        assert!(s.status("Next.bin.lspatch").contains("matches your game"), "the same file as it names");

        // (saved as another file: what is made from it was not applied before, is said, and is saved next)
        s.0.v.write("game/romfs/UI/Plain.txt", "plain game text, updated again");
        s.copy("Data/New.bin", &mine);
        let text = s.0.ok(&["diff", "Data/New.bin"]);
        assert!(text.contains("New.bin.lspatch: written") && text.contains("Next.bin.lspatch: left"), "{text}");
        assert!(text.contains("was not applied before this either"), "{text}");
        assert!(s.status("New.bin.lspatch").contains("matches your game"));
        assert!(s.0.ok(&["diff", "Data/Next.bin"]).contains("written"));
        assert!(s.status("Next.bin.lspatch").contains("matches your game"));
    }

    /// A patch of new file `rel` made from files of the mod's own, put in the mod as another tool would.
    fn from_mine(s: &Several, rel: &str, of: &[(&str, &[u8])], result: &[u8]) {
        let of: Vec<Given<'_>> = of.iter().map(|&(path, data)| Given { kind: Kind::Mine, path, data }).collect();
        s.0.v.write(&format!("mod/romfs/{rel}.lspatch"), binpatch::make_from(&of, result).unwrap());
    }

    #[test]
    fn files_written_together_are_all_ready_before_one_is_moved() {
        let s = Scratch::new("asset-write-all");
        let p = |n: &str| s.path().join(n);
        s.write("one", "old");
        s.write("folder/in/it", "");
        let names = || {
            let mut n: Vec<_> = std::fs::read_dir(s.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
            n.sort();
            n
        };
        let before = names();
        // (one that cannot be made: none is written)
        let long = "n".repeat(250);
        assert!(super::write_all(&[(p("one"), b"new"), (p(&long), b"x")]).is_err());
        assert_eq!((std::fs::read(p("one")).unwrap(), names()), (b"old".to_vec(), before.clone()));
        // (one that cannot be moved, onto a folder, last or not: those before it are as they were, one that is new
        // gone again, and nothing is left beside)
        // (nor where the file system makes no links)
        let no_link = |_: &std::path::Path, _: &std::path::Path| Err(std::io::ErrorKind::Unsupported.into());
        for files in [&["one", "new", "folder"][..], &["one", "folder", "two"]] {
            let files: Vec<_> = files.iter().map(|n| (p(n), &b"new"[..])).collect();
            for done in [super::write_all(&files), super::write_all_with(&files, no_link, |a, b| std::fs::rename(a, b))]
            {
                assert!(done.is_err());
                assert_eq!((std::fs::read(p("one")).unwrap(), names()), (b"old".to_vec(), before.clone()));
            }
        }
        // (one that cannot be put back either: the error names it and where its old one is)
        let moves = std::cell::Cell::new(0);
        let rename = |a: &std::path::Path, b: &std::path::Path| {
            moves.set(moves.get() + 1);
            if moves.get() == 1 { std::fs::rename(a, b) } else { Err(std::io::Error::other("in use")) }
        };
        let why =
            super::write_all_with(&[(p("one"), b"new"), (p("two"), b"x")], |a, b| std::fs::hard_link(a, b), rename)
                .unwrap_err()
                .to_string();
        let kept = names().into_iter().find(|n| !before.contains(n)).unwrap().into_string().unwrap();
        assert!(why.contains("in use") && why.contains(&kept), "{why}");
        assert_eq!(
            (std::fs::read(p("one")).unwrap(), std::fs::read(p(&kept)).unwrap()),
            (b"new".to_vec(), b"old".to_vec())
        );
        assert_eq!(names().len(), before.len() + 1);
        super::write_all(&[(p("one"), b"1"), (p("deep/er/two"), b"2")]).unwrap();
        assert_eq!(std::fs::read(p("deep/er/two")).unwrap(), b"2");
    }

    #[test]
    fn a_save_that_cannot_write_all_writes_none() {
        let s = Several::new("asset-from-half");
        let (a, z, zz) = (&b"a file of its own"[..], &b"one made from it"[..], &b"one made from both"[..]);
        s.copy("Data/A.bin", a);
        s.0.ok(&["diff", "Data/A.bin", "--from", "UI/Plain.txt"]);
        from_mine(&s, "Data/Z.bin", &[("Data/A.bin", a)], z);
        from_mine(&s, "Data/Zz.bin", &[("Data/A.bin", a), ("Data/Z.bin", z)], zz);
        // (a name so long that the file written beside it first cannot be made)
        let long = format!("Data/{}.bin", "n".repeat(225));
        from_mine(&s, &long, &[("Data/A.bin", a)], b"never written");
        let before = s.head("Data/A.bin");
        s.copy("Data/A.bin", b"a file of its own, edited");
        s.0.refused(&["diff", "Data/A.bin"]);
        assert_eq!(s.head("Data/A.bin"), before);
        assert!(s.status("Data/Z.bin.lspatch").contains("matches your game"));
        std::fs::remove_file(s.0.m.join(format!("romfs/{long}.lspatch"))).unwrap();
        s.0.ok(&["diff", "Data/A.bin"]);
        for rel in ["Data/A.bin", "Data/Z.bin", "Data/Zz.bin"] {
            let line = s.status(&format!("{rel}.lspatch"));
            assert!(line.contains("matches your game"), "{line}");
        }
        s.0.ok(&["extract", "Data/Zz.bin"]);
        assert_eq!(s.copied("Data/Zz.bin"), zz);
    }

    /// The file's own patch held open by another program as the last is moved, which Windows then refuses: the patch
    /// made from it is the old one again, and a save of another edit goes on from there.
    #[cfg(windows)]
    #[test]
    fn a_save_whose_last_patch_is_in_use_puts_the_others_back() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let s = Several::new("asset-from-in-use");
        s.copy("Data/A.bin", b"a file of its own");
        s.0.ok(&["diff", "Data/A.bin", "--from", "UI/Plain.txt"]);
        s.copy("Data/B.bin", b"one made from it");
        s.0.ok(&["diff", "Data/B.bin", "--from", "mine:Data/A.bin"]);
        let before = (s.head("Data/A.bin"), s.head("Data/B.bin"));
        s.copy("Data/A.bin", b"a file of its own, edited");
        // (read and write shared, not a delete: FILE_SHARE_READ | FILE_SHARE_WRITE)
        let open = std::fs::OpenOptions::new().read(true).share_mode(3).open(s.0.m.join("romfs/Data/A.bin.lspatch"));
        s.0.refused(&["diff", "Data/A.bin"]);
        drop(open.unwrap());
        assert_eq!((s.head("Data/A.bin"), s.head("Data/B.bin")), before);
        assert_eq!(std::fs::read_dir(s.0.m.join("romfs/Data")).unwrap().count(), 2, "nothing left beside");
        s.copy("Data/A.bin", b"a file of its own, edited another way");
        assert!(s.0.ok(&["diff", "Data/A.bin"]).contains("B.bin.lspatch: remade"));
        s.0.ok(&["extract", "Data/B.bin"]);
        assert_eq!(s.copied("Data/B.bin"), b"one made from it");
    }

    #[test]
    fn two_files_with_one_copy_to_edit_are_refused() {
        // (a new file beside the game's of the same path but for the .zs, in any case)
        let s = Several::new("asset-from-twin");
        for new in ["UI/Plain.txt.zs", "ui/plain.TXT.zs"] {
            s.copy("UI/Plain.txt", b"a new file");
            let why = s.0.refused(&["diff", new, "--from", "Data/Table.bin"]);
            assert!(why.contains("UI/Plain.txt ") && why.contains("extracted-assets/"), "{why}");
            assert!(why.ends_with("another name"), "no patch there to name: {why}");
        }
        assert!(!s.0.m.join("romfs").exists(), "nothing written");
        // (one there by another tool, and the other way round: neither is saved as the other)
        for (new, game) in [("UI/Plain.txt.zs", "UI/Plain.txt"), ("Data/Table.bin", "Data/Table.bin.zs")] {
            let s = Several::new("asset-from-twin-there");
            let plain = new.strip_suffix(".zs").unwrap_or(new);
            let of = [Given { kind: Kind::Game, path: "UI/Plain.txt", data: b"plain game text" }];
            let patch = binpatch::make_from(&of, b"a new file").unwrap();
            s.0.v.write(&format!("mod/romfs/{new}.lspatch"), &patch);
            s.0.refused(&["extract", new]);
            s.0.refused(&["extract", game]);
            s.copy(plain, b"a new file, edited");
            let (ok, _, text) = s.0.run(&["diff"]);
            assert!(!ok && text.contains(new) && text.contains(game) && text.contains(": failed"), "{text}");
            assert!(text.contains(&format!("remove its patch, romfs/{new}.lspatch")), "{text}");
            assert!(s.status(&format!("extracted-assets/{plain}")).contains("one of two files"));
            let files = s.0.m.join("romfs").join(new);
            assert_eq!(std::fs::read_dir(files.parent().unwrap()).unwrap().count(), 1, "no patch of the other");
            assert_eq!(std::fs::read(s.0.m.join(format!("romfs/{new}.lspatch"))).unwrap(), patch);
        }
        // (two new ones)
        s.copy("Data/N.bin", b"new");
        s.0.ok(&["diff", "Data/N.bin", "--from", "UI/Plain.txt"]);
        s.0.refused(&["diff", "Data/N.bin.zs", "--from", "UI/Plain.txt"]);
        assert!(s.0.ok(&["diff", "Data/N.bin"]).contains("unchanged"));
    }

    /// A copy leaves one `.zs` off, so a path with two shares none, and its copy is told from the path with one's.
    #[test]
    fn a_path_with_two_zs_has_a_copy_of_its_own() {
        let s = Several::new("asset-from-two-zs");
        s.copy("Data/Table.bin.zs", b"a new file");
        let text = s.0.ok(&["diff", "Data/Table.bin.zs.zs", "--from", "UI/Plain.txt"]);
        assert!(text.contains("romfs/Data/Table.bin.zs.zs.lspatch: written"), "{text}");
        s.0.ok(&["extract", "Data/Table.bin.zs", "Data/Table.bin.zs.zs"]);
        assert_eq!((s.copied("Data/Table.bin"), s.copied("Data/Table.bin.zs")), (table(), b"a new file".to_vec()));
        // (both edited, and saved at once: each as its own)
        let mut edited = table();
        edited[0] = b'!';
        s.copy("Data/Table.bin", &edited);
        s.copy("Data/Table.bin.zs", b"a new file, half edited");
        assert!(s.status("extracted-assets/Data/Table.bin.zs:").contains("unsaved"));
        let text = s.0.ok(&["diff"]);
        assert!(
            text.contains("Table.bin.zs.lspatch: written") && text.contains("Table.bin.zs.zs.lspatch: written"),
            "{text}"
        );
        assert!(s.status("extracted-assets/Data/Table.bin.zs:").contains(": saved"));
        // (the copy's own path given, and the path in the RomFS)
        s.copy("Data/Table.bin.zs", b"a new file, edited");
        let text = s.0.ok(&["diff", "extracted-assets/Data/Table.bin.zs"]);
        assert!(text.contains("Table.bin.zs.zs.lspatch: written"), "{text}");
        assert!(s.0.ok(&["diff", "Data/Table.bin.zs"]).contains("Table.bin.zs.lspatch: unchanged"));
        std::fs::remove_dir_all(s.0.m.join("extracted-assets")).unwrap();
        s.0.ok(&["extract", "Data/Table.bin.zs", "Data/Table.bin.zs.zs"]);
        assert_eq!(
            (s.copied("Data/Table.bin"), s.copied("Data/Table.bin.zs")),
            (edited, b"a new file, edited".to_vec())
        );
        // (one that is no file's copy, such as a game file put there as it is: said, never taken for the game's)
        s.copy("Data/Raw.bin.zs", b"x");
        s.copy("UI/Plain.txt.zs", b"x");
        assert!(s.status("extracted-assets/UI/Plain.txt.zs:").contains("no game file"));
        assert!(
            s.status("extracted-assets/Data/Raw.bin.zs:").contains("put it there as extracted-assets/Data/Raw.bin,")
        );
        let (ok, _, text) = s.0.run(&["diff"]);
        assert!(!ok && text.contains("put it there as extracted-assets/UI/Plain.txt,"), "{text}");
        assert!(!s.0.m.join("romfs/UI").exists());
    }

    #[test]
    fn an_unchanged_patch_is_left_where_the_file_is_shipped_whole_too() {
        let s = Several::new("asset-from-whole");
        s.copy("UI/Plain.txt", b"plain edited text");
        s.copy("Data/A.bin", b"a file of its own");
        s.0.ok(&["diff", "UI/Plain.txt"]);
        s.0.ok(&["diff", "Data/A.bin", "--from", "Data/Table.bin"]);
        s.0.v.write("mod/romfs/UI/Plain.txt", "shipped whole");
        s.0.v.write("mod/romfs/Data/A.bin", "shipped whole");
        for rel in ["UI/Plain.txt", "Data/A.bin"] {
            let text = s.0.ok(&["diff", rel]);
            assert!(text.contains("lspatch: unchanged") && text.contains("ships the whole file too"), "{text}");
        }
    }

    #[test]
    fn what_a_patch_makes_is_kept_though_a_whole_file_hides_what_it_is_made_from() {
        let s = Several::new("asset-from-hidden");
        s.copy("UI/Plain.txt", b"plain edited text");
        s.0.ok(&["diff", "UI/Plain.txt"]);
        s.copy("Data/A.bin", b"a file of its own");
        s.0.ok(&["diff", "Data/A.bin", "--from", "mine:UI/Plain.txt"]);
        s.copy("Data/B.bin", b"another, from that one and the first");
        s.0.ok(&["diff", "Data/B.bin", "--from", "mine:Data/A.bin", "--from", "mine:UI/Plain.txt"]);
        // (the first, and one between, shipped whole)
        s.0.v.write("mod/romfs/UI/Plain.txt", "shipped whole");
        s.0.v.write("mod/romfs/Data/A.bin", "shipped whole");
        s.copy("UI/Plain.txt", b"plain text, edited again");
        let text = s.0.ok(&["diff", "UI/Plain.txt"]);
        assert!(text.contains("A.bin.lspatch: remade") && text.contains("B.bin.lspatch: remade"), "{text}");
        std::fs::remove_file(s.0.m.join("romfs/UI/Plain.txt")).unwrap();
        std::fs::remove_file(s.0.m.join("romfs/Data/A.bin")).unwrap();
        std::fs::remove_dir_all(s.0.m.join("extracted-assets")).unwrap();
        s.0.ok(&["extract", "UI/Plain.txt", "Data/A.bin", "Data/B.bin"]);
        assert_eq!(s.copied("UI/Plain.txt"), b"plain text, edited again");
        assert_eq!(s.copied("Data/A.bin"), b"a file of its own");
        assert_eq!(s.copied("Data/B.bin"), b"another, from that one and the first");
    }

    #[test]
    fn a_whole_file_another_patch_is_made_from_is_no_patch_until_that_one_can_be() {
        let s = Several::new("asset-from-to-patch");
        s.copy("UI/Plain.txt", b"plain edited text");
        s.0.ok(&["diff", "UI/Plain.txt"]);
        s.copy("Data/A.bin", b"a file of its own");
        s.0.ok(&["diff", "Data/A.bin", "--from", "mine:UI/Plain.txt"]);
        s.0.v.write("mod/romfs/UI/Plain.txt", "shipped whole");
        let before = s.head("UI/Plain.txt");
        let why = s.0.refused(&["to-patch", "UI/Plain.txt"]);
        assert!(why.contains("romfs/Data/A.bin.lspatch is made from the mod's UI/Plain.txt as it was"), "{why}");
        assert_eq!(s.head("UI/Plain.txt"), before);
        // (as it says)
        let whole = s.0.m.join("romfs/UI/Plain.txt");
        s.0.ok(&["extract", "UI/Plain.txt", "--force"]);
        std::fs::remove_file(&whole).unwrap();
        let text = s.0.ok(&["diff", "UI/Plain.txt"]);
        assert!(text.contains("A.bin.lspatch: remade"), "{text}");
        assert!(s.status("A.bin.lspatch").contains("matches your game"));
        // (the same file, whole: nothing made from it is lost)
        s.0.v.write("mod/romfs/UI/Plain.txt", "shipped whole");
        s.0.ok(&["to-patch", "UI/Plain.txt"]);
        assert!(!whole.exists() && s.status("A.bin.lspatch").contains("matches your game"));
    }

    #[test]
    fn a_patch_the_game_would_refuse_is_not_written() {
        let s = Several::new("asset-from-refused");
        s.copy("Data/A.bin", b"a file of its own");
        s.0.ok(&["diff", "Data/A.bin", "--from", "UI/Plain.txt"]);
        s.copy("Data/B.bin", b"another file of its own");
        s.0.ok(&["diff", "Data/B.bin", "--from", "mine:Data/A.bin"]);
        let before = s.head("Data/A.bin");
        let why = s.0.refused(&["diff", "Data/A.bin", "--from", "mine:Data/B.bin"]);
        assert!(why.contains("not saved") && why.contains("in turn"), "{why}");
        assert_eq!(s.head("Data/A.bin"), before);
        assert!(
            s.0.refused(&["diff", "Data/A.bin", "--from", "mine:Data/C.bin"]).contains("no asset patch of Data/C.bin")
        );
        assert!(s.0.refused(&["diff", "Data/A.bin", "--from", "Data/C.bin"]).contains("the game has no such file"));
        let twice = ["diff", "Data/A.bin", "--from", "UI/Plain.txt", "--from", "UI/Plain.txt"];
        let why = s.0.refused(&twice);
        assert!(why.contains("is given twice to make it from") && !why.contains("damaged"), "{why}");
        assert!(s.0.refused(&["diff", "--from", "UI/Plain.txt"]).contains("of one path"));
        assert!(s.0.refused(&["extract", "Data/A.bin", "--from", "UI/Plain.txt"]).contains("diff's"));
        s.copy("Data/CON/x.bin", b"no");
        assert!(
            s.0.refused(&["diff", "Data/CON/x.bin", "--from", "UI/Plain.txt"]).contains("no name every system holds")
        );

        // (a patch of the game's file is kept while another names what it makes)
        s.copy("UI/Plain.txt", b"plain edited text");
        s.0.ok(&["diff", "UI/Plain.txt"]);
        s.0.ok(&["diff", "Data/A.bin", "--from", "mine:UI/Plain.txt"]);
        s.copy("UI/Plain.txt", b"plain game text");
        assert!(s.0.refused(&["diff", "UI/Plain.txt"]).contains("romfs/Data/A.bin.lspatch names it"));
        assert_eq!(s.head("UI/Plain.txt").version, content::binpatch::VERSION, "every Longshot reads it");
        s.0.ok(&["diff", "Data/A.bin", "--from", "UI/Plain.txt"]);
        assert!(s.0.ok(&["diff", "UI/Plain.txt"]).contains("removed"));
    }

    #[test]
    fn whole_files_win_suffixes_in_any_case_and_the_ignore_file_is_kept() {
        let (v, b, m) = setup("asset-rules");
        let md = m.to_string_lossy().into_owned();
        let mut edited = table();
        edited[0] = b'X';
        let patch = content::binpatch::make(&table(), &edited).unwrap();
        v.write("mod/romfs/Data/Table.bin.zs.LSPATCH", &patch);
        // (the upper-case patch is the mod's: status lists it, diff writes over it, never a second one)
        let (r, text) = b.run(&["asset", "status", "--mod", &md]);
        assert!(r.is_ok() && text.contains("Table.bin.zs.LSPATCH: patch: matches your game"), "{text}");
        let gi = b"keep\xff\n!extracted-assets/\n".to_vec();
        std::fs::write(m.join(".gitignore"), &gi).unwrap();
        assert!(b.run(&["asset", "extract", "Data/Table.bin", "--mod", &md]).0.is_ok());
        assert_eq!(std::fs::read(m.join("extracted-assets/Data/Table.bin")).unwrap(), edited);
        assert_eq!(std::fs::read(m.join(".gitignore")).unwrap(), gi, "the mod's own never rewritten");
        let mut again = edited.clone();
        again[1] = b'Y';
        std::fs::write(m.join("extracted-assets/Data/Table.bin"), &again).unwrap();
        assert!(b.run(&["asset", "diff", "--mod", &md]).0.is_ok());
        let names: Vec<String> = std::fs::read_dir(m.join("romfs/Data"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Table.bin.zs.LSPATCH"]);
        // (a whole copy in romfslite/ is what the game serves over the patch: extract gives it, to-patch takes it)
        let whole = table().iter().map(|c| c ^ 1).collect::<Vec<_>>();
        v.write("mod/romfslite/Data/Table.bin.zs", build_assets::zs::compress(&whole));
        let (r, _) = b.run(&["asset", "extract", "Data/Table.bin", "--force", "--mod", &md]);
        assert!(r.is_ok());
        assert_eq!(std::fs::read(m.join("extracted-assets/Data/Table.bin")).unwrap(), whole);
        assert!(b.run(&["asset", "to-patch", "Data/Table.bin", "--mod", &md]).0.is_ok());
        assert!(!m.join("romfslite/Data/Table.bin.zs").exists());
        // (git itself, where it is installed: the folder's own `*` wins over the mod's negation)
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&m).output();
        if git(&["init", "-q"]).is_ok_and(|o| o.status.success()) {
            let ignored = git(&["check-ignore", "-q", "extracted-assets/Data/Table.bin"]).unwrap();
            assert!(ignored.status.success(), "git ignores the copies");
        }
    }

    #[test]
    fn a_manifestless_romfslite_mod_and_its_patch_and_a_nested_ignore_file() {
        let (v, b, m) = setup("asset-lite");
        std::fs::remove_file(m.join("mod.toml")).unwrap();
        let mut edited = table();
        edited[3] = b'L';
        v.write("mod/romfslite/Data/Table.bin.zs.lspatch", content::binpatch::make(&table(), &edited).unwrap());
        let md = m.to_string_lossy().into_owned();
        let (r, text) = b.run(&["asset", "status", "--mod", &md]);
        assert!(r.is_ok() && text.contains("romfslite/Data/Table.bin.zs.lspatch: patch: matches your game"), "{text}");
        // (romfslite/'s patch is the one the game applies: extract starts from it, diff writes it)
        assert!(b.run(&["asset", "extract", "Data/Table.bin", "--mod", &md]).0.is_ok());
        assert_eq!(std::fs::read(m.join("extracted-assets/Data/Table.bin")).unwrap(), edited);
        edited[4] = b'M';
        std::fs::write(m.join("extracted-assets/Data/Table.bin"), &edited).unwrap();
        assert!(b.run(&["asset", "diff", "--mod", &md]).0.is_ok());
        assert!(!m.join("romfs").exists(), "no second patch in romfs/");
        let p = std::fs::read(m.join("romfslite/Data/Table.bin.zs.lspatch")).unwrap();
        assert_eq!(content::binpatch::apply(&table(), &p).unwrap(), edited);
        // (a .gitignore inside extracted-assets/ is refused before any copy is written)
        v.write("mod/extracted-assets/UI/.gitignore", "!*\n");
        let (r, _) = b.run(&["asset", "extract", "UI/Plain.txt", "--mod", &md]);
        assert!(r.is_err());
        assert!(!m.join("extracted-assets/UI/Plain.txt").exists());
    }

    #[test]
    fn of_two_spellings_of_the_suffix_the_last_by_name_is_the_patch() {
        let (v, b, m) = setup("asset-case");
        let md = m.to_string_lossy().into_owned();
        let one = |c: u8| {
            let mut e = table();
            e[0] = c;
            content::binpatch::make(&table(), &e).unwrap()
        };
        // ("LSPATCH" sorts before "lspatch": the lower-case one is the loader's, and so this tool's)
        v.write("mod/romfs/Data/Table.bin.zs.LSPATCH", one(b'A'));
        v.write("mod/romfs/Data/Table.bin.zs.lspatch", one(b'B'));
        if std::fs::read_dir(m.join("romfs/Data")).unwrap().count() < 2 {
            return; // (a file system that folds case holds one of them)
        }
        assert!(b.run(&["asset", "extract", "Data/Table.bin", "--mod", &md]).0.is_ok());
        assert_eq!(std::fs::read(m.join("extracted-assets/Data/Table.bin")).unwrap()[0], b'B');
        let (r, text) = b.run(&["asset", "status", "--mod", &md]);
        assert!(r.is_ok(), "{text}");
        assert!(
            text.contains("Table.bin.zs.LSPATCH: patch: not served (romfs/Data/Table.bin.zs.lspatch is applied"),
            "{text}"
        );
    }

    #[test]
    fn a_file_git_tracks_in_extracted_assets_is_refused() {
        let (v, b, m) = setup("asset-tracked");
        let md = m.to_string_lossy().into_owned();
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&m).output();
        if !git(&["init", "-q"]).is_ok_and(|o| o.status.success()) {
            return; // (no git here: nothing tracks)
        }
        v.write("mod/extracted-assets/UI/Plain.txt", "committed by mistake");
        assert!(git(&["add", "-f", "extracted-assets/UI/Plain.txt"]).unwrap().status.success());
        for sub in ["extract", "edit"] {
            let (r, _) = b.run(&["asset", sub, "UI/Plain.txt", "--force", "--mod", &md]);
            assert!(r.is_err_and(|e| e.to_string().contains("git rm --cached -r extracted-assets")), "{sub}");
        }
        assert_eq!(std::fs::read(m.join("extracted-assets/UI/Plain.txt")).unwrap(), b"committed by mistake");
        assert!(git(&["rm", "-q", "--cached", "-r", "extracted-assets"]).unwrap().status.success());
        assert!(b.run(&["asset", "extract", "UI/Plain.txt", "--force", "--mod", &md]).0.is_ok());
    }

    #[test]
    fn reverting_removes_every_patch_of_the_file_and_a_broken_git_is_refused() {
        let (v, b, m) = setup("asset-revert");
        let md = m.to_string_lossy().into_owned();
        let mut e = table();
        e[0] = b'Q';
        let p = content::binpatch::make(&table(), &e).unwrap();
        v.write("mod/romfs/Data/Table.bin.zs.lspatch", &p);
        v.write("mod/romfslite/data/TABLE.bin.zs.LsPatch", &p);
        v.write("mod/extracted-assets/Data/Table.bin", table());
        // (all or none: a patch that cannot be removed leaves every one in place)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let lite = m.join("romfslite/data");
            std::fs::set_permissions(&lite, std::fs::Permissions::from_mode(0o555)).unwrap();
            // (root writes a read-only folder anyway (CI's containers): there nothing would be refused, so no run)
            let held = std::fs::write(lite.join(".probe"), b"").is_err();
            let r = if held { b.run(&["asset", "diff", "--mod", &md]).0 } else { Ok(()) };
            std::fs::set_permissions(&lite, std::fs::Permissions::from_mode(0o755)).unwrap();
            let _ = std::fs::remove_file(lite.join(".probe"));
            if r.is_err() {
                assert!(m.join("romfs/Data/Table.bin.zs.lspatch").exists(), "moved back");
                assert!(m.join("romfslite/data/TABLE.bin.zs.LsPatch").exists());
            }
        }
        let (r, text) = b.run(&["asset", "diff", "--mod", &md]);
        assert!(r.is_ok() && text.contains("romfslite/data/TABLE.bin.zs.LsPatch"), "{text}");
        assert!(!m.join("romfs/Data/Table.bin.zs.lspatch").exists());
        assert!(!m.join("romfslite/data/TABLE.bin.zs.LsPatch").exists(), "the loader's match, any case: removed too");
        // (a work tree whose index git cannot read: refused, not taken as nothing tracked)
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&m).output();
        if git(&["init", "-q"]).is_ok_and(|o| o.status.success()) {
            std::fs::write(m.join(".git/index"), b"not an index").unwrap();
            let (r, _) = b.run(&["asset", "extract", "UI/Plain.txt", "--mod", &md]);
            assert!(r.is_err_and(|e| e.to_string().contains("git ls-files failed")));
        }
    }

    #[test]
    fn a_repository_git_rejects_is_refused_not_taken_as_none() {
        let (v, b, m) = setup("asset-git-rejects");
        let md = m.to_string_lossy().into_owned();
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&m).output();
        if !git(&["init", "-q"]).is_ok_and(|o| o.status.success()) {
            return; // (no git here)
        }
        v.write("mod/extracted-assets/UI/Plain.txt", "committed by mistake");
        assert!(git(&["add", "-f", "extracted-assets/UI/Plain.txt"]).unwrap().status.success());
        // (a repository git refuses to read, as it does one of another owner: rev-parse fails in it)
        assert!(git(&["config", "core.repositoryformatversion", "99"]).unwrap().status.success());
        assert!(!git(&["rev-parse", "--is-inside-work-tree"]).unwrap().status.success());
        let (r, _) = b.run(&["asset", "extract", "UI/Plain.txt", "--force", "--mod", &md]);
        assert!(r.is_err_and(|e| e.to_string().contains("git cannot read the repository")));
        assert_eq!(std::fs::read(m.join("extracted-assets/UI/Plain.txt")).unwrap(), b"committed by mistake");
    }

    #[test]
    fn reverting_never_writes_over_a_file_at_the_aside_name() {
        let (v, b, m) = setup("asset-revert-aside");
        let md = m.to_string_lossy().into_owned();
        let mut e = table();
        e[0] = b'Q';
        v.write("mod/romfs/Data/Table.bin.zs.lspatch", content::binpatch::make(&table(), &e).unwrap());
        v.write("mod/extracted-assets/Data/Table.bin", table());
        // (the names an aside takes, this one's and the one before it: the test runs in this process)
        let pid = std::process::id();
        let backups = [
            format!("romfs/Data/.Table.bin.zs.lspatch.{pid}.0.removed"),
            format!("romfs/Data/.Table.bin.zs.lspatch.{pid}.removed"),
        ]
        .map(|n| m.join(n));
        for backup in &backups {
            std::fs::write(backup, b"the author's").unwrap();
        }
        let (r, text) = b.run(&["asset", "diff", "--mod", &md]);
        assert!(r.is_ok(), "{text}");
        assert!(!m.join("romfs/Data/Table.bin.zs.lspatch").exists());
        for backup in &backups {
            assert_eq!(std::fs::read(backup).unwrap(), b"the author's");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_patch_folder_that_cannot_be_read_is_an_error_not_no_patch() {
        use std::os::unix::fs::PermissionsExt as _;
        let (v, b, m) = setup("asset-revert-unreadable");
        let md = m.to_string_lossy().into_owned();
        let mut e = table();
        e[0] = b'Q';
        let p = content::binpatch::make(&table(), &e).unwrap();
        v.write("mod/romfs/Data/Table.bin.zs.lspatch", &p);
        v.write("mod/romfslite/data/sub/x.txt", "x");
        v.write("mod/extracted-assets/Data/Table.bin", table());
        let sub = m.join("romfslite/data/sub");
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read_dir(&sub).is_ok(); // (root reads it anyway)
        let (r, _) = b.run(&["asset", "diff", "--mod", &md]);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert!(r.is_err());
            assert!(m.join("romfs/Data/Table.bin.zs.lspatch").exists(), "nothing removed");
        }
    }

    #[cfg(unix)]
    #[test]
    fn extracting_never_follows_a_link_out_of_extracted_assets() {
        let (v, b, m) = setup("asset-links");
        let md = m.to_string_lossy().into_owned();
        v.write("mod/src/Plain.txt", "the author's tracked file");
        v.write("elsewhere/keep.txt", "x");
        // (a folder inside it a link to the mod's tracked sources)
        std::fs::create_dir_all(m.join("extracted-assets")).unwrap();
        std::os::unix::fs::symlink(m.join("src"), m.join("extracted-assets/UI")).unwrap();
        let (r, _) = b.run(&["asset", "extract", "UI/Plain.txt", "--force", "--mod", &md]);
        assert!(r.is_err_and(|e| e.to_string().contains("a link")));
        assert_eq!(std::fs::read(m.join("src/Plain.txt")).unwrap(), b"the author's tracked file");
        // (extracted-assets/ itself a link)
        std::fs::remove_file(m.join("extracted-assets/UI")).unwrap();
        std::fs::remove_dir_all(m.join("extracted-assets")).unwrap();
        std::os::unix::fs::symlink(v.path().join("elsewhere"), m.join("extracted-assets")).unwrap();
        let (r, _) = b.run(&["asset", "extract", "UI/Plain.txt", "--force", "--mod", &md]);
        assert!(r.is_err_and(|e| e.to_string().contains("a link")));
        assert!(!v.path().join("elsewhere/.gitignore").exists() && !v.path().join("elsewhere/UI").exists());
    }

    #[test]
    fn moving_aside_takes_the_next_name_never_one_taken() {
        let v = Scratch::new("asset-move-aside");
        let p = v.write("d/a.lspatch", "patch");
        let pid = std::process::id();
        let taken = v.write(&format!("d/.a.lspatch.{pid}.0.removed"), "the author's");
        let to = super::move_aside(&p, "a.lspatch").unwrap();
        assert_eq!(to, v.path().join(format!("d/.a.lspatch.{pid}.1.removed")));
        assert!(!p.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"patch");
        assert_eq!(std::fs::read(&taken).unwrap(), b"the author's");
    }

    #[test]
    fn moving_aside_renames_where_the_file_system_makes_no_hard_links() {
        let v = Scratch::new("asset-move-aside-fat");
        let p = v.write("d/a.lspatch", "patch");
        let pid = std::process::id();
        let taken = v.write(&format!("d/.a.lspatch.{pid}.0.removed"), "the author's");
        let no_links = |_: &std::path::Path, _: &std::path::Path| {
            Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no hard links (FAT)"))
        };
        // (a stand-in for the no-replace rename, so the test needs no file system that has the flag)
        let no_replace = |from: &std::path::Path, to: &std::path::Path| {
            if std::fs::symlink_metadata(to).is_ok() {
                return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
            }
            std::fs::rename(from, to)
        };
        let to = super::move_aside_with(&p, "a.lspatch", no_links, no_replace).unwrap();
        assert_eq!(to, v.path().join(format!("d/.a.lspatch.{pid}.1.removed")));
        assert!(!p.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"patch");
        assert_eq!(std::fs::read(&taken).unwrap(), b"the author's");
        std::fs::rename(&to, &p).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"patch");
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn the_no_replace_rename_never_replaces_a_file() {
        let v = Scratch::new("asset-noreplace");
        let a = v.write("d/a", "a");
        let b = v.write("d/b", "the author's");
        match super::rename_noreplace(&a, &b) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) if e.raw_os_error() == Some(libc_einval()) => return, // (a file system without the flag)
            other => panic!("{other:?}"),
        }
        assert_eq!(std::fs::read(&b).unwrap(), b"the author's");
        assert_eq!(std::fs::read(&a).unwrap(), b"a");
        super::rename_noreplace(&a, &v.path().join("d/c")).unwrap();
        assert!(!a.exists());
    }

    #[cfg(unix)]
    fn libc_einval() -> i32 {
        libc::EINVAL
    }
    #[cfg(not(unix))]
    fn libc_einval() -> i32 {
        -1
    }

    #[test]
    fn without_hard_links_or_a_no_replace_rename_the_file_is_left() {
        let v = Scratch::new("asset-move-aside-none");
        let p = v.write("d/a.lspatch", "patch");
        let unsupported = |_: &std::path::Path, _: &std::path::Path| {
            Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "not here"))
        };
        assert!(super::move_aside_with(&p, "a.lspatch", unsupported, unsupported).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"patch");
        let names: Vec<_> = std::fs::read_dir(v.path().join("d")).unwrap().flatten().collect();
        assert_eq!(names.len(), 1, "no aside name made");
    }

    #[test]
    fn a_failed_revert_names_each_patch_it_could_not_put_back() {
        let (v, _, m) = setup("asset-revert-report");
        let one = v.write("mod/romfs/a.lspatch", "1");
        let two = v.write("mod/romfslite/a.lspatch", "2");
        let md = super::Mod { dir: m.clone() };
        let aside = |p: &std::path::Path, name: &str| {
            if p == two { Err(std::io::Error::other("busy")) } else { super::move_aside(p, name) }
        };
        let stuck = |_: &std::path::Path, _: &std::path::Path| Err(std::io::Error::other("taken"));
        let e = md.remove_all_with(&[one.clone(), two.clone()], aside, stuck).unwrap_err().to_string();
        assert!(e.contains("romfs/a.lspatch is left as romfs/.a.lspatch.") && e.contains("not applied"), "{e}");
        assert!(!e.contains("no patch of it was removed"), "{e}");
        // (put back: the report says none was removed, and it is so)
        std::fs::remove_dir_all(m.join("romfs")).unwrap();
        let one = v.write("mod/romfs/a.lspatch", "1");
        let e = md.remove_all(&[one.clone(), v.path().join("mod/romfslite/missing.lspatch")]).unwrap_err().to_string();
        assert!(e.contains("no patch of it was removed"), "{e}");
        assert_eq!(std::fs::read(&one).unwrap(), b"1");
    }
}
