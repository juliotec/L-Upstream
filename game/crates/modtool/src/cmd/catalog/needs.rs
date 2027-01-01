//! What one map, or one mod, uses of the game: the names in a `.blend` (a map someone sent) or in a mod's folder, for the
//! catalog to take those alone (`--for`, `--open`). Read from the files: Blender is not run, nor the mod's code, so a
//! name a script puts together while it runs is not seen.

use std::collections::BTreeSet;
use std::path::Path;

use super::{SKIP_DIRS, TEXT_EXT, TEXT_MAX, glb_json};
use crate::gamedata;

/// What a stand-in's tag starts with (`blender/stand_ins.py` writes it): then its kind, a colon, its name.
const TAG: &[u8] = b"longshot_stand_in:";
/// The longest name looked for.
const NAME: usize = 96;

/// The names found.
#[derive(Debug, Default)]
pub(crate) struct Needs {
    /// Every word with an underscore.
    pub(super) words: BTreeSet<String>,
    /// Every text in quotes, of the mod's code and data.
    quoted: BTreeSet<String>,
    /// Whether they are of a mod's folder, whose code may name any kind.
    pub(super) code: bool,
    /// What the stand-ins of a `.blend` stand for, by their tags: actors and textures.
    tagged: BTreeSet<(String, String)>,
}

impl Needs {
    /// Those of the `.blend` or the mod's folder at `path`.
    pub(crate) fn of(path: &Path) -> Self {
        let mut needs = Self { code: path.is_dir(), ..Self::default() };
        if needs.code {
            needs.folder(path, 0)
        } else {
            needs.blend(path);
            // (its stand-ins say all it uses: a name left on an object or a box since is no use of it. A file the script
            // never saved has its names alone)
            if !needs.tagged.is_empty() {
                needs.words.clear();
            }
        }
        needs
    }

    /// Whether `name` is in them. One of two parts (`Npc_Fake/Wave`) is when its last is, and with it its first or one of
    /// `used`, the actors it is of.
    pub(crate) fn name(&self, name: &str, used: &[String]) -> bool {
        match name.rsplit_once('/') {
            None => self.has(name),
            Some((of, last)) => self.quoted.contains(last) && (self.has(of) || used.iter().any(|u| self.has(u))),
        }
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.words.contains(name)
            || self.quoted.contains(name)
            || ["actor", "texture"].iter().any(|k| self.tagged.contains(&((*k).to_owned(), name.to_owned())))
    }

    /// The names of the stand-ins of `kind` (`actor`, `texture`).
    pub(crate) fn stand_ins<'s>(&'s self, kind: &'s str) -> impl Iterator<Item = &'s str> {
        self.tagged.iter().filter(move |(k, _)| k == kind).map(|(_, n)| n.as_str())
    }

    /// Every word with an underscore of the folder's text files, `.glb` JSON chunks and `.blend`s (a catalog in it left
    /// out: the game's names, not the mod's).
    pub(super) fn folder(&mut self, dir: &Path, depth: usize) {
        if gamedata::is_game_data(&dir.join("index.json")) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                if depth < 32 && !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                    self.folder(&path, depth + 1);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if TEXT_EXT.contains(&ext.as_str()) {
                let small = entry.metadata().is_ok_and(|m| m.len() <= TEXT_MAX);
                let Some(text) = small.then(|| std::fs::read(&path).ok()).flatten() else { continue };
                self.text(&text);
                if ext != "md" {
                    self.quotes(&text);
                }
            } else if ext == "glb" {
                self.text(&glb_json(&path).unwrap_or_default());
            } else if ext == "blend" {
                self.blend(&path);
            }
        }
    }

    fn text(&mut self, text: &[u8]) {
        for w in text.split(|c| !in_word(*c)) {
            if w.len() >= 4 && w.len() <= NAME && w.contains(&b'_') && w[0].is_ascii_alphabetic() {
                self.words.insert(String::from_utf8_lossy(w).into_owned());
            }
        }
    }

    fn quotes(&mut self, text: &[u8]) {
        for (i, q) in text.iter().enumerate().filter(|(_, c)| b"\"'`".contains(c)) {
            let rest = &text[i + 1..text.len().min(i + 2 + NAME)];
            let end = rest.iter().position(|c| c == q || *c == b'\n').filter(|&e| e > 0 && rest[e] == *q);
            if let Some(said) = end.and_then(|e| std::str::from_utf8(&rest[..e]).ok()) {
                self.quoted.insert(said.to_owned());
            }
        }
    }

    fn blend(&mut self, path: &Path) {
        // (a piece's first and last words may be cut: they are whole in the piece before or after)
        let keep = TAG.len() + 2 * NAME;
        let mut first = true;
        gamedata::pieces(path, keep, &mut |piece| {
            let from = if first { 0 } else { piece.iter().position(|c| !in_word(*c)).unwrap_or(piece.len()) };
            let to = piece.iter().rposition(|c| !in_word(*c)).map_or(0, |e| e + 1);
            self.text(piece.get(from..to).unwrap_or_default());
            for at in piece.windows(TAG.len()).enumerate().filter(|(_, w)| *w == TAG).map(|(at, _)| at + TAG.len()) {
                let rest = &piece[at..piece.len().min(at + 2 * NAME)];
                let said = rest.iter().position(|c| *c == 0).and_then(|e| std::str::from_utf8(&rest[..e]).ok());
                if let Some((kind, name)) = said.and_then(|s| s.split_once(':')).filter(|(_, n)| !n.is_empty()) {
                    self.tagged.insert((kind.to_owned(), name.to_owned()));
                }
            }
            first = false;
            false
        });
    }
}

fn in_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fake_game, fake_mod};
    use super::*;
    use crate::Error;
    use crate::testing::{FakeBuilder, Scratch};

    #[test]
    fn a_blend_says_what_its_stand_ins_stand_for_packed_or_not() {
        let s = Scratch::new("needs-blend");
        // (as Blender writes a text property, a name with no underscore too; over more than one piece)
        let mut b = b"BLENDER\0Obj_Fake_Pot.001\0longshot_stand_in:actor:Pot\0".to_vec();
        b.resize(70_000, 0);
        b.extend_from_slice(b"longshot_stand_in:texture:Wood_Alb\0longshot_stand_in:actor:");
        s.write("plain.blend", &b);
        let pack = |b: &[u8]| ruzstd::encoding::compress_to_vec(b, ruzstd::encoding::CompressionLevel::Fastest);
        // (a tag cut by the end of a frame is one all the same)
        s.write("packed.blend", [pack(&b[..45]), pack(&b[45..])].concat());
        for file in ["plain.blend", "packed.blend"] {
            let n = Needs::of(&s.path().join(file));
            assert_eq!(n.stand_ins("actor").collect::<Vec<_>>(), ["Pot"], "{file}");
            assert_eq!(n.stand_ins("texture").collect::<Vec<_>>(), ["Wood_Alb"], "{file}");
            assert!(n.has("Pot") && !n.has("Obj_Fake_Pot"), "{file}: an object's name is no use of it");
        }
        // (one the script never saved: its names are all there is)
        s.write("by-hand.blend", b"BLENDER\0Obj_Fake_Pot.001\0Pot\0");
        let n = Needs::of(&s.path().join("by-hand.blend"));
        assert!(n.has("Obj_Fake_Pot") && !n.has("Pot") && !n.has("Obj_Fake"));
    }

    /// A map someone sent, with no mod around it: what it uses is taken of the reader's own game, and nothing else.
    #[test]
    fn a_map_s_own_models_are_taken_alone_and_once() {
        let v = Scratch::new("needs-map");
        fake_game(&v, "game", &["Obj_Fake_Pot", "Obj_Fake_Rock", "Obj_Fake_Tree"]);
        let sent = b"BLENDER\0longshot_stand_in:actor:Obj_Fake_Pot\0longshot_stand_in:actor:Obj_Gone\0\
                     longshot_stand_in:texture:Obj_Fake_Tree_Alb\0";
        v.write("sent/cave.blend", sent);
        let blend = v.path().join("sent/cave.blend").display().to_string();
        let mut b = FakeBuilder::new("needs-map");
        b.version_dir = Some(v.path().join("game"));

        let (r, text) = b.run(&["catalog", "--for", &blend]);
        assert!(r.is_ok(), "{text}");
        let at = |f: &str| b.cache.path().join("catalog/cave").join(f);
        assert!(at("game/model-files/Fake.Obj_Fake_Pot.glb").is_file(), "{text}");
        assert!(!at("game/model-files/Fake.Obj_Fake_Rock.glb").exists(), "not in the map");
        assert!(text.contains("texture:Obj_Fake_Pot_Alb ("), "the pot's picture is tried with it: {text}");
        assert!(text.contains("texture:Obj_Fake_Tree_Alb ("), "a material's too: {text}");
        assert!(text.contains("not in your game: actor:Obj_Gone "), "{text}");
        let (r, text) = b.run(&["catalog", "--for", &blend]);
        assert!(r.is_ok() && text.contains("1 there already"), "taken once: {text}");

        // (nothing goes in the file or beside it)
        assert_eq!(std::fs::read(&blend).expect("the map"), sent);
        assert_eq!(std::fs::read_dir(v.path().join("sent")).expect("its folder").count(), 1);

        // (in a mod's folder, the catalog is that mod's; the folder itself is taken whole)
        let m = fake_mod(&v);
        v.write("m/src/a.ts", "place({ actor: \"Obj_Fake_Rock\" })");
        v.write("m/maps/cave.blend", sent);
        let (r, text) = b.run(&["catalog", "--for", &m]);
        let of_mod = |f: &str| b.cache.path().join("catalog/me.m/game/model-files").join(f);
        assert!(r.is_ok(), "{text}");
        assert!(of_mod("Fake.Obj_Fake_Pot.glb").is_file() && of_mod("Fake.Obj_Fake_Rock.glb").is_file(), "{text}");
        assert!(!of_mod("Fake.Obj_Fake_Tree.glb").exists(), "{text}");
    }

    #[test]
    fn for_and_open_are_runs_of_their_own() {
        let v = Scratch::new("needs-args");
        v.write("cave.blend", "BLENDER");
        let blend = v.path().join("cave.blend").display().to_string();
        let b = FakeBuilder::new("needs-args");
        for more in [&["--take", "model:*"][..], &["--list"], &["--all-maps"], &["--open", &blend], &["a-mod"]] {
            let (r, _) = b.run(&[&["catalog", "--for", &blend][..], more].concat());
            assert!(matches!(r, Err(Error::Usage(_))), "{more:?}: {r:?}");
        }
        for (option, path) in [("--open", v.path().display().to_string()), ("--for", format!("{blend}1"))] {
            let (r, _) = b.run(&["catalog", option, &path]);
            assert!(matches!(&r, Err(Error::Failed(t)) if t.contains("is needed")), "{option}: {r:?}");
        }
    }

    /// Blender is given the file and the catalog; with no game on the PC it opens all the same, on the stand-ins.
    #[cfg(unix)]
    #[test]
    fn a_map_opens_in_blender_with_its_catalog() {
        use std::os::unix::fs::PermissionsExt as _;
        let v = Scratch::new("needs-open");
        fake_game(&v, "game", &["Obj_Fake_Pot"]);
        v.write("cave.blend", "BLENDER\0longshot_stand_in:actor:Obj_Fake_Pot\0");
        let (blend, blender) = (v.path().join("cave.blend"), v.path().join("blender"));
        let text = format!(
            "#!/bin/sh\necho \"$1 $2 ${{3##*/}}\" > '{0}/args'\ncp \"${{3%/*}}\"/*.py '{0}'\ncp \"$5\" '{0}/asked'\n",
            v.path().display()
        );
        std::fs::write(&blender, text).expect("a program");
        std::fs::set_permissions(&blender, std::fs::Permissions::from_mode(0o755)).expect("its mode");
        let [blend, blender] = [blend, blender].map(|p| p.display().to_string());
        let read = |f: &str| std::fs::read_to_string(v.path().join(f)).expect("what Blender was given");
        let mut b = FakeBuilder::new("needs-open");

        let (r, text) = b.run(&["catalog", "--open", &blend, "--blender", &blender]);
        assert!(r.is_ok() && text.contains("nothing taken: "), "{r:?} {text}");
        assert_eq!(read("args").trim(), format!("{blend} --python open.py"));
        let asked = || serde_json::from_str::<serde_json::Value>(&read("asked")).expect("JSON");
        // (a map's settings are there with no game, and the tab says why the boxes stay boxes)
        let first = asked();
        assert_eq!(
            (&first["map"]["bases"][0]["name"], &first["map"]["maps"]),
            (&"outside".into(), &serde_json::json!([]))
        );
        assert!(first["note"].as_array().is_some_and(|n| !n.is_empty()), "{first}");

        b.version_dir = Some(v.path().join("game"));
        let (r, text) = b.run(&["catalog", "--open", &blend, "--blender", &blender]);
        assert!(r.is_ok(), "{text}");
        let asked = asked();
        assert_eq!(asked["note"], serde_json::json!([]));
        assert!(asked["map"]["settings"].as_array().is_some_and(|s| !s.is_empty()), "both halves, at once: {asked}");
        let catalog = Path::new(asked["catalog"].as_str().expect("its folder")).to_owned();
        assert!(catalog.join("game/model-files/Fake.Obj_Fake_Pot.glb").is_file(), "taken before it opens: {text}");
        for half in ["settings", "stand_ins"] {
            assert!(
                read("open.py").contains(&format!("{half}.start("))
                    && read(&format!("{half}.py")).contains("def start(")
            );
        }
        // (the script marks what it shows, and tags the stand-ins, as they are looked for here)
        assert!(read("stand_ins.py").contains(&format!("MARK = \"{}\"", gamedata::ASSET)));
        assert!(read("stand_ins.py").contains("TAG = \"longshot_stand_in\"") && TAG == b"longshot_stand_in:");

        std::fs::write(&blender, "#!/bin/sh\nexit 3\n").expect("a Blender that fails");
        let (r, text) = b.run(&["catalog", "--open", &blend, "--blender", &blender]);
        assert!(r.is_err_and(|e| e.to_string().contains("ended with an error")), "{text}");
    }

    #[test]
    fn a_folder_s_code_names_a_movement_with_the_actor_it_is_of() {
        let s = Scratch::new("needs-folder");
        s.write("src/a.ts", "place({ actor: 'Npc_Fake_Smith', at }); // don't\nanimations: [{ game: \"Wave\" }]");
        s.write("notes.md", "the \"Bow\" of it");
        let n = Needs::of(s.path());
        let of = [String::from("Npc_Fake_Smith")];
        assert!(n.name("Fake.Smith/Wave", &of), "the actor's own movement");
        assert!(!n.name("Fake.Other/Wave", &[]) && !n.name("Fake.Smith/Walk", &of), "another's, or not named");
        assert!(!n.name("Fake.Smith/Bow", &of), "a note is no code");
    }
}
