//! A save whose own map is gone: one made in a mod's map, with that mod off or removed, or its map renamed. Asked for a map
//! that is not there the game crashes as it loads, so it is given the save with a place of its own in it instead
//! ([`instead`]): the last one Link stood at before he went into the mods' maps, which is kept beside the save
//! ([`PLACE`], by `services::adventure`), else the place his age begins at.
//!
//! The player's file is never changed: with the map back, the save starts where it was made, until it is saved over.

pub use game_core::save_place::{STARTS, SavePlace, begins, here, save_map};
use serde_json::{Value, json};

use crate::storage::SlotData;

/// The host's own store in `storage.save`: a `+`, which no mod's id has.
pub const STORE: &str = "longshot/world+host";
/// The key of the place kept.
pub const PLACE: &str = "place";

/// A place kept beside a save: where, and as whom.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    /// Where he stood.
    pub place: SavePlace,
    /// He was the child.
    pub child: bool,
}

impl Kept {
    /// Its JSON, as the store keeps it.
    #[must_use]
    pub fn text(&self) -> String {
        let p = &self.place;
        json!({"map": p.map, "at": p.at, "turn": p.turn, "room": p.room, "child": self.child}).to_string()
    }

    /// The place a store's text says; `None` for one that says none.
    #[must_use]
    pub fn read(text: &str) -> Option<Kept> {
        let v: Value = serde_json::from_str(text).ok()?;
        #[allow(clippy::cast_possible_truncation, reason = "written from one")]
        let number = |v: &Value| v.as_f64().map(|n| n as f32);
        let axis = |i: usize| number(v.get("at")?.get(i)?);
        Some(Kept {
            place: SavePlace {
                map: v.get("map")?.as_str()?.to_owned(),
                at: [axis(0)?, axis(1)?, axis(2)?],
                turn: number(v.get("turn")?)?,
                room: i32::try_from(v.get("room")?.as_i64()?).ok()?,
            },
            child: v.get("child")?.as_bool()?,
        })
    }
}

/// A save sent elsewhere than to its own place.
#[derive(Debug, Clone, PartialEq)]
pub struct Returned {
    /// The map it was made in, which is not there.
    pub from: String,
    /// The map it starts in instead.
    pub to: String,
    /// Where he stood before the mods' maps, not where his age begins.
    pub kept: bool,
    /// He is the child.
    pub child: bool,
}

impl Returned {
    /// What the player reads once he is in play: `of` the mod the map was of, by the name a player knows it by. Short
    /// enough for a notice's three lines, which cut the rest off.
    #[must_use]
    pub fn told(&self, of: Option<&str>) -> String {
        let map = of.map_or_else(
            || "this save was made in".into(),
            |of| format!("of {}", of.chars().take(22).collect::<String>()),
        );
        let place = match (self.kept, self.child) {
            (true, _) => "where he last stood",
            (false, true) => "in his house",
            (false, false) => "in the Temple of Time",
        };
        format!("The map {map} is gone, so Link is {place}. The next save, an autosave too, keeps him here.")
    }
}

/// The save `save` with a place of the game's own in it, when its own map is a mod's and is not there; `None` when it is
/// to be read as it is, a file that is no save and a map of the game's included.
///
/// `there`: whether the game has a map of that name now, the mods' included. `kept`: what is kept beside the save
/// ([`Kept::text`]). `starts`: the game's start positions.
///
/// # Errors
///
/// Why no place could be given: the save then does not load, which the log says.
pub fn instead(
    save: &[u8],
    there: impl Fn(&str) -> bool,
    kept: impl FnOnce() -> Option<String>,
    starts: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<Option<(Vec<u8>, Returned)>, String> {
    let Some((map, child)) = save_map(save) else { return Ok(None) };
    if content::plan::word_of(map).is_none() || there(map) {
        return Ok(None);
    }
    // (one kept as the other age is no place for him, nor is a mod's map: the kept one never is, but a file may be edited)
    let usable = |k: &Kept| k.child == child && content::plan::word_of(&k.place.map).is_none() && there(&k.place.map);
    let of_kept = kept().and_then(|t| Kept::read(&t)).filter(usable).and_then(|k| Some((k.place.put(save)?, k.place)));
    let is_kept = of_kept.is_some();
    let Some((made, place)) = of_kept.or_else(|| {
        let place = begins(&starts()?, child)?;
        Some((place.put(save)?, place))
    }) else {
        return Err(format!(
            "the save was made in {map}, which is not there, and no place of the game's own could be put in it"
        ));
    };
    Ok(Some((made, Returned { from: map.to_owned(), to: place.map, kept: is_kept, child })))
}

/// The game opens the save of `slot`, which is `save`: what it is given instead ([`instead`]), by what is kept beside that
/// slot, which then hears where the load goes.
///
/// # Errors
///
/// As [`instead`]'s.
pub fn open(
    data: &SlotData,
    slot: i32,
    save: &[u8],
    there: impl Fn(&str) -> bool,
    starts: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<Option<Vec<u8>>, String> {
    let made = instead(save, there, || data.get(slot, STORE, PLACE).map(|t| t.to_string()), starts);
    let (save, to) = made.map(Option::unzip).inspect_err(|_| data.returned(slot, None))?;
    data.returned(slot, to);
    Ok(save)
}

#[cfg(test)]
mod tests {
    use content::byml::{Dict, Document, Node};

    use super::*;

    const YARD: &str = "M8d61f8c2_Cellar";

    /// A save of the repository's.
    fn save(name: &str) -> Vec<u8> {
        let path = format!("{}/../../../games/oot/saves/{name}/slot_00/progress.sav", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(path).expect("a save of the repository's")
    }

    /// That save, made in `map` at a spot of its own.
    fn made_in(name: &str, map: &str) -> Vec<u8> {
        SavePlace { map: map.to_owned(), at: [1.0, 2.0, 3.0], turn: 0.5, room: -1 }
            .put(&save(name))
            .expect("a save there")
    }

    /// Start positions of the two maps the ages begin in.
    fn starts() -> Option<Vec<u8>> {
        let map = |name: &str, x: f32| {
            let three = |v: [f32; 3]| Node::Array(v.map(Node::Float).to_vec());
            let mut start = Dict::new();
            start.set("Rot", three([0.0; 3]));
            start.set("Trans", three([x, 0.0, 0.0]));
            let mut names = Dict::new();
            names.set(name, Node::Dict(start));
            Node::Dict(names)
        };
        let mut root = Dict::new();
        root.set("KokiriForest_Child", map("", 10.0));
        root.set("Market_Adult", map("LightPrelude", 20.0));
        Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().ok()
    }

    fn kept(map: &str, child: bool) -> Option<String> {
        let place = SavePlace { map: map.to_owned(), at: [-7.5, 0.1, 40.0], turn: -1.25, room: -1 };
        Some(Kept { place, child }.text())
    }

    /// The maps of the game's there are in these tests.
    fn games(map: &str) -> bool {
        ["KokiriForest_Child", "Market_Adult", "KakarikoVillage_Child", "KakarikoVillage_Adult"].contains(&map)
    }

    fn place(made: &Result<Option<(Vec<u8>, Returned)>, String>) -> (String, [f32; 3], bool) {
        let (d, to) = made.as_ref().expect("no error").as_ref().expect("sent elsewhere");
        let p = SavePlace::of(d).expect("a place");
        assert_eq!(p.map, to.to);
        (p.map, p.at, to.kept)
    }

    #[test]
    fn a_kept_place_is_read_as_it_was_written() {
        let text = kept("KakarikoVillage_Child", true).expect("text");
        let k = Kept::read(&text).expect("a place");
        assert_eq!((k.child, k.text()), (true, text));
        assert_eq!((k.place.at, k.place.turn), ([-7.5, 0.1, 40.0], -1.25));
        for bad in ["", "null", "{}", "[1]", r#"{"map": "A", "at": [1, 2], "turn": 0, "room": 0, "child": true}"#] {
            assert_eq!(Kept::read(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_save_whose_map_is_there_is_read_as_it_is() {
        let never = || panic!("nothing is read for it");
        let starts = || panic!("nor for it");
        // (a map of the game's is never doubted, whatever the list of maps says)
        assert_eq!(instead(&save("market-entrance"), |_| false, never, starts), Ok(None), "the game's own");
        assert_eq!(instead(&made_in("kokiri-start", YARD), |_| true, never, starts), Ok(None), "the mod is on");
        assert_eq!(instead(b"no save", |_| false, never, starts), Ok(None));
    }

    #[test]
    fn with_its_map_gone_a_save_starts_at_the_place_kept() {
        let d = made_in("kokiri-start", YARD);
        let made = instead(&d, games, || kept("KakarikoVillage_Child", true), starts);
        assert_eq!(place(&made), ("KakarikoVillage_Child".into(), [-7.5, 0.1, 40.0], true));
        assert_eq!(d, made_in("kokiri-start", YARD), "the save itself is as it was");
        assert_eq!(made.expect("made").expect("made").1.from, YARD);
    }

    #[test]
    fn with_no_usable_place_kept_it_starts_where_his_age_begins() {
        let child = ("KokiriForest_Child".to_owned(), [10.0, 0.0, 0.0], false);
        let adult = ("Market_Adult".to_owned(), [20.0, 0.0, 0.0], false);
        let d = made_in("kokiri-start", YARD);
        for (why, text) in [
            ("an older save", None),
            ("a file that says nothing", Some("{}".to_owned())),
            ("kept as the adult", kept("KakarikoVillage_Adult", false)),
            ("a map that is gone too", kept("Gone", true)),
            ("a mod's map", kept("M00000000_Cave", true)),
        ] {
            assert_eq!(place(&instead(&d, |m| games(m) || m == "M00000000_Cave", || text, starts)), child, "{why}");
        }
        assert_eq!(place(&instead(&made_in("humanbean-100", YARD), games, || None, starts)), adult);
        let none = instead(&d, games, || None, || None);
        assert!(none.as_ref().is_err_and(|why| why.contains(YARD)), "{none:?}");
    }

    #[test]
    fn what_the_player_is_told_fits_a_notice() {
        for (kept, child) in [(true, true), (false, true), (false, false)] {
            let r = Returned { from: YARD.into(), to: "A".into(), kept, child };
            let (text, long) = (r.told(Some("The cellar")), r.told(Some(&"x".repeat(90))));
            assert!(text.starts_with("The map of The cellar is gone, so Link is "), "{text}");
            assert!(long.chars().count() <= 130 && long.ends_with("keeps him here."), "{}", long.chars().count());
            assert!(r.told(None).starts_with("The map this save was made in is gone"));
        }
    }
}
