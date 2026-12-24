//! The files a mod's asset patches ([`crate::binpatch`], docs/modding/lspatch.md) make, each from the files its head
//! names: the game's own, and those the same mod's other asset patches make (a chain). The one place that finds the
//! sources, the order chained patches are made in and why one is not made, for all that apply them: the merge
//! ([`crate::merge`]), the content stage's view, `mod asset`, and the checks that have no game ([`problems`]). Each
//! gives its own files ([`Files`]).
//!
//! A patch is made after every patch it names, each once ([`Resolver`]). It is not made, and says why, when:
//! - a source is not there, or another file than its head names (length and SHA-256);
//! - a source is a file of the mod's that was itself not made in this run, whatever an earlier one left in the cache:
//!   the mod has no patch of it, ships it whole, or that patch was refused;
//! - it is made of itself through others, through more than [`crate::patch::FROM_MAX`] others one after another
//!   (as typed patches' `from`), or through more than [`THROUGH_MAX`] of them in all or [`THROUGH_BYTES`] of theirs.
//!
//! A source is only ever what the patches of its own mod make: never what another mod serves at the path, nor a file
//! with typed patches applied, so no other mod in the list changes what a patch is made of.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::{Rc, Weak};

use crate::binpatch::{self, Head, Kind, Source};
use crate::layers;

/// The most files of its mod's own that a patch is made through, each counted once.
pub const THROUGH_MAX: usize = 256;

/// The most bytes those files are together. So many are held at most, to make each of them no more than once again for
/// a patch, where they are no longer kept ([`Files::load`]).
pub const THROUGH_BYTES: u64 = 512 << 20;

/// What a mod has at a path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The path its asset patch of it names, when it has one.
    pub patch: Option<String>,
    /// It ships the file whole, which is served over what the patch makes.
    pub whole: bool,
}

/// The files asset patches are read and made with. A mod is its layer's number; a path's key is [`layers::key`]'s.
pub trait Files {
    /// A made file, as this keeps it.
    type Made: Clone;
    /// What the mod has at `key`.
    fn find(&self, layer: usize, key: &str) -> Found;
    /// Its asset patch of `key`, read.
    fn patch(&self, layer: usize, key: &str) -> Option<Vec<u8>>;
    /// The game's own file at `rel`, decompressed ([`crate::merge::Rom::game_original`]).
    fn game(&self, rel: &str) -> Option<Vec<u8>>;
    /// The file the mod's content made at `key`, which a patch of one file applies onto, decompressed: `None` when it
    /// made none there, an error when it cannot be read.
    fn onto(&self, _layer: usize, _key: &str) -> Option<Result<Vec<u8>, String>> {
        None
    }
    /// Whether the game's files are taken as those a head names, and none read: a check without the game.
    fn trusts_the_game(&self) -> bool {
        false
    }
    /// The file `patch` makes at `rel`, found made before (it is what `head` names, looked at now).
    fn made(&self, _rel: &str, _patch: &[u8], _head: &Head) -> Option<Self::Made> {
        None
    }
    /// The file `patch` made at `rel`, kept.
    fn keep(&self, rel: &str, patch: &[u8], data: Rc<Vec<u8>>) -> Result<Self::Made, String>;
    /// A made file's bytes (`None`: no longer kept, made again).
    fn load(&self, rel: &str, made: &Self::Made) -> Option<Rc<Vec<u8>>>;
}

/// The files made last, in memory, for a [`Files`] that has no other place for them: at most so many bytes of them, and
/// always the last. One let go is made again where it is needed.
#[derive(Debug)]
pub struct Recent {
    files: RefCell<VecDeque<Rc<Vec<u8>>>>,
    max: usize,
}

impl Default for Recent {
    fn default() -> Recent {
        Recent::new(crate::merge::PART_MAX)
    }
}

impl Recent {
    /// None yet, `max` bytes at most.
    #[must_use]
    pub fn new(max: usize) -> Recent {
        Recent { files: RefCell::default(), max }
    }

    /// `data` kept, those before it let go as they are too much together.
    pub fn keep(&self, data: Rc<Vec<u8>>) -> Weak<Vec<u8>> {
        let made = Rc::downgrade(&data);
        let mut files = self.files.borrow_mut();
        files.push_back(data);
        while files.len() > 1 && files.iter().map(|d| d.len()).sum::<usize>() > self.max {
            files.pop_front();
        }
        made
    }
}

/// A file's length and SHA-256.
type Sum = (u64, [u8; 32]);

fn sum(data: &[u8]) -> Sum {
    (data.len() as u64, binpatch::sha256(data))
}

/// What came of a patch.
enum State<M> {
    Made {
        rel: String,
        made: M,
        /// The file's length and hash, as its head names them (checked when it was made).
        sum: Sum,
        /// How many patches one after another it is made through (0: of the game's files alone).
        depth: usize,
        /// The keys of the mod's own files it is made from.
        links: Vec<String>,
    },
    Refused {
        why: String,
        /// The patch the refusal began at, and why: this one, or one it is made from.
        root: Rc<(String, String)>,
    },
}

/// A mod's path, by its layer and key.
type At = (usize, String);

/// The asset patches made so far, by mod and path, and the hashes of the game's files they were made from: each patch
/// is applied, and each game file hashed, once.
pub struct Resolver<M> {
    states: BTreeMap<At, State<M>>,
    /// The heads read.
    heads: BTreeMap<At, Rc<Head>>,
    /// The files made again for the patch being made, as their [`Files`] no longer had them, by key: each once. Never
    /// more bytes than `held_max` before one is made.
    held: BTreeMap<String, Rc<Vec<u8>>>,
    /// [`THROUGH_BYTES`].
    held_max: u64,
    /// The game's files, by key: `None`, it has none.
    game: BTreeMap<String, Option<Sum>>,
}

impl<M> Default for Resolver<M> {
    fn default() -> Resolver<M> {
        Resolver {
            states: BTreeMap::new(),
            heads: BTreeMap::new(),
            held: BTreeMap::new(),
            held_max: THROUGH_BYTES,
            game: BTreeMap::new(),
        }
    }
}

impl<M: Clone> Resolver<M> {
    /// The file `layer`'s asset patch of `key` makes, and those it is made from, made or found: why not, when not.
    pub fn make(&mut self, files: &impl Files<Made = M>, layer: usize, key: &str) -> Result<M, String> {
        let made = self.make_one(files, layer, key);
        self.held.clear();
        made
    }

    fn make_one(&mut self, files: &impl Files<Made = M>, layer: usize, key: &str) -> Result<M, String> {
        // (the patches on the way to the one being made, each made from the next: a list of its own, as a mod may name
        // more of them in a row than a thread's stack holds)
        let mut way: Vec<String> = vec![key.to_owned()];
        let mut on_way: BTreeSet<String> = way.iter().cloned().collect();
        while let Some(key) = way.last().cloned() {
            let at = (layer, key);
            if !self.states.contains_key(&at) {
                match self.step(files, &at, &on_way) {
                    Ok(Some(first)) => {
                        on_way.insert(first.clone());
                        way.push(first);
                        continue;
                    }
                    Ok(None) => {}
                    Err((why, root)) => {
                        let rel = files.find(layer, &at.1).patch.unwrap_or_else(|| at.1.clone());
                        let root = root.unwrap_or_else(|| Rc::new((rel, why.clone())));
                        self.states.insert(at.clone(), State::Refused { why, root });
                    }
                }
            }
            on_way.remove(&at.1);
            way.pop();
        }
        match &self.states[&(layer, key.to_owned())] {
            State::Made { made, .. } => Ok(made.clone()),
            State::Refused { why, .. } => Err(why.clone()),
        }
    }

    /// The bytes of the file [`Resolver::make`] makes.
    pub fn bytes(&mut self, files: &impl Files<Made = M>, layer: usize, key: &str) -> Result<Rc<Vec<u8>>, String> {
        // (made first, and what that held let go: it may be another patch's)
        self.make(files, layer, key)?;
        let data = self.bytes_of(files, layer, key);
        self.held.clear();
        data
    }

    fn bytes_of(&mut self, files: &impl Files<Made = M>, layer: usize, key: &str) -> Result<Rc<Vec<u8>>, String> {
        if let Some(d) = self.held.get(key) {
            return Ok(Rc::clone(d));
        }
        let made = self.make_one(files, layer, key)?;
        let at = (layer, key.to_owned());
        let Some(State::Made { rel, .. }) = self.states.get(&at) else { unreachable!("made") };
        let rel = rel.clone();
        if let Some(d) = files.load(&rel, &made) {
            return Ok(d);
        }
        // (no longer kept: made once more, as are those it is made from that are gone too, and all held until the patch
        // asked for is made. Were they not, each would be made again for every file that names it, and those it is made
        // from for each of those times)
        let patch = files.patch(layer, key).ok_or("it cannot be read")?;
        let head = binpatch::head(&patch).map_err(|e| e.to_string())?;
        let data = Rc::new(self.apply(files, &at, &rel, &head, &patch)?);
        let again = files.keep(&rel, &patch, Rc::clone(&data))?;
        self.held.insert(at.1.clone(), Rc::clone(&data));
        if let Some(State::Made { made, .. }) = self.states.get_mut(&at) {
            *made = again;
        }
        Ok(data)
    }

    /// The head of `layer`'s asset patch of `key`: `None` when it has none, it cannot be read or is no patch.
    pub fn head(&mut self, files: &impl Files<Made = M>, layer: usize, key: &str) -> Option<Rc<Head>> {
        let at = (layer, key.to_owned());
        if let Some(h) = self.heads.get(&at) {
            return Some(Rc::clone(h));
        }
        let h = Rc::new(binpatch::head(&files.patch(layer, key)?).ok()?);
        self.heads.insert(at, Rc::clone(&h));
        Some(h)
    }

    /// `layer`'s patch of `key` is another now: its head is read again, and each file made again where it is asked for.
    pub fn changed(&mut self, layer: usize, key: &str) {
        self.heads.remove(&(layer, key.to_owned()));
        self.states.clear();
    }

    /// One look at a patch not made yet: the patch to make first, or `None` when it is made now. An error is why it is
    /// not, with the patch that began it when that is another.
    #[allow(clippy::type_complexity)]
    fn step(
        &mut self,
        files: &impl Files<Made = M>,
        at: &At,
        on_way: &BTreeSet<String>,
    ) -> Result<Option<String>, (String, Option<Rc<(String, String)>>)> {
        let found = files.find(at.0, &at.1);
        let own = |why: String| (why, None);
        let Some(rel) = found.patch else {
            return Err(
                own("the mod has no asset patch that makes it (a file it ships whole is no source)".to_owned()),
            );
        };
        if found.whole {
            return Err(own(format!("the mod ships {rel} whole too, which is served")));
        }
        let mut patch = None;
        let head = match self.heads.get(at) {
            Some(h) => Rc::clone(h),
            None => {
                let bytes = files.patch(at.0, &at.1).ok_or_else(|| own("it cannot be read".to_owned()))?;
                let h = Rc::new(binpatch::head(&bytes).map_err(|e| own(e.to_string()))?);
                self.heads.insert(at.clone(), Rc::clone(&h));
                patch = Some(bytes);
                h
            }
        };
        // (the mod's own files first: each known by its patch's head, without reading it)
        let mut depth = 0;
        let mut links = Vec::new();
        for (i, s) in head.sources.iter().enumerate().filter(|(_, s)| s.kind == Kind::Mine) {
            let link = layers::key(&s.path);
            if on_way.contains(&link) {
                return Err(own(format!("its source {}, {}, is made from this file in turn", i + 1, s.what())));
            }
            match self.states.get(&(at.0, link.clone())) {
                None => return Ok(Some(link)),
                Some(State::Refused { root, .. }) => {
                    let from = if layers::key(&root.0) == link { String::new() } else { format!("{}: ", root.0) };
                    let why = format!("its source {}, {}, was not made: {from}{}", i + 1, s.what(), root.1);
                    return Err((why, Some(Rc::clone(root))));
                }
                Some(State::Made { sum, depth: d, .. }) => {
                    head.check_source(i, sum.0, sum.1).map_err(|e| own(e.to_string()))?;
                    depth = depth.max(d + 1);
                    links.push(link);
                }
            }
        }
        if depth > crate::patch::FROM_MAX {
            return Err(own(format!(
                "it is made through more than {} other asset patches of the mod, one after another",
                crate::patch::FROM_MAX
            )));
        }
        let (count, bytes) = self.through(at.0, &links);
        if count > THROUGH_MAX || bytes > self.held_max {
            return Err(own(format!(
                "it is made through more than {THROUGH_MAX} other files of the mod's, or more than {} MiB of them",
                THROUGH_BYTES >> 20
            )));
        }
        // (those held for the patches made before this one, on the way to the one asked for, let go where these would
        // be too much with them: a mod may have any number of such patches one beside another)
        if self.held.values().map(|d| d.len() as u64).sum::<u64>() + bytes > self.held_max {
            self.held.clear();
        }
        let patch = match patch {
            Some(p) => p,
            None => files.patch(at.0, &at.1).ok_or_else(|| own("it cannot be read".to_owned()))?,
        };
        let made = self.finish(files, at, &rel, &head, &patch).map_err(own)?;
        let sum = (head.result_len, head.result_sha);
        self.states.insert(at.clone(), State::Made { rel, made, sum, depth, links });
        Ok(None)
    }

    /// How many files of the mod's a patch that names `links` (all made) is made through, each counted once, and their
    /// bytes: counted no further than the limits.
    fn through(&self, layer: usize, links: &[String]) -> (usize, u64) {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut todo: Vec<&str> = links.iter().map(String::as_str).collect();
        let mut bytes = 0;
        while let Some(key) = todo.pop() {
            if seen.len() > THROUGH_MAX || bytes > self.held_max {
                break;
            }
            if seen.insert(key)
                && let Some(State::Made { sum, links, .. }) = self.states.get(&(layer, key.to_owned()))
            {
                bytes += sum.0;
                todo.extend(links.iter().map(String::as_str));
            }
        }
        (seen.len(), bytes)
    }

    /// A patch whose own mod's sources are made and right: its file found made, the game's files checked, or made.
    fn finish(
        &mut self,
        files: &impl Files<Made = M>,
        at: &At,
        rel: &str,
        head: &Head,
        patch: &[u8],
    ) -> Result<M, String> {
        let Some(made) = files.made(rel, patch, head) else {
            let data = self.apply(files, at, rel, head, patch)?;
            return files.keep(rel, patch, Rc::new(data));
        };
        // (every source checked whole at every start, by its SHA-256: a game update that changed it, anywhere, leaves
        // the patch unapplied, never a file made from the old one served)
        for (i, s) in head.sources.iter().enumerate().filter(|(_, s)| s.kind == Kind::Game) {
            if files.trusts_the_game() {
                continue;
            }
            let path = if head.names_sources() { s.path.as_str() } else { rel };
            let have = match self.onto(files, at, head) {
                Some(d) => Some(sum(&d?)),
                None => *self.game.entry(layers::key(path)).or_insert_with(|| files.game(path).as_deref().map(sum)),
            };
            let have = have.ok_or_else(|| none_of(head, i, s, rel))?;
            head.check_source(i, have.0, have.1).map_err(|e| e.to_string())?;
        }
        Ok(made)
    }

    /// What the mod's content made at the patch's own path, for a patch that is made of the file there.
    fn onto(&self, files: &impl Files<Made = M>, at: &At, head: &Head) -> Option<Result<Vec<u8>, String>> {
        if head.names_sources() { None } else { files.onto(at.0, &at.1) }
    }

    /// The file a patch makes, its sources read, checked and put together.
    fn apply(
        &mut self,
        files: &impl Files<Made = M>,
        at: &At,
        rel: &str,
        head: &Head,
        patch: &[u8],
    ) -> Result<Vec<u8>, String> {
        let mut data: Vec<Rc<Vec<u8>>> = Vec::with_capacity(head.sources.len());
        for (i, s) in head.sources.iter().enumerate() {
            let d = match s.kind {
                Kind::Mine => {
                    let link = layers::key(&s.path);
                    self.bytes_of(files, at.0, &link)
                        .map_err(|why| format!("its source {}, {}, was not made: {why}", i + 1, s.what()))?
                }
                Kind::Game => {
                    let path = if head.names_sources() { s.path.as_str() } else { rel };
                    let (d, have) = match self.onto(files, at, head) {
                        Some(d) => {
                            let d = d?;
                            let have = sum(&d);
                            (d, have)
                        }
                        None => {
                            let d = files.game(path);
                            let have = *self.game.entry(layers::key(path)).or_insert_with(|| d.as_deref().map(sum));
                            d.zip(have).ok_or_else(|| none_of(head, i, s, rel))?
                        }
                    };
                    head.check_source(i, have.0, have.1).map_err(|e| e.to_string())?;
                    Rc::new(d)
                }
            };
            data.push(d);
        }
        let data: Vec<&[u8]> = data.iter().map(|d| d.as_slice()).collect();
        binpatch::rebuild(&data, patch).map_err(|e| e.to_string())
    }
}

/// Why a patch is not made whose source `i` the game has not.
fn none_of(head: &Head, i: usize, s: &Source, rel: &str) -> String {
    if head.names_sources() {
        format!("its source {}: the game has no {}", i + 1, s.path)
    } else {
        format!("the game has no {rel}")
    }
}

/// A mod's asset patches alone, by key, each with the path it is of and its bytes: what a check without the game reads.
struct Heads<'a> {
    patches: BTreeMap<String, &'a (String, Vec<u8>)>,
    whole: &'a dyn Fn(&str) -> bool,
}

impl Files for Heads<'_> {
    type Made = ();
    fn find(&self, _layer: usize, key: &str) -> Found {
        Found { patch: self.patches.get(key).map(|p| p.0.clone()), whole: (self.whole)(key) }
    }
    fn patch(&self, _layer: usize, key: &str) -> Option<Vec<u8>> {
        self.patches.get(key).map(|p| p.1.clone())
    }
    fn game(&self, _rel: &str) -> Option<Vec<u8>> {
        None
    }
    fn trusts_the_game(&self) -> bool {
        true
    }
    fn made(&self, _rel: &str, _patch: &[u8], _head: &Head) -> Option<()> {
        Some(())
    }
    fn keep(&self, _rel: &str, _patch: &[u8], _data: Rc<Vec<u8>>) -> Result<(), String> {
        Ok(())
    }
    fn load(&self, _rel: &str, _made: &()) -> Option<Rc<Vec<u8>>> {
        None
    }
}

/// What is wrong with a mod's asset patches `patches` (the path each is of, and its bytes) that the patches alone show,
/// without the game: one that is damaged or of a format this Longshot does not read, and one whose source the mod does
/// not make, or makes as another file than the patch names. `whole` is whether the mod ships the file of a key whole.
/// Each path, and why its patch is not applied.
#[must_use]
pub fn problems(patches: &[(String, Vec<u8>)], whole: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
    let files = Heads { patches: patches.iter().map(|p| (layers::key(&p.0), p)).collect(), whole };
    let mut r = Resolver::default();
    patches.iter().filter_map(|(rel, _)| Some((rel.clone(), r.make(&files, 0, &layers::key(rel)).err()?))).collect()
}

/// Whether `patch` names its sources, which only a Longshot with [`binpatch::FEATURE`] reads: by its first bytes, so
/// one that is damaged further on counts.
#[must_use]
pub fn needs_feature(patch: &[u8]) -> bool {
    patch.strip_prefix(&binpatch::MAGIC).and_then(|r| r.first_chunk()).map(|v| u32::from_le_bytes(*v))
        == Some(binpatch::VERSION_SOURCES)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::binpatch::{Given, make, make_from};

    /// One mod's patches and the game's files in memory.
    #[derive(Default)]
    struct Mem {
        game: BTreeMap<String, Vec<u8>>,
        patches: BTreeMap<String, (String, Vec<u8>)>,
        whole: Vec<String>,
        game_reads: Cell<usize>,
        applied: RefCell<Vec<String>>,
        /// Made files are dropped at once, so each is made again where it is needed.
        forgets: bool,
        /// The files made, and the most bytes of them there were at once.
        alive: RefCell<Vec<Weak<Vec<u8>>>>,
        most: Cell<usize>,
    }

    impl Mem {
        fn put(&mut self, rel: &str, bytes: Vec<u8>) {
            self.patches.insert(layers::key(rel), (rel.to_owned(), bytes));
        }
        fn made(&self, rel: &str) -> Result<Vec<u8>, String> {
            Resolver::default().bytes(self, 0, &layers::key(rel)).map(|d| d.to_vec())
        }
        fn why(&self, rel: &str) -> String {
            self.made(rel).unwrap_err()
        }
    }

    impl Files for Mem {
        type Made = Option<Rc<Vec<u8>>>;
        fn find(&self, _layer: usize, key: &str) -> Found {
            Found { patch: self.patches.get(key).map(|p| p.0.clone()), whole: self.whole.iter().any(|w| w == key) }
        }
        fn patch(&self, _layer: usize, key: &str) -> Option<Vec<u8>> {
            self.patches.get(key).map(|p| p.1.clone())
        }
        fn game(&self, rel: &str) -> Option<Vec<u8>> {
            self.game_reads.set(self.game_reads.get() + 1);
            self.game.get(&layers::key(rel)).cloned()
        }
        fn keep(&self, rel: &str, _patch: &[u8], data: Rc<Vec<u8>>) -> Result<Self::Made, String> {
            self.applied.borrow_mut().push(rel.to_owned());
            let mut alive = self.alive.borrow_mut();
            alive.push(Rc::downgrade(&data));
            alive.retain(|d| d.strong_count() > 0);
            self.most.set(self.most.get().max(alive.iter().filter_map(Weak::upgrade).map(|d| d.len()).sum()));
            Ok((!self.forgets).then_some(data))
        }
        fn load(&self, _rel: &str, made: &Self::Made) -> Option<Rc<Vec<u8>>> {
            made.clone()
        }
    }

    fn game<'a>(path: &'a str, data: &'a [u8]) -> Given<'a> {
        Given { kind: Kind::Game, path, data }
    }

    fn mine<'a>(path: &'a str, data: &'a [u8]) -> Given<'a> {
        Given { kind: Kind::Mine, path, data }
    }

    fn file(n: u8) -> Vec<u8> {
        (0..2_000u32).flat_map(|i| i.wrapping_mul(2_654_435_761 + u32::from(n)).to_le_bytes()).collect()
    }

    /// A chain of `n` new files, `Data/0.bin` made of the game's file and each next one of the one before.
    fn chain(n: usize) -> Mem {
        let mut m = Mem::default();
        let first = file(1);
        m.game.insert("data/game.bin".into(), first.clone());
        let mut last = first;
        for i in 0..n {
            let mut next = last.clone();
            next[i % 8_000] ^= 0x55;
            let before = format!("data/{}.BIN", i.wrapping_sub(1));
            let from = if i == 0 { game("Data/Game.bin", &last) } else { mine(&before, &last) };
            m.put(&format!("Data/{i}.bin"), make_from(&[from], &next).unwrap());
            last = next;
        }
        m
    }

    #[test]
    fn a_chain_is_made_in_order_whichever_is_asked_first() {
        let m = chain(4);
        let mut r = Resolver::default();
        r.make(&m, 0, "data/3.bin").unwrap();
        for i in 0..4 {
            r.make(&m, 0, &format!("data/{i}.bin")).unwrap();
        }
        assert_eq!(*m.applied.borrow(), ["Data/0.bin", "Data/1.bin", "Data/2.bin", "Data/3.bin"], "each once");
        assert_eq!(m.game_reads.get(), 1);
        // (files not kept are made again, and are the same)
        let want = m.made("Data/3.bin").unwrap();
        assert_eq!(Mem { forgets: true, ..m }.made("Data/3.bin").unwrap(), want);
    }

    #[test]
    fn a_game_file_several_patches_name_is_hashed_once() {
        let mut m = Mem::default();
        let (a, b) = (file(1), file(2));
        m.game.insert("a.bin".into(), a.clone());
        m.game.insert("b.bin".into(), b.clone());
        let both = [&a[..100], &b[..100]].concat();
        m.put("a.bin", make(&a, &a[1..]).unwrap());
        m.put("n.bin", make_from(&[game("A.bin", &a), game("b.bin", &b)], &both).unwrap());
        let mut r = Resolver::default();
        r.make(&m, 0, "a.bin").unwrap();
        // (the game's own file, not what the mod's patch of it makes)
        assert_eq!(*r.bytes(&m, 0, "n.bin").unwrap(), both);
        assert_eq!(r.game.len(), 2);
    }

    #[test]
    fn a_chain_is_followed_as_far_as_a_typed_one() {
        let m = chain(crate::patch::FROM_MAX + 3);
        let most = crate::patch::FROM_MAX;
        assert!(m.made(&format!("Data/{most}.bin")).is_ok());
        let why = m.why(&format!("Data/{}.bin", most + 1));
        assert!(why.starts_with("it is made through more than 16 other"), "{why}");
        // (whichever is asked first)
        let why = m.why(&format!("Data/{}.bin", most + 2));
        assert!(
            why.starts_with("its source 1, this mod's data/17.BIN, was not made: it is made through more"),
            "{why}"
        );
        // (one far longer than the thread's stack would hold, with a short reason for its end)
        let long = chain(20_000);
        assert!(long.why("Data/19999.bin").len() < 300);
    }

    /// Files made from `from` earlier ones each, `n` of them after the first `from`, which are the game's file changed.
    fn woven(n: usize, from: usize, len: usize) -> Mem {
        let mut m = Mem::default();
        let first: Vec<u8> = file(1).into_iter().cycle().take(len).collect();
        m.game.insert("g.bin".into(), first.clone());
        let mut made: Vec<(String, Vec<u8>)> = Vec::new();
        for i in 0..n + from {
            let mut next = first.clone();
            next[i] ^= 0x55;
            let rel = format!("d/{i}.bin");
            let given: Vec<Given<'_>> = if i < from {
                vec![game("g.bin", &first)]
            } else {
                made[i - from..].iter().map(|(p, d)| mine(p, d)).collect()
            };
            m.put(&rel, make_from(&given, &next).unwrap());
            made.push((rel, next));
        }
        m
    }

    #[test]
    fn a_file_no_longer_kept_is_made_again_once_for_each_patch() {
        // (each file made from the three before it: made again for every one that names it, the last alone would take
        // thousands)
        let m = Mem { forgets: true, ..woven(13, 3, 8_000) };
        let mut r = Resolver::default();
        r.make(&m, 0, "d/15.bin").unwrap();
        let first = m.applied.borrow().len();
        assert!(first <= 2 * 16, "{first} times");
        assert!(r.held.is_empty(), "none held once it is made");
        // (and to give its bytes, each once more)
        m.applied.borrow_mut().clear();
        let got = r.bytes(&m, 0, "d/15.bin").unwrap();
        assert_eq!(m.applied.borrow().len(), 16);
        assert_eq!(binpatch::sha256(&got), r.head(&m, 0, "d/15.bin").unwrap().result_sha);
        assert!(r.held.is_empty());
    }

    #[test]
    fn files_made_again_are_held_within_the_limit_however_many_patches_need_theirs() {
        // (twelve small files side by side, each made from three of its own, those from one more each: 48,000 bytes to
        // hold for each, and all twelve on the way to one)
        const LIMIT: u64 = 50_000;
        let mut m = Mem { forgets: true, ..Mem::default() };
        let first = file(1);
        m.game.insert("g.bin".into(), first.clone());
        let mut small = Vec::new();
        for i in 0..12 {
            let mut mids = Vec::new();
            for j in 0..3 {
                let (mut y, mut x) = (first.clone(), first.clone());
                (y[i * 3 + j], x[i * 3 + j]) = (1, 2);
                m.put(&format!("y/{i}{j}.bin"), make_from(&[game("g.bin", &first)], &y).unwrap());
                m.put(&format!("x/{i}{j}.bin"), make_from(&[mine(&format!("y/{i}{j}.bin"), &y)], &x).unwrap());
                mids.push((format!("x/{i}{j}.bin"), x));
            }
            let given: Vec<Given<'_>> = mids.iter().map(|(p, d)| mine(p, d)).collect();
            m.put(&format!("s/{i}.bin"), make_from(&given, &[i as u8; 20]).unwrap());
            small.push((format!("s/{i}.bin"), [i as u8; 20]));
        }
        let given: Vec<Given<'_>> = small.iter().map(|(p, d)| mine(p, d)).collect();
        m.put("top.bin", make_from(&given, b"top").unwrap());
        let mut r = Resolver { held_max: LIMIT, ..Resolver::default() };
        // (each of the twelve is made; the one made through them all is too much)
        assert!(r.make(&m, 0, "top.bin").unwrap_err().contains("it is made through more than"));
        for (s, _) in &small {
            assert!(r.make(&m, 0, s).is_ok(), "{s}");
        }
        // (besides those held, the file being made)
        let most = m.most.get() as u64;
        assert!(most <= LIMIT + 8_000, "{most} bytes at once");
    }

    #[test]
    fn a_patch_is_made_through_so_many_files_and_no_more() {
        // (a tree: files made from sixteen others each, so many of them within few steps)
        let tree = |leaves: usize| {
            let mut m = Mem::default();
            let (a, b) = (file(1), file(2));
            m.game.insert("g.bin".into(), a.clone());
            let leaf = make_from(&[game("g.bin", &a)], &b).unwrap();
            let names: Vec<String> = (0..leaves).map(|i| format!("l/{i}.bin")).collect();
            for n in &names {
                m.put(n, leaf.clone());
            }
            let mids: Vec<String> = (0..leaves.div_ceil(16)).map(|i| format!("m/{i}.bin")).collect();
            for (n, of) in mids.iter().zip(names.chunks(16)) {
                let given: Vec<Given<'_>> = of.iter().map(|p| mine(p, &b)).collect();
                m.put(n, make_from(&given, &a).unwrap());
            }
            let given: Vec<Given<'_>> = mids.iter().map(|p| mine(p, &a)).collect();
            m.put("top.bin", make_from(&given, &b).unwrap());
            m
        };
        // (240 and their 15; 242 and their 16)
        assert!(tree(240).made("top.bin").is_ok());
        let why = tree(242).why("top.bin");
        assert_eq!(why, "it is made through more than 256 other files of the mod's, or more than 512 MiB of them");
        // (the check without the game says the same)
        let list: Vec<_> = tree(242).patches.values().cloned().collect();
        assert_eq!(problems(&list, &|_| false), [("top.bin".to_owned(), why)]);

        // (by their bytes, as the heads give them: no file is read for it)
        let mut r = Resolver::<()>::default();
        let one = |sum: u64, links: &[&str]| State::Made {
            rel: String::new(),
            made: (),
            sum: (sum, [0; 32]),
            depth: 0,
            links: links.iter().map(|l| (*l).to_owned()).collect(),
        };
        r.states.insert((0, "a".into()), one(THROUGH_BYTES / 2, &[]));
        r.states.insert((0, "b".into()), one(THROUGH_BYTES / 2, &["a"]));
        r.states.insert((0, "c".into()), one(1, &["a", "b"]));
        let through = |of: &[&str]| r.through(0, &of.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>());
        assert_eq!(through(&["a", "b"]), (2, THROUGH_BYTES), "each counted once");
        assert_eq!(through(&["c"]).1, THROUGH_BYTES + 1);
    }

    #[test]
    fn patches_made_of_each_other_are_not_made() {
        let mut m = Mem::default();
        let (a, b) = (file(1), file(2));
        m.put("a.bin", make_from(&[mine("b.bin", &b)], &a).unwrap());
        m.put("b.bin", make_from(&[mine("a.bin", &a)], &b).unwrap());
        m.put("self.bin", make_from(&[mine("Self.bin", &a)], &a).unwrap());
        m.put("after.bin", make_from(&[mine("a.bin", &a)], &b).unwrap());
        assert!(m.why("a.bin").contains("b.bin, was not made: its source 1, this mod's a.bin, is made from this file"));
        assert!(m.why("b.bin").contains("a.bin, was not made"));
        assert!(m.why("self.bin").starts_with("its source 1, this mod's Self.bin, is made from this file in turn"));
        assert!(m.why("after.bin").starts_with("its source 1, this mod's a.bin, was not made"));
    }

    #[test]
    fn a_source_that_was_not_made_says_where_it_began() {
        let mut m = chain(4);
        m.game.insert("data/game.bin".into(), file(9));
        assert!(m.why("Data/0.bin").starts_with("its source 1, the game's Data/Game.bin, is another version"));
        let why = m.why("Data/3.bin");
        assert!(
            why.starts_with("its source 1, this mod's data/2.BIN, was not made: Data/0.bin: its source 1, the game's"),
            "{why}"
        );
        m.game.clear();
        assert_eq!(m.why("Data/0.bin"), "its source 1: the game has no Data/Game.bin");

        let mut m = chain(4);
        m.whole.push("data/1.bin".into());
        assert!(m.why("Data/2.bin").ends_with("was not made: the mod ships Data/1.bin whole too, which is served"));
        m.patches.remove("data/1.bin");
        let none = "was not made: the mod has no asset patch that makes it (a file it ships whole is no source)";
        assert!(m.why("Data/2.bin").ends_with(none));
        m.whole.clear();
        assert!(m.why("Data/2.bin").ends_with(none));
        assert!(m.made("Data/0.bin").is_ok());

        // (a source made anew as another file: known by its patch's head)
        let mut m = chain(4);
        m.put("Data/1.bin", make_from(&[game("Data/Game.bin", &file(1))], &file(3)).unwrap());
        assert!(m.why("Data/2.bin").starts_with("its source 1, this mod's data/1.BIN, is another version"));
        assert!(m.made("Data/1.bin").is_ok());
    }

    #[test]
    fn a_source_may_be_what_a_patch_of_the_games_file_makes() {
        let mut m = Mem::default();
        let a = file(1);
        let (edited, more) = (a[5..].to_vec(), a[50..].to_vec());
        m.game.insert("a.bin".into(), a.clone());
        m.put("a.bin", make(&a, &edited).unwrap());
        m.put("n.bin", make_from(&[mine("a.bin", &edited), game("a.bin", &a)], &more).unwrap());
        assert_eq!(m.made("n.bin").unwrap(), more);
    }

    #[test]
    fn a_check_without_the_game_finds_what_the_patches_show() {
        let list = |m: &Mem| -> Vec<(String, Vec<u8>)> { m.patches.values().cloned().collect() };
        let none = |_: &str| false;
        assert_eq!(problems(&list(&chain(4)), &none), []);
        let mut m = chain(4);
        m.patches.remove("data/1.bin");
        let bad = problems(&list(&m), &none);
        assert_eq!(bad.iter().map(|b| b.0.as_str()).collect::<Vec<_>>(), ["Data/2.bin", "Data/3.bin"]);
        assert_eq!(problems(&list(&chain(2)), &|k| k == "data/0.bin").len(), 2);
        let mut m = chain(1);
        let cut = m.patches["data/0.bin"].1[..80].to_vec();
        assert!(needs_feature(&cut) && !needs_feature(&cut[..9]) && !needs_feature(&make(&[], &[]).unwrap()));
        m.put("Data/0.bin", cut);
        assert_eq!(problems(&list(&m), &none).len(), 1);
    }
}
