//! The day of a map of the mod's that has no baked light (`map`'s `bake: false`).
//!
//! The light a field's water throws on what is in it is a million at noon, as the game has it for its baked light. With
//! none, what is under water burns out, and is a white sheet from afar. So such a map has a world manager of its own over
//! the game's, with the game's hours and the game's palettes, but for that one value.

use std::collections::BTreeMap;

use super::outputs::GameFiles;
use crate::byml::{Dict, Document, Node};

/// The palettes, and the tables of their hours, are in this pack; a world manager is a file of its own.
const PALETTES: &str = "Pack/EnvPalette.pack.zs";
/// A world manager's tables of its palettes' hours: a clear day's, a cloudy one's.
const TABLES: [&str; 2] = ["BasePalette_Bluesky", "BasePalette_Cloudy"];
/// Its tables in place of those once a flag of the story is set, a list.
const BY_FLAG: &str = "ConditionEnvTimePalette";
/// A table's list of hours, each with its palette.
const HOURS: &str = "TimeTableArray";
/// A palette's light of the water on what is in it.
const WATER: &str = "CausticsIntensity";
/// How much of it a map without baked light keeps: a noon's million becomes the 100 of the game's water dungeons, which
/// showed on Link in the game without burning him out (1,000 left his hands white, 0 shows no light).
const KEPT: f64 = 0.0001;
/// As many parents as a document may have.
const PARENTS: usize = 16;

/// The files of a map's own world manager, and its name for the map's parameters.
pub(super) type World = (String, Vec<(String, Node)>);

/// The own world manager of the map `name`, over the game's `world`. None when that one has no hours (a dungeon's, whose
/// one palette has no such light).
pub(super) fn without_bake(game: &dyn GameFiles, world: &str, name: &str) -> Result<Option<World>, String> {
    let pack = game.file(PALETTES).unwrap_or_default();
    let files =
        Files { game, pack: crate::sarc::members(&pack).into_iter().flatten().map(|m| (m.name, m.data)).collect() };
    files.doc(world)?;
    let mut made: BTreeMap<String, Node> = BTreeMap::new();
    let mut own = over(world);
    for key in TABLES {
        if let Some(theirs) = files.value(world, key)? {
            own.set(key, files.day(&theirs, name, &mut made)?);
        }
    }
    if let Some(Node::Array(mut list)) = files.value(world, BY_FLAG)? {
        for (key, table) in list.iter_mut().filter_map(Node::as_dict_mut).flat_map(Dict::iter_mut) {
            if TABLES.iter().any(|t| t.as_bytes() == key) {
                *table = files.day(table, name, &mut made)?;
            }
        }
        own.set(BY_FLAG, Node::Array(list));
    }
    if made.is_empty() {
        return Ok(None);
    }
    let path = format!("WorldMgr/WorldParam/{name}.game__wm__WorldParam");
    made.insert(format!("{path}.bgyml"), Node::Dict(own));
    Ok(Some((format!("Work/{path}.gyml"), made.into_iter().collect())))
}

/// A document that is its parent's but for what is set in it.
fn over(parent: &str) -> Dict {
    let mut d = Dict::new();
    d.set("$parent", Node::string(parent));
    d
}

/// A document's own name, without its folder and its kind.
fn short(work: &str) -> &str {
    work.rsplit('/').next().and_then(|n| n.split('.').next()).unwrap_or_default()
}

struct Files<'a> {
    game: &'a dyn GameFiles,
    pack: BTreeMap<&'a [u8], &'a [u8]>,
}

impl Files<'_> {
    /// The document `Work/<path>.gyml`: `<path>.bgyml`, in the pack or a file.
    fn doc(&self, work: &str) -> Result<Node, String> {
        let path = work.strip_prefix("Work/").and_then(|p| p.strip_suffix(".gyml"));
        let path = format!("{}.bgyml", path.ok_or_else(|| format!("{work} is no document's name"))?);
        let read = |b: &[u8]| Document::read(b).ok().and_then(|d| d.root);
        match self.pack.get(path.as_bytes()) {
            Some(b) => read(b),
            None => self.game.file(&path).and_then(|b| read(&b)),
        }
        .ok_or_else(|| format!("the game's {path} cannot be read"))
    }

    /// A value the document has, or the nearest of its parents; one the game does not have has none (Hyrule Field's
    /// world names one).
    fn value(&self, work: &str, key: &str) -> Result<Option<Node>, String> {
        let mut at = work.to_owned();
        for _ in 0..PARENTS {
            let Ok(d) = self.doc(&at) else { return Ok(None) };
            if let Some(v) = d.get(key) {
                return Ok(Some(v.clone()));
            }
            match d.get("$parent").and_then(Node::text) {
                Some(parent) => at = parent.to_owned(),
                None => return Ok(None),
            }
        }
        Err(format!("{work} has over {PARENTS} parents"))
    }

    /// The map's own table of the hours of the game's `table`, each with a palette of its own over the game's. A world
    /// says it has none of a kind by an empty name, which is given back.
    fn day(&self, table: &Node, name: &str, made: &mut BTreeMap<String, Node>) -> Result<Node, String> {
        let Some(of) = table.text().filter(|t| !t.is_empty()) else { return Ok(table.clone()) };
        let mut hours = self.doc(of)?;
        // (the hours may be its parent's: Hyrule Field's first ones are)
        if let (None, Some(list)) = (hours.get(HOURS), self.value(of, HOURS)?) {
            hours.as_dict_mut().ok_or_else(|| format!("{of} is no table"))?.set(HOURS, list);
        }
        let list = hours.get_mut(HOURS).and_then(Node::as_array_mut);
        for hour in list.ok_or_else(|| format!("{of} has no hours"))?.iter_mut().filter_map(Node::as_dict_mut) {
            let Some(theirs) = hour.get("EnvPalette").and_then(Node::text).map(str::to_owned) else { continue };
            self.doc(&theirs)?;
            let Some(light) = self.value(&theirs, WATER)?.as_ref().and_then(Node::as_f64) else { continue };
            let path = format!("WorldMgr/ResEnvPalette/{name}_{}.game__wm__ResEnvPalette", short(&theirs));
            hour.set("EnvPalette", Node::string(&format!("Work/{path}.gyml")));
            let mut palette = over(&theirs);
            palette.set(WATER, Node::Float((light * KEPT) as f32));
            made.insert(format!("{path}.bgyml"), Node::Dict(palette));
        }
        let path = format!("WorldMgr/ResEnvPaletteTimeTable/{name}_{}.game__wm__ResEnvPaletteTimeTable", short(of));
        made.insert(format!("{path}.bgyml"), hours);
        Ok(Node::string(&format!("Work/{path}.gyml")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rom(Vec<(String, Vec<u8>)>);

    impl GameFiles for Rom {
        fn model_of(&self, _: &str) -> Result<crate::plan::outputs::GameModel, String> {
            unreachable!()
        }
        fn file(&self, path: &str) -> Option<Vec<u8>> {
            self.0.iter().find(|(p, _)| p == path).map(|(_, b)| b.clone())
        }
        fn schedule_of(&self, _: &str) -> Result<crate::plan::outputs::GameSchedule, String> {
            unreachable!()
        }
        fn animations_of(&self, _: &str) -> Result<Vec<String>, String> {
            unreachable!()
        }
        fn plays(&self, _: &[String], _: &[&str]) -> bool {
            unreachable!()
        }
    }

    #[test]
    fn a_map_without_baked_light_keeps_the_games_hours_with_less_of_the_waters_light() {
        let bytes = |n: &Node| Document { big_endian: false, version: 7, root: Some(n.clone()) }.write().unwrap();
        let dict = |kv: &[(&str, Node)]| {
            let mut d = Dict::new();
            for (k, v) in kv {
                d.set(*k, v.clone());
            }
            Node::Dict(d)
        };
        let text = Node::string;
        let world = |of: &str| format!("Work/WorldMgr/WorldParam/{of}.game__wm__WorldParam.gyml");
        let table =
            |of: &str| format!("Work/WorldMgr/ResEnvPaletteTimeTable/{of}.game__wm__ResEnvPaletteTimeTable.gyml");
        let palette = |of: &str| format!("Work/WorldMgr/ResEnvPalette/{of}.game__wm__ResEnvPalette.gyml");
        let file = |work: &str| work.trim_start_matches("Work/").replace(".gyml", ".bgyml");
        let hour = |h: i32, of: &str| dict(&[("Hour", Node::Int(h)), ("EnvPalette", text(&palette(of)))]);
        let hours = |of: Vec<Node>| bytes(&dict(&[(HOURS, Node::Array(of))]));
        let pack = crate::sarc::build(&[
            (&*file(&table("Clear")), &*hours(vec![hour(12, "Noon"), hour(21, "Night")])),
            (&*file(&table("Later")), &*bytes(&dict(&[("$parent", text(&table("Clear")))]))),
            (&*file(&palette("Noon")), &*bytes(&dict(&[("$parent", text(&palette("Main")))]))),
            (&*file(&palette("Main")), &*bytes(&dict(&[(WATER, Node::Float(1e6)), ("Exposure", Node::Float(14.0))]))),
            (&*file(&palette("Night")), &*bytes(&dict(&[("Exposure", Node::Float(2.0))]))),
        ])
        .unwrap();
        let flag = |of: &str| dict(&[("BasePalette_Bluesky", text(&table(of))), ("GameDataCondition", text("Seen"))]);
        let of = |name: &str, kv: &[(&str, Node)]| (file(&world(name)), bytes(&dict(kv)));
        let rom = Rom(vec![
            of("Ridge", &[("$parent", text(&world("Hills")))]),
            of("Hills", &[("BasePalette_Bluesky", text(&table("Clear"))), ("BasePalette_Cloudy", text(""))]),
            of("Field", &[("$parent", text(&world("Gone"))), (BY_FLAG, Node::Array(vec![flag("Later")]))]),
            of("Temple", &[("DefaultEnvPalette", text(&palette("Noon")))]),
            of("Lost", &[("BasePalette_Bluesky", text("Work/Gone.gyml"))]),
            (PALETTES.to_owned(), pack),
        ]);
        let made = |of: &str| without_bake(&rom, &world(of), "M1_Ledge");
        let at = |files: &[(String, Node)], work: &str| {
            files.iter().find(|(p, _)| *p == file(work)).unwrap_or_else(|| panic!("{work} is not made")).1.clone()
        };
        let noon = dict(&[("$parent", text(&palette("Noon"))), (WATER, Node::Float(100.0))]);

        // its hours are its parent's: the game's, but for the palette that has such a light
        let (own, files) = made("Ridge").unwrap().expect("a world of its own");
        assert_eq!(own, world("M1_Ledge"));
        let clear = text(&table("M1_Ledge_Clear"));
        assert_eq!(
            at(&files, &own),
            dict(&[
                ("$parent", text(&world("Ridge"))),
                ("BasePalette_Bluesky", clear),
                ("BasePalette_Cloudy", text(""))
            ])
        );
        let list = Node::Array(vec![hour(12, "M1_Ledge_Noon"), hour(21, "Night")]);
        assert_eq!(at(&files, &table("M1_Ledge_Clear")), dict(&[(HOURS, list.clone())]));
        assert_eq!(at(&files, &palette("M1_Ledge_Noon")), noon);
        assert_eq!(files.len(), 3);

        // a field whose hours are by a flag and their table's parent's, and whose own parent the game does not have
        let (own, files) = made("Field").unwrap().expect("a world of its own");
        let later = dict(&[("$parent", text(&table("Clear"))), (HOURS, list)]);
        assert_eq!(at(&files, &table("M1_Ledge_Later")), later);
        let list = Node::Array(vec![flag("M1_Ledge_Later")]);
        assert_eq!(at(&files, &own), dict(&[("$parent", text(&world("Field"))), (BY_FLAG, list)]));
        assert_eq!(at(&files, &palette("M1_Ledge_Noon")), noon);

        assert!(made("Temple").unwrap().is_none(), "one palette, and no hours");
        assert!(made("Lost").unwrap_err().contains("cannot be read"));
        assert!(made("None").unwrap_err().contains("cannot be read"));
    }
}
