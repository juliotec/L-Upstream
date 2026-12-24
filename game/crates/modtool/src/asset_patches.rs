//! A mod's asset patches (`romfs/<path>.lspatch`, docs/modding/lspatch.md) as its files show them, without the game:
//! which patch of a path the game applies, and what is wrong with them. What `mod check`, `mod pack` and
//! `modpack check` say, and what `mod asset` finds a patch by.

use std::collections::{BTreeMap, BTreeSet};

use content::asset_patch::{needs_feature, problems};
use content::binpatch::{FEATURE, target_of};
use content::layers;

/// A mod's asset patches and the files it ships whole, by path as the game takes it ([`layers::key`]).
#[derive(Debug, Default)]
pub(crate) struct Index {
    /// The patch the game applies at each path: its own path in the mod.
    pub patches: BTreeMap<String, String>,
    /// The paths of the files it ships whole.
    pub whole: BTreeSet<String>,
}

impl Index {
    /// Of the mod's files (their paths in it, with `/`): as the loader's walk finds them, `romfs/` over `romfslite/`
    /// and in each the last by path; a folder named `.zs` holds an archive's members, never a patch.
    pub(crate) fn of<'a>(files: impl Iterator<Item = &'a str>) -> Index {
        let mut all: Vec<(bool, &str, &str)> = files
            .filter_map(|f| {
                let (top, rel) = f.split_once('/')?;
                (matches!(top, "romfs" | "romfslite")).then_some((top == "romfs", rel, f))
            })
            .filter(|(_, rel, _)| !rel.rsplit('/').skip(1).any(content::merge::is_zs))
            .collect();
        all.sort_unstable_by_key(|&(romfs, rel, _)| (romfs, rel.as_bytes()));
        let mut out = Index::default();
        for (_, rel, f) in all {
            match target_of(rel) {
                Some(target) => _ = out.patches.insert(layers::key(target), f.to_owned()),
                None => _ = out.whole.insert(layers::key(rel)),
            }
        }
        out
    }

    /// The path in the RomFS the patch of `key` is of, as its file's name spells it.
    pub(crate) fn rel(&self, key: &str) -> Option<&str> {
        self.patches.get(key).map(|f| rel_of(f))
    }
}

/// The path in the RomFS that a patch at `file` in the mod is of.
fn rel_of(file: &str) -> &str {
    let rel = file.split_once('/').map_or(file, |(_, rel)| rel);
    target_of(rel).unwrap_or(rel)
}

/// Something wrong with a mod's asset patches.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Finding {
    /// The file's path in the mod (`None`: its manifest).
    pub file: Option<String>,
    /// The check's code.
    pub code: &'static str,
    /// The mod does not work as shipped; else a warning.
    pub error: bool,
    pub text: String,
}

/// What is wrong with the asset patches among a mod's `files` (their paths in it, read by `read`): one that is damaged,
/// or whose source the mod does not make as the patch names it; and a manifest that lacks the feature a patch asks for
/// (`requires` is its list; `None`: it has no manifest that reads).
pub(crate) fn judge<'a>(
    files: impl Iterator<Item = &'a str>,
    read: impl Fn(&str) -> Result<Vec<u8>, String>,
    requires: Option<&[String]>,
) -> Vec<Finding> {
    let index = Index::of(files);
    let mut out = Vec::new();
    let mut patches = Vec::with_capacity(index.patches.len());
    let mut asks: Option<&str> = None;
    for (key, file) in &index.patches {
        let find = |code, error, text| Finding { file: Some(file.clone()), code, error, text };
        match read(file) {
            Err(why) => out.push(find("romfs.patch", true, format!("cannot be read: {why}"))),
            Ok(bytes) => {
                if needs_feature(&bytes) && asks.is_none() {
                    asks = Some(file);
                }
                if index.whole.contains(key) {
                    let text = format!("the mod ships {} whole too, which the game serves instead", rel_of(file));
                    out.push(find("romfs.patch", false, text));
                }
                patches.push((rel_of(file).to_owned(), bytes));
            }
        }
    }
    for (rel, why) in problems(&patches, &|key| index.whole.contains(key)) {
        let key = layers::key(&rel);
        if !index.whole.contains(&key) {
            let text = format!("the game will not apply it: {why}");
            out.push(Finding { file: index.patches.get(&key).cloned(), code: "romfs.patch", error: true, text });
        }
    }
    if let (Some(file), Some(requires)) = (asks, requires)
        && !requires.iter().any(|r| r == FEATURE)
    {
        out.push(Finding {
            file: None,
            code: "manifest.requires",
            error: true,
            text: format!(
                "add \"{FEATURE}\" to \"requires\": {file} names the files it is made from, which an older Longshot does \
                 not read: it would run the mod without that file"
            ),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use content::binpatch::{Given, Kind, make, make_from};

    use super::*;

    #[test]
    fn a_mods_patches_are_judged_by_its_files_alone() {
        let (a, b, c) = (vec![1u8; 900], vec![2u8; 700], vec![3u8; 500]);
        let first = make_from(&[Given { kind: Kind::Game, path: "D/A.bin", data: &a }], &b).unwrap();
        let second = make_from(&[Given { kind: Kind::Mine, path: "d/b.bin", data: &b }], &c).unwrap();
        let plain = make(&a, &b).unwrap();
        let judged = |files: &[(&str, &[u8])], requires: &[&str]| -> Vec<(String, bool, String)> {
            let requires: Vec<String> = requires.iter().map(|r| (*r).to_owned()).collect();
            let get = |f: &str| files.iter().find(|x| x.0 == f).map(|x| x.1.to_vec()).ok_or_else(|| "gone".to_owned());
            judge(files.iter().map(|f| f.0), get, Some(&requires))
                .into_iter()
                .map(|f| (f.file.unwrap_or_default(), f.error, f.text))
                .collect()
        };
        let both: &[(&str, &[u8])] = &[("romfs/D/B.bin.lspatch", &first), ("romfslite/D/C.bin.LSPATCH", &second)];
        assert_eq!(judged(both, &[FEATURE]), []);
        let none = judged(both, &[]);
        assert!(none.len() == 1 && none[0].1 && none[0].2.contains(FEATURE), "{none:?}");
        // (patches of the game's own files ask for nothing, and other files are none)
        assert_eq!(judged(&[("romfs/D/A.bin.lspatch", &plain), ("x.lspatch", b"no"), ("romfs/a.txt", b"")], &[]), []);
        // (a source missing, damaged, or shipped whole)
        let alone = judged(&both[1..], &[FEATURE]);
        assert!(alone.len() == 1 && alone[0].0 == "romfslite/D/C.bin.LSPATCH", "{alone:?}");
        assert!(alone[0].1 && alone[0].2.contains("d/b.bin, was not made"), "{alone:?}");
        assert_eq!(judged(&[(both[0].0, &first[..90]), both[1]], &[FEATURE]).len(), 2);
        let whole = judged(&[both[0], both[1], ("romfslite/d/B.bin", &b)], &[FEATURE]);
        assert_eq!(whole.iter().map(|f| f.1).collect::<Vec<_>>(), [false, true], "{whole:?}");
        // (romfs/'s patch over romfslite/'s of the same path; a file in an archive's folder is a member)
        assert_eq!(judged(&[both[0], ("romfslite/d/b.bin.lspatch", b"damaged"), both[1]], &[FEATURE]), []);
        assert_eq!(judged(&[("romfs/P.pack.zs/x.lspatch", b"a member")], &[]), []);
    }
}
