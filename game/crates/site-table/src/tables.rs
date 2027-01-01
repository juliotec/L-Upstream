//! The repository's site tables, each owner's in a file of its own, all in the one format ([`crate::table`]): each
//! game's sites and named locations, in its package (`games/<id>/sites.toml`), and each built-in mod's (its folder's
//! `sites.toml`, in `game/mods/` or in a package's `mods/`), each site with where it is in each supported build
//! (`builds.<id>`), and what the host gives the sites, read from them ([`Tables::host`]).
//!
//! [`load`] reads a build's sites: the rows of the game whose table names the build, then each built-in mod's that is
//! for it, by its folder's name (the order of several hooks at one instruction), checked whole. No other game's rows are
//! looked at. A site with no entry for the build is found by its signature when it has one (the lifter's search:
//! [`Site::located`] is false). A required site with neither stops the build when it is the game's (a table that lost a
//! site); a built-in mod's leaves all of that mod's sites out ([`Loaded::left_out`], with why), the others going on, and
//! the game holds the mod back with the same reason (game-sites' `build.rs` reads which sites a build places from these
//! same tables). A build no game's table names is one the tables do not support (`None`, nothing placed).

use crate::host::{HostList, HostSite, HostValue, host_sites, values_of};
use crate::table::{Site, TableError, build_entry, check_sites, merge, names_build, parse_definitions, parse_toml};
use std::fmt;
use std::path::{Path, PathBuf};
use toml::Table;

/// What the owner of a game's sites starts with: `game/<id>` (`games/<id>/sites.toml`).
pub const PACKAGE: &str = "game/";

/// Whether the sites of `owner` are a game's own, every mod's to use, and not one mod's.
#[must_use]
pub fn is_games(owner: &str) -> bool {
    owner.starts_with(PACKAGE)
}

/// A folder's sites file, beside a mod's `mod.toml`.
pub const DEFINITIONS: &str = "sites.toml";

/// Why the tables cannot be read.
#[derive(Debug)]
pub enum ReadError {
    /// A table that does not follow the format.
    Table(TableError),
    /// A table's file could not be read.
    Io {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Table(e) => e.fmt(f),
            ReadError::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ReadError::Table(e) => Some(e),
            ReadError::Io { source, .. } => Some(source),
        }
    }
}

impl From<TableError> for ReadError {
    fn from(e: TableError) -> Self {
        ReadError::Table(e)
    }
}

/// Where a package keeps its list of named locations.
const LISTS: [&str; 2] = ["src/locations.rs", "crates/game-core/src/locations.rs"];

/// One owner's sites file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Its owner: a game (`game/<id>`), or a built-in mod's id (`system/<name>`).
    pub owner: String,
    /// The game whose package it is in; `None`: a mod of every game.
    pub game: Option<String>,
    /// Its `sites.toml`.
    pub file: PathBuf,
}

impl Folder {
    /// Whether it is a game's own table.
    #[must_use]
    pub fn is_games(&self) -> bool {
        is_games(&self.owner)
    }
}

/// A built-in mod a build left out: one of its required sites has no place in the build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// The mod's id.
    pub owner: String,
    /// Why, in the words the log and the Mods tab say.
    pub why: String,
}

/// A build's sites, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Every site the build places, the game's then each taken mod's, in the rows' order; one with no entry for the
    /// build is to be found by its signature ([`Site::located`]).
    pub sites: Vec<Site>,
    /// Each site's owner, by its index in [`Loaded::sites`].
    pub owners: Vec<String>,
    /// The built-in mods whose sites the build left out, and why.
    pub left_out: Vec<LeftOut>,
}

/// The site tables' folder (`game`): every owner's sites file.
#[derive(Clone, Debug)]
pub struct Tables {
    dir: PathBuf,
}

impl Tables {
    /// The tables in `dir` (the repository's `game`).
    pub fn new(dir: impl Into<PathBuf>) -> Tables {
        Tables { dir: dir.into() }
    }

    /// Every sites file: each game's (`games/<id>/sites.toml`, beside the tables' folder), by its id, then each built-in
    /// mod's (`mods/<name>/sites.toml`, here or in a game's package), by the folder's name. A built-in mod's sites are
    /// the game's own as the game's are: each has its flag and slot, made from its row ([`Tables::host`]).
    pub fn folders(&self) -> Vec<Folder> {
        let list = |dir: PathBuf| {
            let entries = std::fs::read_dir(dir).into_iter().flatten().filter_map(Result::ok);
            let mut out: Vec<(String, PathBuf)> =
                entries.map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
            out.sort();
            out
        };
        // (`..`, not the path's parent: a build script names the folder as `<its crate>/../..`)
        let games = list(self.dir.join("../games"));
        let mut mods: Vec<(String, PathBuf, Option<String>)> =
            list(self.dir.join("mods")).into_iter().map(|(n, p)| (n, p, None)).collect();
        for (id, at) in &games {
            mods.extend(list(at.join("mods")).into_iter().map(|(n, p)| (n, p, Some(id.clone()))));
        }
        mods.sort();
        let mut out: Vec<Folder> = games
            .into_iter()
            .map(|(id, at)| Folder { owner: format!("{PACKAGE}{id}"), file: at.join(DEFINITIONS), game: Some(id) })
            .collect();
        out.extend(mods.into_iter().map(|(n, at, game)| Folder {
            owner: format!("system/{n}"),
            file: at.join(DEFINITIONS),
            game,
        }));
        out.retain(|f| f.file.is_file());
        out
    }

    /// The sites file of the game whose table names build `id` (its whole id, or a table's key for it); `None` when no
    /// game's does.
    pub fn game_of(&self, id: &str) -> Result<Option<Folder>, ReadError> {
        for f in self.folders().into_iter().filter(Folder::is_games) {
            let rows = parse_definitions(&self.read(&f.file)?, &self.shown(&f.file))?;
            if rows.iter().any(|d| build_entry(d, id).is_some()) {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }

    /// Every sites file with its owner, in [`Tables::folders`]' order.
    pub fn definition_files(&self) -> Vec<(String, PathBuf)> {
        self.folders().into_iter().map(|f| (f.owner, f.file)).collect()
    }

    /// The builds the games' sites name (each `builds` key, the shortest of those that name one build), sorted: the
    /// supported builds, by the first digits of their ids.
    pub fn builds(&self) -> Result<Vec<String>, ReadError> {
        let mut rows = Vec::new();
        for path in self.folders().into_iter().filter(Folder::is_games).map(|f| f.file) {
            rows.extend(parse_definitions(&self.read(&path)?, &self.shown(&path))?);
        }
        let mut keys: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("builds").and_then(toml::Value::as_table))
            .flat_map(|b| b.keys().cloned())
            .collect();
        keys.sort();
        keys.sort_by_key(String::len);
        let mut out: Vec<String> = Vec::new();
        for k in keys {
            if !out.iter().any(|o| names_build(o, &k)) {
                out.push(k);
            }
        }
        out.sort();
        Ok(out)
    }

    /// Every site's row, each game's then each built-in mod's ([`Tables::definition_files`]), each with its owner. A
    /// site defined twice (by two owners, or twice by one) is refused: a site has one owner.
    pub fn owned_definitions(&self) -> Result<Vec<(String, Table)>, ReadError> {
        let mut out: Vec<(String, Table)> = Vec::new();
        for (owner, path) in self.definition_files() {
            let shown = self.shown(&path);
            for def in parse_definitions(&self.read(&path)?, &shown)? {
                let name = def.get("name").and_then(toml::Value::as_str).unwrap_or_default().to_owned();
                if let Some((first, _)) =
                    out.iter().find(|(_, d)| d.get("name").and_then(toml::Value::as_str) == Some(&name))
                {
                    return Err(TableError {
                        place: shown,
                        site: Some(name),
                        what: format!("defined by {first} already: a site has one owner"),
                    }
                    .into());
                }
                out.push((owner.clone(), def));
            }
        }
        Ok(out)
    }

    /// The named locations the games' Rust reads: the `locations!` list of each package that has one, beside its own code
    /// (`games/<id>/src/locations.rs`) or in its game-core (`games/<id>/crates/game-core/src/locations.rs`), sorted.
    pub fn game_lists(&self) -> Vec<PathBuf> {
        let packages = std::fs::read_dir(self.dir.join("../games")).into_iter().flatten().filter_map(Result::ok);
        let mut lists: Vec<PathBuf> = packages.flat_map(|e| self.lists_of(&e.file_name().to_string_lossy())).collect();
        lists.sort();
        lists
    }

    /// Those of [`Tables::game_lists`] that are the package `game`'s own: what its code can read.
    pub fn lists_of(&self, game: &str) -> Vec<PathBuf> {
        let package = self.dir.join("../games").join(game);
        LISTS.iter().map(|list| package.join(list)).filter(|p| p.is_file()).collect()
    }

    /// `path` as messages name it: from the repository's root (`games/<id>/sites.toml`).
    pub fn shown(&self, path: &Path) -> String {
        let root = self.dir.parent().unwrap_or(&self.dir);
        let rel = path.strip_prefix(self.dir.join("..")).or_else(|_| path.strip_prefix(root)).unwrap_or(path);
        rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
    }

    /// A table's text.
    pub fn read(&self, path: &Path) -> Result<String, ReadError> {
        std::fs::read_to_string(path).map_err(|source| ReadError::Io { path: path.into(), source })
    }

    /// The values and tables the data rules read: each game's `[[value]]` and `[[table]]` ([`crate::host::values_of`],
    /// in its order). Only a game's file has them: a built-in mod's that holds one is refused.
    pub fn values(&self) -> Result<Vec<(String, HostValue)>, ReadError> {
        let mut out = Vec::new();
        for f in self.folders() {
            let shown = self.shown(&f.file);
            let doc = parse_toml(&self.read(&f.file)?, &shown)?;
            if f.is_games() {
                out.extend(values_of(&doc, &shown)?);
            } else if let Some(k) = ["value", "table"].into_iter().find(|k| doc.contains_key(*k)) {
                let what = format!("[[{k}]]: the values and tables the data rules read are a game's");
                return Err(TableError { place: shown, site: None, what }.into());
            }
        }
        Ok(out)
    }

    /// Every site the host gives a flag and a slot ([`host_sites`]: each row that is not a data rule, every owner's,
    /// in [`Tables::owned_definitions`]' order).
    pub fn host_sites(&self) -> Result<Vec<HostSite>, ReadError> {
        let rows = self.owned_definitions()?;
        host_sites(&rows).map_err(|what| TableError { place: "the site tables".into(), site: None, what }.into())
    }

    /// What the host gives the sites ([`HostList`]), read from every owner's rows and the games' values and tables;
    /// `None` when there is no sites file.
    pub fn host(&self) -> Result<Option<HostList>, ReadError> {
        if self.folders().is_empty() {
            return Ok(None);
        }
        Ok(Some(HostList::new(&self.host_sites()?, self.values()?)))
    }
}

/// The build's sites ([`Loaded`]), or `None` when the tables do not support it: no game's table names it. The id may
/// come padded to 64 digits (an NSO header's). `host`: the host's list, for the rule on who may change the outcome on a
/// worker thread (`None`: no host list, the rule left out).
pub fn load(tables: &Tables, build_id: &str, host: Option<&HostList>) -> Result<Option<Loaded>, ReadError> {
    let id: String = build_id.to_ascii_lowercase().chars().take(40).collect();
    if id.is_empty() {
        return Ok(None);
    }
    let owned = tables.owned_definitions()?;
    let Some(base) = tables.game_of(&id)? else { return Ok(None) };
    let mut out = Loaded::default();
    let mut raws = Vec::new();
    for folder in tables.folders() {
        // (another game's: its code may look the same where a signature is searched)
        if folder.game.is_some() && folder.game != base.game {
            continue;
        }
        let rows: Vec<Table> = owned.iter().filter(|(o, _)| *o == folder.owner).map(|(_, d)| d.clone()).collect();
        let shown = tables.shown(&folder.file);
        let (mine, unlocated) = merge(&rows, &id, &shown)?;
        if unlocated.is_empty() {
            out.owners.extend(std::iter::repeat_n(folder.owner.clone(), mine.len()));
            raws.extend(mine);
        } else if folder.is_games() {
            return Err(TableError {
                place: shown,
                site: unlocated.first().cloned(),
                what: format!(
                    "no place in build {id}, which the game's other sites name: builds has no entry for it and it has no \
                     signature (require = false lets a build leave it out)"
                ),
            }
            .into());
        } else {
            out.left_out.push(LeftOut {
                owner: folder.owner.clone(),
                why: format!(
                    "its hook site{} {} {} no place in this game build (no builds entry in {shown}, and no signature)",
                    if unlocated.len() == 1 { "" } else { "s" },
                    unlocated.join(", "),
                    if unlocated.len() == 1 { "has" } else { "have" }
                ),
            });
        }
    }
    out.sites = check_sites(&raws, &tables.shown(&base.file), host.map(|h| &h.engine))?;
    Ok(Some(out))
}
