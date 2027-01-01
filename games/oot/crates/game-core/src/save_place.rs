//! Where a save starts Link ([`progress::place`]), where he stands now as a save would have it ([`here`]), and the place of
//! the game's own each age begins at ([`begins`]): where a save goes whose own place is no longer there.

use content::byml::{Document, Node};

use crate::flags::{FlagKind, GameData, hash};

pub use progress::place::{SavePlace, save_map};

/// The start positions' file: each map's, by name, as the player's own game has them.
pub const STARTS: &str = "Banc/BancBasedResource/StartPos.byml.zs";
/// Where the child's game begins: Link's house, at the start with no name (a new game's).
const CHILD: (&str, &str, i32) = ("KokiriForest_Child", "", 0);
/// Where the adult's does: the Temple of Time, where he becomes one, at the start the Prelude of Light takes him to.
const ADULT: (&str, &str, i32) = ("Market_Adult", "LightPrelude", -1);
/// How far over the last ground he stood on Link still stands, in metres.
const STANDS: f32 = 0.05;

/// Link's place as he stands in `map`, as a save made now would have it; `None` while he is in the air or not in play.
#[must_use]
pub fn here(mgr: GameData, map: &str) -> Option<SavePlace> {
    let p = crate::player::read();
    let at = p.pos.filter(|_| p.present)?;
    if p.air_peak? - at[1] > STANDS {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, reason = "an angle")]
    let turn = (p.facing? as f32).to_radians();
    let room = mgr.number(FlagKind::Int, hash(b"DungeonRoom")).and_then(|r| i32::try_from(r).ok()).unwrap_or(-1);
    Some(SavePlace { map: map.to_owned(), at, turn, room })
}

/// Where the game begins for the age, by the start positions' file `starts` (not compressed).
#[must_use]
pub fn begins(starts: &[u8], child: bool) -> Option<SavePlace> {
    let (map, name, room) = if child { CHILD } else { ADULT };
    let doc = Document::read(starts).ok()?;
    let start = doc.root.as_ref()?.get(map)?.get(name)?;
    let axes = |key: &str| {
        let list = start.get(key)?.as_array()?;
        let axis = |i: usize| list.get(i).and_then(Node::as_f64);
        Some([axis(0)?, axis(1)?, axis(2)?])
    };
    #[allow(clippy::cast_possible_truncation, reason = "metres of the game's, which are of this size")]
    let at = axes("Trans")?.map(|v| v as f32);
    Some(SavePlace { map: map.to_owned(), at, turn: facing(axes("Rot")?), room })
}

/// The facing of a turn about the three axes, in radians (x first, then y, then z): half a turn about both x and z is half
/// a turn about y, as many of the game's starts are written.
fn facing([x, y, z]: [f64; 3]) -> f32 {
    let (ahead_x, ahead_z) = (z.cos() * x.cos() * y.sin() + z.sin() * x.sin(), x.cos() * y.cos());
    #[allow(clippy::cast_possible_truncation, reason = "an angle")]
    let turn = ahead_x.atan2(ahead_z) as f32;
    turn
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use content::byml::Dict;

    use super::*;

    /// A start positions' file with these starts: map, name, spot and turn.
    fn file(starts: &[(&str, &str, [f32; 3], [f32; 3])]) -> Vec<u8> {
        let mut root = Dict::new();
        for (map, name, at, rot) in starts {
            let three = |v: &[f32; 3]| Node::Array(v.iter().map(|&f| Node::Float(f)).collect());
            let mut start = Dict::new();
            start.set("Rot", three(rot));
            start.set("Trans", three(at));
            let mut names = root.get(map).and_then(Node::as_dict).cloned().unwrap_or_default();
            names.set(*name, Node::Dict(start));
            root.set(*map, Node::Dict(names));
        }
        Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().expect("a file")
    }

    #[test]
    fn each_age_begins_where_the_game_says() {
        let back = -std::f32::consts::PI;
        let d = file(&[
            ("KokiriForest_Child", "", [1.0, 2.0, 3.0], [back, 1.0, back]),
            ("KokiriForest_Child", "EntrancePos", [9.0, 9.0, 9.0], [0.0; 3]),
            ("Market_Adult", "LightPrelude", [4.0, 5.0, 6.0], [0.0, 1.5, 0.0]),
        ]);
        let child = begins(&d, true).expect("the child's");
        assert_eq!((child.map.as_str(), child.at, child.room), ("KokiriForest_Child", [1.0, 2.0, 3.0], 0));
        assert!((f64::from(child.turn) - (PI - 1.0)).abs() < 1e-5, "{}", child.turn);
        let adult = begins(&d, false).expect("the adult's");
        assert_eq!((adult.map.as_str(), adult.at, adult.room), ("Market_Adult", [4.0, 5.0, 6.0], -1));
        assert!((adult.turn - 1.5).abs() < 1e-6, "{}", adult.turn);
        assert_eq!(begins(&file(&[("Market_Adult", "Other", [0.0; 3], [0.0; 3])]), false), None, "no such start");
        assert_eq!(begins(b"no file", true), None);
    }

    #[test]
    fn a_turn_about_all_three_axes_is_a_facing() {
        for (turn, want) in [
            ([0.0, 0.0, 0.0], 0.0),
            ([0.0, FRAC_PI_2, 0.0], FRAC_PI_2),
            ([PI, 0.5, PI], PI - 0.5),
            ([PI, -0.5, PI], 0.5 - PI),
        ] {
            assert!((f64::from(facing(turn)) - want).abs() < 1e-6, "{turn:?}: {}", facing(turn));
        }
    }
}
