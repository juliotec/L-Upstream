//! Where a save starts Link: its map, his spot and facing there, and the room when it is inside. Read from a
//! `progress.sav`, and put in one in place of its own ([`SavePlace::put`]).
//!
//! A save names no entrance: outdoors it has no area's name and room -1; inside (a dungeon, Link's house) the area's name
//! is its map's and the room a number, as the game's own saves have them.

use super::{MAGIC, hash, pairs, word};

/// The map's name (String64).
const MAP: &[u8] = b"Sequence_CurrentBanc";
/// Link's spot, and its copies: the map screen's and the world's.
const SPOT: [&[u8]; 3] = [b"PlayerStatus.SavePos", b"World_PlayerPos", b"Player_Pos_For_Map"];
/// His facing, in radians: 0 toward +z, a quarter toward +x.
const TURN: &[u8] = b"PlayerStatus.SavePosRadY";
/// The map screen's facing, in degrees, half a turn from his.
const MAP_TURN: &[u8] = b"Player_Rot_For_Map";
/// The room he is in, -1 outdoors.
const ROOM: &[u8] = b"DungeonRoom";
/// The name of the area a room is of: its map's, empty outdoors. Its own name is not known, this is its hash.
const AREA: u32 = 0x4a6b_db7d;
/// Whether Link is the child.
const CHILD: &[u8] = b"Sequence_IsChildhood";
/// The bytes of a name.
const NAME: usize = 64;

/// A place a save starts Link at.
#[derive(Debug, Clone, PartialEq)]
pub struct SavePlace {
    /// The map, by the game's name.
    pub map: String,
    /// His spot, in metres.
    pub at: [f32; 3],
    /// His facing, in radians.
    pub turn: f32,
    /// The room he is in, -1 outdoors.
    pub room: i32,
}

/// The value of the flag `h`, and where its pair is. The first of that hash, as the game reads it.
fn value(d: &[u8], h: u32) -> Option<(usize, u32)> {
    pairs(d).find(|p| p.2 == h).map(|(o, _, _, v)| (o, v))
}

/// Where the data of the flag `h` is, `len` bytes of it: after the table, within the file.
fn data(d: &[u8], h: u32, len: usize) -> Option<usize> {
    let at = value(d, h)?.1 as usize;
    (at >= word(d, 8)? as usize && at.checked_add(len)? <= d.len()).then_some(at)
}

fn name_at(d: &[u8], h: u32) -> Option<&str> {
    let at = data(d, h, NAME)?;
    let raw = &d[at..at + NAME];
    std::str::from_utf8(&raw[..raw.iter().position(|&b| b == 0)?]).ok()
}

/// The map the save `d` was made in, and whether Link is the child there. None for a file that is not a save.
#[must_use]
pub fn save_map(d: &[u8]) -> Option<(&str, bool)> {
    if word(d, 0)? != MAGIC || word(d, 8)? as usize > d.len() {
        return None;
    }
    Some((name_at(d, hash(MAP)).filter(|m| !m.is_empty())?, value(d, hash(CHILD))?.1 != 0))
}

impl SavePlace {
    /// The save `d` with this place in it instead of its own, of the same length; nothing else of it is changed. None when a
    /// field is not where a save of the game's has it, or this is no place (an empty or too long name, a number that is none).
    #[must_use]
    pub fn put(&self, d: &[u8]) -> Option<Vec<u8>> {
        save_map(d)?;
        let name = self.map.as_bytes();
        let numbers = self.at.iter().chain([&self.turn]).all(|v| v.is_finite());
        if name.is_empty() || name.len() >= NAME || name.contains(&0) || !numbers {
            return None;
        }
        let mut out = d.to_vec();
        let mut text = |h: u32, name: &[u8]| {
            let at = data(d, h, NAME)?;
            out[at..at + NAME].fill(0);
            out[at..at + name.len()].copy_from_slice(name);
            Some(())
        };
        text(hash(MAP), name)?;
        text(AREA, if self.room < 0 { b"" } else { name })?;
        for spot in SPOT {
            let at = data(d, hash(spot), 12)?;
            for (to, v) in out[at..at + 12].as_chunks_mut::<4>().0.iter_mut().zip(self.at) {
                to.copy_from_slice(&v.to_le_bytes());
            }
        }
        let mut number = |name: &[u8], v: u32| {
            let at = value(d, hash(name))?.0 + 4;
            out[at..at + 4].copy_from_slice(&v.to_le_bytes());
            Some(())
        };
        number(TURN, self.turn.to_bits())?;
        number(MAP_TURN, (self.turn.to_degrees() - 180.0).to_bits())?;
        number(ROOM, self.room.cast_unsigned())?;
        Some(out)
    }

    /// The place the save `d` starts Link at.
    #[must_use]
    pub fn of(d: &[u8]) -> Option<SavePlace> {
        let map = save_map(d)?.0.to_owned();
        let at = data(d, hash(SPOT[0]), 12)?;
        let axis = |i: usize| word(d, at + 4 * i).map(f32::from_bits);
        Some(SavePlace {
            map,
            at: [axis(0)?, axis(1)?, axis(2)?],
            turn: f32::from_bits(value(d, hash(TURN))?.1),
            room: value(d, hash(ROOM))?.1.cast_signed(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(name: &str) -> Vec<u8> {
        let path = format!("{}/../../saves/{name}/slot_00/progress.sav", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(path).expect("a save of the repository's")
    }

    #[test]
    fn a_saves_place_is_its_map_spot_facing_and_room() {
        let inside = SavePlace::of(&save("kokiri-start")).expect("a place");
        assert_eq!((inside.map.as_str(), inside.room), ("KokiriForest_Child", 0), "Link's house is a room");
        let out = SavePlace::of(&save("market-entrance")).expect("a place");
        assert_eq!((out.map.as_str(), out.room), ("Market_Child", -1), "outdoors");
        assert!((out.turn.abs() - std::f32::consts::PI).abs() < 1e-3, "{}", out.turn);
        assert_eq!(save_map(&save("humanbean-100")), Some(("KokiriForest_Adult", false)));
        assert_eq!(save_map(b"no save"), None);
    }

    #[test]
    fn one_saves_place_put_in_another_is_that_saves_and_nothing_else_changes() {
        // (each way: into a room and out of one)
        for (from, into) in [("market-entrance", "kokiri-start"), ("kokiri-start", "market-entrance")] {
            let (place, d) = (SavePlace::of(&save(from)).expect("a place"), save(into));
            let made = place.put(&d).expect("a save with it");
            assert_eq!(SavePlace::of(&made).as_ref(), Some(&place), "{from} into {into}");
            assert_eq!(made.len(), d.len());
            // (the area's name as that save itself has it: the map's in a room, none outdoors)
            let area = name_at(&made, AREA).map(str::to_owned);
            assert_eq!(area.as_deref(), name_at(&save(from), AREA), "{from} into {into}");
            // (67 bytes of names and numbers each at most; the rest is the save's own)
            let changed = made.iter().zip(&d).filter(|(a, b)| a != b).count();
            assert!(changed > 0 && changed <= 2 * NAME + 3 * 12 + 3 * 4, "{changed}");
            assert_eq!(place.put(&made).expect("again"), made, "the same once more");
        }
    }

    #[test]
    fn no_place_or_no_save_gives_none() {
        let d = save("kokiri-start");
        let good = SavePlace::of(&d).expect("a place");
        for bad in [
            SavePlace { map: String::new(), ..good.clone() },
            SavePlace { map: "M".repeat(NAME), ..good.clone() },
            SavePlace { at: [f32::NAN, 0.0, 0.0], ..good.clone() },
            SavePlace { turn: f32::INFINITY, ..good.clone() },
        ] {
            assert_eq!(bad.put(&d), None, "{bad:?}");
        }
        assert_eq!(good.put(&d[..d.len() / 2]), None, "cut short");
        assert_eq!(good.put(&super::super::blank_save(&[], &[])), None, "a save without the fields");
    }
}
