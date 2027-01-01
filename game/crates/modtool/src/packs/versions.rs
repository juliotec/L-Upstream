//! Resolve with the same versions, API and features as a game, including a release not yet installed.
use super::*;
use crate::handle::resolve::longshot_name;
use api::loader::resolve::{self, Input, ListEntry, OffReason};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Info {
    version: String,
    api: String,
    features: Vec<String>,
    game_build: Option<String>,
    system_mods: Option<std::collections::BTreeMap<String, String>>,
    /// The other games it supports, by their packages' ids; none in the report of a Longshot from before them.
    by_game: Option<std::collections::BTreeMap<String, GameInfo>>,
}

/// What a mod for one game is judged by: `game_build` and `features` are the default game's.
#[derive(Clone, Deserialize, Serialize)]
struct GameInfo {
    build: String,
    features: Vec<String>,
}

/// The build the package `game` is made for, as a report gives it.
fn short_build(game: &games::Game) -> &str {
    &game.builds[0][..8]
}

// A system dependency belongs to the target builder. No pack may bundle a system mod.
fn systems() -> &'static std::collections::BTreeMap<String, String> {
    static SYSTEMS: std::sync::OnceLock<std::collections::BTreeMap<String, String>> = std::sync::OnceLock::new();
    SYSTEMS.get_or_init(|| {
        use api::system::built::{SYSTEM_FILES, SYSTEM_MODS, SYSTEM_ON};
        let mut versions = std::collections::BTreeMap::new();
        for (_, _, m) in api::system::native_ok() {
            versions.insert(m.id.to_string(), m.version.to_string());
        }
        for (entry, files) in SYSTEM_MODS.iter().zip(SYSTEM_FILES.iter()) {
            if entry.flags & SYSTEM_ON != 0
                && let Some((_, bytes)) = files.iter().find(|(path, _)| *path == "mod.toml")
                && let Ok(m) = api::manifest::parse_toml(bytes, api::manifest::Reader::System)
            {
                versions.insert(m.id, m.version.to_string());
            }
        }
        versions
    })
}

pub(super) fn current(cx: &BuilderCx<'_>, version: Option<&str>) -> Value {
    let local = cx.version_dir.as_deref().and_then(|dir| {
        let record =
            fs::read(dir.join("version.json")).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        record
            .as_ref()
            .and_then(|r| r["version"].as_str())
            .map(str::to_owned)
            // (a release's number or a nightly's whole name; a build of a checkout's says neither)
            .or_else(|| {
                let name = longshot_name(&crate::mods_state::Places::of(cx, cx.profile_dir.clone()))?;
                match resolve::release_of(&name) {
                    resolve::UNRELEASED => resolve::nightly_of(&name).map(|_| name),
                    release => Some(release.to_string()),
                }
            })
    });
    let default = &games::games()[0];
    let by_game: std::collections::BTreeMap<_, _> = games::games()[1..]
        .iter()
        .map(|g| (g.id.as_str(), GameInfo { build: short_build(g).to_owned(), features: features(g) }))
        .collect();
    json!({"version":version.or(local.as_deref()).unwrap_or("main"),"api":api::bindings::API_VERSION,"features":features(default),"system_mods":systems(),"game_build":short_build(default),"games":games::list(),"by_game":by_game})
}

/// The features a player's `game` of the supported build has with this release, as the game judges them at its start
/// ([`api::services::features::present`]). No game runs here, so the stand-in host poses as that build: its id, which
/// places the sites its site table names, and the named locations the site tables give it, which the lift checks the
/// game has. It does so on a thread of its own, leaving the caller's stand-in as it was.
fn features(game: &games::Game) -> Vec<String> {
    let build = game.builds[0].as_str();
    std::thread::scope(|s| {
        s.spawn(|| {
            host_sys::fake::set_build("", build);
            game_core::locations::fake::set_for_build(build);
            api::services::features::present(
                true,
                api::services::host::Drawn {
                    prompts: true,
                    effects: true,
                    world: true,
                    models: true,
                    programs: true,
                    coat: true,
                },
                &game_code::parts_of(&game.id),
            )
        })
        .join()
    })
    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

pub(super) fn number(s: &str) -> Option<Version> {
    Version::parse(s.trim_start_matches('v'), false)
}

fn reports(a: &Args) -> Result<Vec<Info>> {
    a.values("--version-info").map(|path| serde_json::from_slice(&read(Path::new(path))?).map_err(failed)).collect()
}

fn portable(mods: &[ModManifest]) -> Vec<ModManifest> {
    let mut portable = mods.to_vec();
    for m in &mut portable {
        m.dependencies.retain(|dep| !dep.id.starts_with("system/"));
    }
    portable
}

/// Why each mod of `list` that does not load in `target` with the Longshot of `info` does not. `Err`: a game with no package
/// here, by its name, whose build and features nothing says: what holds in every game is asked alone.
fn resolve_list(
    info: &Info,
    list: &[ListEntry<'_>],
    mods: &[ModManifest],
    target: std::result::Result<games::Target<'_>, &str>,
) -> Result<Vec<(String, String)>> {
    let api = info.api.split_once('.').ok_or_else(|| failed("expected major.minor"))?;
    let game = target.map(|t| t.game);
    let theirs = game.ok().and_then(|g| info.by_game.as_ref()?.get(&g.id));
    let default = game.is_ok_and(|g| g.default);
    if !default && (info.by_game.is_none() || game.is_ok_and(games::Game::supported) && theirs.is_none()) {
        let name = game.map_or_else(|name| name, |g| &g.name);
        return Ok(vec![(String::new(), format!("This version does not support {name}"))]);
    }
    // (with the base alone, no build and no features to judge by)
    let (build, features) = match theirs {
        Some(g) => (Some(&g.build), Some(&g.features)),
        None if default => (info.game_build.as_ref(), Some(&info.features)),
        None => (None, None),
    };
    let features: Option<Vec<_>> = features.map(|f| f.iter().map(String::as_str).collect());
    for m in mods.iter().filter(|m| list.iter().any(|e| e.enabled && e.id == m.id)) {
        for dep in m.dependencies.iter().filter(|d| d.id.starts_with("system/")) {
            let Some(systems) = &info.system_mods else {
                return Ok(vec![(m.id.clone(), format!("No system mod information for {}", dep.id))]);
            };
            let problem = match systems.get(&dep.id) {
                None => dep.kind.needs(),
                Some(version) => {
                    dep.kind == api::manifest::DepKind::Incompatible || !number(version).is_some_and(|v| dep.takes(v))
                }
            };
            if problem {
                return Ok(vec![(m.id.clone(), format!("{}: incompatible system dependency {}", m.id, dep.id))]);
            }
        }
    }
    let version = number(&info.version);
    let mut portable = portable(mods);
    if version.is_none() {
        for m in &mut portable {
            m.dependencies.retain(|d| !d.is_longshot());
        }
    }
    let installed: Vec<_> = portable.iter().collect();
    let input = Input {
        installed: &installed,
        list,
        longshot: version.unwrap_or(resolve::UNRELEASED),
        nightly: resolve::nightly_of(&info.version),
        api: (api.0.parse().map_err(failed)?, api.1.parse().map_err(failed)?),
        game: target.ok(),
        game_build: build.map(String::as_str),
        features: features.as_deref(),
        // (a pack's versions checked for a game: no development mods of a run)
    };
    let off = resolve::resolve(&input).off;
    // (a campaign beside the one played is off, not a failure, and so is a mod that needs it: the rest plays)
    let mut aside: Vec<String> = Vec::new();
    while let Some(o) = off.iter().find(|o| {
        let waits = matches!(o.reason, OffReason::DependencyDisabled | OffReason::DependencyFailed)
            && o.other.as_ref().is_some_and(|d| aside.contains(d));
        (o.reason == OffReason::Campaign || waits) && !aside.contains(&o.id)
    }) {
        aside.push(o.id.clone());
    }
    Ok(off
        .into_iter()
        .filter(|o| !aside.contains(&o.id))
        .map(|o| {
            (
                o.id.clone(),
                format!("{}: {} {}", o.id, o.reason.text(), o.other.unwrap_or_default()).trim_end().to_owned(),
            )
        })
        .collect())
}

/// A pack's members with its campaigns' inline submods added as the game loads them (`inline`: each campaign's, by
/// its id; one whose id a member has is its frozen copy, keyed `<campaign>~<id>`, the campaign's and its submods'
/// needs of the id that copy's, any version, unless it stands for the member's: then the first campaign's takes its
/// place), and a campaign's and its submods' needs of an id none of them has left
/// out when the campaign reuses packs and those packs' mods are not in `mods` (`reused_in` false: such a pack gives
/// it, `modpack fits` and the builder check that one). The mods, and the ids added (each on in the list, as `fits`
/// counts them). `fits`, `modpack check`, export and install all resolve a campaign's pack by it.
fn campaign_set(
    mods: &[ModManifest],
    inline: &std::collections::BTreeMap<String, Vec<profile::Inline>>,
    reused_in: bool,
) -> (Vec<ModManifest>, Vec<String>) {
    let mut out = mods.to_vec();
    let mut owned = Vec::new();
    for c in mods.iter().filter(|m| m.campaign.is_some()) {
        let mut ours = vec![c.id.clone()];
        let mut frozen = Vec::new();
        for s in inline.get(&c.id).into_iter().flatten() {
            let (mut s, replaces) = (s.m.clone(), s.replaces);
            // (one campaign a run)
            let first = super::playing(mods).is_some_and(|m| m.id == c.id);
            if replaces
                && first
                && let Some(k) = out.iter().position(|o| o.id == s.id)
            {
                ours.push(s.id.clone());
                out[k] = s;
                continue;
            }
            if out.iter().any(|o| o.id == s.id) {
                frozen.push(s.id.clone());
                s.id = format!("{}~{}", c.id, s.id);
            }
            ours.push(s.id.clone());
            owned.push(s.id.clone());
            out.push(s);
        }
        let reuses = !reused_in && c.campaign.as_ref().is_some_and(|k| !k.uses.is_empty());
        let ids: Vec<String> = out.iter().map(|m| m.id.clone()).collect();
        for m in out.iter_mut().filter(|m| ours.contains(&m.id)) {
            for d in m.dependencies.iter_mut().filter(|d| frozen.contains(&d.id)) {
                d.id = format!("{}~{}", c.id, d.id);
                d.op = api::manifest::DepOp::Any;
            }
            if reuses {
                m.dependencies.retain(|d| d.is_longshot() || d.id.starts_with("system/") || ids.contains(&d.id));
            }
        }
    }
    (out, owned)
}

pub(super) fn validate(
    cx: &BuilderCx<'_>,
    m: &Manifest,
    mods: &[ModManifest],
    inline: &std::collections::BTreeMap<String, Vec<profile::Inline>>,
    a: &Args,
) -> Result<()> {
    let (mods, owned) = campaign_set(mods, inline, false);
    let mods = mods.as_slice();
    let mut infos = reports(a)?;
    let range = format::range(&m.longshot)?;
    infos.retain(|i| number(&i.version).is_none_or(|v| range.takes(v)));
    // The index may have no release records yet. Only the index fallback asks the
    // checking builder about its own API. A file can target a different installation.
    if infos.is_empty() && a.value("--mod-dir").is_some() && a.value("--version-info").is_none() {
        infos.push(serde_json::from_value(current(cx, None)).map_err(failed)?);
    }
    let rows: Vec<_> = m
        .mods
        .iter()
        // (a member the campaign's own copy stands for: that copy's version, not the pin's)
        .map(|p| {
            let pinned = mods.iter().any(|m| m.id == p.id && m.version.to_string() == p.version);
            ListEntry { id: &p.id, version: pinned.then_some(p.version.as_str()), enabled: p.on }
        })
        .chain(owned.iter().map(|id| ListEntry { id, version: None, enabled: true }))
        .collect();
    let portable = portable(mods);
    let installed: Vec<_> = portable.iter().collect();
    if let Some(off) = resolve::resolve_set(&installed, &rows).off.first() {
        return Err(failed(format!("{}: {} {}", off.id, off.reason.text(), off.other.as_deref().unwrap_or(""))));
    }
    let shared = games_of(mods);
    if shared.is_empty() {
        return Err(failed("its mods are for different games: no game loads them all"));
    }
    let name = games::names_of(&shared);
    let target = games::Target::for_mods(&shared).ok_or(name.as_str());
    for info in infos {
        if let Some((_, reason)) = resolve_list(&info, &rows, mods, target)?.first() {
            return Err(failed(format!("{}: {reason}", info.version)));
        }
    }
    Ok(())
}

/// The games a pack of `mods` ([`campaign_set`]) is for: the ones each of them is for (a stand-in for a mod not read
/// here is for any).
pub(super) fn games_of(mods: &[ModManifest]) -> Vec<String> {
    games::shared_games(mods.iter().map(|m| games::mods_games(m.games.as_deref())))
}

/// `modpack check`'s look at the pack's mods: each pin's manifest found (bundled, under `--mod-dir`, or the builder's
/// own) and matched, then the set checked as a profile resolves it. Its answer: the GameBanana pins left unchecked
/// (`--mod-dir` with no `mod.toml` for one: the index can't hold GameBanana's files). Each still stands in the set by
/// its declared id, version and switch, with no needs of its own, so a mod that depends on it resolves. And the games the
/// pack is for, `None` while a mod of it is not known here.
pub(super) fn check(cx: &BuilderCx<'_>, p: &Package, a: &Args) -> Result<(Vec<String>, Option<Vec<String>>)> {
    let mut mods = Vec::new();
    let mut unchecked = Vec::new();
    // (each campaign's inline submods, wherever its files are read from)
    let mut inline = p.inline.clone();
    for pin in &p.manifest.mods {
        let m = if let Some(m) = p.bundled.get(&pin.id) {
            m.clone()
        } else if let Some(root) = a.value("--mod-dir") {
            let path = Path::new(root).join(&pin.id).join(&pin.version).join("mod.toml");
            if pin.gamebanana.is_some() && !path.is_file() {
                unchecked.push(pin.id.clone());
                // (ids and versions are checked by the pack's format: nothing in them needs quoting)
                let stand_in = format!(
                    "id = \"{0}\"\nname = \"{0}\"\nversion = \"{1}\"\n[game]\nids = [\"*\"]\n",
                    pin.id, pin.version
                );
                mods.push(
                    api::manifest::parse_toml(stand_in.as_bytes(), api::manifest::Reader::Player).map_err(failed)?,
                );
                continue;
            }
            let m = api::manifest::parse_toml(&read(&path)?, api::manifest::Reader::Player).map_err(failed)?;
            if m.campaign.is_some()
                && let Some(folder) = path.parent()
            {
                let files = mod_store::FolderFiles::open_with(folder, crate::files::ships).map_err(failed)?;
                inline.insert(m.id.clone(), profile::inline_manifests(&profile::Files::Folder(files)));
            }
            m
        } else {
            let e = Entry::new(&pin.id, &pin.pin(), pin.on);
            let Ok(files) = profile::files_of(cx, Path::new(""), &e) else { continue };
            let m = profile::manifest_of(&files)?;
            if m.campaign.is_some() {
                inline.insert(m.id.clone(), profile::inline_manifests(&files));
            }
            m
        };
        if m.id != pin.id || m.version.to_string() != pin.version {
            return Err(failed(format!("{} does not match its pin", pin.id)));
        }
        p.validate_member(&m, inline.get(&pin.id).map_or(&[], Vec::as_slice))?;
        mods.push(m);
    }
    let whole = mods.len() == p.manifest.mods.len();
    if whole {
        validate(cx, &p.manifest, &mods, &inline, a)?;
    }
    let games = (whole && unchecked.is_empty()).then(|| games_of(&campaign_set(&mods, &inline, false).0));
    Ok((unchecked, games))
}

pub(super) fn fits(cx: &BuilderCx<'_>, dir: &Path, a: &Args, words: &[String]) -> Result<Value> {
    let profile = Profile::read(dir)?;
    // (each mod's copy the game runs, as the build takes it)
    let (s, found) = (profile::store(cx), code_mods::find(dir, None));
    let mut mods = Vec::new();
    let mut names = Vec::new();
    let mut owned: Vec<String> = Vec::new();
    for e in profile.mods().iter().filter(|e| e.on()) {
        if e.id().starts_with("system/") {
            continue;
        }
        names.push(e.id());
        if let Ok(m) = profile::files_run(&s, dir, &found, e).and_then(|f| profile::manifest_of(&f)) {
            mods.push(m)
        }
    }
    // (in the order the game reads the list: a mod that asks to load last after the others, a campaign too; the
    // campaign played is then the first, and alone brings its reused packs and its inline submods)
    names.sort_by_key(|n| mods.iter().any(|m| m.id == *n && m.loads_last));
    mods.sort_by_key(|m| m.loads_last);
    let played = super::playing(&mods).map(|m| m.id.clone());
    // (a campaign's reused packs, [campaign] uses: their mods count as the pack's, its own id winning, their campaign
    // left out; one missing and the pack does not fit)
    let mut missing = None;
    let uses = super::playing(&mods).and_then(|m| m.campaign.as_ref()).map(|c| c.uses.clone()).unwrap_or_default();
    if parent(dir).is_some() && !uses.is_empty() {
        match super::uses_of(dir, &uses) {
            Err(why) => missing = Some(why),
            Ok(dirs) => {
                let mut theirs = Vec::new();
                for d in dirs {
                    let Ok(p) = Profile::read(&d) else { continue };
                    let there = code_mods::find_reused(&d, None);
                    for e in p.mods().iter().filter(|e| e.on() && !e.id().starts_with("system/")) {
                        // (an id the pack has a copy of is its own, on or off: Loader::find_reused. One its list does
                        // not name yet too, copied into mods/ since: the start writes it down, off)
                        let own = found.iter().any(|m| m.id == e.id() && m.campaign.is_none())
                            || profile.entry(&e.id()).is_some_and(|o| profile::files_run(&s, dir, &found, o).is_ok());
                        if own || theirs.iter().any(|(n, _)| *n == e.id()) {
                            continue;
                        }
                        let Ok(m) = profile::files_run(&s, &d, &there, e).and_then(|f| profile::manifest_of(&f)) else {
                            continue;
                        };
                        if m.campaign.is_none() {
                            theirs.push((e.id().to_owned(), m));
                        }
                    }
                }
                owned.extend(theirs.iter().map(|(n, _)| n.clone()).filter(|n| !names.contains(n)));
                mods.extend(theirs.into_iter().map(|(_, m)| m));
            }
        }
    }
    // (a campaign's inline submods count as its pack's, as the game loads them: campaign_set, with the reused packs'
    // mods in the set already)
    let inline: std::collections::BTreeMap<String, Vec<profile::Inline>> = profile
        .mods()
        .iter()
        .filter(|e| e.on() && !e.id().starts_with("system/"))
        .filter_map(|e| profile::files_run(&s, dir, &found, e).ok())
        .filter_map(|f| {
            let m = profile::manifest_of(&f).ok().filter(|m| m.campaign.is_some() && played.as_ref() == Some(&m.id))?;
            Some((m.id, profile::inline_manifests(&f)))
        })
        .collect();
    let (all, theirs) = campaign_set(&mods, &inline, true);
    mods = all;
    owned.extend(theirs);
    let list: Vec<_> = names
        .iter()
        .map(String::as_str)
        .chain(owned.iter().map(String::as_str))
        .map(|n| ListEntry { id: n, enabled: true, version: None })
        .collect();
    let path = dir.join("release/modpack.toml");
    let range = if parent(dir).is_some() && path.is_file() {
        Some(Manifest::parse(&read(&path)?, false)?.longshot)
    } else {
        None
    };
    let target = crate::mods_state::Places::of(cx, Some(dir.to_path_buf())).game;
    let mut infos = reports(a)?;
    let mut local: Info = serde_json::from_value(current(cx, None)).map_err(failed)?;
    // A local switch can disable a built-in mod that normally ships enabled.
    // Apply it to each candidate without changing its published defaults.
    for entry in profile.mods().iter().filter(|e| !e.on() && e.id().starts_with("system/")) {
        for info in infos.iter_mut().chain(std::iter::once(&mut local)) {
            if let Some(systems) = &mut info.system_mods {
                systems.remove(&entry.id());
            }
        }
    }
    let mut versions: Vec<_> =
        a.values("--versions").flat_map(|v| v.split(',')).chain(words.iter().map(String::as_str)).collect();
    if versions.is_empty() {
        versions.extend(infos.iter().map(|i| i.version.as_str()));
    }
    if versions.is_empty() {
        versions.push(&local.version);
    }
    let mut results = Vec::new();
    for v in versions {
        let info =
            infos.iter().find(|i| i.version == v || number(v).is_some() && number(&i.version) == number(v)).or_else(
                || (v == local.version || number(v).is_some() && number(v) == number(&local.version)).then_some(&local),
            );
        let mut reason = String::new();
        let mut fits = Some(true);
        if let (Some(s), Some(n)) = (&range, number(v))
            && !format::range(s)?.takes(n)
        {
            fits = Some(false);
            reason = format!("Needs Longshot {s}");
        } else if let Some(why) = &missing {
            fits = Some(false);
            reason = why.clone();
        } else if info.is_some_and(|i| i.system_mods.is_none())
            && mods.iter().any(|m| m.dependencies.iter().any(|d| d.id.starts_with("system/")))
        {
            fits = None;
            reason = "No system mod information for this version".into();
        } else if let Some(i) = info {
            if let Some((_, why)) = resolve_list(i, &list, &mods, Ok(target))?.first() {
                fits = Some(false);
                reason = why.clone();
            }
        } else {
            fits = None;
            reason = if number(v).is_none() {
                "Cannot be checked until built"
            } else {
                "No compatibility information for this version"
            }
            .into();
        }
        results.push(json!({"version":v,"fits":fits,"reason":reason}));
    }
    Ok(json!({"versions":results}))
}
