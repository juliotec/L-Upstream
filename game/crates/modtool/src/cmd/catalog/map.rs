//! The game's maps (`Banc/`), every one: child and adult, each variant, the boss rooms. Each as the `.json` of its
//! placements and rails that `mod catalog --maps` writes, without its actors' models.

use serde_json::json;

use super::kind::{Game, Kind, Row, To, file};

/// The maps.
pub(crate) struct Maps;

/// (not `game/maps`: those are the maps a mod's own run laid out, with their actors' models)
const FOLDER: (&str, &str) = ("game/map-files", ".json");

impl Kind for Maps {
    fn name(&self) -> &'static str {
        "map"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[FOLDER]
    }

    fn writer(&self) -> u32 {
        1
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let maps = game.reader.map_files().into_iter().map(|(name, from)| {
            let how = format!("mod catalog --maps {name} (with its actors' models)");
            let files = vec![file(FOLDER.0, &name, FOLDER.1)];
            let mut row = Row { name, how, files, ..Row::default() };
            row.about.insert("files".to_owned(), json!(from));
            row.from = from.into_iter().next().unwrap_or_default();
            row
        });
        Ok(maps.collect())
    }

    fn size(&self, game: &mut Game<'_>, row: &Row) -> Result<u64, String> {
        // (its text takes about four times what the game's files are once unpacked)
        from(row).iter().try_fold(0, |all, f| {
            let b = game.reader.read(f).map_err(|e| format!("not read: {e}"))?;
            Ok(all + b.len() as u64 * 4)
        })
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), String> {
        let files = from(row);
        let (placed, rails) =
            super::map_placements(&mut game.reader, &super::layered(&files)).map_err(|e| format!("not read: {e}"))?;
        to.put(&row.files[0], super::map_text(&row.name, &placed, &rails).as_bytes())
    }
}

/// The game's files of a map.
fn from(row: &Row) -> Vec<String> {
    super::kind::texts(&row.about["files"])
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::super::tests::{fake_mod, fake_village};
    use crate::testing::{FakeBuilder, Scratch};

    #[test]
    fn every_map_is_listed_and_a_picked_one_written_with_the_notice_first() {
        let v = Scratch::new("catalog-map-kind");
        fake_village(&v);
        let m = fake_mod(&v);
        let mut b = FakeBuilder::new("catalog-map-kind");
        b.version_dir = Some(v.path().to_path_buf());
        let out = v.path().join("out");
        let dir = out.to_string_lossy().into_owned();
        let run = |args: &[&str]| b.run(&[&["catalog", &*m, "--out", &*dir][..], args].concat());

        let (r, text) = run(&["--list", "--kinds", "map"]);
        assert!(r.is_ok(), "{text}");
        let list = std::fs::read_to_string(out.join("list.jsonl")).expect("the list");
        let rows: Vec<Value> = list.lines().skip(1).map(|l| serde_json::from_str(l).expect("a row")).collect();
        assert!(!rows.is_empty(), "{list}");

        let (r, text) = run(&["--take", "map:*"]);
        assert!(r.is_ok() && !text.contains("missing"), "{text}");
        for row in rows {
            let at = out.join(row["files"][0].as_str().expect("its file"));
            assert!(crate::gamedata::is_game_data(&at), "{}", at.display());
            let doc: Value = serde_json::from_slice(&std::fs::read(&at).expect("it")).expect("JSON");
            assert_eq!(doc["map"], row["name"]);
            assert!(doc["placements"].as_array().is_some_and(|p| !p.is_empty()));
        }
    }
}
