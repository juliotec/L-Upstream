//! Asset patches (`.lspatch`): a game file changed by a mod, shipped as the author's changes to the game's own file
//! rather than the whole file. A mod's `romfs/<game path>.lspatch` makes the file served at `<game path>`
//! ([`crate::merge`] applies it); `mod asset` makes one from an edited copy. docs/modding/files.md is the author's
//! guide.
//!
//! **What is diffed.** The plain bytes: a `.zs` file's decompressed content, so a small edit is a small patch whatever
//! the compressor did with the rest. The caller decodes the game's file before [`make`] and [`apply`], and writes the
//! result as the layers serve it (a `.zs` as a zstd frame).
//!
//! **The format.** A head of [`HEAD`] bytes, little-endian: the magic `LSPATCH\0`, the version ([`VERSION`]), the
//! original's length and the result's, the SHA-256 of each, and the body's length; then the body, one zstd frame. The
//! body holds two streams: the ops (a varint of their bytes, then each op as three varints: bytes added, bytes copied,
//! and, when it copies, where from as a zigzag step from the end of the last copy) and after them the added bytes, in
//! the ops' order. A copy is from the original; the ops rebuild the result front to back.
//!
//! **Several sources.** Version [`VERSION_SOURCES`] has the same body behind another head, which names each file the
//! result is made from ([`Source`]): the game's own file at a path, or the file the same mod's asset patch of a path
//! makes (a chain). A copy's place counts through the sources laid end to end, in the head's order, and lies in one of
//! them: a copy that runs from one into the next is refused. [`crate::asset_patch`] finds the sources and the order
//! chained patches are made in. A patch of the game's file at its own path is still written as version 1. Both, several
//! sources and chains, are the idea of the modder hyraald.
//!
//! **The algorithm** (xdelta's, in short): the original is indexed by a hash of each aligned block of [`BLOCK`]
//! bytes; the result is scanned with a rolling hash of the same width, and a window whose hash finds a block that
//! holds the same bytes is a match, extended forward and backward as far as the bytes agree. What lies between two
//! matches is added. A one-byte edit costs about its own bytes and a few of op; an insertion is found again
//! [`BLOCK`] bytes after it at most. A hash slot keeps one block (the first): a collision loses a candidate, never
//! correctness. A filter of bits, small enough to stay in the CPU's cache, answers most lookups of a window that
//! matches nothing, the case of a file mostly new.
//!
//! **Untrusted input.** A patch comes from a mod: every length is bounded ([`RESULT_MAX`] for the original and the
//! result, the body's unpacked size by the result's), every copy is checked inside the original and every op must
//! make bytes, the result must be exactly its stated length and hash, and nothing panics. Applied to another
//! original than the one it was made from (a game update), it is refused ([`Error::OtherOriginal`]): the hash of the
//! original is in the head, so a patch never makes a damaged file. A head of several sources is bounded too: at most
//! [`SOURCES_MAX`] of them, together within [`RESULT_MAX`], each path a plain one of the RomFS, none named twice.

use std::io::Read as _;

use sha2::{Digest, Sha256};

/// The file name's end of an asset patch in a mod's `romfs/`.
pub const EXTENSION: &str = ".lspatch";
/// The head's first bytes.
pub const MAGIC: [u8; 8] = *b"LSPATCH\0";
/// The format's version for a patch of the one file at its path.
pub const VERSION: u32 = 1;
/// The format's version whose head names its sources.
pub const VERSION_SOURCES: u32 = 2;
/// The bytes of a version 1 head.
pub const HEAD: usize = 8 + 4 + 8 + 8 + 32 + 32 + 8;
/// The bytes of a version 2 head before its sources: the magic, the version, the result's length and SHA-256, the
/// body's length, the sources' bytes and their count.
const HEAD_SOURCES: usize = 8 + 4 + 8 + 32 + 8 + 4 + 4;
/// The bytes of a source before its path: its kind, a zero, its path's length, its own length and its SHA-256.
const SOURCE: usize = 1 + 1 + 2 + 8 + 32;
/// The most sources a patch names.
pub const SOURCES_MAX: usize = 16;
/// The feature a mod with a patch of several sources names in its manifest's `requires`.
pub const FEATURE: &str = "content.patch.assetSources";
/// The largest original or result: the merged-file step's largest read (`merge::PART_MAX`).
pub const RESULT_MAX: usize = 256 << 20;
/// The bytes a block of the original's index spans, and the rolling hash's window.
pub const BLOCK: usize = 16;
/// The largest op stream a result of `n` bytes may have: one byte of ops a byte of result, and 64 more. [`make`]
/// keeps within it (an op it writes makes [`BLOCK`] bytes or more and takes 15 at most; past it, it writes one add).
const fn ops_max(n: usize) -> usize {
    n.saturating_add(64)
}
/// The largest zstd window a body may ask for: a reader holds at most this much of the body at once.
pub const WINDOW_MAX: u64 = 8 << 20;

/// Why a patch could not be made or applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The files given to make a patch from are none a patch can name.
    #[error("{0}")]
    Given(String),
    /// The bytes do not start with [`MAGIC`].
    #[error("not an asset patch (it does not start with LSPATCH)")]
    NotAPatch,
    /// A version this Longshot does not read.
    #[error(
        "an asset patch of format {0}, which this Longshot does not read (it reads {VERSION} and {VERSION_SOURCES}): \
         update Longshot"
    )]
    Version(u32),
    /// A source of a kind this Longshot does not know.
    #[error("its source {at} is of kind {kind}, which this Longshot does not read: update Longshot")]
    SourceKind {
        /// Which source, from 1.
        at: usize,
        /// The kind's number.
        kind: u8,
    },
    /// A source is another file than the patch was made from.
    #[error(
        "its source {at}, {what}, is another version than the patch was made from ({want_len} bytes, SHA-256 {want}; \
         this one is {have_len} bytes, {have}): make the patch again from this one"
    )]
    OtherSource {
        /// Which source, from 1.
        at: usize,
        /// Its name ([`Source::what`]).
        what: String,
        /// The length the patch was made from.
        want_len: u64,
        /// Its SHA-256, in hex.
        want: String,
        /// The given file's length.
        have_len: u64,
        /// Its SHA-256, in hex.
        have: String,
    },
    /// Made from another file than the one given: the game's file changed (an update), or another file's patch.
    #[error(
        "made from another version of the game's file ({want_len} bytes, SHA-256 {want}; this game's is {have_len} \
         bytes, {have}): make the patch again from this game's file"
    )]
    OtherOriginal {
        /// The original's length the patch was made from.
        want_len: u64,
        /// Its SHA-256, in hex.
        want: String,
        /// The given original's length.
        have_len: u64,
        /// Its SHA-256, in hex.
        have: String,
    },
    /// A file larger than [`RESULT_MAX`].
    #[error("{0} bytes, more than the {RESULT_MAX} an asset patch takes")]
    TooLarge(u64),
    /// The patch's bytes are not what its head says (damaged, cut short, or made wrong).
    #[error("damaged: {0}")]
    Corrupt(&'static str),
}

/// Where a source of a patch comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// The game's own file at the path (never another mod's, nor one the build reworded).
    Game,
    /// The file the same mod's asset patch of the path makes.
    Mine,
}

/// A file a patch is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Where it comes from.
    pub kind: Kind,
    /// Its path in the RomFS, with its `.zs` when it has one. Empty in a version 1 head, whose one source is the file at
    /// the patch's own path.
    pub path: String,
    /// Its length, decompressed.
    pub len: u64,
    /// Its SHA-256.
    pub sha: [u8; 32],
}

impl Source {
    /// The source as a person reads it.
    #[must_use]
    pub fn what(&self) -> String {
        match self.kind {
            Kind::Game => format!("the game's {}", self.path),
            Kind::Mine => format!("this mod's {}", self.path),
        }
    }
}

/// A file given to [`make_from`].
#[derive(Debug, Clone, Copy)]
pub struct Given<'a> {
    /// Where it comes from.
    pub kind: Kind,
    /// Its path in the RomFS, with its `.zs`.
    pub path: &'a str,
    /// Its bytes, decompressed.
    pub data: &'a [u8],
}

/// A patch's head: what it was made from and what it makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// The format's version ([`VERSION`] or [`VERSION_SOURCES`]).
    pub version: u32,
    /// What it was made from, in the order its copies count through them.
    pub sources: Vec<Source>,
    /// The result's length.
    pub result_len: u64,
    /// The result's SHA-256.
    pub result_sha: [u8; 32],
    /// The body's length (its zstd frame).
    pub body_len: u64,
}

impl Head {
    /// Whether the head names its sources; else its one source is the file at the patch's own path.
    #[must_use]
    pub fn names_sources(&self) -> bool {
        self.version == VERSION_SOURCES
    }

    /// Whether `original` is the one file the patch was made from (its length, then its hash).
    #[must_use]
    pub fn fits(&self, original: &[u8]) -> bool {
        self.sources.len() == 1 && self.check_source(0, original.len() as u64, sha256(original)).is_ok()
    }

    /// Whether `result` is the file the patch makes.
    #[must_use]
    pub fn makes(&self, result: &[u8]) -> bool {
        self.result_len == result.len() as u64 && self.result_sha == sha256(result)
    }

    /// Source `at` checked against a file of `len` bytes whose SHA-256 is `have`.
    pub fn check_source(&self, at: usize, len: u64, have: [u8; 32]) -> Result<(), Error> {
        let Some(s) = self.sources.get(at) else { return Err(Error::Corrupt("fewer sources than files given")) };
        if s.len == len && s.sha == have {
            return Ok(());
        }
        let (want_len, want, have_len, have) = (s.len, hex(&s.sha), len, hex(&have));
        Err(if self.names_sources() {
            Error::OtherSource { at: at + 1, what: s.what(), want_len, want, have_len, have }
        } else {
            Error::OtherOriginal { want_len, want, have_len, have }
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        if !self.names_sources() {
            out.extend_from_slice(&self.sources[0].len.to_le_bytes());
            out.extend_from_slice(&self.result_len.to_le_bytes());
            out.extend_from_slice(&self.sources[0].sha);
            out.extend_from_slice(&self.result_sha);
            out.extend_from_slice(&self.body_len.to_le_bytes());
            return;
        }
        out.extend_from_slice(&self.result_len.to_le_bytes());
        out.extend_from_slice(&self.result_sha);
        out.extend_from_slice(&self.body_len.to_le_bytes());
        let bytes: usize = self.sources.iter().map(|s| SOURCE + s.path.len()).sum();
        out.extend_from_slice(&(bytes as u32).to_le_bytes());
        out.extend_from_slice(&(self.sources.len() as u32).to_le_bytes());
        for s in &self.sources {
            out.push(match s.kind {
                Kind::Game => 0,
                Kind::Mine => 1,
            });
            out.push(0);
            out.extend_from_slice(&(s.path.len() as u16).to_le_bytes());
            out.extend_from_slice(&s.len.to_le_bytes());
            out.extend_from_slice(&s.sha);
            out.extend_from_slice(s.path.as_bytes());
        }
    }
}

/// The path an asset patch's path patches: `path` without its [`EXTENSION`], in any case, with a name before it in
/// its last part; `None` when it is no asset patch's. The one rule the loader and `mod asset` share.
#[must_use]
pub fn target_of(path: &str) -> Option<&str> {
    let n = EXTENSION.len();
    let leaf = path.rsplit('/').next().unwrap_or(path);
    (leaf.len() > n && leaf.as_bytes()[leaf.len() - n..].eq_ignore_ascii_case(EXTENSION.as_bytes()))
        .then(|| &path[..path.len() - n])
}

/// SHA-256 of `data`.
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Bytes in lower-case hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of a head as they are read, front to back.
struct Fields<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let b = self.at.checked_add(n).and_then(|end| self.data.get(self.at..end));
        let b = b.ok_or(Error::Corrupt("its head is cut short"))?;
        self.at += n;
        Ok(b)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.bytes(N)?);
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}

/// A patch's head read and checked (magic, version, lengths within [`RESULT_MAX`], its sources, the body's length the
/// rest of the bytes). The body is not read.
pub fn head(patch: &[u8]) -> Result<Head, Error> {
    head_body(patch).map(|(h, _)| h)
}

/// [`head`], and where the body starts.
fn head_body(patch: &[u8]) -> Result<(Head, usize), Error> {
    if patch.len() < MAGIC.len() || patch[..MAGIC.len()] != MAGIC {
        return Err(Error::NotAPatch);
    }
    let mut f = Fields { data: patch, at: MAGIC.len() };
    let h = match f.u32()? {
        VERSION => {
            let (len, result_len) = (f.u64()?, f.u64()?);
            let (sha, result_sha) = (f.array()?, f.array()?);
            let sources = vec![Source { kind: Kind::Game, path: String::new(), len, sha }];
            Head { version: VERSION, sources, result_len, result_sha, body_len: f.u64()? }
        }
        VERSION_SOURCES => head_sources(&mut f)?,
        other => return Err(Error::Version(other)),
    };
    let total = h.sources.iter().fold(0u64, |n, s| n.saturating_add(s.len));
    for n in [total, h.result_len] {
        if n > RESULT_MAX as u64 {
            return Err(Error::TooLarge(n));
        }
    }
    if h.body_len != (patch.len() - f.at) as u64 {
        return Err(Error::Corrupt("its body is not the length its head says"));
    }
    Ok((h, f.at))
}

/// The rest of a version 2 head.
fn head_sources(f: &mut Fields<'_>) -> Result<Head, Error> {
    let (result_len, result_sha, body_len) = (f.u64()?, f.array()?, f.u64()?);
    let (bytes, count) = (f.u32()? as usize, f.u32()? as usize);
    if count == 0 || count > SOURCES_MAX {
        return Err(Error::Corrupt("it names no source, or more than 16"));
    }
    let start = f.at;
    let mut sources: Vec<Source> = Vec::with_capacity(count);
    for at in 1..=count {
        // (the kind first: another one's fields may be laid out otherwise)
        let kind = match f.array::<1>()? {
            [0] => Kind::Game,
            [1] => Kind::Mine,
            [kind] => return Err(Error::SourceKind { at, kind }),
        };
        if f.array::<1>()? != [0] {
            return Err(Error::Corrupt("a source's second byte is not 0"));
        }
        let path_len = usize::from(u16::from_le_bytes(f.array()?));
        let (len, sha) = (f.u64()?, f.array()?);
        let path = std::str::from_utf8(f.bytes(path_len)?).map_err(|_| Error::Corrupt("a source's path"))?;
        if !path_ok(path) {
            return Err(Error::Corrupt("a source's path is none of the game's RomFS"));
        }
        if sources.iter().any(|s| s.kind == kind && same_path(&s.path, path)) {
            return Err(Error::Corrupt("a source named twice"));
        }
        sources.push(Source { kind, path: path.to_owned(), len, sha });
    }
    if f.at - start != bytes {
        return Err(Error::Corrupt("its sources are not the length its head says"));
    }
    Ok(Head { version: VERSION_SOURCES, sources, result_len, result_sha, body_len })
}

/// Whether a source may name `path`: a path of the RomFS ([`crate::plan::romfs_path_ok`]) that is no asset
/// patch's own.
#[must_use]
pub fn path_ok(path: &str) -> bool {
    crate::plan::romfs_path_ok(path) && target_of(path).is_none()
}

/// Whether two paths are one to the RomFS, which takes a name in any case.
fn same_path(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The patch that makes `result` of `original`, the file at the patch's own path.
pub fn make(original: &[u8], result: &[u8]) -> Result<Vec<u8>, Error> {
    let sources = vec![source(Kind::Game, "", original)];
    build(VERSION, sources, &[original], result)
}

/// The patch that makes `result` of the files `given`, each named in its head.
pub fn make_from(given: &[Given<'_>], result: &[u8]) -> Result<Vec<u8>, Error> {
    if given.is_empty() || given.len() > SOURCES_MAX {
        return Err(Error::Given(format!("made from {} files: a patch is made from 1 to {SOURCES_MAX}", given.len())));
    }
    for (i, g) in given.iter().enumerate() {
        if !path_ok(g.path) {
            return Err(Error::Given(format!("{} is no path of the game's RomFS", g.path)));
        }
        if given[..i].iter().any(|o| o.kind == g.kind && same_path(o.path, g.path)) {
            return Err(Error::Given(format!("{} is given twice to make it from", g.path)));
        }
    }
    let sources = given.iter().map(|g| source(g.kind, g.path, g.data)).collect();
    let data: Vec<&[u8]> = given.iter().map(|g| g.data).collect();
    build(VERSION_SOURCES, sources, &data, result)
}

fn source(kind: Kind, path: &str, data: &[u8]) -> Source {
    Source { kind, path: path.to_owned(), len: data.len() as u64, sha: sha256(data) }
}

fn build(version: u32, sources: Vec<Source>, data: &[&[u8]], result: &[u8]) -> Result<Vec<u8>, Error> {
    for n in [data.iter().map(|d| d.len()).sum(), result.len()] {
        if n > RESULT_MAX {
            return Err(Error::TooLarge(n as u64));
        }
    }
    let mut ops = Vec::new();
    let mut added = Vec::new();
    diff(data, result, &mut ops, &mut added);
    if ops.len() > ops_max(result.len()) {
        // (never for a real file: the whole result added, which every reader takes)
        (ops, added) = (Vec::new(), result.to_vec());
        varint(&mut ops, result.len() as u64);
        varint(&mut ops, 0);
    }
    let mut body = Vec::with_capacity(ops.len() + added.len() + 10);
    varint(&mut body, ops.len() as u64);
    body.extend_from_slice(&ops);
    body.extend_from_slice(&added);
    let frame = ruzstd::encoding::compress_to_vec(body.as_slice(), ruzstd::encoding::CompressionLevel::Fastest);
    let h = Head {
        version,
        sources,
        result_len: result.len() as u64,
        result_sha: sha256(result),
        body_len: frame.len() as u64,
    };
    let mut out = Vec::with_capacity(HEAD.max(HEAD_SOURCES) + frame.len());
    h.write(&mut out);
    out.extend_from_slice(&frame);
    Ok(out)
}

/// `original` patched, for a patch of one source: the result, checked against the head's length and hash.
pub fn apply(original: &[u8], patch: &[u8]) -> Result<Vec<u8>, Error> {
    apply_from(&[original], patch)
}

/// `sources` patched, in the head's order: each checked against the head, then [`rebuild`].
pub fn apply_from(sources: &[&[u8]], patch: &[u8]) -> Result<Vec<u8>, Error> {
    let h = head(patch)?;
    for (at, s) in sources.iter().enumerate() {
        h.check_source(at, s.len() as u64, sha256(s))?;
    }
    rebuild(sources, patch)
}

/// The file `patch` makes of `sources`, which the caller has checked are those its head names
/// ([`Head::check_source`]; their lengths are checked again). The result is checked against the head's length and hash.
pub fn rebuild(sources: &[&[u8]], patch: &[u8]) -> Result<Vec<u8>, Error> {
    let (h, body) = head_body(patch)?;
    if sources.len() != h.sources.len() || sources.iter().zip(&h.sources).any(|(d, s)| d.len() as u64 != s.len) {
        return Err(Error::Corrupt("the files given are not its sources"));
    }
    // (each source's bytes by where they end, laid end to end)
    let mut ends = Vec::with_capacity(sources.len());
    let mut total = 0u64;
    for s in sources {
        total += s.len() as u64;
        ends.push(total);
    }
    // (lengths within RESULT_MAX, checked by head)
    let result_len = h.result_len as usize;
    let mut frame = &patch[body..];
    frame_window(frame)?;
    let mut dec =
        ruzstd::decoding::StreamingDecoder::new(&mut frame).map_err(|_| Error::Corrupt("its body is not zstd"))?;
    // (read as it is needed, never whole: the ops, bounded by the result's length, then each add's bytes straight
    // into the result. What is held is the result, the ops and the decoder's window, whatever the frame inflates to)
    let ops_len = usize::try_from(read_varint(&mut dec)?).map_err(|_| Error::Corrupt("its ops' length"))?;
    if ops_len > ops_max(result_len) {
        return Err(Error::Corrupt("its ops are longer than its result can need"));
    }
    let mut ops_bytes = vec![0; ops_len];
    dec.read_exact(&mut ops_bytes).map_err(|_| Error::Corrupt("its ops are cut short"))?;
    let mut ops = Reader { data: &ops_bytes, at: 0 };
    // (no more reserved than the bytes in hand can make: the sources copied and the body)
    let mut out = Vec::with_capacity(result_len.min((total as usize).saturating_add(patch.len()).saturating_mul(2)));
    let mut last_end: u64 = 0;
    while ops.at < ops_len {
        let add = usize::try_from(ops.varint()?).map_err(|_| Error::Corrupt("an add's length"))?;
        let copy = usize::try_from(ops.varint()?).map_err(|_| Error::Corrupt("a copy's length"))?;
        if add == 0 && copy == 0 {
            return Err(Error::Corrupt("an op that makes nothing"));
        }
        if add > result_len - out.len() {
            return Err(Error::Corrupt("an add past the result's end"));
        }
        let at = out.len();
        out.resize(at + add, 0);
        dec.read_exact(&mut out[at..]).map_err(|_| Error::Corrupt("an add past the added bytes' end"))?;
        if copy > 0 {
            let step = unzigzag(ops.varint()?);
            let from = i128::from(last_end) + i128::from(step);
            let from = u64::try_from(from).map_err(|_| Error::Corrupt("a copy before the original's start"))?;
            let end = from.checked_add(copy as u64).ok_or(Error::Corrupt("a copy's end"))?;
            if end > total || copy > result_len - out.len() {
                return Err(Error::Corrupt("a copy past the original's end or the result's"));
            }
            // (the source `from` is in: the first that ends past it, as `copy` is not 0)
            let s = ends.partition_point(|&e| e <= from);
            if end > ends[s] {
                return Err(Error::Corrupt("a copy that runs from one source into the next"));
            }
            let start = ends[s] - sources[s].len() as u64;
            out.extend_from_slice(&sources[s][(from - start) as usize..(end - start) as usize]);
            last_end = end;
        }
    }
    let mut more = [0u8; 1];
    match dec.read(&mut more) {
        Ok(0) => {}
        Ok(_) => return Err(Error::Corrupt("added bytes no op uses")),
        Err(_) => return Err(Error::Corrupt("its body cannot be decompressed")),
    }
    drop(dec);
    if !frame.is_empty() {
        return Err(Error::Corrupt("bytes after its body's zstd frame"));
    }
    if !h.makes(&out) {
        return Err(Error::Corrupt("its result is not the file its head names"));
    }
    Ok(out)
}

/// The window a body's zstd frame asks its decoder to keep: refused past [`WINDOW_MAX`], and a frame that is not one
/// zstd frame of the plain kind (a skippable frame, a dictionary) refused too.
fn frame_window(frame: &[u8]) -> Result<u64, Error> {
    if frame.len() < 6 || frame[..4] != [0x28, 0xB5, 0x2F, 0xFD] {
        return Err(Error::Corrupt("its body is not a zstd frame"));
    }
    let fhd = frame[4];
    if fhd & 3 != 0 {
        return Err(Error::Corrupt("its body's frame names a dictionary"));
    }
    let window = if fhd & 0x20 != 0 {
        // (single segment: the window is the content's size, which follows)
        let n = [1usize, 2, 4, 8][usize::from(fhd >> 6)];
        let b = frame.get(5..5 + n).ok_or(Error::Corrupt("its body's frame head is cut short"))?;
        let mut v = b.iter().rev().fold(0u64, |v, &x| (v << 8) | u64::from(x));
        if n == 2 {
            v += 256;
        }
        v
    } else {
        let d = frame[5];
        let base = 1u64 << (10 + (d >> 3));
        base + (base / 8) * u64::from(d & 7)
    };
    if window > WINDOW_MAX {
        return Err(Error::Corrupt("its body's zstd window is larger than 8 MiB"));
    }
    Ok(window)
}

/// A varint read from a stream.
fn read_varint(r: &mut impl std::io::Read) -> Result<u64, Error> {
    let mut v: u64 = 0;
    for shift in (0..64).step_by(7) {
        let mut b = [0u8; 1];
        r.read_exact(&mut b).map_err(|_| Error::Corrupt("its body is cut short"))?;
        let part = u64::from(b[0] & 0x7f);
        if shift == 63 && part > 1 {
            return Err(Error::Corrupt("a number too large"));
        }
        v |= part << shift;
        if b[0] & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err(Error::Corrupt("a number too long"))
}

/// Reads varints from a body.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn varint(&mut self) -> Result<u64, Error> {
        let mut v: u64 = 0;
        for shift in (0..64).step_by(7) {
            let b = *self.data.get(self.at).ok_or(Error::Corrupt("an op is cut short"))?;
            self.at += 1;
            let part = u64::from(b & 0x7f);
            if shift == 63 && part > 1 {
                return Err(Error::Corrupt("a number too large"));
            }
            v |= part << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Error::Corrupt("a number too long"))
    }
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

/// The rolling hash's base (odd), and its power for the byte leaving the window.
const BASE: u64 = 0x0100_0000_01b3;
const BASE_OUT: u64 = {
    let mut p = 1u64;
    let mut i = 1;
    while i < BLOCK {
        p = p.wrapping_mul(BASE);
        i += 1;
    }
    p
};

/// The polynomial hash of a window of [`BLOCK`] bytes.
fn hash(w: &[u8]) -> u64 {
    w.iter().fold(0u64, |h, &b| h.wrapping_mul(BASE).wrapping_add(u64::from(b) + 1))
}

/// The hash moved one byte on: `out` leaves the window, `inn` enters it.
fn roll(h: u64, out: u8, inn: u8) -> u64 {
    h.wrapping_sub((u64::from(out) + 1).wrapping_mul(BASE_OUT)).wrapping_mul(BASE).wrapping_add(u64::from(inn) + 1)
}

/// A hash's well-mixed top bits.
fn mixed(h: u64) -> u64 {
    (h ^ (h >> 31)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// The bytes `a` and `b` share from their starts.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let mut i = 0;
    while i + 8 <= n {
        let x = u64::from_le_bytes(a[i..i + 8].try_into().unwrap_or_default());
        let y = u64::from_le_bytes(b[i..i + 8].try_into().unwrap_or_default());
        if x != y {
            return i + ((x ^ y).trailing_zeros() / 8) as usize;
        }
        i += 8;
    }
    while i < n && a[i] == b[i] {
        i += 1;
    }
    i
}

/// The bytes `a` and `b` share from their ends.
fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count()
}

/// The sources' index: each aligned block of each by its hash, and a filter of bits that says which hashes are not
/// there. A block's number counts through the sources in their order.
struct Index {
    slots: Vec<u32>,
    shift: u32,
    filter: Vec<u64>,
    filter_shift: u32,
}

impl Index {
    const EMPTY: u32 = u32::MAX;

    fn new(sources: &[&[u8]]) -> Index {
        let blocks: usize = sources.iter().map(|s| s.len() / BLOCK).sum();
        let bits = (blocks.max(1) * 2).next_power_of_two().trailing_zeros().max(10);
        // (8 bits a block: a window that matches nothing is told so by the filter 7 times in 8, from a few MB)
        let filter_bits = (blocks.max(1) * 8).next_power_of_two().trailing_zeros().max(12);
        let mut ix = Index {
            slots: vec![Self::EMPTY; 1 << bits],
            shift: 64 - bits,
            filter: vec![0; 1 << (filter_bits - 6)],
            filter_shift: 64 - filter_bits,
        };
        // (backward, so the first block of equal ones keeps the slot)
        let mut i = blocks;
        for block in sources.iter().rev().flat_map(|s| s.as_chunks::<BLOCK>().0.iter().rev()) {
            i -= 1;
            let m = mixed(hash(block));
            ix.slots[(m >> ix.shift) as usize] = i as u32;
            let f = (m.rotate_left(32) >> ix.filter_shift) as usize;
            ix.filter[f >> 6] |= 1 << (f & 63);
        }
        ix
    }

    /// The block a window's hash may be, `None` when none is.
    fn find(&self, h: u64) -> Option<usize> {
        let m = mixed(h);
        let f = (m.rotate_left(32) >> self.filter_shift) as usize;
        if self.filter[f >> 6] & (1 << (f & 63)) == 0 {
            return None;
        }
        let s = self.slots[(m >> self.shift) as usize];
        (s != Self::EMPTY).then_some(s as usize)
    }
}

/// The ops and added bytes that make `result` of `sources`. A match is found and extended within one source, so no copy
/// runs from one into the next, and each still makes [`BLOCK`] bytes or more.
fn diff(sources: &[&[u8]], result: &[u8], ops: &mut Vec<u8>, added: &mut Vec<u8>) {
    let mut emit = |pending: &[u8], copy: Option<(usize, usize)>, last_end: &mut u64| {
        varint(ops, pending.len() as u64);
        added.extend_from_slice(pending);
        match copy {
            Some((from, len)) => {
                varint(ops, len as u64);
                varint(ops, zigzag(from as i64 - *last_end as i64));
                *last_end = (from + len) as u64;
            }
            None => varint(ops, 0),
        }
    };
    let mut last_end = 0u64;
    let rlen = result.len();
    // (each source with where its bytes, and its blocks' numbers, start)
    let mut placed: Vec<(&[u8], usize, usize)> = Vec::with_capacity(sources.len());
    let (mut bytes, mut blocks) = (0, 0);
    for s in sources {
        placed.push((s, bytes, blocks));
        bytes += s.len();
        blocks += s.len() / BLOCK;
    }
    let mut pending = 0;
    let mut pos = 0;
    // (the common case first: the start agrees, and often the end)
    let mut head = (0, 0);
    for &(s, start, _) in &placed {
        let n = common_prefix(s, result);
        if n > head.0 {
            head = (n, start);
        }
    }
    if head.0 >= BLOCK {
        emit(&[], Some((head.1, head.0)), &mut last_end);
        pos = head.0;
        pending = pos;
    }
    if blocks > 0 && rlen >= BLOCK {
        let ix = Index::new(sources);
        let mut h = if pos + BLOCK <= rlen { hash(&result[pos..pos + BLOCK]) } else { 0 };
        while pos + BLOCK <= rlen {
            if let Some(block) = ix.find(h) {
                let (original, start, first) = placed[placed.partition_point(|p| p.2 <= block) - 1];
                let s = (block - first) * BLOCK;
                if original[s..s + BLOCK] == result[pos..pos + BLOCK] {
                    let back = common_suffix(&original[..s], &result[pending..pos]);
                    let fwd = BLOCK + common_prefix(&original[s + BLOCK..], &result[pos + BLOCK..]);
                    let (t0, s0) = (pos - back, s - back);
                    emit(&result[pending..t0], Some((start + s0, back + fwd)), &mut last_end);
                    pos = t0 + back + fwd;
                    pending = pos;
                    if pos + BLOCK <= rlen {
                        h = hash(&result[pos..pos + BLOCK]);
                    }
                    continue;
                }
            }
            if pos + BLOCK < rlen {
                h = roll(h, result[pos], result[pos + BLOCK]);
            }
            pos += 1;
        }
    }
    if pending < rlen {
        emit(&result[pending..], None, &mut last_end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made-up bytes: a xorshift's, from `seed`.
    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    /// Made-up bytes with structure: records of a few fields, as the game's tables have.
    fn records(n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n);
        let mut i: u32 = 0;
        while out.len() < n {
            out.extend_from_slice(b"Row");
            out.extend_from_slice(&i.to_le_bytes());
            out.extend_from_slice(&(i.wrapping_mul(2_654_435_761)).to_le_bytes());
            out.extend_from_slice(&[0, 0, 0x80, 0x3f]);
            i += 1;
        }
        out.truncate(n);
        out
    }

    fn round(original: &[u8], result: &[u8]) -> Vec<u8> {
        let p = make(original, result).unwrap();
        assert_eq!(apply(original, &p).unwrap(), result);
        p
    }

    #[test]
    fn a_patchs_target_in_any_case() {
        assert_eq!(target_of("UI/a.zs.lspatch"), Some("UI/a.zs"));
        assert_eq!(target_of("UI/a.zs.LsPatch"), Some("UI/a.zs"));
        assert_eq!(target_of("UI/.lspatch"), None);
        assert_eq!(target_of("UI/a.zs"), None);
    }

    #[test]
    fn round_trips() {
        let o = noise(100_000, 1);
        round(&o, &o);
        round(&o, &[]);
        round(&[], &o);
        round(&[], &[]);
        round(b"short", b"shorter");
        let mut r = o.clone();
        r[500] ^= 1;
        r.splice(40_000..40_000, b"inserted bytes".iter().copied());
        r.drain(70_000..70_100);
        r.extend_from_slice(&o[1000..9000]);
        round(&o, &r);
        // (moved blocks, an entirely new file)
        let mut moved = o[50_000..].to_vec();
        moved.extend_from_slice(&o[..50_000]);
        round(&o, &moved);
        round(&o, &noise(80_000, 9));
    }

    #[test]
    fn a_small_edit_is_a_small_patch() {
        let o = records(1 << 20);
        let mut r = o.clone();
        r[300_000..300_004].copy_from_slice(&7u32.to_le_bytes());
        r[900_001] = b'X';
        let p = round(&o, &r);
        assert!(p.len() < HEAD + 100, "{} bytes", p.len());
        let mut ins = o.clone();
        ins.splice(500_000..500_000, b"a new row".iter().copied());
        let p = round(&o, &ins);
        assert!(p.len() < HEAD + 100, "{} bytes", p.len());
        // (the same file: the head and a frame of one op)
        assert!(round(&o, &o).len() < HEAD + 40);
    }

    #[test]
    fn another_original_is_refused() {
        let o = noise(10_000, 3);
        let mut r = o.clone();
        r[10] = 0;
        let p = make(&o, &r).unwrap();
        let mut other = o.clone();
        other[9999] ^= 0xff;
        let e = apply(&other, &p).unwrap_err();
        assert!(matches!(e, Error::OtherOriginal { want_len: 10_000, have_len: 10_000, .. }), "{e}");
        assert!(e.to_string().contains("another version of the game's file"));
        assert!(matches!(apply(&o[..9000], &p), Err(Error::OtherOriginal { .. })));
        let h = head(&p).unwrap();
        assert!(h.fits(&o) && !h.fits(&other) && h.makes(&r));
    }

    #[test]
    fn damaged_patches_are_refused_not_panicked_on() {
        let o = records(50_000);
        let mut r = o.clone();
        r[1234] = 1;
        r.extend_from_slice(b"tail");
        let p = make(&o, &r).unwrap();
        assert_eq!(apply(&o, b"nope"), Err(Error::NotAPatch));
        let mut v = p.clone();
        v[8] = 3;
        assert_eq!(apply(&o, &v), Err(Error::Version(3)));
        let mut big = p.clone();
        big[20..28].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(matches!(apply(&o, &big), Err(Error::TooLarge(_))));
        // (every cut, and every byte flipped: an error or, where the flip is in no byte read, the same result)
        for n in 0..p.len() {
            assert!(apply(&o, &p[..n]).is_err(), "cut at {n}");
        }
        for i in 0..p.len() {
            for bit in [0x01, 0x80] {
                let mut d = p.clone();
                d[i] ^= bit;
                if let Ok(out) = apply(&o, &d) {
                    assert_eq!(out, r, "flip at {i}");
                }
            }
        }
        // (random bytes behind a good head)
        for seed in 0..200 {
            let mut d = p[..HEAD].to_vec();
            let body = noise((seed as usize * 37) % 600, seed + 11);
            d[92..100].copy_from_slice(&(body.len() as u64).to_le_bytes());
            d.extend_from_slice(&body);
            assert!(apply(&o, &d).is_err());
            assert!(apply(&o, &noise(seed as usize * 13, seed)).is_err());
        }
    }

    #[test]
    fn crafted_bodies_are_refused() {
        let o = noise(1000, 5);
        // (a body of ops given by hand under a head that names `result`)
        let craft = |body: &[u8], result: &[u8]| {
            let frame = ruzstd::encoding::compress_to_vec(body, ruzstd::encoding::CompressionLevel::Fastest);
            let h = Head {
                version: VERSION,
                sources: vec![source(Kind::Game, "", &o)],
                result_len: result.len() as u64,
                result_sha: sha256(result),
                body_len: frame.len() as u64,
            };
            let mut p = Vec::new();
            h.write(&mut p);
            p.extend_from_slice(&frame);
            apply(&o, &p)
        };
        let ops = |v: &[u64]| {
            let mut ops = Vec::new();
            for &x in v {
                varint(&mut ops, x);
            }
            let mut b = Vec::new();
            varint(&mut b, ops.len() as u64);
            b.extend_from_slice(&ops);
            b
        };
        // (a copy past the original's end, before its start, an op of nothing, an add with no bytes)
        assert!(craft(&ops(&[0, 10, zigzag(995)]), &[0; 10]).is_err());
        assert!(craft(&ops(&[0, 10, zigzag(-1)]), &[0; 10]).is_err());
        assert!(craft(&ops(&[0, 0]), &[]).is_err());
        assert!(craft(&ops(&[5, 0]), &[0; 5]).is_err());
        // (a good one, to show the crafting is right)
        assert_eq!(craft(&ops(&[0, 10, zigzag(990)]), &o[990..]).unwrap(), &o[990..]);
        // (a body far larger than the result needs: a zstd bomb)
        let mut bomb = ops(&[1, 0]);
        bomb.extend(std::iter::repeat_n(7u8, 1 << 20));
        assert!(craft(&bomb, &[7]).is_err());
        // (ops longer than the result can need are refused before they are read)
        let mut long = Vec::new();
        varint(&mut long, 1 << 20);
        assert!(craft(&long, &[7]).is_err());
    }

    #[test]
    fn a_large_window_and_bytes_after_the_frame_are_refused() {
        let o = noise(5000, 2);
        let mut r = o.clone();
        r[7] ^= 1;
        let p = make(&o, &r).unwrap();
        assert!(frame_window(&p[HEAD..]).unwrap() <= WINDOW_MAX);
        // (a window descriptor of 1 GiB)
        let mut big = p.clone();
        assert_eq!(big[HEAD + 4] & 0x20, 0, "not single segment");
        big[HEAD + 5] = 20 << 3;
        assert!(matches!(apply(&o, &big), Err(Error::Corrupt(_))));
        // (a byte after the frame, the head's length made to fit)
        let mut trailing = p.clone();
        trailing.push(0);
        let n = (trailing.len() - HEAD) as u64;
        trailing[92..100].copy_from_slice(&n.to_le_bytes());
        assert_eq!(apply(&o, &trailing), Err(Error::Corrupt("bytes after its body's zstd frame")));
    }

    fn game<'a>(path: &'a str, data: &'a [u8]) -> Given<'a> {
        Given { kind: Kind::Game, path, data }
    }

    fn mine<'a>(path: &'a str, data: &'a [u8]) -> Given<'a> {
        Given { kind: Kind::Mine, path, data }
    }

    fn round_from(given: &[Given<'_>], result: &[u8]) -> Vec<u8> {
        let p = make_from(given, result).unwrap();
        let data: Vec<&[u8]> = given.iter().map(|g| g.data).collect();
        assert_eq!(apply_from(&data, &p).unwrap(), result);
        p
    }

    /// Every copy of a patch: where from, and how much.
    fn copies(patch: &[u8]) -> Vec<(u64, u64)> {
        let (_, at) = head_body(patch).unwrap();
        let mut body = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(&patch[at..]).unwrap().read_to_end(&mut body).unwrap();
        let mut r = Reader { data: &body, at: 0 };
        let end = r.varint().unwrap() as usize;
        let end = end + r.at;
        let (mut out, mut last) = (Vec::new(), 0i64);
        while r.at < end {
            let (_, copy) = (r.varint().unwrap(), r.varint().unwrap());
            if copy > 0 {
                let from = last + unzigzag(r.varint().unwrap());
                out.push((from as u64, copy));
                last = from + copy as i64;
            }
        }
        out
    }

    #[test]
    fn a_file_put_together_from_several_is_copied_from_each() {
        let (a, b, c) = (noise(40_000, 1), noise(30_001, 2), noise(20_000, 3));
        let mut want = a[..25_000].to_vec();
        want.extend_from_slice(b"a few bytes of the mod's own");
        want.extend_from_slice(&b[3_000..29_000]);
        want.extend_from_slice(&c);
        want.extend_from_slice(&a[30_000..]);
        let all = [game("Model/A.bfres.zs", &a), mine("Model/B.bin", &b), game("Model/C.bin", &c)];
        let p = round_from(&all, &want);
        assert!(p.len() < HEAD_SOURCES + 3 * (SOURCE + 16) + 100, "{} bytes", p.len());
        // (the same made of the first alone holds the others' bytes)
        assert!(make(&a, &want).unwrap().len() > 10 * p.len());
        let h = head(&p).unwrap();
        assert!(h.names_sources() && h.makes(&want));
        assert_eq!(
            h.sources.iter().map(|s| (s.kind, s.path.as_str(), s.len)).collect::<Vec<_>>(),
            [
                (Kind::Game, "Model/A.bfres.zs", 40_000),
                (Kind::Mine, "Model/B.bin", 30_001),
                (Kind::Game, "Model/C.bin", 20_000)
            ]
        );
        // (one source, none of whose bytes are the result's; empty files; a result of nothing)
        round_from(&[mine("a", &a)], &noise(500, 8));
        round_from(&[game("a", &[]), game("b", &b), game("c", &[])], &b);
        round_from(&[game("a", &[])], &[]);
        round_from(&all, &[]);
    }

    #[test]
    fn no_copy_runs_from_one_source_into_the_next() {
        // (the sources laid end to end hold the whole result, in one run over every border)
        let whole = noise(4_000, 4);
        for cut in [5, 16, 700, 1_999, 2_000, 3_990] {
            let (a, b) = whole.split_at(cut);
            let p = round_from(&[game("a", a), game("b", b)], &whole);
            let c = copies(&p);
            assert!(c.iter().all(|&(from, n)| (from + n) as usize <= cut || from as usize >= cut), "{cut}: {c:?}");
            assert!(c.iter().all(|&(_, n)| n >= BLOCK as u64), "{cut}: {c:?}");
        }
        // (many small sources: still within what a reader takes, with no source's bytes added)
        let parts: Vec<&[u8]> = whole[..1_600].chunks(100).collect();
        let names: Vec<String> = (0..parts.len()).map(|i| format!("p{i}")).collect();
        let given: Vec<Given<'_>> = names.iter().zip(&parts).map(|(n, d)| game(n, d)).collect();
        assert!(round_from(&given, &whole[..1_600]).len() < HEAD_SOURCES + 16 * (SOURCE + 3) + 120);
    }

    #[test]
    fn a_source_that_is_another_file_is_named() {
        let (a, b) = (noise(5_000, 1), noise(5_000, 2));
        let want = [&a[..2_000], &b[..2_000]].concat();
        let p = make_from(&[game("Model/A.bin", &a), mine("Model/B.bin", &b)], &want).unwrap();
        let mut other = b.clone();
        other[4_999] ^= 1;
        let e = apply_from(&[&a, &other], &p).unwrap_err();
        assert!(matches!(&e, Error::OtherSource { at: 2, what, .. } if what == "this mod's Model/B.bin"), "{e}");
        assert!(e.to_string().starts_with("its source 2, this mod's Model/B.bin, is another version"), "{e}");
        let e = apply_from(&[&b, &b], &p).unwrap_err();
        assert!(e.to_string().contains("its source 1, the game's Model/A.bin"), "{e}");
        // (too few files, too many, and files of other lengths given to the part that takes them as checked)
        assert!(apply_from(&[&a], &p).is_err());
        assert!(apply_from(&[&a, &b, &b], &p).is_err());
        assert!(apply(&a, &p).is_err());
        assert!(rebuild(&[&a, &b[1..]], &p).is_err());
        assert!(rebuild(&[&b, &a], &p).is_err(), "the result is checked still");
    }

    /// A version 2 patch of `sources` as given, however wrong, with `body` behind it.
    fn crafted(sources: Vec<Source>, result: &[u8], body: &[u8]) -> Vec<u8> {
        let frame = ruzstd::encoding::compress_to_vec(body, ruzstd::encoding::CompressionLevel::Fastest);
        let h = Head {
            version: VERSION_SOURCES,
            sources,
            result_len: result.len() as u64,
            result_sha: sha256(result),
            body_len: frame.len() as u64,
        };
        let mut p = Vec::new();
        h.write(&mut p);
        p.extend_from_slice(&frame);
        p
    }

    /// A body whose ops are the numbers `v`, adding nothing.
    fn ops_of(v: &[u64]) -> Vec<u8> {
        let mut ops = Vec::new();
        for &x in v {
            varint(&mut ops, x);
        }
        let mut b = Vec::new();
        varint(&mut b, ops.len() as u64);
        b.extend_from_slice(&ops);
        b
    }

    #[test]
    fn crafted_sources_are_refused() {
        let (a, b) = (noise(100, 1), noise(100, 2));
        let two = || vec![source(Kind::Game, "A", &a), source(Kind::Game, "B", &b)];
        let joined = [&a[..], &b[..]].concat();
        // (a copy over the border, and the two beside it that are right)
        let over = crafted(two(), &joined[90..110], &ops_of(&[0, 20, zigzag(90)]));
        let e = apply_from(&[&a, &b], &over).unwrap_err();
        assert_eq!(e, Error::Corrupt("a copy that runs from one source into the next"));
        let beside = crafted(two(), &joined[90..110], &ops_of(&[0, 10, zigzag(90), 0, 10, 0]));
        assert_eq!(apply_from(&[&a, &b], &beside).unwrap(), &joined[90..110]);
        let past = crafted(two(), &[0; 20], &ops_of(&[0, 20, zigzag(190)]));
        assert!(apply_from(&[&a, &b], &past).is_err());

        let bad = |s: Vec<Source>| head(&crafted(s, &[], &ops_of(&[]))).unwrap_err();
        assert!(matches!(bad(Vec::new()), Error::Corrupt(_)));
        assert!(matches!(bad((0..17).map(|i| source(Kind::Game, &format!("p{i}"), &a)).collect()), Error::Corrupt(_)));
        assert_eq!(
            bad(vec![source(Kind::Game, "Model/A", &a), source(Kind::Game, "model/a", &b)]),
            Error::Corrupt("a source named twice")
        );
        // (the game's file and the mod's of one path are two)
        assert!(head(&crafted(vec![source(Kind::Game, "A", &a), source(Kind::Mine, "A", &b)], &[], &[0])).is_ok());
        for path in ["", "/a", "a/../b", "a//b", "a\\b", "c:/a", "a.lspatch", &"x".repeat(300)] {
            assert!(matches!(bad(vec![source(Kind::Game, path, &a)]), Error::Corrupt(_)), "{path}");
        }
        // (lengths that are too much together, and that would run over)
        let long = |n: u64, path: &str| Source { len: n, ..source(Kind::Game, path, &a) };
        let half = RESULT_MAX as u64 / 2 + 1;
        assert!(matches!(bad(vec![long(half, "A"), long(half, "B")]), Error::TooLarge(_)));
        assert!(matches!(bad(vec![long(u64::MAX, "A"), long(2, "B")]), Error::TooLarge(_)));

        // (a kind to come, the second byte, the sources' length)
        let good = crafted(two(), &[], &[0]);
        assert!(head(&good).is_ok());
        let with = |at: usize, v: u8| {
            let mut p = good.clone();
            p[at] = v;
            head(&p).unwrap_err()
        };
        assert_eq!(with(HEAD_SOURCES, 2), Error::SourceKind { at: 1, kind: 2 });
        assert!(with(HEAD_SOURCES, 2).to_string().ends_with("update Longshot"));
        assert!(matches!(with(HEAD_SOURCES + 1, 1), Error::Corrupt(_)));
        assert!(matches!(with(60, 1), Error::Corrupt(_)));
        // (and none of the writer's: it refuses the same)
        assert!(make_from(&[], &a).is_err());
        assert!(make_from(&[game("A", &a), game("a", &b)], &a).is_err());
        assert!(make_from(&[game("../A", &a)], &a).is_err());
        assert!(make_from(&vec![game("A", &a); 17], &a).is_err());
    }

    #[test]
    fn damaged_patches_of_several_sources_are_refused_not_panicked_on() {
        let (a, b) = (records(3_000), noise(2_000, 6));
        let mut want = a[100..2_000].to_vec();
        want.extend_from_slice(b"added");
        want.extend_from_slice(&b[..1_500]);
        let p = make_from(&[game("Data/A.bin", &a), mine("Data/B.bin", &b)], &want).unwrap();
        for n in 0..p.len() {
            assert!(apply_from(&[&a, &b], &p[..n]).is_err(), "cut at {n}");
        }
        let names = HEAD_SOURCES..HEAD_SOURCES + 2 * (SOURCE + 10);
        for i in 0..p.len() {
            for bit in [0x01, 0x80] {
                let mut d = p.clone();
                d[i] ^= bit;
                if let Ok(out) = apply_from(&[&a, &b], &d) {
                    // (a source's kind or path says where to find it: which bytes it is, its hash says)
                    assert!(out == want || names.contains(&i), "flip at {i}");
                    assert_eq!(out, want, "flip at {i}");
                }
            }
        }
    }

    /// Sizes and times of a 50 MiB file: a local edit, then a file mostly new. Printed (`--nocapture`); the bounds are
    /// loose, for a debug build on a slow PC, and the release numbers are what the docs quote.
    #[test]
    fn sizes_and_speed() {
        let n = if cfg!(debug_assertions) { 8 << 20 } else { 50 << 20 };
        let o = records(n);
        let mut r = o.clone();
        for at in [n / 7, n / 3, n / 2 + 5, n - 100] {
            r[at] ^= 0x55;
        }
        r.splice(n / 4..n / 4, b"inserted".iter().copied());
        let t = std::time::Instant::now();
        let p = make(&o, &r).unwrap();
        let made = t.elapsed();
        let t = std::time::Instant::now();
        assert_eq!(apply(&o, &p).unwrap(), r);
        let applied = t.elapsed();
        eprintln!("{} MiB, local edits: patch {} bytes, make {made:?}, apply {applied:?}", n >> 20, p.len());
        assert!(p.len() < HEAD + 200);
        let fresh = noise(n, 77);
        let t = std::time::Instant::now();
        let p = make(&o, &fresh).unwrap();
        let made = t.elapsed();
        let t = std::time::Instant::now();
        assert_eq!(apply(&o, &p).unwrap(), fresh);
        eprintln!("{} MiB, all new: patch {} bytes, make {made:?}, apply {:?}", n >> 20, p.len(), t.elapsed());
        if !cfg!(debug_assertions) {
            // (about 2 to 5 s on a PC by itself, 10.6 s on a CI machine running other jobs: 30 s still catches a search
            // gone quadratic)
            assert!(made.as_secs_f64() < 30.0);
        }
    }

    /// The test vectors other implementations check themselves against (docs/modding/lspatch.md#test-vectors): made-up
    /// files, the patches this code makes of them, and patches every reader must refuse, in hex.
    const VECTORS: &str = "vectors/lspatch.json";

    fn hexed(b: &[u8]) -> serde_json::Value {
        hex(b).into()
    }

    fn vectors() -> serde_json::Value {
        let small: Vec<u8> = (0u8..=255).cycle().take(1000).collect();
        let mut edited = small.clone();
        edited[100..104].copy_from_slice(b"EDIT");
        edited.splice(600..600, b"new".iter().copied());
        edited.truncate(900);
        let good: Vec<(&str, Vec<u8>, Vec<u8>)> = vec![
            ("the same file", small.clone(), small.clone()),
            ("an edit, an insertion and a cut", small.clone(), edited.clone()),
            ("from nothing", Vec::new(), b"all of it added".to_vec()),
            ("to nothing", small.clone(), Vec::new()),
            ("a short file", b"hello".to_vec(), b"jello".to_vec()),
        ];
        let good: Vec<serde_json::Value> = good
            .iter()
            .map(|(name, o, r)| {
                let p = make(o, r).unwrap();
                serde_json::json!({"name": name, "original": hexed(o), "result": hexed(r), "patch": hexed(&p)})
            })
            .collect();
        let p = make(&small, &edited).unwrap();
        let mut other = small.clone();
        other[0] = 1;
        let mut version = p.clone();
        version[8] = 3;
        let mut trailing = p.clone();
        trailing.push(0);
        let n = (trailing.len() - HEAD) as u64;
        trailing[92..100].copy_from_slice(&n.to_le_bytes());
        let mut flipped_sha = p.clone();
        flipped_sha[60] ^= 1;
        let bad: Vec<(&str, Vec<u8>, Vec<u8>, &str)> = vec![
            ("another original", other, p.clone(), "other_original"),
            ("not a patch", small.clone(), b"PATCH not this".to_vec(), "not_a_patch"),
            ("a version this reader does not know", small.clone(), version, "version"),
            ("cut short", small.clone(), p[..p.len() - 1].to_vec(), "corrupt"),
            ("the result's hash is not the result's", small.clone(), flipped_sha, "corrupt"),
            ("a byte after the body's zstd frame", small.clone(), trailing, "corrupt"),
        ];
        let bad: Vec<serde_json::Value> = bad
            .iter()
            .map(|(name, o, p, e)| serde_json::json!({"name": name, "original": hexed(o), "patch": hexed(p), "error": e}))
            .collect();
        let (good_from, bad_from) = vectors_of_sources(&small, &edited);
        serde_json::json!({
            "source": "game/crates/content/src/binpatch.rs (the_vectors_are_current); LONGSHOT_WRITE_VECTORS=1 \
                cargo test -p content the_vectors writes this file again",
            "format": VERSION,
            "apply": good,
            "refuse": bad,
            "format_sources": VERSION_SOURCES,
            "apply_sources": good_from,
            "refuse_sources": bad_from,
        })
    }

    /// The vectors of version 2: each patch with its sources, in the head's order.
    fn vectors_of_sources(small: &[u8], edited: &[u8]) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
        let other: Vec<u8> = (0u16..600).map(|i| (i * 7 % 251) as u8).collect();
        let both = [&small[..300], b"between", &other[100..]].concat();
        let sources = |given: &[Given<'_>]| -> Vec<serde_json::Value> {
            let kind = |k| if k == Kind::Game { "game" } else { "mine" };
            given
                .iter()
                .map(|g| serde_json::json!({"kind": kind(g.kind), "path": g.path, "data": hexed(g.data)}))
                .collect()
        };
        let two = [game("Data/Small.bin", small), mine("Data/Other.bin.zs", &other)];
        let one = [mine("Data/Edited.bin", edited)];
        let good: Vec<(&str, &[Given<'_>], &[u8])> = vec![
            ("two files put together", &two, &both),
            ("a file another patch of the mod made", &one, &edited[50..]),
            ("neither file is used", &two, b"its own"),
        ];
        let good = good
            .iter()
            .map(|(name, g, r)| {
                let p = make_from(g, r).unwrap();
                serde_json::json!({"name": name, "sources": sources(g), "result": hexed(r), "patch": hexed(&p)})
            })
            .collect();
        let p = make_from(&two, &both).unwrap();
        let mut kind = p.clone();
        kind[HEAD_SOURCES] = 2;
        let named: Vec<Source> = two.iter().map(|g| source(g.kind, g.path, g.data)).collect();
        let joined = [small, &other[..]].concat();
        let twice = vec![named[0].clone(), Source { path: "data/small.bin".into(), ..named[0].clone() }];
        let outside = vec![Source { path: "Data/../Small.bin".into(), ..named[0].clone() }];
        let over = vec![Source { len: u64::MAX, ..named[0].clone() }, named[1].clone()];
        let swapped = [game("Data/Small.bin", &other), mine("Data/Other.bin.zs", small)];
        let bad: Vec<(&str, &[Given<'_>], Vec<u8>, &str)> = vec![
            ("the sources in another order", &swapped, p.clone(), "other_source"),
            ("a kind of source this reader does not know", &two, kind, "source_kind"),
            (
                "a copy that runs from one source into the next",
                &two,
                crafted(named, &joined[990..1010], &ops_of(&[0, 20, zigzag(990)])),
                "corrupt",
            ),
            ("no source", &[], crafted(Vec::new(), &[], &ops_of(&[])), "corrupt"),
            ("one source named twice, in another case", &two, crafted(twice, &[], &ops_of(&[])), "corrupt"),
            ("a path out of the RomFS", &two[..1], crafted(outside, &[], &ops_of(&[])), "corrupt"),
            ("lengths that run over", &two, crafted(over, &[], &ops_of(&[])), "too_large"),
            ("cut short", &two, p[..p.len() - 1].to_vec(), "corrupt"),
        ];
        let bad = bad
            .iter()
            .map(|(name, g, p, e)| {
                serde_json::json!({"name": name, "sources": sources(g), "patch": hexed(p), "error": e})
            })
            .collect();
        (good, bad)
    }

    #[test]
    fn the_vectors_are_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(VECTORS);
        let want = vectors();
        if std::env::var_os("LONGSHOT_WRITE_VECTORS").is_some_and(|v| v == "1") {
            let mut text = serde_json::to_string_pretty(&want).unwrap();
            text.push('\n');
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            return;
        }
        let have: serde_json::Value =
            std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::Value::Null);
        assert!(
            have == want,
            "game/crates/content/{VECTORS} is stale: LONGSHOT_WRITE_VECTORS=1 cargo test -p content the_vectors"
        );
        // (and the file read back as another implementation would: each patch applies, each bad one is refused)
        let unhex = |v: &serde_json::Value| -> Vec<u8> {
            let s = v.as_str().unwrap();
            (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
        };
        for c in have["apply"].as_array().unwrap() {
            assert_eq!(
                apply(&unhex(&c["original"]), &unhex(&c["patch"])).unwrap(),
                unhex(&c["result"]),
                "{}",
                c["name"]
            );
        }
        let data = |c: &serde_json::Value| -> Vec<Vec<u8>> {
            c["sources"].as_array().unwrap().iter().map(|s| unhex(&s["data"])).collect()
        };
        for c in have["apply_sources"].as_array().unwrap() {
            let (d, p) = (data(c), unhex(&c["patch"]));
            let d: Vec<&[u8]> = d.iter().map(Vec::as_slice).collect();
            assert_eq!(apply_from(&d, &p).unwrap(), unhex(&c["result"]), "{}", c["name"]);
        }
        let refused = have["refuse"].as_array().unwrap().iter().map(|c| (c, vec![unhex(&c["original"])]));
        let refused_from = have["refuse_sources"].as_array().unwrap().iter().map(|c| (c, data(c)));
        for (c, d) in refused.chain(refused_from) {
            let d: Vec<&[u8]> = d.iter().map(Vec::as_slice).collect();
            let e = apply_from(&d, &unhex(&c["patch"])).unwrap_err();
            let kind = match e {
                Error::NotAPatch => "not_a_patch",
                Error::Version(_) => "version",
                Error::SourceKind { .. } => "source_kind",
                Error::OtherOriginal { .. } => "other_original",
                Error::OtherSource { .. } => "other_source",
                Error::TooLarge(_) => "too_large",
                Error::Corrupt(_) => "corrupt",
                Error::Given(_) => "given",
            };
            assert_eq!(kind, c["error"], "{}", c["name"]);
        }
    }
}
