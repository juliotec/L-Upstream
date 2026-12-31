//! The prompts' game files where the game keeps them, changed while it runs: a new face (the Button prompts row, or
//! Auto's controller) or new controls (the Controls page, a layout preset) reach what the game has loaded at once, by
//! the rules the start follows.
//!
//! - The textures (`Common.bntx`): their data lies in a memory pool the game makes over the file. The host tells the
//!   mod of each pool the game makes and finalizes (`game_prompts_pool`, `game_prompts_pool_gone`, from
//!   `host/nvn_native.c`'s NVN memory-pool HLE); the mod knows the textures' by bytes no run writes ([`Textures`]),
//!   a mod's own copy by the header before its data.
//! - The layouts (`Common.blarc`): the host finds where the game keeps them (`host/prompts.c`'s `find_layouts`) and
//!   hands the place here; a run is written there only where the game's bytes are still the file's (guarded).
//!
//! A mod's own copy of either is served as the mod has it, and written the same way, but only its parts that are still
//! the game's ([`crate::over`]).
//!
//! How a change is written is every game's ([`prompt_files::region`]).

use crate::over::Pictures;
use prompt_files::base::{BLOCK, Base, Run};
use prompt_files::region::{Data, Range, Region, guest_read};

/// The textures (`Common.bntx`) as served and, once the game makes its memory pool, where they are.
#[derive(Debug, Default)]
pub struct Textures {
    /// Over the game's file.
    pub region: Region,
    /// Its texture data (`None`: not a file known).
    pub data: Option<Data>,
    /// The runs of the file as served: a pool made again holds them.
    served: Vec<Range>,
    /// A mod's own copy of the file, none of the prompts' served over it.
    pub over: Option<Pictures>,
    /// Its pictures that are the mod's, as its pool was last seen.
    pub theirs: u32,
}

/// What [`Textures::pool`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pool {
    /// Not the textures' pool (or the textures not known, or already found).
    No,
    /// The textures' pool, found now.
    Found,
    /// The pool of a mod's own textures, every picture there the mod's: nothing to write.
    Theirs,
}

impl Textures {
    /// The file as served (`base`, the runs written over it): its texture data, the bytes to know its pool by (the
    /// samples the build chose: no run of any face writes them), and the runs' places. `false` when the file is not a
    /// texture file known (the textures then change at the next start).
    pub fn start(&mut self, base: std::sync::Arc<Base>, runs: &[Run<'_>]) -> bool {
        self.data = Data::of(&base, 0, runs);
        if self.data.is_none() {
            return false;
        }
        self.region.src = Some(base);
        self.region.keep_ranges(runs);
        self.served = self.region.ranges.clone();
        true
    }

    /// A mod's own copy of the file, as the game opened it (`base`: the game's file's).
    #[must_use]
    pub fn over(base: std::sync::Arc<Base>, p: Pictures) -> Self {
        Self {
            region: Region { src: Some(base), moves: Some(Vec::new()), ..Region::default() },
            over: Some(p),
            ..Self::default()
        }
    }

    /// [`Textures::pool`] for a mod's copy: the pool is known by the header of the file's data block, which the game
    /// keeps right before the data (its name and the data's length), and each picture is ours while the game's bytes are
    /// there. Looked at each time the pool is made: it holds the mod's file then.
    fn pool_over(&mut self, mem: u64, size: u64) -> Pool {
        let (Some(p), Some(src)) = (&self.over, &self.region.src) else { return Pool::No };
        if size < p.data_len {
            return Pool::No;
        }
        let Some(head) = guest_read(mem, 4) else { return Pool::No };
        let base = if head == b"BNTX" { mem } else { mem.wrapping_sub(p.data_off) };
        // (outside the pool's own memory for one over the data alone: another pool may have none before it)
        let mut block = [0u8; 16];
        if !host_sys::mem::copy_out(base.wrapping_add(p.data_off - 16), &mut block)
            || block[..4] != *b"BRTD"
            || block[8..] != (p.data_len + 16).to_le_bytes()
        {
            return Pool::No;
        }
        let mut buf = vec![0u8; BLOCK];
        self.theirs = p.theirs(src, |off, game| {
            let a = base.wrapping_add(u64::from(off));
            let inside = a >= mem && a.checked_add(game.len() as u64).is_some_and(|z| z <= mem.saturating_add(size));
            inside
                && game.chunks(BLOCK).enumerate().all(|(i, part)| {
                    let b = &mut buf[..part.len()];
                    guest::read_bytes(a + (i * BLOCK) as u64, b).is_ok() && b == part
                })
        });
        let ours = p.ours(self.theirs);
        if ours.is_empty() {
            return Pool::Theirs;
        }
        let src = self.region.src.clone();
        self.region =
            Region { src, base, lo: mem, hi: mem.saturating_add(size), moves: Some(ours), ..Region::default() };
        Pool::Found
    }

    /// A memory pool the game made (its storage `mem`, `size` bytes): the one the textures' data is in (its texture
    /// data there, or the whole file)? Found the first time: written from then on, the runs served the ones put back.
    pub fn pool(&mut self, mem: u64, size: u64) -> Pool {
        if self.region.base != 0 {
            return Pool::No;
        }
        if self.over.is_some() {
            return self.pool_over(mem, size);
        }
        let Some(base) = self.data.as_ref().and_then(|d| d.file_of(mem, size)) else { return Pool::No };
        self.region.lo = mem;
        self.region.hi = mem + size;
        self.region.ranges = self.served.clone();
        self.region.base = base;
        Pool::Found
    }

    /// The game finalized a memory pool (its storage `mem`): the textures' one? Then nothing is written there any more
    /// (the memory may hold something else), until the game makes it again. `true` when it was theirs.
    pub fn pool_gone(&mut self, mem: u64) -> bool {
        let ours = self.region.base != 0 && mem == self.region.lo;
        if ours {
            // (a mod's copy: its own bytes back, so the pool made again without the file read again is seen as it was)
            if self.over.is_some() {
                self.region.put_runs(&[]);
            }
            self.region.base = 0;
        }
        ours
    }
}

#[cfg(test)]
mod tests;
