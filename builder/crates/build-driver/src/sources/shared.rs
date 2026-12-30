//! What a release's pack takes from the program it is appended to instead of holding it again. The builder is linked
//! with the built-in mods' files and the menu's fonts in it (the `api` and `game-ui` crates' `include_bytes!`), and the
//! tree, the prebuilt runtime and the game's Rust library each hold the same files: the writer
//! ([`Blocks::find`], given the program: `release sources --program`) leaves each such file of at least [`LEAST`] bytes
//! out of the pack, wherever it is whole in a member's file, and names it by its SHA-256.
//!
//! ```text
//! a member with such a file starts with MAGIC in place of the format's own (sources.rs), and that file's mode has
//! SHARED set: its size and SHA-256 are the whole file's, and its bytes are pieces, until they make its size:
//!              u64 length (LE), that many bytes; then, unless the file ends there, a block: u64 its length, 32 bytes
//!              its SHA-256
//! the pack's member TABLE says where in the program each block is, one file ("blocks") of: 32 bytes SHA-256, u64 offset
//!              in the program, u64 length (LE), for each
//! ```
//!
//! The members name a block by what it is, not where it is, so a program whose bytes moved changes the table alone and
//! the members stay the last release's. Every block's SHA-256 is checked as it is read, then the file's.

use super::{Body, Entry, Member, RSYNCABLE_MEMBERS, Result, bad, group, hex, le_u64, read_exact};
use memchr::memmem;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;

/// The first bytes of a member that names blocks (in place of the format's own magic).
pub const MAGIC: &[u8; 8] = b"LSSRC02\n";
/// Added to a file's mode in such a member: its bytes are pieces.
pub const SHARED: u8 = 4;
/// The member that says where the blocks are in the program.
pub const TABLE: &str = "program/shared";
/// The smallest file taken from the program: a smaller one costs the pack about what naming it does, compressed.
pub const LEAST: usize = 64 << 10;
/// The top-level files' member, which holds all of its own: the pack's version is read from it alone (`carried_release`).
const PLAIN: &str = "tree/files";
/// The table's bytes for one block.
const ROW: usize = 48;

type Sha = [u8; 32];

fn sha(b: &[u8]) -> Sha {
    Sha256::digest(b).into()
}

/// The writer's side: the tree's files the program holds whole.
#[derive(Default)]
pub struct Blocks<'p> {
    /// By SHA-256: where in the program, and the bytes there.
    at: BTreeMap<Sha, (usize, &'p [u8])>,
}

/// A piece of a file: its own bytes, or a block's.
#[derive(Debug, PartialEq, Eq)]
enum Piece<'a> {
    Own(&'a [u8]),
    Block(Sha, usize),
}

impl<'p> Blocks<'p> {
    /// Each of `tree`'s files of at least [`LEAST`] bytes that is whole in `program`, but [`PLAIN`]'s and the
    /// files that hold others ([`RSYNCABLE_MEMBERS`]).
    pub fn find(program: &'p [u8], tree: &[Entry]) -> std::result::Result<Self, String> {
        let mut at = BTreeMap::new();
        for e in tree {
            let member = group(&e.path);
            if e.mode == 2 || member == PLAIN || RSYNCABLE_MEMBERS.contains(&member.as_str()) {
                continue;
            }
            // (its size first: most of the tree's thousands of files are small, and are not read here)
            let size = match &e.body {
                Body::Bytes(b) => b.len() as u64,
                Body::File(p) => std::fs::metadata(p).map_err(|err| format!("{}: {err}", p.display()))?.len(),
            };
            if size < LEAST as u64 {
                continue;
            }
            let data = e.body.read()?;
            if let Some(i) = memmem::find(program, &data) {
                at.insert(sha(&data), (i, &program[i..i + data.len()]));
            }
        }
        Ok(Self { at })
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// How many, and their bytes.
    pub fn count(&self) -> (usize, u64) {
        (self.at.len(), self.at.values().map(|(_, b)| b.len() as u64).sum())
    }

    /// `data`, a file of the member `member`, as pieces, its own bytes (which may be none) before each block; `None` when it holds no block. A file that holds others is
    /// searched for every block, any other compared whole.
    fn pieces<'a>(&self, member: &str, data: &'a [u8]) -> Option<Vec<Piece<'a>>> {
        if self.is_empty() || member == PLAIN || data.len() < LEAST {
            return None;
        }
        if !RSYNCABLE_MEMBERS.contains(&member) {
            let s = sha(data);
            return self.at.contains_key(&s).then(|| vec![Piece::Own(&[]), Piece::Block(s, data.len())]);
        }
        let mut found: Vec<(usize, usize, Sha)> = Vec::new();
        for (s, (_, block)) in &self.at {
            found.extend(memmem::find_iter(data, block).map(|i| (i, block.len(), *s)));
        }
        // (in order, the longest first of those that start together; one that starts inside another is passed over)
        found.sort_by_key(|&(i, len, _)| (i, usize::MAX - len));
        let (mut out, mut from) = (Vec::new(), 0);
        for (i, len, s) in found {
            if i < from {
                continue;
            }
            out.push(Piece::Own(&data[from..i]));
            out.push(Piece::Block(s, len));
            from = i + len;
        }
        if out.is_empty() {
            return None;
        }
        // (the reader stops at the file's size: no last piece of no bytes)
        if from < data.len() {
            out.push(Piece::Own(&data[from..]));
        }
        Some(out)
    }

    /// `data` as the pack holds it in `member`; `None` when that is its bytes as they are.
    pub(super) fn encode(&self, member: &str, data: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for p in self.pieces(member, data)? {
            match p {
                Piece::Own(b) => {
                    out.extend((b.len() as u64).to_le_bytes());
                    out.extend(b);
                }
                Piece::Block(s, len) => {
                    out.extend((len as u64).to_le_bytes());
                    out.extend(s);
                }
            }
        }
        Some(out)
    }

    /// The table's file, for the member [`TABLE`].
    pub(super) fn table(&self) -> Entry {
        let mut out = Vec::with_capacity(self.at.len() * ROW);
        for (s, (at, b)) in &self.at {
            out.extend(s);
            out.extend((*at as u64).to_le_bytes());
            out.extend((b.len() as u64).to_le_bytes());
        }
        Entry { path: "blocks".into(), mode: 0, body: Body::Bytes(out) }
    }
}

/// The reader's side: a pack's blocks, in the program it is appended to.
#[derive(Default)]
pub(super) struct Shared<'a> {
    at: BTreeMap<Sha, &'a [u8]>,
}

impl<'a> Shared<'a> {
    /// The blocks the table of the pack with members `all` names in `program` (none: a pack with no table). A table
    /// that names bytes the program has not is refused.
    pub fn read(all: &[Member<'_>], program: &'a [u8]) -> Result<Self> {
        let Some(m) = all.iter().find(|m| m.name == TABLE) else { return Ok(Self::default()) };
        let wrong = |e: &str| bad(format!("{TABLE}: {e}"));
        if hex(&Sha256::digest(m.bytes)) != m.sha {
            return Err(wrong("damaged"));
        }
        let mut z = super::frame(m.bytes).map_err(|e| wrong(&e))?;
        // (its one file's head: the magic, the name's length and the name, the mode, the size, the SHA-256)
        let head = read_exact(&mut z, 8 + 2 + "blocks".len() + 1)?;
        let size = usize::try_from(le_u64(&read_exact(&mut z, 8)?)).ok().filter(|n| n % ROW == 0 && *n <= 1 << 20);
        let want = read_exact(&mut z, 32)?;
        let rows = read_exact(&mut z, size.ok_or_else(|| wrong("not a table of this format"))?)?;
        if head != *b"LSSRC01\n\x06\0blocks\0" || sha(&rows)[..] != want[..] {
            return Err(wrong("not a table of this format"));
        }
        let mut at = BTreeMap::new();
        for row in rows.as_chunks::<ROW>().0 {
            let (from, len) = (le_u64(&row[32..40]) as usize, le_u64(&row[40..]) as usize);
            let bytes = from.checked_add(len).and_then(|to| program.get(from..to));
            let bytes = bytes.ok_or_else(|| wrong("it names bytes the program has not"))?;
            let mut s = [0; 32];
            s.copy_from_slice(&row[..32]);
            at.insert(s, bytes);
        }
        Ok(Self { at })
    }

    /// The block of SHA-256 `s`, checked.
    fn block(&self, s: &[u8]) -> Result<&'a [u8]> {
        let b = <Sha>::try_from(s).ok().and_then(|s| self.at.get(&s).copied());
        let b = b.ok_or_else(|| bad("a block its table does not name"))?;
        if sha(b)[..] != *s {
            return Err(bad("the program does not hold what its table says: the download is damaged"));
        }
        Ok(b)
    }

    /// Every block checked: the pack is this program's.
    pub fn check(&self) -> Result<()> {
        self.at.keys().try_for_each(|s| self.block(s).map(|_| ()))
    }
}

/// The next piece of a file whose bytes are pieces, `left` of them to come: its own bytes' length (they follow in `z`).
pub(super) fn own_length(z: &mut impl Read, left: u64) -> Result<u64> {
    let n = le_u64(&read_exact(z, 8)?);
    if n > left { Err(bad("a piece longer than its file")) } else { Ok(n) }
}

/// The block that follows a piece's own bytes, `left` bytes of the file to come: its length and SHA-256.
pub(super) fn block_named(z: &mut impl Read, left: u64) -> Result<(u64, Vec<u8>)> {
    let n = le_u64(&read_exact(z, 8)?);
    // (none is empty: a file of pieces always ends)
    if n == 0 || n > left {
        return Err(bad("a block that does not fit its file"));
    }
    Ok((n, read_exact(z, 32)?))
}

/// The bytes of the block `named` ([`block_named`]) in `shared`.
pub(super) fn block_bytes<'a>(shared: &Shared<'a>, named: &(u64, Vec<u8>)) -> Result<&'a [u8]> {
    let b = shared.block(&named.1)?;
    if b.len() as u64 != named.0 { Err(bad("a block of another length than its table's")) } else { Ok(b) }
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
