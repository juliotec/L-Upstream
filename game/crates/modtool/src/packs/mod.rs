//! Profile-scoped mod packs. Release files are immutable. The working list is an ordinary mod profile.
mod catalog;
mod disk;
mod format;
mod merge;
mod versions;

use crate::args::Args;
use crate::error::{Error, Result};
use crate::profile::{self, Entry, Pin, Profile};
use crate::{BuilderCx, Out, OutputMode, net, repo, service, sources};
use api::manifest::{ModManifest, Version};
use build_base::fsx;
use disk::{installed, metadata, write_json};
use format::{Manifest, Member, Package};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Failed(e.to_string())
}
fn read(p: &Path) -> Result<Vec<u8>> {
    fs::read(p).map_err(|e| Error::io(p, e))
}
fn required<'a>(a: &'a Args, name: &str) -> Result<&'a str> {
    a.value(name).ok_or_else(|| Error::Usage(format!("expected {name}")))
}

/// Parent profile of an installed mod pack, for the settings and environment shared with it.
#[must_use]
pub fn parent(dir: &Path) -> Option<&Path> {
    let root = dir.parent()?;
    (root.file_name()? == "modpacks" && dir.join("modpack.json").is_file()).then(|| root.parent()).flatten()
}

/// The program id of the game a profile (or a mod pack's profile) is for; none: the default game.
#[must_use]
pub fn title(dir: &Path) -> Option<String> {
    game(dir).title
}

/// The game a profile (or a mod pack's profile) plays.
#[must_use]
pub fn game(dir: &Path) -> game_files::code_mods::PlayedGame {
    let profile = parent(dir).unwrap_or(dir);
    let file = launcher_profile::Profile::read(&profile.join(launcher_profile::FILE)).ok();
    game_files::code_mods::PlayedGame {
        title: file.as_ref().and_then(|f| f.title()),
        build: file.and_then(|f| f.game_build()),
    }
}

/// Resolve a single installed pack folder, with no traversal or links.
pub fn resolve(profile: &Path, name: &str) -> Result<PathBuf> {
    if name.starts_with('.') || name.contains(['/', '\\']) || content::archive::check_file_name(name).is_err() {
        return Err(failed("expected an installed pack folder name"));
    }
    let root = profile.join("modpacks");
    let dir = root.join(name);
    for path in [&root, &dir] {
        if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(failed(format!("not an installed pack: {name}")));
        }
    }
    metadata(&dir)?;
    if !dir.join("profile.json").is_file() {
        return Err(failed("missing pack profile"));
    }
    Ok(dir)
}

/// The installed packs a campaign reuses (`[campaign] uses`, docs/modding/campaigns.md#reusing-a-mod-pack), their
/// folders in `uses`' order, beside the pack `dir` (its parent profile's `modpacks/`): a `local.<slug>` by its folder,
/// a released one by its `modpack.json`'s `origin.id`, the newest `origin.version` the range takes. One level only: a
/// reused pack's own `uses` is not followed. `Err`: the first one missing, said for the player ("Needs the mod pack
/// <id> <range>: install or update it").
pub fn uses_of(dir: &Path, uses: &[api::manifest::PackUse]) -> std::result::Result<Vec<PathBuf>, String> {
    let own = parent(dir).unwrap_or(dir);
    let folders = disk::folders(own).unwrap_or_default();
    let mut out = Vec::new();
    for u in uses {
        let need = || {
            let range = u.version.as_deref().map(|r| format!(" {r}")).unwrap_or_default();
            format!("Needs the mod pack {}{range}: install or update it", u.pack)
        };
        let found = if u.pack.starts_with("local.") {
            folders.iter().find(|f| f.file_name().is_some_and(|n| n == u.pack.as_str()) && f.as_path() != dir).cloned()
        } else {
            let range = u.version.as_deref().and_then(api::manifest::pack_range);
            folders
                .iter()
                .filter(|f| f.as_path() != dir)
                .filter_map(|f| {
                    let data = metadata(f).ok()?;
                    (data["origin"]["id"] == u.pack.as_str()).then_some(())?;
                    let v = data["origin"]["version"].as_str().and_then(versions::number)?;
                    range.as_ref().is_none_or(|r| r.takes(v)).then(|| (v, f.clone()))
                })
                .max_by(|a, b| a.0.cmp(&b.0))
                .map(|(_, f)| f)
        };
        out.push(found.ok_or_else(need)?);
    }
    Ok(out)
}

/// The packs the campaign of the pack `dir` reuses ([`uses_of`]), its mods' files read with the store at `store`
/// (the builder's `<cache>/mods`): empty for no pack, no campaign or no `uses`. `Err` as [`uses_of`]'s.
pub fn pack_uses(dir: &Path, store: &Path) -> std::result::Result<Vec<PathBuf>, String> {
    if parent(dir).is_none() {
        return Ok(Vec::new());
    }
    let Ok(list) = Profile::read(dir) else { return Ok(Vec::new()) };
    let s = mod_store::Store::at(store.to_path_buf());
    let mods = running(&s, dir, &list);
    playing(&mods).and_then(|m| m.campaign.as_ref()).map_or_else(|| Ok(Vec::new()), |c| uses_of(dir, &c.uses))
}

/// The manifests of the mods on in the list of the pack `dir`, in its order, each of the copy the game runs
/// ([`profile::files_run`]).
fn running(s: &mod_store::Store, dir: &Path, list: &Profile) -> Vec<ModManifest> {
    let found = code_mods::find(dir, None);
    let of = |e: &Entry| profile::files_run(s, dir, &found, e).and_then(|f| profile::manifest_of(&f)).ok();
    list.mods().iter().filter(|e| e.on()).filter_map(of).collect()
}

/// The campaign played of `mods`, a list's mods on in its order: the first one, those that ask to load last (`order`)
/// after the others, as the game sorts its list and the build takes one (`code_mods::find`).
fn playing(mods: &[ModManifest]) -> Option<&ModManifest> {
    let on = || mods.iter().filter(|m| m.campaign.is_some());
    on().find(|m| !m.loads_last).or_else(|| on().next())
}

/// Check the actual installed builder before preparing a pack or starting it from the command line.
pub fn require_fit(cx: &BuilderCx<'_>) -> Result<()> {
    let report = versions::fits(cx, &profile::dir_of(cx)?, &Args::default(), &[])?;
    let row = &report["versions"][0];
    if row["fits"] != true {
        return Err(failed(row["reason"].as_str().unwrap_or("pack is incompatible")));
    }
    Ok(())
}

/// Pin a prepared game folder only once the build succeeded: `stamp`, of its code mods, and the folder itself, by its path
/// in the version's `builds`.
pub fn remember(dir: &Path, version: &Path, stamp: Option<&str>, played: bool) -> Result<()> {
    let _guard = profile::edit_lock(dir)?;
    let mut data = metadata(dir)?;
    let record = fs::read(version.join("version.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let name = record
        .as_ref()
        .and_then(|r| r["id"].as_str())
        .or_else(|| version.file_name().and_then(|s| s.to_str()))
        .unwrap_or_default();
    let folder = game_files::code_mods::game_folder(Path::new(""), &game(dir), stamp);
    let folder: Vec<_> = folder.iter().map(|p| p.to_string_lossy()).collect();
    data["build"] =
        json!({"version":name,"stamp":stamp.unwrap_or(game_files::code_mods::DEFAULT_BUILD),"folder":folder.join("/")});
    // A launcher may still cancel installation after a successful build.
    // Leave its selection alone until registration or an actual start.
    if played {
        data["version"] = json!(name);
        data["played"] = json!(sources::now());
    }
    write_json(dir, &data)
}

/// The installed packs of the player's profile, as the game lists them (the channel's `packs`: a story chooser's
/// choices). `active`: the pack this start plays (its folder), `null` for the player's own profile. Each pack: `folder`,
/// `name`, `summary` (its release's; a local pack's none), whether it `fits` this version (and `why` not), and its
/// `campaign` (`id`, `title`, `description`) when one of its mods carries `[campaign]` (of several, the one played): a
/// mod of the pack's list, read from its files (a pack's mods from a dev run's folders are not in its list, so not
/// read). A pack that does not read is left out. Reads only: the game names no folder here.
pub fn listing(cx: &BuilderCx<'_>) -> Result<Value> {
    let dir = profile::dir_of(cx)?;
    let own = parent(&dir).unwrap_or(&dir).to_path_buf();
    let active = parent(&dir).and_then(|_| dir.file_name()?.to_str().map(str::to_owned));
    let mut rows = Vec::new();
    for folder in disk::folders(&own)? {
        let Ok(data) = metadata(&folder) else { continue };
        let Some(name) = folder.file_name().and_then(|s| s.to_str()) else { continue };
        let release = fs::read(folder.join("release/modpack.toml")).ok().and_then(|b| Manifest::parse(&b, false).ok());
        let mut row = json!({
            "folder": name,
            "name": data["name"],
            "summary": release.as_ref().map(|m| m.summary.clone()),
        });
        let cx_pack = BuilderCx {
            profile_dir: Some(folder.clone()),
            game_input: cx.game_input.clone(),
            version_dir: cx.version_dir.clone(),
            builds_dir: cx.builds_dir.clone(),
            release: cx.release.clone(),
            cache_dir: cx.cache_dir.clone(),
            output: cx.output,
            play: cx.play,
            confirm: cx.confirm,
        };
        match versions::fits(&cx_pack, &folder, &Args::default(), &[]) {
            Ok(report) if report["versions"][0]["fits"] == true => row["fits"] = json!(true),
            Ok(report) => {
                row["fits"] = json!(false);
                row["why"] = report["versions"][0]["reason"].clone();
            }
            Err(e) => {
                row["fits"] = json!(false);
                row["why"] = json!(e.to_string());
            }
        }
        row["campaign"] = Value::Null;
        if let Ok(list) = Profile::read(&folder) {
            let mods = running(&profile::store(&cx_pack), &folder, &list);
            if let Some(m) = playing(&mods)
                && let Some(c) = &m.campaign
            {
                let summary = release.as_ref().map(|r| r.summary.clone()).unwrap_or_default();
                row["campaign"] = json!({
                    "id": m.id,
                    "title": if c.title.is_empty() { data["name"].clone() } else { json!(c.title) },
                    "description": if c.description.is_empty() { summary } else { c.description.clone() },
                });
            }
        }
        rows.push(row);
    }
    Ok(json!({ "active": active, "packs": rows }))
}

/// Options taking a value. The outer CLI skips their values while extracting profile and output flags.
pub const OPTIONS: &[&str] = &[
    "--name",
    "--icon",
    "--id",
    "--version",
    "--description",
    "--long-description",
    "--summary",
    "--longshot",
    "--out",
    "--pack",
    "--sha256",
    "--keep",
    "--start-slot",
    "--tag",
    "--source",
    "--version-info",
    "--versions",
    "--mod-dir",
    "--author",
    "--license",
    "--screenshot",
    "--source-code",
];

pub(crate) fn run(command: &str, args: &[OsString], cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse(
        command,
        args,
        &["--check-index", "--presets", "--from-profile", "--with-saves", "--yes", "--copy", "--refresh"],
        OPTIONS,
    )?;
    let verb = if command == "modpack" { a.plain.first().map(String::as_str).unwrap_or("list") } else { command };
    let words = &a.plain[usize::from(command == "modpack" && !a.plain.is_empty())..];
    let arg =
        || words.first().map(String::as_str).ok_or_else(|| Error::Usage(format!("{verb} needs a file, id or folder")));
    let dir = profile::dir_of(cx)?;
    let pack = || resolve(&dir, arg()?);
    let data = match verb {
        "version-info" => versions::current(cx, a.value("--version")),
        "fits" => versions::fits(cx, &dir, &a, words)?,
        "check" => {
            let p = disk::file(Path::new(arg()?), a.has("--check-index"))?;
            p.check_asset_patches()?;
            let (unchecked, games) = versions::check(cx, &p, &a)?;
            let mut v = p.summary();
            v["games"] = json!(games);
            if !unchecked.is_empty() {
                v["unchecked"] = json!(unchecked);
            }
            v
        }
        "search" | "show" => catalog::search(cx, &a, words, verb == "show")?,
        "list" => catalog::list(cx, &dir, &a, out)?,
        "new" | "duplicate" => {
            let src = if verb == "duplicate" {
                Some(pack()?)
            } else if a.has("--from-profile") {
                Some(dir.clone())
            } else {
                None
            };
            disk::new(&dir, src.as_deref(), &a)?
        }
        "export" => disk::export(cx, &pack()?, &a, out)?,
        "remove" => {
            if !a.has("--yes") {
                return Err(Error::Usage("remove needs --yes (also removes the pack's saves)".into()));
            }
            let _guard = disk::lock(&dir)?;
            disk::remove(&pack()?)?;
            json!({"removed":arg()?})
        }
        "set" | "reset" => {
            let folder = pack()?;
            // (GameBanana's files fetched before the locks: see merge::prefetch)
            let prefetched = match (verb == "reset").then(|| disk::release(&folder)) {
                Some(Ok(p)) => merge::prefetch(cx, &dir, &folder, &p, &a, verb),
                _ => merge::Prefetched::default(),
            };
            let _guard = disk::lock(&dir)?;
            let _save = disk::saves_lock(&folder)?;
            if verb == "reset" {
                let p = disk::release(&folder)?;
                merge::apply(cx, &dir, &folder, &p, &a, merge::Op { verb, source: "", prefetched })?
            } else {
                let _edit = profile::edit_lock(&folder)?;
                let mut data = metadata(&folder)?;
                if let Some(v) = a.value("--version") {
                    data["version"] = json!(v);
                }
                if let Some(v) = a.value("--start-slot") {
                    if v.is_empty() {
                        data.as_object_mut().unwrap().remove("start_slot");
                    } else if v
                        .strip_prefix("slot_")
                        .is_some_and(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
                    {
                        data["start_slot"] = json!(v);
                    } else {
                        return Err(failed("invalid start slot"));
                    }
                }
                write_json(&folder, &data)?;
                installed(&folder)?
            }
        }
        "install" | "update" | "plan" => {
            let catalog::Download { pack: p, source, withdrawn, withdrawn_mods } = catalog::obtain(cx, arg()?, &a)?;
            if a.value("--sha256").is_some_and(|s| s != p.hash) {
                return Err(failed("the pack changed since review"));
            }
            let choose = || -> Result<(Vec<PathBuf>, PathBuf)> {
                let matches = disk::matching(&dir, &p.manifest.id)?;
                let folder = if let Some(name) = a.value("--pack") {
                    if verb == "install" {
                        return Err(failed("use update to change a pack"));
                    }
                    resolve(&dir, name)?
                } else if verb != "install"
                    && matches.len() == 1
                    && !a.has("--copy")
                    && (verb == "update"
                        || metadata(&matches[0])?["origin"]["version"].as_str().and_then(versions::number)
                            < versions::number(&p.manifest.version))
                {
                    matches[0].clone()
                } else {
                    if verb == "update" || verb == "install" && !matches.is_empty() && !a.has("--copy") {
                        return Err(failed("choose update --pack FOLDER or install --copy"));
                    }
                    disk::available(&dir, &p.manifest.id.replace('/', "."))?
                };
                Ok((matches, folder))
            };
            // (GameBanana's files fetched before the locks, into the folder chosen as it is now: see merge::prefetch)
            let prefetched = match (verb != "plan").then(choose) {
                Some(Ok((_, folder))) => merge::prefetch(cx, &dir, &folder, &p, &a, verb),
                _ => merge::Prefetched::default(),
            };
            let _guard = if verb == "plan" { None } else { Some(disk::lock(&dir)?) };
            let (matches, folder) = choose()?;
            let _save = if verb == "update" { Some(disk::saves_lock(&folder)?) } else { None };
            let mut result = merge::apply(cx, &dir, &folder, &p, &a, merge::Op { verb, source: &source, prefetched })?;
            result["withdrawn"] = json!(withdrawn);
            if let Some(ids) = result["withdrawn_mods"].as_array_mut() {
                for id in withdrawn_mods {
                    if !ids.iter().any(|v| v == &id) {
                        ids.push(json!(id));
                    }
                }
            }
            result["existing"] = json!(matches.iter().filter_map(|p| p.file_name()?.to_str()).collect::<Vec<_>>());
            result
        }
        _ => return Err(Error::Usage(format!("unknown modpack command {verb}"))),
    };
    if cx.output == OutputMode::Text {
        out.line(serde_json::to_string_pretty(&data).map_err(failed)?);
    }
    out.result(data);
    Ok(())
}

#[cfg(test)]
mod tests;
