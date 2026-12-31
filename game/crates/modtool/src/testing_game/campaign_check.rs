//! The campaign check: a campaign's mods' check modules (each manifest's `check`) run over the campaign's data, in the
//! content module's context, never in play (`longshot/check`), and the campaign flags they name compared with the
//! campaign's `[[saveFlags]]`. `mod check <campaign>` runs it after the campaign's own check, and a campaign's
//! `mod test` as its first test.
//!
//! The mods are those the campaign brings, found as the game's loader finds them: its inline submods (`mods/<name>/`)
//! and the mods its dependencies (and theirs) name, Longshot's system mods from this build (`system_mods/<name>`
//! beside the program, else this checkout's shared or game-specific mods), and the mods of its pack (the campaign in a pack's
//! `mods/`: its siblings there, as the guide's own example requires one). A mod that is not found (a reused pack's, a
//! player's installed mod) names nothing and is no error: a required one leaves the flags' comparison out (a
//! warning), an optional one is not brought.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use api::ModId;
use api::manifest::ModManifest;
use api::manifest::version::DepKind;
use api::script::{ContentModule, ContentRunner};
use api::services::Services;

/// One mod of the campaign, as the check found and ran it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// Its id.
    pub id: String,
    /// Its check module, `None` for a mod with none.
    pub check: Option<String>,
    /// Found: its folder; `None` for a mod the check could not find.
    pub folder: Option<PathBuf>,
    /// Why it failed: its check's throw or its manifest's fault (`None` with no `folder`: a required one not found
    /// here, a warning).
    pub error: Option<String>,
    /// The flags its check named.
    pub named: Vec<String>,
}

impl Checked {
    /// It passed (found and its check, if any, ran without a fault).
    #[must_use]
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

/// The campaign check's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignCheck {
    /// The campaign's id.
    pub id: String,
    /// Its mods, in the order of their ids.
    pub mods: Vec<Checked>,
    /// The flags named, all mods together (sorted), `None` when a mod was not found or failed: then nothing is
    /// compared.
    pub named: Option<Vec<String>>,
    /// Named and not declared by the campaign (the game would not keep them): errors.
    pub missing: Vec<String>,
    /// Declared and named by none: warnings.
    pub extra: Vec<String>,
}

impl CampaignCheck {
    /// Its errors: each mod's, and the flags missing.
    #[must_use]
    pub fn errors(&self) -> usize {
        self.mods.iter().filter(|m| !m.ok()).count() + self.missing.len()
    }
}

/// A mod's manifest as the game reads it (a system mod's as its own; others as a player's).
fn manifest_at(dir: &Path) -> Result<ModManifest, String> {
    let file = api::manifest::file::read(dir, 1 << 20)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}: no mod.toml", dir.display()))?;
    let system = String::from_utf8_lossy(&file.text).lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("id") && l.contains("\"system/")
    });
    let reader = if system { api::manifest::Reader::System } else { api::manifest::Reader::Player };
    api::manifest::parse_toml(&file.text, reader).map_err(|e| format!("{}: {e}", file.path.display()))
}

/// Runs the campaign check of the mod at `dir`: `None` when it is no campaign.
///
/// # Errors
/// Its own manifest cannot be read.
pub fn run(dir: &Path) -> Result<Option<CampaignCheck>, String> {
    let root = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let campaign = manifest_at(&root)?;
    if campaign.campaign.is_none() {
        return Ok(None);
    }
    // (the mods found: the inline submods by id, then each dependency's, followed)
    let mut found: BTreeMap<String, Result<(PathBuf, Arc<ModManifest>), String>> = BTreeMap::new();
    let mut inline: BTreeMap<String, PathBuf> = BTreeMap::new();
    for rel in crate::files::inline_submod_folders(&root) {
        let sub = root.join(rel.trim_end_matches('/'));
        match manifest_at(&sub) {
            Ok(m) => {
                inline.insert(m.id.clone(), sub.clone());
                found.insert(m.id.clone(), Ok((sub, Arc::new(m))));
            }
            Err(e) => {
                found.insert(format!("mods/{}", rel.trim_start_matches("mods/").trim_end_matches('/')), Err(e));
            }
        }
    }
    // (the mods of the pack the campaign is in: its siblings in the same `mods/` folder)
    let pack = pack_mods(&root);
    // (the campaign's dependencies and its submods', then theirs)
    let mut queue: Vec<(String, bool)> = campaign
        .dependencies
        .iter()
        .chain(found.values().filter_map(|r| r.as_ref().ok()).flat_map(|(_, m)| m.dependencies.iter()))
        .filter_map(|d| wanted(d.kind).map(|req| (d.id.clone(), req)))
        .collect();
    let mut not_found: BTreeSet<String> = BTreeSet::new();
    while let Some((id, required)) = queue.pop() {
        if id == "longshot" || found.contains_key(&id) || id == campaign.id {
            continue;
        }
        let dir = id.strip_prefix("system/").and_then(super::session::system_dir).or_else(|| pack.get(&id).cloned());
        match dir.map(|d| (manifest_at(&d), d)) {
            Some((Ok(m), d)) => {
                queue.extend(m.dependencies.iter().filter_map(|x| wanted(x.kind).map(|req| (x.id.clone(), req))));
                found.insert(id, Ok((std::fs::canonicalize(&d).unwrap_or(d), Arc::new(m))));
            }
            Some((Err(e), _)) => {
                found.insert(id, Err(e));
            }
            None if required => {
                not_found.insert(id);
            }
            None => {}
        }
    }
    // (the campaign's root too: its own check runs, its named flags compared, as its submods' (BeanBot 8387 F35))
    found.insert(campaign.id.clone(), Ok((root.clone(), Arc::new(campaign.clone()))));
    let brought: Vec<String> = found.iter().filter(|(_, r)| r.is_ok()).map(|(id, _)| id.clone()).collect();
    let mut mods: Vec<Checked> = Vec::new();
    {
        let _one = super::ONE_GAME.lock().unwrap_or_else(PoisonError::into_inner);
        let mut services = Services::for_tests(Arc::new(api::disk::OsDisk));
        services.check_begin(brought.iter().cloned());
        // (and what `hasMod` answers: the campaign's mods, so a shared reader sees its siblings (BeanBot 8403 F36))
        services.set_loading(brought.iter().map(String::as_str));
        for (id, r) in &found {
            let (folder, m) = match r {
                Ok(x) => x,
                Err(e) => {
                    mods.push(Checked {
                        id: id.clone(),
                        check: None,
                        folder: None,
                        error: Some(e.clone()),
                        named: Vec::new(),
                    });
                    continue;
                }
            };
            let Some(module) = m.check.clone() else {
                mods.push(Checked {
                    id: id.clone(),
                    check: None,
                    folder: Some(folder.clone()),
                    error: None,
                    named: Vec::new(),
                });
                continue;
            };
            let error = check_one(&mut services, &root, &campaign.id, id, folder, m, &module).err();
            let named = services.check_named(&ModId::new(id.as_str()));
            mods.push(Checked { id: id.clone(), check: Some(module), folder: Some(folder.clone()), error, named });
        }
        services.check_end();
    }
    // (a required mod not here, a reused pack's or one the player installs: a warning, its check not run)
    for id in &not_found {
        mods.push(Checked { id: id.clone(), check: None, folder: None, error: None, named: Vec::new() });
    }
    mods.sort_by(|a, b| a.id.cmp(&b.id));
    let named = (mods.iter().all(Checked::ok) && not_found.is_empty()).then(|| {
        mods.iter().flat_map(|m| m.named.iter().cloned()).collect::<BTreeSet<String>>().into_iter().collect::<Vec<_>>()
    });
    let declared: BTreeSet<&str> = campaign.save_flags.iter().map(|f| f.id.as_str()).collect();
    let (missing, extra) = match &named {
        Some(n) => {
            let n: BTreeSet<&str> = n.iter().map(String::as_str).collect();
            (
                n.difference(&declared).map(|s| (*s).to_owned()).collect(),
                declared.difference(&n).map(|s| (*s).to_owned()).collect(),
            )
        }
        None => (Vec::new(), Vec::new()),
    };
    Ok(Some(CampaignCheck { id: campaign.id.clone(), mods, named, missing, extra }))
}

/// The mods beside the campaign at `root` in a pack's `mods/` folder (`mods/<name>/` or `mods/<owner>/<name>/`), by
/// id: none when the campaign's folder is not in a `mods/` folder.
fn pack_mods(root: &Path) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let Some(mods) = root.parent().filter(|p| p.file_name().is_some_and(|n| n == "mods")) else { return out };
    let dirs = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d).map_or_else(
            |_| Vec::new(),
            |rd| rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir() && p != root).collect(),
        )
    };
    for d in dirs(mods) {
        let candidates = if d.join(api::manifest::file::NAME).is_file() { vec![d] } else { dirs(&d) };
        for c in candidates {
            if let Ok(m) = manifest_at(&c) {
                out.entry(m.id.clone()).or_insert(c);
            }
        }
    }
    out
}

/// A dependency the check follows, and whether it is required: none for an incompatible one.
fn wanted(kind: DepKind) -> Option<bool> {
    match kind {
        DepKind::Required | DepKind::Unordered => Some(true),
        DepKind::Optional | DepKind::Hidden => Some(false),
        DepKind::Incompatible => None,
    }
}

/// One mod's check module run over the campaign's data: anchored as the mod is (its `anchor` under the campaign's
/// folder, else its own folder), the campaign its `files.campaign`.
fn check_one(
    services: &mut Services,
    campaign_root: &Path,
    campaign_id: &str,
    id: &str,
    folder: &Path,
    m: &Arc<ModManifest>,
    module: &str,
) -> Result<(), String> {
    let mid = ModId::new(id);
    let system = id.starts_with("system/");
    services.set_mod_root(&mid, Some(folder.to_path_buf()));
    services.set_manifest(&mid, Some(Arc::clone(m)));
    services.set_files_campaign(&mid, Some(campaign_id.to_owned()));
    services.set_files_root(&mid, m.anchor.as_ref().map(|a| campaign_root.join(a)));
    services.content_begin(&mid, m.default_language.as_deref().unwrap_or_default(), false);
    let mut runner = script::ContentModules::new(script::NATIVES);
    let ran = runner.run(services, &ContentModule { id: &mid, root: folder, module, system });
    services.content_abort();
    ran
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cx::OutputMode;
    use crate::testing::{FakeBuilder, Scratch};

    /// A campaign `me/tale` (save flags `declared`) with an inline submod `me/tale.npcs` whose check reads the
    /// campaign's data (`data/npcs/a.json`: `{ "flags": [...] }`), asks which mods are brought, and names the flags;
    /// and an optional dependency that is not here.
    fn tale(name: &str, declared: &[&str], flags: &str, check: &str) -> Scratch {
        let s = Scratch::new(name);
        let saves: String =
            declared.iter().map(|f| format!("\n[[saveFlags]]\nid = \"{f}\"\nkind = \"switch\"\n")).collect();
        s.write(
            "mod.toml",
            format!(
                "id = \"me/tale\"\nname = \"Tale\"\nversion = \"0.1.0\"\napi = \"0.1\"\npermissions = [\"storage\"]\n\
                 dependencies = [\"me/tale.npcs >= 0.1.0\", \"? me/absent >= 0.1.0\"]\n\
                 [campaign]\ntitle = \"Tale\"\ndescription = \"A tale.\"\n{saves}"
            ),
        );
        s.write("data/npcs/a.json", format!("{{ \"flags\": {flags} }}"));
        s.write(
            "mods/npcs/mod.toml",
            "id = \"me/tale.npcs\"\nname = \"Tale: NPCs\"\nversion = \"0.1.0\"\napi = \"0.1\"\nruntime = \"js\"\n\
             anchor = \"data\"\nentry = \"main.js\"\ncheck = \"check.js\"\n",
        );
        s.write("mods/npcs/main.js", "export {};\n");
        s.write("mods/npcs/check.js", check);
        s
    }

    const READS: &str = "import files from 'longshot/files';\n\
                         import { brought, named } from 'longshot/check';\n\
                         const d = JSON.parse(files.textSync('npcs/a.json'));\n\
                         if (!brought('me/tale.npcs')) throw new Error('itself not brought');\n\
                         if (brought('me/absent')) throw new Error('an absent mod brought');\n\
                         named(d.flags);\n";

    #[test]
    fn a_campaign_s_checks_name_its_flags_and_they_are_compared_with_its_save_flags() {
        let s = tale("cc-flags", &["Met", "Unused"], "[\"Met\", \":Gone\"]", READS);
        let c = run(s.path()).expect("ran").expect("a campaign");
        assert_eq!(c.id, "me/tale");
        let npcs = c.mods.iter().find(|m| m.id == "me/tale.npcs").expect("its submod");
        assert_eq!(npcs.error, None);
        assert_eq!(npcs.named, ["Gone", "Met"], "named, a ':' name's id kept");
        assert_eq!(c.named.as_deref(), Some(&["Gone".to_owned(), "Met".to_owned()][..]));
        assert_eq!(c.missing, ["Gone"], "named and not declared");
        assert_eq!(c.extra, ["Unused"], "declared and named by none");
        assert_eq!(c.errors(), 1);
        assert!(!c.mods.iter().any(|m| m.id == "me/absent"), "an optional mod not here is not brought");
    }

    #[test]
    fn the_campaign_root_s_own_check_runs_too() {
        // (BeanBot 8387 F35: a check declared on the root runs; its throw fails the campaign check)
        let s = tale("cc-root", &["Met"], "[\"Met\"]", READS);
        let text = std::fs::read_to_string(s.path().join("mod.toml")).expect("mod.toml");
        s.write(
            "mod.toml",
            text.replace(
                "dependencies = [",
                "runtime = \"js\"\nentry = \"main.js\"\ncheck = \"root.js\"\ndependencies = [",
            ),
        );
        s.write("main.js", "export {};\n");
        s.write("root.js", "throw new Error('the root looked');\n");
        let c = run(s.path()).expect("ran").expect("a campaign");
        let root = c.mods.iter().find(|m| m.id == "me/tale").expect("the root checked");
        assert!(root.error.as_deref().is_some_and(|e| e.contains("the root looked")), "{:?}", root.error);
        assert_eq!(c.named, None, "not compared");
    }

    #[test]
    fn a_check_s_has_mod_sees_the_campaign_s_mods() {
        // (BeanBot 8403 F36: a submod's check asks hasMod for its campaign and itself, as in the game)
        let has = "import { hasMod } from 'longshot';\n\
                   if (!hasMod('me/tale') || !hasMod('me/tale.npcs')) throw new Error('hasMod: the campaign unseen');\n\
                   if (hasMod('me/absent')) throw new Error('hasMod: an absent mod seen');\n";
        let s = tale("cc-has", &["Met"], "[\"Met\"]", has);
        let c = run(s.path()).expect("ran").expect("a campaign");
        let npcs = c.mods.iter().find(|m| m.id == "me/tale.npcs").expect("its submod");
        assert_eq!(npcs.error, None);
    }

    #[test]
    fn a_check_s_throw_fails_its_mod_and_leaves_the_flags_uncompared() {
        let s = tale("cc-throw", &["Met"], "[\"Met\"]", "throw new Error('npcs/a.json at who: wants a text');\n");
        let c = run(s.path()).expect("ran").expect("a campaign");
        let npcs = c.mods.iter().find(|m| m.id == "me/tale.npcs").expect("its submod");
        assert!(npcs.error.as_deref().is_some_and(|e| e.contains("npcs/a.json at who")), "{:?}", npcs.error);
        assert_eq!(c.named, None);
        assert!(c.missing.is_empty() && c.extra.is_empty());
    }

    /// #3893 review 8598: a campaign that requires a mod of its own pack (the guide's example) passes: the mod is found
    /// beside it in the pack's `mods/`, and checked as the others are.
    #[test]
    fn a_campaign_requiring_a_mod_of_its_pack_finds_it_there() {
        let s = Scratch::new("cc-pack");
        s.write(
            "pack/mods/tale/mod.toml",
            "id = \"me/tale\"\nname = \"Tale\"\nversion = \"0.1.0\"\napi = \"0.1\"\n\
             dependencies = [\"mooki/journey-enemies\"]\n[campaign]\ntitle = \"Tale\"\ndescription = \"A tale.\"\n",
        );
        s.write(
            "pack/mods/mooki/journey-enemies/mod.toml",
            "id = \"mooki/journey-enemies\"\nname = \"Enemies\"\nversion = \"1.0.0\"\napi = \"0.1\"\n",
        );
        let c = run(&s.path().join("pack/mods/tale")).expect("ran").expect("a campaign");
        let enemies = c.mods.iter().find(|m| m.id == "mooki/journey-enemies").expect("found in its pack");
        assert!(enemies.folder.is_some() && enemies.error.is_none(), "{enemies:?}");
        assert_eq!(c.errors(), 0);
        assert_eq!(c.named.as_deref(), Some(&[][..]), "everything found: compared");
    }

    #[test]
    fn a_required_mod_not_found_is_a_warning_and_no_campaign_is_none() {
        let s = tale("cc-missing", &["Met"], "[\"Met\"]", READS);
        let text = std::fs::read_to_string(s.path().join("mod.toml")).expect("mod.toml");
        s.write("mod.toml", text.replace("\"? me/absent >= 0.1.0\"", "\"me/absent >= 0.1.0\""));
        let c = run(s.path()).expect("ran").expect("a campaign");
        let absent = c.mods.iter().find(|m| m.id == "me/absent").expect("named");
        assert!(absent.folder.is_none() && absent.error.is_none(), "not here: no error ({absent:?})");
        assert_eq!(c.errors(), 0, "mod check and mod test pass");
        assert_eq!(c.named, None, "not compared");
        assert_eq!(run(&s.path().join("mods/npcs")).expect("ran"), None, "a submod is no campaign");
    }

    #[test]
    fn outside_a_check_longshot_check_is_a_context_error() {
        let s = tale("cc-outside", &[], "[]", READS);
        let services = Services::for_tests(Arc::new(api::disk::OsDisk));
        let id = ModId::new("me/tale.npcs");
        let dir = s.path().join("mods/npcs");
        s.write("mods/npcs/c2.js", "import { brought } from 'longshot/check';\nbrought('x');\n");
        let r = script::ContentModules::new(script::NATIVES)
            .run(&services, &ContentModule { id: &id, root: &dir, module: "c2.js", system: false });
        assert!(r.as_ref().is_err_and(|e| e.contains("ContextError")), "{r:?}");
    }

    #[test]
    fn mod_check_on_a_campaign_runs_it_and_says_it_in_json() {
        let mut b = FakeBuilder::new("cc-json");
        b.output = OutputMode::Json;
        let s = tale("cc-json-mod", &["Met"], "[\"Met\"]", READS);
        let dir = s.path().to_string_lossy().into_owned();
        let (r, text) = b.run(&["check", &dir]);
        let doc: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON document");
        assert!(r.is_ok(), "{text}");
        let c = &doc["result"]["campaign"];
        assert_eq!(c["flags"]["named"], serde_json::json!(["Met"]), "{text}");
        assert_eq!(c["flags"]["missing"], serde_json::json!([]));
        // (a flag named and not declared fails it)
        s.write("data/npcs/a.json", "{ \"flags\": [\"Met\", \"New\"] }");
        let (r, text) = b.run(&["check", &dir]);
        assert!(r.is_err(), "{text}");
        assert!(text.contains("\\\"New\\\" is named by the campaign's data and not declared"), "{text}");
    }
}
