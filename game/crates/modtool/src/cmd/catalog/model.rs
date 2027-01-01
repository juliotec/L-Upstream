//! The game's models (`Model/`), every one, an actor's or not: broken pieces, parts of scenes. Each as a `.glb`, with
//! its pictures beside it.

use std::collections::BTreeMap;

use serde_json::Value;

use super::super::data::{Row as Line, row_id};
use super::kind::{Game, Kind, Row, To, file};
use super::needs::Needs;

/// The models.
pub(crate) struct Models;

/// (not `game/models`: a mod's own run names its files there by actor, and an actor's model may have another's name)
const FOLDER: (&str, &str) = ("game/model-files", ".glb");
const END: &str = ".bfres.zs";

/// The model an actor's `ActorInfo` line names, as its file is called.
pub(super) fn of_actor(line: &Line) -> Option<String> {
    let text = |k: &str| line.get(k).and_then(Value::as_str).filter(|t| !t.is_empty());
    let project = text("ModelProjectName")?;
    Some(text("FmdbName").map_or_else(|| project.to_owned(), |f| format!("{project}.{f}")))
}

impl Kind for Models {
    fn name(&self) -> &'static str {
        "model"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[FOLDER]
    }

    fn writer(&self) -> u32 {
        super::WRITER
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let mut actors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for line in game.reader.table("ActorInfo")? {
            if let Some(model) = of_actor(&line) {
                actors.entry(model).or_default().push(row_id(&line));
            }
        }
        let files = game.reader.under("Model");
        let named = files.into_iter().filter_map(|from| {
            let name = from.strip_prefix("Model/")?.strip_suffix(END)?.to_owned();
            // (a file of motions, which holds no model)
            if name.ends_with(".anim") {
                return None;
            }
            let used = actors.remove(&name).unwrap_or_default();
            let how = used.first().map(|a| format!("an empty with actor = \"{a}\"")).unwrap_or_default();
            let files = vec![file(FOLDER.0, &name, FOLDER.1)];
            Some(Row { name, from, used, how, files, ..Row::default() })
        });
        Ok(named.collect())
    }

    fn size(&self, game: &mut Game<'_>, row: &Row) -> Result<u64, String> {
        // (its shapes are written unpacked, about what the game's file is once unpacked)
        game.reader.read(&row.from).map(|b| b.len() as u64).map_err(|e| format!("not read: {e}"))
    }

    fn needed(&self, row: &Row, needs: &Needs) -> bool {
        needs.has(&row.name) || row.used.iter().any(|a| needs.has(a))
    }

    fn brings(&self) -> Option<&'static str> {
        Some("texture")
    }

    fn brought(&self, game: &mut Game<'_>, row: &Row) -> Result<Vec<String>, String> {
        let b = game.reader.read(&row.from).map_err(|e| format!("not read: {e}"))?;
        let model = content::assets::bfres_read::read(&b).map_err(|e| format!("not read: {e}"))?;
        Ok(super::pictures(&model, &content::assets::material_read::seen(&b)))
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), String> {
        let b = game.reader.read(&row.from).map_err(|e| format!("not read: {e}"))?;
        let (file, model, _) = super::written(&row.name, &b).map_err(|e| format!("not read: {e}"))?;
        to.put(&row.files[0], &file)?;
        if !model.unread.is_empty() {
            to.lost(&model.unread.join("; "));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::tests::{fake_game, fake_mod};
    use crate::testing::{FakeBuilder, Scratch};

    #[test]
    fn every_model_is_listed_with_or_without_an_actor_and_picked_with_its_pictures() {
        let v = Scratch::new("catalog-models");
        // (a game with a pot, a broken piece no actor uses, and a model that doesn't read)
        fake_game(&v, "game", &["Obj_Fake_Pot", "Obj_Fake_PotPiece", "Obj_Fake_Bad", "Obj_Fake_Half"]);
        let all = v.path().join("game/romfs/RSDB/ActorInfo.Product.110.rstbl.byml.zs");
        fake_game(&v, "less", &["Obj_Fake_Pot", "Obj_Fake_Bad", "Obj_Fake_Half"]);
        std::fs::copy(v.path().join("less/romfs/RSDB/ActorInfo.Product.110.rstbl.byml.zs"), all).expect("its actors");
        let models = v.path().join("game/romfs/Model");
        std::fs::copy(models.join("Fake.Obj_Fake_Pot.bfres.zs"), models.join("Fake.Obj_Fake_Pot.anim.bfres.zs"))
            .expect("its motions");
        let m = fake_mod(&v);
        let mut b = FakeBuilder::new("catalog-models");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let dir = out.to_string_lossy().into_owned();
        let run = |args: &[&str]| b.run(&[&["catalog", &*m, "--out", &*dir][..], args].concat());

        assert!(run(&["--list", "--kinds", "model"]).0.is_ok());
        let list = std::fs::read_to_string(out.join("list.jsonl")).expect("the list");
        let row = |name: &str| -> Value {
            let of = |l: &str| serde_json::from_str::<Value>(l).ok().filter(|r| r["name"] == name);
            list.lines().find_map(of).unwrap_or_else(|| panic!("no {name} in {list}"))
        };
        assert_eq!(row("Fake.Obj_Fake_Pot")["used"], json!(["Obj_Fake_Pot"]));
        assert_eq!(row("Fake.Obj_Fake_PotPiece")["used"], Value::Null, "no actor uses it");
        assert!(!list.contains("Fake.Obj_Fake_Pot.anim"), "a file of motions is no model: {list}");

        let (r, text) = run(&["--take", "model:Fake.Obj_Fake_PotPiece,model:*Bad,model:*Half"]);
        assert!(r.is_ok(), "{text}");
        let piece = std::fs::read(out.join("game/model-files/Fake.Obj_Fake_PotPiece.glb")).expect("the piece");
        assert!(!crate::gamedata::unmarked("a.glb", &piece));
        assert!(text.contains("texture:Obj_Fake_PotPiece_Alb ("), "its picture is tried, and said: {text}");
        assert!(text.contains("model:Fake.Obj_Fake_Bad (not read"), "{text}");
        assert!(text.contains("model:Fake.Obj_Fake_Half (shape Body "), "what it lost is said: {text}");
        assert!(out.join("game/model-files/Fake.Obj_Fake_Half.glb").is_file(), "and the rest of it is written");
        assert!(!out.join("game/model-files/Fake.Obj_Fake_Bad.glb").exists());

        let (_, text) = run(&["--take", "model:Fake.Obj_Fake_PotPiece"]);
        assert!(text.contains("1 there already"), "not made again: {text}");
        assert!(text.contains("texture:Obj_Fake_PotPiece_Alb ("), "its picture, never written, is tried again: {text}");
    }
}
