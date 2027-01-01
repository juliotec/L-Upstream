//! What a map of the mod's is like, and what its author says otherwise (`map`'s `like`, `sky`, `sound`, `camera`): one base,
//! and settings over it. Each setting is one that was seen to change the game. The hour is none: the parameter that looks like
//! it (`IsEnableTimerCounting`) stops nothing, in the game's own maps either (`world.holdTime` does).
//!
//! **The base** is a whole set: one of the game's maps, whose parameters are copied, or one of ours ([`BASES`]), whose
//! values are chosen here. What an author does not say is the base's; what they say stays as it is when the base changes.
//! The map's own `params` come last, over everything here.
//!
//! **Link's age** is three of a map's parameters. Every map of the game's that comes in two ages has the first one, which
//! makes him of that map's age as he arrives; a map without it (a dungeon both ages go to) leaves him as he is. It is no
//! setting: a map of a mod's never has them, whatever it is like, as he would stay so when he leaves it, in the player's own
//! save.

use super::declare::game_name_ok;
use super::outputs::GameFiles;
use super::{cut, str_field};
use crate::ainb::add::murmur3;
use crate::byml::{Dict, Document, Node};
use crate::json::Json;

/// What a map is like when its definition does not say.
pub const PLAIN: &str = "outside";
/// The base with nothing in it.
pub const NOTHING: &str = "nothing";
/// Our own bases, by the word `like` takes, and what each is. None is the name of a map of the game's.
pub const BASES: [(&str, &str); 3] = [
    (PLAIN, "a plain map under the sky, with a day and a night"),
    ("inside", "a plain room, with one light at every hour"),
    (NOTHING, "only what the game gives a map that says nothing: an even white light and a grey sky"),
];

/// What a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// One of these words.
    Words(&'static [&'static str]),
    /// The name of one of the game's maps.
    GameMap,
}

/// A setting of a map's: an override of its base's.
#[derive(Debug)]
pub struct Setting {
    /// Its key in the map's definition.
    pub key: &'static str,
    /// What it takes.
    pub takes: Takes,
    /// What it is, for the one who sets it.
    pub about: &'static str,
    /// What our bases say: `outside`'s and `inside`'s (`nothing` says none).
    ours: [&'static str; 2],
}

/// The settings, in the order an author reads them.
pub const SETTINGS: [Setting; 3] = [
    Setting {
        key: "sky",
        takes: Takes::GameMap,
        about: "The game's map whose sky, sun and light of each hour it has",
        ours: ["DeathMountainTrail_Child", "SageRoom"],
    },
    Setting {
        key: "sound",
        takes: Takes::GameMap,
        about: "The game's map whose sounds it has",
        ours: ["HyruleField_Child", "SageRoom"],
    },
    Setting {
        key: "camera",
        takes: Takes::Words(&["wide", "near"]),
        about: "How far the camera falls behind Link as he runs: as under the game's sky (wide), or as in its rooms (near)",
        ours: ["wide", "near"],
    },
];

/// The parameter a map's sound is, in its row of the map table too.
const SOUND: &str = "SoundSceneryName";
/// The parameter that says how a map is drawn, and the game's words for one under the sky and for a room, each written as
/// its hash.
const DRAWN: (&str, [&str; 2]) = ("RenderingMode", ["MainField", "Dungeon"]);
/// How far our own bases' world goes from its middle, in metres.
const WORLD: i32 = 1000;
/// Link's age: made the map's as he arrives; a child's then (true where left out), as the map changes and as a scene starts.
const AGE: [&str; 3] = ["IsForceSwitchChildOrAdult", "IsChildWhenChangeBanc", "IsChildWhenInitializingScene"];

/// What a map's definition is like: a word of [`BASES`], or the name of one of the game's maps.
pub(super) fn base_of(d: &Json) -> &str {
    str_field(d, "like").unwrap_or(PLAIN)
}

/// The game's map a definition is like, when it is like one.
pub(super) fn game_map(d: &Json) -> Option<&str> {
    Some(base_of(d)).filter(|b| ours(b).is_none())
}

/// Which of [`BASES`] a base is, when it is one of ours.
fn ours(base: &str) -> Option<usize> {
    BASES.iter().position(|(b, _)| *b == base)
}

/// What one of our bases says of a setting; `None` for a map of the game's, and for what the base leaves unset.
#[must_use]
pub fn said_by(base: &str, setting: &Setting) -> Option<&'static str> {
    setting.ours.get(ours(base)?).copied()
}

/// What a definition says of a setting; `None` when it leaves it to its base.
fn own<'d>(d: &'d Json, key: &str) -> Option<&'d str> {
    d.get(key)?.as_str()
}

/// What a map has for a setting: its own, else what our base says (the game's map's own is in its parameters already).
pub(super) fn of<'d>(d: &'d Json, key: &str) -> Option<&'d str> {
    own(d, key).or_else(|| said_by(base_of(d), SETTINGS.iter().find(|s| s.key == key)?))
}

/// What is wrong in a map's base or its settings.
///
/// # Errors
/// The first that is wrong, said with what it takes.
pub fn ok(d: &Json) -> Result<(), String> {
    let words = || BASES.map(|(b, _)| format!("\"{b}\"")).join(", ");
    if d.get("like").is_some() && !str_field(d, "like").is_some_and(game_name_ok) {
        return Err(format!(
            "a map's \"like\" is what it starts from: {} (\"{PLAIN}\" when left out), or the game's map whose sky, light \
             and rules it has (Market_Child)",
            words()
        ));
    }
    if let Some((b, _)) = BASES.iter().find(|(b, _)| base_of(d) != *b && base_of(d).eq_ignore_ascii_case(b)) {
        return Err(format!("a map's \"like\": {} is written \"{b}\"", cut(base_of(d), 40)));
    }
    let on = |p: &&&str| d.get("params").and_then(|own| own.get(p)).is_some_and(|v| v.as_bool() != Some(false));
    if let Some(key) = d.get("age").map(|_| "age").or_else(|| AGE.iter().find(on).copied()) {
        return Err(format!(
            "a map has no \"{key}\": Link keeps the age he comes in with. Changed by a map, it would stay so when he leaves, \
             in the player's own save"
        ));
    }
    for s in &SETTINGS {
        let Some(v) = d.get(s.key) else { continue };
        let (fits, takes) = match s.takes {
            Takes::Words(w) => (v.as_str().is_some_and(|v| w.contains(&v)), format!("one of {}", w.join(", "))),
            Takes::GameMap => {
                (v.as_str().is_some_and(game_name_ok), "the name of one of the game's maps (HyruleField_Child)".into())
            }
        };
        if !fits {
            return Err(format!("a map's \"{}\" is {takes}: {}. Left out, it is that of its \"like\"", s.key, s.about));
        }
        if let Some(param) = contradicted(d, s.key) {
            return Err(format!("a map's \"{}\" and its params' \"{param}\" say different things: keep one", s.key));
        }
    }
    if game_map(d).is_none() && d.get("bake").and_then(Json::as_bool) == Some(true) {
        return Err(format!(
            "a map's \"bake\": true is the baked light of the game's map it is like, and \"{}\" is none",
            base_of(d)
        ));
    }
    Ok(())
}

/// The parameter a definition's own `params` set otherwise than its setting `key` does.
fn contradicted(d: &Json, key: &str) -> Option<&'static str> {
    let params = d.get("params")?;
    let said = own(d, key)?;
    if key == "sound" {
        return params.get(SOUND).map(|_| SOUND);
    }
    let differs = |s: &(&'static str, bool, bool)| params.get(s.0).is_some_and(|v| v.as_bool() != Some(s.1));
    switches(key, said).into_iter().find(differs).map(|s| s.0)
}

/// The parameters a setting is, each on or off, and whether the game's maps say that by leaving it out. None for what is
/// taken from another map.
fn switches(key: &str, value: &str) -> Vec<(&'static str, bool, bool)> {
    match (key, value) {
        ("camera", v) => vec![("IsPlayerCameraWideMode", v == "wide", v != "wide")],
        _ => Vec::new(),
    }
}

/// The parameters one of our own bases starts with; `None` for a map of the game's.
pub(super) fn start(base: &str) -> Option<Dict> {
    let which = ours(base)?;
    let mut root = Dict::new();
    let Some(drawn) = DRAWN.1.get(which) else { return Some(root) };
    // (true in every map of the game's, one with no baked light too)
    for key in ["IsEnableBakeAO", "IsEnableBakeLight", "IsEnableBakeLightResource", "IsGenerateAutogenGameData"] {
        root.set(key, Node::Bool(true));
    }
    root.set(DRAWN.0, Node::UInt(murmur3(drawn.as_bytes())));
    for (key, side) in [("WorldAabbMax", WORLD), ("WorldAabbMin", -WORLD)] {
        let mut corner = Dict::new();
        for axis in ["X", "Y", "Z"] {
            corner.set(axis, Node::Int(side));
        }
        root.set(key, Node::Dict(corner));
    }
    if base == "inside" {
        // (how every room of the game's has its lamps' shadows)
        let mut shadows = Dict::new();
        shadows.set("UseJitteringAndBlurAtLDS", Node::Bool(true));
        root.set("SceneShadowSetting", Node::Dict(shadows));
    }
    Some(root)
}

/// The parameters of one of the game's maps, with what they take from their parents'.
pub(super) fn params_of(game: &dyn GameFiles, map: &str) -> Result<Dict, String> {
    let path = format!("Banc/GameBancParam/{map}.game__banc__GameBancParam.bgyml");
    let bytes = game.file(&path).ok_or_else(|| format!("the game has no map {map}"))?;
    let doc = Document::read(&bytes).map_err(|why| format!("{path} cannot be read: {why}"))?;
    let Some(Node::Dict(mut root)) = doc.root else { return Err(format!("{path} is no map's parameters")) };
    super::maps::with_parents(&mut root, Some(game))?;
    Ok(root)
}

/// A map's parameters, those of its base, with its settings.
pub(super) fn set(root: &mut Dict, d: &Json, game: Option<&dyn GameFiles>) -> Result<(), String> {
    super::sky::set(root, of(d, "sky"), game)?;
    for param in AGE {
        root.remove(param);
    }
    if let (Some(map), Some(game)) = (of(d, "sound"), game) {
        let theirs = params_of(game, map).map_err(|why| format!("its sound: {why}"))?;
        match theirs.get(SOUND) {
            Some(v) => root.set(SOUND, v.clone()),
            None => _ = root.remove(SOUND),
        }
    }
    for s in &SETTINGS {
        for (param, on, absent) in of(d, s.key).map(|v| switches(s.key, v)).unwrap_or_default() {
            if absent {
                root.remove(param);
            } else {
                root.set(param, Node::Bool(on));
            }
        }
    }
    Ok(())
}

/// What one of the game's maps says of each setting, `None` for one it does not say: what its author sees as the base's.
///
/// # Errors
/// The game has no such map, or its parameters cannot be read.
pub fn said_by_game(game: &dyn GameFiles, map: &str) -> Result<Vec<(&'static str, Option<String>)>, String> {
    let root = params_of(game, map)?;
    let on = |param: &str| match root.get(param) {
        Some(Node::Bool(on)) => Some(*on),
        _ => None,
    };
    let word = |yes: bool, a: &str, b: &str| Some(if yes { a } else { b }.to_owned());
    let of = |key: &str| match key {
        "camera" => word(on("IsPlayerCameraWideMode") == Some(true), "wide", "near"),
        _ => Some(map.to_owned()),
    };
    Ok(SETTINGS.iter().map(|s| (s.key, of(s.key))).collect())
}

/// What a map starts from, and what its author said otherwise: a line each.
#[must_use]
pub fn summary(d: &Json) -> [String; 2] {
    let own = |s: &Setting| own(d, s.key).map(|v| format!("{} {v}", s.key));
    let own: Vec<String> = SETTINGS.iter().filter_map(own).collect();
    let about = BASES.iter().find(|(b, _)| *b == base_of(d)).map_or("the game's map", |(_, about)| *about);
    [
        format!("it starts from {} ({about})", base_of(d)),
        if own.is_empty() { "no setting of your own over it".to_owned() } else { format!("yours: {}", own.join(", ")) },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(text: &str) -> Json {
        crate::json::parse(text.as_bytes()).expect("JSON")
    }

    fn params(text: &str) -> Dict {
        let d = j(text);
        ok(&d).unwrap_or_else(|e| panic!("{text}: {e}"));
        let mut root = start(base_of(&d)).unwrap_or_default();
        set(&mut root, &d, None).unwrap();
        root
    }

    fn on(root: &Dict, key: &str) -> Option<bool> {
        root.get(key).map(|v| matches!(v, Node::Bool(true)))
    }

    #[test]
    fn a_map_that_names_no_base_is_plain_and_leaves_links_age_alone() {
        let root = params("{}");
        assert_eq!(AGE.map(|p| on(&root, p)), [None; 3]);
        assert_eq!(on(&root, "IsPlayerCameraWideMode"), Some(true));
        assert!(root.get("RenderingMode").is_some());
        let room = params(r#"{"like": "inside"}"#);
        assert_eq!(on(&room, "IsPlayerCameraWideMode"), None);
    }

    #[test]
    fn nothing_says_nothing_and_an_override_is_over_any_base() {
        assert_eq!(params(r#"{"like": "nothing"}"#).iter().count(), 0);
        for base in ["outside", "inside", "nothing", "KakarikoVillage_Child"] {
            let root = params(&format!(r#"{{"like": "{base}", "camera": "wide"}}"#));
            assert_eq!(on(&root, "IsPlayerCameraWideMode"), Some(true), "{base}");
        }
    }

    /// A map of one age is copied without what makes Link of it, and no definition puts that back.
    #[test]
    fn no_map_changes_links_age() {
        for base in ["KakarikoVillage_Child", "KakarikoVillage_Adult"] {
            let mut root = Dict::new();
            for p in AGE {
                root.set(p, Node::Bool(true));
            }
            set(&mut root, &j(&format!(r#"{{"like": "{base}"}}"#)), None).unwrap();
            assert_eq!(AGE.map(|p| on(&root, p)), [None; 3], "{base}");
        }
        let params = AGE.map(|p| (p, format!(r#"{{"params": {{"{p}": true}}}}"#)));
        let ages = ["both", "child", "adult", "none"].map(|a| ("age", format!(r#"{{"age": "{a}"}}"#)));
        for (key, text) in ages.iter().chain(&params) {
            let said = ok(&j(text)).expect_err(text);
            assert!(said.contains(key) && said.contains("in the player's own save"), "{text}: {said}");
        }
    }

    #[test]
    fn what_is_refused_says_what_it_takes() {
        for (text, why) in [
            (r#"{"like": 3}"#, "\"outside\", \"inside\", \"nothing\""),
            (r#"{"like": "Inside"}"#, "is written \"inside\""),
            (r#"{"camera": "far"}"#, "one of wide, near"),
            (r#"{"sound": "a/b"}"#, "one of the game's maps"),
            (r#"{"bake": true}"#, "\"outside\" is none"),
            (r#"{"camera": "wide", "params": {"IsPlayerCameraWideMode": false}}"#, "IsPlayerCameraWideMode"),
            (r#"{"sound": "SageRoom", "params": {"SoundSceneryName": "x"}}"#, "SoundSceneryName"),
        ] {
            let said = ok(&j(text)).expect_err(text);
            assert!(said.contains(why), "{text}: {said}");
        }
        for text in [
            r#"{"camera": "wide", "params": {"IsPlayerCameraWideMode": true}}"#,
            r#"{"params": {"IsForceSwitchChildOrAdult": false}}"#,
            r#"{"like": "inside", "params": {"IsPlayerCameraWideMode": true, "SoundSceneryName": "x"}}"#,
            r#"{"like": "Market_Child", "bake": true}"#,
        ] {
            ok(&j(text)).unwrap_or_else(|e| panic!("{text}: {e}"));
        }
    }
}
