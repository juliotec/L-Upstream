//! What the tests of the mods' settings data share: the checkout's root and every built-in mod's manifest.
#![allow(dead_code)]
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// A file of the checkout as text.
pub fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// (mod folder, manifest) of every mod with a manifest (every game's and each game's own), sorted by folder.
pub fn manifests() -> Vec<(String, Value)> {
    mod_manifest::system_folders(&root())
        .into_iter()
        .map(|(name, _)| {
            let m = manifest(&name);
            (name, m)
        })
        .collect()
}

/// A system mod's folder, by its name.
pub fn folder_of(name: &str) -> PathBuf {
    let all = mod_manifest::system_folders(&root());
    root().join(&all.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no system mod {name}")).1)
}

/// The system mod `folder`'s manifest.
pub fn manifest(folder: &str) -> Value {
    let text = std::fs::read(folder_of(folder).join(mod_manifest::NAME)).expect("mod.toml");
    mod_manifest::to_value(&text).unwrap_or_else(|e| panic!("{folder}: {e}"))
}

/// A manifest's settings.
pub fn settings(manifest: &Value) -> Vec<Value> {
    manifest.get("settings").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// {id: setting} of one mod's settings.
pub fn rows(folder: &str) -> std::collections::BTreeMap<String, Value> {
    settings(&manifest(folder)).into_iter().map(|s| (s["id"].as_str().expect("id").to_owned(), s)).collect()
}

pub fn str_of<'a>(s: &'a Value, key: &str) -> Option<&'a str> {
    s.get(key).and_then(Value::as_str)
}

/// The menu's strings files: (language, {english: translation}), English's own left out when `no_en`.
pub fn strings(dir: &str, no_en: bool) -> Vec<(String, std::collections::BTreeMap<String, String>)> {
    let mut out: Vec<(String, std::collections::BTreeMap<String, String>)> = std::fs::read_dir(root().join(dir))
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let lang = name.strip_suffix(".json")?.to_owned();
            if no_en && lang == "en" {
                return None;
            }
            let table =
                serde_json::from_slice(&std::fs::read(e.path()).ok()?).unwrap_or_else(|err| panic!("{name}: {err}"));
            Some((lang, table))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
