use super::*;
use crate::testing::{FakeBuilder, Scratch, toml_of};

fn setup(name: &str) -> (Scratch, FakeBuilder) {
    let s = Scratch::new(name);
    let mut builder = FakeBuilder::new(name);
    s.write("profile/profile.json", r#"{"v":1,"name":"Ordinary","game":"my-copy","version":"v4.3.0","mods":[]}"#);
    builder.profile_dir = Some(s.path().join("profile"));
    builder.output = OutputMode::Json;
    (s, builder)
}
fn run(b: &FakeBuilder, args: &[&str]) -> Value {
    let (r, text) = b.run(args);
    assert!(r.is_ok(), "{args:?}: {text}");
    serde_json::from_str::<Value>(&text).unwrap()["result"].clone()
}

#[test]
fn private_pack_round_trip_and_update_preserve_saves_and_overrides() {
    let (s, mut b) = setup("pack-round-trip");
    let dir = s.path().join("profile");
    let profile = read(&dir.join("profile.json")).unwrap();
    let own = run(&b, &["modpack", "new", "--name", "Race Night"]);
    assert_eq!(own["folder"], "local.race-night");
    let source = resolve(&dir, "local.race-night").unwrap();
    // The builder doing the import is too new for this pack. It can still install it for v4.
    s.write("new/version.json", r#"{"version":"v5.0.0"}"#);
    b.version_dir = Some(s.path().join("new"));
    let mut author = FakeBuilder::new("pack-author");
    author.profile_dir = Some(source.clone());
    author.output = OutputMode::Json;
    s.write("timer/mod.toml",toml_of(r#"{"id":"me/timer","name":"Timer","version":"1.0.0","optionalPermissions":["memory.read"],"dependencies":["longshot < 5.0.0"],"settings":[{"id":"zoom","label":"Zoom","type":"toggle","store":"options"}]}"#));
    run(&author, &["add", s.path().join("timer").to_str().unwrap()]);
    s.write("profile/modpacks/local.race-night/settings/settings.toml", "[\"me/timer\"]\nzoom=true\n");
    let path = s.path().join("race.lsmodpack");
    let filename = path.to_str().unwrap();
    let export = |version: &str| {
        run(
            &b,
            &[
                "modpack",
                "export",
                "local.race-night",
                "--id",
                "me/race",
                "--version",
                version,
                "--out",
                filename,
                "--longshot",
                ">= 4.2.0",
                "--summary",
                "Short summary",
                "--description",
                "Different description",
                "--presets",
            ],
        )
    };
    let sent = export("1.0.0");
    assert_eq!(sent["publishable"], false);
    assert_eq!(run(&b, &["modpack", "check", filename])["presets"]["me/timer"]["zoom"], true);
    assert!(b.run(&["modpack", "check", filename, "--check-index"]).0.is_err());
    assert!(content::archive::Archive::open(&path, None).is_err(), "ordinary packages still forbid nested files");
    let preview = run(&b, &["modpack", "plan", filename]);
    assert_eq!(preview["mods"][0]["optional_permissions"], json!(["memory.read"]));
    assert_eq!(preview["mods"][0]["unsafe"], true);
    assert_eq!(preview["update"], false);
    assert_eq!(preview["added"], json!(["me/timer"]));
    assert!(!dir.join("modpacks/me.race").exists());
    assert!(b.run(&["modpack", "install", filename, "--sha256", "stale"]).0.is_err());
    assert!(!dir.join("modpacks/me.race").exists());
    let first = run(&b, &["modpack", "install", filename]);
    assert_eq!(first["origin"]["sha256"], sent["sha256"]);
    let rows = run(&b, &["modpack", "list"]);
    let row = rows["packs"].as_array().unwrap().iter().find(|row| row["folder"] == "me.race").unwrap();
    assert_eq!(row["summary"], "Short summary");
    assert_eq!(row["description"], "Different description");
    assert_eq!(row["longshot"], ">= 4.2.0");
    assert_eq!(run(&b, &["modpack", "plan", filename])["existing"], json!(["me.race"]));
    let mut player = FakeBuilder::new("pack-player");
    player.profile_dir = Some(dir.join("modpacks/me.race"));
    player.output = OutputMode::Json;
    player.version_dir = b.version_dir.clone();
    assert_eq!(run(&player, &["fits"])["versions"][0]["fits"], false);
    s.write("older/version.json", r#"{"version":"v4.3.0"}"#);
    player.version_dir = Some(s.path().join("older"));
    assert_eq!(run(&player, &["fits"])["versions"][0]["fits"], true);
    let fits = run(&player, &["fits", "--versions", "v4.1.0,v4.2.0,pr-100"]);
    assert_eq!(fits["versions"][0]["fits"], false);
    assert!(fits["versions"][1]["fits"].is_null());
    assert!(!fits["versions"][1]["reason"].as_str().unwrap().is_empty());
    assert!(fits["versions"][2]["reason"].as_str().unwrap().contains("built"));
    assert!(b.run(&["modpack", "install", filename]).0.is_err());
    let pack = resolve(&dir, "me.race").unwrap();
    assert!(!pack.join("trust.json").exists());
    let save = s.write("profile/modpacks/me.race/saves/save/0001/slot_01/progress.sav", "fixture");
    s.write("profile/modpacks/me.race/saves/save/.profiles/test/save-work/0001/slot_01/progress.sav", "pending");
    let settings = s.write("profile/modpacks/me.race/settings/settings.toml", "[\"me/timer\"]\nzoom=false\n");
    profile::edit(&pack, |p| {
        p.entry_mut("me/timer").unwrap().set_on(false);
        p.write_down("system/discord", None, false);
        p.write_down("system/menu", None, true);
        Ok(())
    })
    .unwrap();
    assert_eq!(run(&b, &["modpack", "plan", filename])["update"], false);
    export("1.1.0");
    assert_eq!(run(&b, &["modpack", "plan", filename])["update"], true);
    assert_eq!(run(&b, &["modpack", "plan", filename, "--copy"])["update"], false);
    assert_eq!(run(&b, &["modpack", "install", filename, "--copy"])["folder"], "me.race-2");
    assert_eq!(run(&b, &["modpack", "plan", filename])["update"], false, "multiple copies need an explicit target");
    assert_eq!(run(&b, &["modpack", "plan", filename, "--pack", "me.race"])["update"], true);
    #[cfg(unix)]
    {
        let unsupported = pack.join("link");
        std::os::unix::fs::symlink(&save, &unsupported).unwrap();
        assert!(b.run(&["modpack", "update", filename, "--pack", "me.race"]).0.is_err());
        assert_eq!(metadata(&pack).unwrap()["origin"]["sha256"], sent["sha256"]);
        assert!(settings.is_file());
        fs::remove_file(unsupported).unwrap();
    }
    let update = run(&b, &["modpack", "update", filename, "--pack", "me.race"]);
    assert_eq!(update["mods"][0]["on"], false);
    assert_eq!(update["saves"], 1);
    let updated = Profile::read(&pack).unwrap();
    assert!(!updated.entry("system/discord").unwrap().on());
    assert!(updated.entry("system/menu").unwrap().on());
    let again = s.path().join("again.lsmodpack");
    run(
        &b,
        &["modpack", "export", "me.race", "--id", "me/again", "--version", "1.0.0", "--out", again.to_str().unwrap()],
    );
    let checked = run(&b, &["modpack", "check", again.to_str().unwrap()]);
    assert_eq!(checked["mods"].as_array().unwrap().len(), 1);
    assert_eq!(checked["mods"][0]["id"], "me/timer");
    assert!(settings.is_file());
    let scopes = ["modstore/global", "modstore/profile/default", "saves/modstore/save/0001/slot_01"];
    for scope in scopes {
        s.write(&format!("profile/modpacks/me.race/{scope}/me~timer+settings.json"), "override");
        s.write(&format!("profile/modpacks/me.race/{scope}/me~timer.json"), "data");
    }
    s.write("profile/modpacks/me.race/mods/extra/my-file", "keep my edits");
    profile::edit(&pack, |p| {
        p.remove("me/timer")?;
        Ok(())
    })
    .unwrap();
    s.write(
        "profile/modpacks/me.race/trust.json",
        r#"{"v":1,"mods":[{"id":"me/timer","from":"old","granted":["memory.read"]}]}"#,
    );
    let reset = run(&b, &["modpack", "reset", "me.race"]);
    assert_eq!(
        read(&Path::new(reset["backup"].as_str().unwrap()).join("mods/extra/my-file")).unwrap(),
        b"keep my edits"
    );
    assert!(!pack.join("mods/extra").exists());
    assert!(profile::Trust::read(&pack).unwrap().granted("me/timer", "old").is_empty());
    for scope in scopes {
        assert!(!pack.join(scope).join("me~timer+settings.json").exists());
        assert_eq!(read(&pack.join(scope).join("me~timer.json")).unwrap(), b"data");
    }
    assert_eq!(reset["mods"][0]["on"], true);
    assert!(!settings.exists());
    assert_eq!(read(&save).unwrap(), b"fixture");
    let mut meta = metadata(&pack).unwrap();
    meta["save_names"] = json!({"slot_01":"Practice"});
    write_json(&pack, &meta).unwrap();
    let fresh = run(&b, &["modpack", "duplicate", "me.race", "--name", "Fresh"]);
    assert!(fresh.get("save_names").is_none());
    let copy = run(&b, &["modpack", "duplicate", "me.race", "--name", "Another", "--with-saves"]);
    assert_eq!(copy["saves"], 1);
    assert_eq!(copy["save_names"], meta["save_names"]);
    assert!(b.run(&["modpack", "remove", "../profile", "--yes"]).0.is_err());
    assert!(b.run(&["modpack", "remove", "me.race"]).0.is_err());
    run(&b, &["modpack", "remove", "me.race", "--yes"]);
    assert!(!pack.exists());
    assert_eq!(profile, read(&dir.join("profile.json")).unwrap());
}

#[test]
fn reject_unknown_fields_duplicate_pins_and_unrelated_tables() {
    let manifest = "v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nlongshot='>= 4'\nsummary=''\ndescription=''\n";
    let pin = format!("[[mods]]\nid='me/timer'\nversion='1.0.0'\nsha256='{}'\n", "a".repeat(64));
    for extra in [
        "unknown=1\n",
        "[[mods]]\nid='me/timer'",
        "[trust]",
        &format!("{pin}{pin}"),
        &format!("{pin}repo='https://example.org/index'"),
    ] {
        assert!(Manifest::parse(format!("{manifest}{extra}").as_bytes(), false).is_err(), "{extra}");
    }
    for id in ["system/video", "lines", "not/listed"] {
        assert!(
            Package::check(
                [
                    ("modpack.toml".into(), format!("{manifest}{pin}").into_bytes()),
                    ("settings.toml".into(), format!("[\"{id}\"]\nspeed=1").into_bytes())
                ]
                .into(),
                false
            )
            .is_err()
        );
    }
}

#[test]
fn failed_staging_leaves_no_install_or_partial_update() {
    let (s, _) = setup("pack-atomic");
    let path = s.path().join("profile/modpacks/local.one");
    let fail = |stage: &Path| {
        fs::write(stage.join("profile.json"), "new").unwrap();
        Err(failed("interrupted"))
    };
    assert!(disk::stage(&path, &[], fail).is_err());
    assert!(!path.exists());
    fs::create_dir(&path).unwrap();
    fs::write(path.join("profile.json"), "old").unwrap();
    assert!(disk::stage(&path, &["profile.json"], fail).is_err());
    assert_eq!(read(&path.join("profile.json")).unwrap(), b"old");
    // The first file has already gone live when the second rename finds no parent.
    assert!(
        disk::stage(&path, &["profile.json", "missing/field"], |stage| {
            fs::write(stage.join("profile.json"), "new").unwrap();
            fs::create_dir(stage.join("missing")).unwrap();
            fs::write(stage.join("missing/field"), "data").unwrap();
            Ok(())
        })
        .is_err()
    );
    assert_eq!(read(&path.join("profile.json")).unwrap(), b"old");
}

#[test]
fn signed_pack_index_rejects_a_changed_list_and_unknown_format() {
    let (sk, key) = repo::tests::keys(7);
    let bytes = serde_json::to_vec(&json!({"v":1,"name":"Example","key":key,"packs":[]})).unwrap();
    let sig = repo::tests::sign(&sk, &bytes);
    assert!(catalog::verified(&bytes, &sig, &key).is_ok());
    let bad = serde_json::to_vec(&json!({"v":2,"name":"Example","key":key,"packs":[]})).unwrap();
    assert!(catalog::verified(&bad, &sig, &key).is_err());
    assert!(catalog::verified(&bad, &repo::tests::sign(&sk, &bad), &key).is_err());
}

#[test]
fn a_standalone_nightly_is_judged_by_min_nightly() {
    let (s, mut b) = setup("pack-nightly");
    s.write("version/builds/default/longshot_version.txt", "version=nightly-1747-8283a504\n");
    b.version_dir = Some(s.path().join("version"));
    s.write(
        "tool/mod.toml",
        "id = \"me/tool\"\nname = \"Tool\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\nminNightly = 1748\n",
    );
    run(&b, &["add", s.path().join("tool").to_str().unwrap()]);
    assert_eq!(run(&b, &["version-info"])["version"], "nightly-1747-8283a504");
    let row = &run(&b, &["fits"])["versions"][0];
    assert_eq!(row["fits"], false, "{row}");
    assert!(row["reason"].as_str().unwrap().contains("nightly-1748"), "{row}");
    s.write("version/builds/default/longshot_version.txt", "version=nightly-1748-0e5fdd4a\n");
    assert_eq!(run(&b, &["fits"])["versions"][0]["fits"], true);
}

#[test]
fn version_record_omits_preview_only_services() {
    let (_, b) = setup("pack-features");
    let info = run(&b, &["version-info"]);
    let names = info["features"].as_array().unwrap();
    assert!(info["system_mods"]["system/discord"].is_string());
    assert_eq!(info["games"][0]["title"], games::default_title(), "the games it supports, the default one first");
    assert!(names.iter().any(|f| f == "gfx.world"));
    assert!(!names.iter().any(|f| f == "game.textShown" || f == "camera.override.collide"));
}

/// The record names what a player's game of the supported build has, its hook sites and named locations among it (no
/// game runs in the builder), so a mod that requires the map's, the items' or the actors' features fits the release.
#[test]
fn version_record_has_what_the_supported_build_gives() {
    let (s, b) = setup("pack-build-features");
    let needs = [
        "map.layer",
        "map.override",
        "ui.surface.minimap",
        "items.checked",
        "items.granted",
        "actors.list",
        "game.songbookPreview",
        "player.setAge.whileHere",
        "player.setAge.keepPosition",
        "world.travel.whileHere",
        "items.equipmentConfirmed",
        "items.setClearOnReselect",
        "items.registerUsable.lockOn",
        "rules.grappleBounces",
        "rules.grappleBounces.add",
        "rules.grappleBounces.add.material",
        "rules.grappleReach",
        "rules.grappleReach.add",
        "rules.grappleReach.addExtreme",
        "rules.songResponse",
        "rules.songResponse.add",
    ];
    // (a fake game of this thread's without the lock-on cursor's sites is no part of the record's)
    game_core::hud::lock_on::lack_for_tests(true);
    let info = run(&b, &["version-info", "--version", "v5.0.0"]);
    game_core::hud::lock_on::lack_for_tests(false);
    let names = info["features"].as_array().unwrap();
    for name in needs.iter().chain(&[
        "ui.hud.lockOn",
        "ui.hud.underGameHud",
        "rules.damageTaken",
        "game.flags.set",
        "game.titleMenu",
        "player.state.gait",
    ]) {
        assert!(names.iter().any(|f| f == name), "{name}");
    }
    assert_eq!(host_sys::info::build_id(), "", "the caller's stand-in host is left as it was");
    assert_eq!(game_core::locations::Location::items_pouchAdd.addr(), 0, "and its named locations");
    let requires = json!({"id":"me/map","name":"Map","version":"1.0.0","requires":needs}).to_string();
    s.write("map/mod.toml", toml_of(&requires));
    run(&b, &["add", s.path().join("map").to_str().unwrap()]);
    let path = s.write("report.json", info.to_string());
    assert_eq!(run(&b, &["fits", "--version-info", path.to_str().unwrap()])["versions"][0]["fits"], true);
}

#[test]
fn publishing_fields_belong_to_the_export_and_are_checked_before_replacing_a_file() {
    let (s, b) = setup("pack-listing");
    run(&b, &["modpack", "new", "--name", "Draft"]);
    let file = s.path().join("practice.lsmodpack");
    let md = s.write("about.md", "# Practice\n\nTake turns.");
    let args = [
        "modpack",
        "export",
        "local.draft",
        "--name",
        "Practice",
        "--id",
        "me/practice",
        "--version",
        "1.0.0",
        "--description",
        "Take turns",
        "--long-description",
        md.to_str().unwrap(),
        "--out",
        file.to_str().unwrap(),
    ];
    run(&b, &args);
    let row = run(&b, &["modpack", "check", file.to_str().unwrap()]);
    assert_eq!(row["name"], "Practice");
    assert_eq!(row["description"], "Take turns");
    assert_eq!(row["long_description"], "# Practice\n\nTake turns.");
    assert_eq!(run(&b, &["modpack", "list"])["packs"][0]["name"], "Draft");
    let before = read(&file).unwrap();
    for bad in [vec![0xff], vec![b'a'; 65537]] {
        fs::write(&md, bad).unwrap();
        assert!(b.run(&args).0.is_err());
        assert_eq!(read(&file).unwrap(), before);
    }
}

#[test]
fn simultaneous_addition_offers_both_pins_and_switches() {
    let (s, b) = setup("pack-add-both");
    let old = "v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nsummary=''\ndescription=''\nlongshot='>= 1'\n";
    let zip = |manifest: &str| crate::zip::make([("modpack.toml", manifest.as_bytes())].into_iter()).unwrap();
    let path = s.write("one.lsmodpack", zip(old));
    run(&b, &["modpack", "install", path.to_str().unwrap()]);
    let dir = s.path().join("profile/modpacks/me.a");
    s.write("profile/modpacks/me.a/mods/local/mod.toml", "id='me/hud'\nname='Hud'\nversion='2.0.0'\n");
    profile::edit(&dir, |p| p.add("me/hud", &Pin::Manual { path: "mods/local".into() }, true)).unwrap();
    let files = [("mod.toml", b"id='me/hud'\nname='Hud'\nversion='1.0.0'\n".as_slice())];
    let bundle = crate::zip::make(files.into_iter()).unwrap();
    let next = format!(
        "{}[[mods]]\nid='me/hud'\nversion='1.0.0'\non=false\nsha256='{}'\nbundled='mods/hud.lsmod'\n",
        old.replace("1.0.0", "1.1.0"),
        crate::hash::of_files(files)
    );
    let pack = [("modpack.toml", next.as_bytes()), ("mods/hud.lsmod", bundle.as_slice())];
    let path = s.write("two.lsmodpack", crate::zip::make(pack.into_iter()).unwrap());
    let file = path.to_str().unwrap();
    let plan = run(&b, &["modpack", "plan", file]);
    assert_eq!(plan["conflicts"], json!(["me/hud"]));
    assert_eq!(plan["resulting_mods"][0]["on"], false);
    let copy = run(&b, &["modpack", "duplicate", "me.a", "--name", "Use release"]);
    let target = copy["folder"].as_str().unwrap();
    let updated = run(&b, &["modpack", "update", file, "--pack", target]);
    let installed = resolve(&s.path().join("profile"), target).unwrap();
    assert!(installed.join("mods/hud.lsmod").is_file());
    assert!(!installed.join("mods/local").exists(), "the loader would pick this folder over the release");
    assert!(Path::new(updated["backup"].as_str().unwrap()).join("mods/local/mod.toml").is_file());
    // Two independent additions can also have the same filename and switch. The local
    // hash still differs. Keeping that file must not write the release's bytes over it.
    let copy = run(&b, &["modpack", "duplicate", "me.a", "--name", "Same name"]);
    let target = copy["folder"].as_str().unwrap();
    let same = resolve(&s.path().join("profile"), target).unwrap();
    let local =
        crate::zip::make([("mod.toml", read(&same.join("mods/local/mod.toml")).unwrap().as_slice())].into_iter())
            .unwrap();
    fs::rename(same.join("mods/local"), same.join("original")).unwrap();
    let path = same.join("mods/hud.lsmod");
    fs::write(&path, &local).unwrap();
    profile::edit(&same, |p| {
        let entry = p.entry_mut("me/hud").unwrap();
        entry.set_pin(&Pin::Manual { path: "mods/hud.lsmod".into() });
        entry.set_on(false);
        Ok(())
    })
    .unwrap();
    let plan = run(&b, &["modpack", "plan", file, "--pack", target]);
    assert_eq!(plan["conflicts"], json!(["me/hud"]));
    run(&b, &["modpack", "update", file, "--pack", target, "--keep", "me/hud"]);
    assert_eq!(read(&path).unwrap(), local);
    assert_eq!(read(&same.join("release/mods/hud.lsmod")).unwrap(), bundle);
    let kept = run(&b, &["modpack", "update", file, "--pack", "me.a", "--keep", "me/hud"]);
    assert_eq!(kept["mods"][0], json!({"id":"me/hud","on":true,"path":"mods/local"}));
    // The next release reuses its old bundle name but changes the content.
    // The player still points at a completely different local folder.
    let revised = [("mod.toml", b"id='me/hud'\nname='New Hud'\nversion='1.0.0'\n".as_slice())];
    let newer = next.replace("1.1.0", "1.2.0").replace(&crate::hash::of_files(files), &crate::hash::of_files(revised));
    let data = crate::zip::make(revised.into_iter()).unwrap();
    let pack = [("modpack.toml", newer.as_bytes()), ("mods/hud.lsmod", data.as_slice())];
    let path = s.write("three.lsmodpack", crate::zip::make(pack.into_iter()).unwrap());
    let file = path.to_str().unwrap();
    let plan = run(&b, &["modpack", "plan", file, "--pack", "me.a"]);
    assert_eq!(plan["conflicts"], json!(["me/hud"]));
    let copy = run(&b, &["modpack", "duplicate", "me.a", "--name", "Hold"]);
    let held = run(&b, &["modpack", "update", file, "--pack", copy["folder"].as_str().unwrap(), "--keep", "me/hud"]);
    assert_eq!(held["mods"][0]["path"], "mods/local");
    let replaced = run(&b, &["modpack", "update", file, "--pack", "me.a"]);
    assert_eq!(replaced["mods"][0]["path"], "mods/hud.lsmod");
    assert!(Path::new(replaced["backup"].as_str().unwrap()).join("mods/local/mod.toml").is_file());
}

fn offered_pin(version: &str, key: &str) -> String {
    format!(
        "v=1\nid='me/a'\nname='A'\nversion='{version}'\nsummary=''\ndescription=''\nlongshot='>= 1'\n\
         [[mods]]\nid='me/hud'\nversion='{version}'\nsha256='{}'\nrepo='https://site.example/longshot-repo.json'\nkey='{key}'\n",
        "a".repeat(64)
    )
}

#[test]
fn a_declined_source_does_not_remove_a_kept_local_pin() {
    let (s, b) = setup("pack-declined");
    let (_, key) = repo::tests::keys(3);
    let file = |version| {
        let manifest = offered_pin(version, &key);
        s.write("file.lsmodpack", crate::zip::make([("modpack.toml", manifest.as_bytes())].into_iter()).unwrap())
    };
    run(&b, &["modpack", "install", file("1.0.0").to_str().unwrap()]);
    let dir = s.path().join("profile/modpacks/me.a");
    s.write("profile/modpacks/me.a/mods/local/mod.toml", "id='me/hud'\nname='Hud'\nversion='3.0.0'\n");
    profile::edit(&dir, |p| p.add("me/hud", &Pin::Manual { path: "mods/local".into() }, true)).unwrap();
    let path = file("2.0.0");
    let path = path.to_str().unwrap();
    let ordinary = run(&b, &["modpack", "plan", path]);
    assert_eq!(ordinary["missing"], json!(["me/hud"]));
    let plan = run(&b, &["modpack", "plan", path, "--keep", "me/hud"]);
    assert_eq!(plan["removed"], json!([]));
    assert_eq!(plan["missing"], json!([]));
    let result = run(&b, &["modpack", "update", path, "--keep", "me/hud"]);
    assert_eq!(result["mods"][0]["path"], "mods/local");
    assert_eq!(result["missing"], json!([]));
}

#[test]
fn adding_and_removing_a_bundled_sites_file_requires_a_build() {
    let (s, b) = setup("pack-sites");
    let files =
        [("mod.toml", b"id='me/hud'\nname='Hud'\nversion='1.0.0'\n".as_slice()), ("sites.toml", b"x = 1\n".as_slice())];
    let bundle = crate::zip::make(files.into_iter()).unwrap();
    let header = "v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nsummary=''\ndescription=''\nlongshot='>= 1'\n";
    let manifest = format!(
        "{header}[[mods]]\nid='me/hud'\nversion='1.0.0'\nsha256='{}'\nbundled='mods/hud.lsmod'\n",
        crate::hash::of_files(files)
    );
    let pack = [("modpack.toml", manifest.as_bytes()), ("mods/hud.lsmod", bundle.as_slice())];
    let path = s.write("one.lsmodpack", crate::zip::make(pack.into_iter()).unwrap());
    let plan = run(&b, &["modpack", "plan", path.to_str().unwrap()]);
    assert_eq!(plan["mods"][0]["code"], true);
    assert_eq!(plan["mods"][0]["code_changed"], true);
    assert_eq!(plan["rebuild"], true);
    run(&b, &["modpack", "install", path.to_str().unwrap()]);
    // Keeping the package filename but removing its code is a build change too.
    let plain = crate::zip::make([files[0]].into_iter()).unwrap();
    let updated = manifest
        .replacen("1.0.0", "2.0.0", 1)
        .replace(&crate::hash::of_files(files), &crate::hash::of_files([files[0]]));
    let pack = [("modpack.toml", updated.as_bytes()), ("mods/hud.lsmod", plain.as_slice())];
    let path = s.write("plain.lsmodpack", crate::zip::make(pack.into_iter()).unwrap());
    let plan = run(&b, &["modpack", "plan", path.to_str().unwrap()]);
    assert_eq!(plan["mods"][0]["code"], false);
    assert_eq!(plan["rebuild"], true);
    let next = header.replace("1.0.0", "2.0.0");
    let path = s.write("two.lsmodpack", crate::zip::make([("modpack.toml", next.as_bytes())].into_iter()).unwrap());
    assert_eq!(run(&b, &["modpack", "plan", path.to_str().unwrap()])["rebuild"], true);
}

#[test]
fn the_list_says_the_games_of_each_pack() {
    let (s, b) = setup("pack-list-games");
    let games_now = || {
        let rows = run(&b, &["modpack", "list"]);
        rows["packs"].as_array().unwrap().iter().find(|r| r["folder"] == "local.mine").unwrap()["games"].clone()
    };
    run(&b, &["modpack", "new", "--name", "Mine"]);
    assert_eq!(games_now(), json!(["*"]), "no mod yet");
    // (each with the games its manifest says; `None`: no manifest, a mod of the emulators' layout)
    let has = |mods: &[(&str, Option<&str>)]| {
        let mut entries = Vec::new();
        for (name, games) in mods {
            let at = format!("profile/modpacks/local.mine/mods/{name}");
            s.write(&format!("{at}/romfs/a.bin"), "a");
            if let Some(games) = games {
                s.write(&format!("{at}/mod.toml"), format!("id='me/{name}'\nname='M'\nversion='1.0.0'\n{games}"));
            }
            entries.push(json!({"id": format!("me/{name}"), "path": format!("mods/{name}"), "on": true}));
        }
        s.write("profile/modpacks/local.mine/profile.json", json!({"v": 1, "mods": entries}).to_string());
    };
    let default = games::games()[0].id.as_str();
    let any = "[game]\nids=['*']\n";
    has(&[("any", Some(any))]);
    assert_eq!(games_now(), json!(["*"]));
    has(&[("any", Some(any)), ("other", Some("[game]\nids=['another']\n"))]);
    assert_eq!(games_now(), json!(["another"]));
    has(&[("any", Some(any)), ("unsaid", Some(""))]);
    assert_eq!(games_now(), json!([default]), "its manifest says none: the default game's");
    has(&[("any", Some(any)), ("plain", None)]);
    assert_eq!(games_now(), json!([default]), "no manifest: the profile's game's");
    has(&[("other", Some("[game]\nids=['another']\n")), ("unsaid", Some(""))]);
    assert_eq!(games_now(), json!([]), "no game loads both");
    s.write(
        "profile/modpacks/local.mine/profile.json",
        json!({"v": 1, "mods": [{"id": "me/gone", "path": "mods/gone", "on": true}]}).to_string(),
    );
    assert_eq!(games_now(), Value::Null, "its files are not there");
}

#[test]
fn a_pack_is_for_the_games_all_its_mods_are_for() {
    let (s, b) = setup("pack-games");
    let info = run(&b, &["version-info", "--version", "v5.0.0"]);
    let others: Vec<&str> = games::games().iter().filter(|g| !g.default).map(|g| g.id.as_str()).collect();
    assert_eq!(info["by_game"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>().len(), others.len());
    for id in others {
        assert_eq!(info["by_game"][id]["build"].as_str().unwrap().len(), 8, "{id}");
    }
    let pack = |name: &str, ids: [&str; 2]| {
        let mut text =
            "v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nsummary=''\ndescription=''\nlongshot='>= 1'\n".to_owned();
        let mut bundles = Vec::new();
        for (n, id) in ids.iter().enumerate() {
            let api = api::bindings::API_VERSION;
            let toml = format!("id='me/m{n}'\nname='M'\nversion='1.0.0'\napi='{api}'\n[game]\nids=['{id}']\n");
            let files = [("mod.toml", toml.as_bytes()), ("src/main.ts", b"export {};\n".as_slice())];
            let hash = crate::hash::of_files(files);
            text += &format!("[[mods]]\nid='me/m{n}'\nversion='1.0.0'\nsha256='{hash}'\nbundled='mods/{n}.lsmod'\n");
            bundles.push((format!("mods/{n}.lsmod"), crate::zip::make(files.into_iter()).unwrap()));
        }
        let mut all = vec![("modpack.toml", text.as_bytes())];
        all.extend(bundles.iter().map(|(n, b)| (n.as_str(), b.as_slice())));
        s.write(name, crate::zip::make(all.into_iter()).unwrap()).to_string_lossy().into_owned()
    };
    let default = games::games()[0].id.as_str();
    assert_eq!(run(&b, &["modpack", "check", &pack("one.lsmodpack", [default, "*"])])["games"], json!([default]));
    assert_eq!(run(&b, &["modpack", "check", &pack("any.lsmodpack", ["*", "*"])])["games"], json!(["*"]));
    // (a pack's plan says them too, whatever game the profile is for)
    let plan = |name: &str, ids: [&str; 2]| run(&b, &["modpack", "plan", &pack(name, ids)])["games"].clone();
    assert_eq!(plan("one.lsmodpack", [default, "*"]), json!([default]));
    assert_eq!(plan("other.lsmodpack", ["another", "*"]), json!(["another"]));
    let (r, _) = b.run(&["modpack", "check", &pack("two.lsmodpack", [default, "another"])]);
    assert!(r.unwrap_err().to_string().contains("different games"));
    // (a game with no package here: what a release has for every game is asked all the same)
    let other = pack("unknown.lsmodpack", ["another", "*"]);
    let with = |key: &str, value: Value| {
        let mut info = info.clone();
        info[key] = value;
        let file = s.write("info.json", info.to_string()).to_string_lossy().into_owned();
        b.run(&["modpack", "check", &other, "--version-info", &file]).0.map_err(|e| e.to_string())
    };
    assert_eq!(with("version", json!("v5.0.0")), Ok(()));
    assert!(with("api", json!("99.0")).unwrap_err().contains("me/m0"));
    assert!(with("by_game", Value::Null).unwrap_err().contains("does not support another"));
}

#[test]
fn a_packs_check_reads_its_bundled_mods_asset_patches_and_an_install_does_not() {
    use content::binpatch::{FEATURE, Given, Kind, make_from};
    let (s, b) = setup("pack-asset-patches");
    let patch = make_from(&[Given { kind: Kind::Game, path: "D/A.bin", data: b"game" }], b"made").unwrap();
    let pack = |name: &str, requires: &str| {
        let toml = format!("id='me/hud'\nname='Hud'\nversion='1.0.0'\n{requires}");
        let files = [("mod.toml", toml.as_bytes()), ("romfs/D/B.bin.lspatch", patch.as_slice())];
        let member = format!(
            "[[mods]]\nid='me/hud'\nversion='1.0.0'\nsha256='{}'\nbundled='mods/hud.lsmod'\n",
            crate::hash::of_files(files)
        );
        let head = "v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nsummary=''\ndescription=''\nlongshot='>= 1'\n";
        let (manifest, bundle) = (format!("{head}{member}"), crate::zip::make(files.into_iter()).unwrap());
        let pack = [("modpack.toml", manifest.as_bytes()), ("mods/hud.lsmod", bundle.as_slice())];
        s.write(name, crate::zip::make(pack.into_iter()).unwrap()).to_string_lossy().into_owned()
    };
    run(&b, &["modpack", "check", &pack("good.lsmodpack", &format!("requires=['{FEATURE}']\n"))]);
    let bad = pack("bad.lsmodpack", "");
    let (r, _) = b.run(&["modpack", "check", &bad]);
    let why = r.unwrap_err().to_string();
    assert!(why.contains("me/hud: mod.toml") && why.contains(FEATURE), "{why}");
    run(&b, &["modpack", "install", &bad]);
}

fn accepted_source(b: &FakeBuilder, key: &str) -> sources::Source {
    let source = sources::Source {
        url: "https://site.example/longshot-repo.json".into(),
        key: Some(key.into()),
        name: "Example".into(),
        kind: sources::Kind::Repo,
        path: None,
        follow_branch: false,
        fetched: None,
        error: None,
    };
    sources::Place::new(b.cache.path()).write(&sources::SourcesFile { v: 1, sources: vec![source.clone()] }).unwrap();
    source
}

#[test]
fn a_listing_without_the_mod_files_cannot_rule_out_hook_sites() {
    let (s, b) = setup("pack-sites-unknown");
    let (_, key) = repo::tests::keys(3);
    let source = accepted_source(&b, &key);
    let mut listing = sources::Listing::default();
    listing.mods.push(repo::RepoMod {
        id: "me/hud".into(),
        releases: vec![repo::Release { version: "1.0.0".into(), sha256: "a".repeat(64), ..Default::default() }],
        ..Default::default()
    });
    sources::Place::new(b.cache.path()).write_listing(&source, &listing).unwrap();
    let manifest = offered_pin("1.0.0", &key);
    let path = s.write("one.lsmodpack", crate::zip::make([("modpack.toml", manifest.as_bytes())].into_iter()).unwrap());
    net::with_test(std::rc::Rc::new(net::FakeNet::default()), || {
        let plan = run(&b, &["modpack", "plan", path.to_str().unwrap()]);
        assert_eq!(plan["mods"][0]["code_unknown"], true);
    });
}

#[test]
fn failed_refresh_keeps_local_packs_and_the_verified_catalogue() {
    let (_s, b) = setup("pack-refresh");
    let (sk, key) = repo::tests::keys(3);
    let source = accepted_source(&b, &key);
    let net = std::rc::Rc::new(net::FakeNet::default());
    let url = "https://site.example/longshot-packs.json";
    let sig = format!("{url}.sig");
    let bytes = serde_json::to_vec(&json!({"v":1,"name":"Example","key":key,"packs":[]})).unwrap();
    net.serve(&sig, repo::tests::sign(&sk, &bytes));
    net.serve(url, bytes);
    net::with_test(net.clone(), || {
        run(&b, &["modpack", "new", "--name", "Practice"]);
        run(&b, &["modpack", "list", "--refresh"]);
        let cache = sources::Place::new(b.cache.path()).dir_of(&source).join("packs.cache");
        let before = read(&cache).unwrap();
        net.serve(&sig, b"bad signature".to_vec());
        let (r, text) = b.run(&["modpack", "list", "--refresh"]);
        assert!(r.is_ok(), "{text}");
        let doc: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc["result"]["packs"][0]["name"], "Practice");
        assert!(!doc["notes"].as_array().unwrap().is_empty());
        assert_eq!(read(&cache).unwrap(), before);
    });
}

#[test]
fn pack_dependencies_on_system_mods_follow_the_target_build() {
    let (s, b) = setup("pack-systems");
    run(&b, &["modpack", "new", "--name", "System"]);
    let mut player = FakeBuilder::new("pack-system-player");
    player.profile_dir = Some(s.path().join("profile/modpacks/local.system"));
    player.output = OutputMode::Json;
    s.write(
        "tool/mod.toml",
        toml_of(r#"{"id":"me/tool","name":"Tool","version":"1.0.0","dependencies":["system/discord >= 0.1.0"]}"#),
    );
    run(&player, &["add", s.path().join("tool").to_str().unwrap()]);
    let file = s.path().join("system.lsmodpack");
    run(
        &b,
        &[
            "modpack",
            "export",
            "local.system",
            "--id",
            "me/system",
            "--version",
            "1.0.0",
            "--out",
            file.to_str().unwrap(),
        ],
    );
    assert_eq!(run(&player, &["fits"])["versions"][0]["fits"], true);
    let mut info = run(&b, &["version-info", "--version", "v5.0.0"]);
    info["system_mods"] = json!({"system/discord":"0.0.1"});
    let path = s.write("report.json", info.to_string());
    let row = &run(&player, &["fits", "--version-info", path.to_str().unwrap()])["versions"][0];
    assert_eq!(row["fits"], false);
    assert!(row["reason"].as_str().unwrap().contains("system/discord"));
    info.as_object_mut().unwrap().remove("system_mods");
    s.write("report.json", info.to_string());
    assert!(run(&player, &["fits", "--version-info", path.to_str().unwrap()])["versions"][0]["fits"].is_null());
    let file = player.profile_dir.as_ref().unwrap().join("profile.json");
    let mut profile: Value = serde_json::from_slice(&read(&file).unwrap()).unwrap();
    profile["mods"].as_array_mut().unwrap().push(json!({"id":"system/discord","on":false}));
    fs::write(&file, profile.to_string()).unwrap();
    assert_eq!(run(&player, &["fits"])["versions"][0]["fits"], false);
}

#[test]
fn pack_preparation_holds_a_build_without_switching_the_selected_version() {
    let (s, b) = setup("pack-prepare");
    run(&b, &["modpack", "new", "--name", "Practice"]);
    let pack = s.path().join("profile/modpacks/local.practice");
    let version = s.path().join("versions/new");
    remember(&pack, &version, None, false).unwrap();
    let meta = metadata(&pack).unwrap();
    assert_eq!(meta["build"], json!({"version": "new", "stamp": "default", "folder": "default"}));
    assert_eq!(meta["version"], "v4.3.0");
    assert!(meta["played"].is_null());
    remember(&pack, &version, None, true).unwrap();
    assert_eq!(metadata(&pack).unwrap()["version"], "new");
    // (another game's profile, in a version Longshot does not support)
    let file = s.path().join("profile/profile.json");
    let mut profile: Value = serde_json::from_slice(&read(&file).unwrap()).unwrap();
    (profile["title"], profile["game_build"]) = (json!("0100000000001000"), json!("00ff00ff"));
    fs::write(&file, profile.to_string()).unwrap();
    remember(&pack, &version, Some("0123456789abcdef"), false).unwrap();
    assert_eq!(metadata(&pack).unwrap()["build"]["folder"], "0100000000001000/0123456789abcdef-00ff00ff");
}

/// A pack removed: the player's answers of its mods, kept by a pack whose campaign reuses it, go with it, the trust
/// file's too: a pack put in the same folder later is asked about again. Another pack's answers stay, and a pack that
/// kept none is not written.
#[test]
fn a_removed_packs_answers_leave_the_packs_that_reused_it() {
    let (s, b) = setup("pack-remove-answers");
    let dir = s.path().join("profile");
    for name in ["Tools", "Story", "Plain"] {
        run(&b, &["modpack", "new", "--name", name]);
    }
    let at = |pack: &str| resolve(&dir, pack).unwrap();
    let e = |id: &str, by: &str| json!({"id": id, "brought": by, "on": true, "granted": ["input.write"]});
    let list = at("local.story").join("profile.json");
    let mut story: Value = serde_json::from_slice(&read(&list).unwrap()).unwrap();
    story["mods"] = json!([e("tb/lib", "local.tools"), e("tb/other", "local.others")]);
    fs::write(&list, story.to_string()).unwrap();
    let from = format!("source:sha256:{}", "b".repeat(64));
    let mut t = profile::Trust::read(&at("local.story")).unwrap();
    t.set("tb/lib", &from, "granted", r#"["memory.write"]"#).unwrap();
    t.set("tb/other", &from, "granted", r#"["memory.write"]"#).unwrap();
    t.write().unwrap();
    let plain = fs::read(at("local.plain").join("profile.json")).unwrap();
    run(&b, &["modpack", "remove", "local.tools", "--yes"]);
    let after: Value = serde_json::from_slice(&read(&list).unwrap()).unwrap();
    assert_eq!(after["mods"], json!([e("tb/other", "local.others")]), "{after}");
    let t = profile::Trust::read(&at("local.story")).unwrap();
    assert!(t.granted("tb/lib", &from).is_empty(), "the unsafe ones too");
    assert_eq!(t.granted("tb/other", &from), ["memory.write"]);
    assert_eq!(fs::read(at("local.plain").join("profile.json")).unwrap(), plain, "not written");
}

#[test]
fn removed_packs_cannot_be_recreated_by_stale_edits() {
    let (s, b) = setup("pack-edit-lock");
    run(&b, &["modpack", "new", "--name", "Temporary"]);
    let dir = s.path().join("profile/modpacks/local.temporary");
    let save = disk::saves_lock(&dir).unwrap();
    assert!(b.run(&["modpack", "remove", "local.temporary", "--yes"]).0.is_err());
    assert!(dir.join("modpack.json").is_file());
    drop(save);
    let held = profile::edit_lock(&dir).unwrap();
    assert!(b.run(&["modpack", "remove", "local.temporary", "--yes"]).0.is_err());
    drop(held);
    run(&b, &["modpack", "remove", "local.temporary", "--yes"]);
    assert!(profile::edit_lock(&dir).is_err());
    // (a command that found the pack before its removal and takes its saves after: refused, the folder not made again)
    assert!(disk::saves_lock(&dir).is_err());
    assert!(!dir.exists());
}

/// A GameBanana mod `id` (`page`) offering the file `file`, a zip of a mod's folder `mooki/hud` 1.0.0, on `net`.
fn offer_hud(net: &crate::net::FakeNet, file: u64, archived: bool) -> Vec<u8> {
    let manifest = b"id = \"mooki/hud\"\nname = \"Hud\"\nversion = \"1.0.0\"\n".to_vec();
    let zip = crate::zip::make([("Hud/mod.toml", manifest.as_slice())].into_iter()).unwrap();
    let page = crate::gamebanana::tests::profile_page(5, "Hud", &[(file, "hud.zip", archived)]);
    crate::gamebanana::tests::serve_page(net, &page);
    net.serve(&format!("https://gamebanana.com/dl/{file}"), zip);
    manifest
}

#[test]
fn a_gamebanana_mod_travels_as_a_pin_its_hash_checked_and_a_file_gone_is_missing() {
    let (s, b) = setup("pack-gamebanana");
    let dir = s.path().join("profile");
    let net = std::rc::Rc::new(crate::net::FakeNet::default());
    let manifest = offer_hud(&net, 7, false);
    let hash = crate::hash::of_files([("mod.toml", manifest.as_slice())]);
    crate::net::with_test(net.clone(), || {
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "new", "--name", "Hud Pack"]);
        let mut author = FakeBuilder::new("pack-gamebanana-author");
        author.profile_dir = Some(resolve(&dir, "local.hud-pack").unwrap());
        author.output = OutputMode::Json;
        run(&author, &["gamebanana", "on"]);
        let got = run(&author, &["gamebanana", "install", "5", "7"]);
        assert_eq!(got["mods"][0]["id"], "mooki/hud", "{got}");
        let file = s.path().join("hud.lsmodpack");
        let out = file.to_str().unwrap();
        let sent = run(
            &b,
            &[
                "modpack",
                "export",
                "local.hud-pack",
                "--id",
                "me/hud",
                "--version",
                "1.0.0",
                "--out",
                out,
                "--check-index",
            ],
        );
        assert_eq!(sent["publishable"], true, "{sent}");
        let a = content::archive::Archive::open(&file, Some(&format::limits(true))).unwrap();
        let toml = (0..a.count()).find(|&i| a.name(i) == Some("modpack.toml")).map(|i| a.read(i, 1 << 20).unwrap());
        let m = Manifest::parse(&toml.unwrap(), true).unwrap();
        assert_eq!(m.mods[0].gamebanana, Some(format::GamebananaPin { mod_id: 5, file: 7, name: None }));
        assert_eq!(m.mods[0].sha256, hash);
        assert!(m.mods[0].bundled.is_none());
        // (the index's check: no manifest of GameBanana's mods under --mod-dir, so the pin is left unchecked and
        // said; its JSON as its TOML, no null name)
        let none = s.path().join("index-mods");
        fs::create_dir_all(&none).unwrap();
        let checked = run(&b, &["modpack", "check", out, "--check-index", "--mod-dir", none.to_str().unwrap()]);
        assert_eq!(checked["unchecked"], json!(["mooki/hud"]), "{checked}");
        assert_eq!(checked["mods"][0]["gamebanana"], json!({"mod": 5, "file": 7}), "{checked}");
        // (installed: downloaded, checked, written into the pack's own mods/; the cache's copy gone)
        let plan = run(&b, &["modpack", "plan", out]);
        assert_eq!(plan["missing"], json!([]), "{plan}");
        let first = run(&b, &["modpack", "install", out]);
        assert_eq!(first["missing"], json!([]), "{first}");
        let pack = resolve(&dir, "me.hud").unwrap();
        assert_eq!(fs::read(pack.join("mods/mooki~hud/mod.toml")).unwrap(), manifest);
        let entry = Profile::read(&pack).unwrap().entry("mooki/hud").cloned().unwrap();
        assert_eq!(entry.pin(), Some(Pin::Manual { path: "mods/mooki~hud".into() }));
        let o = crate::gamebanana::Origin::of_entry(&entry).expect("its origin");
        assert_eq!((o.mod_id, o.file), (5, 7));
        assert!(!b.cache.path().join("mods/gamebanana").join(&hash).exists());
        // (the file gone from GameBanana: the mod is missing, the rest installs)
        offer_hud(&net, 7, true);
        let plan = run(&b, &["modpack", "plan", out, "--copy"]);
        assert_eq!(plan["missing"], json!(["mooki/hud"]), "{plan}");
        assert!(plan["mods"][0]["unavailable"].as_str().unwrap().contains("no longer offers"), "{plan}");
        let copy = run(&b, &["modpack", "install", out, "--copy"]);
        assert_eq!(copy["missing"], json!(["mooki/hud"]));
        // (other files at that file now: refused by the pin's hash)
        net.serve(
            "https://gamebanana.com/dl/7",
            crate::zip::make(
                [("mod.toml", &b"id = \"mooki/hud\"\nname = \"Hud\"\nversion = \"1.0.0\"\n# changed\n"[..])]
                    .into_iter(),
            )
            .unwrap(),
        );
        crate::gamebanana::tests::serve_page(
            &net,
            &crate::gamebanana::tests::profile_page(5, "Hud", &[(7, "hud.zip", false)]),
        );
        let plan = run(&b, &["modpack", "plan", out, "--copy"]);
        assert_eq!(plan["missing"], json!(["mooki/hud"]), "{plan}");
        assert!(plan["mods"][0]["unavailable"].as_str().unwrap().contains("content hash"), "{plan}");
        // (GameBanana off: missing too)
        offer_hud(&net, 7, false);
        run(&b, &["gamebanana", "off"]);
        let plan = run(&b, &["modpack", "plan", out, "--copy"]);
        assert_eq!(plan["missing"], json!(["mooki/hud"]), "{plan}");
    });
}

#[test]
fn a_gamebanana_pin_stands_alone() {
    let manifest = "v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nlongshot='>= 4'\nsummary=''\ndescription=''\n";
    let pin = format!("[[mods]]\nid='me/timer'\nversion='1.0.0'\nsha256='{}'\n", "a".repeat(64));
    let ok = format!("{manifest}{pin}gamebanana={{mod=5, file=7}}\n");
    assert!(Manifest::parse(ok.as_bytes(), true).is_ok(), "published packs may pin GameBanana's mods");
    let named = format!("{manifest}{pin}gamebanana={{mod=5, file=7, name='Better Sprint'}}\n");
    assert!(Manifest::parse(named.as_bytes(), false).is_ok());
    for bad in [
        "gamebanana={mod=5, file=7}\nbundled='mods/a.lsmod'\n",
        "gamebanana={mod=5, file=7}\nrepo='https://example.org/longshot-repo.json'\nkey='k'\n",
        "gamebanana={mod=0, file=7}\n",
        "gamebanana={mod=5, file=7, name=''}\n",
        "gamebanana={mod=5, file=7, url='https://x'}\n",
    ] {
        assert!(Manifest::parse(format!("{manifest}{pin}{bad}").as_bytes(), false).is_err(), "{bad}");
    }
}

#[test]
fn a_gamebanana_pin_survives_updates_unavailable_ones_are_retried_and_a_changed_copy_is_not_exported() {
    let (s, b) = setup("pack-gb-update");
    let dir = s.path().join("profile");
    let net = std::rc::Rc::new(crate::net::FakeNet::default());
    let manifest = offer_hud(&net, 7, false);
    crate::net::with_test(net.clone(), || {
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "new", "--name", "Hud Pack"]);
        let source = resolve(&dir, "local.hud-pack").unwrap();
        let mut author = FakeBuilder::new("pack-gb-update-author");
        author.profile_dir = Some(source.clone());
        author.output = OutputMode::Json;
        run(&author, &["gamebanana", "on"]);
        run(&author, &["gamebanana", "install", "5", "7"]);
        // (a mod of the author's own that needs the GameBanana one)
        s.write(
            "needs/mod.toml",
            toml_of(r#"{"id":"me/needs","name":"Needs","version":"1.0.0","dependencies":["mooki/hud >= 1.0.0"]}"#),
        );
        run(&author, &["add", s.path().join("needs").to_str().unwrap()]);
        let export = |v: &str| {
            let f = s.path().join(format!("hud-{v}.lsmodpack"));
            run(
                &b,
                &[
                    "modpack",
                    "export",
                    "local.hud-pack",
                    "--id",
                    "me/hud",
                    "--version",
                    v,
                    "--out",
                    f.to_str().unwrap(),
                ],
            );
            f.to_str().unwrap().to_owned()
        };
        let (v1, v2, v3) = (export("1.0.0"), export("1.0.1"), export("1.0.2"));
        // (the index's check without GameBanana's files: the pin stands in for the mod that needs it)
        let none = s.path().join("index-mods");
        fs::create_dir_all(&none).unwrap();
        let checked = run(&b, &["modpack", "check", &v1, "--mod-dir", none.to_str().unwrap()]);
        assert_eq!(checked["unchecked"], json!(["mooki/hud"]), "{checked}");
        // (installed with GameBanana off: missing, and written down as such)
        run(&b, &["gamebanana", "off"]);
        let first = run(&b, &["modpack", "install", &v1]);
        assert_eq!(first["missing"], json!(["mooki/hud"]), "{first}");
        // (on again: the update tries it again, not taken as the player's removal)
        run(&b, &["gamebanana", "on"]);
        let second = run(&b, &["modpack", "update", &v2, "--pack", "me.hud"]);
        assert_eq!(second["missing"], json!([]), "{second}");
        let pack = resolve(&dir, "me.hud").unwrap();
        assert_eq!(fs::read(pack.join("mods/mooki~hud/mod.toml")).unwrap(), manifest);
        assert!(Profile::read(&pack).unwrap().entry("mooki/hud").is_some());
        // (off again: an update with the same pin keeps the pack's checked copy, nothing fetched)
        run(&b, &["gamebanana", "off"]);
        let third = run(&b, &["modpack", "update", &v3, "--pack", "me.hud"]);
        assert_eq!(third["missing"], json!([]), "{third}");
        assert!(Profile::read(&pack).unwrap().entry("mooki/hud").is_some());
        assert_eq!(fs::read(pack.join("mods/mooki~hud/mod.toml")).unwrap(), manifest);
        // (a reset, GameBanana still off: the kept copy is staged again, its entry never pointing at nothing)
        run(&b, &["modpack", "reset", "me.hud"]);
        assert!(Profile::read(&pack).unwrap().entry("mooki/hud").is_some());
        assert_eq!(fs::read(pack.join("mods/mooki~hud/mod.toml")).unwrap(), manifest);
        // (a release naming another upload with the same files: checked through GameBanana, never taken from the
        // copy; GameBanana offers no file 99, so the mod is missing)
        let list = source.join("profile.json");
        let mut v: Value = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
        let hud = v["mods"].as_array_mut().unwrap().iter_mut().find(|m| m["id"] == "mooki/hud").unwrap();
        hud["gamebanana"]["file"] = json!(99);
        fs::write(&list, v.to_string()).unwrap();
        let v4 = export("1.0.3");
        run(&b, &["gamebanana", "on"]);
        let fourth = run(&b, &["modpack", "update", &v4, "--pack", "me.hud"]);
        assert_eq!(fourth["missing"], json!(["mooki/hud"]), "{fourth}");
        // (the author's copy changed in place: no longer GameBanana's file, so it is not exported as its pin)
        fs::write(source.join("mods/mooki~hud/extra.txt"), "mine").unwrap();
        let out = s.path().join("changed.lsmodpack");
        let (r, text) = b.run(&[
            "modpack",
            "export",
            "local.hud-pack",
            "--id",
            "me/hud",
            "--version",
            "1.0.4",
            "--out",
            out.to_str().unwrap(),
        ]);
        assert!(r.is_err() && text.contains("mooki/hud"), "{text}");
    });
}

#[test]
fn a_mod_the_player_removed_stays_removed_after_an_outage() {
    let (s, b) = setup("pack-gb-removed");
    let dir = s.path().join("profile");
    let net = std::rc::Rc::new(crate::net::FakeNet::default());
    offer_hud(&net, 7, false);
    crate::net::with_test(net.clone(), || {
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "new", "--name", "Hud Pack"]);
        let mut author = FakeBuilder::new("pack-gb-removed-author");
        author.profile_dir = Some(resolve(&dir, "local.hud-pack").unwrap());
        author.output = OutputMode::Json;
        run(&author, &["gamebanana", "on"]);
        run(&author, &["gamebanana", "install", "5", "7"]);
        let export = |v: &str| {
            let f = s.path().join(format!("hud-{v}.lsmodpack"));
            let out = f.to_str().unwrap().to_owned();
            run(&b, &["modpack", "export", "local.hud-pack", "--id", "me/hud", "--version", v, "--out", &out]);
            out
        };
        let (v1, v2, v3) = (export("1.0.0"), export("1.0.1"), export("1.0.2"));
        run(&b, &["modpack", "install", &v1]);
        let pack = resolve(&dir, "me.hud").unwrap();
        // (the player takes it out of the pack)
        let mut player = FakeBuilder::new("pack-gb-removed-player");
        player.profile_dir = Some(pack.clone());
        player.output = OutputMode::Json;
        run(&player, &["remove", "mooki/hud"]);
        assert!(Profile::read(&pack).unwrap().entry("mooki/hud").is_none());
        // (an update during an outage: not written down as one to try again)
        run(&b, &["gamebanana", "off"]);
        run(&b, &["modpack", "update", &v2, "--pack", "me.hud"]);
        let data: Value = serde_json::from_slice(&fs::read(pack.join("modpack.json")).unwrap()).unwrap();
        assert!(data.get("unavailable").is_none(), "{data}");
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "update", &v3, "--pack", "me.hud"]);
        assert!(Profile::read(&pack).unwrap().entry("mooki/hud").is_none(), "still removed");
    });
}

/// `pack`'s entry `id`'s GameBanana origin, as `f` changes it (its JSON; `Null` takes it away).
fn set_origin(pack: &Path, id: &str, f: impl FnOnce(&mut Value)) {
    let list = pack.join("profile.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
    let e = v["mods"].as_array_mut().unwrap().iter_mut().find(|m| m["id"] == id).unwrap();
    f(&mut e["gamebanana"]);
    if e["gamebanana"].is_null() {
        e.as_object_mut().unwrap().remove("gamebanana");
    }
    fs::write(&list, v.to_string()).unwrap();
}

#[test]
fn an_update_carries_the_installed_origin_and_never_touches_a_row_the_player_kept() {
    let (s, b) = setup("pack-gb-kept");
    let dir = s.path().join("profile");
    let net = std::rc::Rc::new(crate::net::FakeNet::default());
    let hud = |v: &str| format!("id = \"mooki/hud\"\nname = \"Hud\"\nversion = \"{v}\"\n").into_bytes();
    let (one, two) = (hud("1.0.0"), hud("1.0.1"));
    let page = crate::gamebanana::tests::profile_page(5, "Hud", &[(7, "hud.zip", false), (8, "hud-2.zip", false)]);
    crate::gamebanana::tests::serve_page(&net, &page);
    for (file, m) in [(7, &one), (8, &two)] {
        let zip = crate::zip::make([("Hud/mod.toml", m.as_slice())].into_iter()).unwrap();
        net.serve(&format!("https://gamebanana.com/dl/{file}"), zip);
    }
    crate::net::with_test(net.clone(), || {
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "new", "--name", "Hud Pack"]);
        let mut author = FakeBuilder::new("pack-gb-kept-author");
        author.profile_dir = Some(resolve(&dir, "local.hud-pack").unwrap());
        author.output = OutputMode::Json;
        run(&author, &["gamebanana", "on"]);
        run(&author, &["gamebanana", "install", "5", "7"]);
        let export = |v: &str| {
            let f = s.path().join(format!("hud-{v}.lsmodpack"));
            let out = f.to_str().unwrap().to_owned();
            run(&b, &["modpack", "export", "local.hud-pack", "--id", "me/hud", "--version", v, "--out", &out]);
            out
        };
        let (v1, v2) = (export("1.0.0"), export("1.0.1"));
        // (the next release pins GameBanana's newer file)
        run(&author, &["remove", "mooki/hud"]);
        run(&author, &["gamebanana", "install", "5", "8"]);
        let v3 = export("1.0.2");
        run(&b, &["modpack", "install", &v1]);
        let pack = resolve(&dir, "me.hud").unwrap();
        let origin = || {
            let e = Profile::read(&pack).unwrap().entry("mooki/hud").cloned().unwrap();
            crate::gamebanana::Origin::of_entry(&e)
        };
        // (the installed origin names what the pin does not: an update keeping the pin carries it)
        set_origin(&pack, "mooki/hud", |o| {
            o["file_name"] = json!("hud.zip");
            o["version"] = json!("2.0");
            o["name"] = json!("Hud");
        });
        run(&b, &["gamebanana", "off"]);
        run(&b, &["modpack", "update", &v2, "--pack", "me.hud"]);
        let o = origin().expect("its origin");
        assert_eq!(
            (o.mod_id, o.file, o.file_name.as_str(), o.version.as_str(), o.name.as_str()),
            (5, 7, "hud.zip", "2.0", "Hud")
        );
        // (the player changes the pack's copy and says it is no longer GameBanana's; the next release's other file
        // is declined with --keep: the row, its files and its origin stay the player's)
        fs::write(pack.join("mods/mooki~hud/extra.txt"), "mine").unwrap();
        set_origin(&pack, "mooki/hud", |o| *o = Value::Null);
        run(&b, &["gamebanana", "on"]);
        let plan = run(&b, &["modpack", "plan", &v3, "--pack", "me.hud"]);
        assert!(plan["conflicts"].as_array().unwrap().contains(&json!("mooki/hud")), "{plan}");
        let kept = run(&b, &["modpack", "update", &v3, "--pack", "me.hud", "--keep", "mooki/hud"]);
        assert_eq!(kept["missing"], json!([]), "{kept}");
        assert!(Profile::read(&pack).unwrap().entry("mooki/hud").is_some(), "the kept row stays");
        assert_eq!(fs::read(pack.join("mods/mooki~hud/extra.txt")).unwrap(), b"mine");
        assert_eq!(fs::read(pack.join("mods/mooki~hud/mod.toml")).unwrap(), one, "not replaced by the newer file");
        assert!(origin().is_none(), "the player's row is given no origin");
    });
}

#[test]
fn an_emulator_mod_exported_into_a_pack_installs_with_the_same_content_hash() {
    let (s, b) = setup("pack-gb-emulator");
    let dir = s.path().join("profile");
    let net = std::rc::Rc::new(crate::net::FakeNet::default());
    // (a mod in the emulators' layout, imported from a file named otherwise than GameBanana's mod, then adopted)
    let zip = crate::zip::make([("romfs/UI/a.bin", &b"data"[..])].into_iter()).unwrap();
    fs::write(s.path().join("Sprint Plus.zip"), &zip).unwrap();
    crate::gamebanana::tests::serve_page(
        &net,
        &crate::gamebanana::tests::profile_page(9, "Better Sprint", &[(11, "sprint.zip", false)]),
    );
    net.serve("https://gamebanana.com/dl/11", zip);
    crate::net::with_test(net.clone(), || {
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "new", "--name", "Sprint Pack"]);
        let source = resolve(&dir, "local.sprint-pack").unwrap();
        let mut author = FakeBuilder::new("pack-gb-emulator-author");
        author.profile_dir = Some(source.clone());
        author.output = OutputMode::Json;
        run(&author, &["gamebanana", "on"]);
        let got = run(&author, &["import", s.path().join("Sprint Plus.zip").to_str().unwrap()]);
        let id = got[0]["id"].as_str().or_else(|| got["mods"][0]["id"].as_str()).expect("its id").to_owned();
        run(&author, &["gamebanana", "adopt", &id, "9", "11"]);
        let theirs = Profile::read(&source).unwrap().entry(&id).cloned().unwrap();
        let hash =
            |folder: &Path, e: &Entry| b.with(|cx| profile::files_of(cx, folder, e).unwrap().files().hash().to_owned());
        let theirs = hash(&source, &theirs);
        let export = |v: &str| {
            let f = s.path().join(format!("sprint-{v}.lsmodpack"));
            let out = f.to_str().unwrap().to_owned();
            run(&b, &["modpack", "export", "local.sprint-pack", "--id", "me/sprint", "--version", v, "--out", &out]);
            out
        };
        let (v1, v2) = (export("1.0.0"), export("1.0.1"));
        let a = content::archive::Archive::open(Path::new(&v1), Some(&format::limits(true))).unwrap();
        let toml = (0..a.count()).find(|&i| a.name(i) == Some("modpack.toml")).map(|i| a.read(i, 1 << 20).unwrap());
        let m = Manifest::parse(&toml.unwrap(), true).unwrap();
        let pin = m.mods.iter().find(|m| m.id == id).unwrap();
        assert_eq!(
            pin.gamebanana,
            Some(format::GamebananaPin { mod_id: 9, file: 11, name: Some("Sprint Plus".into()) })
        );
        assert_eq!(pin.sha256, theirs, "the pin is the author's copy");
        // (installed from the pack: fetched once, before the op's locks and used under them, converted under the
        // pin's name, the same content hash)
        let downloads = || net.log.lock().unwrap().iter().filter(|u| u.ends_with("/dl/11")).count();
        let before = downloads();
        let first = run(&b, &["modpack", "install", &v1]);
        assert_eq!(first["missing"], json!([]), "{first}");
        assert_eq!(downloads() - before, 1);
        let pack = resolve(&dir, "me.sprint").unwrap();
        let entry = Profile::read(&pack).unwrap().entry(&id).cloned().unwrap();
        assert_eq!(hash(&pack, &entry), theirs);
        // (and found installed as pinned: an update keeping the pin needs no GameBanana)
        run(&b, &["gamebanana", "off"]);
        let second = run(&b, &["modpack", "update", &v2, "--pack", "me.sprint"]);
        assert_eq!(second["missing"], json!([]), "{second}");
        assert!(Profile::read(&pack).unwrap().entry(&id).is_some());
    });
}

/// What the prefetch got is the pin's it was got for: a pack that changed between the prefetch and the op's locks
/// (the same id pinned to another GameBanana file and content hash) is fetched again under them, never served the
/// first pin's files or its failure.
#[test]
fn a_pin_changed_since_the_prefetch_is_fetched_again_under_the_lock() {
    let (s, b) = setup("pack-gb-prefetch-key");
    let dir = s.path().join("profile");
    let net = std::rc::Rc::new(crate::net::FakeNet::default());
    let manifest =
        |extra: &str| format!("id = \"mooki/hud\"\nname = \"Hud\"\nversion = \"1.0.0\"\n{extra}").into_bytes();
    let (one, two) = (manifest(""), manifest("description = \"two\"\n"));
    let hash_of = |m: &[u8]| crate::hash::of_files([("mod.toml", m)]);
    let zip_of = |m: &[u8]| crate::zip::make([("mod.toml", m)].into_iter()).unwrap();
    crate::gamebanana::tests::serve_page(
        &net,
        &crate::gamebanana::tests::profile_page(5, "Hud", &[(8, "hud.zip", false), (9, "hud_two.zip", false)]),
    );
    net.serve("https://gamebanana.com/dl/8", zip_of(&one));
    net.serve("https://gamebanana.com/dl/9", zip_of(&two));
    fs::write(s.path().join("hud.zip"), zip_of(&one)).unwrap();
    crate::net::with_test(net.clone(), || {
        run(&b, &["gamebanana", "on"]);
        run(&b, &["modpack", "new", "--name", "Hud Pack"]);
        let source = resolve(&dir, "local.hud-pack").unwrap();
        let mut author = FakeBuilder::new("pack-gb-prefetch-key-author");
        author.profile_dir = Some(source);
        author.output = OutputMode::Json;
        run(&author, &["gamebanana", "on"]);
        run(&author, &["add", s.path().join("hud.zip").to_str().unwrap()]);
        run(&author, &["gamebanana", "adopt", "mooki/hud", "5", "8"]);
        let out = s.path().join("hud-1.0.0.lsmodpack");
        let out = out.to_str().unwrap();
        run(&b, &["modpack", "export", "local.hud-pack", "--id", "me/hud", "--version", "1.0.0", "--out", out]);
        let open = || {
            let a = content::archive::Archive::open(Path::new(out), Some(&format::limits(false))).unwrap();
            format::Package::open(&a, false).unwrap()
        };
        let (first, mut changed) = (open(), open());
        let pin = changed.manifest.mods.iter_mut().find(|m| m.id == "mooki/hud").unwrap();
        assert_eq!(pin.sha256, hash_of(&one));
        pin.gamebanana = Some(format::GamebananaPin { mod_id: 5, file: 9, name: None });
        pin.sha256 = hash_of(&two);
        let downloads = |f: u64| net.log.lock().unwrap().iter().filter(|u| u.ends_with(&format!("/dl/{f}"))).count();
        let (eight, nine) = (downloads(8), downloads(9));
        let a = crate::args::Args::default();
        let r = b.with(|cx| {
            let folder = disk::available(&dir, "me.hud").unwrap();
            let prefetched = merge::prefetch(cx, &dir, &folder, &first, &a, "install");
            let op = merge::Op { verb: "install", source: "", prefetched };
            let r = merge::apply(cx, &dir, &folder, &changed, &a, op).unwrap();
            (r, folder)
        });
        let (r, folder) = r;
        assert_eq!(r["missing"], json!([]), "{r}");
        assert_eq!((downloads(8) - eight, downloads(9) - nine), (1, 1), "the changed pin fetched under the lock");
        let entry = Profile::read(&folder).unwrap().entry("mooki/hud").cloned().unwrap();
        let got = b.with(|cx| profile::files_of(cx, &folder, &entry).unwrap().files().hash().to_owned());
        assert_eq!(got, hash_of(&two), "the changed pin's files, not the prefetched ones");
    });
}

#[test]
fn a_pack_summary_may_be_222_bytes() {
    // (the same cap as LongshotMods' index, so a summary it publishes is one Longshot reads)
    let manifest = |summary: &str| {
        format!("v=1\nid='me/a'\nname='A'\nversion='1.0.0'\nlongshot='>= 4'\nsummary='{summary}'\ndescription=''\n")
    };
    assert!(Manifest::parse(manifest(&"a".repeat(222)).as_bytes(), false).is_ok());
    assert!(Manifest::parse(manifest(&"a".repeat(223)).as_bytes(), false).is_err());
}

/// The game's list of packs (`packs`, a story chooser's): each installed pack, the one played (`active`), whether it
/// fits, and its campaign: the mod of its list with `[campaign]`, its title its pack's name when it gives none. From a
/// pack, the player's own profile's packs.
#[test]
fn the_game_lists_the_packs_and_each_one_s_campaign() {
    let (s, mut b) = setup("pack-campaign-listing");
    let dir = s.path().join("profile");
    assert_eq!(b.with(listing).unwrap(), json!({"active": null, "packs": []}));
    run(&b, &["modpack", "new", "--name", "Plain Pack"]);
    run(&b, &["modpack", "new", "--name", "Story Pack"]);
    let story = resolve(&dir, "local.story-pack").unwrap();
    let mut author = FakeBuilder::new("pack-listing-author");
    author.profile_dir = Some(story.clone());
    author.output = OutputMode::Json;
    s.write("tale/mod.toml", toml_of(r#"{"id":"me/tale","name":"Tale","version":"1.0.0","campaign":{}}"#));
    run(&author, &["add", s.path().join("tale").to_str().unwrap()]);
    let l = b.with(listing).unwrap();
    assert_eq!(l["active"], Value::Null);
    let folders: Vec<_> = l["packs"].as_array().unwrap().iter().map(|p| p["folder"].clone()).collect();
    assert_eq!(folders, [json!("local.plain-pack"), json!("local.story-pack")]);
    assert_eq!(l["packs"][0]["campaign"], Value::Null, "no [campaign]: no campaign");
    assert_eq!(l["packs"][0]["fits"], true);
    assert_eq!(l["packs"][1]["campaign"], json!({"id":"me/tale","title":"Story Pack","description":""}));
    // (from inside the pack: the same list, it the active one)
    b.profile_dir = Some(story);
    let from_pack = b.with(listing).unwrap();
    assert_eq!(from_pack["active"], "local.story-pack");
    assert_eq!(from_pack["packs"], l["packs"]);
}

/// A campaign's inline submods count as its pack's when the pack is checked (the game's list of packs, a switch's
/// check), as the game loads them: a dependency on one is met, and one whose id the pack holds already is the
/// campaign's frozen copy, the campaign's dependency on it met by it at any version. Without them the pack would not
/// fit: the title list would leave its campaign out.
#[test]
fn a_campaign_s_inline_submods_and_frozen_copies_count_for_its_pack_s_fit() {
    let (s, b) = setup("pack-inline-fit");
    let dir = s.path().join("profile");
    run(&b, &["modpack", "new", "--name", "Story"]);
    let story = resolve(&dir, "local.story").unwrap();
    let mut author = FakeBuilder::new("pack-inline-fit-author");
    author.profile_dir = Some(story);
    author.output = OutputMode::Json;
    let m = |id: &str, v: &str, extra: &str| toml_of(&format!(r#"{{"id":"{id}","name":"N","version":"{v}"{extra}}}"#));
    s.write("lib/mod.toml", m("tb/lib", "0.2.0", ""));
    s.write(
        "tale/mod.toml",
        m("me/tale", "1.0.0", r#","dependencies":["me/tale.maps", "tb/lib < 0.2.0"],"campaign":{}"#),
    );
    s.write("tale/mods/maps/mod.toml", m("me/tale.maps", "1.0.0", r#","dependencies":["tb/lib < 0.2.0"]"#));
    s.write("tale/mods/lib/mod.toml", m("tb/lib", "0.1.0", ""));
    run(&author, &["add", s.path().join("lib").to_str().unwrap()]);
    run(&author, &["add", s.path().join("tale").to_str().unwrap()]);
    let rows = b.with(listing).unwrap()["packs"].clone();
    assert_eq!(rows[0]["fits"], true, "{rows}");
    assert_eq!(rows[0]["campaign"]["id"], "me/tale");
    // (its inline submod gone: the dependency on it is not met)
    let tale = resolve(&dir, "local.story").unwrap().join("mods");
    let folder = fs::read_dir(&tale).unwrap().flatten().find(|e| e.path().join("mods/maps").is_dir()).unwrap().path();
    fs::remove_dir_all(folder.join("mods/maps")).unwrap();
    let rows = b.with(listing).unwrap()["packs"].clone();
    assert_eq!(rows[0]["fits"], false, "{rows}");
}

/// A campaign made for another game than the profile's: its pack does not fit, `mod installed` and the packs' list say
/// the games, and an inline submod counts for its pack's games as a mod of it does.
#[test]
fn a_campaign_for_another_game_does_not_fit_the_profile() {
    let (s, b) = setup("pack-campaign-games");
    let dir = s.path().join("profile");
    run(&b, &["modpack", "new", "--name", "Story"]);
    let story = resolve(&dir, "local.story").unwrap();
    let put = |tale: &str, maps: &str| {
        let game = |ids: &str| format!("[game]\nids = [\"{ids}\"]\n");
        let head = |id: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\n");
        let at = "profile/modpacks/local.story/mods/tale";
        let needs = "dependencies = [\"me/tale.maps\"]\n[campaign]\n";
        s.write(&format!("{at}/mod.toml"), format!("{}{needs}{}", head("me/tale"), game(tale)));
        s.write(&format!("{at}/mods/maps/mod.toml"), format!("{}{}", head("me/tale.maps"), game(maps)));
        s.write(
            "profile/modpacks/local.story/profile.json",
            json!({"v": 1, "mods": [{"id": "me/tale", "path": "mods/tale", "on": true}]}).to_string(),
        );
    };
    let default = games::games()[0].id.as_str();
    for (tale, maps, games, fits) in [
        (default, "*", json!([default]), true),
        ("*", default, json!([default]), true),
        ("another", "*", json!(["another"]), false),
        ("*", "another", json!(["another"]), false),
        (default, "another", json!([]), false),
    ] {
        put(tale, maps);
        let list = run(&b, &["modpack", "list"]);
        assert_eq!(list["packs"][0]["games"], games, "{tale} {maps}");
        let row = b.with(listing).unwrap()["packs"][0].clone();
        assert_eq!(row["fits"], fits, "{tale} {maps}: {row}");
        // (the campaign's own game first, else the inline submod it needs)
        let why = if tale == "another" { "it is for another game" } else { "does not load me/tale.maps" };
        assert_eq!(row["why"].as_str().is_some_and(|w| w.contains(why)), !fits, "{tale} {maps}: {row}");
        assert_eq!(row["campaign"]["id"], "me/tale");
        let entries = [json!({"id": "me/tale", "path": "mods/tale", "on": true})];
        let mods =
            b.with(|cx| crate::cmd::state::installed_document(cx, Some(story.clone()), &entries))["mods"].clone();
        let of = |id: &str| mods.as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()["games"].clone();
        assert_eq!((of("me/tale"), of("me/tale.maps")), (json!([tale]), json!([maps])));
    }
}

/// A campaign's own copy of an id the pack has too is judged as the game loads it: one that runs beside the pack's meets
/// the campaign's need at any version; one that stands for it (a claim, its own code) only at a version the need takes,
/// whatever the pack's is, for the pack's other mods too.
#[test]
fn a_campaign_s_copy_that_stands_for_the_pack_s_must_be_a_version_its_needs_take() {
    let (s, b) = setup("pack-inline-replaces");
    let dir = s.path().join("profile");
    run(&b, &["modpack", "new", "--name", "Story"]);
    let story = resolve(&dir, "local.story").unwrap();
    let mut author = FakeBuilder::new("pack-inline-replaces-author");
    author.profile_dir = Some(story.clone());
    author.output = OutputMode::Json;
    let m = |id: &str, v: &str, extra: &str| {
        toml_of(&format!(r#"{{"id":"{id}","name":"N","version":"{v}","api":"0.1"{extra}}}"#))
    };
    s.write("lib/mod.toml", m("tb/lib", "0.2.0", ""));
    s.write("hud/mod.toml", m("tb/hud", "1.0.0", ""));
    s.write("tale/mod.toml", m("me/tale", "1.0.0", r#","campaign":{}"#));
    s.write("tale/mods/lib/mod.toml", m("tb/lib", "0.1.0", ""));
    for name in ["lib", "hud", "tale"] {
        run(&author, &["add", s.path().join(name).to_str().unwrap()]);
    }
    let folder = |id: &str| {
        let at = |e: &fs::DirEntry| fs::read_to_string(e.path().join("mod.toml")).is_ok_and(|t| t.contains(id));
        fs::read_dir(story.join("mods")).unwrap().flatten().find(at).unwrap().path()
    };
    let (tale, hud) = (folder("me/tale"), folder("tb/hud"));
    let (newer, older) = (r#","dependencies":["tb/lib >= 0.2.0"]"#, r#","dependencies":["tb/lib < 0.2.0"]"#);
    for (what, claims, sites) in
        [("beside", "", false), ("claims", r#","claims":["camera"]"#, false), ("code", "", true)]
    {
        fs::write(tale.join("mods/lib/mod.toml"), m("tb/lib", "0.1.0", claims)).unwrap();
        if sites {
            fs::write(tale.join("mods/lib/sites.toml"), "format = 1\n[[site]]\nsite = \"player.lifeHit\"\n").unwrap();
        }
        let beside = what == "beside";
        for (tale_needs, hud_needs, fits) in [(older, "", true), (newer, "", beside), ("", newer, beside)] {
            fs::write(tale.join("mod.toml"), m("me/tale", "1.0.0", &format!("{tale_needs},\"campaign\":{{}}")))
                .unwrap();
            fs::write(hud.join("mod.toml"), m("tb/hud", "1.0.0", hud_needs)).unwrap();
            let rows = b.with(listing).unwrap()["packs"].clone();
            let case = format!("{what}, the tale{tale_needs}, the hud{hud_needs}");
            assert_eq!(rows[0]["fits"], fits, "{case}: {rows}");
            let out = s.path().join("story.lsmodpack");
            let out = out.to_str().unwrap();
            let args = ["modpack", "export", "local.story", "--id", "me/story", "--version", "1.0.0", "--out", out];
            let (exported, text) = b.run(&args);
            assert_eq!(exported.is_ok(), fits, "{case}: the export: {text}");
            let _ = fs::remove_file(out);
        }
    }
}

/// Two campaigns on in one pack: the pack plays the first and is not refused for the other, which is off, nor for what
/// only the other needs (a mod, a reused pack, its add-on). One that asks to load last comes after the other, whatever
/// the list's order. What the one played lacks still refuses the pack.
#[test]
fn a_pack_with_two_campaigns_fits_for_the_one_played() {
    let (s, b) = setup("pack-two-campaigns");
    run(&b, &["modpack", "new", "--name", "Story"]);
    let story = resolve(&s.path().join("profile"), "local.story").unwrap();
    let mut author = FakeBuilder::new("pack-two-campaigns-author");
    author.profile_dir = Some(story.clone());
    author.output = OutputMode::Json;
    let m = |id: &str, extra: &str| toml_of(&format!(r#"{{"id":"{id}","name":"N","version":"1.0.0"{extra}}}"#));
    let plain = r#","campaign":{}"#;
    for (name, id, extra) in [
        ("one", "me/one", plain),
        ("two", "me/two", plain),
        ("addon", "me/addon", r#","dependencies":["me/two"]"#),
        ("lib", "me/lib", ""),
    ] {
        s.write(&format!("{name}/mod.toml"), m(id, extra));
        run(&author, &["add", s.path().join(name).to_str().unwrap()]);
    }
    let folder = |id: &str| {
        let at = |e: &fs::DirEntry| {
            fs::read_to_string(e.path().join("mod.toml")).is_ok_and(|t| t.contains(&format!("id = \"{id}\"")))
        };
        fs::read_dir(story.join("mods")).unwrap().flatten().find(at).unwrap().path()
    };
    let (one, two) = (folder("me/one"), folder("me/two"));
    let missing = r#","dependencies":["me/not-there"],"campaign":{}"#;
    let reuses = r#","campaign":{"uses":[{"pack":"local.not-there"}]}"#;
    let last = r#","order":"last","campaign":{}"#;
    let last_missing = r#","order":"last","dependencies":["me/not-there"],"campaign":{}"#;
    let last_reuses = r#","order":"last","campaign":{"uses":[{"pack":"local.not-there"}]}"#;
    for (first, second, played, fits) in [
        (plain, plain, "me/one", true),
        (plain, missing, "me/one", true),
        (plain, reuses, "me/one", true),
        (missing, plain, "me/one", false),
        (reuses, plain, "me/one", false),
        (last, plain, "me/two", true),
        (last_missing, plain, "me/two", true),
        (last_reuses, plain, "me/two", true),
        (last, missing, "me/two", false),
        (last, last, "me/one", true),
    ] {
        fs::write(one.join("mod.toml"), m("me/one", first)).unwrap();
        fs::write(two.join("mod.toml"), m("me/two", second)).unwrap();
        let row = b.with(listing).unwrap()["packs"][0].clone();
        assert_eq!((&row["fits"], &row["campaign"]["id"]), (&json!(fits), &json!(played)), "{first} / {second}: {row}");
        let uses = pack_uses(&story, &s.path().join("store"));
        assert_eq!(uses.is_ok(), fits || first == missing || second == missing, "{first} / {second}: {uses:?}");
        // (the one not played is off for the other, whatever it lacks itself: the game's list says so, and the builder's)
        let other = if played == "me/one" { "me/two" } else { "me/one" };
        let game = run(&author, &["resolve"]);
        let row = game["off"].as_array().unwrap().iter().find(|o| o["id"] == other).unwrap_or_else(|| panic!("{game}"));
        assert_eq!((&row["reason"], &row["other"]), (&json!("campaign"), &json!(played)), "{first} / {second}: {game}");
        let list = json!({"mods": [{"id": "me/one"}, {"id": "me/two"}, {"id": "me/addon"}, {"id": "me/lib"}]});
        let asked = crate::modhook::Request::new(1, "resolve", list);
        let builder = author.with(|cx| crate::modhook::serve(&asked, cx, &|_| ())).unwrap();
        let row = builder["conflicts"].as_array().unwrap().iter().find(|o| o["a"] == other);
        let row = row.unwrap_or_else(|| panic!("{first} / {second}: {builder}"));
        assert_eq!((&row["code"], &row["b"]), (&json!("campaign"), &json!(played)), "{first} / {second}: {builder}");
    }
}

/// Two package versions of the pack's campaign, their `uses` and titles not the same: the reused packs, the pack list's
/// title and whether the pack fits are the version's that runs, as the build takes it (`code_mods::find`): the newest,
/// or the one the list pins, whichever file the entry was added from.
#[test]
fn a_pack_reuses_what_the_version_of_its_campaign_that_runs_says() {
    let (s, b) = setup("pack-uses-version");
    for name in ["Old", "New", "Story"] {
        run(&b, &["modpack", "new", "--name", name]);
    }
    let pack = |f: &str| resolve(&s.path().join("profile"), f).unwrap();
    let story = pack("local.story");
    fs::create_dir_all(story.join("mods")).unwrap();
    let store = s.path().join("store");
    let package = |file: &str, version: &str, uses: &str| {
        let text = format!(
            "id = \"me/tale\"\nname = \"Tale\"\nversion = \"{version}\"\n[campaign]\ntitle = \"Tale {version}\"\n\
             uses = [{{ pack = \"{uses}\" }}]\n"
        );
        fs::write(story.join("mods").join(file), code_mods::testkit::zip_stored(&[("mod.toml", text.as_bytes())]))
            .unwrap();
    };
    let list = |file: &str, pin: Option<&str>| {
        let mut row = json!({"id": "me/tale", "path": format!("mods/{file}"), "on": true});
        if let Some(v) = pin {
            row["version"] = json!(v);
        }
        fs::write(story.join("profile.json"), json!({"v": 1, "mods": [row]}).to_string()).unwrap();
    };
    let check = |version: &str, uses: &str, case: &str| {
        let found = code_mods::find(&story, None);
        let built = found.iter().find(|m| m.id == "me/tale").unwrap();
        assert!(String::from_utf8_lossy(&built.manifest).contains(&format!("Tale {version}")), "{case}: the build's");
        let rows = b.with(listing).unwrap()["packs"].clone();
        let row = rows.as_array().unwrap().iter().find(|r| r["folder"] == "local.story").unwrap().clone();
        assert_eq!(row["campaign"]["title"], json!(format!("Tale {version}")), "{case}");
        let there = uses != "local.gone";
        assert_eq!(row["fits"], json!(there), "{case}: {row}");
        assert_eq!(pack_uses(&story, &store).ok(), there.then(|| vec![pack(uses)]), "{case}");
    };
    for (old, new) in [("local.old", "local.new"), ("local.gone", "local.new"), ("local.old", "local.gone")] {
        package("a-old.lsmod", "1.0.0", old);
        let _ = fs::remove_file(story.join("mods/b-new.lsmod"));
        list("a-old.lsmod", None);
        check("1.0.0", old, "one version");
        package("b-new.lsmod", "1.1.0", new);
        for file in ["a-old.lsmod", "b-new.lsmod"] {
            list(file, None);
            check("1.1.0", new, &format!("the newest runs, added from {file}"));
            list(file, Some("1.0.0"));
            check("1.0.0", old, &format!("1.0.0 pinned, added from {file}"));
        }
    }
}

/// `[campaign] uses` (docs/modding/campaigns.md#reusing-a-mod-pack): a released pack by `origin.id` and range, the
/// newest that fits taken; `local.<slug>` by folder; one missing makes the pack not fit, said for the player; one level
/// only; the reused pack's mods count for the campaign's dependencies, its own campaign left out.
#[test]
fn a_campaign_reuses_installed_packs_by_id_and_range_or_by_folder() {
    let (s, b) = setup("pack-uses");
    let dir = s.path().join("profile");
    for name in ["Toolbox", "Toolbox Old", "Toolbox New", "Story"] {
        run(&b, &["modpack", "new", "--name", name]);
    }
    let pack = |f: &str| resolve(&dir, f).unwrap();
    let origin = |f: &str, id: &str, v: &str| {
        let p = pack(f);
        let mut data = metadata(&p).unwrap();
        data["origin"] = json!({"id": id, "version": v, "source": "file", "sha256": "0"});
        write_json(&p, &data).unwrap();
    };
    origin("local.toolbox-old", "mooki.toolbox", "1.1.0");
    origin("local.toolbox-new", "mooki.toolbox", "1.4.0");
    let uses = |pack: &str, version: Option<&str>| {
        vec![api::manifest::PackUse { pack: pack.into(), version: version.map(str::to_owned) }]
    };
    let story = pack("local.story");
    assert_eq!(uses_of(&story, &uses("mooki.toolbox", Some(">=1.2"))).unwrap(), [pack("local.toolbox-new")]);
    assert_eq!(uses_of(&story, &uses("mooki.toolbox", Some("<1.2"))).unwrap(), [pack("local.toolbox-old")]);
    assert_eq!(uses_of(&story, &uses("mooki.toolbox", None)).unwrap(), [pack("local.toolbox-new")], "the newest");
    assert_eq!(uses_of(&story, &uses("local.toolbox", None)).unwrap(), [pack("local.toolbox")]);
    assert_eq!(
        uses_of(&story, &uses("mooki.toolbox", Some(">=2"))).unwrap_err(),
        "Needs the mod pack mooki.toolbox >=2: install or update it"
    );
    assert!(uses_of(&story, &uses("local.story", None)).is_err(), "not itself");

    // (the toolbox: a library and a campaign of its own; the story: a campaign needing the library)
    let put_mod = |at: &Path, id: &str, extra: &str| {
        let folder = s.path().join(id.replace('/', "-"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("mod.toml"), toml_of(&format!(r#"{{"id":"{id}","name":"N","version":"1.0.0"{extra}}}"#)))
            .unwrap();
        let mut author = FakeBuilder::new("pack-uses-author");
        author.profile_dir = Some(at.to_path_buf());
        author.output = OutputMode::Json;
        run(&author, &["add", folder.to_str().unwrap()]);
    };
    put_mod(&pack("local.toolbox"), "me/lib", "");
    put_mod(&pack("local.toolbox"), "me/tools-story", r#","campaign":{"uses":[{"pack":"local.story"}]}"#);
    put_mod(&story, "me/tale", r#","dependencies":["me/lib"],"campaign":{"uses":[{"pack":"local.toolbox"}]}"#);
    let fits = |b: &FakeBuilder| b.with(listing).unwrap()["packs"].as_array().unwrap().clone();
    let row = |rows: &[Value], f: &str| rows.iter().find(|r| r["folder"] == f).unwrap().clone();
    let rows = fits(&b);
    assert_eq!(row(&rows, "local.story")["fits"], true, "{:?}", row(&rows, "local.story"));
    assert_eq!(pack_uses(&story, &s.path().join("store")).unwrap(), [pack("local.toolbox")]);
    // (the toolbox's own campaign reuses the story: not followed from the story, one level only; the toolbox alone
    // fits too, its own uses met)
    assert_eq!(row(&rows, "local.toolbox")["fits"], true);
    // (the story's own copy of the library stands for the toolbox's, on or off: off, the need is not met)
    put_mod(&story, "me/lib", "");
    let list = fs::read_to_string(story.join("profile.json")).unwrap();
    assert_eq!(row(&fits(&b), "local.story")["fits"], true);
    let mut off: Value = serde_json::from_str(&list).unwrap();
    let lib = off["mods"].as_array_mut().unwrap().iter_mut().find(|m| m["id"] == "me/lib").unwrap();
    lib["on"] = json!(false);
    let own = story.join(lib["path"].as_str().unwrap());
    fs::write(story.join("profile.json"), off.to_string()).unwrap();
    assert_eq!(row(&fits(&b), "local.story")["fits"], false, "the game takes the story's copy, which is off");
    // (its files gone, the entry left: the toolbox's again)
    if own.is_dir() {
        fs::remove_dir_all(own).unwrap()
    } else {
        fs::remove_file(own).unwrap()
    }
    assert_eq!(row(&fits(&b), "local.story")["fits"], true);
    // (a copy just put into the story's mods/, which its list does not name yet: the start writes it down, off)
    off["mods"].as_array_mut().unwrap().retain(|m| m["id"] != "me/lib");
    fs::write(story.join("profile.json"), off.to_string()).unwrap();
    assert_eq!(row(&fits(&b), "local.story")["fits"], true);
    let dropped = story.join("mods/lib");
    fs::create_dir_all(&dropped).unwrap();
    fs::write(dropped.join("mod.toml"), toml_of(r#"{"id":"me/lib","name":"N","version":"1.1.0"}"#)).unwrap();
    assert_eq!(row(&fits(&b), "local.story")["fits"], false, "the game takes the copy, off at its start");
    fs::remove_dir_all(dropped).unwrap();
    assert_eq!(row(&fits(&b), "local.story")["fits"], true);
    // (the toolbox gone: the story does not fit, and says why)
    fs::rename(pack("local.toolbox"), s.path().join("toolbox-away")).unwrap();
    let rows = fits(&b);
    assert_eq!(row(&rows, "local.story")["fits"], false);
    assert_eq!(row(&rows, "local.story")["why"], "Needs the mod pack local.toolbox: install or update it");
}

/// A campaign whose root requires its own inline submod is exported, checked and installed as the game resolves it:
/// the submod is the campaign's, not a member the pack lacks (BeanBot 8387 F29).
#[test]
fn a_campaign_requiring_its_inline_submod_exports_checks_and_installs() {
    let (s, b) = setup("pack-campaign-inline");
    let dir = s.path().join("profile");
    run(&b, &["modpack", "new", "--name", "Tale"]);
    let source = resolve(&dir, "local.tale").unwrap();
    let mut author = FakeBuilder::new("pack-campaign-author");
    author.profile_dir = Some(source);
    author.output = OutputMode::Json;
    s.write(
        "tale/mod.toml",
        "id = \"me/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\napi = \"0.1\"\ndependencies = [\"me/tale.screen\"]\n\
         [campaign]\ntitle = \"Tale\"\n",
    );
    s.write(
        "tale/mods/screen/mod.toml",
        "id = \"me/tale.screen\"\nname = \"Screen\"\nversion = \"0.1.0\"\napi = \"0.1\"\n",
    );
    run(&author, &["add", s.path().join("tale").to_str().unwrap()]);
    // (the author played it and allowed its inline mod a permission: their answer is no mod of the pack)
    let list = resolve(&dir, "local.tale").unwrap().join("profile.json");
    let mut played: Value = serde_json::from_str(&fs::read_to_string(&list).unwrap()).unwrap();
    let answer = json!({"id": "me/tale.screen", "brought": "me/tale", "on": true, "granted": ["input.write"]});
    played["mods"].as_array_mut().unwrap().push(answer);
    fs::write(&list, played.to_string()).unwrap();
    let path = s.path().join("tale.lsmodpack");
    let file = path.to_str().unwrap();
    run(&b, &["modpack", "export", "local.tale", "--id", "me/tale-pack", "--version", "1.0.0", "--out", file]);
    run(&b, &["modpack", "check", file]);
    run(&b, &["modpack", "install", file]);
    assert!(dir.join("modpacks/me.tale-pack").is_dir());
}

/// #3893 review 8775 F29: a campaign the pack pins rather than bundles brings its inline submods too: `modpack check`
/// reads them where it reads the campaign (`--mod-dir`), and one that lacks them is refused.
#[test]
fn a_pinned_campaign_is_checked_with_its_own_inline_submods() {
    let (s, b) = setup("pack-campaign-pinned");
    s.write(
        "tree/me/tale/1.0.0/mod.toml",
        "id = \"me/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\ndependencies = [\"me/tale.screen\"]\n[campaign]\n\
         title = \"Tale\"\n",
    );
    let screen = "tree/me/tale/1.0.0/mods/screen/mod.toml";
    s.write(screen, "id = \"me/tale.screen\"\nname = \"Screen\"\nversion = \"0.1.0\"\n");
    let pack = format!(
        "v=1\nid='me/tale-pack'\nname='Tale'\nversion='1.0.0'\nsummary=''\ndescription=''\nlongshot='>= 1'\n[[mods]]\n\
         id='me/tale'\nversion='1.0.0'\nsha256='{}'\n",
        "a".repeat(64)
    );
    let path = s.path().join("tale.lsmodpack");
    std::fs::write(&path, crate::zip::make([("modpack.toml", pack.as_bytes())].into_iter()).unwrap()).unwrap();
    let tree = s.path().join("tree");
    let args = ["modpack", "check", path.to_str().unwrap(), "--mod-dir", tree.to_str().unwrap()];
    run(&b, &args);
    std::fs::remove_file(s.path().join(screen)).unwrap();
    let (r, text) = b.run(&args);
    assert!(r.is_err() && text.contains("me/tale.screen"), "nothing brings it: {text}");
}

/// A campaign's needs of its own inline submods are met by it, however its files were had: a campaign the player added
/// to a pack is not switched off for them at the pack's update.
#[test]
fn a_campaign_needs_no_other_mod_for_its_own_inline_submods() {
    let s = Scratch::new("pack-campaign-needs");
    s.write(
        "tale/mod.toml",
        "id = \"me/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\ndependencies = [\"me/tale.screen\", \"tb/lib\"]\n\
         [campaign]\ntitle = \"Tale\"\n",
    );
    s.write("tale/mods/screen/mod.toml", "id = \"me/tale.screen\"\nname = \"Screen\"\nversion = \"0.1.0\"\n");
    let files = mod_store::FolderFiles::open_with(&s.path().join("tale"), crate::files::ships).unwrap();
    let files = profile::Files::Folder(files);
    let got = merge::Obtained::of(&files, profile::manifest_of(&files).unwrap());
    assert_eq!(got.needs(|_| false).iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["tb/lib"]);
}

/// The stored mods of a pack the campaign reuses bring their ExeFS patches to the build as the pack's own do, once the
/// player accepted them in the pack played.
#[test]
fn a_reused_packs_stored_exefs_mod_reaches_the_build() {
    let (s, b) = setup("pack-uses-stored");
    for name in ["Toolbox", "Story"] {
        run(&b, &["modpack", "new", "--name", name]);
    }
    let pack = |f: &str| resolve(&s.path().join("profile"), f).unwrap();
    let (story, toolbox) = (pack("local.story"), pack("local.toolbox"));
    let store = s.path().join("store");
    let input = |p: &str, b: &[u8]| mod_store::Input { path: p.into(), data: mod_store::Data::Bytes(b.to_vec()) };
    let meta = mod_store::Meta {
        id: "me/fps".into(),
        version: "1.0.0".into(),
        source: mod_store::Source { url: "https://example.invalid/r.json".into(), ..Default::default() },
        expected: None,
    };
    let text = "id = \"me/fps\"\nname = \"Fps\"\nversion = \"1.0.0\"\npermissions = [\"exefs\"]\n";
    let files = vec![input("mod.toml", text.as_bytes()), input("exefs/S0.ips", b"PATCHEOF")];
    let hash = mod_store::Store::at(&store).put(&meta, files, std::time::SystemTime::UNIX_EPOCH).unwrap().hash;
    let list = |pack: &Path, mods: Value| {
        fs::write(pack.join("profile.json"), json!({"v": 1, "mods": mods}).to_string()).unwrap();
    };
    list(&toolbox, json!([{"id": "me/fps", "version": "1.0.0", "hash": hash, "on": true}]));
    list(&story, json!([{"id": "me/tale", "path": "mods/tale", "on": true}]));
    let tale =
        "id = \"me/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\n[campaign]\nuses = [{ pack = \"local.toolbox\" }]\n";
    s.write("profile/modpacks/local.story/mods/tale/mod.toml", tale);
    game_files::code_mods::set_pack_uses(|dir, store| crate::packs::pack_uses(dir, store).unwrap_or_default());
    let built = || game_files::code_mods::exefs_mods(Some(&story), Some(&store), &mut |_| {});
    let got = built();
    assert!(matches!(got.as_slice(), [(id, _, false)] if id == "me/fps"), "found, not accepted yet: {got:?}");
    let code = code_mods::code_hash(&[("exefs/S0.ips".to_owned(), b"PATCHEOF".to_vec())]);
    let from = code_mods::from_source("me/fps", "https://example.invalid/r.json");
    let trust = json!({"mods": [{"id": "me/fps", "from": from, "accepted": code}]});
    fs::write(story.join("trust.json"), trust.to_string()).unwrap();
    let got = built();
    let taken = |got: &[game_files::patches::Mod], case: &str| {
        let [(_, dir, true)] = got else { panic!("{case}: {got:?}") };
        assert_eq!(fs::read(dir.join("exefs/S0.ips")).unwrap(), b"PATCHEOF", "{case}");
    };
    taken(&got, "taken once accepted");
    // (the story's list still says off of a copy it no longer has: the toolbox's switch is the mod's)
    let tale_row = json!({"id": "me/tale", "path": "mods/tale", "on": true});
    list(&story, json!([tale_row, {"id": "me/fps", "path": "mods/fps", "on": false}]));
    taken(&built(), "an entry with no copy");
    // (the toolbox's own campaign, never played here, holds a copy of its own: the toolbox's stands)
    let tool = "profile/modpacks/local.toolbox/mods/tool";
    s.write(&format!("{tool}/mod.toml"), "id = \"me/tool\"\nname = \"T\"\nversion = \"1.0.0\"\n[campaign]\n");
    s.write(&format!("{tool}/mods/fps/mod.toml"), text);
    s.write(&format!("{tool}/mods/fps/exefs/S0.ips"), "PATCHtool");
    list(
        &toolbox,
        json!([{"id": "me/tool", "path": "mods/tool", "on": true},
               {"id": "me/fps", "version": "1.0.0", "hash": hash, "on": true}]),
    );
    taken(&built(), "the reused pack's campaign holds one too");
}
