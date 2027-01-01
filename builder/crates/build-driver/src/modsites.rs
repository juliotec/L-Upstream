//! The mods' own hook sites at the build (the unsafe tier: `sites::modsites`, docs/modding/unsafe.md): which
//! manifest mods' `sites.toml` the lift is given, and the game folder's `mod_sites.txt`.
//!
//! A mod's sites are its code, as an ExeFS patch is: the build takes them only when its `mod.toml` asks for what its
//! rows need (`hooks.unsafe` for a site of its own, `hooks.observe` at least when every site hooks one of the game's by
//! name, `hooks.call` for a function it calls) and the player accepted its code as it is now (its hash in the trust
//! file, the one the game's Mods tab keeps: `game_files::code_mods`), unless it is observe-only
//! (`code_mods::observe_only`: its sites.toml alone, under `hooks.observe` alone), which asks for no acceptance. The
//! build takes every accepted mod, on or off (a site nobody listens to costs one byte load), so switching such a mod
//! needs no build. The lift places the taken ones (each whole or not at all)
//! and lists what became of each; the mods left out before the lift get a whole-mod line (`*`, with why), so the
//! game's Mods tab says why a mod still waits.
//!
//! A campaign's inline submods (`code_mods::find` finds them in its folder or package, as the game's loader does) are
//! mods of their own here, each its own `sites.toml`, permissions and acceptance, and the campaign gathers their
//! tables (docs/modding/campaigns.md, "A submod's own hooks"): one site per name across them (a clash is an error,
//! the later submod's table left out), no function to call, and each taken submod's table given with its taken
//! siblings' rows whose permissions it holds (`sites::modsites::gathered`), so a submod hooks a sibling's site by its
//! name. A submod alone, outside a campaign, has only its own.
//!
//! In a mod pack (the profile a pack's folder, docs/modding/mod-packs.md) its mods share their sites too, per pack: the
//! pack's mods (scope P: every mod of its list) gather each other's tables, one site per name. Sharing is optional in
//! P: a mod whose name an earlier mod of the pack has keeps its own table alone and shares none (two unrelated mods
//! that both name a site `pouch` work side by side); a campaign's inline submods (scope C) see their siblings' and the
//! pack's, and a name both C and P have is a clash, the submod's table left out. A pack's mod never sees a campaign's
//! submod's sites. Each table with shared rows keeps its own beside it (`ModTable::own`), which the lift places when
//! the whole does not (a sibling's site this game version lacks), so a shared row never costs a mod its own sites.
//! The player's own profile has no P: its mods have their own tables alone, as before.

use game_files::code_mods::{self, Choices, HOOKS_UNSAFE, SITES};
use game_files::modules::ModuleFile;
use sites::modsites::{self, ListRow, ModTable};
use std::path::Path;

/// One manifest mod with a `sites.toml`, as the build found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Its id.
    pub id: String,
    /// Its code's hash (empty when it cannot be read).
    pub hash: String,
    /// Its table, when the build takes it.
    pub text: Option<String>,
    /// Why not, when it does not.
    pub why: String,
    /// Its table alone, when `text` has its siblings' rows too: what the lift places when the whole does not.
    pub own: Option<String>,
}

/// The manifest mods of the profile at `profile` with a `sites.toml` (its folders, its packages and its pins in the
/// mod store at `store`: `code_mods::find`, the game's own set), in its list's order, each taken or not with why
/// (none without a profile). `game`: the game built, whose mods alone are taken (`None`: a dump that does not say which it
/// is, any mod's). `modules`: the build's code modules, for the mods left out whole with theirs ([`leave_out`]).
/// Every line said goes to `log`.
pub fn collect(
    profile: Option<&Path>,
    store: Option<&Path>,
    game: Option<games::Target<'_>>,
    modules: &[ModuleFile],
    log: &mut dyn FnMut(String),
) -> Vec<Found> {
    let choices = Choices::read(profile).with_reused(profile, store);
    let mut out = Vec::new();
    // (each found one's campaign, for an inline submod, and its permissions: the gathering below)
    let mut of: Vec<(Option<String>, Vec<String>)> = Vec::new();
    let mods = code_mods::ordered(profile, store, &choices);
    for m in &mods {
        let Some(sites) = m.files.iter().find(|(n, _)| n == SITES).map(|(_, b)| b.clone()) else {
            continue;
        };
        let hash = code_mods::code_hash(&m.files);
        let text = String::from_utf8(sites).ok();
        // (the permissions its rows need: hooks.unsafe for a site of its own, hooks.observe when every site names one
        // of the game's, hooks.call for a function; a table the reader refuses needs the highest it asks for, and the
        // lift says what is wrong with it)
        let needs = text.as_deref().and_then(|t| modsites::parse_mod_table(t, SITES).ok()).map_or_else(
            || {
                let call = code_mods::holds(&m.permissions, modsites::HOOKS_CALL);
                vec![if call { modsites::HOOKS_CALL } else { HOOKS_UNSAFE }]
            },
            |rows| modsites::table_permissions(&rows),
        );
        let missing = needs.into_iter().find(|p| !code_mods::holds(&m.permissions, p));
        let why = if let Some(other) = game.and_then(|g| code_mods::another_game(m, &mods, g)) {
            other
        } else if !choices.broken.is_empty() {
            choices.broken.clone()
        } else if let Some(tier) = missing {
            if tier == HOOKS_UNSAFE {
                "its manifest does not ask for hooks.unsafe, which a mod's own sites need".to_string()
            } else if tier == modsites::HOOKS_CALL {
                "its manifest does not ask for hooks.call, which a function to call needs".to_string()
            } else {
                format!("its manifest asks for no hooks permission ({tier} at least), which its sites.toml needs")
            }
        } else if !code_mods::observe_only(m) && !choices.is_accepted(&m.id, &m.from, &hash) {
            let before = choices.accepted(&m.id, &m.from).is_some();
            if before {
                "not accepted yet: its code changed since it was accepted, and the Mods tab asks again".to_string()
            } else {
                "not accepted yet: the Mods tab asks first".to_string()
            }
        } else if text.is_none() {
            format!("its {SITES} is not UTF-8 text")
        } else {
            String::new()
        };
        let text = if why.is_empty() { text } else { None };
        log(match &text {
            Some(_) => format!("mod sites: {}: taken ({hash})", m.id),
            None => format!("mod sites: {}: left out: {why}", m.id),
        });
        of.push((m.campaign.clone(), m.permissions.clone()));
        out.push(Found { id: m.id.clone(), hash, text, why, own: None });
    }
    // (before any is shared: another mod must not be given the sites of one that is not in the game)
    leave_out(&mut out, modules);
    let pack = profile.is_some_and(|p| modtool::packs::parent(p).is_some());
    gather(&mut out, &of, pack, log);
    out
}

/// The game of `exefs` as its mods are judged for it, when its build or its main.npdm says which it is.
pub fn game_of(exefs: &Path) -> Option<games::Target<'static>> {
    let dumped = game_files::checks::title_of(exefs);
    let id = game_files::checks::main_build_id(exefs).unwrap_or_default();
    Some(games::Target::made(games::support(&id, dumped), dumped)).filter(|game| game.title.is_some())
}

/// Takes out of `mods`, code mods of the profile at `profile` ([`collect`]'s `store`), those for another game than
/// `game`, each said to `log`.
pub fn of_game(
    mods: &mut Vec<game_files::patches::Mod>,
    profile: Option<&Path>,
    store: Option<&Path>,
    game: Option<games::Target<'_>>,
    log: &mut dyn FnMut(String),
) {
    let Some(game) = game.filter(|_| !mods.is_empty()) else { return };
    let all = code_mods::ordered(profile, store, &Choices::read(profile).with_reused(profile, store));
    mods.retain(|(id, ..)| {
        let why = all.iter().find(|m| m.id == *id).and_then(|m| code_mods::another_game(m, &all, game));
        if let Some(why) = &why {
            log(format!("mods: {id}: left out: {why}"));
        }
        why.is_none()
    });
}

/// The sites of each mod the read stage left out whole (`modules`: `image::fits::keep`) left out too, with its reason.
fn leave_out(found: &mut [Found], modules: &[ModuleFile]) {
    for f in found {
        if let Some(m) = modules.iter().find(|m| m.whole_mod && m.mod_name == f.id) {
            (f.text, f.why) = (None, m.note.clone());
        }
    }
}

/// The tables gathered by scope (the module's doc): in a pack (`pack`), its mods' (P) first, then each campaign's
/// inline submods' (C, which see P). In P a clash costs only the sharing: that mod keeps its own table alone and
/// shares none. In C a clash or a function leaves a table out with why. Each taken one gets its scope's taken
/// siblings' rows whose permissions it holds, a C one P's too, and keeps its own table beside them for the lift. A
/// table holds [`modsites::SITES_A_MOD`] rows: a sibling's that no longer fit are left out, said in the log.
fn gather(out: &mut [Found], of: &[(Option<String>, Vec<String>)], pack: bool, log: &mut dyn FnMut(String)) {
    // (P: the pack's own mods, every one not a campaign's inline submod, less those whose names clash)
    let mut shared: Vec<usize> =
        if pack { (0..out.len()).filter(|&i| of[i].0.is_none()).collect() } else { Vec::new() };
    let clashing = unshare_clashes(out, &shared, log);
    shared.retain(|i| !clashing.contains(i));
    let taken_p: Vec<(String, String)> = shared
        .iter()
        .filter_map(|&i| out[i].text.as_deref().map(|t| (i, t)))
        .flat_map(|(i, t)| modsites::table_names(t).into_iter().map(move |n| (n, i)))
        .map(|(n, i)| (n, out[i].id.clone()))
        .collect();
    let campaigns: std::collections::BTreeSet<&str> = of.iter().filter_map(|(c, _)| c.as_deref()).collect();
    let mut scopes: Vec<(Vec<usize>, bool)> = vec![(shared.clone(), false)];
    for campaign in campaigns {
        let subs: Vec<usize> = (0..out.len()).filter(|&i| of[i].0.as_deref() == Some(campaign)).collect();
        leave_clashes(out, &subs, &taken_p, modsites::Scope::Campaign, &format!("the campaign {campaign}"), log);
        scopes.push((subs, true));
    }
    let tables: Vec<Option<String>> = out.iter().map(|f| f.text.clone()).collect();
    for (members, sees_pack) in scopes {
        // (its own table, then each taken sibling's it holds the permissions of: its scope's, and a C one the pack's)
        let seen: Vec<usize> = members.iter().copied().chain(shared.iter().copied().filter(|_| sees_pack)).collect();
        for &i in &members {
            let Some(text) = tables[i].as_deref() else { continue };
            let theirs: Vec<(usize, &str)> = seen
                .iter()
                .filter(|&&k| k != i)
                .filter_map(|&k| tables[k].as_deref().map(|t| (k, t)))
                .filter(|(_, t)| {
                    modsites::parse_mod_table(t, SITES).is_ok_and(|rows| {
                        modsites::table_permissions(&rows).iter().all(|p| code_mods::holds(&of[i].1, p))
                    })
                })
                .collect();
            // (one at a time, a campaign's siblings before its pack's mods: a table that no longer fits beside the
            // others costs its own rows alone, so a full pack never takes a submod its siblings' sites)
            let (mut given, mut all) = (Vec::new(), None);
            for (k, table) in theirs {
                given.push(table);
                match modsites::gathered(text, &given) {
                    Ok(whole) => all = Some(whole),
                    Err(why) => {
                        given.pop();
                        log(format!("mod sites: {}: not given the sites of {}: {why}", out[i].id, out[k].id));
                    }
                }
            }
            if let Some(all) = all {
                let whose = match (sees_pack, shared.is_empty()) {
                    (true, true) => "its campaign's",
                    (true, false) => "its campaign's and its pack's",
                    (false, _) => "its pack's",
                };
                log(format!("mod sites: {}: {whose} sites gathered ({} others')", out[i].id, given.len()));
                out[i].own = out[i].text.replace(all);
            }
        }
    }
}

/// The pack's mods (P) whose names clash with an earlier one's ([`modsites::shared_clashes`]): each keeps its own
/// table, shares none and is given none, said in the log. Two mods that both name a site `pouch` work side by side,
/// as in the player's own profile.
fn unshare_clashes(out: &[Found], members: &[usize], log: &mut dyn FnMut(String)) -> Vec<usize> {
    let tables: Vec<(usize, &str, &str)> =
        members.iter().filter_map(|&i| out[i].text.as_deref().map(|t| (i, out[i].id.as_str(), t))).collect();
    let pairs: Vec<(&str, &str)> = tables.iter().map(|&(_, id, t)| (id, t)).collect();
    let mut clashing = Vec::new();
    for ((i, id, _), why) in tables.iter().zip(modsites::shared_clashes(&pairs, &[], modsites::Scope::Pack)) {
        if let Some(why) = why {
            log(format!("mod sites: {id}: its own sites only, none shared: {why} (its mod pack)"));
            clashing.push(*i);
        }
    }
    clashing
}

/// The tables of `members` (one scope) left out where [`modsites::shared_clashes`] says, said with `whose`.
fn leave_clashes(
    out: &mut [Found],
    members: &[usize],
    taken: &[(String, String)],
    scope: modsites::Scope,
    whose: &str,
    log: &mut dyn FnMut(String),
) {
    let tables: Vec<(usize, String, String)> =
        members.iter().filter_map(|&i| out[i].text.clone().map(|t| (i, out[i].id.clone(), t))).collect();
    let pairs: Vec<(&str, &str)> = tables.iter().map(|(_, id, t)| (id.as_str(), t.as_str())).collect();
    for ((i, id, _), why) in tables.iter().zip(modsites::shared_clashes(&pairs, taken, scope)) {
        if let Some(why) = why {
            log(format!("mod sites: {id}: left out: {why} ({whose})"));
            out[*i].text = None;
            out[*i].why = why;
        }
    }
}

/// The tables the lift is given: the taken mods', in order.
pub fn taken(found: &[Found]) -> Vec<ModTable> {
    found
        .iter()
        .filter_map(|f| {
            f.text.as_ref().map(|t| ModTable {
                id: f.id.clone(),
                hash: f.hash.clone(),
                text: t.clone(),
                own: f.own.clone(),
            })
        })
        .collect()
}

/// The game folder's `mod_sites.txt`: the lift's list (gen/'s, when it was given the taken mods' tables) with a
/// whole-mod line for each mod left out before it. `None` when no mod has a `sites.toml`.
pub fn list(found: &[Found], lifted: Option<&str>) -> Option<String> {
    if found.is_empty() {
        return None;
    }
    let mut text = match lifted {
        Some(t) => t.to_string(),
        None => modsites::list_text(&[]),
    };
    let left: Vec<ListRow> = found
        .iter()
        .filter(|f| f.text.is_none())
        .map(|f| ListRow { id: f.id.clone(), hash: f.hash.clone(), site: None, note: f.why.clone() })
        .collect();
    // (the header is the lift's: the rows only)
    text.extend(modsites::list_text(&left).lines().skip(1).map(|l| format!("{l}\n")));
    Some(text)
}

/// The lift's list in gen/, when the lift was given mods' tables.
pub fn lifted(gen_dir: &Path, given: bool) -> Option<String> {
    given.then(|| std::fs::read_to_string(gen_dir.join(modsites::LIST_NAME)).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    fn from_of(dir: &std::path::Path) -> String {
        ::code_mods::from_content(&::code_mods::InTree { tree: &::code_mods::Fs, dir })
    }

    /// A mod left out whole for its code module brings no hook site; one whose module alone is left out keeps its own.
    #[test]
    fn the_sites_of_a_mod_left_out_whole_are_left_out() {
        let found =
            |id: &str| Found { id: id.into(), hash: "h".into(), text: Some("t".into()), why: String::new(), own: None };
        let module = |id: &str, whole_mod: bool| ModuleFile {
            mod_name: id.into(),
            brought: None,
            file: "subsdk9".into(),
            hash: "0".into(),
            built: false,
            whole_mod,
            note: "why".into(),
            place: None,
            path: std::path::PathBuf::new(),
        };
        let mut list = [found("x/a"), found("x/b"), found("x/c")];
        leave_out(&mut list, &[module("x/a", true), module("x/b", false)]);
        assert_eq!((list[0].text.as_deref(), list[0].why.as_str()), (None, "why"));
        assert!(list[1..].iter().all(|f| f.text.is_some() && f.why.is_empty()));
        assert_eq!(taken(&list).len(), 2);
    }

    #[test]
    fn another_games_mods_bring_no_code() {
        let d = crate::scratch("modsites-games");
        let put = |id: &str, more: &str, file: &str| {
            let dir = d.join("mods").join(id);
            std::fs::create_dir_all(dir.join("exefs")).unwrap();
            let id = id.replace("/mods/", ".");
            std::fs::write(
                dir.join("mod.toml"),
                format!("id = \"x/{id}\"\npermissions = [\"hooks.unsafe\", \"exefs\"]\n{more}"),
            )
            .unwrap();
            std::fs::write(dir.join(file), b"format = 1\n").unwrap();
        };
        const OTHER: &str = "0100000000001000";
        put("default", "", SITES);
        put("other", "[game]\nids = [\"another\"]\n", SITES);
        put("any", "[game]\nids = [\"*\"]\n", SITES);
        put("files", &format!("[game]\nids = [\"{OTHER}\"]\n"), "exefs/p.ips");
        std::fs::create_dir_all(d.join("mods/plain/exefs")).unwrap();
        std::fs::write(d.join("mods/plain/exefs/p.ips"), b"x").unwrap();
        // (a campaign of another game: its inline submod, for any game, goes with it)
        put("tale", "[game]\nids = [\"another\"]\n[campaign]\n", "exefs/p.ips");
        put("tale/mods/look", "[game]\nids = [\"*\"]\n", SITES);
        std::fs::write(d.join("profile.json"), r#"{"v":1,"mods":[{"id":"x/tale","on":true}]}"#).unwrap();
        let left = |game: Option<games::Target<'_>>| -> Vec<String> {
            let found = collect(Some(&d), None, game, &[], &mut |_| {});
            found.into_iter().filter(|f| f.why.contains("another game")).map(|f| f.id).collect()
        };
        let default = games::Target::of(None, None);
        let unsupported = games::Target::of(Some(OTHER), None);
        assert!(left(None).is_empty(), "a dump that does not say its game");
        assert_eq!(left(Some(default)), ["x/other", "x/tale.look"]);
        assert_eq!(left(Some(unsupported)).len(), 3, "any game's alone");
        let kept = |game: games::Target<'_>| {
            let mut mods: Vec<game_files::patches::Mod> =
                ["x/default", "x/any", "x/files", "local/plain", "x/tale", "x/tale.look"]
                    .map(|m| (m.to_owned(), d.clone(), true))
                    .into();
            of_game(&mut mods, Some(&d), None, Some(game), &mut |_| {});
            mods.into_iter().map(|m| m.0).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(kept(default), "x/default x/any local/plain");
        assert_eq!(kept(unsupported), "x/any x/files local/plain", "files of its own title");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_mods_sites_are_taken_once_accepted_and_listed_with_the_rest() {
        let d = crate::scratch("modsites");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        let table = b"format = 1\n";
        put("mods/a/mod.toml", b"id = \"x/a\"\npermissions = [\"hooks.unsafe\"]\n");
        put("mods/a/sites.toml", table);
        put("mods/b/mod.toml", b"id = \"x/b\"\npermissions = []\n");
        put("mods/b/sites.toml", table);
        put("mods/c/mod.toml", b"id = \"x/c\"\npermissions = [\"hooks.unsafe\"]\n");
        put("mods/c/sites.toml", table);
        put("mods/plain/mod.toml", b"id = \"x/plain\"\n");
        let hash = format!("sha256:{}", build_base::key::to_hex(&sha2::Sha256::digest(table)));
        put(
            "trust.json",
            format!(
                r#"{{"mods":[{{"id":"x/a","from":"{}","accepted":"{hash}"}},{{"id":"x/c","from":"{}","accepted":"sha256:0"}}]}}"#,
                from_of(&d.join("mods/a")),
                from_of(&d.join("mods/c"))
            )
            .as_bytes(),
        );
        let found = collect(Some(&d), None, None, &[], &mut |_| {});
        let got: Vec<(&str, bool, &str)> =
            found.iter().map(|f| (f.id.as_str(), f.text.is_some(), f.why.as_str())).collect();
        assert_eq!(got[0], ("x/a", true, ""));
        assert!(got[1].0 == "x/b" && !got[1].1 && got[1].2.contains("hooks.unsafe"), "{got:?}");
        assert!(got[2].0 == "x/c" && got[2].2.contains("changed since it was accepted"), "{got:?}");
        assert_eq!(found.len(), 3, "a mod without sites.toml is none");
        assert_eq!(
            taken(&found),
            [ModTable { id: "x/a".into(), hash: hash.clone(), text: "format = 1\n".into(), own: None }]
        );
        let lift = format!("# mod_sites.txt 2: lift\nx/a\t{hash}\tone\t0\tworker\tevent\tentry\t0\t-\t-\t-\t\n");
        let text = list(&found, Some(&lift)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert_eq!(&lines[..2], &lift.lines().collect::<Vec<_>>()[..]);
        assert!(lines[2].starts_with("x/b\t") && lines[2].contains("\t*\t"));
        assert_eq!(list(&[], None), None, "no mod with sites: no list");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_campaigns_submods_share_their_sites_one_site_per_name() {
        let d = crate::scratch("modsites-campaign");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        let site =
            |name: &str| format!("format = 1\n[[site]]\nsite = \"items.pouchAdd\"\nname = \"{name}\"\ndoc = \"d\"\n");
        put("mods/story/mod.toml", b"id = \"x/story\"\ndependencies = [\"x/npcs\"]\n[campaign]\n");
        for (folder, name) in [("dialogs", "talked"), ("npcs", "talked"), ("pickups", "picked")] {
            put(
                &format!("mods/story/mods/{folder}/mod.toml"),
                format!("id = \"x/{folder}\"\npermissions = [\"hooks.observe\"]\n").as_bytes(),
            );
            put(&format!("mods/story/mods/{folder}/sites.toml"), site(name).as_bytes());
        }
        // (a submod's folder of the same layout outside a campaign is no submod: never found below a plain mod)
        put("mods/plain/mod.toml", b"id = \"x/plain\"\n");
        put("mods/plain/mods/inner/mod.toml", b"id = \"x/inner\"\npermissions = [\"hooks.observe\"]\n");
        put("mods/plain/mods/inner/sites.toml", site("inner").as_bytes());
        let mut said = Vec::new();
        let found = collect(Some(&d), None, None, &[], &mut |l| said.push(l));
        let ids: Vec<&str> = found.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["x/dialogs", "x/npcs", "x/pickups"], "the campaign's inline submods, each a mod: {said:?}");
        assert!(found[0].text.is_some(), "the first to name talked keeps it: {:?}", found[0].why);
        assert!(
            found[1].text.is_none() && found[1].why.contains("\"talked\" is also x/dialogs's"),
            "{:?}",
            found[1].why
        );
        let rows = |f: &Found| -> Vec<String> {
            sites::modsites::parse_mod_table(f.text.as_deref().unwrap(), SITES)
                .unwrap()
                .iter()
                .map(|r| r.name().to_owned())
                .collect()
        };
        assert_eq!(rows(&found[0]), ["talked", "picked"], "its own, then its taken sibling's");
        assert_eq!(rows(&found[2]), ["picked", "talked"]);
        assert_eq!(
            found[2].hash,
            code_mods::code_hash(&[(SITES.to_owned(), site("picked").into_bytes())]),
            "its own hash"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_packs_mods_share_their_sites_and_a_campaigns_submods_see_them() {
        let d = crate::scratch("modsites-pack");
        let pack = d.join("profile/modpacks/local.story");
        let put = |rel: &str, bytes: &[u8]| {
            let p = pack.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("modpack.json", br#"{"v":1,"name":"Story"}"#);
        let site =
            |name: &str| format!("format = 1\n[[site]]\nsite = \"items.pouchAdd\"\nname = \"{name}\"\ndoc = \"d\"\n");
        let observer = |id: &str| format!("id = \"{id}\"\npermissions = [\"hooks.observe\"]\n");
        // (the pack's mods: a and b both name talked, c picked)
        for (folder, name) in [("a", "talked"), ("b", "talked"), ("c", "picked")] {
            put(&format!("mods/{folder}/mod.toml"), observer(&format!("x/{folder}")).as_bytes());
            put(&format!("mods/{folder}/sites.toml"), site(name).as_bytes());
        }
        // (a campaign of the pack: its submod s1 names the pack's picked, s2 a name of its own)
        put("mods/story/mod.toml", b"id = \"x/story\"\n[campaign]\n");
        for (folder, name) in [("s1", "picked"), ("s2", "own")] {
            put(&format!("mods/story/mods/{folder}/mod.toml"), observer(&format!("x/{folder}")).as_bytes());
            put(&format!("mods/story/mods/{folder}/sites.toml"), site(name).as_bytes());
        }
        let mut said = Vec::new();
        let found = collect(Some(&pack), None, None, &[], &mut |l| said.push(l));
        let by = |id: &str| found.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("{id}: {said:?}"));
        let rows = |f: &Found| -> Vec<String> {
            sites::modsites::parse_mod_table(f.text.as_deref().unwrap(), SITES)
                .unwrap()
                .iter()
                .map(|r| r.name().to_owned())
                .collect()
        };
        // (#3893 review 8598 B2: a name two of the pack's mods have costs only the sharing: b keeps its own table)
        assert_eq!(rows(by("x/b")), ["talked"], "a clash: its own table alone, none shared");
        assert!(said.iter().any(|l| l.contains("x/b: its own sites only, none shared")), "{said:?}");
        assert_eq!(rows(by("x/a")), ["talked", "picked"], "a pack's mod: its pack's, never a campaign submod's");
        assert_eq!(by("x/a").own.as_deref(), Some(site("talked").as_str()), "its own table kept for the lift");
        assert!(by("x/b").own.is_none(), "nothing shared with it: no fallback");
        assert!(by("x/s1").text.is_none() && by("x/s1").why.contains("a mod of its pack"), "{:?}", by("x/s1").why);
        assert_eq!(rows(by("x/s2")), ["own", "talked", "picked"], "a submod: its own, then its pack's");
        let lift = taken(&found);
        let s2 = lift.iter().find(|m| m.id == "x/s2").unwrap();
        assert_eq!(s2.own.as_deref(), Some(site("own").as_str()), "the lift gets its own table beside the whole");
        // (the same mods in the player's own profile: no pack, each pack-level mod its own table alone)
        let own = d.join("own");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::rename(pack.join("mods"), own.join("mods")).unwrap();
        let found = collect(Some(&own), None, None, &[], &mut |_| {});
        let b = found.iter().find(|f| f.id == "x/b").unwrap();
        let a = found.iter().find(|f| f.id == "x/a").unwrap();
        assert!(b.text.is_some(), "no pack: no clash between the player's own mods");
        assert_eq!(rows(a), ["talked"]);
        // (in the pack again, x/c left out whole for another mod's code module: no other mod is given its site, and the
        // name is free for s1)
        std::fs::rename(own.join("mods"), pack.join("mods")).unwrap();
        let left = ModuleFile {
            mod_name: "x/c".into(),
            brought: None,
            file: "subsdk9".into(),
            hash: "0".into(),
            built: false,
            whole_mod: true,
            note: "its place".into(),
            place: None,
            path: std::path::PathBuf::new(),
        };
        let found = collect(Some(&pack), None, None, &[left], &mut |_| {});
        let names = |id: &str| {
            let f = found.iter().find(|f| f.id == id).unwrap();
            f.text.as_deref().map(sites::modsites::table_names)
        };
        assert_eq!((names("x/c"), names("x/a")), (None, Some(vec!["talked".to_owned()])));
        assert!(names("x/s1").is_some_and(|n| n.contains(&"picked".to_owned())), "its own");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A table holds 32 sites. In a pack with more, what no longer fits costs its own rows alone: a campaign's submod
    /// still has its siblings' sites, which it was tested with, and a smaller pack's mod's.
    #[test]
    fn a_full_pack_never_takes_a_submod_its_siblings_sites() {
        let d = crate::scratch("modsites-full");
        let pack = d.join("profile/modpacks/local.story");
        let put = |rel: &str, bytes: &[u8]| {
            let p = pack.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("modpack.json", br#"{"v":1,"name":"Story"}"#);
        let sites = |name: &str, n: usize| {
            let rows: Vec<String> = (0..n)
                .map(|k| format!("[[site]]\nsite = \"items.pouchAdd\"\nname = \"{name}{k}\"\ndoc = \"d\"\n"))
                .collect();
            format!("format = 1\n{}", rows.concat())
        };
        let observer = |id: &str| format!("id = \"{id}\"\npermissions = [\"hooks.observe\"]\n");
        put("mods/story/mod.toml", b"id = \"x/story\"\n[campaign]\n");
        for (folder, name, n) in [
            ("mods/big", "big", 20),
            ("mods/small", "small", 1),
            ("mods/story/mods/s1", "s", 10),
            ("mods/story/mods/s2", "t", 10),
        ] {
            let id = format!("x/{}", folder.rsplit('/').next().unwrap());
            put(&format!("{folder}/mod.toml"), observer(&id).as_bytes());
            put(&format!("{folder}/sites.toml"), sites(name, n).as_bytes());
        }
        let mut said = Vec::new();
        let found = collect(Some(&pack), None, None, &[], &mut |l| said.push(l));
        let s2 = found.iter().find(|f| f.id == "x/s2").unwrap();
        let names = sites::modsites::table_names(s2.text.as_deref().unwrap());
        assert_eq!(names.len(), 21, "its own 10, its sibling's 10 and the small mod's: {names:?}");
        assert!(names.contains(&"s9".to_owned()) && names.contains(&"small0".to_owned()), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("big")), "{names:?}");
        assert!(
            said.iter().any(|l| l.contains("x/s2: not given the sites of x/big") && l.contains("at most 32")),
            "{said:?}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_table_naming_only_the_games_sites_needs_the_lowest_tier() {
        let d = crate::scratch("modsites-tier");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        let table = b"format = 1\n[[site]]\nsite = \"items.pouchAdd\"\n";
        put("mods/a/mod.toml", b"id = \"x/a\"\npermissions = [\"hooks.observe\"]\n");
        put("mods/a/sites.toml", table);
        put("mods/b/mod.toml", b"id = \"x/b\"\npermissions = [\"state.read\"]\n");
        put("mods/b/sites.toml", table);
        let hash = format!("sha256:{}", build_base::key::to_hex(&sha2::Sha256::digest(table)));
        let a = from_of(&d.join("mods/a"));
        put("trust.json", format!(r#"{{"mods":[{{"id":"x/a","from":"{a}","accepted":"{hash}"}}]}}"#).as_bytes());
        let found = collect(Some(&d), None, None, &[], &mut |_| {});
        assert!(found[0].text.is_some(), "hooks.observe is enough: {found:?}");
        assert!(found[1].text.is_none() && found[1].why.contains("hooks.observe"), "{found:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_observe_only_mods_sites_are_taken_with_no_acceptance() {
        let d = crate::scratch("modsites-observe");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        let table = b"format = 1\n[[site]]\nsite = \"items.pouchAdd\"\n";
        put("mods/a/mod.toml", b"id = \"x/a\"\npermissions = [\"hooks.observe\"]\n");
        put("mods/a/sites.toml", table);
        put("mods/b/mod.toml", b"id = \"x/b\"\npermissions = [\"hooks.change\"]\n");
        put("mods/b/sites.toml", table);
        put("mods/c/mod.toml", b"id = \"x/c\"\npermissions = [\"hooks.observe\", \"exefs\"]\n");
        put("mods/c/sites.toml", table);
        // (no trust file at all: nothing accepted)
        let found = collect(Some(&d), None, None, &[], &mut |_| {});
        assert!(found[0].id == "x/a" && found[0].text.is_some() && found[0].why.is_empty(), "observe-only: {found:?}");
        assert!(found[1].id == "x/b" && found[1].why.contains("not accepted yet"), "hooks.change asks: {found:?}");
        assert!(found[2].id == "x/c" && found[2].why.contains("not accepted yet"), "exefs asks: {found:?}");
        // (an observe-only mod with a site of its own is left out for want of hooks.unsafe, as before)
        put("mods/a/sites.toml", b"format = 1\n[[site]]\nname = \"mine\"\nsignature = \"00 00\"\n");
        let found = collect(Some(&d), None, None, &[], &mut |_| {});
        assert!(found[0].text.is_none() && found[0].why.contains("hooks.unsafe"), "{found:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
