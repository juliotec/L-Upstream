//! The manifest mods that bring code of their own (the unsafe tier: docs/modding/unsafe.md), as the build finds them
//! in a launcher profile: the profile's mods as the game finds them (`code_mods`, the one rule of both: folders and
//! packages in its `mods/`, its pins read from the mod store), each with its id, permissions and code files, and the
//! profile's `trust.json` that keeps each acceptance (`profile_mods`).
//!
//! The game makes the same hash of the same files (`api::loader`'s `code_status`, through `code_mods` too), so a mod is
//! taken by the build exactly when the game's Mods tab would hold it for a build: accepted as it is now, and not built
//! in yet. A mod in the emulators' layout with code in its `exefs/` is one of them (`code_mods::plain_code`). A patch
//! set (`atmosphere/exefs_patches/<name>/`, its files in the folder, no `exefs/`) is not, until `Longshot.exe mod
//! import` copies its files into a manifest mod's `exefs/`.

use crate::modules::Brought;
use crate::patches;
use std::path::{Path, PathBuf};

pub use code_mods::{CodeMod as ManifestMod, EXEFS, Place, SITES, SITES_MAX, code_hash, folder_matches, id_valid};

/// The folder of a version's game folders ([`game_folder`]).
pub const BUILDS: &str = "builds";
/// The game folder's name in [`BUILDS`] when no code mod asks for another build ([`mods_stamp`]: none).
pub const DEFAULT_BUILD: &str = "default";

/// The Mod API's stamp of the mods that need a build (code mods) in profile `profile` (its `mods/`, its pins in the
/// mod store at `store`, its profile.json's mods and its trust.json's accepted code: `profile_mods::stamp`): it names
/// the version's game folder ([`game_folder`]), and the check compares it with the one the last update recorded. None
/// when no mod's code is taken: the profile plays `builds/default`. The one rule: the builder's play and the tools'
/// reading of what the game will do (`Longshot.exe mod installed`) take it.
///
/// A mod's ExeFS patches count whether it is on or off (each mod as if a switch: `mods_stamp::stamp`), so turning a
/// patch mod on or off keeps the folder: a build puts a switch's patches in either way and the game sets them at its
/// start, and patches a build fixed in (no switch) are built again there, as the fast check finds from its record
/// (`build_driver::play::check`). A mod's code module still counts only while it is on. A mod of the emulators' layout
/// whose patches an accepted copy brings is left out whether the copy is on or off (the build takes the original only
/// while the copy is off: [`ordered`]), so turning the copy off or on keeps the folder too, and is built again there.
#[must_use]
pub fn mods_stamp(profile: &Path, store: Option<&Path>) -> Option<String> {
    Scan::read(Some(profile), store).mods_stamp()
}

/// The game a profile plays, as its game folder is named by it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayedGame {
    /// Its program id; none, the default game.
    pub title: Option<String>,
    /// The build of it (`profile.json`'s `game_build`); none, its package's first ([`crate::checks::build_named`]).
    pub build: Option<String>,
}

impl PlayedGame {
    /// Its program id, the default game's too.
    #[must_use]
    pub fn program(&self) -> &str {
        self.title.as_deref().unwrap_or(games::default_title())
    }
}

/// The game folder in a version's `builds` of `game` for the code mods' stamp `mods`: `<stamp>` or `default`, in a folder
/// of the game's title for every game but the default one, with `-<build>` after it for every build but its package's
/// first, so two versions of a game never share one.
#[must_use]
pub fn game_folder(builds: &Path, game: &PlayedGame, mods: Option<&str>) -> PathBuf {
    let own = game.title.as_deref().filter(|t| games::is_title(t) && *t != games::default_title());
    let dir = own.map_or_else(|| builds.to_path_buf(), |t| builds.join(t));
    let name = mods.unwrap_or(DEFAULT_BUILD);
    match game.build.as_deref().filter(|b| games::is_short_build(b)) {
        Some(build) => dir.join(format!("{name}-{build}")),
        None => dir.join(name),
    }
}

/// The permission a manifest mod's own sites need.
pub const HOOKS_UNSAFE: &str = "hooks.unsafe";
/// The hooks' tiers, lowest first (the mod API's `HOOK_TIERS`): each holds the ones before it. A `sites.toml` whose
/// rows only hook the game's own sites by name needs the lowest; one with sites of the mod's own needs `hooks.unsafe`.
pub const HOOK_TIERS: [&str; 3] = ["hooks.observe", "hooks.change", HOOKS_UNSAFE];

/// Whether a mod with `permissions` holds `permission` (a hooks tier by itself or a tier above it).
#[must_use]
pub fn holds(permissions: &[String], permission: &str) -> bool {
    let above = HOOK_TIERS.iter().position(|t| *t == permission).map_or(&[][..], |i| &HOOK_TIERS[i..]);
    permissions.iter().any(|p| p == permission || above.contains(&p.as_str()))
}

/// Whether manifest mod `m` is observe-only: its code taken with no acceptance (`mods_stamp::observe_only`, the game's
/// rule too).
#[must_use]
pub fn observe_only(m: &ManifestMod) -> bool {
    mods_stamp::observe_only(&m.names(), &m.permissions)
}

/// What the build knows of the player's mods in a profile: each mod its `profile.json` lists, with its switch, in its
/// order, and the accepted hashes of its `trust.json`.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    /// (id, on), in the list's order.
    pub order: Vec<(String, bool)>,
    /// (id, from, accepted hash): an entry counts only for the copy whose `from` it names (`code_mods::FROM`).
    pub accepted: Vec<(String, String, String)>,
    /// (id, by): each entry of `order` that holds the player's answers of a mod something brings, and what does
    /// (`profile_mods::BROUGHT`). Its switch is of that one's alone.
    pub brought: Vec<(String, String)>,
    /// Why no mod's code can be taken (a `profile.json` or trust file that cannot be read), empty when it can.
    pub broken: String,
}

impl Choices {
    /// The `profile.json` and the trust file of the profile at `profile`, read (none: no mods, nothing accepted).
    #[must_use]
    pub fn read(profile: Option<&Path>) -> Choices {
        let mut c = Choices::default();
        let Some(dir) = profile else { return c };
        let layout = profile_mods::Layout::new(dir);
        match profile_mods::read(&layout.file()) {
            Ok(p) => {
                for m in profile_mods::ProfileMods::mods(&p) {
                    if let Some((_, by)) = m.extra.iter().find(|(k, _)| k == profile_mods::BROUGHT) {
                        c.brought.push((m.id.clone(), serde_json::from_str(by).unwrap_or_default()));
                    }
                    c.order.push((m.id, m.on));
                }
            }
            Err(profile_mods::Error::Missing) => {}
            Err(e) => c.broken = format!("{} cannot be read ({e})", layout.file().display()),
        }
        let trust = profile_mods::trust(&layout);
        match profile_mods::read_trust(&trust) {
            Ok(a) => c.accepted = a,
            Err(e) if c.broken.is_empty() => c.broken = format!("{} is not a list ({e})", trust.display()),
            Err(_) => {}
        }
        c
    }

    /// With the mods of the packs the profile's campaign reuses ([`PACK_USES`], the store at `store`) first, in each
    /// pack's list's order and with its list's switches, as the game's loader reads them. An id this profile has a copy
    /// of is this list's, and one it only has an entry of is the pack's: BeanBot 8403 F1.
    #[must_use]
    pub fn with_reused(mut self, profile: Option<&Path>, store: Option<&Path>) -> Choices {
        let (Some(rule), Some(dir), Some(store)) = (PACK_USES.get(), profile, store) else { return self };
        let packs = rule(dir, store);
        if packs.is_empty() {
            return self;
        }
        let of: Vec<(String, String)> =
            hashed(profile, Some(store)).into_iter().filter_map(|h| Some((h.m.id, h.pack?))).collect();
        let mut theirs: Vec<(String, bool)> = Vec::new();
        for d in packs {
            let Ok(p) = profile_mods::read(&profile_mods::Layout::new(&d).file()) else { continue };
            let name = folder_name(&d);
            for m in profile_mods::ProfileMods::mods(&p) {
                let brings = of.iter().any(|(id, pack)| *id == m.id && *pack == name);
                if brings && !theirs.iter().any(|(i, _)| *i == m.id) {
                    theirs.push((m.id, m.on));
                }
            }
        }
        self.order.retain(|(id, _)| !theirs.iter().any(|(i, _)| i == id));
        theirs.append(&mut self.order);
        self.order = theirs;
        self
    }

    /// A mod's place in the list (those it does not name after, by id) and its switch (on when not listed).
    #[must_use]
    pub fn place(&self, id: &str) -> (usize, bool) {
        self.order.iter().position(|(i, _)| i == id).map_or((self.order.len(), true), |k| (k, self.order[k].1))
    }

    /// Whether the build takes `m` as on, as the game loads it: its switch, but for a campaign's inline submod
    /// ([`Choices::story_switch`]).
    #[must_use]
    pub fn on(&self, m: &ManifestMod) -> bool {
        self.story_switch(m).unwrap_or_else(|| self.place(&m.id).1)
    }

    /// The switch a campaign's inline submod has whatever the list says of its id: off while its campaign is not the one
    /// played (`CodeMod::unplayed`), on with it in a mod pack (`CodeMod::with_story`), else as the player switched that
    /// copy, on when they didn't: its own entry's switch (`<campaign>~<id>`'s, else the id's when it is marked as that
    /// campaign's: `Loader::entry_of`), never that of the player's own mod of the id or of another campaign's. `None`:
    /// no inline submod, the list's.
    fn story_switch(&self, m: &ManifestMod) -> Option<bool> {
        if m.unplayed || m.with_story {
            return Some(!m.unplayed);
        }
        let campaign = m.campaign.as_deref()?;
        let of = |id: &str| self.brought.iter().any(|(i, by)| i == id && by == campaign).then(|| self.place(id).1);
        Some(of(&format!("{campaign}~{}", m.id)).or_else(|| of(&m.id)).unwrap_or(true))
    }

    /// What the trust file accepts for the copy of `id` whose `from` is `from` (the first entry of the id, when it
    /// is of that copy).
    #[must_use]
    pub fn accepted(&self, id: &str, from: &str) -> Option<&str> {
        self.accepted.iter().find(|(i, _, _)| i == id).filter(|(_, f, _)| f == from).map(|(_, _, h)| h.as_str())
    }

    /// Whether `hash` is the one the player accepted for the copy of `id` whose `from` is `from`.
    #[must_use]
    pub fn is_accepted(&self, id: &str, from: &str, hash: &str) -> bool {
        self.accepted(id, from) == Some(hash)
    }
}

/// Every manifest mod of the profile at `profile` (none: no mods) as the game finds it (`code_mods::find`: its
/// folders and packages, its pins in the mod store at `store`), in the list's order (those it does not name after, by
/// id).
#[must_use]
pub fn ordered(profile: Option<&Path>, store: Option<&Path>, choices: &Choices) -> Vec<ManifestMod> {
    let mods = hashed(profile, store);
    kept(&mods, choices, |m| choices.on(m)).into_iter().map(|h| h.m.clone()).collect()
}

/// Why the build of `game` takes no code of `m`, one of `mods` ([`ordered`]'s): it is for another game, or an inline
/// submod of a campaign that is. A mod of the emulators' layout is its profile's game's.
#[must_use]
pub fn another_game(m: &ManifestMod, mods: &[ManifestMod], game: games::Target<'_>) -> Option<String> {
    let campaign = m.campaign.as_ref().and_then(|c| mods.iter().find(|o| o.campaign.is_none() && o.id == *c));
    [Some(m), campaign].into_iter().flatten().filter(|m| !m.manifest.is_empty()).find_map(|m| {
        let scripts = ::code_mods::manifest_of(&m.manifest).is_none_or(|h| h.scripts);
        let files_only = !scripts && m.files.iter().all(|(n, _)| n != SITES);
        let other = !game.takes(m.games.as_deref(), files_only);
        other.then(|| format!("{} is for another game ({})", m.id, game.names_of(m.games.as_deref())))
    })
}

/// How the packs a pack's campaign reuses are found (`[campaign] uses`: `modtool::packs::pack_uses`, the pack's
/// folder and the mod store's), set once by the builder ([`set_pack_uses`]): this crate is below the one that reads
/// packs. Unset, no pack reuses any (a profile's mods alone).
static PACK_USES: std::sync::OnceLock<fn(&Path, &Path) -> Vec<std::path::PathBuf>> = std::sync::OnceLock::new();

/// Sets [`PACK_USES`]' rule, once (a second call changes nothing).
pub fn set_pack_uses(rule: fn(&Path, &Path) -> Vec<std::path::PathBuf>) {
    let _ = PACK_USES.set(rule);
}

/// A mod `code_mods::find` found, with what [`ordered`]'s rule and the stamps read of it, made once: whether it is of
/// the emulators' layout, its code's hash ([`code_hash`], none without code files) and its patches'
/// (`code_mods::patch_hash`).
struct Hashed {
    m: ManifestMod,
    /// The reused pack it is of (its folder's name).
    pack: Option<String>,
    plain: bool,
    code: Option<String>,
    patches: Option<String>,
}

/// The name of the pack folder `d`.
fn folder_name(d: &Path) -> String {
    d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Every manifest mod of the profile at `profile` (none: no mods) as the game finds it, its pins in the mod store at
/// `store`, hashed ([`Hashed`]).
fn hashed(profile: Option<&Path>, store: Option<&Path>) -> Vec<Hashed> {
    let Some(dir) = profile else { return Vec::new() };
    let mut found = code_mods::find(dir, store);
    let mut packs: Vec<(String, String)> = Vec::new();
    // (a campaign's reused packs' mods (docs/modding/campaigns.md#reusing-a-mod-pack), as the game loads them: before
    // the pack's own, an id of the pack's own winning, their campaign and its inline submods left out)
    if let (Some(rule), Some(store)) = (PACK_USES.get(), store) {
        let mut theirs: Vec<code_mods::CodeMod> = Vec::new();
        for d in rule(dir, store) {
            for m in code_mods::find_reused(&d, Some(store)) {
                // (an id the pack's own mods have is theirs; a campaign's inline copy of it is no replacement unless
                // it can't run twice (code of its own: the game's split_frozen_copies): another runs beside it)
                let replaced = |o: &code_mods::CodeMod| {
                    o.id == m.id && (o.campaign.is_none() || (!o.unplayed && o.replaces_every_copy()))
                };
                if found.iter().chain(&theirs).any(replaced) {
                    continue;
                }
                found.retain(|o| o.id != m.id);
                packs.push((m.id.clone(), folder_name(&d)));
                theirs.push(m);
            }
        }
        theirs.append(&mut found);
        found = theirs;
    }
    found
        .into_iter()
        .map(|m| Hashed {
            plain: m.place == Place::Folder && !::code_mods::has_manifest(&m.path),
            code: (!m.files.is_empty()).then(|| code_hash(&m.files)),
            patches: ::code_mods::patch_hash(&m.files),
            pack: packs.iter().find(|(id, _)| *id == m.id).map(|(_, p)| p.clone()),
            m,
        })
        .collect()
}

/// What brings the mod `id` when it is not the list's own of the profile at `profile`: the campaign played, or a pack it
/// reuses.
#[must_use]
pub fn brought(profile: Option<&Path>, store: Option<&Path>, id: &str) -> Option<Brought> {
    let h = hashed(profile, store).into_iter().find(|h| h.m.id == id)?;
    h.m.campaign.map(Brought::Campaign).or(h.pack.map(Brought::Pack))
}

/// [`ordered`]'s rule over `mods`: those it keeps, in the list's order (those it does not name after, by id). `on`
/// says whether a mod is on, for a copy that brings an original's patches.
fn kept<'a>(mods: &'a [Hashed], choices: &Choices, on: impl Fn(&ManifestMod) -> bool) -> Vec<&'a Hashed> {
    // (a mod of the emulators' layout is left to a copy of its patches that brings them: one switched on whose code
    // the player accepted, as the game's `code_status` chooses. A copy off or not accepted takes nothing's place)
    let brought: Vec<&str> = mods
        .iter()
        .filter(|h| !h.plain && choices.broken.is_empty() && on(&h.m))
        .filter(|h| h.code.as_deref().is_some_and(|c| choices.is_accepted(&h.m.id, &h.m.from, c)))
        .filter_map(|h| h.patches.as_deref())
        .collect();
    let mut out: Vec<&Hashed> =
        mods.iter().filter(|h| !(h.plain && h.patches.as_deref().is_some_and(|p| brought.contains(&p)))).collect();
    out.sort_by(|a, b| (choices.place(&a.m.id).0, &a.m.id).cmp(&(choices.place(&b.m.id).0, &b.m.id)));
    out
}

/// The mods' stamp for the game folder's record (`mods-stamp`, the game's own compute: `api::loader`'s
/// `Loader::mods_stamp`): every manifest mod with code the build finds in the profile at `profile` ([`ordered`]), with
/// the list's order and switches, the acceptances and the switch table `switches` (`exefs_switch.txt`'s text, empty
/// for none) the build made.
#[must_use]
pub fn stamp(profile: Option<&Path>, store: Option<&Path>, switches: &str) -> mods_stamp::Stamp {
    Scan::read(profile, store).stamp(switches)
}

/// Every manifest mod with code the build finds in the profile at `profile`, as [`stamp`] hands them to `mods-stamp`,
/// each with its acceptance from the profile's trust file (`profile_mods::stamp`, build_driver::play::mods_stamp).
#[must_use]
pub fn found(profile: Option<&Path>, store: Option<&Path>) -> Vec<mods_stamp::Found> {
    Scan::read(profile, store).found()
}

fn found_of(mods: &[&Hashed], choices: &Choices, options: &patches::Options, in_pack: bool) -> Vec<mods_stamp::Found> {
    mods.iter()
        .map(|h| mods_stamp::Found {
            scope: mods_stamp::scope(in_pack, h.m.campaign.as_deref()),
            observe_only: observe_only(&h.m),
            code_hash: h.code.clone(),
            files: h.m.names(),
            id: h.m.id.clone(),
            manifest: true,
            accepted: choices.accepted(&h.m.id, &h.m.from).map(str::to_owned),
            option: options.get(&h.m.id).cloned(),
            switch: choices.story_switch(&h.m),
        })
        .collect()
}

/// The mods' stamp now, for game folder `game` played with the profile at `profile`: [`stamp`] with the switch table
/// the folder's last build made. `mods_stamp::compare` of the build record's stamp with this says what needs an
/// update first (nothing: the game is up to date with the mods).
#[must_use]
pub fn current_stamp(game: &Path, profile: Option<&Path>, store: Option<&Path>) -> mods_stamp::Stamp {
    Scan::read(profile, store).current_stamp(game)
}

/// The most bytes of the switch table [`current_stamp`] reads (the game's `api::loader::switch::FILE_MAX`).
const SWITCH_TABLE_MAX: u64 = 64 << 20;

/// A profile's mods with code, found once (`code_mods::find`: their files read) and their code hashed once: what the
/// game folder's name ([`mods_stamp`]) and the stamp now ([`current_stamp`]) are both made of, so a play's fast check
/// reads the mods once for the two.
pub struct Scan {
    profile: Option<PathBuf>,
    choices: Choices,
    mods: Vec<Hashed>,
    options: patches::Options,
}

impl Scan {
    /// Whether the profile is a mod pack's (`code_mods::is_pack`): its mods' sites share the pack's tables
    /// ([`mods_stamp::scope`]).
    fn in_pack(&self) -> bool {
        self.profile.as_deref().is_some_and(::code_mods::is_pack)
    }

    /// The mods of the profile at `profile` (none: no mods), its pins in the mod store at `store`.
    #[must_use]
    pub fn read(profile: Option<&Path>, store: Option<&Path>) -> Scan {
        Scan {
            profile: profile.map(Path::to_path_buf),
            choices: Choices::read(profile).with_reused(profile, store),
            mods: hashed(profile, store),
            options: Default::default(),
        }
    }

    /// These mods with the option each one's setting chooses now, by `chosen`: asked once for each mod whose code has an
    /// `[exefs.choice]`, the folder of the option (empty for one with no patch). Without this the stamp of a mod that is
    /// no switch says no option, so changing the setting would not be seen.
    #[must_use]
    pub fn choosing(mut self, chosen: &dyn Fn(&ManifestMod, &::code_mods::Choice) -> String) -> Scan {
        let with = |h: &Hashed| ::code_mods::choice_in(&h.m.files).map(|c| (h.m.id.clone(), chosen(&h.m, &c)));
        self.options = self.mods.iter().filter_map(with).collect();
        self
    }

    /// The options of [`Scan::choosing`], by mod: what [`patches::collect_with`] builds in where a mod is no switch.
    #[must_use]
    pub fn options(&self) -> &patches::Options {
        &self.options
    }

    /// [`mods_stamp`] of these mods: the game folder's name, `None` with no mod's code taken (or no profile).
    #[must_use]
    pub fn mods_stamp(&self) -> Option<String> {
        let profile = self.profile.as_deref()?;
        // (each mod as if on: a copy accepted leaves its original out whether it is on or off)
        let mods = kept(&self.mods, &self.choices, |_| true);
        let from: Vec<(String, String)> = mods.iter().map(|h| (h.m.id.clone(), h.m.from.clone())).collect();
        let every: Vec<String> = mods.iter().map(|h| h.m.id.clone()).collect();
        let layout = profile_mods::Layout::new(profile);
        let stamp = profile_mods::stamp(
            &layout,
            &found_of(&mods, &self.choices, &Default::default(), self.in_pack()),
            &from,
            &every,
        );
        // (no option: the folder is the same whatever a mod's setting chooses, and is built again there where it must)
        // (a folder's name: the list's hash, short; the build record keeps the whole stamp)
        (!stamp.mods.is_empty()).then(|| stamp.hash.get(..16).unwrap_or(&stamp.hash).to_owned())
    }

    /// [`stamp`] of these mods with the switch table `switches`.
    #[must_use]
    pub fn stamp(&self, switches: &str) -> mods_stamp::Stamp {
        let switched = mods_stamp::switch_mods(switches);
        mods_stamp::stamp(
            &self.found(),
            mods_stamp::Choices {
                list: &self.choices.order,
                switches: &switched,
                broken: !self.choices.broken.is_empty(),
            },
        )
    }

    /// [`current_stamp`] of these mods for game folder `game`: [`Scan::stamp`] with its switch table.
    #[must_use]
    pub fn current_stamp(&self, game: &Path) -> mods_stamp::Stamp {
        let table = game.join(crate::switches::FILE);
        let small = std::fs::metadata(&table).is_ok_and(|m| m.len() <= SWITCH_TABLE_MAX);
        let text = if small { std::fs::read_to_string(&table).unwrap_or_default() } else { String::new() };
        self.stamp(&text)
    }

    /// [`found`] of these mods.
    fn found(&self) -> Vec<mods_stamp::Found> {
        found_of(&kept(&self.mods, &self.choices, |m| self.choices.on(m)), &self.choices, &self.options, self.in_pack())
    }
}

/// The manifest mods of the profile at `profile` whose ExeFS patches and code modules the build reads (name, folder,
/// on: [`patches::Mod`]), in the list's order: its `mods/` folder's, and with the mod store at `store` its pins', its
/// campaign's inline submods' and its reused packs' ([`ordered`], the game's own set; a package's are never code). A
/// pin's code files are put in a folder of their own for the patch reader ([`pin_code_dir`]). A mod's `exefs/` is taken only when its `mod.toml` asks for [`EXEFS`]
/// and the player accepted its code as it is now ([`code_hash`]: the Mods tab's warning); without both its files are
/// not read (the game holds the mod until then). Every mod left out goes to `log`, with why.
pub fn exefs_mods(profile: Option<&Path>, store: Option<&Path>, log: &mut dyn FnMut(String)) -> Vec<patches::Mod> {
    let choices = Choices::read(profile).with_reused(profile, store);
    let mut out = Vec::new();
    // (with the store: a mod of the emulators' layout a pinned mod holds the code of is left to that one)
    for mut m in ordered(profile, store, &choices) {
        let brings = match m.place {
            Place::Folder => !patches::patch_files(&m.path).is_empty() || crate::modules::has_modules(&m.path),
            // (a pin's are its code files, read only when it asks for exefs)
            Place::Pin => m.files.iter().any(|(n, _)| n != ::code_mods::SITES),
            Place::Package => false,
        };
        if !brings {
            continue;
        }
        if m.place == Place::Pin {
            match store.map_or_else(|| Err("no mod store".to_owned()), |s| pin_code_dir(s, &m)) {
                Ok(dir) => m.path = dir,
                Err(why) => {
                    log(format!("exefs: {}: its code files could not be put for the build ({why})", m.id));
                    continue;
                }
            }
        }
        if !holds(&m.permissions, EXEFS) {
            log(format!(
                "exefs: {}: its exefs patches are not applied: its mod.toml does not ask for the permission exefs",
                m.id
            ));
            continue;
        }
        let on = choices.on(&m);
        let hash = (!m.files.is_empty()).then(|| code_hash(&m.files));
        let taken =
            choices.broken.is_empty() && hash.as_deref().is_some_and(|h| choices.is_accepted(&m.id, &m.from, h));
        if !taken {
            log(format!(
                "exefs: {}: its exefs patches are not applied: {}",
                m.id,
                if !choices.broken.is_empty() {
                    choices.broken.clone()
                } else if hash.is_none() {
                    "its code files cannot be read".to_string()
                } else {
                    "the player has not accepted its code as it is now (the Mods tab asks)".to_string()
                }
            ));
        }
        // (a mod of the emulators' layout not accepted is not built at all, not even behind a switch)
        if !taken && !::code_mods::has_manifest(&m.path) {
            continue;
        }
        out.push((m.id, m.path, on && taken));
    }
    out
}

/// The folder a pinned mod's code files are read from by the build, written once: `<store>/code/<content hash>` with its
/// `mod.toml` and its code files, a campaign's inline submod's `<content hash>+<its folder's name>`. The store keeps
/// its files by their hashes, in no folder a patch reader can open.
fn pin_code_dir(store: &Path, m: &ManifestMod) -> Result<PathBuf, String> {
    let Some(((_, _, hash), rest)) = ::code_mods::pin_of(store, &m.path) else {
        return Err(format!("{} is no pin's folder", m.path.display()));
    };
    let name = rest.last().map_or_else(|| hash.clone(), |sub| format!("{hash}+{sub}"));
    let dir = store.join("code").join(name);
    if ::code_mods::has_manifest(&dir) {
        return Ok(dir);
    }
    let tmp = build_base::fsx::temporary(&dir);
    let put = |rel: &str, bytes: &[u8]| {
        let path = tmp.join(rel);
        std::fs::create_dir_all(path.parent().unwrap_or(&tmp)).and_then(|()| std::fs::write(&path, bytes))
    };
    put(mod_manifest::NAME, &m.manifest)
        .and_then(|()| m.files.iter().try_for_each(|(rel, bytes)| put(rel, bytes)))
        .and_then(|()| build_base::fsx::rename(&tmp, &dir))
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// The patch mods put in the load order, whichever way each was installed (`mods`: the folder mods' and then the
/// pins'): the list order of the profile at `profile`, a pack's reused packs' mods before its own (from the mod store at
/// `store`: [`Choices::with_reused`]), with those that ask to load last (`mod.toml`'s
/// `"order": "last"`) behind the others. Where two patches write the same byte the later mod wins, as the game orders
/// their files.
pub fn in_load_order(mods: &mut [patches::Mod], profile: Option<&Path>, store: Option<&Path>) {
    let choices = Choices::read(profile).with_reused(profile, store);
    mods.sort_by_cached_key(|(id, dir, _)| (::code_mods::loads_last(dir), choices.place(id).0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn patches_follow_the_lists_order_with_the_mods_that_load_last_behind() {
        let d = crate::nup::tests::scratch("code-mods-last");
        for (name, order) in [("rando", "order = \"last\"\n"), ("a", ""), ("b", "")] {
            std::fs::create_dir_all(d.join(name)).unwrap();
            std::fs::write(d.join(name).join("mod.toml"), format!("id = \"x/{name}\"\n{order}")).unwrap();
        }
        // (as `manifest_mods` gathers them: a folder mod before the pins, whatever the list says of the two)
        std::fs::write(
            d.join("profile.json"),
            br#"{"v":1,"mods":[{"id":"rando","on":true},{"id":"b","on":true},{"id":"a","on":true}]}"#,
        )
        .unwrap();
        let mut mods: Vec<patches::Mod> =
            ["a", "rando", "b"].iter().map(|n| ((*n).to_owned(), d.join(n), true)).collect();
        in_load_order(&mut mods, Some(&d), None);
        assert_eq!(mods.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["b", "a", "rando"]);
    }

    #[test]
    fn ids_and_places_as_the_game_reads_them() {
        assert!(id_valid("a-b/c.d_e1") && !id_valid("A/b") && !id_valid("a/b\tc") && !id_valid("a/-b"));
        assert!(folder_matches("anything", "a/b") && folder_matches("x/a/b", "a/b") && !folder_matches("x/ab", "a/b"));
    }

    #[test]
    fn the_code_hash_is_the_games() {
        let d = crate::nup::tests::scratch("code-mods");
        std::fs::create_dir_all(d.join("mods/m/exefs")).unwrap();
        std::fs::write(d.join("mods/m/mod.toml"), b"id = \"a/b\"\npermissions = [\"exefs\", \"hooks.unsafe\"]\n")
            .unwrap();
        std::fs::write(d.join("mods/m/sites.toml"), b"format = 1\n").unwrap();
        std::fs::write(d.join("mods/m/exefs/x.ips"), b"PATCHEOF").unwrap();
        let m = &ordered(Some(&d), None, &Choices::default())[0];
        assert_eq!(m.names(), ["exefs/x.ips", "sites.toml"]);
        let both = code_hash(&m.files);
        let mut h = Sha256::new();
        for (n, b) in [("exefs/x.ips", &b"PATCHEOF"[..]), ("sites.toml", b"format = 1\n")] {
            h.update(n.as_bytes());
            h.update([0]);
            h.update((b.len() as u64).to_le_bytes());
            h.update(b);
        }
        assert_eq!(both, format!("sha256:{}", build_base::key::to_hex(&h.finalize())));
        // (with its sites alone: the SHA-256 of that file, as the game hashes it)
        std::fs::write(d.join("mods/m/mod.toml"), b"id = \"a/b\"\npermissions = [\"hooks.unsafe\"]\n").unwrap();
        let m = &ordered(Some(&d), None, &Choices::default())[0];
        assert_eq!(
            code_hash(&m.files),
            format!("sha256:{}", build_base::key::to_hex(&Sha256::digest(b"format = 1\n")))
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn mods_are_found_in_the_lists_order() {
        let d = crate::nup::tests::scratch("code-mods-order");
        for (dir, id) in [("mods/one", "x/one"), ("mods/x/two", "x/two"), ("mods/y/z", "x/wrong")] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            std::fs::write(d.join(dir).join("mod.toml"), format!("id = \"{id}\"\n")).unwrap();
        }
        std::fs::create_dir_all(d.join("mods/emu/exefs")).unwrap();
        std::fs::write(d.join("profile.json"), br#"{"v":1,"mods":[{"id":"x/two","on":false}]}"#).unwrap();
        std::fs::write(
            d.join("trust.json"),
            br#"{"mods":[{"id":"x/two","from":"f","accepted":"sha256:1"},{"id":"x/one","accepted":"sha256:1"}]}"#,
        )
        .unwrap();
        let choices = Choices::read(Some(&d));
        assert_eq!(choices.place("x/two"), (0, false));
        assert!(choices.is_accepted("x/two", "f", "sha256:1") && !choices.is_accepted("x/one", "f", "sha256:1"));
        assert!(!choices.is_accepted("x/two", "g", "sha256:1"), "another copy of the id: not accepted");
        let ids: Vec<String> = ordered(Some(&d), None, &choices).into_iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            ["x/two", "x/one"],
            "the list's first, then by id; a misplaced folder and an emulator mod without code are none"
        );
        assert!(ordered(None, None, &Choices::read(None)).is_empty(), "no profile: no mods");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_mod_toml_is_a_manifest_and_a_mod_json_none() {
        let d = crate::nup::tests::scratch("code-mods-toml");
        std::fs::create_dir_all(d.join("mods/t")).unwrap();
        std::fs::write(d.join("mods/t/mod.toml"), b"id = \"a/t\"\npermissions = [\"exefs\"]\n").unwrap();
        let found = ordered(Some(&d), None, &Choices::default());
        assert_eq!(
            found.iter().map(|m| (m.id.as_str(), m.permissions.clone())).collect::<Vec<_>>(),
            [("a/t", vec![EXEFS.to_owned()])]
        );
        // (a mod.json is no manifest: the game takes nothing of the folder, nor does the build)
        std::fs::remove_file(d.join("mods/t/mod.toml")).unwrap();
        std::fs::write(d.join("mods/t/mod.json"), br#"{"id":"a/t"}"#).unwrap();
        assert!(ordered(Some(&d), None, &Choices::default()).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_packaged_and_a_stored_mods_code_is_found_and_stamped() {
        // (B9: the builder's stamp and sites once read only folders; a package and a pin are the game's mods too)
        let d = crate::nup::tests::scratch("code-mods-package");
        let zip = code_mods::testkit::zip_stored(&[
            ("mod.toml", b"id = \"a/packed\"\npermissions = [\"hooks.unsafe\"]\n"),
            ("sites.toml", b"format = 1\n"),
        ]);
        std::fs::create_dir_all(d.join("mods")).unwrap();
        std::fs::write(d.join("mods/p.lsmod"), zip).unwrap();
        let hash = format!("sha256:{}", build_base::key::to_hex(&Sha256::digest(b"format = 1\n")));
        let from = ordered(Some(&d), None, &Choices::default())[0].from.clone();
        assert!(from.starts_with("content:sha256:"), "a package is bound to its content");
        std::fs::write(d.join("trust.json"), format!(r#"{{"mods":[{{"id":"a/packed","accepted":"{hash}"}}]}}"#))
            .unwrap();
        assert!(stamp(Some(&d), None, "").mods.is_empty(), "an entry with no from counts for nothing");
        assert!(mods_stamp(&d, None).is_none());
        std::fs::write(
            d.join("trust.json"),
            format!(r#"{{"mods":[{{"id":"a/packed","from":"{from}","accepted":"{hash}"}}]}}"#),
        )
        .unwrap();
        let s = stamp(Some(&d), None, "");
        assert_eq!(s.mods.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a/packed"], "{s:?}");
        assert!(mods_stamp(&d, None).is_some(), "an accepted package: a build of its own");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_campaign_s_reused_packs_code_mods_are_found_and_stamped() {
        // (docs/modding/campaigns.md#reusing-a-mod-pack: the build's mods are the game's, a reused pack's with the
        // pack's own (in the stamp's order: the list's, then by id); its campaign and its inline submods left out; an
        // id the pack has too is the pack's)
        set_pack_uses(|dir, _| {
            std::fs::read_to_string(dir.join("uses-for-test"))
                .map_or_else(|_| Vec::new(), |t| t.lines().map(std::path::PathBuf::from).collect())
        });
        let d = crate::nup::tests::scratch("code-mods-pack-uses");
        let (pack, reused, store) = (d.join("p"), d.join("t"), d.join("store"));
        let put = |dir: &Path, id: &str, extra: &str| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("mod.toml"), format!("id = \"{id}\"\npermissions = [\"hooks.unsafe\"]\n{extra}"))
                .unwrap();
            std::fs::write(dir.join("sites.toml"), format!("format = 1\n# {id}\n")).unwrap();
        };
        put(&pack.join("mods/me/tale"), "me/tale", "[campaign]\n");
        put(&pack.join("mods/tb/shared"), "tb/shared", "");
        put(&reused.join("mods/tb/lib"), "tb/lib", "");
        put(&reused.join("mods/tb/shared"), "tb/shared", "");
        put(&reused.join("mods/tb/story"), "tb/story", "[campaign]\n");
        put(&reused.join("mods/tb/story/mods/look"), "tb/story.look", "");
        std::fs::create_dir_all(&store).unwrap();
        let ids = |p: &Path| -> Vec<(String, std::path::PathBuf)> {
            ordered(Some(p), Some(&store), &Choices::default()).into_iter().map(|m| (m.id, m.path)).collect()
        };
        let alone = ids(&pack);
        assert_eq!(alone.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["me/tale", "tb/shared"]);
        std::fs::write(pack.join("uses-for-test"), reused.to_string_lossy().as_bytes()).unwrap();
        let with = ids(&pack);
        assert_eq!(
            with.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(),
            ["me/tale", "tb/lib", "tb/shared"],
            "the reused pack's lib; its campaign and inline submod left out"
        );
        assert_eq!(with[2].1, pack.join("mods/tb/shared"), "an id the pack has too: the pack's copy");
        let lib = std::fs::read(reused.join("mods/tb/lib/sites.toml")).unwrap();
        let hash = format!("sha256:{}", build_base::key::to_hex(&Sha256::digest(&lib)));
        std::fs::write(pack.join("trust.json"), format!(r#"{{"mods":[{{"id":"tb/lib","accepted":"{hash}"}}]}}"#))
            .unwrap();
        let from = ordered(Some(&pack), Some(&store), &Choices::default())[1].from.clone();
        std::fs::write(
            pack.join("trust.json"),
            format!(r#"{{"mods":[{{"id":"tb/lib","from":"{from}","accepted":"{hash}"}}]}}"#),
        )
        .unwrap();
        let s = stamp(Some(&pack), Some(&store), "");
        assert!(s.mods.iter().any(|e| e.id == "tb/lib"), "the stamp counts the reused pack's code: {s:?}");
        // (BeanBot 8403 F1: the reused pack's own switches: tb/lib off in its list is off for the build)
        std::fs::write(reused.join("profile.json"), r#"{"v":1,"mods":[{"id":"tb/lib","on":false}]}"#).unwrap();
        let c = Choices::read(Some(&pack)).with_reused(Some(&pack), Some(&store));
        assert_eq!(c.place("tb/lib"), (0, false), "first, off as its pack says");
        // (where two patches write one byte the later mod wins: the pack's own, never a mod of the pack it reuses)
        std::fs::write(
            pack.join("profile.json"),
            r#"{"v":1,"mods":[{"id":"me/tale","on":true},{"id":"tb/shared","on":true}]}"#,
        )
        .unwrap();
        let mut mods: Vec<patches::Mod> = [("tb/shared", &pack), ("tb/lib", &reused)]
            .map(|(id, p)| (id.to_owned(), p.join("mods").join(id), true))
            .to_vec();
        in_load_order(&mut mods, Some(&pack), Some(&store));
        assert_eq!(mods.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["tb/lib", "tb/shared"]);
        // (BeanBot 8387 F3: the campaign freezes tb/lib as a code-less copy: the reused lib's code is still built, as
        // the game splits the two; a frozen copy with code of its own replaces it)
        std::fs::create_dir_all(pack.join("mods/me/tale/mods/lib")).unwrap();
        std::fs::write(pack.join("mods/me/tale/mods/lib/mod.toml"), "id = \"tb/lib\"\n").unwrap();
        let with = ids(&pack);
        let lib = with.iter().find(|(i, _)| i == "tb/lib").unwrap();
        assert_eq!(lib.1, reused.join("mods/tb/lib"), "the reused lib's code, beside the script-only frozen copy");
        put(&pack.join("mods/me/tale/mods/lib"), "tb/lib", "");
        let with = ids(&pack);
        let lib = with.iter().find(|(i, _)| i == "tb/lib").unwrap();
        assert_eq!(lib.1, pack.join("mods/me/tale/mods/lib"), "a frozen copy with code replaces it");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A campaign's inline submod is off while its campaign is not the one played, as the game never loads it then: its
    /// patches are not built in for good, its code module is not taken, and a mod whose patches it copies is not left
    /// out for it.
    #[test]
    fn an_inline_submods_code_is_off_unless_its_campaign_is_played() {
        let d = crate::nup::tests::scratch("code-mods-unplayed");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("mods/a/tale/mod.toml", b"id = \"a/tale\"\n[campaign]\n");
        put("mods/a/tale/mods/x/mod.toml", b"id = \"a/x\"\npermissions = [\"exefs\"]\n");
        for dir in ["mods/a/tale/mods/x", "mods/orig"] {
            put(&format!("{dir}/exefs/S0.ips"), b"PATCHEOF");
            put(&format!("{dir}/exefs/subsdk9"), b"a module");
        }
        let accepted: Vec<String> = hashed(Some(&d), None)
            .iter()
            .filter_map(|h| {
                let hash = h.code.as_deref()?;
                Some(format!(r#"{{"id":"{}","from":"{}","accepted":"{hash}"}}"#, h.m.id, h.m.from))
            })
            .collect();
        assert_eq!(accepted.len(), 2);
        put("trust.json", format!(r#"{{"mods":[{}]}}"#, accepted.join(",")).as_bytes());
        let mut folders = Vec::new();
        for on in [true, false] {
            put("profile.json", format!(r#"{{"v":1,"mods":[{{"id":"a/tale","on":{on}}}]}}"#).as_bytes());
            let taken: Vec<(String, bool)> =
                exefs_mods(Some(&d), None, &mut |_| {}).into_iter().map(|(id, _, on)| (id, on)).collect();
            let built: Vec<String> = stamp(Some(&d), None, "").mods.into_iter().map(|e| e.id).collect();
            if on {
                assert_eq!(taken, [("a/x".to_owned(), true)], "played: its code, the original left to it");
                assert_eq!(built, ["a/x"]);
            } else {
                assert_eq!(taken, [("a/x".to_owned(), false), ("local/orig".to_owned(), true)], "not played: off");
                assert_eq!(built, ["local/orig"]);
            }
            folders.push(mods_stamp(&d, None));
        }
        assert_ne!(folders[0], folders[1], "the module is only in the played campaign's build");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The played campaign's own copy of an id is on with its story in a mod pack, whatever the list says; in the
    /// player's own profile it has a switch of its own, on with no entry, and the player's own mod of that id has theirs.
    #[test]
    fn a_played_campaigns_own_copy_has_no_switch_of_the_players_mod_of_its_id() {
        let root = crate::nup::tests::scratch("code-mods-with-story");
        for in_pack in [true, false] {
            let d = root.join(if in_pack { "modpacks/local.tale" } else { "own" });
            let put = |rel: &str, bytes: &[u8]| {
                let p = d.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, bytes).unwrap();
            };
            if in_pack {
                put("modpack.json", b"{}");
            }
            put("mods/a/tale/mod.toml", b"id = \"a/tale\"\n[campaign]\n");
            for dir in ["mods/a/tale/mods/x", "mods/a/x"] {
                put(&format!("{dir}/mod.toml"), b"id = \"a/x\"\npermissions = [\"exefs\"]\n");
                put(&format!("{dir}/exefs/S0.ips"), format!("PATCH{dir}").as_bytes());
            }
            let own = r#",{"id":"a/x","on":false}"#;
            let apart = |on: bool| format!(r#"{own},{{"id":"a/tale~a/x","brought":"a/tale","on":{on}}}"#);
            for (entry, on) in [
                (own.to_owned(), true),
                (own.replace("false", "true"), true),
                (apart(false), false),
                (apart(true), true),
                (String::new(), true),
            ] {
                put("profile.json", format!(r#"{{"v":1,"mods":[{{"id":"a/tale","on":true}}{entry}]}}"#).as_bytes());
                let mods = hashed(Some(&d), None);
                let x = mods.iter().find(|h| h.m.id == "a/x").unwrap();
                let (from, hash) = (&x.m.from, x.code.as_deref().unwrap());
                let trust = format!(r#"{{"mods":[{{"id":"a/x","from":"{from}","accepted":"{hash}"}}]}}"#);
                put("trust.json", trust.as_bytes());
                let taken = exefs_mods(Some(&d), None, &mut |_| {});
                let own = ("a/x".to_owned(), d.join("mods/a/tale/mods/x"), in_pack || on);
                assert_eq!(taken, [own], "in a pack: {in_pack}, the entry {entry:?}");
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The switch the player gave one campaign's inline mod is not the one of another campaign's of the same id: that
    /// one's code is built as with no entry, so the game, which has it on, does not wait for a build at every start.
    #[test]
    fn another_campaigns_switch_is_not_the_played_ones() {
        let d = crate::nup::tests::scratch("code-mods-other-switch");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        for (name, id) in [("old", "a/old"), ("tale", "a/tale")] {
            put(&format!("mods/a/{name}/mod.toml"), format!("id = \"{id}\"\n[campaign]\n").as_bytes());
            put(&format!("mods/a/{name}/mods/x/mod.toml"), b"id = \"a/x\"\npermissions = [\"exefs\"]\n");
            put(&format!("mods/a/{name}/mods/x/exefs/S0.ips"), format!("PATCH{name}").as_bytes());
        }
        for (by, on) in [("a/old", true), ("a/tale", false)] {
            let list = format!(
                r#"{{"v":1,"mods":[{{"id":"a/old","on":false}},{{"id":"a/tale","on":true}},{{"id":"a/x","brought":"{by}","on":false}}]}}"#
            );
            put("profile.json", list.as_bytes());
            let mods = hashed(Some(&d), None);
            let x = mods.iter().find(|h| h.m.id == "a/x").unwrap();
            let (from, hash) = (&x.m.from, x.code.as_deref().unwrap());
            let trust = format!(r#"{{"mods":[{{"id":"a/x","from":"{from}","accepted":"{hash}"}}]}}"#);
            put("trust.json", trust.as_bytes());
            let taken = exefs_mods(Some(&d), None, &mut |_| {});
            assert_eq!(taken, [("a/x".to_owned(), d.join("mods/a/tale/mods/x"), on)], "the switch of {by}'s");
            let built: Vec<String> = stamp(Some(&d), None, "").mods.into_iter().map(|e| e.id).collect();
            assert_eq!(built, if on { vec!["a/x"] } else { Vec::new() }, "the stamp: {by}'s");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_emulator_mods_exefs_is_taken_once_accepted_and_a_converted_copy_replaces_it() {
        let d = crate::nup::tests::scratch("code-mods-plain");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("mods/My Mod/exefs/E0.ips", b"PATCHEOF");
        put("mods/My Mod/sites.toml", b"format = 1\n");
        let take = || exefs_mods(Some(&d), None, &mut |_| {}).into_iter().map(|(n, _, on)| (n, on)).collect::<Vec<_>>();
        assert!(take().is_empty(), "not accepted: not built");
        assert!(mods_stamp(&d, None).is_none());
        let found = ordered(Some(&d), None, &Choices::default());
        assert_eq!(found[0].names(), ["exefs/E0.ips"], "its sites.toml is not its code");
        let (hash, from) = (code_hash(&found[0].files), found[0].from.clone());
        let trust = format!(r#"{{"mods":[{{"id":"local/My Mod","from":"{from}","accepted":"{hash}"}}]}}"#);
        put("trust.json", trust.as_bytes());
        assert_eq!(take(), [(String::from("local/My Mod"), true)], "accepted");
        assert!(mods_stamp(&d, None).is_some(), "a build of its own");
        put("mods/local~my-mod/mod.toml", b"id = \"local/my-mod\"\npermissions = [\"exefs\"]\n");
        put("mods/local~my-mod/exefs/E0.ips", b"PATCHEOF");
        let original = |on| (String::from("local/My Mod"), on);
        let copied = |on| (String::from("local/my-mod"), on);
        assert_eq!(take(), [original(true), copied(false)], "a copy not accepted takes nothing's place");
        // (a sites.toml the copy gained since: the same patches still, taken once the copy brings them)
        put("mods/local~my-mod/sites.toml", b"format = 1\n");
        let copy = ordered(Some(&d), None, &Choices::default()).into_iter().find(|m| m.id == "local/my-mod").unwrap();
        let both = format!(
            r#"{{"mods":[{{"id":"local/My Mod","from":"{from}","accepted":"{hash}"}},{{"id":"local/my-mod","from":"{}","accepted":"{}"}}]}}"#,
            copy.from,
            code_hash(&copy.files)
        );
        put("trust.json", both.as_bytes());
        assert_eq!(take(), [copied(true)], "the converted copy alone");
        put("profile.json", br#"{"v":1,"mods":[{"id":"local/My Mod","on":true},{"id":"local/my-mod","on":false}]}"#);
        assert_eq!(take(), [original(true), copied(false)], "the copy switched off: the original is built");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_build_takes_no_file_the_acceptance_did_not_hash() {
        let d = crate::nup::tests::scratch("code-mods-unhashed");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("mods/m/exefs/a.ips", b"PATCHEOF");
        put("mods/m/exefs/.pchtxt", b"@enabled");
        put("mods/m/exefs/SUBSDK9", b"x");
        put("elsewhere/b.ips", b"PATCHEOF");
        let m = d.join("mods/m");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("elsewhere/b.ips"), m.join("exefs/b.ips")).unwrap();
            std::os::unix::fs::symlink(d.join("elsewhere/b.ips"), m.join("exefs/subsdk0")).unwrap();
        }
        assert_eq!(patches::patch_files(&m), ["a.ips"]);
        assert!(!crate::modules::has_modules(&m));
        // (a folder named mod.toml makes no manifest mod: still of the emulators' layout, not built until accepted)
        std::fs::create_dir_all(m.join("mod.toml")).unwrap();
        assert!(exefs_mods(Some(&d), None, &mut |_| {}).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_manifest_mods_exefs_is_taken_under_its_permission_and_acceptance() {
        let d = crate::nup::tests::scratch("code-mods-exefs");
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("mods/emu/exefs/E0.ips", b"PATCHEOF");
        put("mods/code/mod.toml", b"id = \"a/code\"\npermissions = [\"exefs\"]\n");
        put("mods/code/exefs/E0.ips", b"PATCHEOF");
        put("mods/bare/mod.toml", b"id = \"a/bare\"\n");
        put("mods/bare/exefs/E0.ips", b"PATCHEOF");
        put("profile.json", br#"{"v":1,"mods":[{"id":"a/code","on":true}]}"#);
        let take = |log: &mut Vec<String>| {
            exefs_mods(Some(&d), None, &mut |l| log.push(l)).into_iter().map(|(n, _, on)| (n, on)).collect::<Vec<_>>()
        };
        let mut log = Vec::new();
        assert_eq!(take(&mut log), [(String::from("a/code"), false)], "not accepted: off; an emulator mod is none");
        assert!(log.iter().any(|l| l.contains("a/bare") && l.contains("does not ask for the permission exefs")));
        assert!(log.iter().any(|l| l.contains("a/code") && l.contains("has not accepted")));
        let hash = code_hash(&[("exefs/E0.ips".to_owned(), b"PATCHEOF".to_vec())]);
        let from = code_mods::from_content(&code_mods::InTree { tree: &code_mods::Fs, dir: &d.join("mods/code") });
        let trust = format!("{{\"mods\":[{{\"id\":\"a/code\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}");
        put("trust.json", trust.as_bytes());
        assert_eq!(take(&mut Vec::new()), [(String::from("a/code"), true)], "accepted");
        // (its mod.toml edited: another copy, asked again)
        put("mods/code/mod.toml", b"id = \"a/code\"\npermissions = [\"exefs\"]\n# more\n");
        assert_eq!(take(&mut Vec::new())[0], (String::from("a/code"), false), "its mod.toml changed: held again");
        put("mods/code/mod.toml", b"id = \"a/code\"\npermissions = [\"exefs\"]\n");
        // (its code changed since: held again)
        put("mods/code/exefs/E0.ips", b"PATCH\0\0\0EOF");
        assert_eq!(take(&mut Vec::new())[0], (String::from("a/code"), false), "its code changed: held again");
        // (a profile.json that cannot be read takes no mod's code)
        put("trust.json", trust.as_bytes());
        put("mods/code/exefs/E0.ips", b"PATCHEOF");
        put("profile.json", b"{");
        assert_eq!(take(&mut Vec::new()), [(String::from("a/code"), false)], "a broken list: held");
        assert!(exefs_mods(None, None, &mut |_| {}).is_empty(), "no profile: none");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
