//! The portable part of a pack. Nothing from an archive is used as a path before validation.
use super::*;
use crate::profile::Inline;
use api::manifest::{self, Dep, ModManifest, listing};
use content::archive::Archive;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const LIMIT: u64 = 16 << 20;
const MANUAL_LIMIT: u64 = 512 << 20;
type Files = BTreeMap<String, Vec<u8>>;

pub(super) fn limits(index: bool) -> content::archive::Limits {
    content::archive::Limits {
        mod_pack: !index,
        max_total: if index { LIMIT } else { LIMIT + MANUAL_LIMIT },
        ..Default::default()
    }
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Member {
    pub id: String,
    pub version: String,
    pub sha256: String,
    #[serde(default = "enabled")]
    pub on: bool,
    pub repo: Option<String>,
    pub key: Option<String>,
    pub bundled: Option<String>,
    // (left out when none, as the TOML export leaves it: a pin of a source or a bundle reads as it did before)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamebanana: Option<GamebananaPin>,
}

/// A mod pinned from GameBanana: the file of a mod there that holds it (by its id), checked by the pin's content
/// hash. `name`: the name the mod was given when it is in the emulators' layout at the file's root (its `mod.toml` is
/// made from it, so its hash depends on it); none: the GameBanana mod's name.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct GamebananaPin {
    #[serde(rename = "mod")]
    pub mod_id: u64,
    pub file: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Member {
    pub fn check(&self, index: bool) -> Result<()> {
        let bad = || Error::Failed(format!("invalid pin or source for {}", self.id));
        if !valid_id(&self.id) || !repo::version_ok(&self.version) || !repo::hash_ok(&self.sha256) {
            return Err(bad());
        }
        if let Some(g) = &self.gamebanana {
            // (GameBanana's, published or not: alone, with a name a mod may have)
            let name_ok = g
                .name
                .as_ref()
                .is_none_or(|n| !n.trim().is_empty() && n.len() <= 128 && !n.chars().any(char::is_control));
            if self.repo.is_some()
                || self.key.is_some()
                || self.bundled.is_some()
                || g.mod_id == 0
                || g.file == 0
                || !name_ok
            {
                return Err(bad());
            }
            return Ok(());
        }
        match (&self.repo, &self.key, &self.bundled) {
            (None, None, None) => (),
            (Some(url), Some(key), None)
                if !index && net::https_ok(url) && url.ends_with(repo::INDEX) && repo::key_ok(key) => {}
            (None, None, Some(path))
                if !index && path.ends_with(".lsmod") && profile::check_manual_path(path).is_ok() => {}
            _ => return Err(bad()),
        }
        Ok(())
    }

    pub fn pin(&self) -> Pin {
        match self.manual() {
            Some(path) => Pin::Manual { path },
            None => Pin::Source { version: self.version.clone(), hash: self.sha256.clone() },
        }
    }

    /// Its path in the pack's folder when it is a mod of the pack's own there: a bundled package's, or the folder a
    /// mod from GameBanana is written to (`mods/<owner>~<name>`).
    pub fn manual(&self) -> Option<String> {
        match (&self.bundled, &self.gamebanana) {
            (Some(path), _) => Some(path.clone()),
            (None, Some(_)) => Some(format!("mods/{}", crate::service::folder_name(&self.id))),
            (None, None) => None,
        }
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    manifest::id_valid(id) && !id.starts_with("system/") && content::archive::check_file_name(id).is_ok()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub v: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    pub license: Option<String>,
    pub source_code: Option<String>,
    pub longshot: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub mods: Vec<Member>,
}

impl Manifest {
    pub fn parse(bytes: &[u8], index: bool) -> Result<Self> {
        let m: Self = toml::from_slice(bytes).map_err(failed)?;
        if m.v != 1
            || !valid_id(&m.id)
            || m.name.trim().is_empty()
            || !repo::version_ok(&m.version)
            || m.source_code.as_ref().is_some_and(|s| !net::https_ok(s))
            || m.icon.as_deref().is_some_and(|s| s != "icon.png")
        {
            return Err(failed("invalid pack format, id, name, version, source or icon"));
        }
        if m.name.len() > 128 || m.name.chars().any(char::is_control) {
            return Err(failed("pack name must be a single line of at most 128 bytes"));
        }
        for (label, text, limit) in [("summary", &m.summary, 222), ("description", &m.description, 1024)] {
            if text.len() > limit || text.chars().any(char::is_control) {
                return Err(failed(format!("pack {label} must be a single line of at most {limit} bytes")));
            }
        }
        if m.screenshots.len() > listing::IMAGES_MAX
            || m.screenshots.iter().collect::<BTreeSet<_>>().len() != m.screenshots.len()
        {
            return Err(failed(format!("choose up to {} distinct screenshots", listing::IMAGES_MAX)));
        }
        range(&m.longshot)?;
        let mut ids = BTreeSet::new();
        let mut bundles = BTreeSet::new();
        for row in &m.mods {
            row.check(index)?;
            if !ids.insert(&row.id) || row.bundled.as_ref().is_some_and(|p| !bundles.insert(p.to_ascii_lowercase())) {
                return Err(failed(format!("duplicate mod or bundle: {}", row.id)));
            }
        }
        Ok(m)
    }
}

pub(super) fn range(text: &str) -> Result<Dep> {
    let d = Dep::parse(&format!("longshot {text}")).map_err(failed)?;
    if text.trim().is_empty() || !d.is_longshot() {
        return Err(failed("expected a Longshot version range"));
    }
    Ok(d)
}

pub(super) struct Package {
    pub manifest: Manifest,
    pub files: Files,
    pub bundled: BTreeMap<String, ModManifest>,
    /// Each bundled campaign's inline submods, by the campaign's id.
    pub inline: BTreeMap<String, Vec<Inline>>,
    pub code: BTreeSet<String>,
    pub presets: toml::Table,
    pub hash: String,
}

fn read_zip(a: &Archive, limit: u64, manual: bool) -> Result<Files> {
    let mut files = Files::new();
    let mut left = limit;
    let mut bundles = if manual { MANUAL_LIMIT } else { 0 };
    for i in 0..a.count() {
        if a.is_folder(i) {
            continue;
        }
        let name = a.name(i).ok_or_else(|| failed("unnamed file"))?;

        let budget = if name.starts_with("mods/") && manual { &mut bundles } else { &mut left };
        *budget = budget.checked_sub(a.size(i)).ok_or_else(|| failed("pack size limit exceeded"))?;
        if files.insert(name.to_owned(), a.read(i, a.size(i) as usize).map_err(failed)?).is_some() {
            return Err(failed("duplicate archive entry"));
        }
    }
    Ok(files)
}

/// A bundled mod checked against its pin: its manifest, whether it has code, and, for a campaign, its inline submods
/// (`mods/<name>/mod.toml`, as [`crate::profile::inline_manifests`] reads them).
fn check_bundle(pin: &Member, bytes: &[u8]) -> Result<(ModManifest, bool, Vec<Inline>)> {
    let a = Archive::open_memory(bytes.to_vec(), None).map_err(failed)?;
    let files = read_zip(&a, MANUAL_LIMIT, false)?;
    // (a campaign's inline submods (`mods/<name>/...`) are mods of their own: each file checked from its submod's root
    // too, so a submod bundled in its campaign ships nothing it could not bundled alone)
    let campaign = files.get("mod.toml").is_some_and(|t| code_mods::is_campaign(t));
    for name in files.keys() {
        let lower = name.to_ascii_lowercase();
        let in_submod = campaign
            .then(|| lower.strip_prefix("mods/").and_then(|r| r.split_once('/')).map(|(_, rest)| rest))
            .flatten();
        let refused = |rel: &str| {
            crate::tier::replaces_game_file(rel)
                || rel.starts_with("exefs/")
                || [
                    "exe",
                    "dll",
                    "so",
                    "dylib",
                    "nup",
                    "keys",
                    "nca",
                    "nsp",
                    "xci",
                    "nso",
                    "sav",
                    "o",
                    "a",
                    "lsmodpack",
                ]
                .contains(&rel.rsplit('.').next().unwrap_or_default())
        };
        if !crate::files::ships(name) || refused(&lower) || in_submod.is_some_and(refused) {
            return Err(failed(format!("{} cannot bundle {name}", pin.id)));
        }
    }
    let m = manifest::parse_toml(
        files.get("mod.toml").ok_or_else(|| failed("bundle lacks mod.toml"))?,
        manifest::Reader::Player,
    )
    .map_err(failed)?;
    if m.id != pin.id || m.version.to_string() != pin.version || digest(&files) != pin.sha256 {
        return Err(failed(format!("{}: bundled mod does not match pin", pin.id)));
    }
    let inline = if campaign {
        files
            .iter()
            .filter_map(|(name, text)| {
                let sub = name.strip_prefix("mods/")?.strip_suffix("/mod.toml")?;
                (!sub.is_empty() && !sub.contains('/') && !sub.starts_with(['.', '-', '_'])).then_some((sub, text))
            })
            .filter_map(|(sub, t)| {
                let m = manifest::parse_toml(t, manifest::Reader::Player).ok()?;
                let replaces = m.runs_once(files.contains_key(&format!("mods/{sub}/sites.toml"))).is_some();
                Some(Inline { m, replaces })
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok((m, files.keys().any(|name| api::loader::is_code_file(name, false, None)), inline))
}

pub(super) fn digest(files: &Files) -> String {
    crate::hash::of_files(files.iter().map(|(k, v)| (k.as_str(), v.as_slice())))
}

impl Package {
    pub fn open(a: &Archive, index: bool) -> Result<Self> {
        Self::check(read_zip(a, LIMIT, !index)?, index)
    }

    pub fn check(files: Files, index: bool) -> Result<Self> {
        let manifest =
            Manifest::parse(files.get("modpack.toml").ok_or_else(|| failed("missing modpack.toml"))?, index)?;
        let mut bundled = BTreeMap::new();
        let mut inline = BTreeMap::new();
        let mut code = BTreeSet::new();
        for m in &manifest.mods {
            if let Some(p) = &m.bundled {
                let bytes = files.get(p).ok_or_else(|| failed(format!("missing {p}")))?;
                let (member, has_code, theirs) = check_bundle(m, bytes)?;
                if has_code {
                    code.insert(m.id.clone());
                }
                bundled.insert(m.id.clone(), member);
                inline.insert(m.id.clone(), theirs);
            }
        }
        let mut presets = toml::Table::new();
        for (path, bytes) in &files {
            match path.as_str() {
                "modpack.toml" => (),
                "README.md" => {
                    listing::check_long_description(bytes).map_err(failed)?;
                }
                "settings.toml" => {
                    presets = toml::from_slice(bytes).map_err(failed)?;
                    for (id, table) in &presets {
                        if !table.is_table() || !manifest.mods.iter().any(|m| m.id == *id) {
                            return Err(failed(format!("preset for unknown or reserved table {id}")));
                        }
                    }
                }
                "icon.png" => {
                    let (kind, w, h) = listing::check_picture(bytes).map_err(failed)?;
                    if kind != "png" || w != h {
                        return Err(failed("expected a square PNG icon"));
                    }
                }
                p if p.starts_with("media/") && !p[6..].contains('/') => {
                    let (kind, _, _) = listing::check_picture(bytes).map_err(failed)?;
                    if !p.ends_with(&format!(".{kind}")) && !(kind == "jpg" && p.ends_with(".jpeg")) {
                        return Err(failed(format!("wrong picture format: {p}")));
                    }
                }
                p if manifest.mods.iter().any(|m| m.bundled.as_deref() == Some(p)) => (),
                _ => return Err(failed(format!("unexpected pack file {path}"))),
            }
        }
        if manifest.icon.iter().any(|p| !files.contains_key(p))
            || manifest.screenshots.iter().any(|p| !p.starts_with("media/") || !files.contains_key(p))
        {
            return Err(failed("invalid or missing icon or screenshot"));
        }
        let hash = digest(&files);
        let package = Self { manifest, files, bundled, inline, code, presets, hash };
        for m in package.bundled.values() {
            package.validate_member(m, package.inline_of(&m.id))?;
        }
        Ok(package)
    }

    /// A bundled campaign's inline submods' manifests (none for another mod, or one not bundled).
    #[must_use]
    pub fn inline_of(&self, id: &str) -> &[Inline] {
        self.inline.get(id).map_or(&[], Vec::as_slice)
    }

    /// A member's needs met in the pack, as the game resolves a campaign's (docs/modding/campaigns.md): by the pack's
    /// members; for a campaign (`inline`: its inline submods) and its submods, by those submods and the campaign too
    /// (any version of a frozen copy's id, but the range's of one that stands for the pack's copy); and an id none of
    /// them has, by a pack the campaign reuses (`[campaign] uses`), which the builder finds at play and `modpack fits` checks ("Needs the mod pack ...").
    pub fn validate_member(&self, m: &ModManifest, inline: &[Inline]) -> Result<()> {
        let reuses = m.campaign.as_ref().is_some_and(|c| !c.uses.is_empty());
        let member = |d: &Dep| {
            self.manifest
                .mods
                .iter()
                .any(|p| p.id == d.id && Version::parse(&p.version, false).is_some_and(|v| d.takes(v)))
        };
        let met = |d: &Dep| {
            let own = inline.iter().find(|s| s.m.id == d.id);
            let in_pack = || self.manifest.mods.iter().any(|p| p.id == d.id);
            d.id == m.id || own.map_or_else(|| member(d), |s| d.takes(s.m.version) || (!s.replaces && in_pack()))
        };
        for (who, deps) in
            std::iter::once((&m.id, &m.dependencies)).chain(inline.iter().map(|s| (&s.m.id, &s.m.dependencies)))
        {
            for d in deps {
                if d.kind.needs() && !d.is_longshot() && !d.id.starts_with("system/") && !met(d) && !reuses {
                    return Err(failed(format!("{who} requires {}", d.id)));
                }
            }
        }
        if let Some(table) = self.presets.get(&m.id).and_then(toml::Value::as_table) {
            for key in table.keys() {
                if !m
                    .settings
                    .iter()
                    .any(|s| s.id == *key && !s.secret() && api::settings::pack::value(s, &table[key]).is_some())
                {
                    return Err(failed(format!("unknown preset {}.{key}", m.id)));
                }
            }
        }
        Ok(())
    }

    /// The bundled mods' asset patches, for the pack's author (`modpack check`): a player's install takes a mod whose
    /// patch is not applied, as the game does.
    pub fn check_asset_patches(&self) -> Result<()> {
        for m in &self.manifest.mods {
            let (Some(path), Some(member)) = (&m.bundled, self.bundled.get(&m.id)) else { continue };
            let files =
                read_zip(&Archive::open_memory(self.files[path].clone(), None).map_err(failed)?, MANUAL_LIMIT, false)?;
            let read = |name: &str| Ok(files[name].clone());
            let judged = crate::asset_patches::judge(files.keys().map(String::as_str), read, Some(&member.requires));
            if let Some(f) = judged.into_iter().find(|f| f.error) {
                return Err(failed(format!("{}: {}: {}", m.id, f.file.as_deref().unwrap_or("mod.toml"), f.text)));
            }
        }
        Ok(())
    }

    pub fn summary(&self) -> Value {
        let mut v = json!(self.manifest);
        v["sha256"] = json!(self.hash);
        v["size"] = json!(self.files.values().map(Vec::len).sum::<usize>());
        v["presets"] = json!(self.presets);
        if let Some(markdown) = self.files.get("README.md") {
            v["long_description"] = json!(String::from_utf8_lossy(markdown));
        }
        v
    }
}

#[cfg(test)]
mod bundle_tests {
    use super::*;

    fn bundle(files: &[(&str, &str)]) -> Vec<u8> {
        crate::zip::make(files.iter().map(|(n, d)| (*n, d.as_bytes()))).unwrap()
    }

    fn pin(files: &[(&str, &str)]) -> Member {
        let f: Files = files.iter().map(|(n, d)| ((*n).to_owned(), d.as_bytes().to_vec())).collect();
        Member {
            id: "a/story".into(),
            version: "1.0.0".into(),
            sha256: digest(&f),
            on: true,
            repo: None,
            key: None,
            bundled: Some("mods/a.story_1.0.0.lsmod".into()),
            gamebanana: None,
        }
    }

    /// A campaign's inline submod bundled in it is checked from its own root: a game file or ExeFS code it could not
    /// bundle alone is refused there too; the same path in a mod that is no campaign is only a folder of its data.
    #[test]
    fn a_campaigns_inline_submod_bundles_nothing_it_could_not_bundle_alone() {
        let campaign = "id = \"a/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.1\"\n[campaign]\n";
        for refused in ["mods/screen/romfs/Pack/Actor/A.pack.zs", "mods/screen/exefs/main.npdm"] {
            let files = [("mod.toml", campaign), ("mods/screen/mod.toml", "id = \"a/screen\""), (refused, "x")];
            let e = check_bundle(&pin(&files), &bundle(&files)).unwrap_err();
            assert!(format!("{e}").contains("cannot bundle"), "{refused}: {e}");
        }
        let plain = "id = \"a/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.1\"\n";
        let files = [("mod.toml", plain), ("mods/screen/romfs/notes.txt", "x")];
        assert!(check_bundle(&pin(&files), &bundle(&files)).is_ok(), "no campaign: its own folder");
    }
}
