use super::*;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = at(root, rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn every_source_the_recipes_name_is_there() {
    let root = repository();
    let scratch = Scratch::new().unwrap();
    // (the patches too, each found in the SDK's headers as many times as it says)
    let (jobs, inputs) = jobs(&root, &Set::ALL, &scratch.0).unwrap();
    for rel in &inputs {
        assert!(at(&root, rel).is_file(), "{rel}");
    }
    let outputs: BTreeSet<&str> = jobs.iter().map(|j| j.out.as_str()).collect();
    assert_eq!(outputs.len(), jobs.len(), "an output is made twice");
    for set in Set::ALL {
        assert!(jobs.iter().any(|j| j.set == set), "{} has no shader", set.name());
    }
    let patched = at(&scratch.0, "patched-gpu/frameinterpolation/ffx_frameinterpolation.h");
    assert_eq!(read_text(&patched).unwrap().matches("FfxBoolean LongshotHud(").count(), 1);
    // accumulate_fp16 overrides REPROJECT_USE_LANCZOS_TYPE=0 -> 2 without passing both -D flags, while pyramids stay FP32.
    let accum_fp16 = jobs.iter().find(|j| j.out == "gpu/vk/shaders/fsr3_accumulate_fp16_comp_spv.h").unwrap();
    let has_flag = |j: &Job, flag: &str| j.args.iter().any(|a| a == flag);
    assert!(has_flag(accum_fp16, "-DFFX_HALF=1"));
    assert!(has_flag(accum_fp16, "-DFFX_FSR3UPSCALER_OPTION_REPROJECT_USE_LANCZOS_TYPE=2"));
    assert!(!has_flag(accum_fp16, "-DFFX_FSR3UPSCALER_OPTION_REPROJECT_USE_LANCZOS_TYPE=0"));
    assert!(has_flag(accum_fp16, "-DFFX_FSR3UPSCALER_OPTION_REPROJECT_SAMPLERS_USE_DATA_HALF=1"));
    for pyr in [
        "gpu/vk/shaders/fsr3_luma_pyramid_comp_spv.h",
        "gpu/vk/shaders/fsr3_luma_pyramid_nowave_comp_spv.h",
        "gpu/vk/shaders/fsr3_shading_change_pyramid_comp_spv.h",
        "gpu/vk/shaders/fsr3_shading_change_pyramid_nowave_comp_spv.h",
    ] {
        let j = jobs.iter().find(|j| j.out == pyr).unwrap();
        assert!(!has_flag(j, "-DFFX_HALF=1"), "{pyr} must stay FP32 (empty SpdLoadH/SpdStoreH stubs)");
    }
    let patched_inputs = at(&scratch.0, "patched-gpu/fsr3upscaler/ffx_fsr3upscaler_prepare_inputs.h");
    assert_eq!(read_text(&patched_inputs).unwrap().matches("s_DepthTile[10][10]").count(), 1);
    let patched_react = at(&scratch.0, "patched-gpu/fsr3upscaler/ffx_fsr3upscaler_prepare_reactivity.h");
    assert_eq!(read_text(&patched_react).unwrap().matches("LONGSHOT_FSR3_NO_REACTIVE").count(), 2);
    let patched_up = at(&scratch.0, "patched-gpu/fsr3upscaler/ffx_fsr3upscaler_callbacks_glsl.h");
    assert_eq!(read_text(&patched_up).unwrap().matches("kSquareOutput").count(), 2);
    let has = |out: &str, flag: &str| jobs.iter().find(|j| j.out == out).unwrap().args.iter().any(|a| a == flag);
    assert!(has("gpu/vk/shaders/fsr3_prepare_inputs_lds_comp_spv.h", "-DLONGSHOT_FSR3_LDS_DEPTH=1"));
    assert!(!has("gpu/vk/shaders/fsr3_prepare_inputs_comp_spv.h", "-DLONGSHOT_FSR3_LDS_DEPTH=1"));
    assert!(has("gpu/vk/shaders/fsr3_prepare_reactivity_no_reactive_comp_spv.h", "-DLONGSHOT_FSR3_NO_REACTIVE=1"));
    assert!(!has("gpu/vk/shaders/fsr3_prepare_reactivity_comp_spv.h", "-DLONGSHOT_FSR3_NO_REACTIVE=1"));
}

#[test]
fn a_games_compiled_shader_is_used_with_no_glslang_and_missed_only_where_it_is_needed() {
    let s = Scratch::new().unwrap();
    write(&s.0, "gen/shaders/games/some/there.comp.spv", "code");
    for needed in [false, true] {
        assert_eq!(game_shader(&s.0, "some", "there.comp", needed).unwrap(), b"code");
    }
    assert_eq!(game_shader(&s.0, "some", "gone.comp", false).unwrap(), b"");
    assert!(game_shader(&s.0, "some", "gone.comp", true).unwrap_err().contains("gone.comp.spv"));
}

#[test]
fn a_patch_found_another_number_of_times_stops() {
    let s = Scratch::new().unwrap();
    write(&s.0, "sdk/a.h", "x = 0.5;\r\nx = 0.5;\n");
    let patch =
        |file: &str, count| Patch { file: file.into(), old: "x = 0.5;\n".into(), new: "x = t;\n".into(), count };
    let apply = |p: Patch| patch_headers(&s.0.join("sdk"), &s.0.join("out"), &[p]);
    let e = apply(patch("a.h", 1)).unwrap_err();
    assert!(e.contains("a.h: expected 1") && e.contains("found 2"), "{e}");
    assert!(apply(patch("b.h", 1)).unwrap_err().contains("b.h"));
    assert!(!s.0.join("out/a.h").exists());
    apply(patch("a.h", 2)).unwrap();
    assert_eq!(fs::read_to_string(s.0.join("out/a.h")).unwrap(), "x = t;\nx = t;\n");
    assert_eq!(fs::read_to_string(s.0.join("sdk/a.h")).unwrap(), "x = 0.5;\r\nx = 0.5;\n", "the SDK is left as it is");
}

#[test]
fn a_stamp_is_current_while_its_inputs_and_outputs_are() {
    let s = Scratch::new().unwrap();
    let root = &s.0;
    assert!(!current(root, "1"), "no STAMP");
    write(root, "in.comp", "a");
    let stamp = |digest: &str| format!("glslang 1\n{digest}  in.comp\nout  out.h\n");
    write(root, "gen/shaders/STAMP", &stamp(&sha256(&root.join("in.comp")).unwrap()));
    assert!(!current(root, "1"), "an output gone");
    write(root, "out.h", "whatever");
    assert!(current(root, "1"));
    assert!(!current(root, "2"), "made by another glslang");
    write(root, "in.comp", "b");
    assert!(!current(root, "1"), "an input changed");
    fs::remove_file(root.join("in.comp")).unwrap();
    assert!(!current(root, "1"), "an input gone");
}

#[test]
fn the_pinned_version_is_tools_locks_third_word() {
    let s = Scratch::new().unwrap();
    assert_eq!(pinned_version(&s.0), None);
    write(&s.0, "tools.lock", "# glslang\ntool headers v1 linux-x64 00 1\ntool glslang 16.6.0 windows-x64 00 1\n");
    assert_eq!(pinned_version(&s.0).as_deref(), Some("16.6.0"));
}

/// A tree with one builtin shader, and a stand-in glslang of `version` that writes the arguments it was given.
#[cfg(unix)]
fn made_up_tree(root: &Path, version: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let family = "passes = \"p\"\noptions = []\nvariants = []\n";
    write(
        root,
        RECIPES,
        &format!(
            "host = []\nbuiltin = [{{ name = \"a_comp\", source = \"a.comp\", target = \"vulkan1.3\", defines = [\"X=1\"] }}]\n\
             [fsr3]\npatches = []\n[fsr3.upscaler]\n{family}[fsr3.interpolation]\n{family}[fsr3.optical_flow]\n{family}"
        ),
    );
    write(root, CODE, "");
    write(root, "gpu/vk/shaders/a.comp", "void main() {}\n");
    write(root, "game/mods/m/effects/e.glsl", "e");
    write(root, "game/mods/m/dist/e.glsl", "not looked at");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 'Glslang Version: 11:{version}' && exit\n\
         out=\nfor a; do [ \"$last\" = -o ] && out=$a; last=$a; done\necho \"$last\" | sed 's,.*/,,' > \"$out\"\n"
    );
    let glslang = root.join("glslang");
    fs::write(&glslang, script).unwrap();
    fs::set_permissions(&glslang, fs::Permissions::from_mode(0o755)).unwrap();
    // (ask the made-up glslang now, before any test arms a write: a script written a moment ago can answer
    // `Text file busy` (os error 26) for its first exec on a busy PC, and a run that stops there never reaches the
    // write the test asked about. Bounded, and the answer it did get is said out loud.)
    let mut last = String::new();
    for _ in 0..25 {
        match version_line(&glslang) {
            Ok(line) => {
                assert!(line.starts_with("Glslang Version"), "the made-up glslang answered {line:?}");
                return glslang;
            }
            Err(why) => last = why,
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the made-up glslang never answered: {last}");
}

#[cfg(unix)]
#[test]
fn a_full_run_writes_the_outputs_and_the_stamp_once_and_removes_what_no_set_makes() {
    let s = Scratch::new().unwrap();
    let root = &s.0;
    let glslang = made_up_tree(root, "9.9.9");
    write(root, "gpu/vk/shaders/old_spv.h", "x");
    write(root, "gen/shaders/mods/gone/e.glsl.spv", "x");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(2));
    let digest = sha256(&at(root, "gpu/vk/shaders/a.comp")).unwrap();
    assert_eq!(
        fs::read_to_string(at(root, "gpu/vk/shaders/a_comp_spv.h")).unwrap(),
        format!(
            "// a.comp sha256 {digest} (gen-shaders builtin: glslangValidator -V --target-env vulkan1.3 -DX=1 --vn \
             A_COMP_SPV)\na.comp\n"
        )
    );
    assert_eq!(fs::read_to_string(at(root, "gen/shaders/mods/m/effects/e.glsl.spv")).unwrap(), "e.glsl\n");
    let stamp = fs::read_to_string(at(root, "gen/shaders/STAMP")).unwrap();
    assert!(stamp.starts_with("glslang Glslang Version: 11:9.9.9\n"), "{stamp}");
    assert!(stamp.contains(&format!("{digest}  gpu/vk/shaders/a.comp\n")) && stamp.contains(RECIPES), "{stamp}");
    assert!(
        stamp.ends_with("out  gen/shaders/mods/m/effects/e.glsl.spv\nout  gpu/vk/shaders/a_comp_spv.h\n"),
        "{stamp}"
    );
    assert!(!at(root, "gpu/vk/shaders/old_spv.h").exists() && !at(root, "gen/shaders/mods/gone/e.glsl.spv").exists());
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(0), "current");
    write(root, "gpu/vk/shaders/a.comp", "void main() { }\n");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(2), "an input changed");
    assert_eq!(check(root, &glslang, &Set::ALL, None), Ok(2));
}

#[cfg(unix)]
#[test]
fn only_a_glslang_of_the_pinned_version_is_taken() {
    let s = Scratch::new().unwrap();
    let root = &s.0;
    let glslang = made_up_tree(root, "9.9.9");
    let nothing = |_: &str| None;
    let named = Some(glslang.clone().into_os_string());
    write(root, "tools.lock", "tool glslang 9.9.9 linux-x64 00 1\n");
    assert_eq!(pinned_of(root, named.clone(), nothing), Some(glslang.clone()));
    assert_eq!(pinned_of(root, None, |n| (n == "glslang").then(|| glslang.clone())), Some(glslang.clone()));
    assert_eq!(pinned_of(root, None, nothing), None);
    let tree = at(root, "toolchain/glslang/bin/glslang");
    fs::create_dir_all(tree.parent().unwrap()).unwrap();
    fs::copy(&glslang, &tree).unwrap();
    assert_eq!(pinned_of(root, None, nothing), Some(tree));
    assert_eq!(pinned_of(root, Some("none".into()), |_| Some(glslang.clone())), None);
    write(root, "tools.lock", "tool glslang 9.9.8 linux-x64 00 1\n");
    assert_eq!(pinned_of(root, named, |_| Some(glslang.clone())), None);
}

#[cfg(unix)]
#[test]
fn a_new_input_file_in_a_folder_the_compile_globs_makes_the_stamp_stale() {
    let s = Scratch::new().unwrap();
    let root = &s.0;
    let glslang = made_up_tree(root, "9.9.9");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(2));
    write(root, "game/mods/m/effects/new.glsl", "n");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(3), "a new mod effect is compiled");
    assert_eq!(fs::read_to_string(at(root, "gen/shaders/mods/m/effects/new.glsl.spv")).unwrap(), "new.glsl\n");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(0), "current again");
    write(root, "gpu/vk/host_shaders/inc.glsl", "i");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(3), "a new host include is an input");
    write(root, "third_party/fidelityfx-sdk/include/FidelityFX/gpu/new.h", "h");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(3), "a new FidelityFX header is an input");
    assert_eq!(make(root, &glslang, &Set::ALL), Ok(0), "current again");
}

// ---- a tree that will not hold its shaders ----

/// A folder this PC will not take a new folder in, whoever runs the tests, root included: no rights are asked for and
/// nothing is kept. `None` where there is no such folder to ask with, which the tests below say they skipped. The
/// answer the probe got comes back too, so a test can check the wording against the same PC's own words.
#[cfg(unix)]
fn refusing(under_test: &str) -> Option<(PathBuf, String)> {
    for name in ["/sys/devices", "/sys/kernel"] {
        let dir = Path::new(name);
        // (a probe of its own per test per run: two tests, or two runs, on one folder could otherwise take each
        // other's left-overs)
        let probe = dir.join(format!("longshot-gen-probe-{under_test}-{}", std::process::id()));
        match fs::create_dir(&probe) {
            Ok(()) => {
                let _ = fs::remove_dir(&probe);
            }
            // (asked directly, not through the code under test: a blocker that is not a refusal is no blocker)
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
                ) =>
            {
                return Some((dir.to_path_buf(), e.to_string()));
            }
            Err(_) => {}
        }
    }
    None
}

/// A test whose blocker this PC does not have, said out loud with the reason this fixture hit. Nextest hides a passing
/// test's output and a skip is a pass, so `.config/nextest.toml` prints it for the two tests that can skip. A skip is
/// not a pass.
#[cfg(unix)]
fn skipped(test: &str, why: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr(), "SKIPPED {test}: {why}");
}

/// Put `folder` out of this user's reach and put it back whatever the test does after, including a panic. Root ignores
/// the bits, which is why the tests that use it ask the folder after sealing it and say when they skipped.
#[cfg(unix)]
struct Sealed {
    folder: PathBuf,
    was: fs::Permissions,
}

#[cfg(unix)]
impl Sealed {
    fn new(folder: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let was = fs::metadata(folder).unwrap().permissions();
        fs::set_permissions(folder, fs::Permissions::from_mode(0o555)).unwrap();
        Self { folder: folder.to_path_buf(), was }
    }
}

#[cfg(unix)]
impl Drop for Sealed {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.folder, self.was.clone());
    }
}

/// A tree that refuses the first folder of its shaders: refused by name, with what that PC answered, and nothing
/// written in it. A read-only file system and a folder that is not yours both read this way, and either wording is the
/// right one to get, so the test compares against the words the same probe got a moment before.
#[cfg(unix)]
#[test]
fn a_tree_that_refuses_a_write_is_refused_by_name() {
    let Some((tree, answered)) = refusing("by_name") else {
        return skipped(
            "a_tree_that_refuses_a_write_is_refused_by_name",
            "this PC has no folder that refuses a new folder",
        );
    };
    let s = Scratch::new().unwrap();
    let glslang = made_up_tree(&s.0, "9.9.9");
    let e = make(&tree, &glslang, &Set::ALL).unwrap_err();
    assert_eq!(e.refused(), Some(tree.join("gen").as_path()), "the folder it asked for: {e}");
    let said = e.to_string();
    assert!(said.contains(&tree.to_string_lossy().to_string()), "the tree is named: {said}");
    assert!(said.contains(&answered), "and what that PC answered ({answered}): {said}");
    assert!(!tree.join("gen").exists(), "nothing was written in the tree");
    assert!(!said.contains("mise run shaders"), "the remedies are the caller's words, not the error's: {said}");
}

/// A `gen` folder out of this user's reach (the read-only file system's twin, for whoever runs unprivileged): refused
/// at the lock file inside it. Root ignores permission bits, so this one asks the folder first and says when it
/// skipped; `every_write_into_the_tree_is_refused_by_name` covers the same place for every runner.
#[cfg(unix)]
#[test]
fn a_sealed_gen_folder_is_refused_at_its_lock_file() {
    let s = Scratch::new().unwrap();
    let root = s.0.join("tree");
    let glslang = made_up_tree(&root, "9.9.9");
    let shaders = at(&root, "gen");
    fs::create_dir_all(&shaders).unwrap();
    let _back = Sealed::new(&shaders);
    // (the seal asked directly, and only after it went on: a probe before the seal always gets in, and the test would
    // then report a skip it never had to earn. Only the two answers this change reads as a tree that will not hold its
    // writes say that the seal took; any other answer is this PC, not the code under test.)
    let probe = shaders.join("seal-probe");
    match fs::File::create_new(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            return skipped(
                "a_sealed_gen_folder_is_refused_at_its_lock_file",
                "this user is not bound by the permission bits, so the seal did not hold",
            );
        }
        Err(e) if matches!(e.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem) => {
        }
        Err(e) => {
            return skipped("a_sealed_gen_folder_is_refused_at_its_lock_file", &format!("the seal probe answered {e}"));
        }
    }
    let e = make(&root, &glslang, &Set::ALL).unwrap_err();
    assert_eq!(e.refused(), Some(at(&root, "gen/shaders.lock")).as_deref(), "the lock it could not make: {e}");
    let lock = at(&root, "gen/shaders.lock");
    assert!(e.to_string().starts_with(&format!("{}", lock.display())), "the lock is named first: {e}");
    assert!(!lock.exists(), "no lock was left behind");
}

/// Every place [`make`] writes into the tree, each refusing on its own: the refusal names that exact place, and the
/// run stopped before writing there. Injected rather than sealed, so this runs as root and anywhere else: no PC has
/// five folders it cannot write, and a test that needed one would spend its life skipped.
#[cfg(unix)]
#[test]
fn every_write_into_the_tree_is_refused_by_name() {
    let s = Scratch::new().unwrap();
    let root = s.0.join("tree");
    let glslang = made_up_tree(&root, "9.9.9");
    for (what, rel) in [
        ("mkdir", "gen"),
        ("create", "gen/shaders.lock"),
        ("put", "gen/shaders/mods/m/effects/e.glsl.spv"),
        ("remove", "gpu/vk/shaders/old_spv.h"),
        ("stamp", "gen/shaders/STAMP"),
    ] {
        // (the same tree each time: one folder gone, one stale output to remove, and nothing already current)
        let _ = fs::remove_dir_all(at(&root, "gen"));
        write(&root, "gpu/vk/shaders/old_spv.h", "x");
        let p = at(&root, rel);
        let folder = p.parent().unwrap_or(&p).to_path_buf();
        if rel != "gen" {
            fs::create_dir_all(&folder).unwrap();
        }
        arm(&p, what);
        let e = make(&root, &glslang, &Set::ALL).unwrap_err();
        assert_eq!(arm_left(), None, "{what}: the run never reached the write it was asked to refuse: {e}");
        assert_eq!(e.refused(), Some(p.as_path()), "{what}: the place that refused: {e}");
        assert!(e.to_string().contains(rel), "{what}: the message names it: {e}");
    }
    let _ = fs::remove_dir_all(at(&root, "gen"));
}

/// A lock the PC will not grant is not a write it refused: it keeps the words this crate has always used, and the
/// caller keeps its "does not compile" advice, which is right for a shader whose lock someone else holds.
#[cfg(unix)]
#[test]
fn a_lock_the_pc_will_not_grant_is_not_a_refused_write() {
    let s = Scratch::new().unwrap();
    let root = s.0.join("tree");
    let glslang = made_up_tree(&root, "9.9.9");
    let lock = at(&root, "gen/shaders.lock");
    fs::create_dir_all(at(&root, "gen")).unwrap();
    fs::write(&lock, "").unwrap();
    arm(&lock, "lock");
    let e = make(&root, &glslang, &Set::ALL).unwrap_err();
    assert_eq!(arm_left(), None, "the run never asked for the lock: {e}");
    assert_eq!(e.refused(), None, "a lock answer is not the tree refusing: {e}");
    assert!(matches!(e, Error::Other(_)), "said as it always was: {e}");
    assert!(e.to_string().contains("gen/shaders.lock"), "the lock is still named: {e}");
}

/// Which answers mean the tree cannot hold its shaders, and which stay exactly as they were said. Both refusals are
/// asked by kind (the PC's own codes, as [`std::io::ErrorKind`] reads them), and a full disk, a missing folder and a
/// path that runs through a file are not refusals.
#[test]
fn only_a_refusal_reads_as_the_tree_refusing() {
    let p = Path::new("/tree/gen");
    for kind in [std::io::ErrorKind::PermissionDenied, std::io::ErrorKind::ReadOnlyFilesystem] {
        let why = std::io::Error::from(kind).to_string();
        let e = refused(p, p, std::io::Error::from(kind));
        assert_eq!(e.refused(), Some(p), "{kind:?} is the tree refusing");
        assert_eq!(e.to_string(), format!("{}: {why}", p.display()), "the folder and the PC's answer");
    }
    for (what, not) in [
        ("a full disk", std::io::ErrorKind::StorageFull),
        ("a folder that is not there", std::io::ErrorKind::NotFound),
        ("a path that runs through a file", std::io::ErrorKind::NotADirectory),
    ] {
        let e = refused(p, p, std::io::Error::from(not));
        assert_eq!(e.refused(), None, "{what} is not the tree refusing: {e}");
        assert_eq!(
            e,
            Error::Other(format!("/tree/gen: {}", std::io::Error::from(not))),
            "{what} is said as it always was"
        );
    }
}

/// A fault at `gen` itself keeps the words it had before: the run names the lock, which is what the folder was being
/// made for. Only a refusal names the folder. The expected sentence is written out here, not taken from the code, so a
/// change to the wording has to be made twice to pass.
#[test]
fn an_ordinary_fault_at_the_shaders_folder_is_still_said_as_it_was() {
    let (shaders, lock) = (Path::new("/tree/gen"), Path::new("/tree/gen/shaders.lock"));
    let enospc = || std::io::Error::from_raw_os_error(28);
    let e = refused(shaders, lock, enospc());
    assert_eq!(e.refused(), None, "a full disk is not the tree refusing");
    assert_eq!(
        e.to_string(),
        format!("/tree/gen/shaders.lock: {}", enospc()),
        "the lock is named, as it always was: {e}"
    );
}

/// The PC's own codes, where they exist: the read-only file system's and the two permission answers are refusals, and
/// the full disk's is not.
#[cfg(unix)]
#[test]
fn the_pc_codes_that_mean_a_tree_cannot_hold_its_shaders() {
    let p = Path::new("/tree/gen");
    for code in [1, 13, 30] {
        assert_eq!(refused(p, p, std::io::Error::from_raw_os_error(code)).refused(), Some(p), "code {code}");
    }
    for code in [28, 2, 20] {
        assert_eq!(refused(p, p, std::io::Error::from_raw_os_error(code)).refused(), None, "code {code}");
    }
}

/// A run's own temporary folder refusing is that folder's news: said as it always was, with no word about the tree or
/// what to do about it. It never reaches [`Error::Refused`], because `patch_headers` answers with a plain message.
#[test]
fn a_refused_temporary_folder_does_not_blame_the_tree() {
    let s = Scratch::new().unwrap();
    write(&s.0, "sdk/a.h", "x\n");
    let dst = s.0.join("out");
    fs::create_dir_all(&dst).unwrap();
    arm(&dst.join("a.h"), "patch");
    let e: String = patch_headers(&s.0.join("sdk"), &dst, &[]).unwrap_err();
    assert_eq!(arm_left(), None, "the write was never asked to refuse");
    assert!(e.starts_with(&dst.to_string_lossy().to_string()), "the temporary folder is named: {e}");
    assert!(!e.contains("writable") && !e.contains("mise run shaders"), "no advice about the tree: {e}");
}

/// A fault that is not a refusal at the shaders folder is still said the way it always was, this time end to end
/// through `make`: a file where the folder belongs, and the run names the lock it was making for rather than the
/// folder. Unix only because the made-up `glslang` is a shell script; the same claim at the classifier itself, with no
/// fixture behind it, runs on every platform in `an_ordinary_fault_at_the_shaders_folder_is_still_said_as_it_was`.
#[cfg(unix)]
#[test]
fn an_ordinary_fault_at_the_shaders_folder_names_the_lock_as_it_always_did() {
    let s = Scratch::new().unwrap();
    let root = s.0.join("tree");
    let glslang = made_up_tree(&root, "9.9.9");
    fs::write(at(&root, "gen"), "not a folder\n").unwrap();
    let e = make(&root, &glslang, &Set::ALL).unwrap_err();
    assert_eq!(e.refused(), None, "a file in the way is not the tree refusing: {e}");
    assert!(e.to_string().contains("gen/shaders.lock"), "the lock is named, as it always was: {e}");
}
