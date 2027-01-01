//! The shader programs a game's shipped pipeline lists name, out of the player's own files: the `longshot_shaders.bin` of a game
//! whose package says where they are (`[[programs]]`), in place of [`crate::census`]'s every program. A list names a stage by a
//! hash of it (`gpu/vk/vk_shader.cpp` `code_key`), so the first start can prepare the pipeline only with the stage itself, and
//! some games hold far more than play uses (131,000 stages of 4 GB in one, of which its lists name some 400).
//!
//! **How a stage is found.** Every stage has a control section (0xd8 bytes, by its magic) that says how long its code is. Where
//! the code is, each container says in its own way; so instead of reading each container, the few places it can be are tried
//! ([`scan`]), and the stage is taken when its hash is a wanted one. A wrong place never makes a named hash: nothing is guessed.
//! In the game's own code, the control sections and their code are constants of which nothing says which belong together: there
//! every eighth byte near one is tried. Nintendo's archives keep the two far apart, and are read by the census.
//!
//! The places are read in the package's order, until every name is found. What was found, and what is in none of them, is kept
//! for the game's files ([`Kept`]): another list has its new names looked for alone, and a name that is not there never again.

use crate::archives::{self, Packed};
use crate::census::{self, CONTROL_MAGIC, Census, Got, Stage, key_of, u16_at, u32_at};
use crate::pipelines;
use crate::romfs::Romfs;
use build_base::fsx;
use build_base::key::{Key, sha1_hex};
use build_core::{Error, Result};
use games::Programs;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

/// The recipe of what is found: raised when the same files would give more.
const RECIPE: &str = "named 1";
/// A control section's bytes.
const CONTROL: usize = 0xd8;
/// The most code a stage has (`vk_shader.cpp` `control_end`).
const CODE_MOST: usize = 16 << 20;
/// How far from its control section a stage's code is looked for in the game's own code (96 KB at most where it was measured).
const NEAR: usize = 128 << 10;

fn fnv(bytes: &[u8], h: u64) -> u64 {
    bytes.iter().fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn hash_of_control(control: &[u8]) -> u64 {
    fnv(control, 0xcbf2_9ce4_8422_2325)
}

/// What the pipeline lists name.
#[derive(Debug, Default)]
pub struct Want {
    stages: BTreeSet<u64>,
    programs: BTreeSet<Vec<u64>>,
}

impl Want {
    /// The programs of these records. One with a header-only stage is made in play alone (`vk_draw.cpp`), and is not wanted.
    pub fn of(recs: &[Vec<u8>]) -> Want {
        let mut want = Want::default();
        for r in recs {
            let codes: Vec<u64> = r.as_chunks::<8>().0.iter().take(4).map(|c| u64::from_le_bytes(*c)).collect();
            let of = if pipelines::kind(r) == pipelines::COMPUTE { 1 } else { 4 };
            if of == 4 && codes[3] != 0 {
                continue;
            }
            let program: Vec<u64> = codes[..of].iter().copied().filter(|&c| c != 0).collect();
            want.stages.extend(&program);
            want.programs.insert(program);
        }
        want.programs.remove(&Vec::new());
        want
    }

    /// The stages.
    pub fn stages(&self) -> &BTreeSet<u64> {
        &self.stages
    }

    /// How many programs.
    pub fn programs(&self) -> usize {
        self.programs.len()
    }

    /// A hash of the names.
    pub fn key(&self) -> String {
        let words = self.programs.iter().flat_map(|p| p.iter().copied().chain([0]));
        sha1_hex(&words.flat_map(u64::to_le_bytes).collect::<Vec<u8>>())
    }

    /// The list of the programs whose stages are all found: the same for the same names and stages.
    pub fn list(&self, found: &Stages) -> Census {
        let mut out = Census::default();
        let mut index = HashMap::new();
        for program in self.programs.iter().filter(|p| p.iter().all(|c| found.contains_key(c))) {
            let ids = program.iter().map(|c| {
                *index.entry(*c).or_insert_with(|| {
                    let (stage, control, code) = &found[c];
                    out.stages.push((key_of(control, code), *stage, control.clone(), code.clone()));
                    (out.stages.len() - 1) as u32
                })
            });
            let mut ids: Vec<u32> = ids.collect();
            ids.sort_unstable();
            out.programs.push(ids);
        }
        out
    }
}

/// Stages by the hash the lists name them by.
pub type Stages = BTreeMap<u64, Stage>;

/// The names looked for, and those found.
struct Hunt {
    want: HashSet<u64>,
    found: Mutex<Stages>,
    left: AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hunt {
    fn done(&self) -> bool {
        self.left.load(Ordering::Relaxed) == 0
    }

    /// Takes the stage of this control section and code when it is wanted (`hash`: the control section's).
    fn offer(&self, hash: u64, control: &[u8], code: &[u8]) -> bool {
        let hash = fnv(code, hash);
        if !self.want.contains(&hash) {
            return false;
        }
        let kind = u16::from_le_bytes([control[0x56], control[0x57]]);
        if lock(&self.found).insert(hash, (kind, control.to_vec(), code.to_vec())).is_none() {
            self.left.fetch_sub(1, Ordering::Relaxed);
        }
        true
    }
}

/// The code bytes of the control section at the start of `d`, when it is one the renderer takes (`control_end`).
fn code_bytes(d: &[u8]) -> Got<Option<usize>> {
    let [length, constants, end] = [0x38, 0x40, 0x44].map(|k| u32_at(d, k).map(|v| v as usize));
    let (length, constants, end) = (length?, constants?, end?);
    let good = length != 0 && length <= end && constants <= end && end <= CODE_MOST && u16_at(d, 0x56)? <= 7;
    Ok(good.then_some(end))
}

/// The wanted stages in `d`, unpacked. `near`: the code may also be anywhere [`NEAR`] its control section.
///
/// NVN's shader compiler writes a stage as a file of its own (magic 0x19866891): at +0x64 the number of its sections, from +0xa8
/// their heads of 0x98 bytes, each {u32 bytes, u32 place in the file, u32 kind}; a section of kind 0 holds the stage, its
/// control section from the u32 at +0x30 of the head and its code from the one at +0x34.
fn scan(d: &[u8], hunt: &Hunt, near: bool) {
    const COMPILED: [u8; 4] = 0x1986_6891u32.to_le_bytes();
    // (where a compiled file says the code of a control section is)
    let mut said: HashMap<usize, usize> = HashMap::new();
    for at in 0..d.len().saturating_sub(CONTROL - 1) {
        let magic = &d[at..at + 4];
        if magic == COMPILED {
            let _ = compiled_stages(d, at, &mut said);
        } else if magic == CONTROL_MAGIC {
            let Ok(Some(end)) = code_bytes(&d[at..]) else { continue };
            let control = &d[at..at + CONTROL];
            let hash = hash_of_control(control);
            let mut tried = |code: usize| {
                code.checked_add(end).and_then(|e| d.get(code..e)).is_some_and(|code| hunt.offer(hash, control, code))
            };
            if let Some(&code) = said.get(&at) {
                tried(code);
                continue;
            }
            // (right before its control section, or right after it, there on the next 128 or 256 bytes)
            let after = u32_at(control, 0x30).map_or(CONTROL, |n| n as usize).clamp(CONTROL, 0x1000);
            let places = [at.checked_sub(end), Some(at + after)].into_iter().flatten();
            let places = places.chain([128, 256].map(|to| at + after.next_multiple_of(to)));
            if !places.into_iter().any(&mut tried) && near {
                let from = at.saturating_sub(NEAR).next_multiple_of(8);
                (from..at + NEAR).step_by(8).any(tried);
            }
        }
    }
}

/// The stages of the compiled file at `at`: where each control section is, and its code.
fn compiled_stages(d: &[u8], at: usize, said: &mut HashMap<usize, usize>) -> Got<()> {
    for i in 0..(u32_at(d, at + 0x64)? as usize).min(16) {
        let head = at + 0xa8 + 0x98 * i;
        if u32_at(d, head + 8)? == 0 {
            let section = at + u32_at(d, head + 4)? as usize;
            said.insert(section + u32_at(d, head + 0x30)? as usize, section + u32_at(d, head + 0x34)? as usize);
        }
    }
    Ok(())
}

/// Where the programs are looked for.
pub struct Places<'a> {
    /// The game's files.
    pub romfs: &'a dyn Romfs,
    /// Where in them.
    pub places: &'a [Programs],
    /// The folder of the game's code.
    pub exefs: &'a Path,
    /// How many threads look.
    pub jobs: usize,
}

impl Places<'_> {
    /// The files read for `place`.
    fn files(&self, place: &Programs) -> Result<Vec<String>> {
        match place {
            Programs::Modules => Ok(Vec::new()),
            Programs::Folder { folder } => census::archives(self.romfs, &[folder.as_str()]),
            Programs::Idrk { folder, .. } => self.romfs.files_under(folder),
            Programs::Lz4Zip { file } => Ok(vec![file.clone()]),
            Programs::Linkdata { file, index } => Ok(vec![index.clone(), file.clone()]),
        }
    }

    fn modules(&self) -> Vec<PathBuf> {
        game_files::nso::MODULE_ORDER.iter().map(|n| self.exefs.join(n)).filter(|p| p.is_file()).collect()
    }

    /// Which files these are, and what is found in them: none of them read whole.
    pub fn key(&self) -> Result<String> {
        let mut key = Key::new();
        key.text("recipe", RECIPE);
        for place in self.places {
            key.text("place", &format!("{place:?}"));
            for rel in self.files(place)? {
                // (one that is not there is said when it is looked into)
                key.text(&rel, &if self.romfs.has(&rel) { self.romfs.identity(&rel)? } else { String::new() });
            }
            if *place == Programs::Modules {
                for m in self.modules() {
                    key.text("module", &game_files::nso::build_id(&m)?.unwrap_or_default());
                }
            }
        }
        Ok(key.hex())
    }
}

/// What was found in the game's files before, in a folder of the build's cache.
#[derive(Debug)]
pub struct Kept {
    dir: PathBuf,
    note: Note,
    stages: Stages,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Note {
    /// Which files ([`Places::key`]).
    files: String,
    /// The names in none of them, in hex.
    nowhere: BTreeSet<String>,
}

impl Kept {
    const NOTE: &str = "names.json";
    const STAGES: &str = "stages.bin";

    /// What `dir` holds of the files `files`; nothing when it is of others.
    pub fn open(dir: &Path, files: &str) -> Kept {
        let note = std::fs::read(dir.join(Kept::NOTE)).ok().and_then(|b| serde_json::from_slice::<Note>(&b).ok());
        match note.filter(|n| n.files == files) {
            Some(note) => {
                let stages = std::fs::read(dir.join(Kept::STAGES)).map(|b| read_stages(&b)).unwrap_or_default();
                Kept { dir: dir.to_path_buf(), note, stages }
            }
            None => Kept {
                dir: dir.to_path_buf(),
                note: Note { files: files.to_owned(), ..Note::default() },
                stages: Stages::new(),
            },
        }
    }

    fn save(&self) -> Result<()> {
        let mut bytes = Vec::new();
        for (_, control, code) in self.stages.values() {
            bytes.extend_from_slice(control);
            bytes.extend_from_slice(code);
        }
        // (the stages first: a note of names in none of the files must not outlive them)
        fsx::write_atomic(&self.dir.join(Kept::STAGES), &bytes)?;
        let note = serde_json::to_vec(&self.note).map_err(|e| Error::format(Kept::NOTE, e.to_string()))?;
        fsx::write_atomic(&self.dir.join(Kept::NOTE), &note)
    }
}

/// The stages of a kept file, one after the other: each by the hash of its own bytes, so a damaged one is another's or no one's.
fn read_stages(mut d: &[u8]) -> Stages {
    let mut out = Stages::new();
    while let Some((control, rest)) = d.split_at_checked(CONTROL).filter(|(c, _)| c.starts_with(&CONTROL_MAGIC)) {
        let Ok(Some(end)) = code_bytes(control) else { break };
        let Some((code, rest)) = rest.split_at_checked(end) else { break };
        let kind = u16::from_le_bytes([control[0x56], control[0x57]]);
        out.insert(fnv(code, hash_of_control(control)), (kind, control.to_vec(), code.to_vec()));
        d = rest;
    }
    out
}

/// What [`find`] found.
#[derive(Debug)]
pub struct Found {
    /// The stages found, now or before.
    pub stages: Stages,
    /// Every place was read as far as it was needed. False: one could not be, and may be another time.
    pub whole: bool,
}

/// The stages `want` names, from `kept` or `from`'s places. A place that cannot be read is a line of `log`.
pub fn find(from: &Places<'_>, want: &Want, mut kept: Kept, log: &(dyn Fn(String) + Sync)) -> Result<Found> {
    let hex = |k: &u64| format!("{k:016x}");
    let missing = want.stages.iter().filter(|k| !kept.stages.contains_key(k) && !kept.note.nowhere.contains(&hex(k)));
    let missing: HashSet<u64> = missing.copied().collect();
    if missing.is_empty() {
        return Ok(Found { stages: kept.stages, whole: true });
    }
    let hunt = Hunt { left: AtomicUsize::new(missing.len()), want: missing, found: Mutex::default() };
    let whole = AtomicBool::new(true);
    // (a file of a kind not known stays that; one the disk did not give may come another time)
    let unread = |what: &str, e: &Error| {
        log(format!("{what}: {e}"));
        if matches!(e, Error::Io { .. }) {
            whole.store(false, Ordering::Relaxed);
        }
    };
    for place in from.places {
        if hunt.done() {
            break;
        }
        if let Err(e) = look(from, place, &hunt, log, &unread, &whole) {
            unread(&format!("{place:?}"), &e);
        }
    }
    let whole = whole.into_inner();
    let Hunt { want: names, found, .. } = hunt;
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    if whole {
        kept.note.nowhere.extend(names.iter().filter(|k| !found.contains_key(k)).map(hex));
    }
    kept.stages.extend(found);
    kept.save()?;
    Ok(Found { stages: kept.stages, whole })
}

fn look(
    from: &Places<'_>,
    place: &Programs,
    hunt: &Hunt,
    log: &(dyn Fn(String) + Sync),
    unread: &dyn Fn(&str, &Error),
    whole: &AtomicBool,
) -> Result<()> {
    let files = from.files(place)?;
    match place {
        Programs::Modules => {
            for path in from.modules() {
                scan(&game_files::nso::Nso::load(&path)?.image, hunt, true);
            }
            Ok(())
        }
        Programs::Folder { folder } => {
            let all = census::census(from.romfs, &[folder.as_str()], from.jobs, &|_| {})?;
            for (_, _, control, code) in &all.stages {
                hunt.offer(hash_of_control(control), control, code);
            }
            all.skipped.into_iter().for_each(log);
            if all.unread {
                whole.store(false, Ordering::Relaxed);
            }
            Ok(())
        }
        Programs::Lz4Zip { file } => {
            unpacked(from.jobs, hunt, log, &mut |take| archives::lz4_zip(from.romfs, file, take))
        }
        Programs::Linkdata { file, index } => {
            unpacked(from.jobs, hunt, log, &mut |take| archives::linkdata(from.romfs, file, index, take))
        }
        Programs::Idrk { types, .. } => unpacked(from.jobs, hunt, log, &mut |take| {
            for f in files.iter().take_while(|_| !hunt.done()) {
                if let Err(e) = archives::idrk(from.romfs, f, types, take) {
                    unread(f, &e);
                }
            }
            Ok(())
        }),
    }
}

/// Reads an archive's files on this thread, in order, and looks into them on `jobs` others.
fn unpacked(
    jobs: usize,
    hunt: &Hunt,
    log: &(dyn Fn(String) + Sync),
    read: &mut dyn FnMut(&mut archives::Take<'_>) -> Result<()>,
) -> Result<()> {
    let damaged = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        // (a few files wait at most: they are held whole)
        let (send, receive) = mpsc::sync_channel::<Packed>(jobs.max(1));
        let receive = Arc::new(Mutex::new(receive));
        let (damaged, stopped) = (&damaged, &stopped);
        for _ in 0..jobs.max(1) {
            let receive = Arc::clone(&receive);
            s.spawn(move || {
                loop {
                    let next = lock(&receive).recv();
                    let Ok(file) = next else { break };
                    if stopped.load(Ordering::Relaxed) {
                        continue;
                    }
                    match file.unpack() {
                        Some(d) => scan(&d, hunt, false),
                        None => _ = damaged.fetch_add(1, Ordering::Relaxed),
                    }
                }
            });
        }
        let result = read(&mut |file| !hunt.done() && send.send(file).is_ok());
        stopped.store(hunt.done(), Ordering::Relaxed);
        result
    });
    match damaged.into_inner() {
        0 => {}
        n => log(format!("{n} files packed in a way not known were left out")),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archives::tests::{idrk_entry, link, zip};
    use crate::romfs::tests::Memory;

    /// A control section and its code.
    type Made = (Vec<u8>, Vec<u8>);

    /// A stage of `kind`, its code `len` bytes made from `seed`: its control section and its code.
    fn stage(kind: u16, seed: u8, len: usize) -> Made {
        let mut c = vec![0u8; CONTROL];
        c[..4].copy_from_slice(&CONTROL_MAGIC);
        c[0x30..0x34].copy_from_slice(&(CONTROL as u32).to_le_bytes());
        c[0x38..0x3c].copy_from_slice(&(len as u32).to_le_bytes());
        c[0x44..0x48].copy_from_slice(&(len as u32).to_le_bytes());
        c[0x56..0x58].copy_from_slice(&kind.to_le_bytes());
        (c, (0..len).map(|i| (i as u8).wrapping_mul(31) ^ seed).collect())
    }

    fn name((c, code): &Made) -> u64 {
        fnv(code, hash_of_control(c))
    }

    fn graphics(codes: [u64; 4]) -> Vec<u8> {
        let mut r = vec![0; pipelines::SIZE2];
        for (i, c) in codes.iter().enumerate() {
            r[8 * i..8 * i + 8].copy_from_slice(&c.to_le_bytes());
        }
        r
    }

    fn hunt(names: &[u64]) -> Hunt {
        let want: HashSet<u64> = names.iter().copied().collect();
        Hunt { left: AtomicUsize::new(want.len()), want, found: Mutex::default() }
    }

    fn scanned(d: &[u8], names: &[u64], near: bool) -> Vec<u64> {
        let h = hunt(names);
        scan(d, &h, near);
        h.found.into_inner().unwrap().into_keys().collect()
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("build-assets-named-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_stage_is_found_where_its_code_is_and_only_when_it_is_named() {
        let s = stage(1, 9, 0x180);
        let (c, code) = &s;
        let pad = |n: usize| vec![0xee; n];
        for (what, d) in [
            ("before", [pad(5), code.clone(), c.clone()].concat()),
            ("after", [pad(6), c.clone(), code.clone()].concat()),
            ("on the next 256", [pad(3), c.clone(), pad(0x100 - CONTROL), code.clone()].concat()),
        ] {
            assert_eq!(scanned(&d, &[name(&s)], false), [name(&s)], "{what}");
            assert!(scanned(&d, &[name(&s) ^ 1], false).is_empty(), "{what}: not a named one");
        }
        let far = [pad(8), c.clone(), pad(0x2000), code.clone(), pad(8)].concat();
        assert!(scanned(&far, &[name(&s)], false).is_empty());
        assert_eq!(scanned(&far, &[name(&s)], true), [name(&s)], "in the game's code, near it");
    }

    #[test]
    fn a_compiled_file_says_where_its_stage_is() {
        let s = stage(0, 3, 0x200);
        let mut d = vec![0u8; 0x400];
        let put = |d: &mut Vec<u8>, at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 0, 0x1986_6891);
        put(&mut d, 0x64, 1);
        put(&mut d, 0xa8 + 4, 0x300);
        put(&mut d, 0xa8 + 0x30, 0x100);
        put(&mut d, 0xa8 + 0x34, 0x320);
        d.extend_from_slice(&s.0);
        d.resize(0x620, 0);
        d.extend_from_slice(&s.1);
        let d = [vec![1; 3], d].concat();
        assert_eq!(scanned(&d, &[name(&s)], false), [name(&s)]);
        // (cut short anywhere: nothing found, nothing read past the end)
        for n in (0..d.len()).step_by(7) {
            assert!(scanned(&d[..n], &[name(&s)], true).is_empty());
        }
    }

    #[test]
    fn a_list_holds_the_programs_whose_stages_are_all_there() {
        let (vs, fs, cs) = (stage(0, 1, 16), stage(1, 2, 16), stage(5, 3, 16));
        let mut compute = graphics([name(&cs), 0, 0, 0]);
        compute[pipelines::KIND_AT] = pipelines::COMPUTE as u8;
        let recs = [
            graphics([name(&vs), name(&fs), 0, 0]),
            graphics([name(&vs), name(&fs), 0, 0]),
            graphics([name(&vs), 77, 0, 0]),
            graphics([5, 6, 0, 7]),
            compute,
        ];
        let want = Want::of(&recs);
        assert_eq!((want.stages().len(), want.programs()), (4, 3), "one with a header-only stage is play's");
        let all = [&vs, &fs, &cs];
        let found = all.iter().map(|s| (name(s), (u16::from(s.0[0x56]), s.0.clone(), s.1.clone()))).collect();
        let list = want.list(&found);
        assert_eq!((list.stages.len(), list.programs.len()), (3, 2));
        assert!(list.programs.iter().any(|p| p.len() == 2) && list.programs.iter().any(|p| p.len() == 1));
    }

    /// A game with a stage in each kind of archive.
    fn game() -> (Memory, Vec<Programs>, Vec<Made>) {
        let s: Vec<_> = (0..3).map(|i| stage(1, i, 0x180)).collect();
        let whole = |s: &Made| [&s.1[..], &s.0].concat();
        let (data, index) = link(&[b"other", &whole(&s[1])]);
        let romfs = Memory::default()
            .with("z", zip(&[&whole(&s[0]), b"more"], 65536))
            .with("d", data)
            .with("i", index)
            .with("k/a.fdata", idrk_entry(&whole(&s[2]), 5, 0x40_0000));
        let places = vec![
            Programs::Lz4Zip { file: "z".into() },
            Programs::Linkdata { file: "d".into(), index: "i".into() },
            Programs::Idrk { folder: "k".into(), types: vec![5] },
        ];
        (romfs, places, s)
    }

    fn all_of(names: &[u64]) -> Want {
        Want::of(&names.iter().map(|&n| graphics([n, 0, 0, 0])).collect::<Vec<_>>())
    }

    #[test]
    fn what_was_found_and_what_is_nowhere_is_not_looked_for_again() {
        let dir = scratch("kept");
        let (romfs, places, s) = game();
        let from = Places { romfs: &romfs, places: &places, exefs: &dir, jobs: 2 };
        let files = from.key().unwrap();
        let look = |from: &Places<'_>, names: &[u64]| {
            let got = find(from, &all_of(names), Kept::open(&dir, &files), &|l| panic!("{l}")).unwrap();
            assert!(got.whole);
            got.stages.into_keys().collect::<BTreeSet<_>>()
        };
        let (a, b, c) = (name(&s[0]), name(&s[1]), name(&s[2]));
        assert_eq!(look(&from, &[a, 99]), [a].into());
        // (a romfs that holds nothing now: read for no name it had, and the ones kept are there)
        let empty = Memory::default();
        let none = Places { romfs: &empty, ..from };
        assert_eq!(look(&none, &[a, 99]), [a].into());
        assert_eq!(look(&from, &[a, b, c, 99]), [a, b, c].into(), "the list's new names");
        assert_eq!(look(&none, &[a, b, c, 99]), [a, b, c].into());
        // (other files: nothing kept is theirs)
        assert!(Kept::open(&dir, "others").stages.is_empty());
        // (a kept stage damaged: it is looked for again)
        let at = dir.join(Kept::STAGES);
        let mut bytes = std::fs::read(&at).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&at, bytes).unwrap();
        assert_eq!(look(&from, &[a, b, c]).intersection(&[a, b, c].into()).count(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_place_that_cannot_be_read_is_said_and_the_rest_is_found() {
        let dir = scratch("unread");
        let (romfs, mut places, s) = game();
        let romfs = romfs.with("bad", vec![0; 2000]);
        places.insert(0, Programs::Lz4Zip { file: "bad".into() });
        places.insert(0, Programs::Linkdata { file: "gone".into(), index: "gone".into() });
        let from = Places { romfs: &romfs, places: &places, exefs: &dir, jobs: 1 };
        let said = Mutex::new(Vec::new());
        let names: Vec<u64> = s.iter().map(name).chain([99]).collect();
        let kept = Kept::open(&dir, &from.key().unwrap());
        let got = find(&from, &all_of(&names), kept, &|l| lock(&said).push(l)).unwrap();
        assert_eq!(got.stages.len(), 3);
        assert_eq!(lock(&said).len(), 2, "{said:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A romfs whose disk gives none of its files' bytes.
    struct Unreadable<'a>(&'a Memory);

    impl Romfs for Unreadable<'_> {
        fn files(&self) -> Result<Vec<String>> {
            self.0.files()
        }
        fn read(&self, rel: &str) -> Result<Vec<u8>> {
            Err(Error::io(rel, std::io::Error::other("the disk")))
        }
        fn fingerprint(&self, rel: &str) -> Result<String> {
            self.0.fingerprint(rel)
        }
    }

    #[test]
    fn a_folder_s_file_the_disk_did_not_give_is_looked_into_again() {
        let dir = scratch("again");
        let romfs = Memory::default().with("Lib/a.pck", census::tests::ndsr());
        let (_, _, control, code) = census::census(&romfs, &["Lib"], 1, &|_| {}).unwrap().stages.swap_remove(0);
        let want = all_of(&[fnv(&code, hash_of_control(&control)), 99]);
        let places = [Programs::Folder { folder: "Lib".into() }];
        let from = Places { romfs: &romfs, places: &places, exefs: &dir, jobs: 1 };
        let files = from.key().unwrap();
        let look = |romfs: &dyn Romfs| {
            let got = find(&Places { romfs, ..from }, &want, Kept::open(&dir, &files), &|_| {}).unwrap();
            (got.stages.len(), got.whole)
        };
        assert_eq!(look(&Unreadable(&romfs)), (0, false));
        assert_eq!(look(&romfs), (1, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_module_of_the_game_is_looked_into() {
        let dir = scratch("modules");
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["rtld", "main", "subsdk9", "sdk", "main.npdm"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let from = Places { romfs: &Memory::default(), places: &[Programs::Modules], exefs: &dir, jobs: 1 };
        let names: Vec<_> = from.modules().iter().map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["rtld", "main", "subsdk9", "sdk"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_list_is_the_same_for_any_number_of_threads() {
        let dir = scratch("threads");
        let (romfs, places, s) = game();
        let names: Vec<u64> = s.iter().map(name).collect();
        let want = all_of(&names);
        let lists = [1, 2, 7].map(|jobs| {
            let _ = std::fs::remove_dir_all(&dir);
            let from = Places { romfs: &romfs, places: &places, exefs: &dir, jobs };
            want.list(&find(&from, &want, Kept::open(&dir, "x"), &|_| {}).unwrap().stages).bytes()
        });
        assert!(lists[0] == lists[1] && lists[1] == lists[2]);
        assert_eq!(&lists[0][8..16], &[3, 0, 0, 0, 3, 0, 0, 0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_step_makes_the_list_again_when_the_pipeline_lists_change() {
        let dir = scratch("step");
        let (romfs, places, s) = game();
        let lists = dir.join("games/g").join("pipeline_states").join("contrib");
        let ship = |file: &str, codes: [u64; 4]| {
            let mut xz = Vec::new();
            lzma_rs::xz_compress(&mut &pipelines::pack(vec![graphics(codes)]).0[..], &mut xz).unwrap();
            fsx::write_atomic(&lists.join(format!("{file}.bin.xz")), &xz).unwrap();
        };
        let r = build_core::report::Reporter::stdout(build_core::report::Format::Text);
        let out = dir.join("game").join(census::FILE);
        let run = |romfs: &dyn Romfs| {
            let f = crate::Finish::new(romfs, &dir.join("game"), &dir.join("work"), &dir, 2);
            f.named_shader_list("g", &places, &dir, &r).unwrap();
            std::fs::read(&out).ok().map(|b| b[8..16].to_vec())
        };
        assert_eq!(run(&romfs), None, "no list ships with it");
        ship("a", [name(&s[0]), name(&s[1]), 0, 0]);
        assert_eq!(run(&romfs).unwrap(), [1, 0, 0, 0, 2, 0, 0, 0]);
        ship("b", [name(&s[2]), 0, 0, 0]);
        assert_eq!(run(&romfs).unwrap(), [2, 0, 0, 0, 3, 0, 0, 0]);
        assert_eq!(run(&romfs).unwrap(), [2, 0, 0, 0, 3, 0, 0, 0]);
        // (a list that names nothing the game has leaves none behind)
        std::fs::remove_dir_all(&lists).unwrap();
        ship("c", [98, 99, 0, 0]);
        assert_eq!(run(&romfs), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
