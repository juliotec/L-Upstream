//! One of the game's files where the game keeps it, changed while it runs.
//!
//! A change puts the game's own bytes back where the runs written before fall, then writes the runs the new controls choose
//! ([`Region::put_runs`]), only within what was found: the rest waits for the next start. What is written is marked, so the
//! renderer uploads it again. A file of textures is found by the memory pool the game makes over its data ([`Data`]).

use crate::base::{BLOCK, Base, Move, Run, moved};

/// A run's place: (offset, length).
pub type Range = (u32, u32);

/// One of the game's files where the game keeps it.
#[derive(Debug, Default)]
pub struct Region {
    /// The game's bytes under the runs (the file's `.base`).
    pub src: Option<std::sync::Arc<Base>>,
    /// The guest address of the file's offset 0 once seen, 0 before (or let go).
    pub base: u64,
    /// The guest range runs may be written in.
    pub lo: u64,
    /// ... its end.
    pub hi: u64,
    /// The runs written, the game's own bytes put back over them first at the next change.
    pub ranges: Vec<Range>,
    /// A run is written only where the game's bytes are still the file's.
    pub guarded: bool,
    /// A mod's copy of the file: where the parts of it that are ours to write are (`None`: the file as the game has it).
    pub moves: Option<Vec<Move>>,
}

/// What [`Region::put_runs`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Put {
    /// Runs written.
    pub written: usize,
    /// Ranges of the runs before with the game's bytes put back.
    pub put_back: usize,
    /// Runs outside the region, or (guarded) over bytes the game changed: not written.
    pub outside: usize,
}

/// The guest bytes at `a` copied out, `None` when any may not be read.
pub fn guest_read(a: u64, n: u64) -> Option<Vec<u8>> {
    let mut v = vec![0u8; usize::try_from(n).ok()?];
    guest::read_bytes(a, &mut v).ok()?;
    Some(v)
}

impl Region {
    /// The guest address of the file's `[off, off + len)`; `None` for a part of a mod's copy that is the mod's.
    fn place(&self, off: u32, len: usize) -> Option<u64> {
        let to = match &self.moves {
            Some(m) => moved(m, off, u32::try_from(len).ok()?)?,
            None => off,
        };
        Some(self.base.wrapping_add(u64::from(to)))
    }

    fn inside(&self, a: u64, len: u64) -> bool {
        a >= self.lo && a.checked_add(len).is_some_and(|z| z <= self.hi)
    }

    /// The runs' places kept, as the ones to put back.
    pub fn keep_ranges(&mut self, runs: &[Run<'_>]) {
        self.ranges = runs.iter().map(|r| (r.off, r.data.len() as u32)).collect();
    }

    /// The game's own bytes back where the runs before were, then these runs (in their order: a later one over an
    /// earlier), each marked written. Guarded, every run is looked at before any is written (a later one over an
    /// earlier finds the file's bytes). Only those written are put back at the next change.
    pub fn put_runs(&mut self, runs: &[Run<'_>]) -> Put {
        let mut put = Put::default();
        let Some(src) = self.src.clone().filter(|_| self.base != 0) else {
            // (the game let the memory go: nothing written then)
            self.ranges.clear();
            return put;
        };
        for &(off, len) in &self.ranges {
            let Some(a) = self.place(off, len as usize) else { continue };
            if !self.inside(a, u64::from(len)) {
                continue;
            }
            // (the game's own bytes, written and marked: the renderer uploads them again)
            let mut q = vec![0u8; len as usize];
            if host_sys::mem::range(a, u64::from(len)).is_some()
                && src.at(u64::from(off), &mut q)
                && guest::write_bytes(a, &q).is_ok()
            {
                put.put_back += 1;
            }
        }
        // (each run with its place: the mod's own pictures have none, and are left)
        let runs: Vec<(u64, &Run<'_>)> =
            runs.iter().filter_map(|r| Some((self.place(r.off, r.data.len())?, r))).collect();
        let ok: Vec<bool> = runs
            .iter()
            .map(|&(a, r)| {
                let len = r.data.len() as u64;
                if !self.inside(a, len) {
                    return false;
                }
                if host_sys::mem::range(a, len).is_none() {
                    return false;
                }
                if !self.guarded {
                    return true;
                }
                let Some(q) = guest_read(a, len) else { return false };
                let mut chunk = vec![0u8; q.len().min(BLOCK)];
                q.chunks(BLOCK).enumerate().all(|(i, part)| {
                    let c = &mut chunk[..part.len()];
                    src.at(u64::from(r.off) + (i * BLOCK) as u64, c) && c == part
                })
            })
            .collect();
        let mut kept = Vec::new();
        for (&(a, r), &ok) in runs.iter().zip(&ok) {
            let len = r.data.len() as u64;
            if !ok || !self.inside(a, len) || guest::write_bytes(a, r.data).is_err() {
                put.outside += 1;
                continue;
            }
            put.written += 1;
            kept.push((r.off, len as u32));
        }
        self.ranges = kept;
        put
    }
}

/// Whether `[a, a + n)` meets any of the runs.
#[must_use]
pub fn in_runs(a: u64, n: u64, runs: &[Run<'_>]) -> bool {
    runs.iter().any(|r| a < u64::from(r.off) + r.data.len() as u64 && u64::from(r.off) < a + n)
}

/// The samples a texture file's pool is known by, and their length.
pub const SAMPLES: usize = 3;
/// A sample's bytes.
pub const SAMPLE_LEN: usize = 64;

/// The texture data of a file as served, by bytes no run of any face writes (the samples the build chose): what a memory pool
/// the game makes over it is known by.
#[derive(Debug, Clone)]
pub struct Data {
    /// Where the texture archive (BNTX) starts in the file.
    archive: u64,
    /// The data's offset in the file (the BRTD block's + 16).
    pub off: u64,
    /// Its length.
    pub len: u64,
    sample: [u64; SAMPLES],
    want: [[u8; SAMPLE_LEN]; SAMPLES],
}

impl Data {
    /// The data of the archive at `archive` in `base`'s file, served with `runs` over it; `None`: not a texture file known.
    #[must_use]
    pub fn of(base: &Base, archive: u64, runs: &[Run<'_>]) -> Option<Data> {
        let (mut h, mut blk) = ([0u8; 0x38], [0u8; 16]);
        if !base.at(archive, &mut h) || &h[..4] != b"BNTX" {
            return None;
        }
        // (the NX block's pointer to the BRTD block, as the file has it: an offset)
        let brtd = archive.checked_add(u64::from_le_bytes(h[0x30..0x38].try_into().ok()?))?;
        if !base.at(brtd, &mut blk) || &blk[..4] != b"BRTD" {
            return None;
        }
        let len = u64::from_le_bytes(blk[8..16].try_into().ok()?).checked_sub(16).filter(|&n| n > 0)?;
        Data { archive, off: brtd + 16, len, sample: [0; SAMPLES], want: [[0; SAMPLE_LEN]; SAMPLES] }
            .sampled(base, runs)
    }

    /// A file that is a texture's data and nothing else, with `runs` over it; `None`: its samples are not whole.
    #[must_use]
    pub fn alone(base: &Base, runs: &[Run<'_>]) -> Option<Data> {
        Data { archive: 0, off: 0, len: base.size, sample: [0; SAMPLES], want: [[0; SAMPLE_LEN]; SAMPLES] }
            .sampled(base, runs)
    }

    fn sampled(mut self, base: &Base, runs: &[Run<'_>]) -> Option<Data> {
        if (base.samples() as usize) < SAMPLES {
            return None;
        }
        for (s, (at, want)) in self.sample.iter_mut().zip(&mut self.want).enumerate() {
            *at = base.sample(s as u32);
            if in_runs(*at, SAMPLE_LEN as u64, runs) || !base.at(*at, want) {
                return None;
            }
        }
        Some(self)
    }

    /// Whether the file's bytes are at `file`, by the samples: all in `[lo, hi)`.
    #[must_use]
    pub fn is_at(&self, file: u64, lo: u64, hi: u64) -> bool {
        self.sample.iter().zip(&self.want).all(|(&at, want)| {
            let a = file.wrapping_add(at);
            let inside = a >= lo && a.checked_add(SAMPLE_LEN as u64).is_some_and(|z| z <= hi);
            inside && guest_read(a, SAMPLE_LEN as u64).is_some_and(|q| q[..] == want[..])
        })
    }

    /// The guest address of the file's offset 0, when the pool of `size` bytes at `mem` is over this data (from its start, or
    /// over the whole archive).
    #[must_use]
    pub fn file_of(&self, mem: u64, size: u64) -> Option<u64> {
        if size < SAMPLE_LEN as u64 {
            return None;
        }
        let head = guest_read(mem, 4)?;
        let file = mem.wrapping_sub(if head == b"BNTX" { self.archive } else { self.off });
        self.is_at(file, mem, mem.checked_add(size)?).then_some(file)
    }
}

#[cfg(test)]
mod tests;
