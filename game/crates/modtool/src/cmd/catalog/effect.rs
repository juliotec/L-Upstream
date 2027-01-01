//! The game's particle effects (`Effect/`): sparks, dust, smoke, magic. Each by the name `gfx.particles` takes, with its
//! parts (emitters), what draws them and the pictures they use. A file holds many effects, and the game finds one only
//! while a file of it is loaded: those of the files the list `StaticEsetb` names everywhere, the others where their file is.

use std::collections::{BTreeMap, BTreeSet};

use content::assets::effect_read::{self, Effect};
use serde_json::{Value, json};

use super::kind::{Game, Kind, Row, To, file, noted};

/// The effects.
pub(crate) struct Effects;

const FOLDER: (&str, &str) = ("game/effects", ".json");
const END: &str = ".vsetb.byml.zs";

/// What an effect file is called in the game's lists: its name up to the first dot.
fn stem(path: &str) -> &str {
    path.rsplit('/').next().and_then(|n| n.split('.').next()).unwrap_or_default()
}

/// The files loaded in every map, by their names. None when the game's list doesn't read: said in no row then.
fn everywhere(game: &mut Game<'_>) -> Option<BTreeSet<String>> {
    let list = game.reader.under("Effect").into_iter().find(|f| f.starts_with("Effect/EffectFileInfo."))?;
    let doc = game.reader.byml(&list).ok()?;
    Some(doc["StaticEsetb"].as_array()?.iter().filter_map(Value::as_str).map(|n| stem(n).to_owned()).collect())
}

/// Whether `gfx.particles.replace` takes `name` as the effect to play.
fn playable(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_graphic())
        && !name.contains('*')
        && !name.starts_with("@Blank")
}

/// The effects of a file, each by its name, or why it doesn't read.
type Each = Vec<(String, Result<Effect, String>)>;

fn effects(game: &mut Game<'_>, from: &str) -> Result<Each, String> {
    let b = game.file(from)?;
    let all = effect_read::read(&b).map_err(|e| format!("not read: {e}"))?;
    Ok(all.into_iter().map(|(name, e)| (name, e.map_err(|e| format!("not read: {e}")))).collect())
}

/// The pictures `effect` draws with that have a name, each once.
fn pictures(effect: &Effect) -> BTreeSet<&str> {
    effect.emitters.iter().flat_map(|e| &e.pictures).map(String::as_str).filter(|p| !p.starts_with('#')).collect()
}

impl Kind for Effects {
    fn name(&self) -> &'static str {
        "effect"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[FOLDER]
    }

    fn writer(&self) -> u32 {
        1
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let everywhere = everywhere(game);
        let always = |f: &str| everywhere.as_ref().is_some_and(|e| e.contains(f));
        let mut rows: BTreeMap<String, Row> = BTreeMap::new();
        for from in game.reader.under("Effect").into_iter().filter(|f| f.ends_with(END)) {
            let of = stem(&from).to_owned();
            let all = match effects(game, &from) {
                Ok(all) => all,
                Err(why) => {
                    rows.insert(from.clone(), Row { name: from.clone(), from, unread: Some(why), ..Row::default() });
                    continue;
                }
            };
            for (name, e) in all {
                let e = match e {
                    Ok(e) => e,
                    // (one with no name is told by its file's; one another file has too is read from there)
                    Err(why) => {
                        let name = if name.starts_with('#') { format!("{of}/{name}") } else { name };
                        let bad = Row { name: name.clone(), from: from.clone(), unread: Some(why), ..Row::default() };
                        rows.entry(name).or_insert(bad);
                        continue;
                    }
                };
                if rows.get(&e.name).is_some_and(|r| r.unread.is_some()) {
                    rows.remove(&e.name);
                }
                let row = rows.entry(e.name.clone()).or_default();
                // (the same effect in several files: read from one that is always loaded, when there is one)
                if row.name.is_empty() || (always(&of) && !always(stem(&row.from))) {
                    row.name.clone_from(&e.name);
                    row.from.clone_from(&from);
                    row.files = vec![file(FOLDER.0, &e.name, FOLDER.1)];
                    row.about.insert("parts".to_owned(), json!(e.emitters.len()));
                    row.about.insert("pictures".to_owned(), json!(pictures(&e)));
                }
                if row.used.last().is_none_or(|f| *f != of) {
                    row.used.push(of.clone());
                }
            }
        }
        for row in rows.values_mut().filter(|r| r.unread.is_none()) {
            let loaded = match &everywhere {
                Some(_) if row.used.iter().any(|f| always(f)) => "everywhere",
                Some(_) => "only where one of the files in used is",
                None => "not known",
            };
            row.about.insert("loaded".to_owned(), json!(loaded));
            // (one that never ends stays where a rule made it until Link leaves: nothing read here tells which do)
            row.about.insert("endsByItself".to_owned(), json!("not known"));
            if playable(&row.name) {
                row.how = format!("gfx.particles.replace(\"<an effect of the game>\", \"{}\")", row.name);
            }
        }
        Ok(rows.into_values().collect())
    }

    fn size(&self, _: &mut Game<'_>, row: &Row) -> Result<u64, String> {
        Ok(400 + 200 * row.about.get("parts").and_then(Value::as_u64).unwrap_or(1))
    }

    fn brings(&self) -> Option<&'static str> {
        Some("texture")
    }

    fn brought(&self, _: &mut Game<'_>, row: &Row) -> Result<Vec<String>, String> {
        Ok(row.about.get("pictures").map(super::kind::texts).unwrap_or_default())
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), String> {
        let all = effects(game, &row.from)?;
        let found = all.into_iter().find(|(name, _)| *name == row.name);
        let e = found.ok_or("its file has it no more")?.1?;
        let parts: Vec<Value> = e
            .emitters
            .iter()
            .map(|e| json!({"name": e.name, "drawnBy": e.renderers, "pictures": e.pictures}))
            .collect();
        let doc = json!({"effect": e.name, "from": row.from, "files": row.used, "parts": parts});
        to.put(&row.files[0], noted(&doc).as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use content::assets::effect_read::make;
    use content::byml::{Dict, Document, Node};
    use serde_json::{Value, json};

    use super::super::kind::{Kind, Row, texts};
    use super::super::tests::{fake_game, fake_mod};
    use super::{Effects, playable};
    use crate::testing::{FakeBuilder, Scratch};

    #[test]
    fn only_a_name_a_rule_takes_has_a_line() {
        assert!(playable("Fx_Spark") && playable(&"x".repeat(63)));
        for name in ["", "Fx Spark", "Fx_*", "@Blank", "@Blank_A", "Fx_\u{e9}", &"x".repeat(64)] {
            assert!(!playable(name), "{name:?}");
        }
    }

    #[test]
    fn an_effect_is_listed_with_where_it_is_loaded_and_written_with_its_parts() {
        let v = Scratch::new("catalog-effects");
        fake_game(&v, "game", &[]);
        let zs = |b: &[u8]| build_assets::zs::compress(b);
        let file = make::file(&make::effects(&["8", "7", "99"]));
        for name in ["Enemy_Fake", "always"] {
            v.write(&format!("game/romfs/Effect/{name}.Made_Up.vsetb.byml.zs"), zs(&file));
        }
        v.write("game/romfs/Effect/Broken.Made_Up.vsetb.byml.zs", zs(b"no effects"));
        let mut list = Dict::new();
        list.insert("StaticEsetb", Node::Array(vec![Node::string("always")]));
        let list = Document { big_endian: false, version: 7, root: Some(Node::Dict(list)) }.write().expect("a list");
        let m = fake_mod(&v);
        let mut b = FakeBuilder::new("catalog-effects");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let dir = out.to_string_lossy().into_owned();
        let run = |args: &[&str]| b.run(&[&["catalog", &*m, "--out", &*dir][..], args].concat());
        let row = |name: &str| -> Value {
            let list = std::fs::read_to_string(out.join("list.jsonl")).expect("the list");
            let of = |l: &str| serde_json::from_str::<Value>(l).ok().filter(|r| r["name"] == name);
            list.lines().find_map(of).unwrap_or_else(|| panic!("no {name} in {list}"))
        };

        // (without the game's list of what is always loaded, nothing is claimed)
        assert!(run(&["--list", "--kinds", "effect"]).0.is_ok());
        assert_eq!(row("Fx_Spark")["about"]["loaded"], "not known");

        v.write("game/romfs/Effect/EffectFileInfo.Product.110.Made_Up.byml.zs", zs(&list));
        let (r, text) = run(&["--list", "--kinds", "effect"]);
        assert!(r.is_ok() && text.contains("effect: 3, 1 can't be read"), "{text}");
        let spark = row("Fx_Spark");
        assert_eq!(spark["from"], "Effect/always.Made_Up.vsetb.byml.zs", "the file that is always loaded");
        assert_eq!(spark["used"], json!(["Enemy_Fake", "always"]));
        let read = Row { name: "Fx_Spark".to_owned(), files: texts(&spark["files"]), ..Row::default() };
        assert!(Effects.owns(&read), "its row is kept by the next run");
        assert_eq!(
            spark["about"],
            json!({"parts": 1, "pictures": ["Soft_Glow", "Star"], "loaded": "everywhere", "endsByItself": "not known"})
        );
        assert!(spark["how"].as_str().is_some_and(|h| h.contains("replace(") && h.contains("\"Fx_Spark\"")));

        let (r, text) = run(&["--take", "effect:Fx_Spark"]);
        assert!(r.is_ok(), "{text}");
        let file = out.join("game/effects/Fx_Spark.json");
        assert!(crate::gamedata::is_game_data(&file), "marked as the game's");
        let doc: Value = serde_json::from_slice(&std::fs::read(&file).expect("it")).expect("JSON");
        let part =
            json!({"name": "Glow", "drawnBy": ["Vfx2ParticleRenderer"], "pictures": ["Star", "Soft_Glow", "#99"]});
        assert_eq!(doc["parts"], json!([part]));
    }
}
