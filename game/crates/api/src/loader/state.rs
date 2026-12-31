//! `profile.json` written again with what the Mods tab changed ([`Loader::write_state`]).

use std::path::Path;
use std::sync::Arc;

use super::list::{self, ListMod, ModsList};
use super::{Loader, PackageRead, Row, RowKind, exefs, log};
use code_mods::{InTree, Kind, ModRead};

/// The most levels of folders [`same_folder`] compares, and the longest file.
const SAME_DEPTH: usize = 32;
const SAME_FILE_MAX: u64 = 256 << 20;

/// Whether the folder `dir` (`""`: the mod's own) of the mods `a` and `b` has the same files in both.
fn same_folder(a: &dyn ModRead, b: &dyn ModRead, dir: &str, depth: usize) -> bool {
    let list = |m: &dyn ModRead| {
        let mut l = m.list(dir);
        l.sort_by(|x, y| x.0.cmp(&y.0));
        l
    };
    let files = list(a);
    depth < SAME_DEPTH
        && files == list(b)
        && files.iter().all(|(name, kind)| {
            let rel = if dir.is_empty() { name.clone() } else { format!("{dir}/{name}") };
            match kind {
                Kind::Dir => same_folder(a, b, &rel, depth + 1),
                _ => a.read(&rel, SAME_FILE_MAX).is_some_and(|x| b.read(&rel, SAME_FILE_MAX) == Some(x)),
            }
        })
}

impl Loader {
    fn tab_moved(&self) -> bool {
        self.synced.len() != self.rows.len() || self.synced.iter().zip(&self.rows).any(|(s, r)| s.0 != r.id)
    }

    fn tab_switched(&self, r: &Row) -> bool {
        self.synced.iter().find(|s| s.0 == r.id).is_none_or(|s| s.1 != r.enabled)
    }

    /// What brings row `r` when it is no mod of the list's own: the reused pack's folder, or the campaign that holds it
    /// inline. The player's answers of it then have an entry of their own ([`list::BROUGHT`]).
    pub(super) fn brought_by(r: &Row) -> Option<&str> {
        r.reused.as_deref().or(r.inline_of.as_deref())
    }

    /// The id of the entry of `list` that holds the answers of row `r`, which `by` brings: the mod's, or `<by>~<id>` when
    /// the list has an entry of the player's own mod of that id (or had one, and the answers are there already). That one
    /// is another mod's, whatever its id: a campaign's copy may be other code.
    fn answers_id(list: &[ListMod], r: &Row, by: &str) -> String {
        let apart = format!("{by}~{}", r.id);
        let own = list.iter().any(|e| e.id == r.id && e.raw(list::BROUGHT).is_none());
        if own || list.iter().any(|e| e.id == apart && e.string(list::BROUGHT).flatten().as_deref() == Some(by)) {
            apart
        } else {
            r.id.clone()
        }
    }

    /// Whether the entry `e` is of the mods `by` brings (none: of the list's own).
    fn is_of(e: &ListMod, by: Option<&str>) -> bool {
        e.string(list::BROUGHT).map(Option::unwrap_or_default).as_deref() == by
    }

    /// The entry of `list` that is row `r`'s: the player's own mod's, or with the answers of the mod its campaign or
    /// reused pack brings, never another's of the same id.
    pub(super) fn entry_of<'a>(list: &'a ModsList, r: &Row) -> Option<&'a ListMod> {
        let by = Self::brought_by(r);
        let id = by.map_or_else(|| r.id.clone(), |by| Self::answers_id(&list.mods, r, by));
        list.entry(&id).filter(|e| Self::is_of(e, by))
    }

    /// The entry row `r`'s permissions are read from: its own ([`Loader::entry_of`]); with none yet, for a mod a
    /// campaign holds inline, that of the player's own copy when every file of the two is the same. Any other copy is
    /// asked about, as is one whose entry has no files of the player's own any more.
    pub(super) fn grants_entry(&self, list: &ModsList, r: &Row) -> Option<ListMod> {
        if let Some(e) = Self::entry_of(list, r) {
            return Some(e.clone());
        }
        // (a frozen copy's id has its campaign's before it)
        let by = r.inline_of.as_deref()?;
        let id = r.id.strip_prefix(by).and_then(|id| id.strip_prefix('~')).unwrap_or(&r.id);
        // (nothing given: nothing to compare the files for)
        let given = |e: &&ListMod| ["granted", "unasked"].iter().any(|k| e.raw(k).is_some());
        let e = list.entry(id).filter(|e| Self::is_of(e, None)).filter(given)?;
        let own = &self.found[self.own_copy(id)?];
        let reused = self.rows.iter().any(|o| o.path == own.path && o.reused.is_some());
        let package = matches!(r.kind, RowKind::Manifest { package: true });
        (!reused && self.same_files((&own.path, own.package), (&r.path, package))).then(|| e.clone())
    }

    /// Whether two copies of a mod, each a package or a folder, have the same files, names and bytes: one that cannot be
    /// read is not the same as any.
    fn same_files(&self, a: (&Path, bool), b: (&Path, bool)) -> bool {
        self.with_files(a, &mut |a| {
            self.with_files(b, &mut |b| a.kind("mod.toml") == Some(Kind::File) && same_folder(a, b, "", 0))
        })
    }

    /// What `f` says of the files of the copy at `path`, a package or a folder; false when it cannot be opened.
    fn with_files(&self, (path, package): (&Path, bool), f: &mut dyn FnMut(&dyn ModRead) -> bool) -> bool {
        if package {
            return self.cfg.packages.open(path).is_ok_and(|p| f(&PackageRead(&*p)));
        }
        f(&InTree { tree: &exefs::DiskTree(&*self.cfg.disk), dir: path })
    }

    /// Whether what brings row `r` (`by`, [`Loader::brought_by`]) is still in the profile, `now` its entries as the file
    /// has them. Removed while the game runs, its answers went with it: sent again, the builder would refuse them, and
    /// with them every other change of the request.
    fn is_there(&self, by: &str, r: &Row, now: &[ListMod]) -> bool {
        if r.reused.is_none() {
            return now.iter().any(|e| e.id == by && e.raw(list::BROUGHT).is_none());
        }
        let mut packs = self.cfg.pack_uses.iter().filter(|d| d.file_name().is_some_and(|n| n == by));
        packs.any(|d| self.cfg.disk.kind(&d.join(profile_mods::FILE)).is_some())
    }

    /// Whether the answers given in this run of the mod `id` are of what `by` brings (none: a mod of the list's own).
    pub(super) fn answers_for(&self, id: &str, by: Option<&str>) -> bool {
        self.answers_by.iter().find(|(i, _)| i == id).map(|(_, b)| b.as_str()) == by
    }

    /// `profile.json` written again: the file as it is now (the launcher may have written it since the start) with what
    /// the Mods tab changed in this run, and nothing else of the tab's: a switch the tab changed is the tab's, the
    /// others stay the file's; the order is the tab's when the tab moved a mod, else the file's. An entry of a mod
    /// that is not there stays in its place, with what else it holds; a mod the file did not name gets an entry, after
    /// the others (a built-in mod's, at its first switch, after the built-in mods' entries at the top). A file that is not a list is left as it is, the change not saved. `true` when written; else the
    /// change is kept for the next write.
    pub(super) fn write_state(&mut self) -> bool {
        if self.cfg.safe_start {
            return false;
        }
        let Some(path) = self.cfg.list_path() else { return false };
        let disk = Arc::clone(&self.cfg.disk);
        if disk.kind(&path).is_some() {
            let why = match disk.read(&path, list::LIST_MAX - 1).map(|t| ModsList::parse(&t)) {
                Ok(Ok(now)) => {
                    self.list = now;
                    None
                }
                Err(crate::disk::DiskError::Io(why)) => {
                    Some(format!("cannot be opened now ({why}): the change is kept and written at the next one"))
                }
                // (a profile's file is more than the list: never put aside for one of the tab's own)
                Ok(Err(why)) => {
                    Some(format!("is not a profile's list of mods ({why}): left as it is, the change is not saved"))
                }
                Err(e) => Some(format!("cannot be read ({e}): left as it is, the change is not saved")),
            };
            if let Some(why) = why {
                log(&format!("mods: {} {why}", path.display()));
                self.unsaved = true;
                return false;
            }
        }
        let old = std::mem::take(&mut self.list.mods);
        // (the id of each row's entry: one with the answers of a brought mod may have another than the mod)
        let ids: Vec<String> = self
            .rows
            .iter()
            .map(|r| Self::brought_by(r).map_or_else(|| r.id.clone(), |by| Self::answers_id(&old, r, by)))
            .collect();
        let (granted_now, extras_now) = (self.granted_now.clone(), self.extras_now.clone());
        let answered = |l: &Self, r: &Row| {
            let given = granted_now.iter().any(|(i, _)| *i == r.id) || extras_now.iter().any(|(i, _)| *i == r.id);
            given && l.answers_for(&r.id, Self::brought_by(r))
        };
        let moved = self.tab_moved();
        let n = self.rows.len();
        // (each row's entry in the file, None none; each entry's row, None for a mod not there)
        let mut entry: Vec<Option<usize>> = vec![None; n];
        let mut owner: Vec<Option<usize>> = vec![None; old.len()];
        let mut named: Vec<bool> = vec![true; n];
        for i in 0..n {
            // (a folder mod run linked in is this run's alone: it gets no entry, and the profile keeps its own entry of
            // that id in its place, as one of a mod that is not there)
            if self.rows[i].dev {
                named[i] = false;
                continue;
            }
            if let Some(e) = (0..old.len()).find(|&e| owner[e].is_none() && old[e].id == ids[i]) {
                entry[i] = Some(e);
                owner[e] = Some(i);
            }
            // (a system mod gets an entry only once the player switched it: until then its manifest's default holds)
            // (so does a mod something brings, once they switched or answered it)
            let r = &self.rows[i];
            let later = r.system || (Self::brought_by(r).is_some() && !answered(self, r));
            if later && entry[i].is_none() && !self.tab_switched(r) {
                named[i] = false;
            }
        }
        let mods_dir = self.cfg.mods_dir();
        let written = |l: &Self, i: usize, e: Option<usize>| -> ListMod {
            // (the answers of another campaign's mod of this id: a new entry takes their place once this one is switched
            // or answered, with none of them)
            let (r, by) = (&l.rows[i], Self::brought_by(&l.rows[i]));
            let e = e.filter(|&e| Self::is_of(&old[e], by) || !(l.tab_switched(r) || answered(l, r)));
            let mut m = e.map_or_else(
                || {
                    let mut m = ListMod::new(ids[i].clone(), true);
                    // (a manual mod new to the list: where it is, "mods/<its folder>")
                    let name = mods_dir.as_deref().and_then(|d| l.rows[i].path.strip_prefix(d).ok());
                    if let Some(name) =
                        name.and_then(Path::to_str).filter(|n| !n.is_empty() && !n.contains(['/', '\\']))
                    {
                        m.set_string("path", &format!("{}/{name}", profile_mods::MODS));
                    }
                    if let Some(by) = by {
                        m.set_string(list::BROUGHT, by);
                    }
                    m
                },
                |e| old[e].clone(),
            );
            if e.is_none() || l.tab_switched(&l.rows[i]) {
                if m.enabled != l.rows[i].enabled {
                    m.extra.retain(|x| x.key != list::COPIED);
                }
                m.enabled = l.rows[i].enabled;
            }
            // (a mod written down here off, not by a switch of the tab's: as the builder marks one it writes down)
            if e.is_none() && !m.enabled && !r.system && by.is_none() && !l.tab_switched(r) {
                m.set_raw(list::COPIED, "true");
            }
            if answered(l, r) {
                if let Some((_, g)) = granted_now.iter().find(|(id, _)| *id == r.id) {
                    m.set_raw("granted", g.clone());
                }
                if let Some((_, e)) = extras_now.iter().find(|(id, _)| *id == r.id) {
                    super::put_extras(&mut m, e);
                }
            }
            m
        };
        let mut out = Vec::with_capacity(old.len() + n);
        let mut k = 0;
        for e in 0..=old.len() {
            if e < old.len() && owner[e].is_none() {
                out.push(old[e].clone());
            } else if e < old.len() && !moved {
                let i = owner[e].expect("an owned entry");
                out.push(written(self, i, Some(e)));
            } else {
                // (the tab's order: a mod's place is filled with the next mod of the tab's list; after the last place,
                // the rest)
                while k < n {
                    let i = k;
                    k += 1;
                    if !named[i] || (!moved && entry[i].is_some()) {
                        continue;
                    }
                    out.push(written(self, i, entry[i]));
                    if e < old.len() {
                        break;
                    }
                }
            }
        }
        // (a built-in mod's new entry, its first switch, with the built-in mods' at the top of the list: where the
        // builder puts them and its `order` counts them)
        let built_in: Vec<&str> = self.rows.iter().filter(|r| r.system).map(|r| r.id.as_str()).collect();
        let (fresh, mut out): (Vec<ListMod>, Vec<ListMod>) =
            out.into_iter().partition(|m| built_in.contains(&m.id.as_str()) && !old.iter().any(|o| o.id == m.id));
        let at = out.iter().take_while(|m| m.id.starts_with("system/")).count();
        out.splice(at..at, fresh);
        // (the answers of a mod of the list's own whose row is gone from this run: its entry is still there)
        for m in out.iter_mut().filter(|m| m.raw(list::BROUGHT).is_none()) {
            if self.row(&m.id).is_some() || !self.answers_for(&m.id, None) {
                continue;
            }
            if let Some((_, g)) = granted_now.iter().find(|(id, _)| *id == m.id) {
                m.set_raw("granted", g.clone());
            }
            if let Some((_, e)) = extras_now.iter().find(|(id, _)| *id == m.id) {
                super::put_extras(m, e);
            }
        }
        // (a mod copied in since the builder last wrote the list, switched now: sent too, the builder writes it down
        // from its own reading of `mods/` before it takes the switch)
        let copied: Vec<&str> = self
            .rows
            .iter()
            .filter(|r| !r.system && !r.dev && self.tab_switched(r))
            .filter(|r| mods_dir.as_deref().is_some_and(|d| r.path.starts_with(d)))
            .map(|r| r.id.as_str())
            .collect();
        // (a mod a campaign or a reused pack brings, which the player answered in this run: sent too, the builder
        // writes its entry. Without it a yes to its permission is lost, and its story asks again at each start)
        let brought: Vec<&str> = self
            .rows
            .iter()
            .zip(&ids)
            .filter(|(r, _)| !r.system && !r.dev && (self.tab_switched(r) || answered(self, r)))
            .filter(|(r, _)| Self::brought_by(r).is_some_and(|by| self.is_there(by, r, &old)))
            .map(|(_, id)| id.as_str())
            .collect();
        if let Some(sink) = &self.list_sink {
            // (the builder writes the profile under its edit lock: the entries it has, the tab's switches, order and
            // grants (never the unsafe tier's, the trust file's). Of the mods the profile does not name, only a switched
            // one of its own `mods/` (the game cannot add one that is not there), a brought one the player answered, and
            // a built-in mod's first switch (named only once switched), whose entry the builder writes by its own rules)
            let mods: Vec<super::SinkEntry> = out
                .iter()
                .filter(|m| match m.raw(list::BROUGHT) {
                    // (one not answered in this run stays in the file as it is, whatever brings its mod now)
                    Some(_) => brought.contains(&m.id.as_str()),
                    None => {
                        old.iter().any(|o| o.id == m.id)
                            || copied.contains(&m.id.as_str())
                            || built_in.contains(&m.id.as_str())
                    }
                })
                .map(|m| {
                    let extras = crate::perms::GrantExtras {
                        unasked: m.raw("unasked").map(str::to_owned),
                        taken_back: m.raw("takenBack").map(str::to_owned),
                    };
                    let by = m.string(list::BROUGHT).flatten();
                    (m.id.clone(), m.enabled, m.raw("granted").map(str::to_owned), extras, by)
                })
                .collect();
            if sink(&mods) {
                self.list.mods = out;
                self.sync_tab();
                self.list_bad = false;
                self.unsaved = false;
                return true;
            }
        }
        self.list.mods = out;
        let text = self.list.write();
        if text.len() >= list::LIST_MAX {
            log(&format!(
                "mods: {} would be {} bytes, too large to be read again: left as it is, the change is not saved",
                path.display(),
                text.len()
            ));
            self.unsaved = true;
            return false;
        }
        // (in place: the sandbox's rule names this file, and a file moved over it would lose the rule, so the game could
        // neither read nor write the list again this run)
        if !disk.write_in_place(&path, text.as_bytes()) {
            log(&format!("mods: cannot write {}: the change is kept and written at the next one", path.display()));
            self.unsaved = true;
            return false;
        }
        self.sync_tab();
        self.list_bad = false;
        self.unsaved = false;
        true
    }
}
