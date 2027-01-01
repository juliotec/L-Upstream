//! What a mod's exits and entrances would do wrong in the game, and what of its is in no map, said as its outputs are made (the log's `content:` lines):
//! nothing here stops them.

use std::collections::{BTreeMap, BTreeSet};

use super::declare::map_files;
use super::outputs::{GameFiles, numbers};
use super::{Content, Decl, Kind, str_field};
use crate::json::Json;

/// Entrances always there that may be near each other (the game holds about five of them, its own counted).
const ALWAYS: usize = 4;
/// How near that is, in metres: no map of the game's has more than five of its own entrances within this of each other, and
/// one with eleven was seen to freeze at arrivals. The game's own number was not read from its code.
const NEAR: f64 = 60.0;
/// The declarations of one wrong map a line names.
const NAMED: usize = 5;

fn far(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// Where a declaration of a position is.
fn at(e: &Decl) -> [f64; 3] {
    numbers(e.json.get("position"), 1.0, 0.0)
}

impl Content {
    /// The declarations that are in no map, a line a map: one of the mod's own named by its id where a script gives its
    /// name, or one the game (`files`) has no file of. Without the game's files only the first are known.
    #[must_use]
    pub fn map_notes(&self, files: Option<&dyn GameFiles>) -> Vec<String> {
        let mut lost: Vec<(String, Vec<String>)> = Vec::new();
        for e in self.decls.iter().filter(|e| !e.made && !matches!(e.kind, Kind::Map | Kind::Entrance | Kind::Exit)) {
            let Some(map) = str_field(&e.json, "map") else { continue };
            let own = self.decls.iter().any(|m| m.kind == Kind::Map && m.name == map);
            // (another mod's is that mod's to have)
            if own || super::word_of(map).is_some_and(|w| w != self.word) {
                continue;
            }
            let age = str_field(&e.json, "age");
            let there = |f: &dyn GameFiles| {
                ["static", "dynamic"].iter().any(|l| map_files(map, age, Some(l)).iter().any(|file| f.has(file)))
            };
            let why = match files.filter(|f| f.reads_files()) {
                Some(f) if there(f) => continue,
                Some(_) => format!("the game has no map {map}{}", self.own_map_hint(map)),
                None if !self.own_map_hint(map).is_empty() => {
                    format!("no map is named {map}{}", self.own_map_hint(map))
                }
                None => continue,
            };
            let id = if e.id.is_empty() { &e.name } else { &e.id };
            let who = format!("{} {id}", e.kind.name());
            match lost.iter_mut().find(|(w, _)| *w == why) {
                Some((_, all)) => all.push(who),
                None => lost.push((why, vec![who])),
            }
        }
        let line = |(why, who): (String, Vec<String>)| {
            let more = who.len().saturating_sub(NAMED);
            let more = if more == 0 { String::new() } else { format!(" and {more} more") };
            format!("{}{more}: not in the game: {why}", who[..who.len().min(NAMED)].join(", "))
        };
        lost.into_iter().map(line).collect()
    }

    /// What to write for a map of the mod's own that `map` is the id of, where the game's name for it goes; "" for none.
    pub(super) fn own_map_hint(&self, map: &str) -> String {
        let own = self.decls.iter().find(|m| m.kind == Kind::Map && m.id.eq_ignore_ascii_case(map));
        own.map_or_else(String::new, |m| format!(": in a script, the mod's own map \"{}\" is \"{}\"", m.id, m.name))
    }

    /// Exits that would take Link again as he arrives, and entrances too many to be there at once.
    #[must_use]
    pub fn way_notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let entrances: Vec<&Decl> = self.decls.iter().filter(|e| e.kind == Kind::Entrance).collect();
        for (exit, e) in self.exits().zip(self.decls.iter().filter(|e| e.kind == Kind::Exit)) {
            for x in &entrances {
                let there = self
                    .arrival(&x.id)
                    .is_some_and(|a| exit.maps.iter().flatten().any(|m| a.maps.iter().flatten().any(|n| n == m)));
                if there && exit.holds_link(at(x)) {
                    out.push(format!(
                        "content.exit {}: the entrance {} is inside its box: Link arrives in it, and it takes him only once \
                         he has stepped out of it and in again",
                        e.id, x.id
                    ));
                }
            }
        }
        let always: Vec<&Decl> =
            entrances.iter().copied().filter(|e| e.json.get("always") == Some(&Json::Bool(true))).collect();
        // (each map of the game's apart: an entrance of both ages is in two, a child's and an adult's of one are never there
        // together)
        let mut by_map: BTreeMap<String, Vec<&Decl>> = BTreeMap::new();
        for e in &always {
            let maps = self.arrival(&e.id).map(|a| a.maps).unwrap_or_default();
            for m in maps.into_iter().flatten().collect::<BTreeSet<_>>() {
                by_map.entry(m).or_default().push(e);
            }
        }
        for (map, list) in &by_map {
            let counts = list.iter().map(|e| (e, list.iter().filter(|x| far(at(x), at(e)) <= NEAR).count()));
            if let Some((e, near)) = counts.filter(|(_, n)| *n > ALWAYS).max_by_key(|(_, n)| *n) {
                out.push(format!(
                    "content.entrance {}: {near} entrances that are always there are within {NEAR:.0} m of it in {map}: the \
                     game holds about five, its own counted, and an arrival at a later one never starts",
                    e.id
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game of one map, its two ages' files and a map of no age.
    struct Maps;
    impl GameFiles for Maps {
        fn model_of(&self, name: &str) -> Result<super::super::GameModel, String> {
            Err(name.to_owned())
        }
        fn file(&self, path: &str) -> Option<Vec<u8>> {
            let of = |n: &str| path.starts_with(&format!("Banc/{n}/{n}_")) || path.contains(&format!("/{n}_Dynamic"));
            ["Field_Child", "Field_Adult", "Shrine"].iter().any(|n| of(n)).then(Vec::new)
        }
        fn schedule_of(&self, actor: &str) -> Result<super::super::GameSchedule, String> {
            Err(actor.to_owned())
        }
        fn animations_of(&self, actor: &str) -> Result<Vec<String>, String> {
            Err(actor.to_owned())
        }
        fn plays(&self, _: &[String], _: &[&str]) -> bool {
            false
        }
    }

    #[test]
    fn what_is_in_no_map_is_said_with_the_name_to_write() {
        let mut c = Content::new("a/b", "");
        let town = c.declare("map", br#"{"id": "Town", "like": "Shrine"}"#).unwrap();
        let mut place = |id: &str, map: &str, age: &str| {
            let def = format!(
                r#"{{"id": "{id}", "map": "{map}", "age": "{age}", "actor": "Obj_Pot", "position": [0, 0, 0]}}"#
            );
            c.declare("place", def.as_bytes()).unwrap();
        };
        // (a map of the game's, the mod's own by its name, another mod's)
        place("A", "Field", "both");
        place("B", "Shrine", "none");
        place("C", &town, "none");
        place("D", "M0badcafe_Hall", "none");
        assert_eq!(c.map_notes(Some(&Maps)), [""; 0]);
        assert_eq!(c.map_notes(None), [""; 0]);
        let mut place = |id: &str, map: &str| {
            let def = format!(
                r#"{{"id": "{id}", "map": "{map}", "age": "none", "actor": "Obj_Pot", "position": [0, 0, 0]}}"#
            );
            c.declare("place", def.as_bytes()).unwrap();
        };
        for n in 0..7 {
            place(&format!("P{n}"), "Town");
        }
        place("Q", "Feild");
        let said = c.map_notes(Some(&Maps));
        let hint = format!("in a script, the mod's own map \"Town\" is \"{town}\"");
        assert_eq!(
            said,
            [
                format!(
                    "place P0, place P1, place P2, place P3, place P4 and 2 more: not in the game: the game has no map \
                     Town: {hint}"
                ),
                "place Q: not in the game: the game has no map Feild".to_owned(),
            ]
        );
        // (without the game, as `mod check` is: its own maps alone are known)
        let said = c.map_notes(None);
        assert!(said.len() == 1 && said[0].ends_with(&format!("no map is named Town: {hint}")), "{said:?}");
    }

    #[test]
    fn an_exit_over_its_entrance_and_too_many_entrances_are_said() {
        let mut c = Content::new("a/b", "");
        let mut add = |kind: &str, def: &str| c.declare(kind, def.as_bytes()).unwrap();
        let gate = add("entrance", r#"{"id": "Gate", "map": "M", "age": "child", "position": [5, 1, 0]}"#);
        add(
            "exit",
            &format!(
                r#"{{"id": "Out", "map": "M", "age": "child", "center": [5, 1, 0], "size": [4, 4, 4], "to": "{gate}"}}"#
            ),
        );
        for n in 0..5 {
            add(
                "entrance",
                &format!(r#"{{"id": "E{n}", "map": "M", "age": "adult", "position": [{n}, 0, 0], "always": true}}"#),
            );
        }
        // (four of the other age beside them, out of the exit's box: not counted with them)
        for n in 0..4 {
            add(
                "entrance",
                &format!(r#"{{"id": "C{n}", "map": "M", "age": "child", "position": [{n}, 0, 10], "always": true}}"#),
            );
        }
        let said = c.way_notes();
        assert_eq!(said.len(), 2, "{said:#?}");
        assert!(said[0].contains("the entrance Gate is inside its box"), "{}", said[0]);
        assert_eq!(
            said[1],
            "content.entrance E4: 5 entrances that are always there are within 60 m of it in M_Adult: the game holds \
             about five, its own counted, and an arrival at a later one never starts"
        );
    }

    #[test]
    fn an_entrance_of_both_ages_is_counted_in_each_map_apart() {
        let mut c = Content::new("a/b", "");
        let mut add = |def: String| c.declare("entrance", def.as_bytes()).unwrap();
        add(r#"{"id": "All", "map": "M", "age": "both", "position": [0, 0, 0], "always": true}"#.to_owned());
        for (n, age) in ["child", "child", "adult", "adult"].into_iter().enumerate() {
            add(format!(r#"{{"id": "E{n}", "map": "M", "age": "{age}", "position": [{n}, 0, 0], "always": true}}"#));
        }
        // (three in each map, though five are near: no line)
        assert!(c.way_notes().is_empty(), "{:#?}", c.way_notes());
    }
}
