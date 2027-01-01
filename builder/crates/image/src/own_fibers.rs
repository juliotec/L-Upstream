//! A game's own change from one stack to another. Most games change between their fibers by nn::os, which the host does. An
//! engine may have a function of its own for it instead: it keeps the registers a call must give back and sp, takes sp and
//! those registers of another stack, and returns, into that stack's code. Lifted code returns by the host's stack, so such
//! a change never arrives, and the game stops at its first with no picture and no error.
//!
//! The function is known by its shape alone ([`find`]), and the host does the change in its place
//! (host/hos_thread.c `hos_own_fiber_switch`, by the hook [`SYMBOL`]).

use std::collections::BTreeSet;

/// The hook's symbol: no SDK's, so nothing else is bound to it.
pub const SYMBOL: &str = "longshot_own_fiber_switch";
/// The most instructions a change has on each side of its change of sp: every register kept and taken alone, and some. Fewer
/// than host/own_fiber_step.h follows (128).
const MOST: usize = 96;
/// The registers a call gives back: X19 to X30, and V8 to V15 (their low halves at least).
const KEPT: Regs = Regs { x: 0x7ff8_0000, v: 0xff00 };

/// Registers of both files, a bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Regs {
    x: u32,
    v: u32,
}

impl Regs {
    fn all_kept(self) -> bool {
        self.x & KEPT.x == KEPT.x && self.v & KEPT.v == KEPT.v
    }
}

/// What an instruction of a change does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    /// Registers stored, by the base register.
    Store(Regs, u32),
    /// Registers loaded.
    Load(Regs),
    /// sp taken from a register.
    SetSp(u32),
    /// Another register worked out, or nothing.
    Other,
    /// The end: a return or a jump through a register.
    End,
}

/// What `w` does, or `None` for one no change has. host/own_fiber_step.h runs these, and no other.
fn does(w: u32) -> Option<Does> {
    let (t, base) = (w & 31, w >> 5 & 31);
    let moved = |r: Regs| if w & 1 << 22 != 0 { Does::Load(r) } else { Does::Store(r, base) };
    let x = |bits| Regs { x: bits, v: 0 };
    let v = |bits| Regs { x: 0, v: bits };
    let pair = 1 << t | 1 << (w >> 10 & 31);
    Some(match w {
        // (ret, retaa, retab, br)
        0xd65f_03c0 | 0xd65f_0bff | 0xd65f_0fff => Does::End,
        _ if w & 0xffff_fc1f == 0xd61f_0000 => Does::End,
        // (hints: nop, bti, the pointer signing)
        _ if w & 0xffff_f01f == 0xd503_201f => Does::Other,
        // (stp and ldp of X; of D and Q)
        _ if w & 0xfe00_0000 == 0xa800_0000 => moved(x(pair)),
        _ if matches!(w & 0xfe00_0000, 0x6c00_0000 | 0xac00_0000) => moved(v(pair)),
        // (str and ldr of X, D and Q: by an unsigned offset; by a signed one, before or after)
        _ if w & 0xff80_0000 == 0xf900_0000 || w & 0xffa0_0000 == 0xf800_0000 && w >> 10 & 3 != 2 => moved(x(1 << t)),
        _ if matches!(w & 0xff80_0000, 0xfd00_0000 | 0x3d80_0000)
            || matches!(w & 0xffa0_0000, 0xfc00_0000 | 0x3c80_0000) && w >> 10 & 3 != 2 =>
        {
            moved(v(1 << t))
        }
        // (mov sp, xN; add and sub of a constant; mov of a register; movz)
        _ if w & 0xffff_fc1f == 0x9100_001f && base != 31 => Does::SetSp(base),
        _ if matches!(w & 0xff80_0000, 0x9100_0000 | 0xd100_0000 | 0xd280_0000 | 0x5280_0000) => Does::Other,
        _ if w & 0xffe0_ffe0 == 0xaa00_03e0 => Does::Other,
        _ => return None,
    })
}

/// What [`find`] found, by address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The functions that are such a change and nothing else.
    pub clear: Vec<u64>,
    /// The places that take every register of another stack and return, in a function that is more or less than that.
    pub half: Vec<u64>,
}

impl Found {
    /// The one the host does: a single clear one, with nothing beside it that may be another.
    pub fn one(&self) -> Option<u64> {
        match (self.clear.as_slice(), self.half.as_slice()) {
            ([at], []) => Some(*at),
            _ => None,
        }
    }
}

/// The changes of stack in a game's modules: each one's name, its code's address and the code. The SDK's own is the host's.
pub fn find<'a>(modules: impl IntoIterator<Item = (&'a str, u64, &'a [u8])>) -> Found {
    let mut found = Found::default();
    for (_, base, code) in modules.into_iter().filter(|m| m.0 != "sdk") {
        let code: Vec<u32> = code.as_chunks().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
        find_in(&code, base, &mut found);
    }
    found
}

/// The changes of stack in `code`, which is at `base`, added to `found`.
fn find_in(code: &[u32], base: u64, found: &mut Found) {
    let address = |i: usize| base + 4 * i as u64;
    for (at, &w) in code.iter().enumerate() {
        // (a function's end takes sp from X29)
        if !matches!(does(w), Some(Does::SetSp(n)) if n != 29) {
            continue;
        }
        if let Some(start) = whole(code, at) {
            found.clear.push(address(start));
        } else if taken_after(code, at) {
            found.half.push(address(at));
        }
    }
}

/// The start of the function around the change of sp at `at` when all of it is a change of stack: straight from its start to
/// its return, every kept register stored and loaded, sp set once and the old one stored somewhere but on its own stack.
fn whole(code: &[u32], at: usize) -> Option<usize> {
    let before =
        code[..at].iter().rev().take(MOST).take_while(|w| !matches!(does(**w), None | Some(Does::End))).count();
    let after = code[at..].iter().take(MOST).position(|w| does(*w) == Some(Does::End))?;
    let start = (at - before..at).find(|i| code[*i] != 0xd503_201f)?;
    if !(ends_before(code, at - before) || called(code, start)) {
        return None;
    }
    let (mut stored, mut loaded, mut sp_kept, mut sets) = (Regs::default(), Regs::default(), false, BTreeSet::new());
    for (i, w) in code[start..=at + after].iter().enumerate() {
        match does(*w)? {
            Does::Store(r, base) => {
                (stored.x, stored.v) = (stored.x | r.x, stored.v | r.v);
                sp_kept |= base != 31;
            }
            Does::Load(r) => (loaded.x, loaded.v) = (loaded.x | r.x, loaded.v | r.v),
            Does::SetSp(_) => _ = sets.insert(i),
            Does::Other | Does::End => {}
        }
    }
    (stored.all_kept() && loaded.all_kept() && sp_kept && sets.len() == 1).then_some(start)
}

/// Whether what is before `i` can't run on into it: a return, a jump, a trap, no code at all. A call or a branch that may not be
/// taken can, and an instruction a change has too means that this one began earlier.
fn ends_before(code: &[u32], i: usize) -> bool {
    let Some(&w) = i.checked_sub(1).and_then(|i| code.get(i)) else { return true };
    // (b; brk; udf, and the zeros between functions)
    does(w) == Some(Does::End) || w & 0xfc00_0000 == 0x1400_0000 || w & 0xffe0_001f == 0xd420_0000 || w >> 16 == 0
}

/// Whether a call in `code` goes to `start`.
fn called(code: &[u32], start: usize) -> bool {
    let to = |(i, w): (usize, &u32)| {
        let offset = (*w << 6).cast_signed() >> 6;
        w & 0xfc00_0000 == 0x9400_0000 && i.checked_add_signed(offset as isize) == Some(start)
    };
    code.iter().enumerate().any(to)
}

/// Whether every kept register is loaded straight after the change of sp at `at`, and then a return.
fn taken_after(code: &[u32], at: usize) -> bool {
    let mut loaded = Regs::default();
    for w in code[at + 1..].iter().take(MOST) {
        match does(*w) {
            Some(Does::Load(r)) => (loaded.x, loaded.v) = (loaded.x | r.x, loaded.v | r.v),
            Some(Does::End) => return loaded.all_kept(),
            Some(_) => {}
            None => return false,
        }
    }
    false
}

/// What a player and a developer are told when there may be some and the host does none; `None` otherwise.
pub fn warning(found: &Found) -> Option<String> {
    let places: Vec<String> = found.clear.iter().chain(&found.half).map(|a| format!("{a:#x}")).collect();
    if places.is_empty() || found.one().is_some() {
        return None;
    }
    Some(format!(
        "This game may change between its tasks in a way of its own, which Longshot does not run: it could stay black at its start (for developers: at {}; docs/dev/porting-a-game.md, \"It stops with no error\").",
        places.join(", ")
    ))
}

#[cfg(test)]
#[path = "own_fibers_tests.rs"]
pub(crate) mod tests;
