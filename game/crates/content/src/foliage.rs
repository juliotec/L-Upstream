//! The game's placed foliage (`.flnt`, version 4, the grid kinds: turf, moss, stones and undergrowth): read and written.
//!
//! The file, as the game's 50 of these kinds looked at have it: a u32 4, a u32 of entries, six floats (a kind's ranges),
//! then each entry's cell (x, y, z and a byte more), each entry's first record and one past the last, and the records, 12
//! bytes each. A cell is `GridSize` metres, its key 127 at the world's middle; a record's first three bytes are its place
//! in the cell in 256ths, its sixth the plant (an index into the kind's list). What the other bytes say of one plant (its
//! tilt, its size) is not all known: a new record takes them of one of the game's. A cell's key has one last byte in the
//! game's files (every entry of a cell the same); what it says is not known, so a plant put in a cell the file has takes
//! that cell's. The six floats do not follow where the plants are (they are no bounds of them): a file made for another
//! map keeps them.
//!
//! Every one of these files of the game's this reads writes back byte for byte (looked at over the player's game); one
//! that does not is not changed ([`Foliage::read_exact`]).

use std::collections::BTreeMap;

/// Records of one entry, at most: a fuller cell has several.
const ENTRY: usize = 256;
/// The key of the cell at the world's middle.
const ORIGIN: f64 = 127.0;
/// Records read or written, at most.
const RECORDS: usize = 8 << 20;

/// One plant: 12 bytes.
pub type Record = [u8; 12];

/// A placement file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Foliage {
    /// The kind's ranges.
    pub ranges: [f32; 6],
    /// Each cell's records, by its key's z, y, x and last byte, the order the game's files have them in.
    pub cells: BTreeMap<[u8; 4], Vec<Record>>,
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

impl Foliage {
    /// A file read; `None` when it is not one of these kinds (a tree's file has longer records).
    #[must_use]
    pub fn read(b: &[u8]) -> Option<Foliage> {
        if u32_at(b, 0)? != 4 {
            return None;
        }
        let n = u32_at(b, 4).filter(|n| *n <= RECORDS)?;
        let mut ranges = [0f32; 6];
        for (k, r) in ranges.iter_mut().enumerate() {
            *r = f32::from_le_bytes(b.get(8 + 4 * k..12 + 4 * k)?.try_into().ok()?);
        }
        let (keys, firsts) = (0x20, 0x20 + 4 * n);
        let base = firsts + 4 * (n + 1);
        let total = u32_at(b, firsts + 4 * n).filter(|t| *t <= RECORDS)?;
        if b.len() != base + 12 * total {
            return None;
        }
        let mut cells: BTreeMap<[u8; 4], Vec<Record>> = BTreeMap::new();
        let mut at = 0;
        for i in 0..n {
            let k = b.get(keys + 4 * i..keys + 4 * i + 4)?;
            let (from, to) = (u32_at(b, firsts + 4 * i)?, u32_at(b, firsts + 4 * i + 4)?);
            // (each entry's records follow the last's: none is copied twice, none out of the file)
            if from < at || to < from || to > total {
                return None;
            }
            at = to;
            let list = cells.entry([k[2], k[1], k[0], k[3]]).or_default();
            for j in from..to {
                list.push(b.get(base + 12 * j..base + 12 * j + 12)?.try_into().ok()?);
            }
        }
        Some(Foliage { ranges, cells })
    }

    /// A file read that [`Foliage::write`] gives back byte for byte, so that adding to it changes nothing else of it;
    /// `None` when it is not one of these kinds or is laid out otherwise (entries not in the cells' order, overlapping, a
    /// cell's records split other than in runs of 256).
    #[must_use]
    pub fn read_exact(b: &[u8]) -> Option<Foliage> {
        Foliage::read(b).filter(|f| f.write() == b)
    }

    /// The file.
    #[must_use]
    pub fn write(&self) -> Vec<u8> {
        let entries: Vec<(&[u8; 4], &[Record])> =
            self.cells.iter().flat_map(|(k, list)| list.chunks(ENTRY).map(move |c| (k, c))).collect();
        let mut b = Vec::new();
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(&u32::try_from(entries.len()).unwrap_or(0).to_le_bytes());
        for r in self.ranges {
            b.extend_from_slice(&r.to_le_bytes());
        }
        for (k, _) in &entries {
            b.extend_from_slice(&[k[2], k[1], k[0], k[3]]);
        }
        let mut first = 0u32;
        for (_, c) in &entries {
            b.extend_from_slice(&first.to_le_bytes());
            first += u32::try_from(c.len()).unwrap_or(0);
        }
        b.extend_from_slice(&first.to_le_bytes());
        for (_, c) in &entries {
            for r in *c {
                b.extend_from_slice(r);
            }
        }
        b
    }

    /// Every record of a plant.
    #[must_use]
    pub fn records_of(&self, plant: u8) -> Vec<Record> {
        self.cells.values().flatten().filter(|r| r[5] == plant).copied().collect()
    }

    /// A plant put at a point, as `like` is (its place apart): in the file's cell there with that cell's last byte, or a
    /// new cell's with `last`. Whether the point is inside what the cells reach.
    pub fn put(&mut self, at: [f64; 3], grid: f64, like: &Record, last: u8) -> bool {
        let (mut key, mut r) = ([0u8; 3], *like);
        for k in 0..3 {
            let q = at[k] / grid + ORIGIN;
            if !(0.0..256.0).contains(&q) {
                return false;
            }
            key[k] = q.floor() as u8;
            r[k] = ((q - q.floor()) * 256.0).min(255.0) as u8;
        }
        let cell = [key[2], key[1], key[0]];
        let had = self.cells.range([cell[0], cell[1], cell[2], 0]..=[cell[0], cell[1], cell[2], 255]).next();
        let last = had.map_or(last, |(k, _)| k[3]);
        self.cells.entry([cell[0], cell[1], cell[2], last]).or_default().push(r);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plants_are_put_in_their_cells_and_read_back() {
        let mut f = Foliage { ranges: [0.1, 0.2, 0.3, 0.4, 0.5, 0.6], cells: BTreeMap::new() };
        let like: Record = [0, 0, 0, 7, 38, 12, 0, 255, 51, 0, 0, 4];
        assert!(f.put([1.0, 102.2, -3.0], 4.0, &like, 0));
        assert!(!f.put([600.0, 0.0, 0.0], 4.0, &like, 0), "past the cells");
        for _ in 0..300 {
            assert!(f.put([9.0, 102.2, -3.0], 4.0, &like, 0));
        }
        let b = f.write();
        assert_eq!(u32_at(&b, 4), Some(3), "a full cell is two entries");
        let back = Foliage::read(&b).unwrap();
        assert_eq!(back, f);
        assert_eq!(back.records_of(12).len(), 301);
        let (key, list) = back.cells.iter().next().unwrap();
        // (127 + 1/4 cells on x, 127 + 102.2/4 = 152.55 up, 127 - 3/4 on z)
        assert_eq!(*key, [126, 152, 127, 0]);
        assert_eq!(list[0][..3], [64, 140, 64]);
        assert_eq!(list[0][3..], like[3..], "the rest is the game's record's");
        assert_eq!(Foliage::read(&b[..b.len() - 1]), None);
        assert_eq!(Foliage::read(b"nope"), None);
        // (a plant in a cell the file has takes the cell's last byte, not the kind's)
        let mut g = Foliage::default();
        g.cells.insert([126, 152, 127, 9], vec![like]);
        assert!(g.put([1.5, 102.0, -3.5], 4.0, &like, 255));
        assert_eq!(g.cells.keys().copied().collect::<Vec<_>>(), [[126, 152, 127, 9]]);
        assert!(g.put([9.0, 102.0, -3.5], 4.0, &like, 255), "a new cell");
        assert_eq!(g.cells.len(), 2);
        assert!(g.cells.contains_key(&[126, 152, 129, 255]));
    }

    #[test]
    fn a_file_in_the_games_order_writes_back_the_same_and_another_is_not_taken() {
        // (by hand: two cells, the first of 3 records and the second of 2, keys x y z last, in z y x order)
        let mut b = Vec::new();
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(&2u32.to_le_bytes());
        for r in [0.5f32, 0.25, 0.0, 0.0, 0.0, 0.0] {
            b.extend_from_slice(&r.to_le_bytes());
        }
        b.extend_from_slice(&[10, 20, 30, 0, 11, 20, 30, 0]);
        for first in [0u32, 3, 5] {
            b.extend_from_slice(&first.to_le_bytes());
        }
        for k in 0..5u8 {
            b.extend_from_slice(&[k, k, k, 1, 2, 0, 0, 255, 51, 0, 0, 4]);
        }
        let f = Foliage::read_exact(&b).expect("the game's order");
        assert_eq!(f.write(), b);
        assert_eq!(f.cells[&[30, 20, 10, 0]].len(), 3);
        // (the same cells, the entries the other way round: read, but not as the file was)
        let mut swapped = b.clone();
        swapped[0x20..0x28].copy_from_slice(&[11, 20, 30, 0, 10, 20, 30, 0]);
        assert!(Foliage::read(&swapped).is_some());
        assert_eq!(Foliage::read_exact(&swapped), None);
        // (offsets that go back: an entry's records would be copied again, or none read: refused, though the total fits)
        let mut back = b.clone();
        let at = 0x20 + 4 * 2;
        back[at..at + 4].copy_from_slice(&3u32.to_le_bytes());
        back[at + 4..at + 8].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(Foliage::read(&back), None);
        // (an offset past the total)
        let mut past = b.clone();
        past[at + 4..at + 8].copy_from_slice(&9u32.to_le_bytes());
        assert_eq!(Foliage::read(&past), None);
        // (an entry of no records)
        let mut empty = b.clone();
        empty[0x2c..0x30].copy_from_slice(&5u32.to_le_bytes());
        assert!(Foliage::read(&empty).is_some());
        assert_eq!(Foliage::read_exact(&empty), None);
    }
}
