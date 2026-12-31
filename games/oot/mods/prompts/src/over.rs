//! A mod's own copy of the prompts' game files: what of it is still the game's, and where, so the prompts change that
//! and nothing the mod drew or laid out.
//!
//! - The textures ([`Pictures`]): each texture the prompts draw on is found by its name in the mod's file, wherever the
//!   mod's tool put it, and is ours while every byte the prompts may write there is the game's. An ocarina note or a
//!   letter beside Talk is a picture of its own; the controls page's textures (the controller, its shadow, its lines)
//!   are one.
//! - The layouts ([`layouts`]): the archive's members by name and copy, wherever the mod's archive has them. One whose
//!   length and bytes under the prompts' runs are the game's is ours, all its copies or none.
//!
//! A mod's file is anyone's bytes: what does not fit is left as the mod has it.

use std::collections::BTreeMap;

use content::textures::{Brti, brtis};

use prompt_files::base::{Base, Move};

/// The textures, under the RomFS.
pub const TEXTURES: &str = "UI/Layout2Archive/Common.Product.100.Nin_Ounce_NVN2.bntx.zs";
/// The layouts, under the RomFS.
pub const LAYOUTS: &str = "UI/Layout2Archive/Common.Product.100.Nin_Ounce_NVN2.blarc.zs";

/// The notes' bits: a note's is its Switch button's (`HOS_SW_*`).
pub const NOTES: u32 = 0xff;
/// The controls page's bit.
const PAGE: u32 = 1 << 12;

/// The textures the prompts draw on (`games/oot/prompts/src/textures.rs` `KNOWN`) and the bit of the picture each is of.
const PICTURES: [(&str, u32); 18] = [
    ("OcarinaButtonA_00", 1),
    ("OcarinaButtonB_00", 1 << 1),
    ("OcarinaButtonX_00", 1 << 2),
    ("OcarinaButtonY_00", 1 << 3),
    ("OcarinaButtonL_00", 1 << 6),
    ("OcarinaButtonR_00", 1 << 7),
    ("KeyTexFontA_00", 1 << 8),
    ("KeyTexFontB_00", 1 << 9),
    ("KeyTexFontX_00", 1 << 10),
    ("KeyTexFontY_00", 1 << 11),
    ("Controller_Pro", PAGE),
    ("Controller_Pro1", PAGE),
    ("ControllerSh_Pro1", PAGE),
    ("ControllerGuide_Pro_00", PAGE),
    ("ControllerGuide_Pro_01", PAGE),
    ("ControllerGuide_Pro_02", PAGE),
    ("ControllerGuide_Pro_03", PAGE),
    ("ControllerGuide_Pro_04", PAGE),
];

/// A texture file's data block (`BRTD`): (its data's offset, its length), `None` when `head` does not hold its header.
fn data_block(head: &[u8]) -> Option<(u64, u64)> {
    let u64_at = |at: usize| Some(u64::from_le_bytes(head.get(at..at.checked_add(8)?)?.try_into().ok()?));
    let at = usize::try_from(u64_at(0x30)?).ok()?;
    if head.get(at..at.checked_add(4)?)? != b"BRTD" {
        return None;
    }
    Some((at as u64 + 16, u64_at(at + 8)?.checked_sub(16)?))
}

/// How much of the game's texture file holds its textures' table: up to its data.
#[must_use]
pub fn head_len(base: &Base) -> Option<usize> {
    let mut at = [0; 8];
    base.at(0x30, &mut at).then(|| u64::from_le_bytes(at))?.checked_add(16)?.try_into().ok()
}

/// The prompts' textures in a mod's copy of the texture file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pictures {
    /// The texture data's offset in the mod's file.
    pub data_off: u64,
    /// ... its length.
    pub data_len: u64,
    /// Each texture there as the game has it (format, size, layout), and its picture's bit.
    places: Vec<(Move, u32)>,
    /// The pictures with a texture that is missing or another one there.
    lost: u32,
}

impl Pictures {
    /// The prompts' textures in the mod's file, from the first bytes of the game's (`game`) and of the mod's (`head`);
    /// `None` when either is no texture file this knows. (The file's length is not asked for: a tool may leave it out
    /// of the `.zs`, and the data block's says where the textures end.)
    #[must_use]
    pub fn find(base: &Base, game: &[u8], head: &[u8]) -> Option<Pictures> {
        let (data_off, data_len) = data_block(head)?;
        let end = data_off.checked_add(data_len)?;
        let (theirs, game) = (brtis(head, end)?, brtis(game, base.size)?);
        // (a name twice: which of them the game shows is not known)
        let only = |of: &[Brti], name: &str| {
            let mut with = of.iter().filter(|t| t.name == name);
            with.next().filter(|_| with.next().is_none()).cloned()
        };
        let mut found = Pictures { data_off, data_len, places: Vec::new(), lost: 0 };
        for (name, bit) in PICTURES {
            // (one the build has no picture for: nothing is written there)
            let Some(g) = only(&game, name).filter(|g| base.within(g.data, u64::from(g.size)).next().is_some()) else {
                continue;
            };
            let to = only(&theirs, name)
                .filter(|t| t.data >= data_off && t.data.checked_add(u64::from(t.size)).is_some_and(|z| z <= end))
                .filter(|t| Brti { data: g.data, ..t.clone() } == g)
                .and_then(|t| u32::try_from(t.data).ok());
            match (u32::try_from(g.data), to) {
                (Ok(from), Some(to)) => found.places.push((Move { from, len: g.size, to }, bit)),
                _ => found.lost |= bit,
            }
        }
        found.places.sort_unstable_by_key(|p| p.0.from);
        (!found.places.is_empty() || found.lost != 0).then_some(found)
    }

    /// The pictures (bits) that are the mod's: one of their textures is another, or not all the game's bytes where the
    /// prompts write (`same`: whether the mod's file holds these bytes at that offset).
    #[must_use]
    pub fn theirs(&self, base: &Base, mut same: impl FnMut(u32, &[u8]) -> bool) -> u32 {
        let mut theirs = self.lost;
        for &(m, bit) in &self.places {
            if theirs & bit == 0
                && !base
                    .within(u64::from(m.from), u64::from(m.len))
                    .all(|(o, game)| same(m.to + (o - u64::from(m.from)) as u32, game))
            {
                theirs |= bit;
            }
        }
        theirs
    }

    /// Where the textures that are not `theirs` are in the mod's file.
    #[must_use]
    pub fn ours(&self, theirs: u32) -> Vec<Move> {
        self.places.iter().filter(|p| p.1 & theirs == 0).map(|p| p.0).collect()
    }
}

/// `theirs`'s pictures by their textures' names, for the log.
#[must_use]
pub fn names(theirs: u32) -> String {
    let of: Vec<&str> = PICTURES.iter().filter(|p| p.1 & theirs != 0).map(|p| p.0).collect();
    of.join(", ")
}

/// The members of an archive by name, each copy in the archive's order: (offset, its bytes).
type Members<'a> = BTreeMap<&'a [u8], Vec<(usize, &'a [u8])>>;

fn members(archive: &[u8]) -> Option<Members<'_>> {
    let mut of = Members::new();
    for m in content::sarc::members(archive).ok()? {
        // (a member's bytes are a part of the archive's: its offset there)
        of.entry(m.name).or_default().push((m.data.as_ptr() as usize - archive.as_ptr() as usize, m.data));
    }
    Some(of)
}

/// The layouts' base for a mod's copy of the archive (`file`, unpacked), and the names of those left as the mod has
/// them. `game` is the start of the game's archive, its member table. `None` when none of the prompts' layouts is the
/// game's there, or it is no archive this reads.
#[must_use]
pub fn layouts(base: &Base, game: &[u8], file: &[u8]) -> Option<(Base, Vec<String>)> {
    const HEAD: usize = 32;
    const TAIL: usize = 64;
    // (the table alone is read of the game's: the members' bytes are the base's)
    let mut table = vec![0; usize::try_from(base.size).ok()?];
    table.get_mut(..game.len())?.copy_from_slice(game);
    let (stock, theirs) = (members(&table)?, members(file)?);
    let (mut moves, mut ranges, mut left) = (Vec::new(), Vec::new(), Vec::new());
    for (name, copies) in stock {
        let runs = |&(at, data): &(usize, &[u8])| {
            // (the archive's last bytes: the prompts know the unpacked file by them, and write nothing there)
            base.within(at as u64, data.len() as u64)
                .filter(|(o, d)| !(o + d.len() as u64 == base.size && d.len() == TAIL))
                .map(move |(o, d)| (o as usize - at, d))
        };
        if copies.iter().all(|c| runs(c).next().is_none()) {
            continue;
        }
        let to = theirs.get(name).map_or(&[][..], Vec::as_slice);
        let ours = !to.is_empty()
            && to.len() <= copies.len()
            && copies.iter().zip(to).all(|(c, (_, d))| {
                d.len() == c.1.len() && runs(c).all(|(o, game)| d.get(o..o + game.len()) == Some(game))
            });
        if !ours {
            left.push(String::from_utf8_lossy(name).into_owned());
            continue;
        }
        for (c, &(at, d)) in copies.iter().zip(to) {
            let u = |v: usize| u32::try_from(v).ok();
            moves.push(Move { from: u(c.0)?, len: u(d.len())?, to: u(at)? });
            ranges.extend(runs(c).map(|(o, game)| (at + o, game.len())));
        }
    }
    if moves.is_empty() {
        return None;
    }
    moves.sort_unstable_by_key(|m| m.from);
    ranges.extend([(0, HEAD), (file.len().saturating_sub(TAIL), TAIL)]);
    Some((Base::over(file, ranges, moves)?, left))
}

/// The layouts found in a mod's file ([`layouts`]), as they are kept for the next start: a checksum, the names left to
/// the mod, the moves and the base. `key` is the mod's file's hash, `game` the game's base they were found with.
#[must_use]
pub fn keep(moved: &Base, left: &str, game: &Base, key: u64) -> Vec<u8> {
    let moves = moved.moves.as_deref().unwrap_or_default();
    let mut b = vec![0; 8];
    b.extend((left.len() as u32).to_le_bytes());
    b.extend(left.as_bytes());
    b.extend((moves.len() as u32).to_le_bytes());
    for m in moves {
        b.extend([m.from, m.len, m.to].into_iter().flat_map(u32::to_le_bytes));
    }
    b.extend(moved.bytes());
    let sum = checksum(&b[8..], game, key);
    b[..8].copy_from_slice(&sum.to_le_bytes());
    b
}

/// What [`keep`] kept, when it is whole and of the same file and base.
#[must_use]
pub fn kept(b: &[u8], game: &Base, key: u64) -> Option<(Base, String)> {
    let (sum, rest) = b.split_first_chunk::<8>()?;
    if u64::from_le_bytes(*sum) != checksum(rest, game, key) {
        return None;
    }
    let (n, rest) = rest.split_first_chunk::<4>()?;
    let (left, rest) = rest.split_at_checked(u32::from_le_bytes(*n) as usize)?;
    let (n, rest) = rest.split_first_chunk::<4>()?;
    let (moves, rest) = rest.split_at_checked((u32::from_le_bytes(*n) as usize).checked_mul(12)?)?;
    let word = |m: &[u8; 12], at: usize| u32::from_le_bytes([m[at], m[at + 1], m[at + 2], m[at + 3]]);
    let moves =
        moves.as_chunks().0.iter().map(|m| Move { from: word(m, 0), len: word(m, 4), to: word(m, 8) }).collect();
    let left = String::from_utf8(left.to_vec()).ok()?;
    Some((Base::parse_moved(rest.to_vec(), moves)?, left))
}

/// Raised when [`layouts`] finds other than before, or [`keep`] writes other: what was kept is found again.
const KEPT: u64 = 1;

fn checksum(b: &[u8], game: &Base, key: u64) -> u64 {
    let h = content::fnv::mix(content::fnv::mix(content::fnv::SEED, &KEPT.to_le_bytes()), &key.to_le_bytes());
    content::fnv::mix(content::fnv::mix(h, game.bytes()), b)
}

#[cfg(test)]
mod tests;
