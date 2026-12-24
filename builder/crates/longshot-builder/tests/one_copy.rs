//! One copy per profile, between processes: while another process holds a profile (its game running, or its build),
//! a second `play` of it starts nothing and says so, with exit status 123 (`profile_in_use` with `--output json`);
//! another profile, and the same one once let go, play as before.

use build_base::lock::ProfileLock;
use std::path::Path;

fn play(profile: &Path, output: &str) -> (Option<i32>, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_longshot-builder"))
        .args(["play", "--output", output, "--profile"])
        .arg(profile)
        .env("HOS_HEADLESS", "1")
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into(), String::from_utf8_lossy(&out.stderr).into())
}

#[test]
fn a_second_play_of_a_held_profile_is_refused_and_other_profiles_play() {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("one-copy");
    let _ = std::fs::remove_dir_all(&d);
    let (ann, bo) = (d.join("ann"), d.join("bo"));
    let held = ProfileLock::take(&ann).unwrap().expect("free");
    let (code, stdout, stderr) = play(&ann, "text");
    assert_eq!(code, Some(123), "{stderr}");
    assert!(stderr.contains("already running") && stdout.is_empty(), "{stderr}");
    let (code, stdout, _) = play(&ann, "json");
    assert_eq!(code, Some(123));
    let e: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!((e["type"].as_str(), e["code"].as_str()), (Some("error"), Some("profile_in_use")), "{stdout}");
    // (another profile: not held; it goes on to play, and stops as a profile with no copy does)
    assert_eq!(play(&bo, "text").0, Some(120));
    drop(held);
    assert_eq!(play(&ann, "text").0, Some(120), "let go: the same profile plays");
    assert!(!ProfileLock::held(&ann), "and the lock went with that process");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn managed_builder_resolves_the_named_profile_from_its_own_installation() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("managed-one-copy");
    std::fs::create_dir_all(&dir).unwrap();
    let builder = dir.join(if cfg!(windows) { "Longshot.exe" } else { "Longshot" });
    std::fs::copy(env!("CARGO_BIN_EXE_longshot-builder"), &builder).unwrap();
    let profiles = dir.join("profiles");
    let profile = profiles.join("p-12345678");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("profile.json"), "{}").unwrap();
    std::fs::write(
        dir.join("launcher-instance.json"),
        serde_json::json!({"format":1,"profiles":profiles,"cache":dir.join("cache"),"upscalers":["dlss"]}).to_string(),
    )
    .unwrap();
    let held = ProfileLock::take(&profile).unwrap().unwrap();
    let run = |id| {
        std::process::Command::new(&builder)
            .args(["play", "--profile", id, "--output", "json"])
            .output()
            .unwrap()
            .status
            .code()
    };
    assert_eq!(run("p-12345678"), Some(123), "the id: its installation's profile, held");
    assert_eq!(run("default"), Some(121), "an id whose profile is not installed: said, nothing made");
    assert!(!profiles.join("default").exists());
    drop(held);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn installed_versions_reuse_their_own_builds_with_one_profile() {
    use build_driver::{GameSource, Upscaler, folder::Record, play};
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("version-upscalers");
    let _ = fs::remove_dir_all(&home);
    let profile = home.join("profiles/default");
    fs::create_dir_all(&profile).unwrap();
    let game = home.join("game.nup");
    fs::write(&game, b"test").unwrap();
    let profile_json = json!({"v":1,"game":game,"upscalers":["xess"],"prepare_shaders":false}).to_string();
    fs::write(profile.join("profile.json"), &profile_json).unwrap();

    let mut installs = Vec::new();
    for (id, modules, choices) in [
        ("dlss", [Upscaler::Dlss], json!({"dlss":true,"fsr":false,"xess":false})),
        ("fsr", [Upscaler::Fsr4], json!({"dlss":false,"fsr":true,"xess":false})),
    ] {
        let version = home.join("versions").join(id);
        let build = version.join("builds/default");
        fs::create_dir_all(&build).unwrap();
        let builder = version.join("Longshot");
        fs::hard_link(env!("CARGO_BIN_EXE_longshot-builder"), &builder).unwrap();
        let mut record = json!({"format":1,"id":id,"version":"nightly-1-aabbccdd"});
        record.as_object_mut().unwrap().extend(choices.as_object().unwrap().clone());
        fs::write(version.join("version.json"), record.to_string()).unwrap();
        let program = play::game_program(&build);
        fs::write(&program, "#!/bin/sh\n[ -d \"$LONGSHOT_PROFILE\" ]\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();

        let meta = fs::metadata(&builder).unwrap();
        let mtime = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let builder_stamp = format!("dev {} {} {mtime}", env!("CARGO_PKG_VERSION"), meta.len());
        let mut effective = play::Profile::read(&profile).unwrap().unwrap();
        effective.upscalers = modules.to_vec();
        let mut built = Record::new("test", &GameSource::from_path(&game).unwrap(), &modules);
        built.stamp = Some(play::stamp(&profile, &effective, &builder_stamp));
        built.write(&build).unwrap();
        installs.push((builder, modules[0].name()));
    }

    for (legacy_fsr, explicit) in [(false, false), (false, true), (true, false)] {
        for (builder, name) in &installs {
            let record = builder.parent().unwrap().join("version.json");
            if legacy_fsr && *name == "fsr4" {
                fs::write(&record, json!({"format":1,"id":"fsr","version":"nightly-1-aabbccdd"}).to_string()).unwrap();
            }
            let run = |command: &str, args: &[&str]| {
                let mut cmd = Command::new(builder);
                if !command.is_empty() {
                    cmd.arg(command);
                }
                cmd.args(["--output", "json"])
                    // The stand-in games must not inhibit the developer's screen saver or register with GameMode.
                    .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/dev/null")
                    .env("LONGSHOT_LAUNCHER_HOME", &home)
                    .env("LONGSHOT_CACHE", home.join("cache"))
                    .env("HOS_HEADLESS", "1");
                if explicit || command == "build" {
                    cmd.arg("--profile").arg(&profile);
                }
                let output = cmd.args(args).output().unwrap();
                assert!(output.status.success(), "{command}: {output:?}");
                String::from_utf8(output.stdout)
                    .unwrap()
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .collect::<Vec<_>>()
            };
            let info = run("info", &[]).pop().unwrap();
            assert_eq!(info["upscalers"], json!([name]));
            assert_eq!(info["profile"]["upscalers"], json!(["xess"]));
            assert_eq!(info["build"]["up_to_date"], true, "{info}");
            let events = run(if explicit { "play" } else { "" }, &[]);
            let plan = events.iter().find(|event| event["type"] == "play_plan").unwrap();
            assert!(plan["rebuild"].is_null(), "{plan}");
            run("build", &[]);
            run("build", &["--upscaler", name]);
            // (the profile's own settings as they were; the builder records the profile's mods once, #3105)
            let mut kept: Value = serde_json::from_str(&profile_json).unwrap();
            kept["mods_recorded"] = json!(1);
            let now: Value = serde_json::from_str(&fs::read_to_string(profile.join("profile.json")).unwrap()).unwrap();
            assert_eq!(now, kept);
            if legacy_fsr && *name == "fsr4" {
                fs::write(
                    &record,
                    json!({"format":1,"id":"fsr","version":"nightly-1-aabbccdd","dlss":false,"fsr":false,"xess":false})
                        .to_string(),
                )
                .unwrap();
                let off = run("info", &[]).pop().unwrap();
                assert_eq!(off["upscalers"], json!([]), "all modules explicitly disabled");
                assert_eq!(off["build"]["up_to_date"], false);
            }
        }
    }
    fs::remove_dir_all(home).unwrap();
}

/// A dump moved away after its build (#4061): a game folder with the dump's romfs in it is played as it is, with
/// nothing said; a .nup moved away, and a dump the game reads where it is, are still asked for.
#[cfg(unix)]
#[test]
fn a_play_goes_on_without_a_dump_whose_romfs_is_in_the_game_folder() {
    use build_driver::{GameSource, folder, folder::Record, play};
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dump-moved");
    let _ = fs::remove_dir_all(&home);
    let (version, profile) = (home.join("version"), home.join("profile"));
    let build = version.join("builds/default");
    let (dump, nup) = (home.join("dump"), home.join("game.nup"));
    for dir in [&profile, &build.join("romfs"), &dump.join("romfs"), &dump.join("exefs")] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(dump.join("exefs/main"), b"main").unwrap();
    fs::write(dump.join("romfs/a"), b"a").unwrap();
    fs::write(&nup, b"nup").unwrap();
    fs::hard_link(dump.join("romfs/a"), build.join("romfs/a")).unwrap();
    let builder = version.join("Longshot");
    fs::hard_link(env!("CARGO_BIN_EXE_longshot-builder"), &builder).unwrap();
    let program = play::game_program(&build);
    fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let meta = fs::metadata(&builder).unwrap();
    let mtime = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let stamp = format!("dev {} {} {mtime}", env!("CARGO_PKG_VERSION"), meta.len());

    let built_from = |game: &Path| {
        let text = json!({"v":1,"game":game,"prepare_shaders":false}).to_string();
        fs::write(profile.join("profile.json"), text).unwrap();
        let p = play::Profile::read(&profile).unwrap().unwrap();
        let mut record = Record::new("test", &GameSource::from_path(game).unwrap(), &[]);
        record.stamp = Some(play::stamp(&profile, &p, &stamp));
        record.write(&build).unwrap();
        folder::note_romfs_made(&build);
    };
    let played = || {
        let out = Command::new(&builder)
            .args(["play", "--output", "json", "--builds-dir", "builds", "--profile"])
            .arg(&profile)
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/dev/null")
            .env("LONGSHOT_CACHE", home.join("cache"))
            .env("HOS_HEADLESS", "1")
            .output()
            .unwrap();
        let events: Vec<Value> =
            String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let of = |kind: &str| events.iter().filter(|e| e["type"] == kind).cloned().collect::<Vec<_>>();
        let rebuild = of("play_plan").first().map(|e| e["rebuild"].clone());
        let notices = events.iter().filter(|e| e["code"] == "play_notice").count();
        (out.status.code(), rebuild, notices)
    };
    let as_built = (Some(0), Some(Value::Null), 0);
    built_from(&dump);
    assert_eq!(played(), as_built, "the dump there");
    // (its two folders moved away, as reported; then the dump's folder too)
    fs::remove_dir_all(dump.join("romfs")).unwrap();
    fs::remove_dir_all(dump.join("exefs")).unwrap();
    assert_eq!(played(), as_built, "its folders moved away");
    fs::remove_dir(&dump).unwrap();
    assert_eq!(played(), as_built, "the dump gone");
    // (read where it is: the game needs it)
    let note = build_core::game_layout::data(&build).join(build_core::game_layout::ROMFS_NOTE);
    fs::create_dir_all(note.parent().unwrap()).unwrap();
    fs::write(&note, dump.join("romfs").to_str().unwrap()).unwrap();
    assert_eq!(played().0, Some(121), "a dump read in place");
    fs::remove_file(&note).unwrap();
    built_from(&nup);
    assert_eq!(played(), as_built, "the .nup there");
    fs::remove_file(&nup).unwrap();
    assert_eq!(played().0, Some(121), "the .nup gone");
    fs::remove_dir_all(home).unwrap();
}
