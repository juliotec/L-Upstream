//! `[exefs.choice]` of a mod's `mod.toml`: a setting that chooses which of the mod's ExeFS patches are applied.
//!
//! ```toml
//! [exefs.choice]
//! setting = "style"
//! folders = ["bird", "z", "bukujutsu"]
//! ```
//!
//! Each folder is one of `exefs/`, for the setting's option at its place (a toggle's are off, then on), `""` for an
//! option with no patch of its own. The patches directly in `exefs/` are applied whatever the option is. The build takes
//! every folder's patches behind a switch each (`game_files::switches`), and the game sets the chosen one's at its start.
//!
//! This is the table's shape alone, one reading for the manifest's check, the builder and the game; that the setting is
//! there and has as many options is the manifest's check (`api::manifest`).

use serde_json::Value;

/// The most options the table may have a place for: a choice setting's own most is less. Each that writes code is one of
/// the build's eight switches for code (`game_files::switches::CODE_SWITCH_MAX`), and past those none of the mod's is a
/// switch: the chosen one is built in.
pub const OPTIONS_MAX: usize = 64;
/// The most characters of a folder's name.
const FOLDER_LEN_MAX: usize = 32;
/// The name the table has among a mod's code files (`code_mods::code_files`): no file's, so what writes the code files
/// out leaves it.
pub const ENTRY: &str = "mod.toml:exefs.choice";

/// The table, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The setting's id.
    pub setting: String,
    /// The folder of `exefs/` for each of its options, in their order; `""` for none.
    pub folders: Vec<String>,
}

/// A folder's name: 1 to 32 of a-z, 0-9, `_` and `-`, so it is one name on every file system.
fn folder_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= FOLDER_LEN_MAX
        && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

impl Choice {
    /// The `[exefs.choice]` of a manifest's value, `None` when it has none, or why it is refused.
    pub fn of(manifest: &Value) -> Result<Option<Choice>, String> {
        let Some(exefs) = manifest.get("exefs") else { return Ok(None) };
        let Some(exefs) = exefs.as_object() else { return Err("not a table".into()) };
        if let Some(k) = exefs.keys().find(|k| *k != "choice") {
            return Err(format!("no field \"{}\": choice", k.escape_debug()));
        }
        let Some(choice) = exefs.get("choice") else { return Ok(None) };
        let Some(choice) = choice.as_object() else { return Err("\"choice\" is not a table".into()) };
        if let Some(k) = choice.keys().find(|k| !["setting", "folders"].contains(&k.as_str())) {
            return Err(format!("\"choice\" has no field \"{}\": setting, folders", k.escape_debug()));
        }
        let Some(setting) = choice.get("setting").and_then(Value::as_str) else {
            return Err("\"choice\" needs \"setting\", the id of one of the mod's settings".into());
        };
        let folders: Option<Vec<String>> = choice
            .get("folders")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().map(|f| f.as_str().map(str::to_owned)).collect());
        let Some(folders) = folders.filter(|f| f.len() <= OPTIONS_MAX) else {
            return Err("\"choice\" needs \"folders\", a folder of exefs/ for each option".into());
        };
        let named: Vec<&String> = folders.iter().filter(|f| !f.is_empty()).collect();
        if let Some(bad) = named.iter().find(|f| !folder_ok(f)) {
            return Err(format!(
                "\"{}\" is not a folder's name (1 to {FOLDER_LEN_MAX} of a-z, 0-9, _ and -, or \"\" for no patch)",
                bad.escape_debug()
            ));
        }
        if named.is_empty() {
            return Err("\"folders\" names no folder".into());
        }
        if let Some(twice) = named.iter().enumerate().find(|(i, f)| named[..*i].contains(f)) {
            return Err(format!("\"folders\" names \"{}\" twice", twice.1));
        }
        Ok(Some(Choice { setting: setting.to_owned(), folders }))
    }

    /// The `[exefs.choice]` of a `mod.toml`'s text; `None` for none, or one that is refused (the game holds that mod).
    #[must_use]
    pub fn read(text: &[u8]) -> Option<Choice> {
        Choice::of(&crate::to_value(text).ok()?).ok()?
    }

    /// The table [`Choice::text`] is of.
    #[must_use]
    pub fn of_text(text: &str) -> Option<Choice> {
        let mut lines = text.strip_suffix('\n')?.split('\n').map(str::to_owned);
        Some(Choice { setting: lines.next()?, folders: lines.collect() })
    }

    /// The folders it names, in the options' order.
    pub fn named(&self) -> impl Iterator<Item = &str> {
        self.folders.iter().map(String::as_str).filter(|f| !f.is_empty())
    }

    /// The table's canonical text: what the hash of the mod's code holds of it, so an acceptance is of which option
    /// applies which patches too.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}\n{}\n", self.setting, self.folders.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Result<Option<Choice>, String> {
        Choice::of(&crate::to_value(text.as_bytes()).unwrap())
    }

    #[test]
    fn a_choice_names_a_folder_for_each_option() {
        let c = of("[exefs.choice]\nsetting = \"style\"\nfolders = [\"\", \"bird\", \"z-2\"]\n").unwrap().unwrap();
        assert_eq!((c.setting.as_str(), c.named().collect::<Vec<_>>()), ("style", vec!["bird", "z-2"]));
        assert_eq!(c.text(), "style\n\nbird\nz-2\n");
        assert_eq!(Choice::of_text(&c.text()), Some(c));
        assert_eq!(Choice::of_text("s\na\n\n").unwrap().folders, ["a", ""], "the last option has none");
        assert_eq!(of("id = \"a/b\"\n"), Ok(None));
        assert_eq!(of("[exefs]\n"), Ok(None));
    }

    #[test]
    fn a_choice_out_of_shape_is_refused() {
        let folders = |f: &str| format!("[exefs.choice]\nsetting = \"s\"\nfolders = {f}\n");
        for (text, why) in [
            ("exefs = 1\n".to_owned(), "not a table"),
            ("[exefs]\nother = 1\n".into(), "no field \"other\""),
            ("[exefs]\nchoice = 1\n".into(), "\"choice\" is not a table"),
            ("[exefs.choice]\nfolders = [\"a\"]\n".into(), "needs \"setting\""),
            ("[exefs.choice]\nsetting = \"s\"\n".into(), "needs \"folders\""),
            ("[exefs.choice]\nsetting = \"s\"\nfolders = [\"a\"]\nx = 1\n".into(), "no field \"x\""),
            (folders("[1]"), "needs \"folders\""),
            (folders("[]"), "names no folder"),
            (folders("[\"\", \"\"]"), "names no folder"),
            (folders("[\"a\", \"a\"]"), "\"a\" twice"),
            (folders("[\"../a\"]"), "is not a folder's name"),
            (folders("[\"A\"]"), "is not a folder's name"),
            (folders("[\"a/b\"]"), "is not a folder's name"),
            (folders(&format!("[{}]", "\"\",".repeat(OPTIONS_MAX + 1))), "needs \"folders\""),
        ] {
            let got = of(&text).unwrap_err();
            assert!(got.contains(why), "{text:?}: {got}");
            assert_eq!(Choice::read(text.as_bytes()), None);
        }
    }
}
