//! No file of the tree names the game's title: docs, comments, identifiers, log lines, tests and strings say "the
//! game", and no path carries it. The title's words are spelled in pieces here so this file does not name them. The
//! exceptions are the few places that must name it, each with its reason (ALLOWED_FILES, NAMED_ENTRIES, allowed_spans).
use regex::Regex;
use repo_checks::{read, root, tracked};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt;

const O: &str = concat!("Ocar", "ina");
const Z: &str = concat!("Zel", "da");

/// Whole files that name it, and why.
const ALLOWED_FILES: [(&str, &str); 19] = [
    ("README.md", "the trademark notice names the game's owner's marks"),
    ("website/src/lib/public-copy.ts", "the website's scrubber: it finds the title in forge text to replace it"),
    ("website/tests/public-copy.test.ts", "the scrubber's tests feed it the title"),
    ("website/tests/publication.test.ts", "the site check's test feeds it the title, to see it rejected"),
    ("builder/crates/game-files/src/title.rs", "the game's own name by title id, for the window's title"),
    ("games/oot/game.toml", "the game's own name, in its package"),
    ("games/oot/mods/cheats/mod.toml", "the cheats' item and song names, as the game shows them to the player"),
    ("games/oot/mods/cheats/debug.json", "the Debug tools' item and song names, as the game shows them to the player"),
    ("docs/user/images/guide/manifest.json", "the guide shots' sources: each file's path and hash at a past revision"),
    (
        "games/oot/crates/progress/data/catalogue.tsv",
        "the Progress catalogue: the game's own flags, by the names it gives them",
    ),
    (
        "games/oot/crates/progress/strings/en.json",
        "the Progress lines' texts, as the game shows its names to the player",
    ),
    ("games/oot/crates/progress/strings/fr.json", "the same texts in French"),
    ("games/oot/crates/progress/strings/es.json", "the same texts in Spanish"),
    ("games/oot/crates/progress/strings/de.json", "the same texts in German"),
    ("games/oot/crates/progress/strings/it.json", "the same texts in Italian"),
    ("games/oot/crates/progress/strings/nl.json", "the same texts in Dutch"),
    ("games/oot/crates/progress/strings/pl.json", "the same texts in Polish"),
    ("games/oot/crates/progress/strings/pt-BR.json", "the same texts in Brazilian Portuguese"),
    (
        "game/modapi/flag-names.tsv",
        "the game's own flag names (some name the princess), and a save editor's repository in its credits",
    ),
];

const SKIP_DIRS: [&str; 9] =
    [".git", ".jj", "third_party", "node_modules", "target", "work", ".venv", "dist", "__pycache__"];

/// The menu's table keys its texts by the English the mods declare, and three of those labels name the title as the
/// cheats mod names its items. Those three entries — each label and its text — are left out of the table's scan by
/// their decoded key; every other entry of the table is still checked, and reported by its key.
const NAMED_ENTRIES: (&str, [&str; 3]) = (
    "game/mods/menu/strings/",
    [concat!("Ocar", "ina", " of Time"), concat!("Zel", "da", "'s Letter"), concat!("Zel", "da", "'s Lullaby")],
);

/// Spans allowed anywhere: names that are not ours to change.
fn allowed_spans() -> Regex {
    let z = Z.to_lowercase();
    Regex::new(
        &[
            r"o{2}t-save-backups".to_owned(), // (the old save script's backup folder, on players' disks)
            r"o{2}t-recomp".to_owned(),       // (an upstream project's name)
            r"O{2}T-SW2SE".to_owned(),        // (a save editor's repository, credited for flag names)
            r"o{2}t-gather-fix".to_owned(),   // (a contributor's fork's branch)
            format!(r"{z}-o{{2}}t-oz"),       // (RenoDX's mod for the game: its folder in RenoDX's repository)
            format!(r"{z}-totk"),             // (another port's folder, TOTKPort)
            format!(r"{z}o{{2}}tr"),          // (a reviewer's handle)
            r"games?/o{2}t\b".to_owned(),     // (the game's package, games/<id>, and its sites' owner)
            r#""games"(?:, | / )"o{2}t""#.to_owned(), // (that folder, as a script joins it)
            r#"\["o{2}t"\]"#.to_owned(),      // (that id, as a mod's manifest names its game)
            r"\(`o{2}t`\)".to_owned(),        // (that id, in the manifest's reference)
            r#"spirv!\("o{2}t/"#.to_owned(),  // (a shader of the package's rendering, by its folder)
            r"EvilO{2}T".to_owned(),          // (a contributor's handle)
            format!(r"NV_USen_Custom_{Z}\w*"), // (the game's voice files' names)
            format!(r"Item_\w*{Z}\w*"),       // (the game's item keys)
            format!(r"{z}sLullaby"),          // (the song's name in the Mod API)
            format!(r"{Z}'s Lullaby"),        // (that song as the game names it)
            format!(r"{Z} \(Outfits\)"),      // (a mod's own name, in a contributed pipeline list's settings)
            // (a flag of the game's options no mod may write: refused by its name)
            format!(r"OptionData\.{Z}NoteState\b"),
            r"GONE\((?:HOS|RX_VK)_O{2}T\w*".to_owned(), // (switches gone: kept so a player who still sets one is told)
            r"`HOS_O{2}T_[A-Z_*]*`".to_owned(),         // (those switches in switches.md's list of the gone ones)
        ]
        .join("|"),
    )
    .unwrap()
}

struct Title {
    words: Regex,
    initials: Regex,
    allowed: Regex,
}

impl Title {
    fn new() -> Title {
        Title {
            words: Regex::new(&format!(r"(?i:{O}\s+of\s+time)|(?i:{Z})")).unwrap(),
            initials: Regex::new(r"o{2}t|O{2}T|O[o]t|O[o]T").unwrap(),
            allowed: allowed_spans(),
        }
    }

    /// "file:line: text" of each naming of the title in `text` (the initials as a word or an identifier's part: no
    /// letter or digit before, no lower-case letter or digit after).
    fn hits(&self, rel: &str, text: &str) -> Vec<String> {
        let text = self.allowed.replace_all(text, "");
        self.at(&text).into_iter().map(|(i, s)| format!("{rel}:{}: {s}", text[..i].matches('\n').count() + 1)).collect()
    }

    /// The namings of the title in `text` as words, the allowed spans left out.
    fn named(&self, text: &str) -> Vec<String> {
        let text = self.allowed.replace_all(text, "");
        self.at(&text).into_iter().map(|(_, s)| s.to_owned()).collect()
    }

    /// Where and what names the title in `text`, allowed spans already left out.
    fn at<'a>(&self, text: &'a str) -> Vec<(usize, &'a str)> {
        let b = text.as_bytes();
        let mut at: Vec<(usize, &str)> = self.words.find_iter(text).map(|m| (m.start(), m.as_str())).collect();
        for m in self.initials.find_iter(text) {
            let before = m.start().checked_sub(1).map(|i| b[i]);
            let after = b.get(m.end()).copied();
            if !before.is_some_and(|c| c.is_ascii_alphanumeric())
                && !after.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            {
                at.push((m.start(), m.as_str()));
            }
        }
        at.sort();
        at
    }
}

/// A JSON value whose objects, at any depth, name no property twice. `serde_json`'s own `Value` keeps only the last of
/// a repeated name, so an earlier value that names the title would go unseen; reading fails instead.
struct Strict(serde_json::Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Strict, D::Error> {
        struct StrictVisitor;

        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = Strict;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value whose objects name no property twice")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_str<E>(self, value: &str) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_string<E>(self, value: String) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_unit<E>(self) -> Result<Strict, E> {
                Ok(Strict(serde_json::Value::Null))
            }

            fn visit_none<E>(self) -> Result<Strict, E> {
                Ok(Strict(serde_json::Value::Null))
            }

            fn visit_some<D2: Deserializer<'de>>(self, deserializer: D2) -> Result<Strict, D2::Error> {
                Strict::deserialize(deserializer)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
                let mut out = Vec::new();
                while let Some(item) = seq.next_element::<Strict>()? {
                    out.push(item.0);
                }
                Ok(Strict(serde_json::Value::Array(out)))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(de::Error::custom(format!("the property {key:?} appears twice")));
                    }
                    out.insert(key, map.next_value::<Strict>()?.0);
                }
                Ok(Strict(serde_json::Value::Object(out)))
            }
        }

        deserializer.deserialize_any(StrictVisitor)
    }
}

/// The table's entries, or why the text is not a JSON object whose property names are unique.
fn parse_table(text: &str) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    match serde_json::from_str::<Strict>(text).map_err(|e| e.to_string())?.0 {
        serde_json::Value::Object(entries) => Ok(entries),
        _ => Err("the table is not a JSON object".to_owned()),
    }
}

/// The title-naming entries of one of the menu's tables, read as the JSON object the table is: the three entries it
/// keys by the title are left out by their decoded key, and every other key and its text is checked. A table that
/// cannot be read — not an object, or a property named twice anywhere inside it — is refused, so a broken file cannot
/// hide a naming.
fn table_hits(t: &Title, rel: &str, text: &str) -> Vec<String> {
    let (_, names) = NAMED_ENTRIES;
    let entries = match parse_table(text) {
        Ok(entries) => entries,
        Err(e) => return vec![format!("{rel}: not a table of uniquely named entries: {e}")],
    };
    let mut out = Vec::new();
    for (key, value) in &entries {
        if names.contains(&key.as_str()) {
            continue;
        }
        let mut words = t.named(key);
        match value {
            serde_json::Value::String(value) => words.extend(t.named(value)),
            other => words.extend(t.named(&other.to_string())),
        }
        for word in words {
            out.push(format!("{rel}: entry {key:?} names the title: {word}"));
        }
    }
    out
}

#[test]
fn pattern() {
    let t = Title::new();
    let named = [
        format!("{O} of Time"),
        format!("{O}  of  time"),
        Z.to_owned(),
        Z.to_uppercase(),
        concat!("o", "ot_state").into(),
        concat!("hos_", "o", "ot_x").into(),
        concat!("HOS_", "O", "OT_X").into(),
        concat!("O", "otGame").into(),
        concat!("O", "oT's").into(),
        concat!("crates/", "o", "ot/src").into(),
        concat!("control: o", "ot").into(),
    ];
    for text in named {
        assert!(!t.hits("x", &text).is_empty(), "{text}");
    }
    for text in [
        "root",
        "boot_save",
        "foot",
        "Hookshot",
        "shoot",
        "Boot",
        "BOOT_X",
        "ocarina",
        "the game",
        concat!("EvilO", "OT"),
        concat!("o", "ot-save-backups"),
        concat!("games/", "o", "ot/mods/x"),
        concat!("spirv!(\"", "o", "ot/x.comp\")"),
    ] {
        assert!(t.hits("x", text).is_empty(), "{text}");
    }
}

#[test]
fn no_file_names_the_title() {
    let t = Title::new();
    let files: Vec<String> = tracked().into_iter().filter(|f| !f.split('/').any(|c| SKIP_DIRS.contains(&c))).collect();
    assert!(files.len() > 1000);
    let mut found = Vec::new();
    for rel in &files {
        found.extend(t.hits(rel, rel));
        if ALLOWED_FILES.iter().any(|(f, _)| f == rel) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root().join(rel)) else { continue };
        let (folder, _) = NAMED_ENTRIES;
        found.extend(if rel.starts_with(folder) { table_hits(&t, rel, &text) } else { t.hits(rel, &text) });
    }
    assert!(
        found.is_empty(),
        "say \"the game\" (or name the game's things neutrally), or add an exception with its reason:\n{}",
        found.join("\n")
    );
}

#[test]
fn allowed_files_exist() {
    let missing: Vec<&str> = ALLOWED_FILES.iter().map(|(f, _)| *f).filter(|f| !root().join(f).is_file()).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn named_entries_exist() {
    let (folder, names) = NAMED_ENTRIES;
    let tables: Vec<String> = tracked().into_iter().filter(|f| f.starts_with(folder)).collect();
    assert!(!tables.is_empty(), "the menu's tables: {tables:?}");
    for table in &tables {
        let text = read(table);
        let entries = parse_table(&text).unwrap_or_else(|e| panic!("{table}: {e}"));
        for name in names {
            assert!(entries.contains_key(name), "{table} has no {name} entry");
        }
    }
}

/// The table's three title entries are left out by their decoded key, whatever their value: a string with an escaped
/// quote, an object, an array. Another entry is reported by its key, even when the same label is spelled again inside
/// its value; a file that is not a table is refused.
#[test]
fn the_exception_is_the_tables_own_entries() {
    let rel = "game/mods/menu/strings/xx.json";
    let t = Title::new();
    let own = format!("{{\"{Z}'s Letter\": \"say \\\"{Z}\\\"\", \"{O} of Time\": {{\"x\": \"{Z}\"}}}}");
    let own_hits = table_hits(&t, rel, &own);
    assert!(own_hits.is_empty(), "{own} -> {own_hits:?}");
    let again = format!("{{\"{Z}'s Letter\": \"x\", \"Note\": {{\"{Z}'s Letter\": \"{Z}\"}}}}");
    let hits = table_hits(&t, rel, &again);
    assert!(!hits.is_empty(), "{again} -> {hits:?}");
    assert!(hits.iter().all(|h| h.contains("\"Note\"")), "{hits:?}");
    let neighbour = format!("{{\"Note\": \"the {Z} of the story\"}}");
    let hits = table_hits(&t, rel, &neighbour);
    assert!(hits.iter().any(|h| h.contains("\"Note\"")), "{neighbour} -> {hits:?}");
    let broken = format!("not json {{\"{Z}\"}}");
    assert!(!table_hits(&t, rel, &broken).is_empty(), "{broken}");
}

/// A table that names a property twice is refused instead of read as its last value, where the title in the earlier
/// value would go unseen; the refusal says which property repeats. A repeated name with an innocuous earlier value is
/// refused just the same, and so is one inside a value.
#[test]
fn the_table_is_refused_when_a_property_repeats() {
    let rel = "game/mods/menu/strings/xx.json";
    let t = Title::new();
    let hidden = format!("{{\"Note\": \"{Z}\", \"Note\": \"none\", \"Other\": \"x\"}}");
    assert!(
        serde_json::from_str::<serde_json::Value>(&hidden).is_ok_and(|v| v["Note"] == "none"),
        "the plain parser keeps only the last value"
    );
    let hits = table_hits(&t, rel, &hidden);
    assert!(hits.iter().any(|h| h.contains("\"Note\"") && h.contains("twice")), "{hits:?}");
    assert!(parse_table(&hidden).is_err(), "{hidden}");
    let harmless = r#"{"Note": "none", "Note": "x"}"#;
    assert!(parse_table(harmless).is_err(), "{harmless}");
    let escaped = format!("{{\"No\\u0074e\": \"{Z}\", \"Note\": \"none\"}}");
    assert!(parse_table(&escaped).is_err(), "{escaped}");
    let inside = format!("{{\"Note\": {{\"inner\": \"{Z}\", \"inner\": \"none\"}}}}");
    assert!(parse_table(&inside).is_err(), "{inside}");
    let hits = table_hits(&t, rel, &inside);
    assert!(hits.iter().any(|h| h.contains("\"inner\"") && h.contains("twice")), "{hits:?}");
}
