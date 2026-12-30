//! The game's Rust in the object store: `liblongshot_rs.a` by a key of every input it is built from, and one shared
//! cargo build for the PC (docs/dev/reference/build.md, "The game's Rust in the store").
//!
//! ```text
//! <store>/rust/libs/<key>/<library>     a built library, by its key ([`Inputs::key`]); `.used` its last use
//! <store>/rust/work/<tl>/src/           the one copy of the Rust's sources cargo builds ([`sync`])
//! <store>/rust/work/<tl>/target/        cargo's one target folder for it
//! <store>/rust/work/<tl>.lock           held while a build syncs `src/` and runs cargo
//! ```
//!
//! The key hashes every file the library is built from ([`gather`]: the crates longshot-rs needs, the workspace's
//! Cargo.toml and Cargo.lock, and what their build scripts and `include_*!` read), the toolchain (`rustc -vV`, `cargo
//! -V`), the target, the C compilers cargo is given and the variables that change a Rust build. It names no folder:
//! two checkouts (two jj workspaces, two commits) whose Rust is the same have one key, and the second links the first's
//! library without running cargo at all.
//!
//! On a miss, cargo builds from `src/`, the same folder for every checkout (`<tl>`: one for each toolchain and
//! Cargo.lock): its files are copied in when their bytes changed, so an unchanged file keeps its time and cargo builds
//! again only the crates that changed (and their dependents); the ~190 crates from crates.io compile once for
//! the PC. No other checkout's target folder holds a stale build script's output, as a target folder shared between
//! checkouts did. `--remap-path-prefix` names `src/` `/longshot` in what it builds. A build may wait minutes for the
//! folder: it reads the tree again when it has it, and the library's key is of what was copied.
//!
//! The store's Rust is kept to [`DEFAULT_MB`] (`LONGSHOT_RUST_STORE_MB`): after each cargo build, the least recently
//! used libraries and target folders go until it fits (never the one just used). It is apart from the cache's budget
//! (build_driver::storage): one warm target folder would be most of its 12 GB, and it would let it go each build.

use build_base::lock::is_link;
use build_core::{Error, IoContext, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The size the store's Rust is kept to when `LONGSHOT_RUST_STORE_MB` names none: 30 GB (a warm target folder for
/// Linux and one for Windows, and a few hundred libraries).
pub const DEFAULT_MB: u64 = 30 * 1024;

/// The key's format: a new one makes every key and every work folder's name new. v2: v1's [`sync`] copied a file with
/// its source's time on Windows, so a work folder could keep crates from earlier sources and a library be stored under
/// sources it lacked. v3: v2 named a file saved while its build waited by what it had been, in the key and in the work
/// folder; it left there, unnamed, what a copy cut short had put in, a mod of another checkout for one; and it lost a
/// file renamed by its case alone on Windows and macOS. A builder with either still syncs its own format's folders, and
/// in one shared with this one it would leave such crates again: the names stay apart. Keep them apart while builders
/// with v1's or v2's are in use.
const FORMAT: &str = "longshot-rs store v3";

/// What the library's build reads besides the crates (theirs: [`closure`]), from the tree's root: the folders and files
/// the game's build scripts and `include_*!` name. A file missing from it fails cargo's build, never a wrong library.
const EXTRA: &[&str] = &[
    // (game/modapi, game/strings, the mods' folders: api's, game-sites' and longshot-game's build scripts)
    "game",
    // (the game packages: their game.toml and sites.toml, and their code: games', game-sites' and game-code's build scripts)
    "games",
    // (script's build compiles QuickJS)
    "third_party/quickjs-ng",
    // (game/crates/renhdrum's sources)
    "third_party/renhdrum/src",
    "third_party/fonts",
    // (the game UI's emoji face is embedded directly)
    "third_party/noto-color-emoji",
    "third_party/oxc-runtime",
    "docs/modding/template",
    "assets/longshot.png",
    // (the game UI's marks are resized at build time; its display face is embedded directly)
    "assets/branding/longshot-hero.png",
    "assets/branding/longshot-standalone.png",
    "builder/crates/ui/fonts/LongshotDisplay-Black.ttf",
    "tests/mod_vectors",
    // (build-core's build script reads the switch table: a build dependency of the game's)
    "gpu/vk/switches.def",
    // (api's build script makes the shaders current (gen-shaders, with the glslang tools.lock pins); it writes nothing
    // when gen/shaders/STAMP is: STAMP's files, [`stamp_files`])
    "tools.lock",
    "gen/shaders",
];

/// Folders never walked: version control's, cargo's and npm's output.
const SKIP: &[&str] = &[".git", ".jj", "target", "node_modules"];

/// The variables whose value changes what cargo builds, past the C compilers ([`crate::rust::cc_env`]).
fn affects(name: &str) -> bool {
    matches!(
        name,
        "RUSTFLAGS"
            | "CARGO_ENCODED_RUSTFLAGS"
            | "CARGO_BUILD_RUSTFLAGS"
            | "LONGSHOT_GLSLANG"
            | "LONGSHOT_REQUIRE_SHADERS"
    ) || name.starts_with("CARGO_PROFILE_")
        // (but CARGO_TARGET_DIR, each checkout's own and replaced by the store's: it changes no output)
        || (name.starts_with("CARGO_TARGET_") && name != "CARGO_TARGET_DIR")
}

/// The Rust's inputs, from one tree.
#[derive(Clone, Debug)]
pub struct Inputs {
    /// (path from the root, `/`-separated) to (the file, its SHA-256), sorted.
    pub files: BTreeMap<String, (PathBuf, String)>,
    /// The workspace's Cargo.toml as cargo is given it: its members only the crates the library needs.
    pub manifest: String,
    /// Each of those crates' Cargo.toml as cargo is given it (by its path from the root): without its dev
    /// dependencies ([`without_dev`]). Its SHA-256 in [`Inputs::files`] is this text's. And Cargo.lock's text, when its
    /// SHA-256 there is of what it locks ([`locked`]).
    pub members: BTreeMap<String, String>,
}

impl Inputs {
    /// The key of a build of these inputs with `toolchain` (`rustc -vV` and `cargo -V`'s words) for `triple`, with the
    /// C compilers `cc` and the variables `env` (`affects`'s).
    pub fn key(&self, toolchain: &str, triple: &str, cc: &[(String, OsString)], env: &[(String, String)]) -> String {
        build_base::key::sha256_hex(self.key_text(toolchain, triple, cc, env).as_bytes())
    }

    /// What [`Inputs::key`] hashes, a line each (`<name>\t<value>`): kept beside the library (`key.txt`), so two keys
    /// that should be one can be told apart with a diff.
    pub fn key_text(
        &self,
        toolchain: &str,
        triple: &str,
        cc: &[(String, OsString)],
        env: &[(String, String)],
    ) -> String {
        let mut t = String::new();
        let mut line = |a: &str, b: &str| t.push_str(&format!("{a}\t{}\n", b.replace('\n', "\\n")));
        line(FORMAT, toolchain);
        line("target", triple);
        line("profile", "game");
        let mut cc: Vec<(String, String)> = cc.iter().map(|(k, v)| (k.clone(), v.to_string_lossy().into())).collect();
        cc.sort();
        for (k, v) in cc.iter().chain(env) {
            line(k, v);
        }
        line("Cargo.toml", &build_base::key::sha256_hex(self.manifest.as_bytes()));
        for (rel, (_, sha)) in &self.files {
            line(rel, sha);
        }
        t
    }
}

/// The variables of `get` (the environment) that change a Rust build, sorted.
pub fn affecting_env(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vars.filter(|(k, _)| affects(k)).collect();
    v.sort();
    v
}

fn sha256_file(p: &Path) -> Result<String> {
    Ok(build_base::key::sha256_file(p).at(p)?.0)
}

/// The tree's Rust inputs ([`EXTRA`], the crates longshot-rs needs, Cargo.lock, the files gen/shaders/STAMP names).
pub fn gather(root: &Path) -> Result<Inputs> {
    let manifest_path = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest_path).at(&manifest_path)?;
    let mut ws: toml::Table = text.parse().map_err(|e| Error::format("the workspace's Cargo.toml", format!("{e}")))?;
    let crates = closure(root, &ws)?;
    let mut rels: BTreeSet<String> = BTreeSet::new();
    for c in &crates {
        walk(root, c, &mut rels);
    }
    for e in EXTRA {
        walk(root, e, &mut rels);
    }
    rels.extend(stamp_files(root));
    rels.insert("Cargo.lock".into());
    rels.remove("Cargo.toml");
    let members: BTreeSet<String> = crates.iter().map(|c| format!("{c}/Cargo.toml")).collect();
    let (mut files, mut texts) = (BTreeMap::new(), BTreeMap::new());
    let lock_path = root.join("Cargo.lock");
    for rel in rels {
        let p = rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
        if !p.is_file() {
            continue;
        }
        let sha = if members.contains(&rel) {
            let text = without_dev(&fs::read_to_string(&p).at(&p)?, &p)?;
            let sha = build_base::key::sha256_hex(text.as_bytes());
            texts.insert(rel.clone(), text);
            sha
        } else {
            sha256_file(&p)?
        };
        files.insert(rel, (p, sha));
    }
    // (the lock keyed by what it locks for the library: a crate only a test or another program takes changes no build)
    if let Ok(text) = fs::read_to_string(&lock_path)
        && let Some(locked) = locked(&text, &ws, &texts)
    {
        files.insert("Cargo.lock".into(), (lock_path, build_base::key::sha256_hex(locked.as_bytes())));
        texts.insert("Cargo.lock".into(), text);
    }
    Ok(Inputs { files, manifest: trimmed_manifest(&mut ws, &crates), members: texts })
}

/// What `lock` (Cargo.lock) locks for the crates of `members` (their manifests as cargo is given them, without dev
/// dependencies): each package they reach, a line each, sorted. `None` when it cannot be told (a lock or a manifest
/// not as cargo writes them, a crate the lock lacks): the whole file is the key then.
fn locked(lock: &str, ws: &toml::Table, members: &BTreeMap<String, String>) -> Option<String> {
    let lock: toml::Table = lock.parse().ok()?;
    let packages = lock.get("package")?.as_array()?;
    let field = |i: usize, k: &str| packages[i].get(k).and_then(|v| v.as_str());
    let deps = |i: usize| -> Vec<&str> {
        packages[i]
            .get("dependencies")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str())
            .collect()
    };
    // (a lock's dependency: `name`, `name version` or `name version (source)`, as much as tells it apart)
    let found = |dep: &str| {
        let mut w = dep.splitn(3, ' ');
        let (name, version) = (w.next(), w.next());
        let source = w.next().map(|s| s.trim_matches(['(', ')']));
        (0..packages.len()).find(|&i| {
            field(i, "name") == name
                && version.is_none_or(|v| field(i, "version") == Some(v))
                && source.is_none_or(|s| field(i, "source").is_some_and(|f| f.split('#').next() == s.split('#').next()))
        })
    };
    let shared = ws.get("workspace").and_then(|w| w.get("dependencies"));
    let mut reached: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    let mut todo: Vec<&str> = Vec::new();
    for text in members.values() {
        let t: toml::Table = text.parse().ok()?;
        let name = t.get("package")?.get("name")?.as_str()?;
        let i = (0..packages.len()).find(|&i| field(i, "name") == Some(name) && field(i, "source").is_none())?;
        // (each dependency's package and the version its manifest asks for)
        let mut takes: Vec<(String, Option<String>)> = Vec::new();
        let targets =
            t.get("target").and_then(|v| v.as_table()).into_iter().flatten().filter_map(|(_, c)| c.as_table());
        for table in std::iter::once(&t).chain(targets) {
            for k in ["dependencies", "build-dependencies"] {
                for (dep, v) in table.get(k).and_then(|v| v.as_table()).into_iter().flatten() {
                    let of_ws = v.get("workspace").and_then(|w| w.as_bool()) == Some(true);
                    let v = if of_ws { shared.and_then(|s| s.get(dep)).unwrap_or(v) } else { v };
                    let asked = v.as_str().or_else(|| v.get("version").and_then(|r| r.as_str()));
                    let package = v.get("package").and_then(|p| p.as_str()).unwrap_or(dep);
                    takes.push((package.to_owned(), asked.map(str::to_owned)));
                }
            }
        }
        // (the lock gives a version beside a name only where it locks several of that name: one may be a test's)
        let taken = |d: &&str| {
            let mut w = d.split(' ');
            let (name, version) = (w.next().unwrap_or(""), w.next());
            takes.iter().any(|(n, asked)| {
                n == name && asked.as_deref().zip(version).is_none_or(|(asked, version)| may_lock(asked, version))
            })
        };
        let kept: Vec<&str> = deps(i).into_iter().filter(taken).collect();
        todo.extend(&kept);
        reached.insert(i, kept);
    }
    while let Some(dep) = todo.pop() {
        let i = found(dep)?;
        if let std::collections::btree_map::Entry::Vacant(e) = reached.entry(i) {
            let all = deps(i);
            todo.extend(&all);
            e.insert(all);
        }
    }
    // (each dependency as the package it is, not as the lock writes it: cargo adds its version and source only while
    // another package of that name is locked, a test's too)
    let package = |i: usize| ["name", "version", "source"].map(|k| field(i, k).unwrap_or("")).join(" ");
    let mut lines = Vec::new();
    for (&i, deps) in &reached {
        let mut deps: Vec<String> = deps.iter().map(|d| found(d).map(package)).collect::<Option<_>>()?;
        deps.sort();
        lines.push(format!("{} {} [{}]\n", package(i), field(i, "checksum").unwrap_or(""), deps.join(", ")));
    }
    lines.sort();
    Some(lines.concat())
}

/// Whether cargo may lock `version` for a manifest that asks for `asked`: of a plain requirement (`1.2`, `^0.8`,
/// `=1.2.3`), the same numbers up to the first that is not 0; `true` for any other, which is not read here (a package
/// too many in the key costs a build, one too few would serve an old library).
fn may_lock(asked: &str, version: &str) -> bool {
    let plain = asked.trim().trim_start_matches(['^', '=']).trim();
    let numbers: Option<Vec<u64>> =
        plain.split(['-', '+']).next().unwrap_or("").split('.').map(|n| n.parse().ok()).collect();
    let Some(numbers) = numbers else { return true };
    let mut has = version.split(['.', '-', '+']).map(|n| n.parse::<u64>().ok());
    for n in numbers {
        if has.next().flatten() != Some(n) {
            return false;
        }
        if n != 0 {
            break;
        }
    }
    true
}

/// A crate's Cargo.toml without its dev dependencies (`[dev-dependencies]`, and each target's): the library's build
/// neither builds them nor takes their features (resolver 2), and with them gone cargo resolves without their crates,
/// which then neither key the library nor are copied ([`closure`]). The lock's versions of the rest stay.
fn without_dev(text: &str, path: &Path) -> Result<String> {
    let mut t: toml::Table = text.parse().map_err(|e| Error::format(path.display().to_string(), format!("{e}")))?;
    t.remove("dev-dependencies");
    if let Some(toml::Value::Table(targets)) = t.get_mut("target") {
        for (_, cfg) in targets.iter_mut() {
            if let toml::Value::Table(cfg) = cfg {
                cfg.remove("dev-dependencies");
            }
        }
    }
    toml::to_string(&t).map_err(|e| Error::format(path.display().to_string(), format!("{e}")))
}

/// The workspace's Cargo.toml with only `crates` its members, and only their path dependencies among its own (the
/// rest are not copied: cargo would refuse a member or a path that is not there).
fn trimmed_manifest(ws: &mut toml::Table, crates: &BTreeSet<String>) -> String {
    if let Some(toml::Value::Table(w)) = ws.get_mut("workspace") {
        if let Some(toml::Value::Array(m)) = w.get_mut("members") {
            m.retain(|v| v.as_str().is_some_and(|s| crates.contains(s.trim_end_matches('/'))));
        }
        w.remove("default-members");
        if let Some(toml::Value::Table(deps)) = w.get_mut("dependencies") {
            deps.retain(|_, v| match v.get("path").and_then(|p| p.as_str()) {
                Some(p) => crates.contains(&normal(p)),
                None => true,
            });
        }
    }
    toml::to_string(ws).unwrap_or_default()
}

/// A `/`-separated path with its `.` and `..` folded (`a/b/../c` is `a/c`).
fn normal(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out.join("/")
}

/// The crates (their folders from the root) longshot-rs is built from: it and its path dependencies and build
/// dependencies, each one's in turn; not a test's, which the manifests cargo is given leave out ([`without_dev`]). Read
/// from the manifests, so no cargo runs.
pub fn closure(root: &Path, ws: &toml::Table) -> Result<BTreeSet<String>> {
    let ws_paths: BTreeMap<String, String> = ws
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.as_table())
        .map(|d| {
            d.iter()
                .filter_map(|(k, v)| v.get("path").and_then(|p| p.as_str()).map(|p| (k.clone(), normal(p))))
                .collect()
        })
        .unwrap_or_default();
    let mut seen = BTreeSet::new();
    let mut todo = vec!["longshot-rs".to_string()];
    while let Some(dir) = todo.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let path = root.join(&dir).join("Cargo.toml");
        let text = fs::read_to_string(&path).at(&path)?;
        let t: toml::Table = text.parse().map_err(|e| Error::format(path.display().to_string(), format!("{e}")))?;
        let mut tables: Vec<&toml::Table> = Vec::new();
        for k in ["dependencies", "build-dependencies"] {
            tables.extend(t.get(k).and_then(|v| v.as_table()));
        }
        for (_, cfg) in t.get("target").and_then(|v| v.as_table()).into_iter().flatten() {
            for k in ["dependencies", "build-dependencies"] {
                tables.extend(cfg.get(k).and_then(|v| v.as_table()));
            }
        }
        for deps in tables {
            for (name, v) in deps {
                let dep = if v.get("workspace").and_then(|w| w.as_bool()) == Some(true) {
                    ws_paths.get(name).cloned()
                } else {
                    v.get("path").and_then(|p| p.as_str()).map(|p| normal(&format!("{dir}/{p}")))
                };
                if let Some(d) = dep.filter(|d| root.join(d).join("Cargo.toml").is_file()) {
                    todo.push(d);
                }
            }
        }
    }
    Ok(seen)
}

/// Every file under `rel` (a file or a folder, from `root`), but [`SKIP`]'s folders, into `out`.
fn walk(root: &Path, rel: &str, out: &mut BTreeSet<String>) {
    let p = rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
    let Ok(m) = fs::symlink_metadata(&p) else { return };
    if m.is_file() {
        out.insert(rel.to_string());
        return;
    }
    if !m.is_dir() {
        return;
    }
    for e in fs::read_dir(&p).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        walk(root, &format!("{rel}/{name}"), out);
    }
}

/// The files gen/shaders/STAMP names (its inputs, `<sha256>  <path>`, and outputs, `out  <path>`): with them api's
/// build script finds the shaders current and compiles none. Without a STAMP, the shaders' own folders.
fn stamp_files(root: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(root.join("gen/shaders/STAMP")) else {
        let mut v = BTreeSet::new();
        walk(root, "gpu/vk/shaders", &mut v);
        walk(root, "gpu/vk/host_shaders", &mut v);
        return v.into_iter().collect();
    };
    text.lines()
        .filter_map(|l| l.split_once("  ").map(|(_, p)| p.trim().to_string()))
        .filter(|p| build_base::fsx::relative_ok(p))
        .collect()
}

/// The toolchain's words for the key: `rustc -vV` (the `rustc` beside `cargo`, else `RUSTC`'s or the PATH's) and
/// `cargo -V`, run in `cwd` (rustup picks its toolchain by the folder, as it does for the build).
pub fn toolchain(cargo: &Path, cwd: &Path) -> Result<String> {
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let beside = cargo.parent().map(|d| d.join(format!("rustc{exe}"))).filter(|p| p.is_file());
    let rustc = std::env::var_os("RUSTC").map(PathBuf::from).or(beside).unwrap_or_else(|| PathBuf::from("rustc"));
    let run = |p: &Path, arg: &str| -> Result<String> {
        let out = std::process::Command::new(p).arg(arg).current_dir(cwd).output().at(p)?;
        if !out.status.success() {
            return Err(Error::tool(
                format!("{} {arg}", p.display()),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    Ok(format!("{}{}", run(&rustc, "-vV")?, run(cargo, "-V")?))
}

/// Check each component the builder owns before entering it. A missing path is safe to create. Checking only the
/// last component would follow a junction in a parent before we even see it. The caller supplies paths built from
/// fixed names and hashes under root. This checks existing links, not concurrent changes by another program.
pub(crate) fn check_path(root: &Path, path: &Path) -> Result<()> {
    if path != root {
        check_path(root, path.parent().expect("a path in the Rust store"))?;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if is_link(&m) => Err(Error::format(path.display().to_string(), "a link in the Rust store")),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::io(path, e)),
    }
}

/// The store's Rust: its folder (`<store>/rust`) and its size cap.
#[derive(Clone, Debug)]
pub struct RustStore {
    /// `<store>/rust`.
    pub dir: PathBuf,
    /// The bytes it is kept to.
    pub cap: u64,
}

impl RustStore {
    /// The Rust of the object store at `store_root` (crate::store::Store::root), kept to `mb` MB (else [`DEFAULT_MB`]).
    pub fn new(store_root: &Path, mb: Option<u64>) -> RustStore {
        RustStore { dir: store_root.join("rust"), cap: mb.unwrap_or(DEFAULT_MB).saturating_mul(1 << 20) }
    }

    /// The object store (compile/) may be a link to another disk. Check from the layout folder down.
    pub(crate) fn check(&self, path: &Path) -> Result<()> {
        check_path(self.dir.parent().unwrap_or(&self.dir), path)
    }

    /// The folder of the library of `key`.
    pub fn lib_dir(&self, key: &str) -> PathBuf {
        self.dir.join("libs").join(key)
    }

    /// The shared build's folder for toolchain-and-lock `tl`.
    pub fn work(&self, tl: &str) -> PathBuf {
        self.dir.join("work").join(tl)
    }

    /// The library of `key` named `file` put in from `built`: in a folder of its own beside its place, renamed in
    /// whole (another build that made it first wins: the same library).
    pub fn put(&self, key: &str, file: &str, built: &Path, key_text: &str) -> Result<PathBuf> {
        let dir = self.lib_dir(key);
        self.check(&dir.join(file))?;
        if !dir.join(file).is_file() {
            let tmp = build_base::fsx::temporary(&dir);
            fs::create_dir_all(dir.parent().unwrap()).at(&dir)?;
            fs::create_dir(&tmp).at(&tmp)?;
            fs::copy(built, tmp.join(file)).at(built)?;
            fs::write(tmp.join("key.txt"), key_text).at(&tmp)?;
            if build_base::fsx::rename(&tmp, &dir).is_err() {
                let _ = build_base::fsx::remove_tree(&tmp);
            }
        }
        mark(&dir);
        Ok(dir.join(file))
    }

    /// The parts over the cap removed, least recently used first, never `keep` (the work folder just used) nor the
    /// library `keep_lib`: what went, (path, bytes).
    pub fn evict(&self, keep: &Path, keep_lib: &Path) -> Vec<(PathBuf, u64)> {
        let mut parts: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
        for kind in ["libs", "work"] {
            let parent = self.dir.join(kind);
            if self.check(&parent).is_err() {
                continue;
            }
            for e in fs::read_dir(parent).into_iter().flatten().flatten() {
                let p = e.path();
                if !e.metadata().is_ok_and(|m| m.is_dir() && !is_link(&m)) {
                    continue;
                }
                parts.push((used(&p), p.clone(), bytes(&p)));
            }
        }
        let mut total: u64 = parts.iter().map(|p| p.2).sum();
        parts.sort();
        let mut gone = Vec::new();
        for (_, p, b) in parts {
            if total <= self.cap {
                break;
            }
            if p == keep || p == keep_lib {
                continue;
            }
            // (a work folder goes under its lock: one a build holds now stays, and a build that comes for it meanwhile
            // waits until this is over. In one half gone, cargo could build a library without a mod)
            let work = p.parent().is_some_and(|d| d.ends_with("work"));
            let lock = if work { WorkLock::take_free(&p) } else { None };
            if work && lock.is_none() {
                continue;
            }
            if build_base::fsx::remove_tree(&p).is_ok() {
                total -= b;
                gone.push((p, b));
            }
        }
        gone
    }
}

/// The mark of a folder's last use.
const USED: &str = ".used";

/// `dir`'s use marked now.
pub fn mark(dir: &Path) {
    let stamp = dir.join(USED);
    if check_path(&stamp, &stamp).is_ok()
        && let Ok(f) = fs::File::options().create(true).truncate(true).write(true).open(stamp)
    {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn used(dir: &Path) -> SystemTime {
    fs::metadata(dir.join(USED))
        .or_else(|_| fs::metadata(dir))
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn bytes(p: &Path) -> u64 {
    let Ok(m) = fs::symlink_metadata(p) else { return 0 };
    if !m.is_dir() || is_link(&m) {
        return m.len();
    }
    fs::read_dir(p).into_iter().flatten().flatten().map(|e| bytes(&e.path())).sum()
}

fn lock_file(path: &Path) -> Result<fs::File> {
    check_path(path, path)?;
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).at(d)?;
    }
    fs::File::options().create(true).truncate(false).write(true).open(path).at(path)
}

/// The lock of a shared build's work folder, held while it lives.
pub struct WorkLock(#[allow(dead_code)] fs::File);

impl WorkLock {
    /// The lock of `work` taken, waiting for another build that holds it.
    pub fn take(work: &Path) -> Result<WorkLock> {
        let path = work.with_extension("lock");
        let f = lock_file(&path)?;
        f.lock().at(&path)?;
        Ok(WorkLock(f))
    }

    /// The lock of `work` taken, unless another build holds it.
    fn take_free(work: &Path) -> Option<WorkLock> {
        let f = lock_file(&work.with_extension("lock")).ok()?;
        f.try_lock().is_ok().then_some(WorkLock(f))
    }
}

/// The record in `src/` of what [`sync`] put there: `<sha256> <size> <mtime ns> <path>` a line.
const SYNCED: &str = ".longshot-synced";

/// `src` made the inputs' copy, and nothing else: what is not theirs is removed ([`clear`]), then each file is written
/// in, with the time of the sync, when its bytes are not the ones there (an unchanged file keeps its time, so cargo
/// builds it again only when it changed), the workspace's Cargo.toml as cargo is given it. A file saved since it was
/// hashed is copied as it is now, and `inputs` name it so from here on: a key taken after this is of what `src` holds.
/// How many files were copied.
pub fn sync(inputs: &mut Inputs, src: &Path) -> Result<usize> {
    let Inputs { files, manifest, members } = inputs;
    check_path(src, src)?;
    fs::create_dir_all(src).at(src)?;
    // (before the copy: a file renamed by its case alone is one file on Windows and macOS, and a folder can take a
    // file's place)
    clear(src, "", &|rel| files.contains_key(rel) || rel == "Cargo.toml" || rel == SYNCED)?;
    let record = src.join(SYNCED);
    let had: BTreeMap<String, (String, u64, u128)> = fs::read_to_string(&record)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(4, ' ');
            let (sha, size, t, rel) = (it.next()?, it.next()?, it.next()?, it.next()?);
            Some((rel.to_string(), (sha.to_string(), size.parse().ok()?, t.parse().ok()?)))
        })
        .collect();
    let mut manifest_sha = build_base::key::sha256_hex(manifest.as_bytes());
    let mut want: Vec<(&str, &mut String, Option<&Path>)> =
        files.iter_mut().map(|(rel, (p, sha))| (rel.as_str(), sha, Some(p.as_path()))).collect();
    want.push(("Cargo.toml", &mut manifest_sha, None));
    let mut copied = 0;
    let mut now = String::new();
    for (rel, sha, from) in want {
        let to = rel.split('/').fold(src.to_path_buf(), |p, part| p.join(part));
        let same = had.get(rel).is_some_and(|(s, size, t)| s == sha && stat(&to) == Some((*size, *t)));
        if !same {
            // (written, not fs::copy'd: a copy keeps its source's time on Windows, and a change made before the last
            // build here, another checkout's, would look older than it to cargo, which would keep the previous sources'
            // crate. write_replace removes its temporary file when the write or the rename fails)
            match (members.get(rel), from) {
                (Some(text), _) => build_base::fsx::write_replace(&to, text.as_bytes())?,
                (None, Some(f)) => {
                    let bytes = fs::read(f).at(f)?;
                    *sha = build_base::key::sha256_hex(&bytes);
                    build_base::fsx::write_replace(&to, &bytes)?;
                }
                (None, None) => build_base::fsx::write_replace(&to, manifest.as_bytes())?,
            }
            copied += 1;
        }
        let (size, t) = stat(&to).unwrap_or((0, 0));
        now.push_str(&format!("{sha} {size} {t} {rel}\n"));
    }
    build_base::fsx::write_replace(&record, now.as_bytes())?;
    Ok(copied)
}

/// What is under `dir` (`at` from `src/`) and not to `keep`, removed, with the folders that leaves empty; whether
/// anything stays. It goes by what is there, not by the record, which cannot name everything: what a copy cut short put
/// in, what a folder half let go still has. Cargo would build it into the library (api takes a mod by its folder), so
/// what will not go is an error.
fn clear(dir: &Path, at: &str, keep: &dyn Fn(&str) -> bool) -> Result<bool> {
    let mut stays = false;
    let entries: Vec<fs::DirEntry> = fs::read_dir(dir).at(dir)?.collect::<std::io::Result<_>>().at(dir)?;
    for e in entries {
        let (p, rel) = (e.path(), format!("{at}{}", e.file_name().to_string_lossy()));
        let ty = e.file_type().at(&p)?;
        if ty.is_dir() {
            #[cfg(windows)]
            check_path(&p, &p)?;
            if clear(&p, &format!("{rel}/"), keep)? {
                stays = true;
            } else {
                fs::remove_dir(&p).at(&p)?;
            }
        } else if ty.is_file() && keep(&rel) {
            stays = true;
        } else {
            build_base::fsx::remove_file(&p)?;
        }
    }
    Ok(stays)
}

fn stat(p: &Path) -> Option<(u64, u128)> {
    let m = fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos();
    Some((m.len(), t))
}

/// The name of a shared build's work folder: the toolchain's and the hash of what Cargo.lock locks for the library.
pub fn work_name(toolchain: &str, inputs: &Inputs) -> String {
    let lock = inputs.files.get("Cargo.lock").map(|(_, s)| s.as_str()).unwrap_or("");
    build_base::key::sha256_hex(format!("{FORMAT}\n{toolchain}\n{lock}").as_bytes())[..16].to_string()
}

#[cfg(test)]
pub(crate) fn link_dir(to: &Path, link: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).unwrap();
    #[cfg(windows)]
    {
        // (cmd takes a path's / for a switch)
        let [name, to] = [link, to].map(|p| p.to_str().unwrap().replace('/', "\\"));
        let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J", &name, &to]).output().unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// A tree like the workspace: longshot-rs over a game crate over a builder crate, and a builder crate it does not
    /// need (its member and path dependency left out of the manifest cargo is given).
    fn tree(name: &str) -> PathBuf {
        let d = crate::testdir(name);
        write(
            &d,
            "Cargo.toml",
            "[workspace]\nmembers = [\"builder/crates/lift\", \"builder/crates/core\", \"game/crates/g\", \
             \"longshot-rs\"]\n[workspace.dependencies]\ng = { path = \"game/crates/g\" }\n\
             core = { path = \"builder/crates/core\" }\nlift = { path = \"builder/crates/lift\" }\nserde = \"1\"\n",
        );
        write(&d, "Cargo.lock", "lock\n");
        write(&d, "longshot-rs/Cargo.toml", "[package]\nname = \"longshot-rs\"\n[dependencies]\ng.workspace = true\n");
        write(&d, "longshot-rs/src/lib.rs", "");
        write(
            &d,
            "game/crates/g/Cargo.toml",
            "[package]\nname = \"g\"\n[build-dependencies]\ncore = { path = \"../../../builder/crates/core\" }\n\
             [dev-dependencies]\nlift.workspace = true\n[target.'cfg(unix)'.dev-dependencies]\nlift.workspace = true\n",
        );
        write(&d, "game/crates/g/src/lib.rs", "pub fn g() {}");
        write(&d, "game/crates/g/target/junk", "x");
        write(&d, "builder/crates/core/Cargo.toml", "[package]\nname = \"core\"\n");
        write(&d, "builder/crates/core/src/lib.rs", "");
        write(&d, "builder/crates/lift/Cargo.toml", "[package]\nname = \"lift\"\n");
        write(&d, "builder/crates/lift/src/lib.rs", "");
        write(&d, "gen/shaders/STAMP", "glslang 16\nabc  gpu/vk/shaders/a.vert\nout  gpu/vk/shaders/a_spv.h\n");
        write(&d, "gpu/vk/shaders/a.vert", "v");
        write(&d, "gpu/vk/shaders/a_spv.h", "h");
        write(&d, "gpu/vk/shaders/other.c", "not the Rust's");
        write(&d, "gpu/vk/switches.def", "SW(A, keep, bool, \"x\", \"y\")\n");
        d
    }

    #[test]
    fn the_inputs_are_the_crates_it_needs_and_what_their_builds_read() {
        let d = tree("rust-store-inputs");
        let i = gather(&d).unwrap();
        let names: Vec<&str> = i.files.keys().map(String::as_str).collect();
        assert!(names.contains(&"builder/crates/core/src/lib.rs"), "a build dependency's crate: {names:?}");
        assert!(names.contains(&"gpu/vk/shaders/a_spv.h") && names.contains(&"gpu/vk/shaders/a.vert"), "STAMP's");
        assert!(
            names.contains(&"gpu/vk/switches.def"),
            "the switch table, build-core's build script's (in the key too)"
        );
        assert!(
            !names.iter().any(|n| n.contains("lift") || n.contains("target") || n.ends_with("other.c")),
            "{names:?}"
        );
        assert!(names.contains(&"Cargo.lock") && !names.contains(&"Cargo.toml"));
        assert!(i.manifest.contains("builder/crates/core") && !i.manifest.contains("lift"), "{}", i.manifest);
        assert!(i.manifest.contains("serde"), "a registry dependency stays");
        let g = &i.members["game/crates/g/Cargo.toml"];
        assert!(g.contains("core") && !g.contains("dev-dependencies") && !g.contains("lift"), "{g}");
    }

    /// Every `include_bytes!` and `include_str!` with a plain path in code a base's pack build compiles lands
    /// inside an [`EXTRA`] entry: a full checkout compiles either way, so only a pack build misses what EXTRA
    /// leaves out, and it misses late, in a store shared across checkouts. A crate's tests and examples are not
    /// compiled by that build (`cargo build -p longshot-rs`), so their includes of anything are not its inputs.
    #[test]
    fn the_game_includes_are_all_in_extra() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap();
        let mut missed: Vec<String> = Vec::new();
        let mut folders = vec![root.join("game")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    if name != "tests" && name != "examples" {
                        folders.push(path);
                    }
                    continue;
                }
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if path.extension().is_none_or(|x| x != "rs") || name == "tests.rs" || name.ends_with("_tests.rs") {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap_or_default();
                let text = strip_cfg_test(&text);
                let from = path.strip_prefix(&root).unwrap();
                let from_dir = from.parent().unwrap_or(Path::new("")).to_string_lossy().replace('\\', "/");
                missed.extend(missed_includes(&from_dir, &text).into_iter().map(|j| format!("{j} (in {from_dir})")));
            }
        }
        assert!(missed.is_empty(), "EXTRA misses: {missed:?}");
    }

    /// The plain-path includes of `text` (a file whose folder is `from_dir`) that no [`EXTRA`] entry covers:
    /// each one reported as the repository-relative path it resolves to. `text` already has its `cfg(test)`
    /// items stripped. Multiline calls count: rustfmt moves a long literal onto its own line, and the pack
    /// build misses such an include just the same. A macro given anything but a plain literal (`concat!`
    /// and friends) has nothing here to resolve, so it is skipped.
    fn missed_includes(from_dir: &str, text: &str) -> Vec<String> {
        let mut missed: Vec<String> = Vec::new();
        for mac in ["include_bytes!(", "include_str!("] {
            let mut at = 0;
            while let Some(found) = text[at..].find(mac) {
                at += found + mac.len();
                let rest = text[at..].trim_start();
                // (no plain path right after the macro, nothing to resolve)
                let Some(end) = rest.strip_prefix('"').and_then(|r| r.find('"')) else { continue };
                let mut parts: Vec<&str> = Vec::new();
                for c in from_dir.split('/').chain(rest[1..=end].split('/')) {
                    match c {
                        "." | "" => {}
                        ".." => {
                            parts.pop();
                        }
                        c => parts.push(c),
                    }
                }
                let joined = parts.join("/");
                if !EXTRA.iter().any(|e| joined == *e || joined.starts_with(&format!("{e}/"))) {
                    missed.push(joined);
                }
            }
        }
        missed
    }

    /// The scan reads a literal even when rustfmt moved it to the next line: a guard that only answered
    /// single-line calls would let the next embedded font pass the check and still break pack builds.
    #[test]
    fn a_multiline_include_is_scanned_too() {
        let dangling =
            "static FONT: &[u8] = include_bytes!(\n    \"../../../../third_party/made-up-font/font.ttf\",\n);\n";
        assert_eq!(missed_includes("game/crates/ui/src", dangling), vec!["third_party/made-up-font/font.ttf"]);
        let covered =
            "static FONT: &[u8] = include_str!(\n    \"../../../../third_party/noto-color-emoji/OFL.txt\",\n);\n";
        assert!(missed_includes("game/crates/ui/src", covered).is_empty());
        assert!(
            missed_includes("game/crates/ui/src", "static S: &str = include_str!(concat!(\"a\", \"b\"));").is_empty()
        );
    }

    /// Every [`EXTRA`] entry still names something in the tree: a stale or misspelled one hides a build script's
    /// input, which the include scan above cannot see. Two entries are made by the repository's own steps (its
    /// test pipeline's vectors, the shader stage's folder), so their absence in a plain checkout is allowed;
    /// once present, even those must be where the entry says.
    #[test]
    fn extra_entries_name_something_there() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let made_by_steps = ["tests/mod_vectors", "gen/shaders"];
        for e in EXTRA {
            if made_by_steps.contains(e) && !root.join(e).exists() {
                continue;
            }
            assert!(root.join(e).exists(), "EXTRA names {e}, which is not there");
        }
    }

    /// `text` with every `#[cfg(test...)]` item's lines blanked: a text scan's cheap stand-in for what cargo
    /// leaves out of the library's build (the attribute, then its item; an item whose braces open on a later
    /// line is counted from there, and `mod tests;` bodies live in files the scan already skips).
    fn strip_cfg_test(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            out.push('\n');
            if !line.trim_start().starts_with("#[cfg(test") {
                out.push_str(line);
                continue;
            }
            let mut item = None;
            for next in lines.by_ref() {
                let t = next.trim_start();
                if t.is_empty() || t.starts_with('#') || t.starts_with('/') {
                    continue;
                }
                item = Some(next);
                break;
            }
            let Some(mut line) = item else { break };
            let mut depth = 0i32;
            loop {
                for c in line.chars() {
                    if c == '{' {
                        depth += 1;
                    } else if c == '}' {
                        depth -= 1;
                    }
                }
                if depth <= 0 && line.contains('{') {
                    break;
                }
                if !line.contains('{') && depth == 0 {
                    break; // (`mod tests;`: no body here)
                }
                let Some(next) = lines.next() else { break };
                line = next;
            }
        }
        out
    }

    /// A test's dependency neither keys the library nor is copied: cargo is given the manifests without them.
    #[test]
    fn a_dev_dependency_is_no_input() {
        let (a, b) = (tree("rust-store-dev-a"), tree("rust-store-dev-b"));
        let key = |d: &Path| gather(d).unwrap().key("rustc 1", "t", &[], &[]);
        let g = fs::read_to_string(b.join("game/crates/g/Cargo.toml")).unwrap();
        write(&b, "game/crates/g/Cargo.toml", &g.replacen("lift.workspace = true\n", "", 1));
        assert_eq!(key(&a), key(&b), "a dev dependency dropped: the same key");
        write(&b, "builder/crates/lift/src/lib.rs", "pub fn changed() {}");
        assert_eq!(key(&a), key(&b), "a dev dependency's source changed: the same key");
        let src = b.join("store/src");
        sync(&mut gather(&b).unwrap(), &src).unwrap();
        let copied = fs::read_to_string(src.join("game/crates/g/Cargo.toml")).unwrap();
        assert!(!copied.contains("dev-dependencies") && !src.join("builder/crates/lift").exists(), "{copied}");
        write(
            &b,
            "game/crates/g/Cargo.toml",
            &g.replace("[build-dependencies]\n", "[dependencies]\nlift.workspace = true\n[build-dependencies]\n"),
        );
        assert_ne!(key(&a), key(&b), "a dependency added: a new key");
    }

    /// The lock keys the library by the packages it reaches: one only a test's crate takes, or only another of the
    /// workspace's crates, changes neither the key nor the shared build's folder; one it is built from changes both.
    #[test]
    fn a_locked_package_only_a_test_takes_is_no_input() {
        let d = tree("rust-store-lock");
        let g = fs::read_to_string(d.join("game/crates/g/Cargo.toml")).unwrap();
        write(
            &d,
            "game/crates/g/Cargo.toml",
            &format!(
                "{g}proptest = \"1\"\nrand = \"0.9\"\n[dependencies]\nrand = \"0.8.5\"\nserde.workspace = true\nother = {{ package = \"renamed\", version = \"1\" }}\n"
            ),
        );
        let lock_with = |proptest: &str, itoa: &str, renamed: &str, rand: &[&str]| {
            // (as cargo writes them: the version beside the name only with two of it locked)
            let edges: Vec<String> = match rand {
                [_] => vec!["\"rand\"".into()],
                _ => rand.iter().map(|v| format!("\"rand {v}\"")).collect(),
            };
            let g = format!("\"core\", \"lift\", \"proptest\", {}, \"renamed\", \"serde\"", edges.join(", "));
            let crates_io = "source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
            let mut t = String::from("version = 4\n");
            let locked = [
                ("longshot-rs", "0.0.0", "\"g\""),
                ("g", "0.0.0", g.as_str()),
                ("core", "0.0.0", ""),
                ("lift", "0.0.0", "\"proptest\""),
                ("proptest", proptest, ""),
                ("renamed", renamed, ""),
                ("serde", "1.0.0", "\"itoa 1.0.1\""),
                ("itoa", itoa, ""),
            ];
            for (name, version, deps) in locked.into_iter().chain(rand.iter().map(|v| ("rand", *v, ""))) {
                let own = matches!(name, "longshot-rs" | "g" | "core" | "lift");
                let deps = deps.replace("itoa 1.0.1", &format!("itoa {itoa}"));
                t += &format!(
                    "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n{}dependencies = [{deps}]\n",
                    if own { "" } else { crates_io }
                );
            }
            write(&d, "Cargo.lock", &t);
            let i = gather(&d).unwrap();
            (i.key("rustc 1", "t", &[], &[]), work_name("rustc 1", &i))
        };
        let lock = |proptest, itoa, renamed| lock_with(proptest, itoa, renamed, &["0.8.5", "0.9.1"]);
        let was = lock("1.0.0", "1.0.1", "1.0.0");
        let rand = |versions: &[&str]| lock_with("1.0.0", "1.0.1", "1.0.0", versions);
        assert_eq!(was, rand(&["0.8.5", "0.9.4"]), "a test's version of a crate the library takes in another");
        assert_eq!(was, rand(&["0.8.5"]), "that version of a test's gone, and the edges written without one");
        assert_eq!(was, lock("1.9.0", "1.0.1", "1.0.0"), "a test's crate in another version");
        for (changed, what) in [
            (lock("1.0.0", "1.0.2", "1.0.0"), "a dependency's"),
            (lock("1.0.0", "1.0.1", "1.1.0"), "a renamed one"),
            (rand(&["0.8.6", "0.9.1"]), "the library's own version of it"),
        ] {
            assert!(was.0 != changed.0 && was.1 != changed.1, "{what}");
        }
    }

    #[test]
    fn a_requirement_not_read_here_may_lock_any_version() {
        for (asked, version) in
            [("1", "1.9.0"), ("0.8.5", "0.8.6"), ("^0.8", "0.8.0"), ("=1.2.3", "1.2.3"), ("0", "0.4.1")]
        {
            assert!(may_lock(asked, version), "{asked}: {version}");
        }
        for (asked, version) in [("1", "2.0.0"), ("0.8", "0.9.1"), ("0.0.3", "0.0.4"), ("0.8", "1.8.0")] {
            assert!(!may_lock(asked, version), "{asked}: {version}");
        }
        for asked in ["*", ">=1, <3", "~1.2", "1.*", ""] {
            assert!(may_lock(asked, "2.0.0"), "{asked:?}");
        }
    }

    #[test]
    fn the_key_names_no_folder_and_changes_with_any_input() {
        let (a, b) = (tree("rust-store-key-a"), tree("rust-store-key-b"));
        let key = |d: &Path| gather(d).unwrap().key("rustc 1", "x86_64-unknown-linux-gnu", &[], &[]);
        assert_eq!(key(&a), key(&b), "two checkouts of the same Rust: one key");
        write(&b, "game/crates/g/src/lib.rs", "pub fn g() { }");
        assert_ne!(key(&a), key(&b), "a source changed");
        let i = gather(&a).unwrap();
        assert_ne!(i.key("rustc 1", "t", &[], &[]), i.key("rustc 2", "t", &[], &[]), "the toolchain");
        let env = vec![("RUSTFLAGS".to_string(), "-Ctarget-cpu=native".to_string())];
        assert_ne!(i.key("rustc 1", "t", &[], &[]), i.key("rustc 1", "t", &[], &env), "the flags");
        let vars = [("PATH", "x"), ("RUSTFLAGS", "y"), ("CARGO_TARGET_DIR", "/a checkout's")];
        assert_eq!(affecting_env(vars.iter().map(|(k, v)| (k.to_string(), v.to_string()))).len(), 1);
    }

    #[test]
    fn a_sync_copies_only_what_changed_and_removes_what_went() {
        let d = tree("rust-store-sync");
        let src = d.join("store/src");
        assert!(sync(&mut gather(&d).unwrap(), &src).unwrap() > 5);
        assert!(src.join("Cargo.toml").is_file() && src.join("game/crates/g/src/lib.rs").is_file());
        assert_eq!(sync(&mut gather(&d).unwrap(), &src).unwrap(), 0, "nothing changed: nothing copied");
        write(&d, "game/crates/g/src/lib.rs", "pub fn g() { }");
        fs::remove_file(d.join("gpu/vk/shaders/a.vert")).unwrap();
        write(&d, "gen/shaders/STAMP", "glslang 16\nout  gpu/vk/shaders/a_spv.h\n");
        // (what the build changed in src/ is put back)
        fs::write(src.join("Cargo.lock"), "trimmed").unwrap();
        assert_eq!(sync(&mut gather(&d).unwrap(), &src).unwrap(), 3);
        assert_eq!(fs::read_to_string(src.join("game/crates/g/src/lib.rs")).unwrap(), "pub fn g() { }");
        assert_eq!(fs::read_to_string(src.join("Cargo.lock")).unwrap(), "lock\n");
        assert!(!src.join("gpu/vk/shaders/a.vert").exists(), "an input gone from the tree goes from src/");
    }

    #[test]
    fn a_file_copied_in_is_newer_than_the_last_build_there() {
        // (cargo builds a crate again only when a source is newer than its last build. A checkout's change made
        // before the last build in src/ (another checkout's) kept its own older time through the copy on Windows, so
        // cargo kept the previous sources' crate, and the library was stored under the new sources' key without it)
        let d = tree("rust-store-sync-time");
        let src = d.join("store/src");
        sync(&mut gather(&d).unwrap(), &src).unwrap();
        // (the last build there, safely after the source's time and before the sync's time)
        let marker = fs::File::create(d.join("store/built")).unwrap();
        let last_build = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_650_000_000);
        marker.set_modified(last_build).unwrap();
        let built = fs::metadata(d.join("store/built")).unwrap().modified().unwrap();
        let lib = "game/crates/g/src/lib.rs";
        write(&d, lib, "pub fn g() { }");
        let made = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        fs::File::options().write(true).open(d.join(lib)).unwrap().set_modified(made).unwrap();
        assert_eq!(sync(&mut gather(&d).unwrap(), &src).unwrap(), 1);
        let t = fs::metadata(src.join(lib)).unwrap().modified().unwrap();
        assert!(t > built, "the copy in src/ is not newer than the last build there (its source's time): {t:?}");
        assert_eq!(sync(&mut gather(&d).unwrap(), &src).unwrap(), 0, "and the next sync takes it as unchanged");
    }

    /// A file saved after it was hashed and before it is copied: the inputs then name the copy, so the key is of what
    /// cargo builds, and the next sync does not take that copy for the file as it was.
    #[test]
    fn a_file_saved_after_it_was_hashed_is_named_as_it_was_copied() {
        let d = tree("rust-store-saved");
        // (a lock as cargo writes one: it is named by what it locks for the library, not by its bytes)
        let package = |name: &str, deps: &str| {
            format!("[[package]]\nname = \"{name}\"\nversion = \"0.0.0\"\ndependencies = [{deps}]\n")
        };
        let lock = [("longshot-rs", "\"g\""), ("g", "\"core\", \"lift\""), ("core", ""), ("lift", "")];
        let lock: String = lock.iter().map(|(name, deps)| package(name, deps)).collect();
        write(&d, "Cargo.lock", &lock);
        let (src, lib) = (d.join("store/src"), "game/crates/g/src/lib.rs");
        let there = |rel: &str| fs::read_to_string(src.join(rel)).unwrap();
        let key = |i: &Inputs| i.key("rustc 1", "t", &[], &[]);
        let was = key(&gather(&d).unwrap());

        let mut i = gather(&d).unwrap();
        write(&d, lib, "pub fn saved() {}");
        sync(&mut i, &src).unwrap();
        assert_eq!(there(lib), "pub fn saved() {}");
        assert_eq!(key(&i), key(&gather(&d).unwrap()), "the key names the file that was copied");
        write(&d, lib, "pub fn g() {}");
        let mut i = gather(&d).unwrap();
        assert_eq!(sync(&mut i, &src).unwrap(), 1, "the save undone: the file as it was, copied again");
        assert_eq!((there(lib).as_str(), key(&i)), ("pub fn g() {}", was.clone()));

        // (what is copied from its text is the text that was hashed)
        let mut i = gather(&d).unwrap();
        write(&d, "Cargo.lock", &lock.replace("0.0.0", "0.0.1"));
        fs::remove_file(src.join("Cargo.lock")).unwrap();
        sync(&mut i, &src).unwrap();
        assert_eq!((there("Cargo.lock"), key(&i)), (lock, was));
    }

    /// `src` made `d`'s copy, which must be all there is in it: each file there and none of another tree, by its name's
    /// very case.
    fn sync_whole(d: &Path, src: &Path) {
        let mut inputs = gather(d).unwrap();
        sync(&mut inputs, src).unwrap();
        let there = build_base::fsx::files_under(src).unwrap();
        let there: BTreeSet<String> = there.iter().map(|p| p.to_str().unwrap().replace('\\', "/")).collect();
        let want: BTreeSet<String> = inputs.files.into_keys().chain(["Cargo.toml", SYNCED].map(String::from)).collect();
        let (more, less): (Vec<_>, Vec<_>) = (there.difference(&want).collect(), want.difference(&there).collect());
        assert!(more.is_empty() && less.is_empty(), "cargo is given {more:?}, not this tree's, and not {less:?}");
    }

    /// What is not the tree's leaves the shared folder, whatever left it there: cargo would build it into the library
    /// (a mod, by its folder), and its key would not tell.
    #[test]
    fn what_is_not_the_trees_leaves_the_shared_folder() {
        let d = tree("rust-store-left");
        let (src, new) = (d.join("store/src"), "game/mods/new/mod.toml");
        sync_whole(&d, &src);
        // (the copy of a checkout with a new mod, cut short by a file gone since it was hashed)
        write(&d, new, "name = \"New\"");
        write(&d, "game/mods/newer", "");
        let mut inputs = gather(&d).unwrap();
        fs::remove_file(d.join("game/mods/newer")).unwrap();
        assert!(sync(&mut inputs, &src).is_err());
        assert!(src.join(new).is_file(), "copied before that");
        fs::remove_dir_all(d.join("game/mods/new")).unwrap();
        sync_whole(&d, &src);
        assert!(!src.join("game/mods/new").exists(), "an empty folder, where a file may come");
        // (the builder stopped as it wrote a file; a folder let go in part, its record first)
        fs::write(build_base::fsx::temporary(&src.join("longshot-rs/src/lib.rs")), "half").unwrap();
        sync_whole(&d, &src);
        write(&src, "game/mods/old/deep/mod.toml", "");
        fs::remove_file(src.join(SYNCED)).unwrap();
        sync_whole(&d, &src);
        // (what will not go stops the build, and the next one tries again)
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let left = "game/crates/g/src/left.rs"; // (in a folder that stays: removing that one says nothing)
            write(&src, left, "");
            let open = fs::File::options().read(true).share_mode(1).open(src.join(left)).unwrap();
            assert!(sync(&mut gather(&d).unwrap(), &src).is_err(), "cargo is given a file this tree has not");
            drop(open);
            sync_whole(&d, &src);
        }
        // (a link to another folder, at a name of its own, then in place of one of the tree's: what it leads to stays,
        // and is not looked into. The link goes; a junction, which Windows does not remove as a file, stops the build)
        let theirs = d.join("theirs/lib.rs");
        for at in ["game/link", "game/crates/g/src"] {
            write(&d, "theirs/lib.rs", "theirs");
            let link = src.join(at);
            let _ = fs::remove_dir_all(&link);
            link_dir(theirs.parent().unwrap(), &link);
            #[cfg(windows)]
            {
                let e = sync(&mut gather(&d).unwrap(), &src).expect_err("says nothing").to_string();
                assert!(e.contains(link.file_name().unwrap().to_str().unwrap()), "not named: {e}");
                assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs");
                fs::remove_dir(&link).unwrap();
            }
            sync_whole(&d, &src);
            assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs", "written or removed through {at}");
            assert!(fs::symlink_metadata(&link).map_or(true, |m| m.is_dir()), "{at} is still a link");
        }
    }

    /// What goes is removed before what comes is copied. After, a file whose name changed by its case alone would be
    /// written, then removed (one file on Windows and macOS), and a folder could not take a file's place, nor a file a
    /// folder's.
    #[test]
    fn what_goes_from_the_shared_folder_goes_before_what_comes() {
        let d = tree("rust-store-order");
        let (src, m) = (d.join("store/src"), d.join("game/mods/m"));
        let rename = |from: &str, to: &str| build_base::fsx::rename(&m.join(from), &m.join(to)).unwrap();
        write(&m, "src/Main.ts", "main");
        write(&m, "a", "a file");
        write(&m, "b/c", "a file in a folder");
        sync_whole(&d, &src);
        rename("src/Main.ts", "src/main.ts");
        sync_whole(&d, &src);
        rename("src", "Src");
        sync_whole(&d, &src);
        rename("a", "d");
        rename("b", "a");
        rename("d", "b");
        sync_whole(&d, &src);
        assert_eq!(fs::read_to_string(src.join("game/mods/m/a/c")).unwrap(), "a file in a folder");
        assert_eq!(fs::read_to_string(src.join("game/mods/m/b")).unwrap(), "a file");
    }

    #[test]
    fn a_link_at_the_source_root_keeps_its_target_intact() {
        let d = tree("rust-linked-src");
        let src = d.join("work/src");
        write(&d, "outside/witness", "theirs");
        link_dir(&d.join("outside"), &src);
        let result = sync(&mut gather(&d).unwrap(), &src);
        assert_eq!(fs::read_to_string(d.join("outside/witness")).as_deref().ok(), Some("theirs"));
        assert!(!d.join("outside/Cargo.toml").exists());
        assert!(result.unwrap_err().to_string().contains("src"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_lock_is_never_opened_even_for_eviction() {
        let d = crate::testdir("rust-linked-lock");
        let store = RustStore::new(&d, Some(0));
        let old = store.work("old");
        write(&old, "file", "old");
        let outside = d.join("outside");
        std::os::unix::fs::symlink(&outside, old.with_extension("lock")).unwrap();
        assert!(WorkLock::take(&old).is_err());
        store.evict(&store.work("new"), &store.lib_dir("new"));
        assert!(!outside.exists() && old.is_dir());
    }

    #[test]
    fn eviction_never_lists_a_linked_store_folder() {
        for kind in ["libs", "work"] {
            let d = crate::testdir(kind);
            let store = RustStore::new(&d.join("store"), Some(0));
            write(&d, "outside/old/witness", "theirs");
            link_dir(&d.join("outside"), &store.dir.join(kind));
            store.evict(&store.work("new"), &store.lib_dir("new"));
            assert_eq!(fs::read_to_string(d.join("outside/old/witness")).as_deref().ok(), Some("theirs"));
        }
    }

    #[test]
    fn the_least_recently_used_go_first_until_it_fits() {
        let d = crate::testdir("rust-store-evict");
        let s = RustStore { dir: d.clone(), cap: 250 };
        for (kind, name) in [("libs", "old"), ("libs", "new"), ("work", "w")] {
            let p = d.join(kind).join(name);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("f"), vec![0u8; 100]).unwrap();
        }
        let t = |s: u64| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s);
        for (name, at) in [("libs/old", 1), ("work/w", 2), ("libs/new", 3)] {
            fs::File::create(d.join(name).join(USED)).unwrap().set_modified(t(at)).unwrap();
        }
        let gone = s.evict(&d.join("work/w"), &d.join("libs/new"));
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].0, d.join("libs/old"));
        assert!(d.join("work/w").is_dir() && d.join("libs/new").is_dir());
    }

    /// A build that comes for a work folder the store is letting go waits until it is gone: of one half gone, cargo
    /// could build a library without a mod, which its key would not tell.
    #[test]
    fn a_work_folder_let_go_is_held_until_it_is_gone() {
        let d = crate::testdir("rust-store-going");
        let (old, s) = (d.join("work/old"), RustStore { dir: d.clone(), cap: 0 });
        (0..500).for_each(|i| write(&old, &format!("src/{i}"), "a source"));
        let left = || fs::read_dir(old.join("src")).map_or(0, |files| files.count());
        std::thread::scope(|t| {
            t.spawn(|| s.evict(&d.join("work/new"), &d.join("libs/new")));
            let since = std::time::Instant::now();
            while left() == 500 {
                assert!(since.elapsed().as_secs() < 60, "nothing goes");
            }
            let _lock = WorkLock::take(&old).unwrap();
            assert!(!old.exists(), "a build is given a folder with {} of its 500 files", left());
        });
        // (one a build holds stays)
        write(&old, "src/0", "a source");
        let lock = WorkLock::take(&old).unwrap();
        assert!(s.evict(&d.join("work/new"), &d.join("libs/new")).is_empty() && left() == 1);
        drop(lock);
    }
}
