//! The "Map" panel in Blender (`mod catalog --open FILE.blend`): what a map starts from and its settings, picked from lists.
//! All it shows is made here of the settings' own table ([`content::plan::settings`]); `blender/settings.py` draws it, and
//! writes the scene's custom properties that `mod map` reads.

use build_assets::romfs::Romfs;
use content::plan::settings::{self, BASES, NOTHING, SETTINGS, Setting, Takes};
use content::plan::{GameFiles, GameModel, GameSchedule};
use serde_json::{Map, Value, json};

use crate::cmd::data::Reader;
use crate::error::Result;

/// Where the maps' parameters are.
const PARAMS: &str = "Banc/GameBancParam";
const PARAMS_END: &str = ".game__banc__GameBancParam.bgyml";

/// What the panel shows, with the maps of the author's game when there is one.
pub(crate) fn said(game: Option<&dyn Romfs>) -> Result<Value> {
    let Some(romfs) = game else { return Ok(describe(None, &[])) };
    let reader = Reader::new(romfs)?;
    let maps = maps_of(&reader);
    Ok(describe(Some(&Files(reader.into())), &maps))
}

/// The game's maps, by name.
fn maps_of(reader: &Reader<'_>) -> Vec<String> {
    let name = |p: &String| Some(p.rsplit('/').next()?.strip_suffix(PARAMS_END)?.to_owned());
    let mut maps: Vec<String> = reader.under(PARAMS).iter().filter_map(name).collect();
    maps.sort();
    maps
}

/// A word as a list shows it.
fn shown(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|first| first.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A setting's value as a list shows it.
fn value_shown(setting: &Setting, value: &str) -> String {
    match (setting.takes, value) {
        (Takes::GameMap, map) => map.to_owned(),
        (_, word) => shown(word),
    }
}

/// What the panel shows: the bases, the settings with what each takes, the game's maps, and what each base says of each
/// setting.
fn describe(game: Option<&dyn GameFiles>, maps: &[String]) -> Value {
    let from = |said: Option<&str>, s: &Setting| match said {
        Some(said) => format!("From the base: {}", value_shown(s, said)),
        None => "From the base: not set".to_owned(),
    };
    let mut says = Map::new();
    for (base, _) in BASES {
        let of = |s: &Setting| match settings::said_by(base, s) {
            None if base == NOTHING => "Not set".to_owned(),
            said => from(said, s),
        };
        says.insert(base.to_owned(), SETTINGS.iter().map(|s| (s.key.to_owned(), json!(of(s)))).collect());
    }
    for map in maps {
        // (one that cannot be read says nothing, and can be picked all the same)
        let Some(said) = game.and_then(|g| settings::said_by_game(g, map).ok()) else { continue };
        let of = said.iter().zip(&SETTINGS).map(|((k, v), s)| ((*k).to_owned(), json!(from(v.as_deref(), s))));
        says.insert(map.clone(), of.collect());
    }
    let values = |s: &Setting| -> Vec<Value> {
        let one = |v: &str| json!({"value": v, "name": value_shown(s, v), "about": s.about});
        match s.takes {
            Takes::Words(w) => w.iter().map(|v| one(v)).collect(),
            Takes::GameMap => Vec::new(),
        }
    };
    let of = |s: &Setting| {
        json!({"key": s.key, "shown": shown(s.key), "about": s.about, "values": values(s),
               "maps": s.takes == Takes::GameMap})
    };
    json!({
        "bases": BASES.map(|(b, about)| json!({"name": b, "shown": shown(b), "about": shown(about)})),
        "settings": SETTINGS.iter().map(of).collect::<Vec<_>>(),
        "says": says,
        "maps": maps,
        "unknown": "From the base",
    })
}

/// The game's files, for what a map of the game's says of itself.
struct Files<'r>(std::cell::RefCell<Reader<'r>>);

impl GameFiles for Files<'_> {
    fn file(&self, path: &str) -> Option<Vec<u8>> {
        self.0.borrow_mut().read(path).ok()
    }
    fn model_of(&self, name: &str) -> std::result::Result<GameModel, String> {
        Err(format!("{name} is not read here"))
    }
    fn schedule_of(&self, actor: &str) -> std::result::Result<GameSchedule, String> {
        Err(format!("{actor} is not read here"))
    }
    fn animations_of(&self, actor: &str) -> std::result::Result<Vec<String>, String> {
        Err(format!("{actor} is not read here"))
    }
    fn plays(&self, _: &[String], _: &[&str]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_has_every_setting_and_what_each_base_says() {
        let d = describe(None, &["Market_Child".to_owned()]);
        assert_eq!(d["bases"].as_array().map(Vec::len), Some(BASES.len()));
        assert_eq!(d["bases"][0]["name"], settings::PLAIN);
        for s in &SETTINGS {
            let at = d["settings"].as_array().and_then(|l| l.iter().find(|e| e["key"] == s.key)).expect("its row");
            let words = at["values"].as_array().map_or(0, Vec::len);
            assert!(if s.takes == Takes::GameMap { words == 0 && at["maps"] == true } else { words > 1 }, "{at}");
            assert_eq!(d["says"]["nothing"][s.key], "Not set");
            let said = d["says"]["outside"][s.key].as_str().unwrap_or_default();
            assert!(said.starts_with("From the base: ") && !said.ends_with("not set"), "{said}");
        }
        assert_eq!(d["says"]["outside"]["camera"], "From the base: Wide");
        // (a map whose parameters are not there is in the list, and the panel says no more of it)
        assert_eq!((&d["maps"][0], &d["says"]["Market_Child"]), (&json!("Market_Child"), &Value::Null));
    }
}
