//! A build: the stages in order, each with its cache, and the game folder put together.
//!
//! 1. **Before anything is read**: the work folder held (one build at a time), the game folder apart from the
//!    builder's own folders and writable, the disks' warnings (a hard drive, little room).
//! 2. **Read**: the exefs, the mods' ExeFS patches, the image. The romfs's index starts as soon as the exefs is read,
//!    on a thread of its own, and is written while the lift and the compile run (it reads the .nup; they compute).
//! 3. **Lift**: gen/, unchanged units kept by their keys (lift::whole).
//! 4. **Compile**: every object by its key from the store, the rest compiled (build_compile).
//! 5. **Finish**: the new files swapped in, the assets, the folder's own files, its record for `update`; the times.
//! 6. **Shaders**: the built game prepares them (never a failed build).

use crate::folder::{self, Record};
use crate::layout::{self, Stores, Work};
use crate::options::{BuildOptions, CompileShaders, GameSource, Upscaler};
use crate::stages::{self, LiftAsk, Stages};
use crate::times::{self, BuildTime};
use crate::tools::ToolVars;
use crate::{env, runtimes, shaders};
use build_base::{Error, IoContext, Result, fsx};
use build_compile::{Failure, Outcome, Stopped};
use build_core::report::{Event, Format, Reporter, Stage};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Where a build reads and writes, worked out before it starts (the log goes into its work folder).
#[derive(Clone, Debug)]
pub struct Places {
    /// The builder's tree.
    pub root: PathBuf,
    /// The game folder, absolute.
    pub out: PathBuf,
    /// The work folder.
    pub work: Work,
    /// The stores.
    pub stores: Stores,
    /// The builder's cache, pruned at the build's end (crate::storage).
    pub cache: PathBuf,
    /// Workers.
    pub jobs: usize,
}

impl Places {
    /// The places of a build of `o`.
    pub fn of(o: &BuildOptions) -> Result<Places> {
        Self::resolve(o, |_, _| {})
    }

    /// Determine the work folder and worker count before unpacking the tools.
    pub fn resolve(o: &BuildOptions, before_tools: impl FnOnce(&Work, usize)) -> Result<Places> {
        let out = layout::game_folder(&o.out);
        let cache = layout::cache_root(crate::env_os);
        let work = o.work.clone().unwrap_or_else(|| layout::default_work(&cache, &out));
        let work = Work::at(std::path::absolute(&work).unwrap_or(work));
        let stores = Stores { root: layout::store_root(o.store.as_deref(), &cache, env) };
        let jobs = build_core::jobs::chosen(o.jobs, env("LONGSHOT_JOBS").as_deref())?;
        before_tools(&work, jobs);
        let root = layout::tree_root(o.root.as_deref(), env)?;
        Ok(Places { root, out, work, stores, cache, jobs })
    }
}

/// A finished build.
#[derive(Clone, Debug)]
pub struct Built {
    /// The game folder.
    pub folder: PathBuf,
    /// The game's executable in it.
    pub exe: PathBuf,
    /// The build's seconds, the compile's, and the last build's in this work folder.
    pub seconds: (f64, f64, Option<f64>),
}

const GB: u64 = 1 << 30;

/// The disks' warnings: a hard drive (an SSD builds much faster), and less room than a build of this kind writes. A
/// warning, not a stop: the player may have no other drive, and the estimate is only one.
fn disk_warnings(st: &Stages, p: &Places, r: &Reporter) {
    let (out, work) = (&p.out, &p.work.dir);
    if let Some(f) = [out, work].into_iter().find(|f| st.game.disk(f).spinning == Some(true)) {
        r.warn(
            "slow_disk",
            format!(
                "{} is on a hard drive. An SSD builds the game much faster: build there if you can. The build goes \
                 ahead on this drive.",
                f.display()
            ),
        );
    }
    // (a first build writes the objects and the executable, ~2 GB, and with LONGSHOT_KEEP_IR=1 the lift's texts, ~6 GB;
    // a rebuild writes what changed; the game folder takes the game, ~0.6 GB, and the romfs's index, 16 MB)
    let first = !p.work.gen_dir.join("units.txt").is_file();
    let texts = if env("LONGSHOT_KEEP_IR").as_deref() == Some("1") { 6 * GB } else { 0 };
    for (dir, need) in [(work, if first { 3 * GB + texts } else { 2 * GB }), (out, GB)] {
        if let Some(free) = st.game.disk(dir).free.filter(|&f| f < need) {
            r.warn(
                "low_disk_space",
                format!(
                    "{} has {:.1} GB free, and this build may write about {} GB there. Free some space if the build \
                     stops on a full drive.",
                    dir.display(),
                    free as f64 / GB as f64,
                    need / GB
                ),
            );
        }
    }
}

/// The language of this build, which it puts in the settings when they hold none: an update keeps the folder's leftover
/// language.txt's (the player may have changed it there); else the one asked for; else the folder's; else the system's;
/// else English (US).
fn language(o: &BuildOptions, out: &Path) -> Result<&'static str> {
    // (a rebuild keeps the folder's language unless one is named: the profile's)
    let kept = folder::folder_language(out);
    if o.update
        && o.language.is_none()
        && let Some(k) = kept
    {
        return Ok(k);
    }
    match &o.language {
        Some(l) => crate::options::language_code(l),
        None => Ok(kept.or_else(|| crate::options::system_language(env)).unwrap_or("en-US")),
    }
}

/// The compile's options for a player's build: the builder's own tools (crate::tools); `ngx`: the DLSS SDK the
/// runtimes' step put together (crate::runtimes), else `LONGSHOT_NGX_SDK`'s.
pub fn compile_options(p: &Places, upscalers: &[Upscaler], ngx: Option<&Path>) -> Result<build_compile::Options> {
    let mut c = build_compile::Options::new(&p.root, &p.work.dir);
    c.settings = ToolVars::of_tree(&p.root).settings();
    if let Some(sdk) = ngx {
        c.settings.ngx_sdk = Some(sdk.to_path_buf());
    }
    c.gen_dir = p.work.gen_dir.clone();
    c.build_dir = p.work.build.clone();
    c.mode = build_compile::Mode::Game;
    c.jobs = Some(p.jobs);
    c.store = Some(p.stores.compile());
    // (the game's Rust the program carries, when the tree is the one it carries: no cargo in a player's build)
    c.carried_rust = crate::sources::carried_rust(&p.root);
    // (a player's build: no console window, the shaders prepared before the title)
    c.settings.release = true;
    c.settings.fsr = upscalers.contains(&Upscaler::Fsr4);
    asked_sdks(&mut c.settings, upscalers)?;
    Ok(c)
}

/// The NVIDIA SDKs the compile takes: DLSS's, which a build with DLSS must have, and a developer's Streamline SDK
/// (`LONGSHOT_SL_SDK`, DLSS Frame Generation through Streamline) beside it; neither for a build without DLSS.
fn asked_sdks(s: &mut build_compile::Settings, upscalers: &[Upscaler]) -> Result<()> {
    if upscalers.contains(&Upscaler::Dlss) {
        if s.ngx_sdk.is_none() {
            return Err(Error::player(
                "dlss_sdk_missing",
                "NVIDIA DLSS needs NVIDIA's DLSS SDK: download it under NVIDIA's license and name its folder in \
                 LONGSHOT_NGX_SDK, or build without --upscaler dlss.",
            ));
        }
    } else {
        // (a DLSS or Streamline SDK the PC has set is not taken for a build that did not ask for DLSS)
        s.ngx_sdk = None;
        s.sl_sdk = None;
    }
    Ok(())
}

/// The places of a one-stage command (`longshot-builder image | lift | compile`, `longshot-packager compile`): the tree
/// (`root`, else `LONGSHOT_ROOT`, else the carried one), the work folder `work` with its output (`out`, else its
/// `folder`), the stores and the jobs.
pub fn stage_places(
    root: Option<&Path>,
    work: Option<&Path>,
    out: Option<&Path>,
    store: Option<&Path>,
    jobs: Option<usize>,
) -> Result<Places> {
    let root = layout::tree_root(root, env)?;
    let cache = layout::cache_root(crate::env_os);
    let work = work.map(Path::to_path_buf).unwrap_or_default();
    let work = Work::at(std::path::absolute(&work).unwrap_or(work));
    let stores = Stores { root: layout::store_root(store, &cache, env) };
    let jobs = build_core::jobs::chosen(jobs, env("LONGSHOT_JOBS").as_deref())?;
    let out = out.map_or_else(|| work.dir.join("folder"), Path::to_path_buf);
    Ok(Places { root, out, work, stores, cache, jobs })
}

/// What a link's failure says when its objects are what failed: a symbol no object has, or one two objects have (an
/// object of another version, a lifted file another lift left), or an object the linker can't read (damaged, of another format). Any other
/// failure (the linker killed, out of memory, a full disk, a file another program held) says nothing of the objects.
pub fn objects_at_fault(said: &str) -> bool {
    const SAYS: [&str; 15] = [
        "undefined symbol",
        "duplicate symbol",
        "multiple definition",
        "undefined reference",
        "unresolved external",
        "unknown file type",
        "file format not recognized",
        "not an object",
        "invalid object",
        "is not a coff file",
        "truncated",
        "malformed",
        "corrupt",
        "file is too short",
        "invalid data",
    ];
    let said = said.to_ascii_lowercase();
    SAYS.iter().any(|s| said.contains(s))
}

/// What a failed compile leaves for the next build, so it does not fail the same way at every try: the renderer's
/// objects go when its link failed (a cached one may be what failed); a unit of the lift that did not compile is lifted
/// again; when the game did not link for its objects' sake ([`objects_at_fault`]), the lift's key and the game's
/// objects go (an object of another version, a lifted file another lift left), and for any other reason (the linker
/// killed, a full disk) they stay and the next build links again. The link's ThinLTO cache goes either way: lld takes
/// a damaged entry as it is, and what it then says is not always about the entry. A tree source that did not compile
/// keeps everything: a typo in host/ costs no lift.
fn after_failure(f: &Failure, p: &Places, r: &Reporter) {
    let store = build_compile::store::Store::open(&p.stores.compile());
    let obj = p.work.build.join("obj");
    let key = p.work.gen_dir.join(lift::whole::KEY_FILE);
    if f.stopped == Stopped::GameLink {
        let _ = fsx::remove_tree(&p.work.dir.join(build_compile::LTO_CACHE));
    }
    match f.stopped {
        Stopped::RendererLink => {
            store.forget(&f.objects);
            for e in std::fs::read_dir(&obj).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().starts_with("vk_") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
            r.log("the renderer did not link: the next build keeps the lift and the game's objects, and compiles the renderer again");
        }
        Stopped::Compile => {
            let lifted: Vec<&str> = f.units.iter().filter(|u| u.from_lift).map(|u| u.name.as_str()).collect();
            if lifted.is_empty() {
                r.log(
                    "the build failed in the tree's sources: the next build keeps the lift and compiles what is left",
                );
                return;
            }
            let _ = std::fs::remove_file(&key);
            for name in &lifted {
                let _ = std::fs::remove_file(p.work.gen_dir.join(name));
            }
            r.log(format!("the lift's {} did not compile: the next build lifts them again", lifted.join(", ")));
        }
        Stopped::GameLink if !objects_at_fault(&f.text) => {
            r.log("the game did not link, not for its objects' sake: the next build keeps the lift and the objects, and links again");
        }
        Stopped::GameLink => {
            store.forget(&f.objects);
            let _ = fsx::remove_tree(&obj);
            let _ = std::fs::remove_file(&key);
            r.log("the game did not link: the next build lifts again and compiles the game's objects again");
        }
    }
}

/// How many damaged files the log names, one a line.
const DAMAGED_NAMED: usize = 200;

/// Why a compile or a link failed when it is this PC's copy of what the builder carries: files of the unpacked tree and
/// tools that are no longer what was unpacked ([`crate::sources::damaged`]), which fail every build after, as a start
/// reads their folder's note alone. The next build unpacks them again. `None`: all are whole, or the tree is not the one
/// this program unpacked for itself (a checkout; one named with `--root`, whose files a developer may have changed).
fn damaged_tools(p: &Places, r: &Reporter) -> Option<Error> {
    use crate::sources;
    if sources::carried_tree() != Some(p.root.as_path()) {
        return None;
    }
    let (pack, t) = (sources::embedded(), Instant::now());
    let damaged = match sources::damaged(pack, &p.root) {
        Ok(damaged) => damaged,
        Err(e) => {
            r.log(format!("the unpacked sources and tools could not be checked: {e}"));
            return None;
        }
    };
    let secs = t.elapsed().as_secs_f64();
    let Some(first) = damaged.first() else {
        r.log(format!("the unpacked sources and tools are whole (checked in {secs:.1} s)"));
        return None;
    };
    r.log(format!("damaged since they were unpacked: {} file(s) (checked in {secs:.1} s)", damaged.len()));
    for d in damaged.iter().take(DAMAGED_NAMED) {
        r.log(format!("  {}: {}", d.path, d.why));
    }
    let next = match sources::unpack_again(pack, &p.root, &p.cache, &damaged) {
        Ok(()) => "Build again: they are unpacked again first.".to_string(),
        Err(e) => {
            r.log(format!("the damaged folders could not be marked: {e}"));
            format!("Delete the folders sources and tools in {}, then build again.", p.cache.display())
        }
    };
    Some(Error::player(
        "tools_damaged",
        format!(
            "What Longshot builds the game with was damaged on this PC after it was unpacked: {} file(s), {} first ({}). \
             {next} If this comes back, see whether an antivirus blocks them, check the drive for errors and test the \
             memory.",
            damaged.len(),
            first.path,
            first.why
        ),
    ))
}

/// The finish's assets, each with what it is and how its making came out (optional in the game: a failure is a
/// warning at the finish).
fn make_assets(
    st: &Stages,
    at: &stages::AssetPlaces<'_>,
    windows: bool,
    r: &Reporter,
) -> Vec<(&'static str, Result<()>)> {
    let mut made = vec![
        ("the texts reworded for a PC", st.assets.texts(at, r)),
        ("the other controllers' button prompts", st.assets.prompts(at, r)),
        ("the shader list", st.assets.shader_list(at, r)),
        ("the shipped pipeline lists", st.assets.pipelines(at, r)),
    ];
    if !windows {
        made.push(("the window's icon", st.assets.window_icon(at, r)));
    }
    made
}

/// A macOS game's runtime libraries beside it, and under the loader each packaged driver's ICD manifest (the build
/// writes one only for a driver it packaged, and the loader finds the driver through it: host/posix/darwin_vulkan.c).
/// Builder-owned: one an earlier build installed and this one did not make goes from the game folder.
const MACOS_BESIDE: &[&str] = &[
    "libSDL2-2.0.0.dylib",
    "libMoltenVK.dylib",
    "libSDL3.0.dylib",
    "libvulkan.1.dylib",
    "libvulkan_kosmickrisp.dylib",
    "vulkan_moltenvk_icd.json",
    "vulkan_kosmickrisp_icd.json",
];

/// The game folder's new files from the build: (source, destination), and the game's executable's place.
fn finished_files(
    p: &Places,
    built: &build_compile::Built,
    windows: bool,
) -> Result<(Vec<(PathBuf, PathBuf)>, PathBuf)> {
    let build = &p.work.build;
    // (the game is the folder's own exe, its libraries beside it)
    let game_dir = p.out.clone();
    let exe_name = build_core::game_layout::program_name(windows);
    let mut files = Vec::new();
    let exe = built.game.clone().ok_or_else(|| Error::format("the compile", "no game linked"))?;
    files.push((exe, game_dir.join(exe_name)));
    // (RX_GAME_MODULE: the lifted game apart, beside the runtime, which looks for it there)
    if let Some(m) = &built.game_module {
        files.push((m.clone(), game_dir.join(m.file_name().unwrap_or_default())));
    }
    if let Some(vk) = &built.renderer {
        files.push((vk.clone(), game_dir.join(vk.file_name().unwrap_or_default())));
    }
    if let Some(d3d12) = &built.d3d12 {
        files.push((d3d12.clone(), game_dir.join(build_compile::D3D12_MODULE)));
        // (Mesa's compiler beside it, crate::runtimes: its licences)
        let part = "mesa-spirv-to-dxil";
        for file in ["LICENSE", "PROVENANCE.md"] {
            files.push((
                p.root.join("third_party").join(part).join(file),
                p.out.join("data/licenses").join(part).join(file),
            ));
        }
    }
    // (SDL2.dll is sdl2-compat: it loads SDL3.dll from beside the exe, else no controller works. DLSS 5's forwarder
    // beside the renderer, which loads it from its own folder: a Windows build with NVIDIA's NGX SDK makes it. The DLSS
    // plugin likewise, on Windows and Linux: every build with that SDK makes it. The
    // OpenXR loader, the headset's, on Windows and Linux alone: the compile put tools.lock's beside the game)
    let macos = cfg!(target_os = "macos") && !windows;
    let beside: &[&str] = if windows {
        &[
            "SDL2.dll",
            "SDL3.dll",
            build_compile::NR_FORWARDER,
            build_compile::dlss_plugin_name(true),
            build_compile::XEFG_PLUGIN,
            build_compile::OPENXR_LOADER_DLL,
        ]
    } else if macos {
        MACOS_BESIDE
    } else {
        &["libSDL2-2.0.so.0", build_compile::dlss_plugin_name(false), build_compile::OPENXR_LOADER_SO]
    };
    let mut names: Vec<String> = beside.iter().map(|s| s.to_string()).collect();
    if windows {
        // (a shared FFmpeg's DLLs, which the compile put beside the game)
        for e in std::fs::read_dir(build).at(build)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(".dll") && (n.starts_with("av") || n.starts_with("sw")) {
                names.push(n);
            }
        }
    }
    for n in names {
        let src = build.join(&n);
        if src.is_file() {
            files.push((src, game_dir.join(&n)));
        }
    }
    files.push((p.work.image.join("image.bin"), p.out.join("data/image.bin")));
    // (a game with no package alone has one)
    let lacks = p.work.image.join(crate::lacks::FILE);
    if lacks.is_file() {
        files.push((lacks, p.out.join(crate::lacks::FILE)));
    }
    // (shaderc's: linked into the game's Rust, for the mods' screen effects)
    let shaderc = ["LICENSE.shaderc", "LICENSE.glslang", "LICENSE.spirv-tools", "LICENSE.spirv-headers"];
    // (RenHDrum's: linked into the game's Rust, host/rumble_renhdrum.c. OpenXR's: its headers compiled into every
    // renderer, and on Windows and Linux the loader beside the game, with the JsonCpp it includes. The fonts' too:
    // game/crates/ui compiles them into the game, and clause 2 of their licence asks its text with every bundled
    // copy (their parts sit under third_party/fonts/; their notices land like every other part's))
    for (part, dest, licences) in [
        ("reshade_fx", "reshade_fx", &["LICENSE.md"][..]),
        ("stb_image", "stb_image", &["LICENSE"][..]),
        ("shaderc", "shaderc", &shaderc[..]),
        ("renhdrum", "renhdrum", &["LICENSE-MIT", "LICENSE-APACHE", "NOTICE"][..]),
        ("openxr", "openxr", &["Apache-2.0.txt", "src/external/jsoncpp/LICENSE"][..]),
        ("fonts/atkinson-hyperlegible-next", "atkinson-hyperlegible-next", &["OFL.txt"][..]),
        ("fonts/libertinus", "libertinus", &["OFL.txt"][..]),
        ("noto-color-emoji", "noto-color-emoji", &["OFL.txt"][..]),
    ] {
        for name in licences.iter().copied().chain(["PROVENANCE.md"]) {
            let src = p.root.join("third_party").join(part).join(name);
            if src.is_file() {
                files.push((src, p.out.join("data/licenses").join(dest).join(name)));
            }
        }
    }
    // (the Rust crates' notices, of the game's Rust and of the builder: a release's builder carries them, made by
    // scripts/rust_notices.py; a developer's builder none, said in the log by the finish)
    let crates = p.root.join(crate::sources::RUST_NOTICES);
    if crates.is_file() {
        files.push((crates, p.out.join("data/licenses/rust-crates.txt")));
    }
    let display_font = p.root.join("builder/crates/ui/fonts");
    for name in ["LongshotDisplay-OFL.txt", "LongshotDisplay-SOURCE.md"] {
        files.push((display_font.join(name), p.out.join("data/licenses/longshot-display").join(name)));
    }
    Ok((files, game_dir.join(exe_name)))
}

/// What an earlier build installed in the game folder `out` that would still count there, of the files a build does not
/// always make: those that are not among this one's `files`.
fn left_over(out: &Path, files: &[(PathBuf, PathBuf)], windows: bool) -> Vec<PathBuf> {
    folder::installed(out)
        .into_iter()
        .filter(|rel| {
            let rel = rel.strip_prefix("data/").unwrap_or(rel);
            let made = crate::assets::MADE.iter().any(|m| rel == *m || rel.starts_with(&format!("{m}/")));
            // (an older build's system mods: embedded in the program now, never read from there; its RenHDrum
            // library: part of the game now)
            let library = rel == "renhdrum.so" || rel == "renhdrum.dll";
            // (the name of a dump read in place, which the game reads before anything else: out in the swap itself)
            let noted = rel == build_core::game_layout::ROMFS_NOTE;
            // (a macOS driver, loader or manifest an earlier build installed and this one did not make)
            let runtime = cfg!(target_os = "macos") && !windows && MACOS_BESIDE.contains(&rel);
            // (the OpenXR loader an earlier build put there, when this one has none: a builder without tools.lock's
            // openxr. The game would still open it; a player's own copy stays, as every removal's. Neither name is a
            // macOS file)
            let loader = !(cfg!(target_os = "macos") && !windows)
                && (rel == build_compile::OPENXR_LOADER_SO || rel == build_compile::OPENXR_LOADER_DLL);
            // (the game module of an earlier build that had the lifted game apart)
            let module = rel == build_compile::GAME_MODULE_SO || rel == build_compile::GAME_MODULE_DLL;
            // (the DLSS plugin of an earlier build with DLSS: the game would still offer it)
            let dlss = [true, false].iter().any(|w| rel == build_compile::dlss_plugin_name(*w));
            // (what an earlier build said the game lacks: the game has its package now, or this build could not list it)
            let lacks = rel == crate::lacks::FILE;
            made || noted
                || lacks
                || module
                || dlss
                || library
                || runtime
                || loader
                || crate::sdk::is_tools(rel)
                || rel.starts_with(&format!("{SYSTEM_MODS}/"))
        })
        .map(|rel| out.join(rel))
        .filter(|dst| !files.iter().any(|f| &f.1 == dst))
        .collect()
}

/// The early shader preparation stopped when the build ends before its shader step (any error on the way out of
/// [`build`]): its game killed and its thread joined, not left running beside a build that is over.
struct StopEarly(Option<std::sync::Arc<shaders::Early>>);

impl Drop for StopEarly {
    fn drop(&mut self) {
        if let Some(e) = &self.0 {
            e.stop();
        }
    }
}

/// The game folder's folder of the script system mods an older build installed: they are embedded in the program now
/// (`api::system_disk`), so whatever is left there is taken out.
const SYSTEM_MODS: &str = "system_mods";

/// A stage's seconds, noted.
struct Clock {
    t0: Instant,
    at: Instant,
    stages: BTreeMap<String, f64>,
}

impl Clock {
    fn new() -> Clock {
        Clock { t0: Instant::now(), at: Instant::now(), stages: BTreeMap::new() }
    }
    fn done(&mut self, stage: &str) {
        self.stages.insert(stage.to_string(), self.at.elapsed().as_secs_f64());
        self.at = Instant::now();
    }
}

/// Announce the work before the first stage. The compiler refines its share after it checks
/// the object cache, and the shader stage refines its estimate once the GPU reports progress.
pub fn report_plan(o: &BuildOptions, work: &Work, jobs: usize, launching: bool, r: &Reporter) -> bool {
    let carried = crate::sources::embedded();
    let unpack = o.root.is_none()
        && env("LONGSHOT_ROOT").is_none_or(|root| root.trim().is_empty())
        && !carried.is_empty()
        && crate::sources::unpacks_now(carried, &layout::cache_root(crate::env_os));
    let windows = cfg!(windows) || env("RX_TARGET").is_some_and(|target| target.eq_ignore_ascii_case("windows"));
    let shaders = shaders::skipped(o.prepare_shaders, windows, env).is_none();
    let out = layout::game_folder(&o.out);
    let program = crate::play::game_program(&out);
    let level = o.compile_shaders.or_else(|| folder::folder_compile_shaders(&out)).unwrap_or(CompileShaders::Most);
    // (the game plays on Direct3D 12 with this build, or did with the last: the other one's shaders are still to prepare)
    let chosen = shaders::would_play_d3d12(&out, o.profile.as_deref(), windows, env);
    let d3d12 = chosen && o.d3d12;
    let same = !chosen || shaders::has_d3d12(&program) == o.d3d12;
    let shaders_cached = shaders
        && same
        && !shaders::would_prepare(program.parent().unwrap_or(&out), o.profile.as_deref(), windows, level, env);
    let cpu = (24.0 / jobs.max(1) as f64).powf(0.85);
    let prior = times::last(&work.times(), if o.update { "update" } else { "build" });
    let time = |stage, default| {
        prior
            .as_ref()
            .and_then(|build| build.stages.get(stage))
            .copied()
            .filter(|time| time.is_finite() && *time > 0.0)
            .unwrap_or(default)
    };
    let compile = prior
        .as_ref()
        .and_then(|build| {
            let (changed, total) = build.compiled;
            (total > 0 && changed > 0 && build.compile_seconds.is_finite()).then(|| {
                let uncached = (changed as f64 / total as f64).max(0.03);
                (build.compile_seconds / uncached).clamp(20.0 * cpu, 1800.0 * cpu)
            })
        })
        .unwrap_or(305.0 * cpu);
    let mut plan = Vec::new();
    if unpack {
        plan.push((Stage::Tools, 12.0));
    }
    plan.extend([
        (Stage::Read, time("read", 76.0)),
        (Stage::Lift, time("lift", 57.0 * cpu)),
        // Use a full compile baseline until the compiler knows how many objects it needs.
        (Stage::Compile, compile),
        (Stage::Finish, time("finish", if program.is_file() { 5.0 } else { 66.0 })),
    ]);
    if shaders {
        // The saved shader time can be only the tail of work done during compile, or a cached read.
        // Use the cold baseline until this run can measure its own preparation rate.
        // (Direct3D 12's: an hour on an Intel Arc A750 the first time)
        plan.push((Stage::Shaders, if d3d12 { 3500.0 } else { 311.0 }));
    }
    if launching {
        // A managed launch also loads cached pipelines before presenting its first frame.
        // (with --output json a launcher shows the start-up, and the game its start-up screen: longer than a window's)
        let start = if r.format() == Format::Json { 15.0 } else { 2.0 };
        plan.push((Stage::Start, start));
    }
    r.plan(plan, shaders_cached);
    unpack
}

/// What the player reads when switched mods, as the profile has them, make a function call or branch where no code is
/// (`t`): built in, the game would stop there.
fn no_code_error(t: &build_core::NoCode) -> Error {
    let on: Vec<&str> = t.mods.iter().filter(|&(_, &on)| on).map(|(m, _)| m.as_str()).collect();
    let (them, one) = if on.len() == 1 { ("it", "it") } else { ("them", "one of them") };
    Error::player(
        "unsafe_patch_switch",
        format!(
            "The ExeFS patches of {} make the game's function at {:#x} call or branch to {:#x}, where there is no code: \
             the game would stop there. Turn {one} off in the Mods tab, or ask for a version of {them} made for this \
             game.",
            on.join(", "),
            t.entry,
            t.target
        ),
    )
}

/// The build `o` asks for, in `p`, by `st`'s stages, said through `r`.
pub fn build(o: &BuildOptions, p: &Places, st: &Stages, r: &Reporter) -> Result<Built> {
    if o.shaders_only && crate::play::game_program(&p.out).is_file() {
        return shaders_again(o, p, r);
    }
    let started = std::time::SystemTime::now();
    let built = build_locked(o, p, st, r)?;
    // (the cache's one budget (crate::storage), with this build's locks let go: they hold every source and tool, those an
    // update replaced too)
    let at = crate::storage::Places { cache: p.cache.clone(), store: p.stores.root.clone() };
    crate::storage::prune_said(&at, started, r);
    let (seconds, compile_seconds, previous_seconds) = built.seconds;
    r.send(Event::Done { folder: p.out.display().to_string(), seconds, compile_seconds, previous_seconds });
    Ok(built)
}

/// Whether the game just read is one this build may make: the profile's ([`BuildOptions::played`]), in the version it
/// plays, which is a supported one or the one the player said yes to. A developer's build takes any.
pub(crate) fn may_build(o: &BuildOptions, read: &stages::GameRead) -> Result<()> {
    let Some(played) = &o.played else {
        return game_files::checks::check_support(read.support, &read.build_id, &read.version, true);
    };
    if let Some(have) = read.program.map(|t| format!("{t:016x}"))
        && played.program() != have
    {
        let name = read.support.game().map(|g| g.name.as_str()).or(read.title.as_deref());
        return Err(crate::play::other_game(played.program(), &have, name));
    }
    // (one named stays that one, when this Longshot supports it by now or it became its package's first)
    let named = played.build.as_deref() == Some(game_files::checks::short(&read.build_id));
    let again = |unsupported| {
        let profile = o.profile.as_deref().unwrap_or(Path::new("<profile>"));
        crate::play::choose_again(profile, o.game.copy(), unsupported)
    };
    if let Err(e) = game_files::checks::check_support(read.support, &read.build_id, &read.version, named) {
        let known = !matches!(read.support, games::Support::Unknown);
        return Err(if known { Error::player(e.code(), format!("{e} {}", again(true))) } else { e });
    }
    if !named && (played.build.is_some() || read.build_named().is_some()) {
        return Err(Error::player(
            "other_version",
            format!(
                "Your game file is another version of the game now than the one this profile plays. To play the new \
                 version, make a copy of your saves first. {}",
                again(false)
            ),
        ));
    }
    Ok(())
}

/// [`build`]'s work, under the work folder's and the game folder's locks.
fn build_locked(o: &BuildOptions, p: &Places, st: &Stages, r: &Reporter) -> Result<Built> {
    let mut clock = Clock::new();
    build_core::stay_awake(); // (a build is the best part of an hour, and sleep stopped it)
    // (before anything is made: a refused place gets no folder and no lock file)
    let base = o.runtime.as_ref().and_then(|rt| rt.base.as_deref());
    let mut apart = vec![("work folder", p.work.dir.as_path()), ("store", &p.stores.root), (folder::TOOLS, &p.root)];
    apart.extend(base.map(|b| ("base game folder", b)));
    folder::check_places(&p.out, &p.work.dir, &apart, &o.game)?;
    // (the tree's host compiled against this builder's lift: one game module ABI)
    stages::check_tree_module_abi(&p.root)?;
    std::fs::create_dir_all(&p.work.dir).at(&p.work.dir)?;
    let _lock = build_base::lock::WorkLock::take(&p.work.dir)?;
    let _game_lock = build_base::lock::GameLock::take(&p.out)?;
    fsx::write_if_changed(&p.work.dir.join(layout::GAME_NOTE), p.out.display().to_string().as_bytes())?;
    // (`dev runtime`: its caches seeded before anything reads them, the early preparation's choice among them)
    let seeded = o.runtime.as_ref().map(|rt| rt.seed(&p.out, &p.root, o.profile.as_deref(), r));
    let language = language(o, &p.out)?;
    // (the language an older game's menu may have chosen, read now: the install below can move a flat folder's layout)
    let menu_language = folder::menu_language(&p.out);
    disk_warnings(st, p, r);
    st.game.check_writable(&p.out)?;
    r.log(format!(
        "building {} into {} (work {}, store {}, {} workers)",
        match &o.game {
            GameSource::Nup(n) => n.display().to_string(),
            GameSource::Folder { exefs, .. } => exefs.parent().unwrap_or(exefs).display().to_string(),
        },
        p.out.display(),
        p.work.dir.display(),
        p.stores.root.display(),
        p.jobs
    ));

    let tools = ToolVars::of_tree(&p.root);
    r.log(tools.describe());

    // ---- the upscalers' vendor files (the licenses checked before anything is read or downloaded)
    let env_settings = tools.settings();
    // (an update whose folder's licenses are not all accepted now (none in the profile, a vendor's new pin, an update
    // for no profile without --accept-licenses): built without the upscalers they cover, said, not refused: the
    // player's Play must not stop on it)
    let mut o = o.clone();
    let o = &mut o;
    if o.update {
        let (windows, own) = (env_settings.windows, env_settings.ngx_sdk.is_some());
        let dropped: Vec<Upscaler> = o
            .upscalers
            .iter()
            .copied()
            .filter(|u| runtimes::vendors(&[*u], windows, own).iter().any(|v| !o.licenses.contains(v)))
            .collect();
        for u in &dropped {
            // (the vendor whose license is the one missing: an upscaler of two vendors names the right one)
            let vendors = runtimes::vendors(&[*u], windows, own);
            let v = vendors.iter().copied().find(|v| !o.licenses.contains(v)).unwrap_or(vendors[0]);
            r.warn(
                "upscaler_dropped",
                format!(
                    "{} is left out of this update: its license is not accepted for these files (the profile has \
                     not accepted it, or its files changed since). Build with --accept-licenses {} (in RecompLauncher, \
                     tick it again) to have it back.",
                    u.name(),
                    v.name()
                ),
            );
        }
        o.upscalers.retain(|u| !dropped.contains(u));
    }
    let o = &*o;
    let needed = runtimes::vendors(&o.upscalers, env_settings.windows, env_settings.ngx_sdk.is_some());
    runtimes::check_accepted(&needed, &o.licenses)?;

    // ---- read
    r.stage(Stage::Read, "Reading your game files");
    let prebuilt = crate::prebuilt_runtime::chosen(&p.root, env_settings.windows, o.prebuilt_runtime.as_deref())
        .map_err(|e| damaged_tools(p, r).unwrap_or(e))?;
    // (the Direct3D 12 back end: the runtime's, with Mesa's compiler, where the build is made over one; else compiled here.
    // Intel's frame generation only where a GPU here plays on it, or it is in the game folder already: 23 MB, and a plugin
    // to compile)
    let mesa = prebuilt.as_ref().map(|(dir, _)| dir.join(runtimes::MESA_NAME));
    let d3d12 = (o.d3d12 && prebuilt.as_ref().is_none_or(|(_, m)| m.has_d3d12())).then(|| runtimes::Direct3D12 {
        mesa: mesa.as_deref(),
        frames: o.upscalers.contains(&Upscaler::Xess)
            && (runtimes::has_frames(&p.out) || crate::d3d12_gpu::offered(&p.out, o.profile.as_deref(), &env)),
    });
    let fetched = runtimes::fetch(
        &o.upscalers,
        env_settings.windows,
        env_settings.ngx_sdk.as_deref(),
        env_settings.sl_sdk.is_some(),
        o.streamline,
        d3d12,
        o.cache_only,
        &layout::cache_root(crate::env_os),
        &p.out,
        r,
    )?;
    // (an upscaler whose files could not be downloaded: left out of this build, said, not refused: the player's Play
    // must not stop on it; built in at a later play once its files are on this PC, crate::play::RebuildReason::Upscaler)
    let mut o = o.clone();
    for (u, why) in &fetched.left_out {
        r.warn("upscaler_left_out", runtimes::left_out_text(*u, why, env_settings.windows));
        o.upscalers.retain(|x| x != u);
    }
    let o = &o;
    let read = st.game.read_exefs(&o.game, &p.work.exefs, &p.work.finish(), r)?;
    may_build(o, &read)?;
    r.progress(0.3);
    let mut compile_opts = compile_options(p, &o.upscalers, fetched.ngx_sdk.as_deref())?;
    // (the Direct3D 12 back end only with the files it needs had, crate::runtimes: they would not be beside it)
    compile_opts.settings.d3d12 = fetched.builds_d3d12();
    if let Some(sdk) = &fetched.xefg_sdk {
        compile_opts.settings.xefg_sdk = Some(sdk.clone());
    }
    // (the builder's stamp, which the game says in its hello: the builder that starts it refuses another's)
    compile_opts.settings.build_stamp = o.stamp.as_ref().map(|s| s.builder.clone());
    let windows = compile_opts.settings.windows;
    match &prebuilt {
        Some((dir, m)) => {
            r.log(format!("the prebuilt runtime: {} for {} ({}), from {}", m.version, m.platform, m.cpu, dir.display()))
        }
        None => r.log("no prebuilt runtime in this tree: the host and the renderer are compiled on this PC"),
    }
    if prebuilt.is_some() && windows == cfg!(windows) {
        build_compile::toolchain::runtime_needs_v3(build_compile::toolchain::this_cpu_level())?;
    }
    compile_opts.runtime = prebuilt.as_ref().map(|(dir, _)| dir.clone());
    if windows {
        // (the game's own name, as the read stage kept it, as the name Windows shows for the exe: the compile links
        // `<work>/longshot_game.res` beside Longshot's icon; none, and the exe is named Longshot)
        let (title, _) = crate::read::title_of(&p.work.finish(), &p.out);
        build_assets::title_res(&p.work.dir.join("longshot_game.res"), title.as_deref())?;
    }
    // (the shaders prepared beside the compile, from the renderer's early link, when the folder's caches are made
    // from nothing: shaders.rs Early)
    let level = o.compile_shaders.or_else(|| folder::folder_compile_shaders(&p.out)).unwrap_or(CompileShaders::Most);
    // (one memory gate for the build: the compile's jobs and the shader preparation beside them)
    let gate = std::sync::Arc::new(build_core::memory::Gate::from_env());
    compile_opts.gate = Some(gate.clone());
    // (a game folder built for a profile (play's) keeps its shaders in the shared shader cache folder, by the tree's
    // translator stamp and this PC's drivers: shaders.rs shared_dir, as play tells the game)
    let shared = o
        .stamp
        .as_ref()
        .filter(|_| windows == cfg!(windows))
        .and_then(|_| crate::tools::stamps(&p.root).ok())
        .and_then(|(_, translator)| {
            let translator = shaders::game_translator(&translator, &p.work.finish());
            shaders::cache_for(&layout::cache_root(crate::env_os), &translator, env)
        });
    // (made here and played on: its shaders are the ones prepared, after the finish)
    let plays_d3d12 = fetched.builds_d3d12() && shaders::would_play_d3d12(&p.out, o.profile.as_deref(), windows, env);
    if shared.as_deref().is_some_and(|cache| !shaders::has_prepared_outputs(cache)) && !plays_d3d12 {
        r.shaders_cached(false);
    }
    let early = shaders::Early::new(
        o.prepare_shaders,
        windows,
        plays_d3d12,
        env,
        &p.out,
        shared.as_deref(),
        &p.work.finish(),
        &p.work.dir.join("prepare"),
        &fetched.files,
        o.profile.as_deref(),
        &p.root,
        level,
        p.jobs,
        &gate,
    );
    let _stop_early = StopEarly(early.clone());
    if let Some(early) = early.clone() {
        r.parallel_shaders(move || early.progress());
    }
    compile_opts.early = early.as_ref().map(shaders::renderer_hook);
    let (lifted, compiled, romfs, made) = std::thread::scope(|s| -> Result<_> {
        // (the romfs's index, then the finish's assets from it (texts, prompts, shader list, pipeline lists, icon):
        // they need nothing of the lift or the compile, so they are made beside them, on a quarter of the workers,
        // instead of after the compile)
        let romfs = s.spawn(|| {
            let t = Instant::now();
            let placed = st.game.romfs(&o.game, &p.out, &p.work.finish(), r);
            let secs = t.elapsed().as_secs_f64();
            let made = placed.is_ok().then(|| {
                let at = stages::AssetPlaces {
                    game: read.game,
                    out: &p.out,
                    into: &p.work.finish(),
                    work: &p.work.dir,
                    root: &p.root,
                    jobs: (p.jobs / 4).max(1),
                };
                make_assets(st, &at, windows, r)
            });
            if let Some(e) = &early {
                let read = ["the shader list", "the shipped pipeline lists"];
                e.assets_made(made.as_ref().is_some_and(|m| m.iter().all(|(w, x)| x.is_ok() || !read.contains(w))));
            }
            (placed, secs, made)
        });
        let rest = (|| -> Result<_> {
            let tables = p.root.join("game");
            let hle = crate::hle::for_exefs(&p.root, &p.work.exefs, r)?;
            let mut patches = st.game.patches(&p.work.exefs, o.profile.as_deref(), &tables, &hle, r)?;
            if patches.applied > 0 {
                r.log(format!("the mods' ExeFS patches: {} files applied", patches.applied));
            }
            r.progress(0.5);
            st.game.image(&p.work.exefs, &mut patches, &hle, &p.work.image, r)?;
            r.progress(1.0);
            clock.done("read");

            // (the mods' own hook sites: the accepted ones, placed by the lift)
            let mod_sites = crate::modsites::collect(
                o.profile.as_deref(),
                Some(&crate::play::mod_store()),
                crate::modsites::game_of(&p.work.exefs),
                &patches.modules,
                &mut |l| r.log(l),
            );

            // ---- lift
            let mut ask = LiftAsk {
                image: p.work.image.clone(),
                gen_dir: p.work.gen_dir.clone(),
                root: p.root.clone(),
                npdm: p.work.exefs.join("main.npdm"),
                profiling: stages::profiling(&p.root, read.game, &o.guest_profile),
                jobs: p.jobs,
                store: Some(p.stores.lifts()),
                mod_sites: crate::modsites::taken(&mod_sites),
                switches: Default::default(),
            };
            let lifted = loop {
                ask.switches = lift::whole::switches::Switches::parse(&patches.switches)
                    .map_err(|e| Error::format("the mods' switches", e))?;
                let (mods, detail) = match st.lift.lift(&ask, r) {
                    Err(Error::PatchSwitch { mods, no_code, detail })
                        if patches.files.iter().any(|f| f.switch.is_some() && mods.contains(&f.mod_name)) =>
                    {
                        // (built in as the profile has them, a function is the version of their state: one that goes
                        // where no code is would keep that, so the build stops before making the image again)
                        let on = |m: &str| {
                            let label =
                                |f: &game_files::patches::PatchFile| build_core::switch_label(&f.mod_name, f.option());
                            patches.files.iter().any(|f| f.on && f.chosen && label(f) == m)
                        };
                        if let Some(t) = no_code.iter().find(|t| t.mods.iter().all(|(m, &v)| on(m) == v)) {
                            return Err(no_code_error(t));
                        }
                        (mods, detail)
                    }
                    Err(Error::SitesGone { sites, detail }) => {
                        // (a mod behind a switch is in the image though it is off: built in as the profile has it, first)
                        let main = game_files::nso::Nso::load(&p.work.exefs.join("main"))?;
                        let image = image::Image::load(&p.work.image)
                            .map_err(|e| Error::format("the game's image", e.to_string()))?;
                        let base = image.module("main").map_or(image.base(), |m| m.base);
                        let rest = |at: u64| image.insn(base.wrapping_add(at));
                        let over = crate::clashes::over_sites(&main.image, &rest, &patches.files, &sites);
                        let switched: BTreeSet<String> =
                            over.iter().filter(|f| f.switch.is_some()).map(|f| f.mod_name.clone()).collect();
                        if switched.is_empty() {
                            return Err(crate::clashes::sites_gone(&over, sites, detail, r));
                        }
                        (switched, detail)
                    }
                    result => break result?,
                };
                let names = mods.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
                r.log(format!("exefs: built in as selected for this build, without a switch: {names}. {detail}"));
                game_files::switches::fix(&mut patches.files, &mods);
                patches.update_lists(&game_files::nso::Nso::load(&p.work.exefs.join("main"))?);
                st.game.image(&p.work.exefs, &mut patches, &hle, &p.work.image, r)?;
            };
            let lifted_list = crate::modsites::lifted(&p.work.gen_dir, !ask.mod_sites.is_empty());
            let mod_list = crate::modsites::list(&mod_sites, lifted_list.as_deref());
            crate::lacks::note(read.game, &p.work.image, &p.root, r)?;
            clock.done("lift");

            // ---- compile
            r.stage(Stage::Compile, "Compiling the game");
            compile_opts.ir_text = lifted.ir_source();
            let outcome = st.compile.compile(&compile_opts, r);
            lifted.note_texts(r, matches!(outcome, Ok(Outcome::Built(_))));
            let compiled = match outcome {
                Ok(Outcome::Built(b)) => b,
                Ok(Outcome::Failed(f)) => {
                    after_failure(&f, p, r);
                    return Err(damaged_tools(p, r).unwrap_or_else(|| f.error()));
                }
                Ok(other) => return Err(Error::format("the compile", format!("not a game build: {other:?}"))),
                // (no compile at all: a compiler that is gone or does not start)
                Err(e) => return Err(damaged_tools(p, r).unwrap_or(e)),
            };
            clock.done("compile");
            Ok(((patches, mod_list), lifted, compiled))
        })();
        // (a panic there ends the process (longshot-builder's hook, an internal_error): join returns its result)
        let (placed, romfs_seconds, made) = romfs.join().expect("the romfs's thread returns or the process ends");
        let ((patches, mod_list), lifted, compiled) = rest?;
        let placed = placed?;
        r.log(format!(
            "romfs: {} files, {:.1} GB, placed for the game ({romfs_seconds:.0} s, beside the lift and compile){}",
            placed.files,
            placed.bytes as f64 / GB as f64,
            if placed.stood_in.is_empty() {
                String::new()
            } else {
                format!("; {} damaged files stood in for", placed.stood_in.len())
            }
        ));
        Ok((((patches, mod_list), lifted), compiled, placed, made.unwrap_or_default()))
    })?;
    let (((patches, mod_list), lifted), compiled) = (lifted, compiled);
    r.log(format!(
        "lift: {} units, {} lifted now, {} functions edited{}; compile: {} of {} units compiled now",
        lifted.units.0,
        lifted.units.1,
        lifted.edited,
        if lifted.reused { " (the lift was reused)" } else { "" },
        compiled.compiled,
        compiled.units
    ));

    // ---- finish
    r.stage(Stage::Finish, "Putting the game folder together");
    let (mut files, exe) = finished_files(p, &compiled, windows)?;
    if !p.root.join(crate::sources::RUST_NOTICES).is_file() {
        r.log("no Rust crates' licence notices in this tree (a release's builder carries them; a developer's none): the game folder gets no data/licenses/rust-crates.txt");
    }
    files.extend(fetched.files.iter().cloned());
    // (the assets, made beside the compile into the work folder's finish/: in with the rest, and those made no more
    // (a language no longer reworded) taken out; an older build's SDK tools (sdk/tools/) taken out too)
    let finish = p.work.finish();
    let assets: Vec<PathBuf> = if finish.is_dir() { fsx::files_under(&finish)? } else { Vec::new() };
    for rel in &assets {
        files.push((finish.join(rel), p.out.join("data").join(rel)));
    }
    let mut remove = left_over(&p.out, &files, windows);
    // (an upscaler no longer asked for: the vendor's files the builder put there go, so the game does not offer what
    // was not built in; the player's own stay)
    for u in [Upscaler::Dlss, Upscaler::Fsr4, Upscaler::Xess].into_iter().filter(|u| !o.upscalers.contains(u)) {
        remove.extend(runtimes::game_folder_files(u, windows, &p.out));
    }
    // (Streamline's runtime not placed by this build (not asked for, left out): the one the builder put there before
    // goes, so the game never loads a runtime this build was not made with; kept, the player's stays with the rest)
    if !runtimes::streamline_stays(fetched.streamline) {
        remove.extend(runtimes::streamline_files(&p.out));
    }
    // (the Direct3D 12 back end and its files, those this build has none of: a developer's build without it, a file not had)
    if windows {
        let goes = |d: &PathBuf| !files.iter().any(|f| f.1 == *d) && !runtimes::d3d12_stays(&fetched, &p.out, d);
        remove.extend(runtimes::d3d12_files(&p.out).into_iter().filter(goes));
    }
    // Only the manifest can authorize removing a loose file from a previous build.
    for (_, dst) in &files {
        if let Ok(rel) = dst.strip_prefix(p.out.join("data")) {
            remove.push(p.out.join(rel));
        }
    }
    remove.sort();
    remove.dedup();
    for name in ["data", "config", "diagnostics"] {
        let dir = p.out.join(name);
        if dir.symlink_metadata().is_ok_and(|m| !m.is_dir() || m.is_symlink()) {
            return Err(Error::format(dir.display().to_string(), "expected an installation directory"));
        }
        std::fs::create_dir_all(&dir).at(&dir)?;
    }
    // (a dump's romfs/ moves once the files are staged, just before they are swapped in, and back when that fails)
    let (n, (record_game, tree)) = folder::install_with(&p.out, &files, &fetched.pins, &remove, base, || {
        let record = folder::RecordGame::set(&p.out, &o.game)?;
        Ok((record, folder::RomfsSwap::begin(&p.out, romfs.romfs_dir)?))
    })?;
    tree.commit();
    record_game.keep();
    // (the swap went in: what the game folder has of the builder's that this build is not, out now, never before)
    let gone = folder::after_swap(&p.out, &romfs.remove, romfs.romfs_dir);
    if !gone.is_empty() {
        r.log(format!("the game folder: {} removed (this build has none of them)", gone.join(", ")));
    }
    if romfs.romfs_dir == crate::stages::RomfsDir::Theirs {
        r.warn(
            "romfs_folder_kept",
            format!(
                "{} is a romfs folder the builder did not make, and the game reads it before your package's files. It was \
                 left as it is: move it out of the game folder unless it is meant to be played.",
                p.out.join("romfs").display()
            ),
        );
    }
    r.log(format!(
        "the game folder: {} files copied in{}, {} already there{}",
        n.copied,
        if base.is_some() { format!(" ({} of them linked from the base)", n.linked) } else { String::new() },
        n.kept,
        if n.removed.is_empty() { String::new() } else { format!(", {} removed", n.removed.join(", ")) }
    ));
    if let Some(why) = &n.note_unwritten {
        r.log(format!(
            "the note of what the builder put in the game folder could not be written ({why}): the next build copies \
             them all again"
        ));
    }
    if let Err(e) = build_assets::seed_pipelines(&p.root, &p.out, r) {
        r.warn("asset_not_made", format!("Not made: the seed pipeline list ({e}). The game does without."));
    }
    // (and into the shared shader cache folder, where the game reads its pipeline notes when play starts it)
    if let Some(dir) = &shared
        && let Err(e) = build_assets::seed_pipelines_in(&p.root, dir, None, r)
    {
        r.warn("asset_not_made", format!("Not made: the seed pipeline list in {} ({e}).", dir.display()));
    }
    r.progress(0.3);
    let list = p.out.join("exefs_patches.txt");
    if patches.list.is_empty() {
        fsx::remove_file(&list)?;
    } else {
        fsx::write_if_changed(&list, patches.list.as_bytes())?;
    }
    let modules_list = p.out.join(game_files::modules::LIST);
    if patches.modules.is_empty() {
        fsx::remove_file(&modules_list)?;
    } else {
        fsx::write_if_changed(&modules_list, game_files::modules::list_text(&patches.modules).as_bytes())?;
    }
    let table = p.out.join(game_files::switches::FILE);
    if patches.switches.is_empty() {
        fsx::remove_file(&table)?;
    } else {
        fsx::write_if_changed(&table, patches.switches.as_bytes())?;
    }
    // (what became of the mods' own sites, for the game's Mods tab and longshot/hooks)
    let sites_list = p.out.join(sites::modsites::LIST_NAME);
    match &mod_list {
        Some(text) => fsx::write_if_changed(&sites_list, text.as_bytes()).map(|_| ())?,
        None => fsx::remove_file(&sites_list)?,
    }
    // (each made from the game's files and optional in the game: it shows its own without)
    let optional = |i: usize, what: &str, made: Result<()>| {
        if let Err(e) = made {
            r.warn("asset_not_made", format!("Not made: {what} ({e}). The game does without."));
        }
        r.progress(0.3 + 0.15 * i as f64);
    };
    for (i, (what, result)) in made.into_iter().enumerate() {
        optional(i + 1, what, result);
    }
    // (the game's language: the settings' game_language=, which the game reads (host/nn_applet.c); a build writes no
    // language.txt (the maintainer's call). Into the profile's settings, else the settings the game reads in this folder
    // without a profile, when they hold none: the language an older game's menu chose, kept in language.txt alone, else
    // this build's. A choice in them, the Insert menu's or the launcher's, is never written over)
    // (#2434: the settings folder's file, its one-time moves made first as the game's start makes them, so an older file is
    // where the game looks before the line goes in: folder::settings_path)
    let cwd = std::env::current_dir().unwrap_or_default();
    let _ = build_core::settings_folder::choose(
        o.profile.as_deref(),
        &p.out,
        build_core::game_layout::organized(&p.out),
        &cwd,
    );
    let settings = folder::settings_path(o.profile.as_deref(), &p.out);
    let (placed, gone) = folder::settle_language(&p.out, &settings, menu_language.unwrap_or(language))?;
    if placed == folder::Placed::Put {
        r.log(match menu_language {
            Some(chosen) => format!(
                "the game's language chosen in its menu ({chosen}) kept in {} ({}), this build's being {language}",
                settings.display(),
                folder::GAME_LANGUAGE_KEY
            ),
            None => {
                format!("the game's language {language} put in {} ({})", settings.display(), folder::GAME_LANGUAGE_KEY)
            }
        });
    } else if placed == folder::Placed::Kept {
        r.log(format!(
            "the game's language: {} has its own {} (the player's choice), kept; this build's {language} is put there only \
             when it has none",
            settings.display(),
            folder::GAME_LANGUAGE_KEY
        ));
    } else {
        r.log(format!(
            "the game's language: {} could not be read, so no language is put there and a language.txt from before is kept \
             (the game moves it into the settings at its start)",
            settings.display()
        ));
    }
    if !gone.is_empty() {
        r.log(format!("the game folder: {} removed (the language is the settings' now)", gone.join(", ")));
    }
    if let Some(level) = o.compile_shaders {
        folder::write_compile_shaders(&p.out, level)?;
    }
    let release = build_compile::generated::version::release(&p.root, env("LONGSHOT_VERSION").as_deref());
    let describe = build_compile::generated::version::describe(&p.root, env("LONGSHOT_VERSION").as_deref());
    // (where the game sends reports: only from packaged tools, whose release is in their VERSION or version.txt; a
    // checkout's build, or one named by LONGSHOT_VERSION, sends nothing on its own)
    let packaged = ["VERSION", "version.txt"].iter().any(|f| p.root.join(f).is_file());
    let addresses =
        if packaged { folder::read_addresses(&p.root.join("assets/addresses.ini")) } else { Default::default() };
    // (and the stamps a launcher keys the game folder's shader caches by: `longshot-builder stamps`)
    let mut version = folder::version_text(&release, &describe, env("LONGSHOT_BUILDER_EXE").as_deref(), &addresses);
    if let Ok((compiler, translator)) = crate::tools::stamps(&p.root) {
        version.push_str(&format!("compiler_stamp={compiler}\ntranslator_stamp={translator}\n"));
    }
    if let Some(curve) = crate::tools::hdr_curve_stamp(&p.root) {
        version.push_str(&format!("hdr_curve_stamp={curve}\n"));
    }
    // (and the program cache's format, which with the translator stamp says what the caches are good for: dev_runtime)
    if let Some(format) = crate::tools::program_cache_format(&p.root) {
        version.push_str(&format!("program_cache_format={format}\n"));
    }
    // (what the game built from this tree can do that a launcher may ask: game/features.txt, in the record, which
    // `longshot-builder info` says)
    let features = std::fs::read_to_string(p.root.join("game/features.txt")).unwrap_or_default();
    // (and the mods API's version, which `mod check` checks a mod's "api" against)
    version.push_str(&folder::mods_api_line(
        &std::fs::read_to_string(p.root.join("game/modapi/schema/api.toml")).unwrap_or_default(),
    ));
    fsx::write_if_changed(&p.out.join("longshot_version.txt"), version.as_bytes())?;
    // (the ones the finish wrote itself, in the note beside what the swap put in: `verify` checks them too)
    if let Err(why) = folder::note_written(&p.out, &folder::WRITTEN) {
        r.log(format!("the note of what the builder put in the game folder could not be written ({why})"));
    }
    let mut record = Record::new(&release, &o.game, &o.upscalers);
    record.left_out = fetched.left_out.iter().map(|(u, _)| *u).collect();
    record.stamp = o.stamp.clone();
    record.support = Some(read.support.word().into());
    record.title = read.program.map(|t| format!("{t:016x}"));
    record.build = Some(read.build_id.clone());
    record.game_build = match &o.played {
        Some(played) => played.build.clone(),
        None => read.build_named().map(str::to_owned),
    };
    record.name = read.support.game().map(|g| g.name.clone()).or(read.title);
    record.features = folder::features(&features);
    if !windows {
        record.features.retain(|f| f != crate::dev_runtime::XESS_CACHE_SIDECAR_FEATURE);
    }
    // (the mods whose code is in this build, as the game will compare them at its start)
    record.mods = Some(
        crate::play::scan(o.profile.as_deref())
            .choosing(&|m, _| patches.options.get(&m.id).cloned().unwrap_or_default())
            .stamp(&patches.switches),
    );
    record.streamline = fetched.streamline.map(str::to_string);
    record.d3d12 = fetched.d3d12_state(compiled.xefg.is_some()).map(str::to_string);
    record.runtime_switch = o.prebuilt_runtime.clone();
    record.runtime = prebuilt.map(|(_, m)| m.version);
    record.write(&p.out)?;
    clock.done("finish");
    let total = clock.t0.elapsed().as_secs_f64();
    let compile_seconds = clock.stages.get("compile").copied().unwrap_or(0.0);
    // (the rest of the per-user folders' clean-up: what this build's own folders do not need, nothing it reads)
    // (only in the builder's own cache: a launcher's own folder (LONGSHOT_CACHE, --cache) may hold anything)
    let own_cache =
        crate::env_os("LONGSHOT_CACHE").is_none_or(|c| c.is_empty()) && p.cache == layout::cache_root(crate::env_os);
    let swept = if own_cache { layout::sweep_old_builders(&p.cache, crate::env_os) } else { Vec::new() };
    if !swept.is_empty() {
        let freed: u64 = swept.iter().map(|s| s.1).sum();
        let names: Vec<String> = swept.iter().map(|s| s.0.display().to_string()).collect();
        r.log(format!("the old builders' caches let go ({} MB): {}", freed >> 20, names.join(", ")));
    }
    let layouts = build_compile::store::Store::prune_layouts(&p.stores.compile());
    if !layouts.is_empty() {
        r.log(format!("object store layouts of earlier builders let go: {}", layouts.join(", ")));
    }
    let stages_text: Vec<String> = clock.stages.iter().map(|(k, v)| format!("{k} {}", times::clock(*v))).collect();
    r.progress(1.0);

    // ---- the shaders (after the times: they stay comparable, without a GPU's minutes that can be switched off)
    let shader_start = Instant::now();
    let skipped = shaders::skipped(o.prepare_shaders, windows, env);
    // (`dev runtime`: its caches stand for a preparation when they are known to be the tree's and prepared for this
    // shader list (dev_runtime::kept). The early preparation keeps to it by itself: it starts only when the caches have
    // no program cache, which caches that stand have)
    let kept = match (&seeded, skipped) {
        (Some(s), None) => crate::dev_runtime::kept(&p.out, s.stamp.as_ref()),
        _ => None,
    };
    if let Some(why) = &kept {
        r.log(format!("shaders: not prepared: {why}"));
    }
    let prepared = match (skipped, &kept) {
        (Some(why), _) => shaders::not_prepared(r, why),
        (None, Some(_)) => false,
        (None, None) => early.as_ref().and_then(|e| e.finish(r)).unwrap_or_else(|| {
            shaders::prepare_unless_kept(
                &exe,
                exe.parent().unwrap_or(&p.out),
                o.profile.as_deref(),
                windows,
                level,
                p.jobs,
                env,
                r,
            )
        }),
    };
    if !prepared && skipped.is_none() && kept.is_none() {
        // (tried and failed for these inputs: noted, so the next start does not build again to fail again)
        shaders::note_failed(exe.parent().unwrap_or(&p.out), o.profile.as_deref(), windows, level, env);
    }
    // (`dev runtime`: a preparation that got to its end, noted with its caches and shared with the PC's other runtimes)
    if prepared && let Some(s) = &seeded {
        crate::dev_runtime::prepared(&p.out, s.stamp.as_ref());
        if let Some(shared) = &s.shared {
            crate::dev_runtime::publish(&p.out, o.profile.as_deref(), shared, r);
        }
    }
    if prepared && shader_start.elapsed().as_secs_f64() >= 1.0 {
        clock.stages.insert("shaders".into(), shader_start.elapsed().as_secs_f64());
    }
    let previous = times::record(
        &p.work.times(),
        BuildTime {
            when: times::now(),
            kind: if o.update { "update" } else { "build" }.into(),
            compiled: (compiled.compiled, compiled.units),
            compile_seconds,
            total_seconds: total,
            stages: clock.stages.clone(),
        },
    );
    r.log(format!(
        "the build took {} ({}){}",
        times::clock(total),
        stages_text.join(", "),
        previous.map_or(String::new(), |p| format!(", the last one {}", times::clock(p)))
    ));
    Ok(Built { folder: p.out.clone(), exe, seconds: (total, compile_seconds, previous) })
}

/// A built folder's shaders prepared again, and nothing else (BuildOptions::shaders_only: the fast check's
/// RebuildReason::Shaders, a new driver or another GPU), under the work folder's and the game folder's locks as a
/// build is. Its `done` event, as a build's.
fn shaders_again(o: &BuildOptions, p: &Places, r: &Reporter) -> Result<Built> {
    let t = Instant::now();
    std::fs::create_dir_all(&p.work.dir).at(&p.work.dir)?;
    let _lock = build_base::lock::WorkLock::take(&p.work.dir)?;
    let _game_lock = build_base::lock::GameLock::take(&p.out)?;
    let exe = crate::play::game_program(&p.out);
    let windows = exe.extension().is_some_and(|e| e == "exe");
    let level = o.compile_shaders.or_else(|| folder::folder_compile_shaders(&p.out)).unwrap_or(CompileShaders::Most);
    r.log("the game folder is current: only its shaders are prepared again");
    match shaders::skipped(o.prepare_shaders, windows, env) {
        Some(why) => {
            shaders::not_prepared(r, why);
        }
        None => {
            let dir = exe.parent().unwrap_or(&p.out);
            if !shaders::prepare_unless_kept(&exe, dir, o.profile.as_deref(), windows, level, p.jobs, env, r) {
                shaders::note_failed(dir, o.profile.as_deref(), windows, level, env);
            }
        }
    }
    let seconds = t.elapsed().as_secs_f64();
    r.send(Event::Done { folder: p.out.display().to_string(), seconds, compile_seconds: 0.0, previous_seconds: None });
    Ok(Built { folder: p.out.clone(), exe, seconds: (seconds, 0.0, None) })
}

/// `check`: whether the game is the supported build, said as a `check` event. `icon_out`: the game's icon is written there,
/// when its copy has one; one that cannot be is a warning, and the answer is the same.
pub fn check(game: &GameSource, icon_out: Option<&Path>, st: &Stages, r: &Reporter) -> Result<bool> {
    let mut c = st.game.check(game)?;
    let ok = c.ok;
    if let Some(to) = icon_out {
        c.icon = Some(game_files::title::write_icon(game.copy(), to).unwrap_or_else(|e| {
            r.warn("icon_not_written", e.to_string());
            false
        }));
    }
    r.send(Event::Check(c));
    Ok(ok)
}

// ---- one stage at a time (developers)

/// The read stage alone: the exefs and the image into the work folder `work` (the mods: `profile`'s).
pub fn read_only(
    game: &GameSource,
    root: &Path,
    work: &Work,
    out: &Path,
    profile: Option<&Path>,
    st: &Stages,
    r: &Reporter,
) -> Result<()> {
    folder::check_places(out, &work.dir, &[("work folder", &work.dir)], game)?;
    let _lock = build_base::lock::WorkLock::take(&work.dir)?;
    let _game_lock = build_base::lock::GameLock::take(out)?;
    r.stage(Stage::Read, "Reading your game files");
    std::fs::create_dir_all(out).at(out)?;
    st.game.read_exefs(game, &work.exefs, &work.finish(), r)?;
    let hle = crate::hle::for_exefs(root, &work.exefs, r)?;
    let mut patches = st.game.patches(&work.exefs, profile, &root.join("game"), &hle, r)?;
    st.game.image(&work.exefs, &mut patches, &hle, &work.image, r)?;
    r.progress(1.0);
    Ok(())
}

/// The romfs's index alone, into the game folder `out` (`longshot-builder index`): also what points a game folder at
/// its .nup moved elsewhere (`nup_moved`). The .nup given must then be the one the folder's index was made from (its
/// size and its TOC's SHA-256, `not_the_same_nup` otherwise): the index is made again for its new place, and the
/// folder's record names it, so `update` builds from it.
pub fn index_only(game: &GameSource, out: &Path, st: &Stages, r: &Reporter) -> Result<()> {
    folder::check_places(out, out, &[], game)?;
    let _game_lock = build_base::lock::GameLock::take(out)?;
    r.stage(Stage::Read, "Indexing the game's romfs");
    std::fs::create_dir_all(out).at(out)?;
    if let GameSource::Nup(nup) = game
        && let Some((len, toc)) =
            game_files::romfs::identity(&build_core::game_layout::data(out).join(game_files::romfs::INDEX_FILE))
    {
        let n = game_files::nup::Nup::open(nup)?;
        if n.indexed_len() != len || n.toc_sha256 != toc {
            return Err(Error::player(
                "not_the_same_nup",
                format!(
                    "{} is not the package the game folder {} was built from (its size or its table of contents differ). \
                     Build the game folder again from it instead.",
                    nup.display(),
                    out.display()
                ),
            ));
        }
    }
    // (staged apart, then swapped in with the romfs folder as a build's finish does: a swap that fails leaves the
    // game folder reading what it read before)
    let staging = out.join(format!(".longshot-index.{}", std::process::id()));
    std::fs::create_dir(&staging).at(&staging)?;
    let placed = swap_index_in(game, out, &staging, st, r);
    let _ = fsx::remove_tree(&staging);
    let placed = placed?;
    // (only the index's own removals: nothing was installed, so an old builder's game in `bin/` stays playable)
    let gone = folder::index_removals(out, &placed.remove, placed.romfs_dir);
    if !gone.is_empty() {
        r.log(format!("the game folder: {} removed (the index has none of them)", gone.join(", ")));
    }
    r.log(format!("romfs: {} files, {:.1} GB", placed.files, placed.bytes as f64 / GB as f64));
    Ok(())
}

/// The read stage's romfs into `staging`, then into the game folder `out`, all of it or nothing.
fn swap_index_in(
    game: &GameSource,
    out: &Path,
    staging: &Path,
    st: &Stages,
    r: &Reporter,
) -> Result<stages::RomfsPlaced> {
    let placed = st.game.romfs(game, out, staging, r)?;
    let data = build_core::game_layout::data(out);
    let files: Vec<(PathBuf, PathBuf)> =
        fsx::files_under(staging)?.into_iter().map(|rel| (staging.join(&rel), data.join(rel))).collect();
    let remove: Vec<PathBuf> = placed
        .remove
        .iter()
        .filter(|rel| fsx::relative_ok(rel))
        .map(|rel| data.join(rel))
        .filter(|dst| !files.iter().any(|f| &f.1 == dst))
        .collect();
    // (the record, which names what the folder reads, is part of the swap too: written first, put back if it fails)
    let (_, (record, tree)) = folder::install_with(out, &files, &[], &remove, None, || {
        let record = folder::RecordGame::set(out, game)?;
        Ok((record, folder::RomfsSwap::begin(out, placed.romfs_dir)?))
    })?;
    tree.commit();
    if record.keep() {
        r.log(format!("the game folder's record now names {}", game_name(game)));
    }
    Ok(placed)
}

fn game_name(game: &GameSource) -> String {
    match game {
        GameSource::Nup(n) => n.display().to_string(),
        GameSource::Folder { exefs, .. } => exefs.parent().unwrap_or(exefs).display().to_string(),
    }
}

/// The lift a stage run alone asks for (its game's guest profile in the tree).
fn alone_ask(root: &Path, work: &Work, stores: &Stores, jobs: usize) -> LiftAsk {
    let game = game_files::checks::package(None, Some(&work.exefs)).unwrap_or_else(|_| games::generic());
    LiftAsk {
        image: work.image.clone(),
        gen_dir: work.gen_dir.clone(),
        root: root.to_path_buf(),
        npdm: work.exefs.join("main.npdm"),
        profiling: stages::profiling(root, game, &crate::GuestProfile::Shipped),
        jobs,
        store: Some(stores.lifts()),
        // (a lift alone is given no mods' sites nor switches: the next build places them again)
        mod_sites: Vec::new(),
        switches: lift::whole::switches::Switches::default(),
    }
}

/// The compile alone, in work folder `work` (its lift done before, but for the renderer alone, a dry run and the
/// third-party set, which need none), with the environment's switches. `mode`: what it makes (`compile --only`,
/// `--dry-run`, `--third-party-objects`); `None`, the game.
pub fn compile_only(
    p: &Places,
    upscalers: &[Upscaler],
    mode: Option<build_compile::Mode>,
    st: &Stages,
    r: &Reporter,
) -> Result<build_compile::Built> {
    compile_with(p, upscalers, mode, None, st, r)
}

/// [`compile_only`], the game's Rust `rust` linked, a library made already, when it is given.
fn compile_with(
    p: &Places,
    upscalers: &[Upscaler],
    mode: Option<build_compile::Mode>,
    rust: Option<&Path>,
    st: &Stages,
    r: &Reporter,
) -> Result<build_compile::Built> {
    let _lock = build_base::lock::WorkLock::take(&p.work.dir)?;
    r.stage(Stage::Compile, "Compiling the game");
    let mut c = compile_options(p, upscalers, None)?;
    c.settings.release = env("RX_RELEASE").as_deref() == Some("1");
    c.mode = mode.unwrap_or(build_compile::Mode::Game);
    // (a compile of the lift's units: the hot split's switch as the lift was made with it)
    if matches!(c.mode, build_compile::Mode::Game | build_compile::Mode::GameOnly) {
        stages::check_hot_split(&p.work.gen_dir)?;
        // (and its runtime header's module ABI as the compiled tree's: that tree's host is compiled against it)
        stages::check_module_abi(&p.work.gen_dir, &p.root)?;
    }
    // (no lift here: the lift's runtime, which the host is compiled against, as this builder's lift writes it)
    if c.mode == build_compile::Mode::Runtime {
        stages::check_tree_module_abi(&p.root)?;
        // (a folder of its own: a lift in the work folder keeps the header that says its units' ABI)
        c.gen_dir = p.work.dir.join("runtime-gen");
        lift::whole::write_runtime(&c.gen_dir)?;
        c.settings.march.get_or_insert_with(|| crate::prebuilt_runtime::CPU.into());
        c.settings.build_stamp = Some(crate::prebuilt_runtime::STAMP.into());
        // (as a player's build is: no console window, the shaders prepared before the title)
        c.settings.release = true;
        if let Some(library) = rust {
            if !library.is_file() {
                return Err(Error::format(library.display().to_string(), "no such library: the game's Rust"));
            }
            use build_compile::rust::{Carried, Target};
            let target = if c.settings.windows { Target::WindowsGnu } else { Target::this_system() };
            c.carried_rust = Some(Carried { target, library: library.to_path_buf() });
        }
    }
    // (over the runtime a build of this tree is made over)
    if matches!(c.mode, build_compile::Mode::Game | build_compile::Mode::DryRun) {
        let named = crate::prebuilt_runtime::switch(env);
        let runtime = crate::prebuilt_runtime::chosen(&p.root, c.settings.windows, named.as_deref())?;
        // (a release's check: the runtime the program carries, whole and its own)
        if c.mode == build_compile::Mode::DryRun {
            r.log(match &runtime {
                Some((_, m)) => format!("dry run: the prebuilt runtime: carried, {}", m.version),
                None => "dry run: the prebuilt runtime: not carried".into(),
            });
        }
        c.runtime = runtime.map(|(dir, _)| dir);
    }
    // (the units' texts the lift did not write, made again as the compile needs them; only where it compiles the
    // lifted units, so that the lift's switches are not read, nor refused, for the renderer alone or a dry run)
    let texts = match c.mode {
        build_compile::Mode::Game | build_compile::Mode::GameOnly => {
            stages::lift_texts(&alone_ask(&p.root, &p.work, &p.stores, p.jobs), None)?
        }
        build_compile::Mode::RendererOnly
        | build_compile::Mode::DryRun
        | build_compile::Mode::ThirdPartySet(_)
        | build_compile::Mode::Runtime => None,
    };
    c.ir_text = texts.clone().map(|t| build_compile::IrSource(t as std::sync::Arc<dyn build_compile::IrText>));
    let outcome = st.compile.compile(&c, r);
    if let Some(t) = &texts {
        t.note(r, matches!(outcome, Ok(Outcome::Built(_))));
    }
    match outcome? {
        Outcome::Built(b) => Ok(b),
        Outcome::DryRun { units, missing, prebuilt } => {
            // (a release's check of the tools it ships: every file the compile reads, and the third-party set)
            r.log(format!("dry run: the third-party objects: {} of {} in the tools' set", prebuilt.0, prebuilt.1));
            if let Some(first) = missing.first() {
                return Err(Error::player(
                    "tools_incomplete",
                    format!(
                        "Longshot's tools are incomplete: {} files the compile reads are missing, {} among them.",
                        missing.len(),
                        first.display()
                    ),
                ));
            }
            Ok(build_compile::Built { units, ..Default::default() })
        }
        Outcome::ThirdPartySet { objects, .. } => {
            Ok(build_compile::Built { units: objects, compiled: objects, ..Default::default() })
        }
        Outcome::Failed(f) => {
            after_failure(&f, p, r);
            Err(f.error())
        }
    }
}

/// The runtime with no game in it ([`build_compile::Mode::Runtime`]), compiled and written to `dir`
/// ([`crate::prebuilt_runtime`]). `rust`: the game's Rust, made already (a release's job); else cargo's build of the
/// tree's.
pub fn runtime_only(
    p: &Places,
    upscalers: &[Upscaler],
    rust: Option<&Path>,
    dir: &Path,
    st: &Stages,
    r: &Reporter,
) -> Result<build_compile::Built> {
    if upscalers.contains(&Upscaler::Dlss) {
        return Err(Error::format("--runtime", "NVIDIA's DLSS SDK never goes into a runtime for every player"));
    }
    let b = compile_with(p, upscalers, Some(build_compile::Mode::Runtime), rust, st, r)?;
    let s = ToolVars::of_tree(&p.root).settings();
    // (Windows: the Direct3D 12 back end, with the compiler of Mesa's it loads, so that no player downloads it)
    let mesa = match &b.d3d12 {
        Some(_) => Some(runtimes::mesa_for_runtime(&p.cache, r)?),
        None => None,
    };
    let files: Vec<&Path> =
        [&b.game, &b.renderer, &b.d3d12, &mesa].into_iter().flatten().map(PathBuf::as_path).collect();
    let version = build_compile::generated::version::describe(&p.root, s.version.as_deref());
    let cpu = s.march.unwrap_or_else(|| crate::prebuilt_runtime::CPU.into());
    let m = crate::prebuilt_runtime::write(dir, &files, s.windows, version, cpu)?;
    let mb = m.files.values().map(|f| f.size).sum::<u64>() >> 20;
    r.log(format!("the runtime: {} for {}, {mb} MB, in {}", m.version, m.platform, dir.display()));
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_shader_only_build_reads_the_selected_profiles_settings() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::scratch("shaders-only-profile");
        let out = root.join("game");
        let profile = root.join("selected profile");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        let exe = out.join(build_core::game_layout::program_name_here());
        std::fs::create_dir_all(profile.join("settings")).unwrap();
        std::fs::write(profile.join("settings/settings.ini"), "hdr=2\nhdr_tone_mapper=1\n").unwrap();
        std::fs::write(out.join("longshot_options.ini"), "hdr=0\n").unwrap();
        std::fs::write(
            &exe,
            r#"#!/bin/sh
if [ -n "$LONGSHOT_PROFILE" ]; then
    cat "$LONGSHOT_PROFILE/settings/settings.ini" > settings-seen || exit 1
else
    cat longshot_options.ini > settings-seen || exit 1
fi
echo '@@done shaders'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let places = Places {
            root: root.clone(),
            out: out.clone(),
            work: Work::at(root.join("work")),
            stores: Stores { root: root.join("stores") },
            cache: root.join("cache"),
            jobs: 1,
        };
        let mut options = BuildOptions::new(GameSource::Nup(root.join("unused.nup")), &out);
        let reporter = Reporter::to(Format::Text, Box::new(std::io::sink()));
        for (selected, expected) in [(Some(profile), "hdr=2\nhdr_tone_mapper=1\n"), (None, "hdr=0\n")] {
            options.profile = selected;
            shaders_again(&options, &places, &reporter).unwrap();
            assert_eq!(std::fs::read_to_string(out.join("settings-seen")).unwrap(), expected);
        }
    }

    #[test]
    fn a_build_is_of_the_profile_s_game_and_of_an_unsupported_one_only_when_the_player_says_so() {
        let mut o = BuildOptions::new(GameSource::Nup("/g.nup".into()), "/out");
        let plays = |title: &str, build: Option<&str>| {
            Some(crate::play::PlayedGame { title: Some(title.into()), build: build.map(str::to_owned) })
        };
        let mut read = stages::GameRead {
            build_id: "00ff00ff11223344".into(),
            program: Some(0x0100_0000_0000_1000),
            support: games::Support::Generic,
            title: Some("A Game".into()),
            ..stages::GameRead::default()
        };
        let code = |o: &BuildOptions, read: &stages::GameRead| may_build(o, read).map_err(|e| e.code());
        assert_eq!(code(&o, &read), Ok(()), "a developer's build");
        o.played = plays("0100000000001000", None);
        assert_eq!(code(&o, &read), Err("unsupported_build"), "no yes");
        o.played = plays("0100000000001000", Some("aabbccdd"));
        assert_eq!(code(&o, &read), Err("unsupported_build"), "a yes to another version of it");
        o.played = plays("0100000000001000", Some("00ff00ff"));
        assert_eq!(code(&o, &read), Ok(()));
        // (a later Longshot that supports it, and the supported version in the place of the one the player chose)
        let generic = std::mem::replace(&mut read.support, games::Support::Made(&games::games()[0]));
        assert_eq!(code(&o, &read), Ok(()));
        o.played = plays("0100000000001000", Some("aabbccdd"));
        assert_eq!(code(&o, &read), Err("other_version"));
        o.profile = Some("/p".into());
        let said = |o: &BuildOptions, read: &stages::GameRead| may_build(o, read).unwrap_err().to_string();
        let command = "longshot-builder build --profile \"/p\" --game \"/g.nup\"";
        assert!(said(&o, &read).ends_with(command), "{}", said(&o, &read));
        read.support = generic;
        assert!(said(&o, &read).ends_with(&format!("{command} --allow-unsupported")), "{}", said(&o, &read));
        // (a game with two supported versions: neither profile takes the other's)
        let two = games::Game { builds: vec!["11111111".into(), "00ff00ff".into()], ..games::games()[0].clone() };
        read.support = games::Support::Made(Box::leak(Box::new(two)));
        for (id, build, other) in [("1111111133", None, Some("00ff00ff")), ("00ff00ff33", Some("00ff00ff"), None)] {
            read.build_id = id.into();
            assert_eq!(read.build_named(), build);
            o.played = plays("0100000000001000", build);
            assert_eq!(code(&o, &read), Ok(()), "{id}");
            o.played = plays("0100000000001000", other);
            assert_eq!(code(&o, &read), Err("other_version"), "{id}");
        }
        read.support = generic;
        o.played = plays("0100000000002000", Some("00ff00ff"));
        let e = may_build(&o, &read).unwrap_err();
        assert_eq!(e.code(), "other_game");
        assert!(e.to_string().contains("this game file is A Game"), "{e}");
        // (a dump that names no game is never built)
        (read.program, read.support) = (None, games::Support::Unknown);
        assert_eq!(code(&o, &read), Err("unsupported_build"));
    }

    #[test]
    fn the_nvidia_sdks_set_on_the_pc_are_taken_only_by_a_build_with_dlss() {
        let vars = |ngx: bool| {
            move |n: &str| match n {
                "LONGSHOT_NGX_SDK" if ngx => Some("ngx".to_string()),
                "LONGSHOT_SL_SDK" => Some("sl".to_string()),
                _ => None,
            }
        };
        let mut s = build_compile::Settings::from_lookup(vars(true));
        asked_sdks(&mut s, &[Upscaler::Dlss, Upscaler::Fsr4]).unwrap();
        assert_eq!((s.ngx_sdk.as_deref(), s.sl_sdk.as_deref()), (Some(Path::new("ngx")), Some(Path::new("sl"))));
        asked_sdks(&mut s, &[Upscaler::Fsr4]).unwrap();
        assert_eq!((s.ngx_sdk, s.sl_sdk), (None, None));
        let mut s = build_compile::Settings::from_lookup(vars(false));
        assert!(matches!(asked_sdks(&mut s, &[Upscaler::Dlss]), Err(Error::Player { code: "dlss_sdk_missing", .. })));
    }

    #[test]
    fn the_openxr_loader_goes_beside_the_game_with_its_notices() {
        let root = crate::scratch("openxr-loader");
        let places = Places {
            root: root.join("tree"),
            out: root.join("game"),
            work: Work::at(root.join("work")),
            stores: Stores { root: root.join("stores") },
            cache: root.join("cache"),
            jobs: 1,
        };
        let notices = places.root.join("third_party/openxr");
        std::fs::create_dir_all(notices.join("src/external/jsoncpp")).unwrap();
        for f in ["Apache-2.0.txt", "src/external/jsoncpp/LICENSE", "PROVENANCE.md"] {
            std::fs::write(notices.join(f), f).unwrap();
        }
        std::fs::create_dir_all(&places.work.build).unwrap();
        for (windows, loader) in [(true, build_compile::OPENXR_LOADER_DLL), (false, build_compile::OPENXR_LOADER_SO)] {
            let exe = places.work.build.join(build_core::game_layout::program_name(windows));
            std::fs::write(&exe, b"the game").unwrap();
            let built = build_compile::Built { game: Some(exe), ..build_compile::Built::default() };
            let into = |files: &[(PathBuf, PathBuf)]| -> Vec<PathBuf> {
                files.iter().map(|(_, to)| to.strip_prefix(&places.out).unwrap().to_path_buf()).collect()
            };
            // (a builder without tools.lock's openxr: the compile put none in the build folder, and none is installed)
            let _ = std::fs::remove_file(places.work.build.join(loader));
            let (files, _) = finished_files(&places, &built, windows).unwrap();
            assert!(!into(&files).contains(&PathBuf::from(loader)), "{windows}: no loader made, none installed");
            std::fs::write(places.work.build.join(loader), b"the loader").unwrap();
            let (files, _) = finished_files(&places, &built, windows).unwrap();
            let placed = into(&files);
            // (a macOS build, the same call on a Mac: MACOS_BESIDE, no loader)
            let ships = windows || !cfg!(target_os = "macos");
            assert_eq!(placed.contains(&PathBuf::from(loader)), ships, "{windows}: beside the executable, {placed:?}");
            for f in ["Apache-2.0.txt", "src/external/jsoncpp/LICENSE", "PROVENANCE.md"] {
                let at = Path::new("data/licenses/openxr").join(f);
                assert!(placed.contains(&at), "{windows}: {}", at.display());
            }
            let other = if windows { build_compile::OPENXR_LOADER_SO } else { build_compile::OPENXR_LOADER_DLL };
            std::fs::write(places.work.build.join(other), b"the other system's").unwrap();
            let (files, _) = finished_files(&places, &built, windows).unwrap();
            assert!(!into(&files).contains(&PathBuf::from(other)), "{windows}: the other system's loader is not taken");
            std::fs::remove_file(places.work.build.join(other)).unwrap();
        }
    }

    /// The body, serif and emoji fonts are compiled into the game by game/crates/ui; clause 2 of their licence
    /// (third_party/noto-color-emoji/OFL.txt) asks its text with every bundled copy, so each part's OFL.txt goes
    /// into the game folder with the rest of the notices (review 4680 F2).
    #[test]
    fn the_compiled_in_fonts_ship_their_ofl_texts_in_the_game_folder() {
        let root = crate::scratch("font-notices");
        let places = Places {
            root: root.join("tree"),
            out: root.join("game"),
            work: Work::at(root.join("work")),
            stores: Stores { root: root.join("stores") },
            cache: root.join("cache"),
            jobs: 1,
        };
        for part in ["fonts/atkinson-hyperlegible-next", "fonts/libertinus", "noto-color-emoji"] {
            let at = places.root.join("third_party").join(part);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("OFL.txt"), format!("the {part} OFL")).unwrap();
        }
        std::fs::create_dir_all(&places.work.build).unwrap();
        let exe = places.work.build.join(build_core::game_layout::program_name(false));
        std::fs::write(&exe, b"the game").unwrap();
        let built = build_compile::Built { game: Some(exe), ..build_compile::Built::default() };
        let (files, _) = finished_files(&places, &built, false).unwrap();
        let placed: Vec<PathBuf> =
            files.iter().map(|(_, to)| to.strip_prefix(&places.out).unwrap().to_path_buf()).collect();
        for dest in ["atkinson-hyperlegible-next", "libertinus", "noto-color-emoji"] {
            let at = Path::new("data/licenses").join(dest).join("OFL.txt");
            assert!(placed.contains(&at), "{}: {placed:?}", at.display());
        }
    }

    /// A game built with no package, then with its own in the same folder: `lacks::after_play` goes by the file.
    #[test]
    fn the_list_of_what_a_game_lacks_goes_once_the_game_has_a_package() {
        let d = crate::scratch("lacks-left-over");
        let out = d.join("game");
        let files: Vec<_> = ["longshot-game", crate::lacks::FILE]
            .iter()
            .map(|n| {
                std::fs::write(d.join(n), n).unwrap();
                (d.join(n), out.join(n))
            })
            .collect();
        let install = |files: &[(PathBuf, PathBuf)]| {
            folder::install(&out, files, &[], &left_over(&out, files, false), None).unwrap().removed
        };
        assert!(install(&files).is_empty() && install(&files).is_empty(), "this build's own stays");
        assert!(out.join(crate::lacks::FILE).is_file());
        assert_eq!(install(&files[..1]), [crate::lacks::FILE]);
        assert!(!out.join(crate::lacks::FILE).exists() && out.join("longshot-game").is_file());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_link_forgets_the_objects_only_when_they_are_what_failed() {
        assert!(objects_at_fault("ld.lld: error: undefined symbol: f_80000020"));
        assert!(objects_at_fault("lld-link: error: obj/a.o: is not a COFF file"));
        assert!(objects_at_fault("ld.lld: error: obj/lifted_3.o: file is too short"));
        assert!(objects_at_fault("ld.lld: error: duplicate symbol: f_80000020"));
        assert!(objects_at_fault("obj/a.o: multiple definition of `f_80000020'; obj/b.o: first defined here"));
        assert!(!objects_at_fault("clang: error: unable to execute command: Killed"));
        assert!(!objects_at_fault("ld.lld: error: failed to write output 'longshot': No space left on device"));
        assert!(!objects_at_fault("clang: error: linker command failed due to signal (use -v to see invocation)"));
    }

    #[test]
    fn a_failed_game_link_forgets_its_thinlto_cache_whatever_it_said() {
        let root = crate::scratch("failed-link");
        let places = Places {
            root: root.join("tree"),
            out: root.join("game"),
            work: Work::at(root.join("work")),
            stores: Stores { root: root.join("stores") },
            cache: root.join("cache"),
            jobs: 1,
        };
        let (cache, obj) = (places.work.dir.join(build_compile::LTO_CACHE), places.work.build.join("obj"));
        // (a damaged entry shows as the functions it lacks, or as an object lld cannot read; a killed linker leaves the
        // objects)
        for (stopped, text, cache_stays, objects_stay) in [
            (Stopped::GameLink, "ld.lld: error: undefined symbol: f_80000020", false, false),
            (Stopped::GameLink, "clang: error: unable to execute command: Killed", false, true),
            (Stopped::RendererLink, "ld.lld: error: undefined symbol: vk_draw", true, true),
            (Stopped::Compile, "", true, true),
        ] {
            for d in [&cache, &obj] {
                std::fs::create_dir_all(d).unwrap();
                std::fs::write(d.join("llvmcache-1"), b"").unwrap();
            }
            let failure = Failure { stopped, units: Vec::new(), text: text.into(), objects: Vec::new() };
            after_failure(&failure, &places, &Reporter::to(Format::Text, Box::new(std::io::sink())));
            assert_eq!(cache.exists(), cache_stays, "{stopped:?}: {text}");
            assert_eq!(obj.join("llvmcache-1").exists(), objects_stay, "{stopped:?}: {text}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
