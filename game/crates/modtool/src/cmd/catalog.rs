//! `mod catalog [folder] [--out DIR] [--game DIR] [--renderer FILE] [--actors A,B,...] [--maps M,N,...] [--all-maps]
//! [--for FILE.blend|FOLDER] [--open FILE.blend] [--blender FILE]`: the
//! game's models and textures a mod names, read from the player's own game into a local catalog for Blender: `game/models/<Actor>.glb`
//! (each shape's first LOD, its materials pointing at the textures), `game/textures/<Tex>.png`, and `index.json`.
//! Made on this PC from the player's own game: like `mod data`'s output it never goes in a mod, a package or a
//! repository. `index.json` carries [`gamedata::NOTICE`], so `mod check` and `mod pack` refuse any folder that holds
//! the catalog, and `--out` is refused inside a mod's folder. The default place is the builder's cache
//! (`<cache>/catalog/<mod id>`).
//!
//! The names are gathered from the folder's own files: every word with an underscore of its text files (`.ts`, `.js`,
//! `.json`, `.py`, `.toml`, `.md`) and of its `.glb`s' JSON that is an actor of the game's `ActorInfo` (whose model is
//! then written) or a texture of its `Tex/`. So an `actor = "<Actor>"` empty, a `look`, a `game_material(..., "<Tex>")`
//! are all found with no rule per key. `--actors` adds names (an actor without an underscore among them). `--maps` adds whole game maps (`KakarikoVillage_Child`:
//! its `Banc/<folder>/<map>_Static` and `_Dynamic` placements) as `game/maps/<map>.json`, each placement's actor and
//! its `Hash`, its place, turn and size, and their actors' models: an overlay to lay a campaign's map out against.
//! `--all-maps` adds every map of the game (child and adult, each variant). The maps written before stay in the index.
//! Each placement also has its `links` (`{"to", "name"}`: the placements it names, an NPC's schedule anchors among them)
//! and its `rails` (the hashes of the rails it follows), and each map its `rails` (`{"hash", "closed", "points"}`).
//! Each character placed in those maps (an `Npc_` actor with a schedule) is written as `game/characters/<actor>.json`:
//! its schedule file, the actors that share that file, and each of its schedules (the default, then each story
//! state's with its condition flag) as rows (`division`, `kind`, `start`, `arrival`: its `ArrivalAS`) and the events it
//! starts (`type`: `OnPlayerTalk`, `OnNearPlayer`, `OnActorGathering`; `row`: the EventSetting row). A mod's tool reads
//! them to write a starting file for one of the game's characters.
//!
//! `--for` takes what one `.blend` or one mod's folder uses alone ([`needs`]), of every kind, with no mod needed around a
//! `.blend`: a map someone sent, shown with the reader's own game. `--open` does so, then opens the file in Blender with
//! the models shown in its stand-ins ([`super::blender`]). Neither writes in the file or the folder.
//!
//! The textures are decoded by the game's own renderer library (`longshot_vk`'s `lsvk_texture_decode`, no Vulkan
//! needed), found in the game folder the files were read by (`--renderer` to name it). Without it the models are still
//! written, untextured. What the game has and does not read (a map, a schedule, a model, a texture) is named in the
//! index's `missing` with its reason, and the rest is written; a name on the command line that the game has not is
//! refused before anything is.
//! An entry already written for the same game is not read again (`.cache.json`: the game's stamp per entry). A catalog of
//! another game, or of another build of it, is made again whole, its maps too: the files its index lists are removed
//! first, and an entry this run could not write leaves no older file in its place.

mod effect;
mod kind;
mod map;
mod material;
mod model;
mod motion;
mod needs;
mod shown;
mod sound;
mod texture;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use build_assets::romfs::Romfs;
use content::assets::{bfres_read, material_read};
use serde_json::{Value, json};

use crate::args::Args;
use crate::cx::BuilderCx;
use crate::error::{Error, Result};
use crate::gamedata;
use crate::moddir::{self, ModDir};
use crate::out::Out;

use self::needs::Needs;

/// The catalog's index shape.
const SHAPE: u32 = 1;
/// The model writer's version, in each model's stamp: a change of what a model is written as makes them again.
const WRITER: u32 = 8;
/// The glTF extension that lays a picture more than once across a UV of 1.
const LAID: &str = "KHR_texture_transform";
/// The text files a mod's names are gathered from.
const TEXT_EXT: [&str; 7] = ["ts", "tsx", "js", "json", "py", "toml", "md"];
/// The folders never walked (a catalog's own neither, by its index's mark: [`gather`]).
const SKIP_DIRS: [&str; 5] = ["node_modules", ".git", ".jj", "vendor", "dist"];
/// The largest file read for names (of a `.glb`, its JSON alone).
const TEXT_MAX: u64 = 16 << 20;
/// The folders of a catalog, each with what its files end in.
const FOLDERS: [(&str, &str); 4] =
    [("game/models", ".glb"), ("game/textures", ".png"), ("game/maps", ".json"), ("game/characters", ".json")];

/// Every folder of a catalog: its own and its kinds'.
fn folders() -> BTreeMap<&'static str, &'static str> {
    FOLDERS.into_iter().chain(kind::KINDS.iter().flat_map(|k| k.folders().iter().copied())).collect()
}

/// The renderer library's file name.
#[cfg(windows)]
const RENDERER: &str = "longshot_vk.dll";
#[cfg(not(windows))]
const RENDERER: &str = "longshot_vk.so";

/// Runs `mod catalog`.
pub(crate) fn run(args: &[OsString], cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse(
        "catalog",
        args,
        &["--all-maps", "--list", "--yes"],
        &[
            "--out",
            "--game",
            "--renderer",
            "--actors",
            "--maps",
            "--kinds",
            "--find",
            "--take",
            "--for",
            "--open",
            "--blender",
        ],
    )?;
    if a.value("--for").or(a.value("--open")).is_some() {
        return run_for(&a, cx, out);
    }
    let asked = kind::asked(&a);
    if asked && (a.has("--all-maps") || a.value("--actors").or(a.value("--maps")).is_some()) {
        return Err(Error::Usage(
            "mod catalog: --actors, --maps and --all-maps are a run of their own, without --list, --kinds, --find or \
             --take"
                .to_owned(),
        ));
    }
    let dir = moddir::folder(a.at_most("catalog", 1)?);
    let m = ModDir::open(&dir)?;
    let id = m.manifest()?.id.clone();
    let target = a
        .value("--out")
        .map_or_else(|| cx.cache_dir.join("catalog").join(id.replace('/', ".")), |o| resolved(Path::new(o)));
    refuse_mods(&target)?;
    if a.value("--out").is_some() {
        refuse_checkouts(&target)?;
    }
    refuse_others(&target)?;
    let index_file = target.join("index.json");
    // (`--game`: a built game's folder (a runtime) read itself, never the builder's own game: a builder run from
    // elsewhere (a development build) reads the game all the same)
    let game = match a.value("--game") {
        Some(g) => super::data::open_game_at(&std::path::absolute(g).unwrap_or_else(|_| PathBuf::from(g)))?,
        None => super::data::open_game(cx)?,
    };
    let romfs = &game.romfs;
    let mut reader = super::data::Reader::new(romfs.as_ref())?;
    if asked {
        let decoder = Renderer::find(a.value("--renderer").map(Path::new), game.game.as_deref())?;
        let mut open = kind::Game::new(reader, decoder);
        return kind::run(&kind::KINDS, &a, None, (&id, &game_stamp(&game)), &mut open, &target, out);
    }
    let info = reader.table("ActorInfo")?;
    let models: BTreeMap<String, String> =
        info.iter().filter_map(|r| Some((super::data::row_id(r), model::of_actor(r)?))).collect();
    let actors_known: BTreeSet<String> = info.iter().map(super::data::row_id).collect();

    // (what the command line names is checked before anything is written: a name the game has not is a slip of the hand)
    let has_texture = |w: &str| romfs.has(&texture::file_of(w).0);
    let added = list_of(a.value("--actors"));
    let unknown: Vec<&str> =
        added.iter().map(String::as_str).filter(|w| !actors_known.contains(*w) && !has_texture(w)).collect();
    if !unknown.is_empty() {
        return Err(Error::Failed(format!("--actors {}: no such actor or texture in the game", unknown.join(", "))));
    }
    let mut wanted = list_of(a.value("--maps"));
    let maps = reader.map_files();
    if let Some(map) = wanted.iter().find(|m| !maps.contains_key(*m)) {
        return Err(Error::Failed(format!(
            "--maps {map}: no such map in the game: `mod data --lists maps` names them"
        )));
    }
    let decoder = Renderer::find(a.value("--renderer").map(Path::new), game.game.as_deref())?;

    // the names the folder uses
    let mut words = Needs::of(&dir).words;
    words.extend(added);
    // (whole game maps: their placements, their actors added)
    let folder = Folder::open(&target)?;
    // (what the game has and this run could not write, each with its reason: said in the index, the rest goes on)
    let mut missing: Vec<String> = Vec::new();
    // (a catalog is of one game: what a run before wrote is kept only when its index is of this very build. One of
    // another build, or of a run that stopped half-way, is made again, its maps too: a run adds maps, it never forgets
    // them)
    let stamp = game_stamp(&game);
    let mut old = json_of(&index_file)?;
    let same_game = old["game"].as_str() == Some(stamp.as_str());
    if !same_game {
        let before = old["maps"].as_object().cloned().unwrap_or_default();
        if !old["game"].is_null() {
            out.line(format!(
                "the catalog there is of another game, or another build of it: made again, with its maps ({})",
                before.len()
            ));
        }
        for map in before.keys() {
            if maps.contains_key(map) {
                wanted.push(map.clone());
            } else {
                missing.push(format!("map {map} (this game has no such map)"));
            }
        }
        // (the other game's files go first: what this run can't write must not be the other's under this one's index)
        for file in listed(&old) {
            folder.forget(&file)?;
        }
        // (the folder marked as game data before anything of the game is written in it, so a run that stops half-way
        // leaves no unmarked file the game-data guard would miss, nor files of two games under one's index: an index of
        // its own with the maps to make, the full one written at the end)
        let marker = json!({"catalog": SHAPE, "mod": id, "incomplete": true, "maps": before});
        folder.put("index.json", marked(&marker)?.as_bytes())?;
        old = Value::Null;
    }
    // (what was picked of the whole game's list is this game's still)
    let taken = old["taken"].as_object().cloned().unwrap_or_default();
    // (the maps written before and still there kept in the index)
    let mut index_maps = previous_maps(&old, &target);
    if a.has("--all-maps") {
        // (every map of the game, child and adult and each variant: `mod data --lists maps`'s names)
        wanted.extend(maps.keys().cloned());
    }
    // (what the maps kept place is theirs still: named again, or their models would leave the index. One that does not
    // read is made again)
    for map in index_maps.keys().filter(|m| maps.contains_key(*m) && !wanted.contains(m)).cloned().collect::<Vec<_>>() {
        match kept_actors(&target, &map) {
            Some(actors) => words.extend(actors),
            None => wanted.push(map),
        }
    }
    wanted.sort();
    wanted.dedup();
    // (the characters placed in these maps: their schedules written below)
    let mut characters: BTreeSet<String> = BTreeSet::new();
    for map in wanted.iter().map(String::as_str) {
        let rel = format!("game/maps/{map}.json");
        folder.forget(&rel)?;
        index_maps.remove(map);
        let files = maps.get(map).map(|f| layered(f)).unwrap_or_default();
        let (placed, rails) = match map_placements(&mut reader, &files) {
            Ok(placed) => placed,
            Err(e) => {
                missing.push(format!("map {map} (not read: {e})"));
                continue;
            }
        };
        for p in &placed {
            if let Some(actor) = p["actor"].as_str() {
                words.insert(actor.to_owned());
                if actor.starts_with("Npc_") {
                    characters.insert(actor.to_owned());
                }
            }
        }
        folder.put(&rel, map_text(map, &placed, &rails).as_bytes())?;
        index_maps.insert(map.to_owned(), json!({"file": rel, "placements": placed.len()}));
    }
    // (each character placed in them: its schedule file's rows and events, the actors sharing the file)
    let mut index_characters = previous_characters(&old, &target);
    let sharing = if characters.is_empty() {
        BTreeMap::new()
    } else {
        schedule_files(&mut reader, romfs.as_ref(), &actors_known)
    };
    for actor in &characters {
        let rel = format!("game/characters/{actor}.json");
        folder.forget(&rel)?;
        index_characters.remove(actor);
        let doc = match character(&mut reader, romfs.as_ref(), actor, &sharing) {
            Ok(Some(doc)) => doc,
            Ok(None) => continue,
            Err(e) => {
                missing.push(format!("character {actor} (its schedule not read: {e})"));
                continue;
            }
        };
        let text = serde_json::to_string_pretty(&doc).map_err(|e| Error::Failed(e.to_string()))? + "\n";
        folder.put(&rel, text.as_bytes())?;
        index_characters.insert(actor.clone(), json!(rel));
    }
    // (a map or a schedule a run before could not read and this one does not try again: missing still, so said still)
    let before = old["missing"].as_array().into_iter().flatten().filter_map(Value::as_str);
    missing.extend(before.filter(|said| still_missing(said, &wanted, &characters)).map(str::to_owned));
    let actors: Vec<String> = words.iter().filter(|w| actors_known.contains(*w)).cloned().collect();
    let mut textures: BTreeSet<String> = words.iter().filter(|w| has_texture(w)).cloned().collect();

    // (a stamp also says the writer's version: a file of an older one may lack the mark that `mod check` knows it by)
    let model_stamp = format!("{stamp}:w{WRITER}");
    let texture_stamp = format!("{stamp}:w{}", texture::WRITER);
    let cache_file = target.join(CACHE);
    let cache = if same_game { json_of(&cache_file)? } else { Value::Null };
    let cache: BTreeMap<String, String> = cache
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, s)| Some((k.clone(), s.as_str()?.to_owned())))
        .collect();
    // (what an older writer left goes first, whether this run makes it again or not: a picked entry's file is the pick's)
    let picked = listed(&json!({"taken": taken}));
    let (now, before): (BTreeMap<_, _>, BTreeMap<_, _>) = cache
        .into_iter()
        .partition(|(key, s)| if key.starts_with("texture:") { *s == texture_stamp } else { *s == model_stamp });
    let mut cache = now;
    for key in before.keys() {
        let Some(rel) = cached_file(key) else { continue };
        if !picked.contains(&rel) {
            folder.forget(&rel)?;
        }
    }

    // the models
    let mut index_actors = serde_json::Map::new();
    let (mut made, mut kept) = (0usize, 0usize);
    for actor in &actors {
        let glb_rel = format!("game/models/{actor}.glb");
        let file = target.join(&glb_rel);
        let key = format!("model:{actor}");
        // (kept: its textures are the last index's; a run without this actor left none there, so it is read again)
        let fresh_model = cache.contains_key(&key) && file.is_file();
        if !fresh_model {
            folder.forget(&glb_rel)?;
        }
        let Some(model) = models.get(actor) else {
            index_actors.insert(actor.clone(), json!({"model": null}));
            continue;
        };
        let rel = format!("Model/{model}.bfres.zs");
        if !romfs.has(&rel) {
            missing.push(rel);
            continue;
        }
        let names = match if fresh_model { previous_textures(&old, actor) } else { None } {
            Some(names) => {
                kept += 1;
                names
            }
            None => {
                // (one the reader refuses is said and passed over, never the end of the run: the rest of a whole map's
                // models would be made again at each run, up to the same one)
                let read = reader.read(&rel).map_err(|e| e.to_string());
                let (file, model, pictures) = match read.and_then(|b| written(actor, &b).map_err(|e| e.to_string())) {
                    Ok(made) => made,
                    Err(e) => {
                        missing.push(format!("{rel} (not read: {e})"));
                        continue;
                    }
                };
                folder.put(&glb_rel, &file)?;
                made += 1;
                // (a shape it lost is said at each run: such a model is read again, never kept)
                if model.unread.is_empty() {
                    cache.insert(key, model_stamp.clone());
                } else {
                    cache.remove(&key);
                    missing.push(format!("{rel} ({})", model.unread.join("; ")));
                }
                pictures
            }
        };
        let used: Vec<String> = names.into_iter().filter(|t| has_texture(t)).collect();
        textures.extend(used.iter().cloned());
        index_actors.insert(
            actor.clone(),
            json!({"model": model, "file": format!("game/models/{actor}.glb"), "textures": used}),
        );
    }

    // the textures
    let mut index_textures = serde_json::Map::new();
    let mut untextured = 0usize;
    for tex in &textures {
        let png_rel = format!("game/textures/{tex}.png");
        let file = target.join(&png_rel);
        let key = format!("texture:{tex}");
        if cache.contains_key(&key) && file.is_file() {
            index_textures.insert(tex.clone(), json!(format!("game/textures/{tex}.png")));
            kept += 1;
            continue;
        }
        // (not of this game, or of a run that stopped: gone, so no model of this game points at another's picture)
        folder.forget(&png_rel)?;
        let Some(dec) = &decoder else {
            untextured += 1;
            continue;
        };
        let (rel, layer) = texture::file_of(tex);
        let b = match reader.read(&rel) {
            Ok(b) => b,
            Err(e) => {
                missing.push(format!("{rel} (not read: {e})"));
                continue;
            }
        };
        match texture::png(&b, layer, dec) {
            Ok(png) => {
                folder.put(&png_rel, &png)?;
                cache.insert(key, texture_stamp.clone());
                index_textures.insert(tex.clone(), json!(format!("game/textures/{tex}.png")));
                made += 1;
            }
            Err(why) => missing.push(format!("{rel} ({why})")),
        }
    }
    if decoder.is_none() && untextured > 0 {
        out.line(format!(
            "warning: no {RENDERER} found beside the game (--renderer FILE): {untextured} textures not written, the \
             models untextured"
        ));
    }

    let index = json!({
        "catalog": SHAPE,
        "mod": id,
        "game": stamp,
        "actors": index_actors,
        "textures": index_textures,
        "maps": index_maps,
        "characters": index_characters,
        "taken": taken,
        "missing": missing,
    });
    folder.put("index.json", marked(&index)?.as_bytes())?;
    shown::write(&folder, &index)?;
    folder.put(CACHE, kind::noted(&json!(cache)).as_bytes())?;
    out.line(format!(
        "wrote {}: {} actors, {} textures ({made} made, {kept} kept){} (made of your own game: never commit or ship it)",
        target.display(),
        index["actors"].as_object().map_or(0, serde_json::Map::len),
        index["textures"].as_object().map_or(0, serde_json::Map::len),
        if missing.is_empty() { String::new() } else { format!(", {} missing", missing.len()) },
    ));
    out.result(json!({"folder": target.display().to_string(), "made": made, "kept": kept, "missing": missing}));
    Ok(())
}

/// `mod catalog --for` or `--open`: what one `.blend` or one mod's folder uses, and Blender with it.
fn run_for(a: &Args, cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let others = ["--actors", "--maps", "--find", "--take"].iter().any(|o| a.value(o).is_some());
    if others || a.has("--all-maps") || a.has("--list") || !a.at_most("catalog", 0)?.is_empty() {
        return Err(Error::Usage("mod catalog: --for and --open are a run of their own, with --kinds alone".into()));
    }
    let (open, given) = (a.value("--open"), a.value("--open").or(a.value("--for")).unwrap_or_default());
    if open.is_some() && a.value("--for").is_some() {
        return Err(Error::Usage("mod catalog: --open takes what its file needs already, without --for".into()));
    }
    let path = resolved(Path::new(given));
    let is_blend = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("blend"));
    if !(path.is_file() && is_blend || path.is_dir() && open.is_none()) {
        let what = if open.is_some() { "a .blend file" } else { "a .blend file or a mod's folder" };
        return Err(Error::Failed(format!("{}: {what} is needed", path.display())));
    }
    // (found before anything is taken: the run is for nothing without it)
    let absolute = |f: &str| resolved(Path::new(f));
    let blender = open.map(|_| super::blender::find(a.value("--blender").map(absolute))).transpose()?;
    let (id, own) = place(cx, &path)?;
    let target = a.value("--out").map_or(own, absolute);
    refuse_mods(&target)?;
    if a.value("--out").is_some() {
        refuse_checkouts(&target)?;
    }
    refuse_others(&target)?;
    let game = match a.value("--game") {
        Some(g) => super::data::open_game_at(&absolute(g)),
        None => super::data::open_game(cx),
    };
    let game = match game {
        // (no game on this PC: the stand-ins are shown as they are)
        Err(e) if open.is_some() => {
            out.line(format!("nothing taken: {e}"));
            None
        }
        game => Some(game?),
    };
    if let Some(game) = game {
        let reader = super::data::Reader::new(game.romfs.as_ref())?;
        let decoder = Renderer::find(a.value("--renderer").map(Path::new), game.game.as_deref())?;
        let mut read = kind::Game::new(reader, decoder);
        let needs = Needs::of(&path);
        kind::run(&kind::KINDS, a, Some(&needs), (&id, &game_stamp(&game)), &mut read, &target, out)?;
    } else if let Ok(index) = std::fs::read(target.join("index.json")) {
        // (what an earlier run took is shown without a game)
        shown::write(&Folder::open(&target)?, &serde_json::from_slice(&index).unwrap_or_default())?;
    }
    let Some(blender) = blender else { return Ok(()) };
    let scratch =
        crate::download::ScratchDir::new(cx.cache_dir.join("tmp").join(format!("blender-{}", std::process::id())))?;
    let script = scratch.path().join(super::blender::STAND_INS.0);
    let ask = scratch.path().join("ask.json");
    for (file, text) in [(&script, super::blender::STAND_INS.1), (&ask, &json!({"catalog": target}).to_string())] {
        std::fs::write(file, text).map_err(|e| Error::io(file, e))?;
    }
    out.line(format!("{} is open in Blender: N in the 3D view, then the Longshot tab", path.display()));
    // (what it says goes where our own notes do: the script warns there of what a save should not hold)
    let ours = || std::process::Stdio::from(std::io::stderr());
    let mut run = std::process::Command::new(&blender);
    run.arg(&path).arg("--python").arg(&script).arg("--").arg(&ask).stdout(ours()).stderr(ours());
    let ended = run.status().map_err(|e| Error::Failed(format!("{}: did not start: {e}", blender.display())))?;
    if !ended.success() {
        return Err(Error::Failed(format!(
            "{}: ended with an error ({ended}): what it said is above",
            blender.display()
        )));
    }
    Ok(())
}

/// Whose catalog the one for `path` is, and the folder it is in: of the mod it is in (`mod catalog`'s own), else of the
/// file by its name.
pub(crate) fn place(cx: &BuilderCx<'_>, path: &Path) -> Result<(String, PathBuf)> {
    let id = match path.ancestors().find(|d| api::manifest::file::has(d)) {
        Some(root) => ModDir::open(root)?.manifest()?.id.clone(),
        None => path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    };
    let word = kind::file("catalog", &id.replace('/', "."), "");
    Ok((id, cx.cache_dir.join(word)))
}

/// The files a catalog's index lists, in its own folders alone (`game/models/<name>.glb`): an index is a file anyone may
/// have written, and what it lists is removed.
fn listed(index: &Value) -> Vec<String> {
    let picked = index["taken"].as_object().into_iter().flat_map(|t| t.values());
    let picked = picked.filter_map(|t| t["files"].as_array()).flatten().filter_map(Value::as_str);
    ["actors", "textures", "maps", "characters"]
        .iter()
        .filter_map(|section| index[*section].as_object())
        .flat_map(|entries| entries.values())
        .filter_map(|e| e.as_str().or_else(|| e["file"].as_str()))
        .chain(picked)
        .filter(|f| own_file(f))
        .map(str::to_owned)
        .collect()
}

/// Whether `rel` is a file of one of the catalog's own folders (`game/models/<name>.glb`).
fn own_file(rel: &str) -> bool {
    folders().iter().any(|(folder, end)| {
        let name = rel.strip_prefix(folder).and_then(|n| n.strip_prefix('/')).and_then(|n| n.strip_suffix(end));
        name.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)))
    })
}

/// An index's text, the game-data notice its first field whatever order an object's keys are written in: the guard reads
/// a file's start alone, and an index may be of any length.
fn marked(index: &Value) -> Result<String> {
    let text = serde_json::to_string_pretty(index).map_err(|e| Error::Failed(e.to_string()))?;
    let fields = text.strip_prefix('{').unwrap_or(&text);
    Ok(format!("{{\n  \"notice\": {},{fields}\n", json!(gamedata::NOTICE)))
}

/// Refuses a catalog's folder that is in a mod's, by its path or by where it really is, or that has a link among its own
/// folders, which leads its files elsewhere, into a mod's folder maybe.
fn refuse_mods(target: &Path) -> Result<()> {
    if let Some(md) = mod_around(target) {
        return Err(Error::Failed(format!(
            "--out {}: inside the mod {}: the catalog is your own game's models and textures, which never go in a \
             mod's folder, a package or a repository",
            target.display(),
            md.display()
        )));
    }
    let linked = |f: &&str| std::fs::symlink_metadata(target.join(f)).is_ok_and(|m| m.file_type().is_symlink());
    if let Some(link) = std::iter::once("game").chain(folders().into_keys()).find(linked) {
        return Err(Error::Failed(format!(
            "--out {}: its {link} is a link: the catalog is written in folders of its own",
            target.display()
        )));
    }
    Ok(())
}

/// Refuses a folder that holds something else than a catalog: one with a list or an index of its own, which would be
/// overwritten and the files an index names removed (and until then a run that stops half-way would leave game files
/// under an index with no mark), or with a `.gitignore` of its own, which does not pass the game's files over. One that is
/// there and can't be read is refused too: it is not known to be a catalog's.
fn refuse_others(target: &Path) -> Result<()> {
    let there = |f: &str| is_there(&target.join(f));
    let other = |f: &&str| there(f) && !is_noted(&target.join(f));
    let read = |f: &str| std::fs::read(target.join(f)).ok();
    let file = if let Some(file) = ["index.json", kind::LIST_FILE, shown::FILE].into_iter().find(other) {
        file
    } else if other(&CACHE) && !read(CACHE).is_some_and(|c| old_cache(&c)) {
        CACHE
    } else if there(".gitignore") && read(".gitignore").as_deref() != Some(IGNORE_ALL) {
        ".gitignore"
    } else {
        return Ok(());
    };
    Err(Error::Failed(format!(
        "--out {}: its {file} is not a catalog's, or can't be read: name another folder",
        target.display()
    )))
}

/// Whether something is at `path`, a link that leads nowhere too, and what can't be looked at.
fn is_there(path: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    !std::fs::symlink_metadata(path).is_err_and(|e| matches!(e.kind(), NotFound | NotADirectory))
}

/// Whether the file at `path` is a JSON of a catalog's: with the notice, and not `mod data`'s document, which has it too.
fn is_noted(path: &Path) -> bool {
    const DATA: &[u8] = b"{\"data\":";
    let mut start = [0u8; DATA.len()];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut start));
    read.is_ok() && start != *DATA && gamedata::is_game_data(path)
}

/// The file a key of the cache (`model:NAME`, `texture:NAME`) is of.
fn cached_file(key: &str) -> Option<String> {
    let rel = match key.split_once(':')? {
        ("texture", name) => format!("game/textures/{name}.png"),
        ("model", name) => format!("game/models/{name}.glb"),
        _ => return None,
    };
    own_file(&rel).then_some(rel)
}

/// Whether `text` is a cache as `mod catalog` wrote it before it had the notice: each key `model:NAME` or `texture:NAME`,
/// each value a stamp (`<the game>:<size>:<time or hash>`, then the writer's `:w<n>`, which the first ones had not).
/// An empty one is: it says nothing that could be lost.
fn old_cache(text: &[u8]) -> bool {
    let number = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let stamp = |s: &str| {
        let parts: Vec<&str> = s.split(':').collect();
        let game = matches!(&parts[..], [at, size, time, ..] if !at.is_empty() && number(size)
            && !time.is_empty() && time.bytes().all(|b| b.is_ascii_hexdigit()));
        let writer = |w: &&str| w.strip_prefix('w').is_some_and(number);
        game && parts.len() <= 4 && parts.get(3).is_none_or(writer)
    };
    let entry = |(k, s): (&String, &String)| (k.starts_with("model:") || k.starts_with("texture:")) && stamp(s);
    serde_json::from_slice::<BTreeMap<String, String>>(text).is_ok_and(|c| c.iter().all(entry))
}

/// The JSON of a file of the catalog's own; null where there is none, or one that is damaged. One that can't be read is an
/// error: it would be written over as if there were none, and what it says forgotten.
fn json_of(file: &Path) -> Result<Value> {
    match std::fs::read(file) {
        Ok(text) => Ok(serde_json::from_slice(&text).unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(Error::io(file, e)),
    }
}

/// What each entry was made from: the game's stamp and the writer's, by entry, after the notice.
const CACHE: &str = ".cache.json";

/// The `.gitignore` of a catalog's folder: git passes all of it over, wherever it is or is moved to.
const IGNORE_ALL: &[u8] = b"*\n";

/// A catalog's folder, the one way its files are written and removed: each only where the folder really is, looked at
/// again every time, so a link made in it (before the run or during it) never leads a file elsewhere.
#[derive(Debug)]
struct Folder {
    target: PathBuf,
    /// Where it (the empty name) and each of its own folders really is.
    real: BTreeMap<&'static str, PathBuf>,
    /// The files its index or its cache says were written there before.
    written: BTreeSet<String>,
}

impl Folder {
    /// The catalog's folder at `target`, made with its own folders, once it is refused no more than at the run's start:
    /// the game's tables are read between the two.
    fn open(target: &Path) -> Result<Self> {
        let io = |e| Error::io(target, e);
        std::fs::create_dir_all(target).map_err(io)?;
        refuse_mods(target)?;
        refuse_others(target)?;
        let mut written: BTreeSet<String> = listed(&json_of(&target.join("index.json"))?).into_iter().collect();
        let cache = json_of(&target.join(CACHE))?;
        written.extend(cache.as_object().into_iter().flatten().filter_map(|(key, _)| cached_file(key)));
        let mut folder = Self { target: target.to_path_buf(), real: BTreeMap::new(), written };
        let root = target.canonicalize().map_err(io)?;
        for name in folders().into_keys() {
            let own = folder.path(name);
            std::fs::create_dir_all(&own).map_err(io)?;
            let real = own.canonicalize().map_err(io)?;
            if !real.starts_with(&root) {
                return Err(leads_out(&own));
            }
            folder.real.insert(name, real);
        }
        folder.real.insert("", root);
        folder.put(".gitignore", IGNORE_ALL)?;
        Ok(folder)
    }

    /// `rel`'s path (with `/`), a part at a time: in a `\\?\` path of Windows `/` separates nothing.
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.target.clone(), |p, part| p.join(part))
    }

    /// The path of its file `rel`, its folder still where it was.
    fn at(&self, rel: &str) -> Result<PathBuf> {
        let (inside, _) = rel.rsplit_once('/').unwrap_or_default();
        let file = self.path(rel);
        let folder = file.parent().unwrap_or(&self.target);
        let real = folder.canonicalize().map_err(|e| Error::io(folder, e))?;
        if self.real.get(inside) == Some(&real) { Ok(file) } else { Err(leads_out(folder)) }
    }

    /// The same, of a file the catalog may write over or remove: none is there, or one that an earlier run wrote (the
    /// index or the cache says so, or the file itself: a run that stopped has listed nothing). Anything else of that name
    /// is somebody's own. (The files beside its folders are looked at as it is opened.)
    fn mine(&self, rel: &str) -> Result<PathBuf> {
        let file = self.at(rel)?;
        let known = !rel.contains('/') || self.written.contains(rel);
        if known || !is_there(&file) || gamedata::is_asset(&file) || is_noted(&file) {
            return Ok(file);
        }
        Err(Error::Failed(format!(
            "{}: there already, and not written by mod catalog: move it, or name another folder",
            file.display()
        )))
    }

    /// Its file `rel`, written whole.
    fn put(&self, rel: &str, bytes: &[u8]) -> Result<()> {
        let file = self.mine(rel)?;
        // (the file it is written in first is a new one, never a link left there under its name)
        if let Some(name) = file.file_name() {
            remove(&file.with_file_name(format!(".{}.part", name.to_string_lossy())))?;
        }
        super::pack::write_whole(&file, bytes)
    }

    /// Its file `rel` removed, if it is there.
    fn forget(&self, rel: &str) -> Result<()> {
        remove(&self.mine(rel)?)
    }
}

fn leads_out(folder: &Path) -> Error {
    Error::Failed(format!(
        "{}: a link leads out of the catalog's folder: nothing is written through it",
        folder.display()
    ))
}

/// A file (or a link, never what it leads to) removed, if it is there.
fn remove(file: &Path) -> Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::io(file, e)),
        _ => Ok(()),
    }
}

/// Whether `said`, an entry of the last index's `missing`, is of a map or a character this run does not make again
/// (`maps` and `characters` are the ones it does). A model or a texture is looked at in every run, and said by it.
fn still_missing(said: &str, maps: &[String], characters: &BTreeSet<String>) -> bool {
    let name = said.split_once(' ').and_then(|(kind, rest)| Some((kind, rest.split_once(" (")?.0)));
    match name {
        Some(("map", map)) => !maps.iter().any(|m| m == map),
        Some(("character", actor)) => !characters.contains(actor),
        _ => false,
    }
}

/// The actors a map kept from a run before places; None when its file does not read.
fn kept_actors(target: &Path, map: &str) -> Option<Vec<String>> {
    let file = target.join("game/maps").join(format!("{map}.json"));
    let doc: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let placed = doc["placements"].as_array()?;
    Some(placed.iter().filter_map(|p| p["actor"].as_str().map(str::to_owned)).collect())
}

/// A comma-separated list's names.
fn list_of(v: Option<&str>) -> Vec<String> {
    v.into_iter().flat_map(|l| l.split(',')).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// `--out`'s folder, whole. A `..` is worked out (Linux keeps it in an absolute path, and the folder it leaves would
/// count as one the catalog is in), of a link from where the link leads.
fn resolved(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).components() {
        if c == std::path::Component::ParentDir {
            out = out.canonicalize().unwrap_or(out);
            out.pop();
        } else {
            out.push(c);
        }
    }
    out
}

/// The mod whose folder `target` is in, by its path or by where it really is (a link to a mod's folder).
fn mod_around(target: &Path) -> Option<PathBuf> {
    around(target).into_iter().flatten().find(|d| api::manifest::file::has(d))
}

/// The folders around `target`, itself first: by its path, then by where it really is.
fn around(target: &Path) -> [Vec<PathBuf>; 2] {
    let up = |p: &Path| p.ancestors().map(Path::to_path_buf).collect::<Vec<_>>();
    let real = target.ancestors().find_map(|d| d.canonicalize().ok());
    [up(target), real.as_deref().map(up).unwrap_or_default()]
}

/// Refuses an `--out` in a git checkout, where one `git add` takes the game's files along. A folder git is told to pass
/// over whole (a `.gitignore` of `*`, as a catalog's own) is none of it. (The default folder is not asked about: a home
/// folder kept in git holds it.)
fn refuse_checkouts(target: &Path) -> Result<()> {
    let passed_over = |d: &Path| std::fs::read_to_string(d.join(".gitignore")).is_ok_and(|t| t.trim() == "*");
    // (`.git` is a file in a worktree and in a submodule)
    let checkout = |folders: &Vec<PathBuf>| {
        folders.iter().take_while(|d| !passed_over(d)).find(|d| d.join(".git").exists()).cloned()
    };
    let Some(repository) = around(target).iter().find_map(checkout) else { return Ok(()) };
    Err(Error::Failed(format!(
        "--out {}: inside the git repository {}: the catalog is your own game's files, which one `git add` would take \
         along: name a folder outside it, or leave --out away",
        target.display(),
        repository.display()
    )))
}

/// A game map's placement files, its `_Static` one then its `_Dynamic` one, with the layer each is.
fn layered(files: &[String]) -> Vec<(&'static str, String)> {
    let layer = |f: &String| if f.ends_with("_Dynamic.bcett.byml.zs") { "dynamic" } else { "static" };
    let mut out: Vec<(&'static str, String)> = files.iter().map(|f| (layer(f), f.clone())).collect();
    out.sort_by_key(|(layer, _)| *layer == "dynamic");
    out
}

/// A map's file.
fn map_text(map: &str, placed: &[Value], rails: &[Value]) -> String {
    kind::noted(&json!({"map": map, "placements": placed, "rails": rails}))
}

/// A game map's placements, of its files ([`layered`]): each `{"actor", "hash" ("0x" and 16 hex
/// digits, its `Hash`: the name a placement patch gives it; null when it has none), "layer": "static"|"dynamic",
/// "position": [x, y, z], "rotate": [x, y, z] (radians, the game's), "scale": [x, y, z], "links": [{"to", "name"}],
/// "rails": ["0x..."]}` (`rotate` and `scale` the game's defaults when the placement has none: 0 and 1; `links` the
/// placements its `Links` name, `rails` the rails its `Rails` do). And the map's rails: each `{"hash", "layer",
/// "closed", "points": [[x, y, z]...]}`.
fn map_placements(
    reader: &mut super::data::Reader<'_>,
    files: &[(&'static str, String)],
) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut out = Vec::new();
    let mut rails = Vec::new();
    for (layer, rel) in files {
        let doc = reader.byml(rel)?;
        let three = |v: &Value, d: f64| -> Value {
            match v.as_array() {
                Some(a) if a.len() == 3 => json!(a.iter().map(|n| n.as_f64().unwrap_or(d)).collect::<Vec<_>>()),
                // (a uniform size written as one number)
                _ => {
                    let n = v.as_f64().unwrap_or(d);
                    json!([n, n, n])
                }
            }
        };
        let hex = |v: &Value| hash_of(v).map(|h| format!("0x{h:016x}"));
        for p in doc["Actors"].as_array().into_iter().flatten() {
            let Some(actor) = p["Gyaml"].as_str() else { continue };
            // (what it names: the placements its links go to (an NPC's anchors), the rails it follows)
            let links: Vec<Value> = p["Links"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| Some(json!({"to": hex(&l["Dst"])?, "name": l["Name"].as_str().unwrap_or_default()})))
                .collect();
            let follows: Vec<Value> =
                p["Rails"].as_array().into_iter().flatten().filter_map(|r| hex(&r["Dst"])).map(Value::from).collect();
            out.push(json!({
                "actor": actor,
                // (its 64-bit Hash, the name a placement patch gives it: "0x" and 16 hex digits)
                "hash": hex(&p["Hash"]),
                "layer": layer.to_ascii_lowercase(),
                "position": three(&p["Translate"], 0.0),
                "rotate": three(&p["Rotate"], 0.0),
                "scale": three(&p["Scale"], 1.0),
                "links": links,
                "rails": follows,
            }));
        }
        for r in doc["Rails"].as_array().into_iter().flatten() {
            let points: Vec<Value> =
                r["Points"].as_array().into_iter().flatten().map(|pt| three(&pt["Translate"], 0.0)).collect();
            rails.push(json!({
                "hash": hex(&r["Hash"]),
                "layer": layer.to_ascii_lowercase(),
                "closed": r["IsClosed"].as_bool().unwrap_or(false),
                "points": points,
            }));
        }
    }
    Ok((out, rails))
}

/// A placement's or a rail's 64-bit hash as the map's JSON has it (a number, or a text of digits or of `0x` and hex).
fn hash_of(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)),
        Value::String(t) => t.parse::<u64>().ok().or_else(|| u64::from_str_radix(t.trim_start_matches("0x"), 16).ok()),
        _ => None,
    }
}

/// The names a schedule's hashed values are known by: its time divisions and its action kinds (the game's files hold
/// their hashes, `content::patch::flag_hash`). A hash none of them gives is written as `0x` and 8 hex digits.
fn schedule_name(hash: u32) -> String {
    const DIVISIONS: [&str; 4] = ["Always", "Free", "Noon", "Night"];
    const STEMS: [&str; 4] = ["Action", "Wander", "Sleep", "GoBackHome"];
    let plain = DIVISIONS.iter().chain(&STEMS).map(|n| (*n).to_owned());
    let numbered = STEMS.iter().flat_map(|s| (1..=16).map(move |n| format!("{s}{n}")));
    plain
        .chain(numbered)
        .find(|n| content::patch::flag_hash(n.as_bytes()) == hash)
        .unwrap_or_else(|| format!("0x{hash:08x}"))
}

/// A hashed value of a schedule's (`ActionTimeDivision`, `ActionType`) by its name, or null; a list of them
/// (`TargetAction`, the actions a meeting is at) each by its name.
fn named(v: &Value) -> Value {
    if let Some(list) = v.as_array() {
        return Value::Array(list.iter().map(named).collect());
    }
    v.as_u64()
        .or_else(|| v.as_i64().map(|i| u64::from(i as u32)))
        .map_or(Value::Null, |h| json!(schedule_name(h as u32)))
}

/// An EventSetting row from the path the schedule names it by (`Work/Event/EventSetting/<row>.engine__...gyml`).
fn event_row(v: &Value) -> Value {
    v.as_str().map_or(Value::Null, |p| {
        let file = p.rsplit('/').next().unwrap_or(p);
        json!(file.split('.').next().unwrap_or(file))
    })
}

/// One of a character's schedules (its default, or a story state's) as rows and events.
fn schedule_json(s: &Value, state: Value) -> Value {
    let rows: Vec<Value> = s["ActionSchedule"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let division = named(&r["ActionTimeDivision"]);
            // (a row that holds at every hour starts at none; the others at their hour and minutes)
            let start = match (&division, r["StartTime"].as_u64()) {
                (Value::String(d), _) if d == "Always" => Value::Null,
                (_, h) => json!(format!("{}:{:02}", h.unwrap_or(0), r["StartTime_Minutes"].as_u64().unwrap_or(0))),
            };
            json!({
                "division": division,
                // (none: it stands where it is placed)
                "kind": named(&r["ActionType"]),
                "start": start,
                "arrival": r["Setting"]["ArrivalAS"].as_str(),
            })
        })
        .collect();
    let events: Vec<Value> = s["EventEntry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let kind = e["$type"].as_str().unwrap_or_default();
            let kind = kind.rsplit("__").next().unwrap_or(kind);
            let mut ev = json!({"type": kind, "row": event_row(&e["EventName"])});
            // (a meeting with another character: its talk and its near event, at an action of whose)
            if !e["TalkEventName"].is_null() || !e["TargetAction"].is_null() {
                ev["talkRow"] = event_row(&e["TalkEventName"]);
                ev["nearRow"] = event_row(&e["NearEventName"]);
                ev["targetAction"] = named(&e["TargetAction"]);
                ev["targetActor"] = e["TargetActor"].clone();
            }
            ev
        })
        .collect();
    json!({
        "state": state,
        "condition": s["ConditionFlag"].as_str(),
        "reverse": s["IsReverseCondition"].as_bool().unwrap_or(false),
        "rows": rows,
        "events": events,
    })
}

/// A character's schedule as `game/characters/<actor>.json` has it: `{"actor", "notice", "file", "shares": [the actors
/// whose schedule is that file, itself first], "schedules": [the default (state "default"), then each story state's
/// (its index)]}`. None for an actor with no pack or no schedule; an error for one that does not read.
fn character(
    reader: &mut super::data::Reader<'_>,
    romfs: &dyn Romfs,
    actor: &str,
    sharing: &BTreeMap<String, Vec<String>>,
) -> Result<Option<Value>> {
    let Some(file) = schedule_file(reader, romfs, actor)? else { return Ok(None) };
    let doc = reader.byml(&file)?;
    let mut shares = vec![actor.to_owned()];
    shares.extend(sharing.get(&file).into_iter().flatten().filter(|o| o.as_str() != actor).cloned());
    let mut schedules = Vec::new();
    if !doc["DefaultSchedule"].is_null() {
        schedules.push(schedule_json(&doc["DefaultSchedule"], json!("default")));
    }
    for (i, s) in doc["ConditionalSchedule"].as_array().into_iter().flatten().enumerate() {
        schedules.push(schedule_json(s, json!(i)));
    }
    Ok(Some(
        json!({"actor": actor, "notice": gamedata::NOTICE, "file": file, "shares": shares, "schedules": schedules}),
    ))
}

/// Every schedule file with the actors of the game whose pack names it (one that does not read names none).
fn schedule_files(
    reader: &mut super::data::Reader<'_>,
    romfs: &dyn Romfs,
    known: &BTreeSet<String>,
) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for actor in known {
        if let Ok(Some(file)) = schedule_file(reader, romfs, actor) {
            out.entry(file).or_default().push(actor.clone());
        }
    }
    out
}

/// The schedule file an actor's pack names (its `AISchedule` component), or none.
fn schedule_file(reader: &mut super::data::Reader<'_>, romfs: &dyn Romfs, actor: &str) -> Result<Option<String>> {
    let rel = format!("Pack/Actor/{actor}.pack.zs");
    if !romfs.has(&rel) {
        return Ok(None);
    }
    Ok(content::pack::reference(&reader.read(&rel)?, actor, "AISchedule"))
}

/// The characters of the index already written, `old`, whose files are still there.
fn previous_characters(old: &Value, target: &Path) -> serde_json::Map<String, Value> {
    old["characters"]
        .as_object()
        .cloned()
        .map(|m| m.into_iter().filter(|(_, f)| f.as_str().is_some_and(|f| target.join(f).is_file())).collect())
        .unwrap_or_default()
}

/// The maps of the index already written, `old`, whose files are still there.
fn previous_maps(old: &Value, target: &Path) -> serde_json::Map<String, Value> {
    old["maps"]
        .as_object()
        .cloned()
        .map(|m| m.into_iter().filter(|(_, e)| e["file"].as_str().is_some_and(|f| target.join(f).is_file())).collect())
        .unwrap_or_default()
}

/// The textures an actor's entry names in the index already written, `old`; None when it has no such entry.
fn previous_textures(old: &Value, actor: &str) -> Option<Vec<String>> {
    let textures = old["actors"][actor]["textures"].as_array()?;
    Some(textures.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
}

/// The game's stamp, by what was really opened: its path, and the index's size and time, or, of a dump's folder, its
/// tables' (`RSDB/`: each file's name, size and time; they change with every version of the game). Another build of the
/// game in the same place makes all again. The path by its hash: the index names no folder of this PC.
fn game_stamp(game: &super::data::GameFiles) -> String {
    let facts = |p: &Path| {
        let meta = std::fs::metadata(p).ok();
        let time = meta.as_ref().and_then(|m| m.modified().ok());
        let time = time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
        (meta.map_or(0, |m| m.len()), time)
    };
    let (size, time) = facts(&game.source);
    let place = content::patch::flag_hash(game.source.to_string_lossy().as_bytes());
    if game.source.is_file() {
        return format!("{place:08x}:{size}:{time}");
    }
    let mut tables: Vec<String> = game.romfs.files().unwrap_or_default();
    tables.retain(|f| f.starts_with("RSDB/"));
    tables.sort_unstable();
    let text: String = tables
        .iter()
        .map(|f| {
            let (size, time) = facts(&game.source.join(f));
            format!("{f}:{size}:{time}\n")
        })
        .collect();
    format!("{place:08x}:{}:{:08x}", tables.len(), content::patch::flag_hash(text.as_bytes()))
}

/// A `.glb`'s JSON chunk, its first, read alone: the names are in it, whatever the size of the shapes and pictures after.
fn glb_json(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 20];
    f.read_exact(&mut head).ok()?;
    let [magic, version, _, len, kind] =
        [0, 4, 8, 12, 16].map(|at| [head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let len = u64::from(u32::from_le_bytes(len));
    if magic != *b"glTF" || u32::from_le_bytes(version) != 2 || kind != *b"JSON" || len > TEXT_MAX {
        return None;
    }
    let mut json = Vec::new();
    f.take(len).read_to_end(&mut json).ok()?;
    (json.len() as u64 == len).then_some(json)
}

/// The model of a game file, unpacked: its `.glb`, what was read, and the pictures it goes with.
fn written(
    name: &str,
    file: &[u8],
) -> std::result::Result<(Vec<u8>, bfres_read::Model, Vec<String>), bfres_read::ReadError> {
    let mut model = bfres_read::read(file)?;
    let seen = material_read::seen(file);
    let pictures = pictures(&model, &seen);
    let glb = glb(name, &model, &seen);
    model.unread.extend(unseen(&model, &seen));
    Ok((glb, model, pictures))
}

/// What is said of a model nothing of which is drawn: a fade, a shadow's board, what closes a room from outside. Its
/// stand-in stays a box.
fn unseen(m: &bfres_read::Model, seen: &[material_read::Seen]) -> Option<String> {
    let none = !m.primitives.is_empty() && !m.primitives.iter().any(|p| drawn(m, seen, p));
    none.then(|| "nothing of it is drawn: it is a fade or a shadow, never seen itself".to_owned())
}

/// Whether a shape is drawn. One whose material names no texture is a fade or effect shell the game draws over the model
/// only in passing: it hides the model in Blender, as does one that is never seen itself (what only throws a tree's
/// shadow, or stops the light behind a wall).
fn drawn(m: &bfres_read::Model, seen: &[material_read::Seen], p: &bfres_read::Primitive) -> bool {
    let never = seen.get(p.material).is_some_and(|s| s.never);
    let textured = m.materials.get(p.material).is_some_and(|mat| !mat.textures.is_empty());
    !p.positions.is_empty() && !p.indices.is_empty() && textured && !never
}

/// The layer of the game's grounds a material with no colour of its own is drawn with, and how it is laid.
fn ground_of(m: &bfres_read::Material, seen: Option<&material_read::Seen>) -> Option<(u32, [f32; 2])> {
    seen.and_then(|s| s.ground).filter(|_| m.albedo().is_none())
}

/// The pictures of a model: those its materials name, and the layers of the grounds they are drawn with.
fn pictures(m: &bfres_read::Model, seen: &[material_read::Seen]) -> Vec<String> {
    let grounds = m.materials.iter().enumerate().filter_map(|(i, mat)| ground_of(mat, seen.get(i)));
    let named = m.materials.iter().flat_map(|mat| mat.textures.iter().cloned());
    named.chain(grounds.map(|(layer, _)| texture::ground(layer))).collect()
}

/// A model as a binary glTF: one mesh, one primitive a shape, a material per game material (its albedo the
/// `../textures/<Tex>.png` beside it), the shapes' names kept. A model of more than one bone has its skeleton, by the
/// names `mod skeleton` gives, and its shapes hang on it. `seen` is what is seen of each material (one it has not is drawn
/// whole).
pub(crate) fn glb(name: &str, m: &bfres_read::Model, seen: &[material_read::Seen]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut push = |bin: &mut Vec<u8>, bytes: &[u8], target: u32| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target}));
        bin.extend_from_slice(bytes);
        views.len() - 1
    };
    let mut prims = Vec::new();
    let skinned = m.bones.len() > 1;
    for p in m.primitives.iter().filter(|p| drawn(m, seen, p)) {
        let f3 = |v: &[[f32; 3]]| v.iter().flat_map(|a| a.iter().flat_map(|c| c.to_le_bytes())).collect::<Vec<u8>>();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for q in &p.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let vp = push(&mut bin, &f3(&p.positions), 34962);
        accessors.push(json!({"bufferView": vp, "componentType": 5126, "count": p.positions.len(), "type": "VEC3",
            "min": lo, "max": hi}));
        let pos = accessors.len() - 1;
        let vn = push(&mut bin, &f3(&p.normals), 34962);
        accessors.push(json!({"bufferView": vn, "componentType": 5126, "count": p.normals.len(), "type": "VEC3"}));
        let nrm = accessors.len() - 1;
        let uv: Vec<u8> = p.uvs.iter().flat_map(|a| a.iter().flat_map(|c| c.to_le_bytes())).collect();
        let vu = push(&mut bin, &uv, 34962);
        accessors.push(json!({"bufferView": vu, "componentType": 5126, "count": p.uvs.len(), "type": "VEC2"}));
        let tex = accessors.len() - 1;
        let idx: Vec<u8> = p.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let vi = push(&mut bin, &idx, 34963);
        accessors.push(json!({"bufferView": vi, "componentType": 5125, "count": p.indices.len(), "type": "SCALAR"}));
        let ind = accessors.len() - 1;
        let mut prim = json!({"attributes": {"POSITION": pos, "NORMAL": nrm, "TEXCOORD_0": tex}, "indices": ind,
            "extras": {"shape": p.name}});
        if skinned && p.joints.len() == p.positions.len() && p.weights.len() == p.positions.len() {
            let on: Vec<u8> = p.joints.iter().flatten().flat_map(|j| j.to_le_bytes()).collect();
            let by: Vec<u8> = p.weights.iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
            for (name, kind, bytes) in [("JOINTS_0", 5123, on), ("WEIGHTS_0", 5126, by)] {
                let view = push(&mut bin, &bytes, 34962);
                let count = p.positions.len();
                accessors.push(json!({"bufferView": view, "componentType": kind, "count": count, "type": "VEC4"}));
                prim["attributes"][name] = json!(accessors.len() - 1);
            }
        }
        if p.material < m.materials.len() {
            prim["material"] = json!(p.material);
        }
        prims.push(prim);
    }
    let bones = (skinned && !prims.is_empty()).then(|| {
        let (nodes, roots, binds) = super::skeleton::skin(&m.bones, 1);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": binds.len()}));
        bin.extend_from_slice(&binds);
        accessors
            .push(json!({"bufferView": views.len() - 1, "componentType": 5126, "count": nodes.len(), "type": "MAT4"}));
        (nodes, roots, accessors.len() - 1)
    });
    // the materials, their textures by file
    let mut images: Vec<String> = Vec::new();
    let image_of = |t: &str, images: &mut Vec<String>| -> usize {
        images.iter().position(|i| i == t).unwrap_or_else(|| {
            images.push(t.to_owned());
            images.len() - 1
        })
    };
    let materials: Vec<Value> = m
        .materials
        .iter()
        .enumerate()
        .map(|(i, mat)| {
            let mut v = json!({"name": crate::gamedata::marked(&mat.name),
                "extras": {(crate::gamedata::ASSET): name, "name": mat.name, "textures": mat.textures},
                "pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 0.9}});
            let ground = ground_of(mat, seen.get(i));
            let layer = ground.map(|(layer, _)| texture::ground(layer));
            if let Some(alb) = mat.albedo().or(layer.as_deref()) {
                v["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": image_of(alb, &mut images)});
                if let Some((_, times)) = ground.filter(|(_, times)| *times != [1.0, 1.0]) {
                    v["pbrMetallicRoughness"]["baseColorTexture"]["extensions"] = json!({(LAID): {"scale": times}});
                }
                v["extras"]["game_texture"] = json!(alb);
                if let Some([r, g, b]) = seen.get(i).and_then(|s| s.tint) {
                    v["pbrMetallicRoughness"]["baseColorFactor"] = json!([r, g, b, 1.0]);
                }
                // (seen from both sides too, as glTF's default is not: a leaf is one card)
                if seen.get(i).is_some_and(|s| s.cut) {
                    v["alphaMode"] = json!("MASK");
                    v["doubleSided"] = json!(true);
                }
            }
            // (the game's normal maps hold two channels, x and y: a glTF normal map wants three, so it is named in
            // extras only, for the Blender materials to rebuild z from)
            if let Some(n) = mat.normal() {
                v["extras"]["normal"] = json!(n);
            }
            v
        })
        .collect();
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "Longshot.exe mod catalog (made of your own game's model: never ship it)"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"name": name, "extras": {"catalog": 1, "actor": name, (crate::gamedata::ASSET): name}}],
        "materials": materials,
        "images": images.iter().map(|t| json!({"uri": format!("../textures/{t}.png"), "name": t})).collect::<Vec<_>>(),
        "textures": (0..images.len()).map(|i| json!({"source": i, "sampler": 0})).collect::<Vec<_>>(),
        "samplers": [{"wrapS": 10497, "wrapT": 10497}],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    let laid = |m: &Value| m["pbrMetallicRoughness"]["baseColorTexture"]["extensions"].is_object();
    if doc["materials"].as_array().is_some_and(|all| all.iter().any(laid)) {
        doc["extensionsUsed"] = json!([LAID]);
    }
    // (a model with no drawn shape, only effect shells, is a node with no mesh: glTF wants a mesh's primitives)
    if !prims.is_empty() {
        doc["nodes"][0]["mesh"] = json!(0);
        doc["meshes"] = json!([{"name": crate::gamedata::marked(name), "primitives": prims,
            "extras": {(crate::gamedata::ASSET): name}}]);
    }
    if let Some((nodes, roots, binds)) = bones {
        doc["nodes"][0]["skin"] = json!(0);
        doc["skins"] = json!([{"name": crate::gamedata::marked(name), "extras": {(crate::gamedata::ASSET): name},
            "joints": (1..=nodes.len()).collect::<Vec<_>>(), "inverseBindMatrices": binds}]);
        if let Some(all) = doc["nodes"].as_array_mut() {
            all.extend(nodes);
        }
        doc["scenes"][0]["nodes"] = json!(std::iter::once(0).chain(roots).collect::<Vec<_>>());
    }
    packed(&doc, bin)
}

/// A glTF's JSON and bytes as one binary file.
pub(crate) fn packed(doc: &Value, mut bin: Vec<u8>) -> Vec<u8> {
    let mut text = serde_json::to_vec(doc).unwrap_or_default();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

/// The bytes of a picture of that size as RGBA8. None for one with no side, one the decoder does not take, or one with
/// more pixels than `data` bytes can hold in any format (the densest, ASTC 12x12, has nine a byte): a damaged header
/// asks for no memory.
fn rgba_size(width: u32, height: u32, data: usize) -> Option<usize> {
    let pixels = width as usize * height as usize;
    ((1..=16384).contains(&width) && (1..=16384).contains(&height) && pixels <= data.saturating_mul(9))
        .then_some(pixels * 4)
}

/// The game's own texture decoder, from its renderer library. (The modtool's one foreign call: the decoder is the
/// game's C++, loaded by name as the game's host loads it; allowed here only, for this one export.)
struct Renderer {
    _lib: libloading::Library,
    decode: unsafe extern "C" fn(u32, u32, u32, u32, *const u8, u64, *mut u8) -> i32,
}

#[allow(unsafe_code)]
impl Renderer {
    /// The renderer of [`Renderer::places`] that is there and loads (`None`: no game's own). One named that does not is
    /// refused, never passed over for no textures at all.
    fn find(named: Option<&Path>, game: Option<&Path>) -> Result<Option<Self>> {
        let found = Self::places(named, game).into_iter().filter(|p| p.is_file()).find_map(|p| {
            // SAFETY: the game's own renderer library, loaded for its one self-contained decode export (no init
            // runs it: gpu/vk/vk_api.h's lsvk_texture_decode needs no Vulkan and no lsvk_init).
            let lib = unsafe { libloading::Library::new(&p) }.ok()?;
            let decode = unsafe {
                *lib.get::<unsafe extern "C" fn(u32, u32, u32, u32, *const u8, u64, *mut u8) -> i32>(
                    b"lsvk_texture_decode\0",
                )
                .ok()?
            };
            Some(Self { _lib: lib, decode })
        });
        match named {
            Some(n) if found.is_none() => Err(Error::Failed(format!(
                "--renderer {}: not a renderer library that loads here with the game's texture decoder",
                n.display()
            ))),
            _ => Ok(found),
        }
    }

    /// The renderer named (`--renderer`), else only the game's own: the one in the game folder its files were read by (a
    /// build's, `builds/<name>/`), else the one beside the builder itself. No other folder is looked in, so no stray or
    /// older library up the tree or in another runtime is loaded.
    fn places(named: Option<&Path>, game: Option<&Path>) -> Vec<PathBuf> {
        match named {
            // (whole: a bare name would be looked for in the system's library folders)
            Some(n) => vec![std::path::absolute(n).unwrap_or_else(|_| n.to_path_buf())],
            None => game
                .map(Path::to_path_buf)
                .into_iter()
                .chain(std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)))
                .map(|d| d.join(RENDERER))
                .collect(),
        }
    }

    /// Level 0 of a BNTX texture as RGBA8 (`None`: a format the decoder does not take, or data cut short).
    fn decode(&self, format: u32, width: u32, height: u32, gobs: u32, data: &[u8]) -> Option<Vec<u8>> {
        let mut rgba = vec![0u8; rgba_size(width, height, data.len())?];
        // SAFETY: rgba holds width * height * 4 bytes, data its len, as the export asks.
        let r =
            unsafe { (self.decode)(format, width, height, gobs, data.as_ptr(), data.len() as u64, rgba.as_mut_ptr()) };
        (r == 1).then_some(rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;

    #[test]
    fn a_model_s_glb_reads_back() {
        let m = bfres_read::Model {
            materials: vec![bfres_read::Material {
                name: "Mt".into(),
                textures: vec!["Pot_Alb".into(), "Pot_Nrm".into()],
            }],
            primitives: vec![bfres_read::Primitive {
                name: "Shape".into(),
                material: 0,
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: vec![[0.0, 0.0, 1.0]; 3],
                uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                indices: vec![0, 1, 2],
                ..Default::default()
            }],
            ..Default::default()
        };
        let g = glb("Obj_Pot", &m, &[]);
        let (json, bin) = content::assets::gltf::glb(&g).expect("a glb");
        let v: Value = serde_json::from_slice(json).unwrap();
        assert_eq!(v["nodes"][0]["extras"]["catalog"], 1);
        assert_eq!(v["images"][0]["uri"], "../textures/Pot_Alb.png");
        assert_eq!(v["nodes"][0]["name"], "Obj_Pot", "Blender links it by its name");
        for part in ["nodes", "meshes", "materials"] {
            assert_eq!(v[part][0]["extras"]["longshot_catalog"], "Obj_Pot", "{part}");
        }
        assert_eq!(v["meshes"][0]["name"], "longshot_catalog:Obj_Pot");
        assert_eq!(v["materials"][0]["name"], "longshot_catalog:Mt");
        assert_eq!(v["materials"][0]["extras"]["name"], "Mt");
        assert_eq!(v["materials"][0]["extras"]["normal"], "Pot_Nrm");
        assert_eq!(v["materials"][0]["extras"]["game_texture"], "Pot_Alb");
        assert_eq!(v["accessors"][0]["count"], 3);
        assert_eq!(bin.map_or(0, <[u8]>::len) % 4, 0);
        assert_eq!(v["materials"][0]["alphaMode"], Value::Null, "drawn whole");

        // (leaves are cut out by their picture, and what only throws their shadow is not drawn)
        let again = |seen| {
            let g = glb("Obj_Tree", &m, &[seen]);
            serde_json::from_slice::<Value>(content::assets::gltf::glb(&g).expect("a glb").0).expect("JSON")
        };
        let cut = again(material_read::Seen { cut: true, ..Default::default() });
        assert_eq!((&cut["materials"][0]["alphaMode"], cut["meshes"].is_array()), (&json!("MASK"), true));
        let never = material_read::Seen { cut: true, never: true, ..Default::default() };
        assert_eq!(again(never)["meshes"], Value::Null);
        assert!(unseen(&m, &[never]).is_some_and(|w| w.starts_with("nothing of it is drawn")), "and it is said");
        assert_eq!(unseen(&m, &[]), None);
        assert_eq!(unseen(&bfres_read::Model::default(), &[]), None, "no shape read: each says why itself");
    }

    #[test]
    fn a_tint_is_laid_over_the_picture() {
        let wall = bfres_read::Material { name: "Wall".into(), textures: vec!["Wall_Alb".into()] };
        let m = bfres_read::Model { materials: vec![wall], ..Default::default() };
        let tint = |tint| {
            let g = glb("Fake", &m, &[material_read::Seen { tint, ..Default::default() }]);
            let v: Value = serde_json::from_slice(content::assets::gltf::glb(&g).expect("a glb").0).expect("JSON");
            v["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"].clone()
        };
        assert_eq!(tint(Some([1.0, 0.5, 0.25])), json!([1.0, 0.5, 0.25, 1.0]));
        assert_eq!(tint(None), Value::Null);
    }

    #[test]
    fn a_ground_shows_the_layer_the_game_draws_it_with() {
        let mat = |name: &str, textures: &[&str]| bfres_read::Material {
            name: name.into(),
            textures: textures.iter().map(|t| (*t).to_owned()).collect(),
        };
        let m = bfres_read::Model {
            materials: vec![mat("Earth", &["MaterialAlb"]), mat("Path", &["MaterialAlb"]), mat("Wall", &["Wall_Alb"])],
            ..Default::default()
        };
        let on = |layer, times| material_read::Seen { ground: Some((layer, times)), ..Default::default() };
        // (a wall the ground runs up keeps its own colour)
        let seen = [on(6, [1.0, 1.0]), on(29, [3.0, 3.0]), on(6, [1.0, 1.0])];
        let g = glb("Fake", &m, &seen);
        let v: Value = serde_json::from_slice(content::assets::gltf::glb(&g).expect("a glb").0).expect("JSON");
        let uris: Vec<&str> = (0..3).filter_map(|i| v["images"][i]["uri"].as_str()).collect();
        assert_eq!(
            uris,
            ["../textures/MaterialAlb.6.png", "../textures/MaterialAlb.29.png", "../textures/Wall_Alb.png"]
        );
        let laid = |i: usize| &v["materials"][i]["pbrMetallicRoughness"]["baseColorTexture"]["extensions"];
        assert_eq!((laid(0), laid(2)), (&Value::Null, &Value::Null));
        assert_eq!(laid(1)["KHR_texture_transform"]["scale"], json!([3.0, 3.0]));
        assert_eq!(v["extensionsUsed"], json!(["KHR_texture_transform"]));
        let named = ["MaterialAlb", "MaterialAlb", "Wall_Alb", "MaterialAlb.6", "MaterialAlb.29"];
        assert_eq!(pictures(&m, &seen), named, "each layer is written with it");
    }

    /// A model's bones at rest leave each vertex where it is, one carried whole and one by two bones: what a skin wrongly
    /// bound moves as soon as it is opened.
    #[test]
    fn a_model_s_bones_at_rest_move_nothing() {
        use content::assets::bfres::{Bone, Rotation};
        let bone = |name: &str, parent, translation, turn| Bone {
            name: name.into(),
            parent,
            scale: [1.0, 2.0, 1.0],
            rotation: Rotation::Euler(turn),
            translation,
        };
        let m = bfres_read::Model {
            materials: vec![bfres_read::Material { name: "Mt".into(), textures: vec!["A_Alb".into()] }],
            primitives: vec![bfres_read::Primitive {
                positions: vec![[0.5, 0.0, 0.0], [1.0, -2.0, 0.0], [0.0, 1.0, 3.0]],
                normals: vec![[0.0, 1.0, 0.0]; 3],
                uvs: vec![[0.0; 2]; 3],
                indices: vec![0, 1, 2],
                joints: vec![[1, 0, 0, 0], [0, 1, 0, 0], [1, 0, 0, 0]],
                weights: vec![[1.0, 0.0, 0.0, 0.0], [0.25, 0.75, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]],
                ..Default::default()
            }],
            bones: vec![
                bone("Root", None, [0.0, 1.0, 0.0], [0.0, 1.2, 0.0]),
                bone("Head", Some(0), [0.5, 0.25, 0.0], [0.3, 0.0, -0.7]),
            ],
            ..Default::default()
        };
        let g = glb("Npc", &m, &[]);
        let (json, bin) = content::assets::gltf::glb(&g).expect("a glb");
        let (v, bin): (Value, &[u8]) = (serde_json::from_slice(json).unwrap(), bin.unwrap());
        assert_eq!((&v["scenes"][0]["nodes"], &v["skins"][0]["joints"]), (&json!([0, 1]), &json!([1, 2])));
        assert_eq!((&v["nodes"][1]["children"], &v["nodes"][2]["name"]), (&json!([2]), &json!("Head")));
        assert_eq!(v["skins"][0]["name"], crate::gamedata::marked("Npc"), "the skin carries the catalog's mark");
        let at = v["accessors"][v["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize]["bufferView"].as_u64();
        let from = v["bufferViews"][at.unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
        let inverse = |k: usize| -> [[f64; 4]; 4] {
            std::array::from_fn(|c| {
                std::array::from_fn(|r| {
                    let at = from + 64 * k + 16 * c + 4 * r;
                    f64::from(f32::from_le_bytes(bin[at..at + 4].try_into().unwrap()))
                })
            })
        };
        // (a node's own move, as a viewer makes it of the file)
        let moved = |n: &Value, p: [f64; 3]| -> [f64; 3] {
            let f = |k: &str| n[k].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<f64>>();
            let (t, q, s) = (f("translation"), f("rotation"), f("scale"));
            let p = [p[0] * s[0], p[1] * s[1], p[2] * s[2]];
            let cross = |a: [f64; 3], b: [f64; 3]| {
                [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
            };
            let u = [q[0], q[1], q[2]];
            let c = cross(u, p);
            let d = cross(u, [c[0] + q[3] * p[0], c[1] + q[3] * p[1], c[2] + q[3] * p[2]]);
            std::array::from_fn(|k| p[k] + 2.0 * d[k] + t[k])
        };
        let shape = &m.primitives[0];
        for (i, p) in shape.positions.iter().enumerate() {
            let p = p.map(f64::from);
            let mut sum = [0.0; 3];
            for (bone, w) in shape.joints[i].iter().zip(shape.weights[i]).filter(|(_, w)| *w > 0.0) {
                let inv = inverse(usize::from(*bone));
                let mut q: [f64; 3] =
                    std::array::from_fn(|r| (0..3).map(|c| inv[c][r] * p[c]).sum::<f64>() + inv[3][r]);
                for n in (1..=usize::from(*bone) + 1).rev() {
                    q = moved(&v["nodes"][n], q);
                }
                sum = std::array::from_fn(|k| sum[k] + q[k] * f64::from(w));
            }
            assert!((0..3).all(|k| (sum[k] - p[k]).abs() < 1e-5), "vertex {i}: {p:?} lands at {sum:?}");
        }
    }

    #[test]
    fn the_names_are_gathered_from_text_and_glb_but_not_vendor() {
        let s = Scratch::new("catalog-names");
        s.write(
            "m/data/maps/a/make.py",
            "empty(\"Rock\", actor=\"Land_Goron_Prop_A_75\")\ngame_material(\"x\", \"CmnTex_Rock_A_Alb\")",
        );
        s.write("m/vendor/x.js", "Obj_Vendor_Only_A");
        s.write("m/src/catalog/a.ts", "const look = \"Npc_Goron_GON_001\";");
        s.write("m/game/index.json", format!("{{\"catalog\": 1, \"notice\": \"{}\"}}", gamedata::NOTICE));
        s.write("m/game/maps.json", "Obj_Of_A_Catalog_A");
        let w = Needs::of(&s.path().join("m")).words;
        assert!(
            w.contains("Land_Goron_Prop_A_75") && w.contains("CmnTex_Rock_A_Alb") && w.contains("Npc_Goron_GON_001")
        );
        assert!(!w.contains("Obj_Vendor_Only_A"));
        assert!(!w.contains("Obj_Of_A_Catalog_A"), "a catalog's own files are the game's, not the mod's");
    }

    /// BeanBot 9279: a model with large pictures in it has its names read all the same: its JSON alone has the limit.
    #[test]
    fn a_large_model_s_names_are_gathered() {
        let s = Scratch::new("catalog-large");
        let json = br#"{"extras": {"look": "Npc_Fake_Baker"}}  "#;
        let mut glb = b"glTF".to_vec();
        for word in [2u32, 0, json.len() as u32, 0x4E4F_534A] {
            glb.extend_from_slice(&word.to_le_bytes());
        }
        glb.extend_from_slice(json);
        glb.resize(TEXT_MAX as usize + 1, 0);
        s.write("m/large.glb", &glb);
        s.write("m/short.glb", &glb[..24]);
        let w = Needs::of(&s.path().join("m")).words;
        assert_eq!(w, BTreeSet::from(["Npc_Fake_Baker".to_owned()]));
    }

    /// A made-up game with one map: a character placed with a link to its anchor and a rail it walks, its variant and an
    /// actor of another name sharing its schedule file, and the schedule (a default of a place and a walk, a story state under a flag). No
    /// real game's names or bytes.
    pub(super) fn fake_village(v: &Scratch) {
        use content::byml::{Dict, Document, Node};
        let s = |t: &str| Node::String(t.as_bytes().to_vec());
        let dict = |e: Vec<(&str, Node)>| {
            Node::Dict(
                Dict::from_entries(e.into_iter().map(|(k, v)| (k.as_bytes().to_vec(), v)).collect()).expect("dict"),
            )
        };
        let byml =
            |root: Node| Document { big_endian: false, version: 7, root: Some(root) }.write().expect("a document");
        let zs = |b: &[u8]| build_assets::zs::compress(b);
        let h = |n: &str| Node::UInt(content::patch::flag_hash(n.as_bytes()));
        let at = |x: f32, z: f32| Node::Array(vec![Node::Float(x), Node::Float(0.0), Node::Float(z)]);
        let rows = |ids: &[&str]| byml(Node::Array(ids.iter().map(|i| dict(vec![("__RowId", s(i))])).collect()));
        v.write(
            "romfs/RSDB/ActorInfo.Product.110.rstbl.byml.zs",
            zs(&rows(&["Npc_Fake_Child", "Npc_Fake_Child_Later", "Npc_Other_Child", "Npc_Twin", "AnchorAction1"])),
        );
        let map = dict(vec![
            (
                "Actors",
                Node::Array(vec![
                    dict(vec![
                        ("Gyaml", s("Npc_Fake_Child")),
                        ("Hash", Node::UInt64(0x00a1)),
                        ("Translate", at(1.0, 2.0)),
                        (
                            "Links",
                            Node::Array(vec![dict(vec![
                                ("Dst", Node::UInt64(0x00b1)),
                                ("Gyaml", s("Reference")),
                                ("Name", s("Reference")),
                                ("Src", Node::UInt64(0x00a1)),
                            ])]),
                        ),
                        (
                            "Rails",
                            Node::Array(vec![dict(vec![
                                ("Dst", Node::UInt64(0x00c1)),
                                ("Gyaml", s("Reference")),
                                ("Name", s("Reference")),
                            ])]),
                        ),
                    ]),
                    dict(vec![
                        ("Gyaml", s("AnchorAction1")),
                        ("Hash", Node::UInt64(0x00b1)),
                        ("Translate", at(5.0, 6.0)),
                    ]),
                ]),
            ),
            (
                "Rails",
                Node::Array(vec![dict(vec![
                    ("Gyaml", s("Guide")),
                    ("Hash", Node::UInt64(0x00c1)),
                    ("IsClosed", Node::Bool(true)),
                    (
                        "Points",
                        Node::Array(vec![
                            dict(vec![("Hash", Node::UInt64(0x00d1)), ("Translate", at(0.0, 0.0))]),
                            dict(vec![("Hash", Node::UInt64(0x00d2)), ("Translate", at(4.0, 0.0))]),
                            dict(vec![("Hash", Node::UInt64(0x00d3)), ("Translate", at(4.0, 4.0))]),
                        ]),
                    ),
                ])]),
            ),
        ]);
        v.write("romfs/Banc/FakeVillage/FakeVillage_Child_Static.bcett.byml.zs", zs(&byml(map)));
        // (each actor's pack names its schedule file: the character and its variant the same one, the other its own)
        let file = "Component/AIScheduleParam/Npc_Fake_Child.game__component__AIScheduleParam.bgyml";
        for (actor, sched) in [
            ("Npc_Fake_Child", file),
            ("Npc_Fake_Child_Later", file),
            ("Npc_Twin", file),
            ("Npc_Other_Child", "Component/AIScheduleParam/Other.bgyml"),
        ] {
            let param = byml(dict(vec![("Components", dict(vec![("AIScheduleRef", s(sched))]))]));
            let member = format!("Actor/{actor}.engine__actor__ActorParam.bgyml");
            let pack = content::sarc::build(&[(member.as_str(), param.as_slice())]).expect("a pack");
            v.write(&format!("romfs/Pack/Actor/{actor}.pack.zs"), zs(&pack));
        }
        let talk = |row: &str| {
            dict(vec![
                ("$type", s("game__aischedule__OnPlayerTalk")),
                ("EventName", s(&format!("Work/Event/EventSetting/{row}.engine__event__EventSettingParam.gyml"))),
            ])
        };
        let row = |div: &str, kind: Option<&str>, hour: i32, minutes: Option<i32>, arrival: Option<&str>| {
            let mut e = vec![("ActionTimeDivision", h(div)), ("StartTime", Node::Int(hour))];
            if let Some(k) = kind {
                e.push(("ActionType", h(k)));
            }
            if let Some(m) = minutes {
                e.push(("StartTime_Minutes", Node::Int(m)));
            }
            e.push(("Setting", dict(arrival.map(|a| vec![("ArrivalAS", s(a))]).unwrap_or_default())));
            dict(e)
        };
        let schedule = dict(vec![
            (
                "DefaultSchedule",
                dict(vec![
                    (
                        "ActionSchedule",
                        Node::Array(vec![
                            row("Free", Some("Action1"), 6, Some(30), Some("Act_Fake")),
                            row("Free", Some("Wander1"), 18, None, None),
                        ]),
                    ),
                    (
                        "EventEntry",
                        Node::Array(vec![
                            talk("Npc_Fake_Child_D_T"),
                            dict(vec![
                                ("$type", s("game__aischedule__OnNearPlayer")),
                                (
                                    "EventName",
                                    s(
                                        "Work/Event/EventSetting/Npc_Fake_Child_Near.engine__event__EventSettingParam.gyml",
                                    ),
                                ),
                            ]),
                        ]),
                    ),
                ]),
            ),
            (
                "ConditionalSchedule",
                Node::Array(vec![dict(vec![
                    ("ConditionFlag", s("Fake_StoryStep")),
                    ("IsReverseCondition", Node::Bool(true)),
                    ("ActionSchedule", Node::Array(vec![row("Always", None, 0, None, None)])),
                    ("EventEntry", Node::Array(vec![talk("Npc_Fake_Child_Story")])),
                ])]),
            ),
        ]);
        v.write(&format!("romfs/{file}"), byml(schedule));
    }

    #[test]
    fn a_map_s_characters_are_written_with_their_schedules_links_and_rails() {
        let v = Scratch::new("catalog-village");
        fake_village(&v);
        v.write(
            "m/mod.toml",
            crate::testing::toml_of(r#"{"id": "me/m", "name": "M", "version": "1.0.0", "api": "0.1"}"#),
        );
        let mut b = crate::testing::FakeBuilder::new("catalog-village");
        b.version_dir = Some(v.path().to_path_buf());
        let out = v.path().join("out");
        let m = v.path().join("m");
        let (r, text) =
            b.run(&["catalog", &m.to_string_lossy(), "--out", &out.to_string_lossy(), "--maps", "FakeVillage_Child"]);
        assert!(r.is_ok(), "{text}");
        let read =
            |rel: &str| -> Value { serde_json::from_slice(&std::fs::read(out.join(rel)).expect(rel)).expect("JSON") };
        let map = read("game/maps/FakeVillage_Child.json");
        let p = &map["placements"][0];
        assert_eq!(p["actor"], "Npc_Fake_Child");
        assert_eq!(p["links"], json!([{"to": "0x00000000000000b1", "name": "Reference"}]), "its anchor");
        assert_eq!(p["rails"], json!(["0x00000000000000c1"]), "the rail it walks");
        assert_eq!(map["placements"][1]["links"], json!([]));
        assert_eq!(
            map["rails"],
            json!([{"hash": "0x00000000000000c1", "layer": "static", "closed": true, "points": [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0]]}])
        );
        let c = read("game/characters/Npc_Fake_Child.json");
        assert_eq!(c["notice"], crate::gamedata::NOTICE, "made of the player's game: marked");
        assert_eq!(c["file"], "Component/AIScheduleParam/Npc_Fake_Child.game__component__AIScheduleParam.bgyml");
        assert_eq!(
            c["shares"],
            json!(["Npc_Fake_Child", "Npc_Fake_Child_Later", "Npc_Twin"]),
            "every actor of that file, whatever its name; the one with a file of its own is not"
        );
        let d = &c["schedules"][0];
        assert_eq!((&d["state"], &d["condition"], &d["reverse"]), (&json!("default"), &Value::Null, &json!(false)));
        assert_eq!(
            d["rows"],
            json!([
                {"division": "Free", "kind": "Action1", "start": "6:30", "arrival": "Act_Fake"},
                {"division": "Free", "kind": "Wander1", "start": "18:00", "arrival": null}
            ])
        );
        assert_eq!(
            d["events"],
            json!([{"type": "OnPlayerTalk", "row": "Npc_Fake_Child_D_T"}, {"type": "OnNearPlayer", "row": "Npc_Fake_Child_Near"}])
        );
        let story = &c["schedules"][1];
        assert_eq!(
            (&story["state"], &story["condition"], &story["reverse"]),
            (&json!(0), &json!("Fake_StoryStep"), &json!(true))
        );
        assert_eq!(
            story["rows"],
            json!([{"division": "Always", "kind": null, "start": null, "arrival": null}]),
            "it stands where it is placed"
        );
        assert_eq!(story["events"][0]["row"], "Npc_Fake_Child_Story");
        let index = read("index.json");
        assert_eq!(index["characters"]["Npc_Fake_Child"], "game/characters/Npc_Fake_Child.json");
        assert!(!out.join("game/characters/AnchorAction1.json").exists(), "an anchor is no character");
    }

    #[test]
    fn a_run_that_stops_half_way_leaves_its_folder_marked_as_game_data() {
        // (BeanBot 8387 F36: the character's file cannot be written, a folder is in its place: the run fails after the
        // map, and the folder holds the marker index, so the game-data guard still sees what was written)
        let v = Scratch::new("catalog-half");
        fake_village(&v);
        v.write(
            "m/mod.toml",
            crate::testing::toml_of(r#"{"id": "me/m", "name": "M", "version": "1.0.0", "api": "0.1"}"#),
        );
        let mut b = crate::testing::FakeBuilder::new("catalog-half");
        b.version_dir = Some(v.path().to_path_buf());
        let out = v.path().join("out");
        let m = v.path().join("m");
        v.write("out/game/characters/Npc_Fake_Child.json/in-its-place", "");
        let maps = "FakeVillage_Child";
        let (r, text) = b.run(&["catalog", &m.to_string_lossy(), "--out", &out.to_string_lossy(), "--maps", maps]);
        assert!(r.is_err(), "{text}");
        assert!(out.join("game/maps/FakeVillage_Child.json").is_file(), "the first map written");
        let index: Value =
            serde_json::from_slice(&std::fs::read(out.join("index.json")).expect("the marker index")).expect("JSON");
        assert_eq!((&index["notice"], &index["incomplete"]), (&json!(crate::gamedata::NOTICE), &json!(true)));
    }

    /// A made-up game in the folder `at`: actors, each with a model of its own (`Fake.<id>`) of one texture, or, for a
    /// name with `Bad`, a file that is no model, for one with `Half`, a model whose shape `Body` has no vertices.
    pub(super) fn fake_game(v: &Scratch, at: &str, actors: &[&str]) {
        use content::assets::bfres::make;
        use content::byml::{Dict, Document, Node};
        let s = |t: &str| Node::String(t.as_bytes().to_vec());
        let zs = |b: &[u8]| build_assets::zs::compress(b);
        let row = |id: &str| {
            let row = [("__RowId", id), ("ModelProjectName", "Fake"), ("FmdbName", id)];
            Node::Dict(Dict::from_entries(Vec::from(row.map(|(k, t)| (k.as_bytes().to_vec(), s(t))))).expect("a row"))
        };
        let rows = Node::Array(actors.iter().copied().map(row).collect());
        let table = Document { big_endian: false, version: 7, root: Some(rows) }.write().expect("a table");
        v.write(&format!("{at}/romfs/RSDB/ActorInfo.Product.110.rstbl.byml.zs"), zs(&table));
        for a in actors {
            let tex = format!("{a}_Alb");
            let made = make::bfres(a, &format!("Fake.{a}"), &[&tex], &["Root"], 0);
            let model = if a.contains("Bad") {
                b"no model".to_vec()
            } else if a.contains("Half") {
                let body = make::MadeShape {
                    name: "Body",
                    material: 0,
                    bone: 0,
                    vertices: 3,
                    skin: 0,
                    lods: &[3],
                    skinned: &[],
                };
                make::with_shapes(made, "Mt", &[body])
            } else {
                made
            };
            v.write(&format!("{at}/romfs/Model/Fake.{a}.bfres.zs"), zs(&model));
            v.write(&format!("{at}/romfs/Tex/{tex}.bntx.zs"), zs(b"never read: no renderer here"));
        }
    }

    /// A mod's folder `m` in `v`.
    pub(super) fn fake_mod(v: &Scratch) -> String {
        let toml = crate::testing::toml_of(r#"{"id": "me/m", "name": "M", "version": "1.0.0", "api": "0.1"}"#);
        v.write("m/mod.toml", toml);
        v.path().join("m").to_string_lossy().into_owned()
    }

    /// A run of `mod catalog <m> --out <out> <args>`: its index and what it printed.
    fn catalog(b: &crate::testing::FakeBuilder, m: &str, out: &Path, args: &[&str]) -> (Value, String) {
        let out_dir = out.to_string_lossy();
        let (r, text) = b.run(&[&["catalog", m, "--out", &*out_dir][..], args].concat());
        assert!(r.is_ok(), "{r:?}: {text}");
        let index = std::fs::read(out.join("index.json")).expect("the index");
        (serde_json::from_slice(&index).expect("JSON"), text)
    }

    #[test]
    fn a_model_left_out_of_a_run_has_its_textures_again_in_the_next() {
        // (HumanBean 8598: the .glb and its cache key outlive a run without the actor, its index entry does not)
        let v = Scratch::new("catalog-again");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-again");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let entry = |actors: &[&str]| -> (Value, String) {
            let (index, text) = catalog(&b, &m, &out, actors);
            (index["actors"]["Obj_Fake_Pot"].clone(), text)
        };
        let with = ["--actors", "Obj_Fake_Pot"];
        let (first, _) = entry(&with);
        assert_eq!(first["textures"], json!(["Obj_Fake_Pot_Alb"]));
        let (same, text) = entry(&with);
        assert_eq!(same, first);
        assert!(text.contains("0 made, 1 kept"), "in the last index: kept: {text}");
        assert_eq!(entry(&[]).0, Value::Null, "a run without it");
        let (again, text) = entry(&with);
        assert_eq!(again, first, "its textures too");
        assert!(text.contains("1 made, 0 kept"), "read again: {text}");
    }

    #[test]
    fn a_picture_of_an_older_writer_is_not_kept() {
        // (a catalog of a build before the mark: its pictures say nowhere that they are the game's)
        let v = Scratch::new("catalog-unmarked");
        fake_game(&v, "game", &["Obj_Fake_Pot", "Obj_Fake_Jar"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-unmarked");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let with = ["--actors", "Obj_Fake_Pot"];
        let (mut index, _) = catalog(&b, &m, &out, &with);
        let stamp = index["game"].as_str().expect("the game's stamp").to_owned();
        let png = |name: &str| out.join(format!("game/textures/{name}.png"));
        let names = ["Obj_Fake_Pot_Alb", "Obj_Fake_Jar_Alb", "Picked", "Now"];
        for name in names {
            std::fs::write(png(name), b"a picture").expect("written");
        }
        let cache_file = out.join(".cache.json");
        let mut cache: Value = serde_json::from_slice(&std::fs::read(&cache_file).expect("it")).expect("JSON");
        for name in names {
            cache[format!("texture:{name}")] = json!(stamp);
        }
        cache["texture:Now"] = json!(format!("{stamp}:w{}", texture::WRITER));
        cache["texture:../../index"] = json!(stamp);
        std::fs::write(&cache_file, cache.to_string()).expect("written");
        index["taken"] = json!({"texture:Picked": {"files": ["game/textures/Picked.png"], "writer": texture::WRITER}});
        std::fs::write(out.join("index.json"), marked(&index).expect("text")).expect("written");

        let (index, _) = catalog(&b, &m, &out, &with);
        assert!(!png("Obj_Fake_Pot_Alb").exists() && index["textures"].as_object().is_some_and(|t| t.is_empty()));
        assert!(!png("Obj_Fake_Jar_Alb").exists(), "nor one this run does not make again");
        assert!(png("Picked").exists() && png("Now").exists());
    }

    /// HumanBean 8876: a normal install, the game in the builder's `builds/default/`. Its renderer is looked for there,
    /// where the build puts it, and another build of the game in the same place makes the catalog again.
    #[test]
    fn a_normal_install_has_its_renderer_found_and_a_new_build_noticed() {
        let v = Scratch::new("catalog-install");
        let actors = ["Obj_Fake_Pot"];
        fake_game(&v, "version/builds/default", &actors);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-install");
        b.version_dir = Some(v.path().join("version"));
        b.builds_dir = Some(v.path().join("version/builds"));
        let game = v.path().join("version/builds/default");
        let found = b.with(super::super::data::open_game).expect("the game's files");
        assert_eq!(found.game.as_deref(), Some(game.as_path()));
        assert_eq!(Renderer::places(None, found.game.as_deref()).first(), Some(&game.join(RENDERER)));
        let out = v.path().join("out");
        let with = ["--actors", "Obj_Fake_Pot"];
        assert!(catalog(&b, &m, &out, &with).1.contains("1 made, 0 kept"));
        assert!(catalog(&b, &m, &out, &with).1.contains("0 made, 1 kept"), "the same game");
        fake_game(&v, "version/builds/default", &["Obj_Fake_Pot", "Obj_Fake_Jar"]);
        let (_, text) = catalog(&b, &m, &out, &with);
        assert!(text.contains("1 made, 0 kept"), "another build in the same folder: {text}");
    }

    /// HumanBean 8876: `--game` beside a builder that has built a game of its own reads the folder named, and looks for
    /// the renderer in it, its files in its `data/` or not.
    #[test]
    fn the_game_named_is_read_not_the_builder_s_own() {
        let v = Scratch::new("catalog-game");
        fake_game(&v, "version/builds/default", &["Obj_Fake_Pot"]);
        fake_game(&v, "other", &["Obj_Other_Pot"]);
        fake_game(&v, "organized/data", &["Obj_Third_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-game");
        b.version_dir = Some(v.path().join("version"));
        b.builds_dir = Some(v.path().join("version/builds"));
        for (folder, actor) in [("other", "Obj_Other_Pot"), ("organized", "Obj_Third_Pot")] {
            let dir = v.path().join(folder);
            let named = dir.to_string_lossy();
            let out = v.path().join(format!("out-{folder}"));
            let (index, text) = catalog(&b, &m, &out, &["--game", &*named, "--actors", actor]);
            let names: Vec<&String> = index["actors"].as_object().expect("the actors").keys().collect();
            assert_eq!(names, [actor], "{text}");
            // (the builder's own game has this one, the folder named has not)
            let (r, text) = b.run(&["catalog", &m, "--game", &named, "--actors", "Obj_Fake_Pot"]);
            assert!(r.is_err_and(|e| e.to_string().contains("--actors Obj_Fake_Pot: no such actor")), "{text}");
            let found = super::super::data::open_game_at(&dir).expect("the folder's files");
            assert_eq!(found.game.as_deref(), Some(dir.as_path()), "its renderer is looked for there");
        }
        let none = v.path().join("m").to_string_lossy().into_owned();
        let (r, text) = b.run(&["catalog", &m, "--game", &none]);
        assert!(r.is_err_and(|e| e.to_string().contains("no game's files there")), "{text}");
    }

    /// HumanBean 8876: a model the reader refuses is said and passed over; the rest is written, and kept in the next run.
    #[test]
    fn a_model_that_does_not_read_is_said_and_passed_over() {
        let v = Scratch::new("catalog-bad");
        fake_game(&v, "game", &["Obj_Bad_Pot", "Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-bad");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let with = ["--actors", "Obj_Bad_Pot,Obj_Fake_Pot"];
        let (index, _) = catalog(&b, &m, &out, &with);
        assert_eq!(index["actors"]["Obj_Fake_Pot"]["file"], "game/models/Obj_Fake_Pot.glb");
        let said = index["missing"][0].as_str().expect("the bad one said");
        assert!(said.starts_with("Model/Fake.Obj_Bad_Pot.bfres.zs (not read: "), "{said}");
        assert!(catalog(&b, &m, &out, &with).1.contains("0 made, 1 kept"), "the good one kept");
    }

    /// Review of #4534: a shape that does not read is said with its model, at every run, and the model is written.
    #[test]
    fn a_model_that_lost_a_shape_says_so_at_every_run() {
        let v = Scratch::new("catalog-half-model");
        fake_game(&v, "game", &["Obj_Half_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-half-model");
        b.version_dir = Some(v.path().join("game"));
        for run in ["the first run", "the next"] {
            let (index, text) = catalog(&b, &m, &v.path().join("out"), &["--actors", "Obj_Half_Pot"]);
            assert!(text.contains("1 made, 0 kept"), "{run}: {text}");
            assert_eq!(index["actors"]["Obj_Half_Pot"]["file"], "game/models/Obj_Half_Pot.glb", "{run}");
            let said = "Model/Fake.Obj_Half_Pot.bfres.zs (shape Body left out: its vertices are not in the model)";
            assert_eq!(index["missing"][0], said, "{run}");
        }
    }

    /// Review of #4534: a boss's stage is in a folder that is not of its name. It is written like any other map, its
    /// `_Static` placements first, by its name and by `--all-maps`.
    #[test]
    fn a_map_in_a_folder_of_another_name_is_written() {
        let v = Scratch::new("catalog-stage");
        fake_village(&v);
        let village = std::fs::read(v.path().join("romfs/Banc/FakeVillage/FakeVillage_Child_Static.bcett.byml.zs"))
            .expect("the village's placements");
        for layer in ["Static", "Dynamic"] {
            v.write(&format!("romfs/Banc/FakeDream/FakeStage_{layer}.bcett.byml.zs"), &village);
        }
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-stage");
        b.version_dir = Some(v.path().to_path_buf());
        for (args, maps) in [
            (&["--maps", "FakeStage"][..], &["FakeStage"][..]),
            (&["--all-maps"][..], &["FakeStage", "FakeVillage_Child"][..]),
        ] {
            let out = v.path().join(format!("out-{}", maps.len()));
            let (index, text) = catalog(&b, &m, &out, args);
            let names: Vec<&String> = index["maps"].as_object().expect("the maps").keys().collect();
            assert_eq!(names, maps, "{text}");
            assert_eq!(index["missing"], json!([]), "{text}");
            let stage: Value = std::fs::read(out.join("game/maps/FakeStage.json"))
                .map(|b| serde_json::from_slice(&b).expect("JSON"))
                .expect("the stage");
            let layers: Vec<&Value> =
                stage["placements"].as_array().expect("its placements").iter().map(|p| &p["layer"]).collect();
            assert_eq!(layers, ["static", "static", "dynamic", "dynamic"]);
        }
    }

    /// Review of #4534: the maps written from another build of the game are made again from this one, never kept as its
    /// own; one this game has not is said.
    #[test]
    fn another_build_of_the_game_has_its_maps_made_again() {
        let v = Scratch::new("catalog-build");
        fake_village(&v);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-build");
        b.version_dir = Some(v.path().to_path_buf());
        let out = v.path().join("out");
        let map = "game/maps/FakeVillage_Child.json";
        let (first, _) = catalog(&b, &m, &out, &["--maps", "FakeVillage_Child"]);
        let last = r#"{"map": "the last build's", "placements": [{"actor": "Npc_Twin"}]}"#;
        v.write(&format!("out/{map}"), last);
        let (same, _) = catalog(&b, &m, &out, &[]);
        assert_eq!(same["maps"], first["maps"], "the same build: kept as it is");
        assert_eq!(std::fs::read_to_string(out.join(map)).expect("the map"), last);
        // (BeanBot 9279: what a map kept places stays in the index; one that does not read is made again)
        assert_eq!(first["actors"], json!({"AnchorAction1": {"model": null}, "Npc_Fake_Child": {"model": null}}));
        assert_eq!(same["actors"], json!({"Npc_Twin": {"model": null}}));
        v.write(&format!("out/{map}"), "cut sho");
        let (again, _) = catalog(&b, &m, &out, &[]);
        assert_eq!((&again["maps"], &again["actors"]), (&first["maps"], &first["actors"]));

        fake_village(&v); // (its tables written again: another build)
        let (index, text) = catalog(&b, &m, &out, &[]);
        assert!(text.contains("made again, with its maps (1)"), "{text}");
        assert_eq!(index["maps"], first["maps"]);
        assert_eq!(index["characters"], first["characters"]);
        let doc: Value = serde_json::from_slice(&std::fs::read(out.join(map)).expect("the map")).expect("JSON");
        assert_eq!(doc["placements"].as_array().map(Vec::len), Some(2), "read from this build");

        std::fs::remove_dir_all(v.path().join("romfs/Banc/FakeVillage")).expect("a build without that map");
        fake_game(&v, ".", &["Obj_Fake_Pot"]);
        let (index, _) = catalog(&b, &m, &out, &[]);
        assert_eq!((&index["maps"], &index["characters"]), (&json!({}), &json!({})));
        assert_eq!(index["missing"], json!(["map FakeVillage_Child (this game has no such map)"]));
    }

    /// Review of #4534: a run on another game that stops half-way has put some of its models in the place of the first
    /// game's. The first game's next run makes them again.
    #[test]
    fn a_run_on_another_game_that_stops_half_way_leaves_no_model_kept_as_the_first_s() {
        let v = Scratch::new("catalog-two-games");
        fake_game(&v, "one", &["Obj_Fake_Pot"]);
        fake_game(&v, "two", &["Obj_Fake_Pot", "Obj_Fake_Zed"]);
        let m = fake_mod(&v);
        let b = crate::testing::FakeBuilder::new("catalog-two-games");
        let out = v.path().join("out");
        let (one, two) = (v.path().join("one"), v.path().join("two"));
        let on_one = ["--game", &*one.to_string_lossy(), "--actors", "Obj_Fake_Pot"];
        assert!(catalog(&b, &m, &out, &on_one).1.contains("1 made, 0 kept"));
        assert!(catalog(&b, &m, &out, &on_one).1.contains("0 made, 1 kept"));
        // (the second model cannot be written, a folder in its place)
        v.write("out/game/models/Obj_Fake_Zed.glb/in-its-place", "");
        let (out_dir, two) = (out.to_string_lossy(), two.to_string_lossy());
        let (r, text) =
            b.run(&["catalog", &m, "--out", &out_dir, "--game", &two, "--actors", "Obj_Fake_Pot,Obj_Fake_Zed"]);
        assert!(r.is_err(), "{text}");
        let (_, text) = catalog(&b, &m, &out, &on_one);
        assert!(text.contains("1 made, 0 kept"), "the other game's model is not kept as this one's: {text}");
    }

    /// BeanBot 9279: a catalog made of another game keeps none of the first's files: not a picture this run cannot make
    /// (no renderer here), not a model this game has not. A file that is not the catalog's stays, whatever the index says.
    #[test]
    fn another_game_s_files_are_gone_even_where_this_run_writes_none() {
        let v = Scratch::new("catalog-stale");
        fake_game(&v, "one", &["Obj_Fake_Pot", "Obj_Only_One"]);
        fake_game(&v, "two", &["Obj_Fake_Pot", "Obj_Bad_Jar"]);
        let m = fake_mod(&v);
        let b = crate::testing::FakeBuilder::new("catalog-stale");
        let out = v.path().join("out");
        let (one, two) = (v.path().join("one"), v.path().join("two"));
        catalog(&b, &m, &out, &["--game", &*one.to_string_lossy(), "--actors", "Obj_Fake_Pot,Obj_Only_One"]);
        // (the first game's picture, as a renderer makes it, and a model a stopped run of it left unlisted)
        v.write("out/game/textures/Obj_Fake_Pot_Alb.png", "the first game's, longshot_catalog");
        v.write("out/game/models/Obj_Bad_Jar.glb", "the first game's, longshot_catalog");
        v.write("out/game/models/mine.txt", "the author's");
        v.write("beside.glb", "the author's");
        let index = std::fs::read_to_string(out.join("index.json")).expect("the index");
        let odd = r#""textures": {"a": "game/models/../../../beside.glb", "b": "game/models/mine.txt"}"#;
        assert!(index.contains(r#""textures": {}"#), "{index}");
        v.write("out/index.json", index.replace(r#""textures": {}"#, odd));
        let (index, text) =
            catalog(&b, &m, &out, &["--game", &*two.to_string_lossy(), "--actors", "Obj_Fake_Pot,Obj_Bad_Jar"]);
        assert_eq!(index["actors"]["Obj_Fake_Pot"]["textures"], json!(["Obj_Fake_Pot_Alb"]), "{text}");
        assert!(out.join("game/models/Obj_Fake_Pot.glb").is_file(), "this game's");
        for gone in ["textures/Obj_Fake_Pot_Alb.png", "models/Obj_Only_One.glb", "models/Obj_Bad_Jar.glb"] {
            assert!(!out.join("game").join(gone).exists(), "{gone}");
        }
        assert!(out.join("game/models/mine.txt").is_file() && v.path().join("beside.glb").is_file());
    }

    /// BeanBot 9279: the mark `check` and `pack` look for is in an index's first 4 KiB however long the index is, a whole
    /// one's or a stopped run's.
    #[test]
    fn a_long_index_is_marked_near_its_start() {
        let v = Scratch::new("catalog-long");
        let names: Vec<String> = (0..100).map(|i| format!("Obj_Fake_Pot_{i:03}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        fake_game(&v, "game", &names);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-long");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let file = out.join("index.json");
        let long = || std::fs::metadata(&file).expect("the index").len() > 8192;
        catalog(&b, &m, &out, &["--actors", &names.join(",")]);
        let first = |what: &str| {
            let text = std::fs::read_to_string(&file).expect("the index");
            assert!(text.starts_with("{\n  \"notice\": \"longshot mod data"), "{what}: its first field: {:.80}", text);
        };
        assert!(long() && gamedata::is_game_data(&file), "a whole one");
        first("a whole one");
        // (another game's, with many maps; the run then stops at a model it cannot write, a folder in its place)
        let maps: serde_json::Map<String, Value> =
            (0..200).map(|i| (format!("FakeMap_{i:03}"), json!({"file": format!("game/maps/{i}.json")}))).collect();
        let other = json!({"catalog": SHAPE, "game": "another", "maps": maps});
        v.write("out/index.json", marked(&other).expect("its text"));
        std::fs::remove_file(out.join("game/models/Obj_Fake_Pot_000.glb")).expect("the first run's");
        v.write("out/game/models/Obj_Fake_Pot_000.glb/in-its-place", "");
        let (r, text) = b.run(&["catalog", &m, "--out", &out.to_string_lossy(), "--actors", "Obj_Fake_Pot_000"]);
        assert!(r.is_err(), "{text}");
        let index: Value = serde_json::from_slice(&std::fs::read(&file).expect("the index")).expect("JSON");
        assert_eq!(index["incomplete"], json!(true));
        assert!(long() && gamedata::is_game_data(&file), "a stopped run's");
        first("a stopped run's");
    }

    /// A map and a character's schedule that do not read are said, each by its name, and the rest is written.
    #[test]
    fn a_map_or_a_schedule_that_does_not_read_is_said_and_passed_over() {
        let v = Scratch::new("catalog-bad-map");
        fake_village(&v);
        v.write("romfs/Banc/FakeBad/FakeBad_Child_Static.bcett.byml.zs", "no map");
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-bad-map");
        b.version_dir = Some(v.path().to_path_buf());
        let out = v.path().join("out");
        let (index, _) = catalog(&b, &m, &out, &["--maps", "FakeBad_Child,FakeVillage_Child"]);
        let names: Vec<&String> = index["maps"].as_object().expect("the maps").keys().collect();
        assert_eq!(names, ["FakeVillage_Child"]);
        assert_eq!(index["characters"]["Npc_Fake_Child"], "game/characters/Npc_Fake_Child.json");
        let missing = index["missing"].as_array().expect("what is missing");
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].as_str().is_some_and(|s| s.starts_with("map FakeBad_Child (not read: ")), "{missing:?}");
        // (a run that names no map keeps the good one, and still says the bad one)
        let (again, _) = catalog(&b, &m, &out, &[]);
        assert_eq!(again["maps"], index["maps"]);
        assert_eq!(again["missing"], index["missing"], "the bad map said still");

        // (the same folder again, the character's schedule now no document: no stale entry stays for it)
        let file = "Component/AIScheduleParam/Npc_Fake_Child.game__component__AIScheduleParam.bgyml";
        v.write(&format!("romfs/{file}"), "no schedule");
        let (index, _) = catalog(&b, &m, &out, &["--maps", "FakeVillage_Child"]);
        assert_eq!(index["maps"]["FakeVillage_Child"]["placements"], 2);
        assert_eq!(index["characters"], json!({}));
        let said = index["missing"][0].as_str().expect("the character said");
        assert!(said.starts_with("character Npc_Fake_Child (its schedule not read: "), "{said}");
        assert_eq!(index["missing"].as_array().map(Vec::len), Some(2), "the bad map, not named this time, said still");
        let (again, _) = catalog(&b, &m, &out, &[]);
        assert_eq!(again["missing"].as_array().map(Vec::len), Some(2), "both said still: {}", again["missing"]);
        assert!(again["missing"].as_array().is_some_and(|all| all.contains(&index["missing"][0])), "the character too");
        // (named again: said once, not twice)
        let (named, _) = catalog(&b, &m, &out, &["--maps", "FakeBad_Child,FakeVillage_Child"]);
        assert_eq!(named["missing"].as_array().map(Vec::len), Some(2), "{}", named["missing"]);
    }

    /// A name on the command line the game has not is refused by its name, before anything is written.
    #[test]
    fn a_name_the_game_has_not_is_refused_before_anything_is_written() {
        let v = Scratch::new("catalog-slips");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        v.write("not-a-library", "text");
        let file = v.path().join("not-a-library").to_string_lossy().into_owned();
        let mut b = crate::testing::FakeBuilder::new("catalog-slips");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let out_dir = out.to_string_lossy().into_owned();
        for (option, value, said) in [
            ("--actors", "Obj_Fake_Pot,Obj_Fake_Pto", "--actors Obj_Fake_Pto: no such actor"),
            ("--maps", "FakeVillage_Chlid", "--maps FakeVillage_Chlid: no such map"),
            ("--renderer", file.as_str(), "not a renderer library"),
        ] {
            let (r, text) = b.run(&["catalog", &m, "--out", &out_dir, option, value]);
            assert!(r.is_err_and(|e| e.to_string().contains(said)), "{said}: {text}");
            assert!(!out.exists(), "{said}: nothing written");
        }
        // (a texture's name alone is taken too)
        let (index, _) = catalog(&b, &m, &out, &["--actors", "Obj_Fake_Pot_Alb"]);
        assert_eq!(index["actors"], json!({}));
    }

    /// HumanBean 8876: a folder with another tool's `index.json`, `list.jsonl`, `blender.json` or `.cache.json`, or a
    /// `.gitignore` of its own, is refused by every run that writes in it, and left as it is.
    #[test]
    fn a_folder_with_files_of_something_else_is_refused() {
        let v = Scratch::new("catalog-out");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        // (an index that names a file as a catalog's does: it would be removed)
        let data = format!("{{\"data\":1,\"notice\":\"{}\",\"lists\":{{}}}}", gamedata::NOTICE);
        let own = [
            ("data/index.json", data.as_str()),
            ("site/index.json", "{\"actors\": {\"Pot\": {\"file\": \"game/models/Pot.glb\"}}}"),
            ("notes/.gitignore", "/drafts\n"),
            ("scene/blender.json", "{\"actors\": {}}"),
            ("log/list.jsonl", "{\"mine\": 1}\n"),
            ("tool/.cache.json", "{\"pages\": [1]}"),
            ("theme/.cache.json", "{\"theme\": \"dark\"}"),
            ("build/.cache.json", "{\"model:car\": \"v2\"}"),
        ];
        v.write("site/game/models/Pot.glb", "mine");
        v.write("cave.blend", b"BLENDER\0Obj_Fake_Pot\0");
        let blend = v.path().join("cave.blend").display().to_string();
        let mut b = crate::testing::FakeBuilder::new("catalog-out");
        b.version_dir = Some(v.path().join("game"));
        for (file, text) in own {
            v.write(file, text);
            let (name, _) = file.split_once('/').expect("its folder");
            let out = v.path().join(name);
            let count = || std::fs::read_dir(&out).expect("the folder").count();
            let before = count();
            for run in [&["catalog", &*m][..], &["catalog", &m, "--list"], &["catalog", "--for", &blend]] {
                let (r, said) = b.run(&[run, &["--out", &out.to_string_lossy()]].concat());
                assert!(r.is_err_and(|e| e.to_string().contains("not a catalog's")), "{file}, {run:?}: {said}");
                assert_eq!(std::fs::read_to_string(v.path().join(file)).expect("its own"), text, "{run:?}");
                assert_eq!(count(), before, "{file}, {run:?}: nothing written in it");
            }
        }
        assert!(v.path().join("site/game/models/Pot.glb").is_file(), "nothing removed");

        // (one that is there and can't be read is not taken for none: a folder, which no PC reads as a file, and a link to
        // nothing)
        let refused = |name: &str, file: &str| {
            let out = v.path().join(name);
            let (r, said) = b.run(&["catalog", &m, "--list", "--out", &out.to_string_lossy()]);
            assert!(r.is_err_and(|e| e.to_string().contains("or can't be read")), "{file}: {said}");
            assert_eq!(std::fs::read_dir(&out).expect("the folder").count(), 1, "{file}: nothing written beside it");
        };
        for (i, file) in
            ["index.json", "list.jsonl", "blender.json", ".cache.json", ".gitignore"].into_iter().enumerate()
        {
            v.write(&format!("dir{i}/{file}/mine.txt"), "mine");
            refused(&format!("dir{i}"), file);
            #[cfg(unix)]
            {
                std::fs::create_dir(v.path().join(format!("link{i}"))).expect("a folder");
                let link = v.path().join(format!("link{i}/{file}"));
                std::os::unix::fs::symlink("nowhere", link).expect("a link");
                refused(&format!("link{i}"), file);
            }
        }
        assert!(json_of(&v.path().join("dir0/index.json")).is_err(), "nor by a run that is past that");
        assert_eq!(json_of(&v.path().join("dir0/none.json")).expect("none"), Value::Null);
    }

    /// A file of somebody's own under a name the catalog writes in its own folders is never replaced nor removed: the run
    /// says which, and a pick goes on with the rest. Nor is it listed, or the next run would take it for the catalog's.
    #[test]
    fn a_file_of_somebody_s_own_in_its_folders_stays() {
        let v = Scratch::new("catalog-own");
        fake_game(&v, "game", &["Obj_Fake_Pot", "Obj_Fake_Jar"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-own");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let mine = v.write("out/game/models/Obj_Fake_Pot.glb", "mine");
        let picked = v.write("out/game/model-files/Fake.Obj_Fake_Pot.glb", "mine too");
        let out_dir = out.to_string_lossy();
        // (the picks first: after a mod's run that stopped in a new folder, they are refused until one is whole)
        for _ in 0..2 {
            let (index, text) = catalog(&b, &m, &out, &["--take", "model:*"]);
            assert!(
                text.contains("model:Fake.Obj_Fake_Pot (") && text.contains("not written by mod catalog"),
                "{text}"
            );
            assert_eq!(std::fs::read(&picked).expect("it"), b"mine too");
            let taken = index["taken"].as_object().expect("what was taken");
            assert!(taken.contains_key("model:Fake.Obj_Fake_Jar") && !taken.contains_key("model:Fake.Obj_Fake_Pot"));
            let (r, text) = b.run(&["catalog", &m, "--out", &out_dir, "--actors", "Obj_Fake_Pot"]);
            assert!(r.is_err_and(|e| e.to_string().contains("not written by mod catalog")), "{text}");
            assert_eq!(std::fs::read(&mine).expect("it"), b"mine");
        }
        // (one a stopped run wrote and never listed is known by its mark)
        std::fs::write(&mine, glb("Obj_Fake_Pot", &bfres_read::Model::default(), &[])).expect("written");
        let (index, _) = catalog(&b, &m, &out, &["--actors", "Obj_Fake_Pot"]);
        assert_eq!(index["actors"]["Obj_Fake_Pot"]["file"], "game/models/Obj_Fake_Pot.glb");
    }

    /// A catalog's `.cache.json` has the notice, and one from before it had is known by its entries. Another tool's is never
    /// written over, also beside a catalog's index; nor is one that can't be read.
    #[test]
    fn a_cache_is_a_catalog_s_by_its_notice_or_its_entries() {
        let v = Scratch::new("catalog-cache");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-cache");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let with = ["--actors", "Obj_Fake_Pot"];
        let (index, _) = catalog(&b, &m, &out, &with);
        let file = out.join(CACHE);
        let stamp = index["game"].as_str().expect("the game's stamp");
        assert!(gamedata::is_game_data(&file));
        let empty: Value = serde_json::from_str(&kind::noted(&json!({}))).expect("JSON with no entry too");
        assert_eq!(empty, json!({"notice": gamedata::NOTICE}));
        assert!(catalog(&b, &m, &out, &with).1.contains("0 made, 1 kept"), "it reads back");
        let old = json!({"model:Obj_Fake_Pot": format!("{stamp}:w{WRITER}")}).to_string();
        std::fs::write(&file, old).expect("written");
        assert!(catalog(&b, &m, &out, &with).1.contains("0 made, 1 kept"), "an older catalog's");
        assert!(gamedata::is_game_data(&file), "and it has the notice from then on");

        let out_dir = out.to_string_lossy().into_owned();
        let refused = |said: &str| {
            let (r, text) = b.run(&["catalog", &m, "--out", &out_dir, "--actors", "Obj_Fake_Pot"]);
            assert!(r.is_err_and(|e| e.to_string().contains("its .cache.json is not a catalog's")), "{said}: {text}");
        };
        for other in ["{\"theme\": \"dark\"}", "[1]", "not JSON"] {
            std::fs::write(&file, other).expect("written");
            refused(other);
            assert_eq!(std::fs::read_to_string(&file).expect("its own"), other);
        }
        std::fs::remove_file(&file).expect("removed");
        v.write("out/.cache.json/mine.txt", "mine");
        refused("one that can't be read");
        assert!(out.join(".cache.json/mine.txt").is_file());

        let older = [("model:A", "data:16703288:1796397650:w3"), ("texture:B", "1513a6d1:9:1798072693293471584")];
        let text = |all: &[(&str, &str)]| json!(all.iter().copied().collect::<BTreeMap<_, _>>()).to_string();
        assert!(
            old_cache(text(&older).as_bytes()) && old_cache(text(&[("model:A", "0a1b2c3d:12:00ff00ff:w8")]).as_bytes())
        );
        for (key, value) in [("A", older[0].1), ("model:A", "1:2"), ("model:A", "a:2:3:x4"), ("model:A", "a:2:3:w4:5")]
        {
            assert!(!old_cache(text(&[older[1], (key, value)]).as_bytes()), "{key} {value}");
        }
    }

    /// A texture's header that says more pixels than its data can hold asks for no memory.
    #[test]
    fn a_picture_s_size_is_bounded_by_its_data() {
        assert_eq!(rgba_size(64, 64, 64 * 64 * 4), Some(64 * 64 * 4), "plain");
        assert_eq!(rgba_size(144, 144, 144 * 16), Some(144 * 144 * 4), "ASTC 12x12, the densest");
        assert_eq!(rgba_size(16384, 16384, 4096), None);
        assert_eq!((rgba_size(0, 4, 64), rgba_size(4, 0, 64), rgba_size(16385, 1, 1 << 20)), (None, None, None));
    }

    /// A repository never takes the catalog: `--out` in one is refused, in a worktree's too, and git is told to pass over
    /// the folder wherever it is moved to.
    #[test]
    fn a_folder_in_a_git_repository_is_refused_and_a_catalog_tells_git_to_pass_it_over() {
        let v = Scratch::new("catalog-git");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-git");
        b.version_dir = Some(v.path().join("game"));
        v.write("cave.blend", b"BLENDER\0Obj_Fake_Pot\0");
        let blend = v.path().join("cave.blend").display().to_string();
        v.write("cloned/.git/HEAD", "");
        v.write("worktree/.git", "gitdir: elsewhere");
        #[cfg(unix)]
        std::os::unix::fs::symlink(v.path().join("cloned"), v.path().join("link")).expect("a link to it");
        let places = if cfg!(unix) { &["cloned", "worktree", "link"][..] } else { &["cloned", "worktree"] };
        for place in places {
            let out = v.path().join(place).join("art/catalog");
            for run in [&["catalog", &*m][..], &["catalog", &m, "--list"], &["catalog", "--for", &blend]] {
                let (r, text) = b.run(&[run, &["--out", &out.to_string_lossy()]].concat());
                assert!(r.is_err_and(|e| e.to_string().contains("inside the git repository")), "{place}: {text}");
                assert!(!out.exists(), "nothing written");
            }
        }
        let out = v.path().join("mine");
        assert!(b.run(&["catalog", &m, "--out", &out.to_string_lossy()]).0.is_ok());
        assert_eq!(std::fs::read_to_string(out.join(".gitignore")).expect("its .gitignore"), "*\n");
        // (a home folder kept in git: the default folder is in it, and passed over)
        std::fs::write(b.cache.path().join(".git"), "").expect("a repository around the cache");
        let (r, text) = b.run(&["catalog", &m]);
        assert!(r.is_ok(), "{text}");
        assert!(b.cache.path().join("catalog/me.m/.gitignore").is_file());
    }

    /// Review of #4534: `--out ../catalog` from inside the mod is beside it, not in it. A link into a mod is in it.
    #[test]
    fn a_folder_beside_the_mod_is_taken_and_a_link_into_it_refused() {
        let v = Scratch::new("catalog-beside");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        let m = fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-beside");
        b.version_dir = Some(v.path().join("game"));
        let beside = format!("{m}/../beside");
        assert!(b.run(&["catalog", &m, "--out", &beside]).0.is_ok());
        assert!(v.path().join("beside/index.json").is_file());
        let refused = |out: &str| {
            let (r, text) = b.run(&["catalog", &m, "--out", out]);
            assert!(r.is_err_and(|e| e.to_string().contains("inside the mod")), "{out}: {text}");
        };
        refused(&format!("{m}/a/../b"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&m, v.path().join("link")).expect("a link to the mod");
            refused(&v.path().join("link/catalog").to_string_lossy());
            // (one to a folder of the mod's: only where it really is tells)
            std::fs::create_dir_all(Path::new(&m).join("art")).expect("the mod's folder");
            std::os::unix::fs::symlink(Path::new(&m).join("art"), v.path().join("art")).expect("a link into the mod");
            refused(&v.path().join("art/catalog").to_string_lossy());
            // (BeanBot 9279: a link among the catalog's own folders)
            for linked in ["game", "game/textures"] {
                let out = v.path().join(format!("out-{}", linked.len()));
                std::fs::create_dir_all(out.join(linked).parent().expect("its folder")).expect("the folder");
                std::os::unix::fs::symlink(&m, out.join(linked)).expect("a link to the mod");
                let (r, text) = b.run(&["catalog", &m, "--out", &out.to_string_lossy()]);
                assert!(r.is_err_and(|e| e.to_string().contains(&format!("its {linked} is a link"))), "{text}");
                assert!(!out.join("index.json").exists(), "nothing written");
            }
        }
    }

    /// BeanBot 9288: a link made in the folder after the run began: nothing is written or removed through it, and a link
    /// under the name a file is first written by is replaced, never followed.
    #[cfg(unix)]
    #[test]
    fn a_link_made_during_a_run_leads_nothing_out() {
        use std::os::unix::fs::symlink;
        let v = Scratch::new("catalog-links");
        let m = fake_mod(&v);
        let kept = v.write("m/a.glb", "the mod's");
        // (the whole folder a link into a mod by the time it is opened)
        symlink(&m, v.path().join("late")).expect("a link to the mod");
        assert!(Folder::open(&v.path().join("late")).is_err_and(|e| e.to_string().contains("inside the mod")));
        assert!(!v.path().join("m/game").exists(), "nothing made in it");
        let out = v.path().join("out");
        let folder = Folder::open(&out).expect("the folder");
        folder.put("game/models/a.glb", b"one").expect("written");
        symlink(&kept, out.join("game/models/.b.glb.part")).expect("a link");
        folder.put("game/models/b.glb", b"two").expect("written");
        assert_eq!(std::fs::read(out.join("game/models/b.glb")).expect("it"), b"two");
        assert_eq!(std::fs::read(&kept).expect("the mod's"), b"the mod's");
        for linked in ["game/models", "game"] {
            std::fs::remove_dir_all(out.join(linked)).expect("the folder");
            symlink(v.path().join("m"), out.join(linked)).expect("a link to the mod");
            v.write("m/models/a.glb", "the mod's");
            for r in [folder.put("game/models/a.glb", b"three"), folder.forget("game/models/a.glb")] {
                assert!(r.is_err_and(|e| e.to_string().contains("a link leads out")), "{linked}");
            }
            for file in ["m/a.glb", "m/models/a.glb"] {
                assert_eq!(std::fs::read(v.path().join(file)).expect(file), b"the mod's", "{linked}");
            }
            std::fs::remove_file(out.join(linked)).expect("the link");
            std::fs::create_dir_all(out.join("game/models")).expect("the folder again");
        }
    }

    #[test]
    fn a_schedule_s_hashes_are_read_by_their_names() {
        let h = |n: &str| content::patch::flag_hash(n.as_bytes());
        assert_eq!(schedule_name(h("Noon")), "Noon");
        assert_eq!(schedule_name(h("Action9")), "Action9");
        assert_eq!(schedule_name(h("Wander2")), "Wander2");
        assert_eq!(schedule_name(0x1234_5678), "0x12345678", "a name not known: its hash");
        assert_eq!(
            event_row(&json!("Work/Event/EventSetting/Npc_A_D_T.engine__event__EventSettingParam.gyml")),
            json!("Npc_A_D_T")
        );
        assert_eq!(hash_of(&json!("12165388530348294305")), Some(12_165_388_530_348_294_305));
        assert_eq!(hash_of(&json!("0x00a1")), Some(0xa1));
    }

    /// A meeting's `TargetAction` is a list of action hashes in the game's schedules (an `OnActorGathering` entry:
    /// `[Action5]`), each read by its name.
    #[test]
    fn a_meeting_s_target_actions_are_read_by_their_names() {
        let h = |n: &str| u64::from(content::patch::flag_hash(n.as_bytes()));
        let schedule = json!({"EventEntry": [{
            "$type": "game__aischedule__OnActorGathering",
            "TalkEventName": "Work/Event/EventSetting/Npc_A_GT.engine__event__EventSettingParam.gyml",
            "NearEventName": "Work/Event/EventSetting/Npc_A_GN.engine__event__EventSettingParam.gyml",
            "TargetAction": [h("Action5"), h("Wander1")],
            "TargetActor": "Npc_B",
        }]});
        let ev = &schedule_json(&schedule, json!("default"))["events"][0];
        assert_eq!(ev["type"], "OnActorGathering");
        assert_eq!(ev["targetAction"], json!(["Action5", "Wander1"]), "each of the list's, by its name");
        assert_eq!(ev["targetActor"], "Npc_B");
    }
}
