use super::*;

fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/tmp"));
    let d = base.join(format!("code-mods-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(d: &Path, rel: &str, bytes: &[u8]) {
    let p = d.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

#[test]
fn the_walk_finds_folders_packages_and_switched_off_names() {
    let d = scratch("walk");
    put(&d, "a/b/mod.toml", b"id = \"a/b\"\n");
    put(&d, "a/b/deeper/mod.toml", b"id = \"x/y\"\n");
    put(&d, "emu/romfs/x", b"x");
    put(&d, "exefs_patches/set/1.ips", b"P");
    put(&d, "p.lsmod", b"zip");
    put(&d, "notes.txt", b"x");
    put(&d, "-off/mod.toml", b"id = \"o/f\"\n");
    put(&d, ".hidden/mod.toml", b"id = \"h/h\"\n");
    let got: Vec<(String, What)> = walk(&Fs, &d, "", 0).into_iter().map(|s| (s.rel, s.what)).collect();
    let rels: Vec<&str> = got.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(rels, ["-off", "a/b", "emu", "exefs_patches/set", "p.lsmod"], "{got:?}");
    assert_eq!(got[0].1, What::Off);
    assert!(matches!(got[1].1, What::Folder { manifest: true, .. }));
    assert!(matches!(got[2].1, What::Folder { manifest: false, romfs: true, .. }));
    assert!(matches!(got[3].1, What::Folder { patch_set: true, .. }));
    assert_eq!(got[4].1, What::Package);
    std::fs::remove_dir_all(&d).unwrap();
}

/// The cases of the old atmosphere walk: the folder's name is `exefs_patches` in any case; a folder there with no
/// patch file is not a mod; patch files in another folder are not; a name starting with `_` is off.
#[test]
fn a_patch_set_is_only_a_folder_of_patch_files_in_exefs_patches() {
    let d = scratch("patch-set");
    put(&d, "pack/atmosphere/exefs_patches/fps/e0.ips", b"P");
    put(&d, "pack/atmosphere/exefs_patches/fps/more.pchtxt", b"@nsobid-e0\n");
    put(&d, "pack/atmosphere/exefs_patches/fps/readme.txt", b"x");
    put(&d, "pack/atmosphere/exefs_patches/notes/readme.txt", b"no patch files");
    put(&d, "other/patches/x/e0.ips", b"P");
    put(&d, "Upper/ATMOSPHERE/EXEFS_PATCHES/Cap/E0.IPS", b"P");
    put(&d, "pack/atmosphere/exefs_patches/_off/e0.ips", b"P");
    put(&d, "plain/romfs/a.txt", b"x");
    let got: Vec<(String, What)> = walk(&Fs, &d, "", 0).into_iter().map(|s| (s.rel, s.what)).collect();
    let rels: Vec<&str> = got.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(
        rels,
        [
            "Upper/ATMOSPHERE/EXEFS_PATCHES/Cap",
            "pack/atmosphere/exefs_patches/_off",
            "pack/atmosphere/exefs_patches/fps",
            "plain",
        ],
        "{got:?}"
    );
    assert!(matches!(got[0].1, What::Folder { patch_set: true, exefs: false, .. }));
    assert_eq!(got[1].1, What::Off);
    assert!(matches!(got[2].1, What::Folder { patch_set: true, .. }));
    assert!(matches!(got[3].1, What::Folder { romfs: true, patch_set: false, .. }));
    let files = patch_set_files(&InTree { tree: &Fs, dir: &d.join("pack/atmosphere/exefs_patches/fps") });
    assert_eq!(
        files,
        [("exefs/e0.ips".to_owned(), b"P".to_vec()), ("exefs/more.pchtxt".to_owned(), b"@nsobid-e0\n".to_vec()),]
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_folders_and_a_pins_exefs_is_code_a_packages_is_not() {
    let d = scratch("code");
    put(&d, "m/sites.toml", b"format = 1\n");
    put(&d, "m/exefs/A.ips", b"PATCH");
    put(&d, "m/exefs/subsdk9", b"MOD");
    put(&d, "m/exefs/other.bin", b"no");
    let folder = code_files(&InTree { tree: &Fs, dir: &d.join("m") }, true);
    let names: Vec<&str> = folder.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["exefs/A.ips", "exefs/subsdk9", "sites.toml"]);
    assert!(exefs_read(Place::Folder) && exefs_read(Place::Pin) && !exefs_read(Place::Package));
    let zip =
        testkit::zip_stored(&[("mod.toml", b"id = \"a/p\"\n"), ("sites.toml", b"format = 1\n"), ("exefs/A.ips", b"P")]);
    put(&d, "p.lsmod", &zip);
    let p = mod_store::PackageFiles::open(&d.join("p.lsmod"), None).unwrap();
    let packed = code_files(&InFiles(&p), false);
    assert_eq!(packed, [(SITES.to_owned(), b"format = 1\n".to_vec())]);
    assert_eq!(code_hash(&packed), code_hash(&code_files(&InTree { tree: &Fs, dir: &d.join("m") }, false)));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn find_reads_a_profiles_folders_packages_and_store_pins() {
    let d = scratch("find");
    let profile = d.join("profile");
    put(&profile, "mods/f/mod.toml", b"id = \"a/folder\"\npermissions = [\"hooks.unsafe\"]\n");
    put(&profile, "mods/f/sites.toml", b"format = 1\n# folder\n");
    let zip = testkit::zip_stored(&[("mod.toml", b"id = \"a/packed\"\n"), ("sites.toml", b"format = 1\n# packed\n")]);
    put(&profile, "mods/packed.lsmod", &zip);
    // (a package and a folder of one id: the folder wins whatever the order)
    let dup = testkit::zip_stored(&[("mod.toml", b"id = \"a/folder\"\n"), ("sites.toml", b"x")]);
    put(&profile, "mods/aaa.lsmod", &dup);
    let store_dir = d.join("store");
    let store = mod_store::Store::at(&store_dir);
    let meta = mod_store::Meta {
        id: "a/stored".into(),
        version: "1.0.0".into(),
        source: mod_store::Source::default(),
        expected: None,
    };
    let input = |p: &str, b: &[u8]| mod_store::Input { path: p.into(), data: mod_store::Data::Bytes(b.to_vec()) };
    let rec = store
        .put(
            &meta,
            vec![input("mod.toml", b"id = \"a/stored\"\n"), input("sites.toml", b"format = 1\n# stored\n")],
            std::time::SystemTime::UNIX_EPOCH,
        )
        .unwrap();
    put(
        &profile,
        "profile.json",
        format!(r#"{{"v":1,"mods":[{{"id":"a/stored","version":"1.0.0","hash":"{}","on":true}}]}}"#, rec.hash)
            .as_bytes(),
    );
    let found = find(&profile, Some(&store_dir));
    let got: Vec<(&str, Place, Vec<String>)> = found.iter().map(|m| (m.id.as_str(), m.place, m.names())).collect();
    assert_eq!(
        got,
        [
            ("a/folder", Place::Folder, vec![SITES.to_owned()]),
            ("a/packed", Place::Package, vec![SITES.to_owned()]),
            ("a/stored", Place::Pin, vec![SITES.to_owned()]),
        ]
    );
    assert_eq!(found[2].path, pin_dir(&store_dir, "a/stored", "1.0.0", &rec.hash));
    assert!(find(&profile, None).iter().all(|m| m.place != Place::Pin), "no store: no pins");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_pins_folder_names_its_pin() {
    let s = Path::new("/s");
    let p = pin_dir(s, "a/b", "1.0", "ABC").join("x/y");
    assert!(is_pin(s, &p));
    let (pin, rest) = pin_of(s, &p).unwrap();
    assert_eq!(pin, ("a/b".into(), "1.0".into(), "abc".into()));
    assert_eq!(rest, ["x", "y"]);
    assert_eq!(pin_wanted(false, Some("1"), Some("h")), Some(("1".into(), "h".into())));
    assert_eq!(pin_wanted(true, Some("1"), Some("h")), None);
    assert_eq!(pin_wanted(false, Some(""), Some("h")), None);
}

/// A mod's hash is over every option's patches and the table that says which applies: an option that is not the chosen one
/// edited, or two options swapped in the table, is code the player has not accepted.
#[test]
fn the_hash_covers_every_option_and_the_table() {
    let d = scratch("choice");
    let toml = |folders: &str| {
        format!("id = \"a/fly\"\npermissions = [\"exefs\"]\n[exefs.choice]\nsetting = \"style\"\nfolders = {folders}\n")
    };
    put(&d, "m/mod.toml", toml("[\"bird\", \"z\", \"\"]").as_bytes());
    put(&d, "m/exefs/all.ips", b"ALL");
    put(&d, "m/exefs/bird/fly.ips", b"BIRD");
    put(&d, "m/exefs/z/fly.ips", b"Z");
    put(&d, "m/exefs/z/notes.txt", b"no patch");
    put(&d, "m/exefs/unnamed/fly.ips", b"NO");
    let code = |exefs| code_files(&InTree { tree: &Fs, dir: &d.join("m") }, exefs);
    let names: Vec<String> = code(true).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["exefs/all.ips", "exefs/bird/fly.ips", "exefs/z/fly.ips", choice::ENTRY]);
    assert_eq!(choice_in(&code(true)).unwrap().folders, ["bird", "z", ""]);
    assert!(code(false).is_empty(), "none of it without the permission");
    let c = choice_in(&code(true)).unwrap();
    assert!(is_code_file("exefs/z/fly.ips", true, Some(&c)) && !is_code_file("exefs/z/fly.ips", true, None));
    assert!(
        !is_code_file("exefs/unnamed/fly.ips", true, Some(&c)) && !is_code_file("exefs/z/fly.ips", false, Some(&c))
    );
    let hash = || code_hash(&code(true));
    let was = hash();
    put(&d, "m/exefs/z/fly.ips", b"Y");
    assert_ne!(hash(), was, "an option edited, whichever is chosen");
    put(&d, "m/exefs/z/fly.ips", b"Z");
    assert_eq!(hash(), was);
    put(&d, "m/mod.toml", toml("[\"z\", \"bird\", \"\"]").as_bytes());
    assert_ne!(hash(), was, "the table");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A mod's files where a name opens in any case, as on Windows and macOS: `exefs/Bird` opens as `exefs/bird`.
struct AnyCase(&'static [(&'static str, &'static str)]);

impl ModRead for AnyCase {
    fn kind(&self, rel: &str) -> Option<Kind> {
        let dir = format!("{}/", rel.to_lowercase());
        let is = |f: &&(&str, &str)| f.0.eq_ignore_ascii_case(rel);
        let file = self.0.iter().find(is).map(|_| Kind::File);
        file.or_else(|| self.0.iter().any(|f| f.0.to_lowercase().starts_with(&dir)).then_some(Kind::Dir))
    }

    fn list(&self, rel: &str) -> Vec<(String, Kind)> {
        let dir = format!("{}/", rel.to_lowercase());
        let under = self.0.iter().filter(|f| f.0.to_lowercase().starts_with(&dir));
        let mut out: Vec<_> = under
            .map(|f| match f.0[dir.len()..].split_once('/') {
                Some((folder, _)) => (folder.to_owned(), Kind::Dir),
                None => (f.0[dir.len()..].to_owned(), Kind::File),
            })
            .collect();
        out.dedup();
        out
    }

    fn read(&self, rel: &str, _: u64) -> Option<Vec<u8>> {
        self.0.iter().find(|f| f.0.eq_ignore_ascii_case(rel)).map(|f| f.1.as_bytes().to_vec())
    }
}

/// A folder in other capitals than the table's opens by the table's name on some systems. It is no option's: were it
/// one for the build alone, its patches could change with the hash the player accepted staying as it is.
#[test]
fn an_options_folder_is_the_one_listed_by_its_very_name() {
    let m = AnyCase(&[
        ("mod.toml", "[exefs.choice]\nsetting = \"style\"\nfolders = [\"z\", \"bird\", \"gone\"]\n"),
        ("exefs/Bird/fly.ips", "BIRD"),
        ("exefs/z/fly.ips", "Z"),
    ]);
    assert_eq!(m.kind("exefs/bird"), Some(Kind::Dir), "it opens");
    assert_eq!(option_folders(&m, &choice_of(&m).unwrap()), ["z"]);
    let names: Vec<String> = code_files(&m, true).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["exefs/z/fly.ips", choice::ENTRY]);
}
