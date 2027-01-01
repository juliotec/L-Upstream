//! The archives other engines than Nintendo's keep a game's files in, for the shader programs in them ([`crate::named`]). Each
//! is read from its start to its end, a piece at a time: they are up to 16 GB, and a hard disk reads them that way at its best.
//!
//! - **An LZ4 zip**: a zip64 of stored entries. One whose sizes differ is LZ4 blocks, each
//!   {u32 bytes, block}, a block's matches reaching into the 64 KB before it.
//! - **IDRK entries**, one after the other, from wherever the next magic is:
//!   "IDRK0000", u64 the entry's bytes, u64 those stored (its last ones), u64 those unpacked, u32, u32 the file's name hashed,
//!   u32 its type's, u32 how it is packed. 0x400000: zlib streams, each after {u16 bytes, 8 more}, up to one of no bytes. 0: as
//!   it is. The layout is as the public notes on the format tell it; the code is our own.
//! - **LINKDATA**: an index of 32 bytes a file {u64 place, u64 bytes, u64 bytes stored, u64 1 when packed}. A
//!   packed one is {u32 the most a part unpacks to, u32 parts, u32 bytes, u32 bytes of each part}, then the parts, each from
//!   the next 128 bytes on: {u32 bytes, a zlib stream}, or as it is where that is no shorter.
//!
//! What a file holds is not trusted: every size is checked, and nothing unpacks to more than [`MOST`].

use crate::census::{Got, Short, u16_at, u32_at, u64_at};
use crate::romfs::Romfs;
use build_core::{Error, Result};
use std::io::Read;

/// The largest file of an archive looked into, packed or not (the largest that holds programs is 19 MB).
pub const MOST: usize = 256 << 20;
/// What is read at once.
const WINDOW: usize = 8 << 20;

/// How a file of an archive is packed, and to how many bytes it unpacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packing {
    /// As it is.
    None,
    /// LZ4 blocks.
    Lz4(usize),
    /// IDRK's zlib streams.
    Idrk(usize),
    /// LINKDATA's parts.
    Linkdata(usize),
}

/// A file of an archive, as it is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    /// How.
    pub packing: Packing,
    /// Its bytes.
    pub bytes: Vec<u8>,
}

/// Takes each file of an archive. False: no more are wanted.
pub type Take<'a> = dyn FnMut(Packed) -> bool + 'a;

/// A file read in order.
struct Reader<'a> {
    romfs: &'a dyn Romfs,
    rel: &'a str,
    size: u64,
    /// Bytes of it, and where they are from (all of them, where it is not read in pieces).
    held: Vec<u8>,
    at: u64,
}

impl<'a> Reader<'a> {
    fn open(romfs: &'a dyn Romfs, rel: &'a str) -> Result<Reader<'a>> {
        let held = if romfs.in_pieces(rel) { Vec::new() } else { romfs.read(rel)? };
        let size = if held.is_empty() { romfs.size(rel)? } else { held.len() as u64 };
        Ok(Reader { romfs, rel, size, held, at: 0 })
    }

    /// `len` bytes from `at`.
    fn get(&mut self, at: u64, len: usize) -> Result<&[u8]> {
        let end = at.checked_add(len as u64).filter(|&e| e <= self.size).ok_or_else(|| self.bad("cut short"))?;
        if at < self.at || end > self.at + self.held.len() as u64 {
            // (what is held of it already is not read again)
            let from = usize::try_from(at.wrapping_sub(self.at)).unwrap_or(usize::MAX).min(self.held.len());
            self.held.drain(..from);
            self.at = at;
            let more = at + self.held.len() as u64;
            let most = usize::try_from(self.size - more).unwrap_or(usize::MAX);
            let want = (len - self.held.len()).max(WINDOW).min(most);
            self.held.extend(self.romfs.read_at(self.rel, more, want)?);
        }
        let from = (at - self.at) as usize;
        Ok(&self.held[from..from + len])
    }

    fn bad(&self, why: &str) -> Error {
        Error::format(self.rel, why)
    }
}

/// Each entry of the zip `rel`, in the order they are in it.
pub fn lz4_zip(romfs: &dyn Romfs, rel: &str, take: &mut Take<'_>) -> Result<()> {
    let mut r = Reader::open(romfs, rel)?;
    let tail_len = r.size.min(1024) as usize;
    let tail = r.get(r.size - tail_len as u64, tail_len)?;
    let end = tail.windows(4).rposition(|w| w == b"PK\x06\x06").map(|i| (u64_at(tail, i + 40), u64_at(tail, i + 48)));
    let Some((Ok(bytes), Ok(at))) = end else { return Err(r.bad("not a zip64")) };
    if bytes > MOST as u64 {
        return Err(r.bad("a directory of more than 256 MB"));
    }
    let directory = r.get(at, bytes as usize)?.to_vec();
    let mut entries = zip_entries(&directory).map_err(|Short| r.bad("its directory is cut short"))?;
    entries.sort_unstable();
    for (at, stored, size) in entries {
        if stored.max(size) > MOST as u64 {
            continue;
        }
        // (the entry's own head: 30 bytes, then a name and an extra field that need not be the directory's)
        let head = r.get(at, 30)?;
        let (Ok(name), Ok(extra)) = (u16_at(head, 26), u16_at(head, 28)) else { continue };
        let bytes = r.get(at + 30 + u64::from(name) + u64::from(extra), stored as usize)?.to_vec();
        let packing = if stored == size { Packing::None } else { Packing::Lz4(size as usize) };
        if !take(Packed { packing, bytes }) {
            break;
        }
    }
    Ok(())
}

/// A zip directory's stored entries: where, the bytes stored, the bytes unpacked.
fn zip_entries(d: &[u8]) -> Got<Vec<(u64, u64, u64)>> {
    const LARGE: u64 = 0xffff_ffff;
    let mut out = Vec::new();
    let mut at = 0;
    while d.get(at..at + 4) == Some(b"PK\x01\x02") {
        let [method, name, extra, comment] = [10, 28, 30, 32].map(|k| u16_at(d, at + k).map(usize::from));
        let mut extra_at = at + 46 + name? + 4;
        // (one over 4 GB is in the extra field, in this order)
        let mut field = |k: usize| -> Got<u64> {
            let small = u64::from(u32_at(d, at + k)?);
            if small != LARGE {
                return Ok(small);
            }
            extra_at += 8;
            u64_at(d, extra_at - 8)
        };
        let (size, stored, place) = (field(24)?, field(20)?, field(42)?);
        if method? == 0 && stored > 0 {
            out.push((place, stored, size));
        }
        at += 46 + name? + extra? + comment?;
    }
    if at == d.len() { Ok(out) } else { Err(Short) }
}

/// Each IDRK entry of `types` in the file `rel` (none in a file of another kind).
pub fn idrk(romfs: &dyn Romfs, rel: &str, types: &[u32], take: &mut Take<'_>) -> Result<()> {
    const MAGIC: &[u8] = b"IDRK0000";
    const HEAD: usize = 0x30;
    let mut r = Reader::open(romfs, rel)?;
    if r.size < HEAD as u64 || !matches!(r.get(0, 4)?, b"IDRK" | b"PDRK") {
        return Ok(());
    }
    let mut at = 0;
    while at + HEAD as u64 <= r.size {
        let head = r.get(at, HEAD)?;
        if &head[..8] != MAGIC {
            at += 1;
            continue;
        }
        let long = |k| u64_at(head, k).unwrap_or(0);
        let word = |k| u32_at(head, k).unwrap_or(0);
        let (bytes, stored, size, kind, flags) = (long(8), long(16), long(24), word(0x28), word(0x2c));
        if bytes < HEAD as u64 || stored > bytes - HEAD as u64 || bytes > r.size - at {
            return Err(r.bad("an entry of no size it can have"));
        }
        let packing = match flags & 0x50_0000 {
            0 => Some(Packing::None),
            0x40_0000 => Some(Packing::Idrk(size as usize)),
            _ => None,
        };
        if let Some(packing) = packing.filter(|_| types.contains(&kind) && stored.max(size) <= MOST as u64) {
            let data = r.get(at + bytes - stored, stored as usize)?.to_vec();
            if !take(Packed { packing, bytes: data }) {
                break;
            }
        }
        at += bytes;
    }
    Ok(())
}

/// Each file of the LINKDATA archive `rel`, whose index is `index`.
pub fn linkdata(romfs: &dyn Romfs, rel: &str, index: &str, take: &mut Take<'_>) -> Result<()> {
    let index = romfs.read(index)?;
    let mut r = Reader::open(romfs, rel)?;
    for one in index.as_chunks::<32>().0 {
        let [at, size, stored, packed] = [0, 8, 16, 24].map(|k| u64_at(one, k).unwrap_or(0));
        if stored == 0 || stored.max(size) > MOST as u64 {
            continue;
        }
        let packing = if packed == 1 { Packing::Linkdata(size as usize) } else { Packing::None };
        let bytes = r.get(at, stored as usize)?.to_vec();
        if !take(Packed { packing, bytes }) {
            break;
        }
    }
    Ok(())
}

impl Packed {
    /// The file unpacked. None: it is not packed as it says.
    pub fn unpack(self) -> Option<Vec<u8>> {
        let d = &self.bytes;
        let (size, out) = match self.packing {
            Packing::None => return Some(self.bytes),
            Packing::Lz4(size) => (size, lz4(d, size)),
            Packing::Idrk(size) => (size, idrk_streams(d)),
            Packing::Linkdata(size) => (size, linkdata_parts(d)),
        };
        out.ok().filter(|d| d.len() == size)
    }
}

fn lz4(d: &[u8], size: usize) -> Got<Vec<u8>> {
    const REACH: usize = 64 << 10;
    // (a byte of LZ4 makes 255 at most: no more is reserved for what cannot be that long)
    if size > d.len().saturating_mul(255) {
        return Err(Short);
    }
    let mut out = vec![0; size];
    let (mut at, mut made) = (0, 0);
    while made < size {
        let n = u32_at(d, at)? as usize;
        let block = d.get(at + 4..(at + 4).checked_add(n).ok_or(Short)?).ok_or(Short)?;
        let (done, rest) = out.split_at_mut(made);
        let before = &done[made.saturating_sub(REACH)..];
        let n_made = lz4_flex::block::decompress_into_with_dict(block, rest, before).map_err(|_| Short)?;
        if n_made == 0 {
            return Err(Short);
        }
        made += n_made;
        at += 4 + n;
    }
    Ok(out)
}

/// A zlib stream's bytes after `out`'s.
fn inflate(d: &[u8], out: &mut Vec<u8>) -> Got<()> {
    let left = (MOST - out.len().min(MOST)) as u64;
    let n = flate2::read::ZlibDecoder::new(d).take(left + 1).read_to_end(out).map_err(|_| Short)?;
    if n as u64 > left { Err(Short) } else { Ok(()) }
}

fn idrk_streams(d: &[u8]) -> Got<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 10 <= d.len() {
        let n = usize::from(u16_at(d, at)?);
        if n == 0 {
            break;
        }
        inflate(d.get(at + 10..at + 10 + n).ok_or(Short)?, &mut out)?;
        at += 10 + n;
    }
    Ok(out)
}

fn linkdata_parts(d: &[u8]) -> Got<Vec<u8>> {
    let (most, parts, size) = (u32_at(d, 0)? as usize, u32_at(d, 4)? as usize, u32_at(d, 8)? as usize);
    let mut out = Vec::new();
    let mut at = parts.checked_mul(4).and_then(|n| n.checked_add(12)).ok_or(Short)?;
    for i in 0..parts {
        let n = u32_at(d, 12 + 4 * i)? as usize;
        at = at.checked_next_multiple_of(128).ok_or(Short)?;
        let part = d.get(at..at.checked_add(n).ok_or(Short)?).ok_or(Short)?;
        // (one no smaller packed is there as it is)
        if n == most.min(size.saturating_sub(out.len())) {
            out.extend_from_slice(part);
        } else {
            inflate(part.get(4..).ok_or(Short)?, &mut out)?;
        }
        at += n;
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::romfs::tests::Memory;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn deflated(d: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(d).unwrap();
        z.finish().unwrap()
    }

    /// A zip64 of these files, each of more than one byte as LZ4 blocks of `part` bytes, a block after the first with the
    /// bytes before it to reach into.
    pub(crate) fn zip(files: &[&[u8]], part: usize) -> Vec<u8> {
        let (mut out, mut directory) = (b"HEAD".to_vec(), Vec::new());
        for f in files {
            let mut stored = Vec::new();
            for at in (0..f.len()).step_by(part) {
                let block = lz4_flex::block::compress_with_dict(
                    &f[at..f.len().min(at + part)],
                    &f[at.saturating_sub(65536)..at],
                );
                stored.extend_from_slice(&(block.len() as u32).to_le_bytes());
                stored.extend_from_slice(&block);
            }
            if stored.len() == f.len() || f.len() < 2 {
                stored = f.to_vec();
            }
            let at = out.len() as u64;
            let mut head = [0; 30];
            head[..4].copy_from_slice(b"PK\x03\x04");
            head[26] = 1;
            head[28] = 5; // (an extra field that is not the directory's)
            out.extend_from_slice(&head);
            out.extend_from_slice(b"nextra");
            out.extend_from_slice(&stored);
            let mut one = [0; 46];
            one[..4].copy_from_slice(b"PK\x01\x02");
            one[20..28].fill(0xff);
            one[28] = 1;
            one[30] = 28;
            one[42..46].fill(0xff);
            directory.extend_from_slice(&one);
            directory.extend_from_slice(b"n\x01\0\x18\0");
            for v in [f.len() as u64, stored.len() as u64, at] {
                directory.extend_from_slice(&v.to_le_bytes());
            }
        }
        let at = out.len() as u64;
        out.extend_from_slice(&directory);
        let mut end = [0; 56];
        end[..4].copy_from_slice(b"PK\x06\x06");
        end[40..48].copy_from_slice(&(directory.len() as u64).to_le_bytes());
        end[48..56].copy_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&end);
        out.extend_from_slice(&[0; 42]);
        out
    }

    /// An IDRK entry of `kind`, `flags` saying how it is packed.
    pub(crate) fn idrk_entry(d: &[u8], kind: u32, flags: u32) -> Vec<u8> {
        let mut stored = d.to_vec();
        if flags == 0x40_0000 {
            stored.clear();
            for part in d.chunks(0x4000) {
                let z = deflated(part);
                stored.extend_from_slice(&(z.len() as u16).to_le_bytes());
                stored.extend_from_slice(&[7; 8]);
                stored.extend_from_slice(&z);
            }
            stored.extend_from_slice(&[0; 10]);
        }
        let mut out = b"IDRK0000".to_vec();
        for v in [0x38 + stored.len(), stored.len(), d.len()] {
            out.extend_from_slice(&(v as u64).to_le_bytes());
        }
        for v in [1, 0xabcd, kind, flags, 0, 0] {
            out.extend_from_slice(&u32::to_le_bytes(v));
        }
        out.extend_from_slice(&stored);
        out
    }

    /// A LINKDATA archive of these files: its data and its index.
    pub(crate) fn link(files: &[&[u8]]) -> (Vec<u8>, Vec<u8>) {
        const MOST: usize = 4096;
        let (mut data, mut index) = (Vec::new(), Vec::new());
        for f in files {
            let parts: Vec<Vec<u8>> = f
                .chunks(MOST)
                .map(|p| {
                    let z = deflated(p);
                    let z = [&(z.len() as u32).to_le_bytes(), &z[..]].concat();
                    if z.len() < p.len() { z } else { p.to_vec() }
                })
                .collect();
            let mut one = Vec::new();
            for v in [MOST, parts.len(), f.len()].into_iter().chain(parts.iter().map(Vec::len)) {
                one.extend_from_slice(&(v as u32).to_le_bytes());
            }
            for p in &parts {
                one.resize(one.len().next_multiple_of(128), 0);
                one.extend_from_slice(p);
            }
            for v in [data.len(), f.len(), one.len(), 1] {
                index.extend_from_slice(&(v as u64).to_le_bytes());
            }
            data.extend_from_slice(&one);
        }
        (data, index)
    }

    fn files(read: impl FnOnce(&mut Take<'_>) -> Result<()>) -> Vec<Option<Vec<u8>>> {
        let mut out = Vec::new();
        read(&mut |f| {
            out.push(f.unpack());
            true
        })
        .unwrap();
        out
    }

    /// Text that packs, and bytes that do not.
    fn samples() -> [Vec<u8>; 2] {
        let text = b"what a file holds, ".repeat(9000);
        let mut h = 1u32;
        let noise = (0..9000).map(|_| {
            h = h.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (h >> 24) as u8
        });
        [text, noise.collect()]
    }

    #[test]
    fn a_zips_entries_unpack_each_block_with_the_ones_before_it() {
        let [text, noise] = samples();
        let romfs = Memory::default().with("z", zip(&[&text, b"x", &noise], 65536)).with("no", vec![0; 2000]);
        let got = files(|t| lz4_zip(&romfs, "z", t));
        assert_eq!(got, [Some(text), Some(b"x".to_vec()), Some(noise)]);
        assert!(lz4_zip(&romfs, "no", &mut |_| true).is_err());
        assert!(lz4_zip(&romfs, "gone", &mut |_| true).is_err());
    }

    #[test]
    fn idrk_entries_of_the_wanted_types_are_found_past_what_is_between_them() {
        let [text, noise] = samples();
        let mut d = b"PDRK0000\x10\0\0\0\0\0\0\0".to_vec();
        d.extend(idrk_entry(&text, 5, 0x40_0000));
        d.extend([0; 7]);
        d.extend(idrk_entry(&text, 6, 0));
        d.extend(idrk_entry(&noise, 7, 0));
        d.extend(idrk_entry(&noise, 7, 0x50_0000));
        let mut cut = d.clone();
        cut.truncate(d.len() - 1);
        let romfs = Memory::default().with("a", d).with("cut", cut).with("other", b"IDX".repeat(40));
        assert_eq!(files(|t| idrk(&romfs, "a", &[5, 7], t)), [Some(text), Some(noise)]);
        assert_eq!(files(|t| idrk(&romfs, "other", &[5, 7], t)), []);
        assert!(idrk(&romfs, "cut", &[5], &mut |_| true).is_err());
    }

    #[test]
    fn linkdata_parts_unpack_and_one_kept_as_it_is_stays() {
        let [text, noise] = samples();
        let both = [&text[..], &noise].concat();
        let (data, index) = link(&[&text, &noise, &both]);
        let romfs = Memory::default().with("d", data).with("i", index);
        assert_eq!(files(|t| linkdata(&romfs, "d", "i", t)), [Some(text), Some(noise), Some(both)]);
    }

    #[test]
    fn what_is_not_packed_as_it_says_is_no_file() {
        for packing in [Packing::Lz4(1 << 27), Packing::Lz4(900), Packing::Idrk(900), Packing::Linkdata(900)] {
            for bytes in [vec![0xff; 400], vec![1; 400], b"\x04\0\0\0".to_vec()] {
                assert_eq!(Packed { packing, bytes: bytes.clone() }.unpack(), None, "{packing:?} {bytes:x?}");
            }
        }
    }

    /// One file, read in pieces: how much of it was.
    struct Pieces(Vec<u8>, AtomicUsize);

    impl Romfs for Pieces {
        fn files(&self) -> Result<Vec<String>> {
            Ok(vec!["f".into()])
        }
        fn read(&self, _: &str) -> Result<Vec<u8>> {
            panic!("read whole")
        }
        fn fingerprint(&self, _: &str) -> Result<String> {
            Ok(String::new())
        }
        fn read_at(&self, _: &str, at: u64, len: usize) -> Result<Vec<u8>> {
            self.1.fetch_add(len, Ordering::Relaxed);
            Ok(self.0[at as usize..at as usize + len].to_vec())
        }
        fn in_pieces(&self, _: &str) -> bool {
            true
        }
        fn size(&self, _: &str) -> Result<u64> {
            Ok(self.0.len() as u64)
        }
    }

    #[test]
    fn a_file_read_in_order_is_read_once() {
        let whole: Vec<u8> = (0..5 * WINDOW / 2).map(|i| (i ^ (i >> 9)) as u8).collect();
        let romfs = Pieces(whole.clone(), AtomicUsize::new(0));
        let mut r = Reader::open(&romfs, "f").unwrap();
        const STEP: usize = 3_000_001;
        for at in (0..whole.len()).step_by(STEP) {
            let len = STEP.min(whole.len() - at);
            assert!(r.get(at as u64, len).unwrap() == &whole[at..at + len], "from {at}");
        }
        assert_eq!(romfs.1.load(Ordering::Relaxed), whole.len());
        assert!(r.get(7, WINDOW + 9).unwrap() == &whole[7..WINDOW + 16], "back, and more than a window");
        assert!(r.get(whole.len() as u64 - 1, 2).is_err() && r.get(u64::MAX, 2).is_err());
    }

    #[test]
    fn reading_stops_when_no_more_is_wanted() {
        let romfs = Memory::default().with("z", zip(&[b"one", b"two", b"three"], 64));
        let mut n = 0;
        lz4_zip(&romfs, "z", &mut |_| {
            n += 1;
            n < 2
        })
        .unwrap();
        assert_eq!(n, 2);
    }
}
