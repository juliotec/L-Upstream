//! What the game, its loader and a package's reader would say of a mod, and what a repository's review would, read
//! without running anything of it (spec 13, 15.4): `mod check`'s rules beside the compile, and what `mod pack` checks
//! first. The port of the old mod tools' `lib/lint.js`:
//!
//! - the manifest, by the game's own reader (`api::manifest`: the multiplayer rule among its refusals, a mod with
//!   `state.write` or `items.grant` left `"local"`), and a release's own rules (a licence; the owner `local` is for
//!   mods never published);
//! - the permissions the source uses (its imports of `longshot/*` and the members it calls: [`crate::scan`]) against
//!   the ones `mod.toml` declares: one used and not declared is an error (the call throws `PermissionError` in the
//!   game), one declared and never seen used a warning (the player is asked for it for nothing);
//! - API modules this version has, `mod:<id>` imports against `"dependencies"`, and the origins written in the source
//!   against `"net"`;
//! - the mod's own data: a JSON import (its `with { type: "json" }`, the file there, JSON, shipped) and each
//!   `longshot/files` call with a literal path (the path's rules, the file or folder there, shipped, UTF-8 or JSON, a
//!   file within its read's limits);
//! - files of the game's own formats outside `romfs/` and `variants/`, which a package never carries (spec 12.5), and in
//!   those a warning (the index shows one for whole game files), which recommends an asset patch in `romfs/`;
//! - `mod data`'s output anywhere in the folder ([`crate::gamedata`]);
//! - budget hints (spec 7.5): scripts past the 2 MB a package's script may be, every-frame callbacks, an
//!   `actors.list()` with no filter, a loop that cannot end.
//!
//! An `.anim.bfres` outside `romfs/` that `mod anim` makes again byte for byte from the glTF beside it is the author's
//! own ([`crate::anim::authored`]), not a game file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::OnceLock;

use api::bindings as b;
use api::bindings::Permission;
use api::manifest::{DepKind, DepOp, ManifestPermission, ModManifest, permission};

use crate::files::Shipped;
use crate::moddir::{self, ModDir};
use crate::report::{Report, Severity};
use crate::scan::{Binding, Imported, Scan, Use};

/// A package's scripts at most (spec 13).
pub(crate) const SCRIPT_BYTES: u64 = 2 << 20;

/// Permissions the source cannot be seen to use: asked for at run time, or the engine's (never "declared and unused").
const UNSEEN: &[&str] = &[
    "romfs.read",
    "save.flags",
    "content.read",
    "content.patch",
    "gfx.world",
    "gfx.textures",
    "gfx.shader",
    "audio",
    "memory.read",
    "memory.write",
    "hooks.unsafe",
    "exefs",
    "net.lan",
    // (system/discord's exports check it: a call into another mod)
    "discord.status",
];

/// The members of the modules written in JavaScript, which say their permissions in their own declarations rather
/// than in the schema's namespaces.
const JS_MEMBERS: &[(&str, &[(&str, &str)])] = &[
    // (useGame reads its selector again at each update of longshot/game, which needs state.read)
    (
        "longshot/ui",
        &[
            ("PauseMenu", "ui.pausemenu"),
            ("createPausePage", "ui.pausemenu"),
            ("dpadIconAnchor", "ui.hud"),
            ("hideGameHud", "camera.write"),
            ("notify", "ui.hud"),
            ("project", "state.read"),
            ("showActionPrompt", "ui.hud"),
            ("setHudVisibility", "ui.hud"),
            ("useGame", "state.read"),
        ],
    ),
    (
        "longshot/mods",
        &[
            ("inspect", "mods.inspect"),
            ("inspectPause", "mods.inspect"),
            ("logs", "mods.inspect"),
            ("reload", "mods.control"),
            ("restart", "mods.control"),
            ("selectPausePage", "mods.control"),
            ("setEnabled", "mods.control"),
        ],
    ),
    ("longshot/ui/kit", &[("PauseMenu", "ui.pausemenu")]),
    ("longshot/net", &[("connect", "net"), ("fetch", "net")]),
];

/// A `mount()` of a root needs its surface's permission (`api::services::ui`'s).
const UI_SURFACES: &[(&str, &str)] = &[
    ("Hud", "ui.hud"),
    ("World", "gfx.world"),
    ("Window", "ui.window"),
    ("SettingsPage", "ui.settings"),
    ("DebugPage", "ui.settings"),
];

/// The game's own formats by their first bytes: a package never carries one outside `romfs/` and `variants/`.
const MAGICS: &[(&[u8], &str)] = &[
    (b"SARC", "a SARC archive"),
    (b"Yaz0", "a Yaz0-compressed file"),
    (b"BNTX", "a BNTX texture"),
    (b"FRES", "a BFRES model"),
    (b"BY\0", "a BYML file"),
    (b"YB\0", "a BYML file"),
    (b"MsgStdBn", "an MSBT text file"),
    (b"AAMP", "an AAMP file"),
    (b"NSO0", "an NSO executable"),
    (b"NRO0", "an NRO executable"),
    (b"\x28\xb5\x2f\xfd", "a Zstandard frame"),
    (b"Gfx2", "a GTX texture"),
    (b"FFNT", "a BFFNT font"),
    (b"FLYT", "a BFLYT layout"),
    (b"FLAN", "a BFLAN animation"),
    (b"BWAV", "a BWAV sound"),
    (b"BARS", "a BARS sound archive"),
    (b"EFTB", "an effect archive"),
    (b"PTCL", "an effect archive"),
];

/// The game's own formats by their extension.
const GAME_EXTS: &[&str] = &[
    "zs",
    "sarc",
    "szs",
    "pack",
    "bfres",
    "bntx",
    "byml",
    "bgyml",
    "msbt",
    "aamp",
    "bars",
    "bwav",
    "bfstm",
    "bflyt",
    "bflan",
    "bffnt",
    "bfsha",
    "nso",
    "nro",
    "npdm",
    "bin",
    "rsizetable",
];

/// What the API's members need, from the schema's bindings: each function's, event's and filter's path to its
/// permission (`None`: none), each module's path prefix, and each handle method's permission.
struct Members {
    paths: HashMap<&'static str, Option<&'static str>>,
    prefixes: HashMap<&'static str, &'static str>,
    handle_methods: Vec<(&'static str, &'static str)>,
}

/// A member's permission's name, `None` for none (the schema's `"none"`).
fn needs(p: Option<b::Permission>) -> Option<&'static str> {
    p.map(b::Permission::name).filter(|n| *n != "none")
}

fn members() -> &'static Members {
    static M: OnceLock<Members> = OnceLock::new();
    M.get_or_init(|| {
        let mut paths = HashMap::new();
        let mut handle_methods = Vec::new();
        for f in &b::FUNCTIONS {
            if f.namespace.is_some() {
                paths.insert(f.path, needs(f.permission));
            }
            if let (Some(_), Some(p)) = (f.method, needs(f.permission)) {
                handle_methods.push((f.name, p));
            }
        }
        for e in &b::EVENTS {
            if e.namespace.is_some() {
                paths.insert(e.path, needs(e.permission));
            }
        }
        for f in &b::FILTERS {
            paths.insert(f.path, needs(Some(f.permission)));
        }
        let prefixes = b::MODULES
            .iter()
            .filter_map(|m| Some((m.name, if m.name == "longshot" { "" } else { m.namespace?.name() })))
            .collect();
        Members { paths, prefixes, handle_methods }
    })
}

/// The member at `path` the schema knows, its longest known prefix (`game.update.on` is `game.update`'s), and its
/// permission.
fn member(path: &str) -> Option<(String, Option<&'static str>)> {
    let m = members();
    let parts: Vec<&str> = path.split('.').collect();
    (1..=parts.len()).rev().find_map(|k| {
        let p = parts[..k].join(".");
        m.paths.get(p.as_str()).map(|perm| (p, *perm))
    })
}

/// Whether the API has that module (and it is not kept for a later version).
#[must_use]
pub(crate) fn api_module(name: &str) -> bool {
    b::MODULES.iter().any(|m| m.name == name && !m.reserved)
}

/// What a use of an API import is: a member of a longshot/* module the schema knows, or a JS module's own export.
enum Used<'a> {
    Member(String, Option<&'static str>),
    Js(&'a str, Option<&'static str>),
}

/// The API's member or export that use `u` of `bind` is, with the permission it asks; `None`: neither.
fn used_of<'a>(bind: &'a Binding, u: &'a Use) -> Option<Used<'a>> {
    if let Some(prefix) = members().prefixes.get(bind.specifier.as_str()) {
        let mut parts: Vec<&str> = Vec::new();
        if !prefix.is_empty() {
            parts.push(prefix);
        }
        if let Imported::Name(n) = &bind.imported {
            parts.push(n);
        }
        parts.extend(u.members.iter().map(String::as_str));
        let (path, perm) = member(&parts.join("."))?;
        return Some(Used::Member(path, perm));
    }
    let (_, js) = JS_MEMBERS.iter().find(|(name, _)| *name == bind.specifier)?;
    let name = match &bind.imported {
        Imported::Name(n) => n.as_str(),
        Imported::Default | Imported::Namespace => u.members.first()?.as_str(),
    };
    Some(Used::Js(name, js.iter().find(|(n, _)| *n == name).map(|(_, perm)| *perm)))
}

/// The permission a surface of longshot/ui asks, by its component's name.
fn surface_perm(bind: &Binding, name: &str) -> Option<&'static str> {
    let (_, perm) = UI_SURFACES.iter().find(|(n, _)| bind.specifier == "longshot/ui" && *n == name)?;
    Some(*perm)
}

/// The permissions a module may use where its source does not prove it: a handle's method by its name alone, the
/// surface a mount of its own names in its options (a component root's), and all of a scene module's it imports. Each
/// explains a grant, and never proves one missing.
fn may_use(scan: &Scan) -> Vec<&'static str> {
    let mut perms = Vec::new();
    // (what a scene does, or ends early, is in its file, not in the code: any of them may be what a declared
    // permission is for)
    for imp in scan.imports.iter().filter(|i| !i.type_only) {
        let spec = imp.specifier.as_str();
        if spec == "longshot/cinematics" || spec == "longshot/cinematics/content" {
            perms.extend(b::MODULES.iter().filter(|m| m.name == spec).flat_map(|m| m.permissions).map(|p| p.name()));
        }
    }
    if scan.bindings.iter().any(|b| b.specifier.starts_with("longshot")) {
        perms.extend(members().handle_methods.iter().filter(|(name, _)| scan.calls_method(name)).map(|(_, p)| *p));
    }
    let mounts = scan.uses().iter().any(|u| {
        let bind = &scan.bindings[u.binding];
        bind.specifier == "longshot/ui" && matches!(used_of(bind, u), Some(Used::Js("mount", _)))
    });
    if mounts {
        perms.extend(scan.literal_properties("surface").filter_map(|name| match name.as_str() {
            "hud" => Some("ui.hud"),
            "pause" => Some("ui.pausemenu"),
            "window" => Some("ui.window"),
            "debug" | "settings" => Some("ui.settings"),
            _ => None,
        }));
    }
    perms
}

/// Every permission a module's code may use: its calls of the API, its surfaces of longshot/ui, and `may_use`'s.
fn permissions_reached(scan: &Scan) -> Vec<&'static str> {
    let mut perms = may_use(scan);
    for u in scan.uses() {
        let bind = &scan.bindings[u.binding];
        match used_of(bind, &u) {
            Some(Used::Member(_, perm)) => perms.extend(perm),
            Some(Used::Js(name, perm)) => {
                perms.extend(perm);
                perms.extend(surface_perm(bind, name));
                // (a Window is a debug page's root too)
                if surface_perm(bind, name) == Some("ui.window") {
                    perms.push("ui.settings");
                }
            }
            None => {}
        }
    }
    perms
}

/// The modules lint reads: the mod's shipped scripts, but what it vendored and, in a campaign, its inline submods'
/// (`inline`: their folders), each checked as its own mod, with its own manifest.
fn sources<'a>(shipped: &'a [Shipped], inline: &'a [String]) -> impl Iterator<Item = &'a Shipped> {
    shipped.iter().filter(|f| {
        is_module(&f.rel) && !f.rel.starts_with("vendor/") && !inline.iter().any(|d| f.rel.starts_with(d.as_str()))
    })
}

/// Whether a file is a module the game loads: `.js`, `.mjs`, `.ts`, `.tsx` or `.mts` (no declarations).
#[must_use]
pub(crate) fn is_module(rel: &str) -> bool {
    script::modules::is_ts(rel) || rel.ends_with(".js") || rel.ends_with(".mjs")
}

/// What a read of the mod's own file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Text,
    Bytes,
    /// `files.json()`: a value of the API, with a value's limits.
    Json,
    /// A JSON file imported.
    Module,
    Folder,
}

/// Why a read of `rel` (as written in the source, relative to the mod's folder) fails in the game or in its package,
/// or `None`.
fn data_problem(dir: &Path, rel: &str, kind: Read, shipped: &BTreeSet<&str>) -> Option<String> {
    if rel == ".." || rel.starts_with("../") {
        return Some("outside the mod's folder".into());
    }
    let rel = match api::services::files::path_ok(rel, kind == Read::Folder) {
        Ok(r) => r,
        Err(e) => return Some(e.message),
    };
    let path = dir.join(&rel);
    let meta = std::fs::symlink_metadata(&path).ok();
    if kind == Read::Folder {
        return (!rel.is_empty() && !meta.is_some_and(|m| m.is_dir()))
            .then(|| format!("{rel}: no such folder in the mod's folder"));
    }
    match meta {
        None => return Some(format!("{rel}: no such file in the mod's folder")),
        Some(m) if m.is_dir() => return Some(format!("{rel} is a folder, not a file")),
        Some(m) if !m.is_file() => return Some(format!("{rel}: a link or a special file")),
        Some(m) if m.len() > api::services::files::FILES_MAX as u64 => {
            return Some(format!(
                "{rel} is {} bytes, more than the {} a read of a mod's file takes",
                m.len(),
                api::services::files::FILES_MAX
            ));
        }
        Some(_) => {}
    }
    if !shipped.contains(rel.as_str()) {
        return Some(format!(
            "{rel}: a package leaves it out (tests, types, node_modules, the npm and TypeScript files), so the read \
             fails there: move it to a folder of its own, data/"
        ));
    }
    if kind == Read::Bytes {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let Ok(text) = std::str::from_utf8(&bytes) else { return Some(format!("{rel} is not UTF-8 text")) };
    match kind {
        Read::Json => json_call_problem(&rel, text),
        Read::Module => json_problem(&rel, text),
        Read::Text | Read::Bytes | Read::Folder => None,
    }
}

/// Why `text` is not a JSON file as the game reads one for an import (`script::files`' rule, its depth too), with
/// where when it is a plain mistake in the JSON.
fn json_problem(rel: &str, text: &str) -> Option<String> {
    let why = script::files::json_value_range(text).err()?;
    // (IgnoredAny: checked with no limit of serde's own on the depth)
    Some(match serde_json::from_str::<serde::de::IgnoredAny>(text) {
        Err(e) => format!("{rel}: not JSON ({e})"),
        Ok(_) => format!("{rel}: {why}"),
    })
}

/// Why `files.json()` refuses `text`: not JSON, or JSON that is past what one value of the API may be
/// ([`api::value::Json::parse`], which reads it in the game).
fn json_call_problem(rel: &str, text: &str) -> Option<String> {
    let e = api::value::Json::parse(text).err()?;
    json_problem(rel, text).or_else(|| {
        Some(format!(
            "{rel}: files.json() refuses it ({}): import it with {{ type: \"json\" }}, or use \
             JSON.parse(await files.text({rel:?}))",
            e.message
        ))
    })
}

/// Whether the file is a Blender file saved with Compress, which is a new Blender's own choice: a Zstandard frame, as many
/// of the game's files are, with Blender's own first bytes in it.
fn is_blend(rel: &str, path: &Path) -> bool {
    use std::io::Read as _;
    // (Blender's older saves beside a file: name.blend1, .blend2)
    let ext = rel.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    if ext.trim_end_matches(|c: char| c.is_ascii_digit()) != "blend" {
        return false;
    }
    let Ok(f) = std::fs::File::open(path) else { return false };
    let mut first = [0u8; 7];
    ruzstd::decoding::StreamingDecoder::new(std::io::BufReader::new(f))
        .is_ok_and(|mut frame| frame.read_exact(&mut first).is_ok())
        && first == *b"BLENDER"
}

/// The game format a file is, by its first bytes or its extension, or `None`.
fn game_format(rel: &str, path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut head = [0u8; 8];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let head = &head[..n];
    if is_blend(rel, path) {
        return None;
    }
    if let Some((_, what)) = MAGICS.iter().find(|(magic, _)| head.starts_with(magic)) {
        return Some((*what).to_owned());
    }
    let ext = rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    GAME_EXTS.contains(&ext.as_str()).then(|| format!("a file of the game's kind (.{ext})"))
}

/// A permission's uses: where each is (`src/main.ts:3 player.set`).
type Uses = BTreeMap<String, Vec<String>>;

/// The manifest's fields the game passes over without a word: a name misspelled, or one of another table.
fn unknown_fields(m: &ModDir, report: &mut Report) {
    for f in m.raw.iter().flat_map(api::manifest::schema::unknown_fields) {
        let table = f.at.rfind('.').map_or_else(|| "the manifest".to_owned(), |dot| format!("\"{}\"", &f.at[..dot]));
        report.warning(
            "manifest.unknown",
            Some(m.file_name()),
            format!(
                "\"{}\" is no field the game reads: {table} has no \"{}\" ({}); a field of your own starts with \"x-\"",
                f.at,
                f.name,
                content::assets::clips::like(&f.known, &f.name)
            ),
        );
    }
}

/// A campaign's own title screen (`[campaign.titleScreen]`): each file there, and one the title can show. (Its logo's
/// own data is read with the mod's other images.)
fn title_screen(m: &ModDir, manifest: &ModManifest, shipped: &[Shipped], report: &mut Report) {
    for (field, rel) in manifest.campaign.iter().flat_map(|c| c.title_screen.files()) {
        let why = match shipped.iter().find(|f| f.rel == rel) {
            None => Some("no such file in the mod's package".to_owned()),
            Some(f) if field == "video" => api::movies::check(&f.path).err(),
            Some(_) => None,
        };
        if let Some(why) = why {
            report.error(
                "campaign.titleScreen",
                Some(m.file_name()),
                format!(
                    "\"campaign.titleScreen.{field}\" = \"{rel}\": {why}: the game's own {field} shows in its place"
                ),
            );
        }
    }
}

/// The mod's findings, added to `report`. `shipped` is what its package holds.
pub(crate) fn lint(m: &ModDir, shipped: &[Shipped], report: &mut Report) {
    unknown_fields(m, report);
    let manifest = match &m.manifest {
        Ok(man) => man,
        Err(e) => {
            report.error("manifest", Some(m.file_name()), moddir::refusal(e));
            package(m, shipped, report);
            return;
        }
    };
    title_screen(m, manifest, shipped, report);
    if manifest.license.as_deref().is_none_or(|l| l.trim().is_empty()) {
        report.warning(
            "manifest.license",
            Some(m.file_name()),
            "no \"license\": a repository takes no release without one (an OSI-listed licence; a mod built into the \
             game, a GPL-compatible one)",
        );
    }
    if let Some(n) = manifest.min_nightly
        && !manifest.dependencies.iter().any(|d| d.is_longshot() && matches!(d.op, DepOp::Ge | DepOp::Gt | DepOp::Eq))
    {
        report.warning(
            "manifest.minNightly",
            Some(m.file_name()),
            format!(
                "\"minNightly\" = {n} says nothing of the releases: one made before nightly-{n} loads this mod too (add \
                 \"longshot >= x.y.z\" to \"dependencies\", the first release after that nightly)"
            ),
        );
    }
    if manifest.id.starts_with("local/") {
        report.add(
            Severity::Hint,
            "manifest.local",
            Some(m.file_name()),
            "the owner \"local\" is for mods never published: a release goes out under your own name",
        );
    }
    if manifest.save_flags.len() > api::manifest::SAVE_FLAGS_MAX {
        report.add(
            Severity::Hint,
            "manifest.saveFlags",
            Some(m.file_name()),
            format!(
                "{} save flags (raised past {} by \"saveFlagsMax\"): all of them are one stored value, written whole \
                 at each set; keep to the ones the mod needs",
                manifest.save_flags.len(),
                api::manifest::SAVE_FLAGS_MAX
            ),
        );
    }
    sources_lint(m, manifest, shipped, report);
    package(m, shipped, report);
}

/// The source's findings: imports, permissions, data reads, budgets.
fn sources_lint(m: &ModDir, manifest: &ModManifest, shipped: &[Shipped], report: &mut Report) {
    let names: BTreeSet<String> = manifest.all_permissions().map(|(p, _)| p.to_string()).collect();
    let declared: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let has_net =
        manifest.all_permissions().any(|(p, _)| p.is_origin() || *p == Permission::NetAny || *p == Permission::NetLan)
            || !manifest.net.is_empty();
    let mut origins: BTreeSet<String> =
        manifest.net.iter().filter_map(|o| permission::origin_of(o)).map(|o| o.0).collect();
    for (p, _) in manifest.all_permissions() {
        match p {
            ManifestPermission::Net(o) => {
                origins.insert(o.clone());
            }
            p if *p == Permission::NetAny => {
                origins.insert("*".into());
            }
            ManifestPermission::Plain(_) => {}
        }
    }
    let deps: HashMap<&str, DepKind> = manifest.dependencies.iter().map(|d| (d.id.as_str(), d.kind)).collect();
    let shipped_names: BTreeSet<&str> = shipped.iter().map(|f| f.rel.as_str()).collect();
    let mut used = Uses::new();
    let mut possibly_used = BTreeSet::new();
    let mut frame_uses = 0usize;
    let mut read_any = false;
    let inline = crate::files::inline_submod_folders(&m.dir);
    for f in sources(shipped, &inline) {
        let Ok(src) = std::fs::read_to_string(&f.path) else { continue };
        // (a module that does not parse is the compile's to say)
        let Ok(scan) = Scan::read(&src, &f.rel) else { continue };
        read_any = true;
        let rel = f.rel.as_str();
        for imp in &scan.imports {
            let at = scan.pos(imp.at);
            let spec = imp.specifier.as_str();
            if imp.type_only {
                continue;
            }
            if (imp.json || spec.ends_with(".json")) && (spec.starts_with("./") || spec.starts_with("../")) {
                if !imp.json {
                    report.at(
                        Severity::Error,
                        "import.json",
                        rel,
                        at,
                        format!(
                            "imports \"{spec}\" without with {{ type: \"json\" }}, which the game refuses: import t \
                             from \"{spec}\" with {{ type: \"json\" }}"
                        ),
                    );
                } else {
                    let target = script::modules::resolve_relative(&format!("/{rel}"), spec)
                        .map(|p| p.trim_start_matches('/').to_owned());
                    let problem = match target {
                        Ok(t) => data_problem(&m.dir, &t, Read::Module, &shipped_names),
                        Err(why) => Some(why),
                    };
                    if let Some(p) = problem {
                        report.at(Severity::Error, "import.json", rel, at, format!("imports \"{spec}\": {p}"));
                    }
                }
            }
            if !imp.json
                && (spec.starts_with("./") || spec.starts_with("../"))
                && let Ok(path) = script::modules::resolve_relative(&format!("/{rel}"), spec)
            {
                let found = script::modules::find_module(path.trim_start_matches('/'), |f| shipped_names.contains(f));
                if let Some(ts) = script::modules::ts_form(spec, &found) {
                    report.at(
                        Severity::Warning,
                        "import.extension",
                        rel,
                        at,
                        format!("imports \"{spec}\", which loads {found}: name the file as it is, \"{ts}\""),
                    );
                }
            }
            if (spec == "longshot" || spec.starts_with("longshot/")) && !api_module(spec) {
                report.at(
                    Severity::Error,
                    "import.api",
                    rel,
                    at,
                    format!("imports \"{spec}\", which API {} does not have", b::API_VERSION),
                );
            }
            if let Some(id) = spec.strip_prefix("mod:") {
                match deps.get(id) {
                    None => report.at(
                        Severity::Error,
                        "import.dependency",
                        rel,
                        at,
                        format!(
                            "imports \"{spec}\", which \"dependencies\" does not name: the game does not link it (add \
                             \"{id}\" to \"dependencies\")"
                        ),
                    ),
                    Some(DepKind::Incompatible) => report.at(
                        Severity::Error,
                        "import.dependency",
                        rel,
                        at,
                        format!("imports \"{spec}\", which \"dependencies\" names as incompatible (!)"),
                    ),
                    Some(k) if !k.needs() => report.at(
                        Severity::Warning,
                        "import.optional",
                        rel,
                        at,
                        format!(
                            "a static import of \"{spec}\", an optional dependency: the mod does not start without \
                             it. load(\"{id}\") of longshot/mods takes an optional one"
                        ),
                    ),
                    Some(_) => {}
                }
            }
        }
        let files_ok = |lit: &str, k: Read| -> Option<String> {
            // (an anchored mod reads its files from its campaign's folder, which the checker does not have)
            if manifest.anchor.is_none() { data_problem(&m.dir, lit, k, &shipped_names) } else { None }
        };
        possibly_used.extend(may_use(&scan));
        for u in scan.uses() {
            let bind = &scan.bindings[u.binding];
            let line = scan.pos(u.at);
            let uses_perm = |path: &str, perm: &str, used: &mut Uses| {
                used.entry(perm.to_owned()).or_default().push(format!("{rel}:{} {path}", line.line));
            };
            let Some(what) = used_of(bind, &u) else { continue };
            if let Used::Member(path, perm) = what {
                if let Some(perm) = perm {
                    uses_perm(&path, perm, &mut used);
                }
                if path == "game.frame" {
                    frame_uses += 1;
                }
                if path == "actors.list" && u.called_empty {
                    report.at(
                        Severity::Hint,
                        "budget.list",
                        rel,
                        line,
                        "actors.list() with no filter makes an object of every actor: a query ({ typePrefix: \
                         \"Enemy_\", near: { position, within: 25 }, limit: 32 }) is applied before anything reaches \
                         the script (spec 7.5)",
                    );
                }
                if let (Some(func), Some(lit)) = (path.strip_prefix("files."), &u.first_literal) {
                    let kind = match func {
                        "exists" | "size" => None,
                        "list" => Some(Read::Folder),
                        f if f.starts_with("json") => Some(Read::Json),
                        f if f.starts_with("text") => Some(Read::Text),
                        _ => Some(Read::Bytes),
                    };
                    if let Some(p) = kind.and_then(|k| files_ok(lit, k)) {
                        report.at(Severity::Error, "files.path", rel, line, format!("files.{func}({lit:?}): {p}"));
                    }
                }
            } else if let Used::Js(name, perm) = what {
                let short = bind.specifier.trim_start_matches("longshot/");
                if let Some(perm) = perm {
                    uses_perm(&format!("{short}.{name}"), perm, &mut used);
                }
                if bind.specifier == "longshot/ui" {
                    if let Some(perm) = surface_perm(bind, name) {
                        // (a Window is also a debug page's root, mounted on "debug" with ui.settings: the source's
                        //  mount options are not read here, so a mod that asks ui.settings alone has its Window so)
                        let perm: &str =
                            if name == "Window" && !declared.contains(perm) && declared.contains("ui.settings") {
                                "ui.settings"
                            } else {
                                perm
                            };
                        uses_perm(&format!("ui.mount({name})"), perm, &mut used);
                    }
                    if name == "useFrame" {
                        frame_uses += 1;
                    }
                }
            }
        }
        for at in scan.endless_loops() {
            report.at(
                Severity::Hint,
                "budget.loop",
                rel,
                scan.pos(at),
                format!(
                    "a loop with no end condition: a callback has {} ms of CPU time, then it is interrupted and \
                     counted as a fault ({} in a minute stop the mod)",
                    script::limits::CALLBACK_NS / 1_000_000,
                    script::limits::FAULTS
                ),
            );
        }
        for (url, at) in scan.urls() {
            match permission::origin_of(&url) {
                None if url.starts_with("ws:") || url.starts_with("http:") => report.at(
                    Severity::Warning,
                    "net.insecure",
                    rel,
                    scan.pos(at),
                    format!("\"{url}\": the game reaches only https:// and wss:// (spec 9.4)"),
                ),
                Some((origin, _)) if has_net && !origins.contains("*") && !origins.contains(&origin) => report.at(
                    Severity::Warning,
                    "net.origin",
                    rel,
                    scan.pos(at),
                    format!("\"{url}\": its origin {origin} is not in \"net\""),
                ),
                _ => {}
            }
        }
    }
    if frame_uses > 0 {
        report.add(
            Severity::Hint,
            "budget.frame",
            None,
            format!(
                "the mod runs code on every frame ({frame_uses} frame or useFrame use{}): one mod's script has {} ms \
                 a frame before it is warned ({} ms, a fault); update, a timer (every) or useGame do less",
                if frame_uses > 1 { "s" } else { "" },
                script::limits::MOD_FRAME_WARN_NS / 1_000_000,
                script::limits::MOD_FRAME_FAULT_NS / 1_000_000
            ),
        );
    }
    // (a package the mod vendored, `mod vendor`'s vendor/: its calls explain a permission the mod declares, as a
    //  mount's literal does; the mod may not reach each of them, so they never make one undeclared)
    for f in shipped.iter().filter(|f| is_module(&f.rel) && f.rel.starts_with("vendor/")) {
        let Ok(src) = std::fs::read_to_string(&f.path) else { continue };
        let Ok(scan) = Scan::read(&src, &f.rel) else { continue };
        possibly_used.extend(permissions_reached(&scan));
    }
    // (its map files need no code)
    if !api::loader::stage::map_files(&api::disk::OsDisk, &m.dir).is_empty() {
        possibly_used.insert(Permission::ContentAdd.name());
    }
    for (perm, wheres) in &used {
        // (a hooks tier is held by itself or a tier above it)
        let tiers = Permission::by_name(perm).map_or(&[][..], permission::held_by);
        let ok = if perm == "net" {
            has_net
        } else if tiers.is_empty() {
            declared.contains(perm.as_str())
        } else {
            tiers.iter().any(|p| declared.contains(p.name()))
        };
        if ok {
            continue;
        }
        let what = if perm == "net" {
            "the network (a net:<origin> permission and a \"net\" entry)".to_owned()
        } else {
            perm.clone()
        };
        let mut places = wheres.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if wheres.len() > 3 {
            places.push_str(&format!(", and {} more", wheres.len() - 3));
        }
        report.error(
            "permission.undeclared",
            None,
            format!(
                "the code uses {what}, which mod.toml does not declare: {places} (the call throws PermissionError in \
                 the game). Add it to \"permissions\", or to \"optionalPermissions\" and request() it"
            ),
        );
    }
    if read_any {
        for (perm, optional) in manifest.all_permissions() {
            let perm = perm.to_string();
            let perm = perm.as_str();
            if optional
                || UNSEEN.contains(&perm)
                || perm.starts_with("net:")
                || perm.starts_with("memory.")
                || used.contains_key(perm)
                || possibly_used.contains(perm)
            {
                continue;
            }
            report.warning(
                "permission.unused",
                Some(m.file_name()),
                format!(
                    "declares {perm}, which the code does not seem to use: the player is asked for it before the mod \
                     starts (the check follows imports of longshot/* and the members called on them)"
                ),
            );
        }
    }
}

/// What a package of the mod would hold: the game's own files, the scripts' size, and `mod data`'s output anywhere.
fn package(m: &ModDir, shipped: &[Shipped], report: &mut Report) {
    let mut script_bytes = 0u64;
    for f in shipped {
        if is_module(&f.rel) {
            script_bytes = script_bytes.saturating_add(std::fs::metadata(&f.path).map_or(0, |md| md.len()));
        }
        let Some(kind) = game_format(&f.rel, &f.path) else { continue };
        // (an animation of the author's: mod anim's of the glTF beside it, made again byte for byte)
        if crate::anim::authored(&f.path).is_some() {
            continue;
        }
        if f.rel.starts_with("romfs/") || f.rel.starts_with("romfslite/") {
            report.warning(
                "package.romfs",
                Some(&f.rel),
                format!(
                    "{kind} in {}: a whole game file, which the index shows a warning for; ship your changes as an \
                     asset patch instead (`mod asset to-patch {}`, docs/modding/files.md#asset-patches), and never an \
                     unmodified game file (spec 12.5, 15.4)",
                    if f.rel.starts_with("romfs/") { "romfs/" } else { "romfslite/" },
                    f.rel.split_once('/').map_or("", |(_, r)| r)
                ),
            );
        } else if f.rel.starts_with(content::plan::VARIANTS) {
            report.warning(
                "package.variants",
                Some(&f.rel),
                format!(
                    "{kind} in variants/, for content.serve: a whole game file, which the index shows a warning for; \
                     never an unmodified game file (spec 12.5, 15.4)"
                ),
            );
        } else {
            report.error(
                "package.game_file",
                Some(&f.rel),
                format!(
                    "{kind}, outside romfs/ and variants/: a package carries scripts, typed patches, text and authored \
                     assets, never the game's own files or anything made from them (spec 12.5){}",
                    if f.rel.to_ascii_lowercase().ends_with(".anim.bfres") {
                        "; an animation of your own is kept with the glTF mod anim made it of, beside it under the same \
                         name, so mod check can make it again and see it is yours"
                    } else {
                        ""
                    }
                ),
            );
        }
    }
    for rel in crate::gamedata::files(&m.dir) {
        report.error("game_data", Some(&rel), crate::gamedata::PROBLEM);
    }
    let mb = |n: u64| format!("{:.1}", n as f64 / f64::from(1u32 << 20));
    if script_bytes > SCRIPT_BYTES {
        report.error(
            "budget.size",
            None,
            format!("the package's scripts are {} MB: a mod's script is at most 2 MB (spec 13)", mb(script_bytes)),
        );
    } else if script_bytes > SCRIPT_BYTES / 2 {
        report.add(
            Severity::Hint,
            "budget.size",
            None,
            format!("the package's scripts are {} MB, past half the 2 MB a mod may have", mb(script_bytes)),
        );
    }
}

/// A made-up mod for the tests: `mooki/test-mod` 1.0.0, its entry `main.js`, with `manifest`'s fields over those and
/// the files given.
#[cfg(test)]
pub(crate) fn test_mod(name: &str, manifest: serde_json::Value, files: &[(&str, &str)]) -> crate::testing::Scratch {
    let s = crate::testing::Scratch::new(name);
    let mut m = serde_json::json!({
        "id": "mooki/test-mod", "name": "Test Mod", "version": "1.0.0", "license": "MIT", "api": "0.1",
        "runtime": "js", "entry": "main.js", "game": {"builds": ["*"]}, "permissions": [],
    });
    if let (Some(base), serde_json::Value::Object(more)) = (m.as_object_mut(), manifest) {
        base.extend(more);
        base.retain(|_, v| !v.is_null());
    }
    s.write("mod.toml", toml::to_string(&m).expect("TOML"));
    if !files.iter().any(|(n, _)| *n == "main.js") {
        s.write("main.js", "");
    }
    for (n, text) in files {
        s.write(n, text);
    }
    s
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::report::Finding;

    /// The mod's findings, each as `<severity> <file>:<line>: <text>`.
    fn lint_of(dir: &Path) -> Vec<String> {
        let m = ModDir::open(dir).expect("a mod");
        let shipped = crate::files::shipped(dir).expect("its files");
        let mut r = Report::default();
        lint(&m, &shipped, &mut r);
        r.findings.iter().map(said).collect()
    }

    fn said(f: &Finding) -> String {
        let sev = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Hint => "hint",
        };
        let line = f.line.map(|l| format!(":{l}")).unwrap_or_default();
        format!("{sev} {}{line}: {}", f.file.as_deref().unwrap_or("-"), f.text)
    }

    fn has(all: &[String], pieces: &[&str]) -> bool {
        all.iter().any(|l| pieces.iter().all(|p| l.contains(p)))
    }

    /// A field the game would pass over is named, with the one it may have meant; the author's own is not.
    #[test]
    fn a_field_the_manifest_does_not_have_is_named() {
        let s = test_mod(
            "unknown-field",
            json!({"authors": ["Me"], "x-notes": "mine", "campaign": {"titel": "T", "description": "D"}}),
            &[],
        );
        let findings = lint_of(s.path());
        assert!(
            has(&findings, &["warning", "\"authors\" is no field", "the manifest has no", "it has author,"]),
            "{findings:?}"
        );
        assert!(has(&findings, &["\"campaign.titel\"", "\"campaign\" has no", "it has title"]), "{findings:?}");
        assert!(!has(&findings, &["x-notes\" is"]), "{findings:?}");
    }

    /// A campaign's title screen names files the mod ships, its video one the game plays.
    #[test]
    fn a_campaigns_title_screen_files_are_checked() {
        let s = test_mod(
            "title-screen",
            json!({"campaign": {"titleScreen": {"logo": "logo.png", "video": "t.webm", "music": "none.ogg"}}}),
            &[("logo.png", "x"), ("t.webm", "not a movie")],
        );
        let findings = lint_of(s.path());
        assert!(has(&findings, &["error", "titleScreen.video", "t.webm"]), "{findings:?}");
        assert!(has(&findings, &["error", "titleScreen.music", "none.ogg", "no such file"]), "{findings:?}");
        assert!(!has(&findings, &["titleScreen.logo"]), "{findings:?}");
    }

    #[test]
    fn pause_inspection_and_mount_surfaces_account_for_their_permissions() {
        let s = test_mod(
            "pause-inspect",
            json!({"permissions": ["ui.hud", "ui.pausemenu", "ui.window"]}),
            &[(
                "main.js",
                r#"import { mount } from "longshot/ui";
import { inspectPause, selectPausePage } from "longshot/mods";
mount(body, { surface: "pause", id: "notes" });
mount(line, { surface: "hud" });
selectPausePage(inspectPause().pages[0].key);"#,
            )],
        );
        let findings = lint_of(s.path());
        assert!(has(&findings, &["error", "uses mods.inspect"]), "{findings:?}");
        assert!(has(&findings, &["error", "uses mods.control"]), "{findings:?}");
        assert!(has(&findings, &["warning", "declares ui.window"]), "{findings:?}");
        assert!(!has(&findings, &["warning", "declares ui.hud"]), "{findings:?}");
        assert!(!has(&findings, &["warning", "declares ui.pausemenu"]), "{findings:?}");
    }

    #[test]
    fn the_pause_page_example_uses_its_declared_permission() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/examples/pause-page");
        let findings = lint_of(&dir);
        assert!(!findings.iter().any(|f| f.starts_with("error") || f.contains("does not seem to use")), "{findings:?}");
    }

    #[test]
    fn the_cutscene_example_uses_its_declared_permissions() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/examples/cutscene");
        let findings = lint_of(&dir);
        assert!(!findings.iter().any(|f| f.starts_with("error") || f.contains("does not seem to use")), "{findings:?}");
    }

    /// What a scene ends early is in its file: a content module that only declares it uses what the manifest asks for.
    #[test]
    fn a_content_module_that_only_declares_scenes_ends_uses_its_permissions() {
        let s = test_mod(
            "lint-scene-ends",
            json!({"content": "content.js", "permissions": ["content.add", "content.patch"]}),
            &[
                (
                    "content.js",
                    "import { declareEnds } from \"longshot/cinematics/content\";\n\
                     declareEnds(\"data/scenes/gate/scene.json\");\n",
                ),
                ("main.js", ""),
            ],
        );
        let findings = lint_of(s.path());
        assert!(!findings.iter().any(|f| f.contains("does not seem to use")), "{findings:?}");
    }

    #[test]
    fn a_map_file_beside_a_script_uses_the_permission_of_its_map() {
        let of = |file: &str| {
            let files = &[("maps/cave.json", file), ("main.js", "const pots = 5;\n")];
            let manifest = json!({"permissions": ["content.add"], "multiplayer": "all"});
            lint_of(test_mod("lint-map-file", manifest, files).path())
        };
        let unused = ["declares content.add, which the code does not seem to use"];
        let (map, list) = (of(r#"{"id": "Cave", "like": "Market_Child"}"#), of(r#"{"pot": 5}"#));
        assert!(!has(&map, &unused), "{map:#?}");
        assert!(has(&list, &unused), "{list:#?}");
    }

    #[test]
    fn creating_a_pause_page_through_ui_needs_only_the_pause_menu_permission() {
        let files = &[(
            "main.js",
            r#"import { createPausePage } from "longshot/ui";
createPausePage({ id: "journal", label: "Journal" });"#,
        )];
        let missing = test_mod("pause-no-perm", json!({}), files);
        let findings = lint_of(missing.path());
        assert!(has(&findings, &["error", "uses ui.pausemenu"]), "{findings:?}");
        let ok = test_mod("pause-perm", json!({"permissions": ["ui.pausemenu"]}), files);
        let findings = lint_of(ok.path());
        assert!(!findings.iter().any(|f| f.starts_with("error") || f.contains("does not seem to use")), "{findings:?}");
    }

    #[test]
    fn jsx_pause_actions_require_the_pause_menu_permission_from_either_import() {
        for module in ["longshot/ui", "longshot/ui/kit"] {
            let source = format!(r#"import {{ PauseMenu }} from "{module}"; export const body = <PauseMenu />;"#);
            let dir = test_mod("pause-jsx", json!({"entry": "main.tsx"}), &[("main.tsx", &source)]);
            let findings = lint_of(dir.path());
            assert!(has(&findings, &["error", "uses ui.pausemenu", "PauseMenu"]), "{module}: {findings:?}");
        }
    }

    #[test]
    fn a_permission_used_and_not_declared_is_an_error_one_declared_and_unused_a_warning() {
        let s = test_mod(
            "lint-perms",
            json!({"permissions": ["storage"], "multiplayer": "all"}),
            &[(
                "main.js",
                "import player from \"longshot/player\";\nimport { flags, update } from \"longshot/game\";\n\
                 update.on(() => { if (flags.get(\"X\")) player.set({ life: 4 }); });\n",
            )],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["error", "uses state.write", "main.js:3 player.set"]), "{l:#?}");
        assert!(has(&l, &["error", "uses state.read", "game.update"]), "{l:#?}");
        assert!(has(&l, &["warning mod.toml", "declares storage, which the code does not seem to use"]), "{l:#?}");
    }

    #[test]
    fn a_permission_only_its_vendored_package_uses_is_not_unused_and_never_undeclared() {
        let s = test_mod(
            "lint-vendored",
            json!({"permissions": ["storage"]}),
            &[
                ("main.js", "import { watch } from \"./vendor/@x/flags@1.0.0/dist/client.js\";\nwatch();\n"),
                (
                    "vendor/@x/flags@1.0.0/dist/client.js",
                    "import { save } from \"longshot/storage\";\nimport player from \"longshot/player\";\n\
                     export function watch() { save.flagChanged.on(() => {}); }\n\
                     export function heal() { player.set({ life: 4 }); }\n",
                ),
            ],
        );
        let l = lint_of(s.path());
        assert!(!l.iter().any(|x| x.contains("does not seem to use")), "{l:#?}");
        assert!(!l.iter().any(|x| x.starts_with("error")), "{l:#?}");
    }

    /// A surface, a mount's `surface` option and a handle's method of the vendored package count too,
    /// as they do in the mod's own code.
    #[test]
    fn a_vendored_packages_surfaces_and_handle_methods_explain_a_permission_too() {
        let method = members().handle_methods[0];
        let s = test_mod(
            "lint-vendored-ui",
            json!({"permissions": ["ui.hud", "ui.pausemenu", method.1]}),
            &[
                ("main.js", "import { show } from \"./vendor/@x/ui@1.0.0/dist/show.js\";\nshow();\n"),
                (
                    "vendor/@x/ui@1.0.0/dist/show.js",
                    &format!(
                        "import {{ Hud, mount }} from \"longshot/ui\";\n\
                         export function show(h) {{ mount(Hud); mount(show, {{ surface: \"pause\" }}); h.{}(1); }}\n",
                        method.0
                    ),
                ),
            ],
        );
        let l = lint_of(s.path());
        assert!(!l.iter().any(|x| x.contains("does not seem to use")), "{l:#?}");
        assert!(!l.iter().any(|x| x.starts_with("error")), "{l:#?}");
    }

    /// What a scene ends early is in its file for a vendored package too: its import explains the grants, whether it
    /// calls the module, passes it on or only loads it. An import of its types alone loads nothing and explains none.
    #[test]
    fn a_vendored_packages_scene_import_explains_its_permissions() {
        let unused = |name: &str, code: &str| {
            let s = test_mod(
                name,
                json!({
                    "content": "content.js", "multiplayer": "all", "permissions": ["content.add", "content.patch"],
                }),
                &[
                    ("content.js", "import \"./vendor/@x/scenes@1.0.0/dist/ends.ts\";\n"),
                    ("vendor/@x/scenes@1.0.0/dist/ends.ts", code),
                ],
            );
            let l = lint_of(s.path());
            assert!(!l.iter().any(|x| x.starts_with("error")), "{code}: {l:#?}");
            l.iter().filter(|x| x.contains("does not seem to use")).count()
        };
        for (name, code) in [
            (
                "lint-vendored-ends",
                "import { declareEnds } from \"longshot/cinematics/content\";\n\
                 declareEnds(\"data/scenes/gate/scene.json\");\n",
            ),
            ("lint-vendored-passed-on", "export { declareEnds } from \"longshot/cinematics/content\";\n"),
            ("lint-vendored-bare", "import \"longshot/cinematics/content\";\n"),
        ] {
            assert_eq!(unused(name, code), 0, "{code}");
        }
        // (content.add alone: content.patch is never called unused, `UNSEEN`)
        assert_eq!(unused("lint-vendored-types", "import type { Scene } from \"longshot/cinematics/content\";\n"), 1);
    }

    #[test]
    fn a_typescript_file_imported_by_an_older_form_is_a_warning_naming_its_ts_form() {
        let s = test_mod(
            "lint-ts-form",
            json!({"entry": "main.ts"}),
            &[
                (
                    "main.ts",
                    "import { a } from \"./a.js\";\nimport { b } from \"./b\";\nimport { c } from \"./c.ts\";\n",
                ),
                ("a.ts", "export const a = 1;\n"),
                ("b.tsx", "export const b = 1;\n"),
                ("c.ts", "export const c = 1;\n"),
            ],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["warning main.ts:1", "\"./a.js\"", "\"./a.ts\""]), "{l:#?}");
        assert!(has(&l, &["warning main.ts:2", "\"./b\"", "\"./b.tsx\""]), "{l:#?}");
        assert!(!has(&l, &["./c.ts"]), "{l:#?}");
    }

    #[test]
    fn the_multiplayer_rule_is_the_loaders_refusal() {
        for extra in
            [json!({"permissions": ["state.write"]}), json!({"permissions": ["items.grant"], "multiplayer": "local"})]
        {
            let s = test_mod("lint-mp", extra, &[]);
            let l = lint_of(s.path());
            assert!(has(&l, &["error mod.toml", "multiplayer"]), "{l:#?}");
        }
    }

    #[test]
    fn an_unknown_api_module_and_a_mod_import_without_its_dependency() {
        let s = test_mod(
            "lint-imports",
            json!({}),
            &[("main.js", "import x from \"longshot/nothing\";\nimport { count } from \"mod:mooki/item-names\";\n")],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["error main.js:1", "\"longshot/nothing\", which API"]), "{l:#?}");
        assert!(
            has(&l, &["error main.js:2", "\"mod:mooki/item-names\", which \"dependencies\" does not name"]),
            "{l:#?}"
        );
        let ok = test_mod(
            "lint-imports-ok",
            json!({"dependencies": ["mooki/item-names >= 1.0.0"]}),
            &[("main.js", "import { count } from \"mod:mooki/item-names\";\n")],
        );
        let l = lint_of(ok.path());
        assert!(!l.iter().any(|x| x.starts_with("error")), "{l:#?}");
    }

    #[test]
    fn ui_surfaces_and_the_network_need_their_permissions() {
        let s = test_mod(
            "lint-ui",
            json!({}),
            &[(
                "main.js",
                "import { Hud, Text, h, mount } from \"longshot/ui\";\nimport net from \"longshot/net\";\n\
                 mount(h(Hud, {}, h(Text, {}, \"hi\")));\nnet.connect(\"wss://tracker.example.org/ws\");\n",
            )],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["error", "uses ui.hud"]), "{l:#?}");
        assert!(has(&l, &["error", "uses the network"]), "{l:#?}");
        let ok = test_mod(
            "lint-ui-ok",
            json!({"permissions": ["ui.hud"], "net": ["wss://tracker.example.org"]}),
            &[(
                "main.js",
                "import { Hud, h, mount } from \"longshot/ui\";\nimport net from \"longshot/net\";\n\
                 mount(h(Hud, {}));\nnet.connect(\"wss://other.example.org/ws\");\n",
            )],
        );
        let l = lint_of(ok.path());
        assert!(!l.iter().any(|x| x.starts_with("error")), "{l:#?}");
        assert!(has(&l, &["warning main.js:4", "wss://other.example.org is not in \"net\""]), "{l:#?}");
    }

    #[test]
    fn a_dpad_anchor_read_requires_ui_hud() {
        let script = "import { dpadIconAnchor } from \"longshot/ui\";\ndpadIconAnchor(\"dpadDown\");\n";
        let no_permission = test_mod("lint-dpad", json!({}), &[("main.js", script)]);
        let l = lint_of(no_permission.path());
        assert!(has(&l, &["error", "uses ui.hud", "main.js:2 ui.dpadIconAnchor"]), "{l:#?}");
        let granted = test_mod("lint-dpad-ok", json!({"permissions": ["ui.hud"]}), &[("main.js", script)]);
        let l = lint_of(granted.path());
        assert!(l.is_empty(), "{l:#?}");
    }

    #[test]
    fn budget_hints() {
        let s = test_mod(
            "lint-budget",
            json!({"permissions": ["actors.read"]}),
            &[(
                "main.js",
                "import { frame } from \"longshot/game\";\nimport { list } from \"longshot/actors\";\n\
                 frame.on(() => { const all = list(); for (;;) { break; } });\n",
            )],
        );
        let l = lint_of(s.path());
        assert!(!l.iter().any(|x| x.starts_with("error")), "{l:#?}");
        assert!(has(&l, &["hint", "every frame"]), "{l:#?}");
        assert!(has(&l, &["hint main.js:3", "actors.list() with no filter"]), "{l:#?}");
        assert!(has(&l, &["hint main.js:3", "a loop with no end condition"]), "{l:#?}");
        // the hints name the sandbox's real limits (script::limits), not numbers of their own
        let ms = |ns: i64| ns / 1_000_000;
        let callback = format!("a callback has {} ms of CPU time", ms(script::limits::CALLBACK_NS));
        assert!(has(&l, &["hint main.js:3", &callback]), "{l:#?}");
        let frame = format!(
            "{} ms a frame before it is warned ({} ms, a fault)",
            ms(script::limits::MOD_FRAME_WARN_NS),
            ms(script::limits::MOD_FRAME_FAULT_NS)
        );
        assert!(has(&l, &["hint", "every frame", &frame]), "{l:#?}");
        let big = format!("// x\n{}", "x".repeat(2 * 1024 * 1024 + 10));
        let s = test_mod("lint-big", json!({}), &[("main.js", &big)]);
        assert!(has(&lint_of(s.path()), &["error", "at most 2 MB"]));
    }

    #[test]
    fn a_blender_file_saved_with_compress_is_the_authors_and_a_game_file_named_so_is_not() {
        let zstd = |bytes: &[u8]| ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest);
        let s = test_mod("lint-blend", json!({}), &[("maps/open.blend", "BLENDER-v405")]);
        for (rel, inside) in [
            ("maps/cave.blend", b"BLENDER17-01v0503 and the rest".as_slice()),
            ("maps/cave.blend1", b"BLENDER17-01v0503"),
            ("maps/pack.blend", b"SARC and the rest"),
            ("maps/short.blend", b"BLEN"),
            ("maps/cave.dat", b"BLENDER17-01v0503"),
        ] {
            std::fs::write(s.path().join(rel), zstd(inside)).unwrap();
        }
        let l = lint_of(s.path());
        let refused = |rel: &str| has(&l, &[&format!("error {rel}"), "a Zstandard frame, outside romfs/"]);
        for rel in ["maps/open.blend", "maps/cave.blend", "maps/cave.blend1"] {
            assert!(!refused(rel), "{rel}: {l:#?}");
        }
        for rel in ["maps/pack.blend", "maps/short.blend", "maps/cave.dat"] {
            assert!(refused(rel), "{rel}: {l:#?}");
        }
    }

    #[test]
    fn the_games_own_files_are_refused_outside_romfs_and_an_asset_patch_recommended_in_it() {
        let s = test_mod(
            "lint-game-files",
            json!({}),
            &[
                ("data/thing.dat", "SARC\0\0\0\0"),
                ("romfs/Pack/A.pack.zs", "x"),
                ("variants/red/A.bntx.zs", "x"),
                ("data/variants/A.bntx.zs", "x"),
            ],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["error data/thing.dat", "a SARC archive, outside romfs/"]), "{l:#?}");
        // (content.serve's folder, at the mod's top alone: a warning there, as in romfs/)
        assert!(has(&l, &["warning variants/red/A.bntx.zs", "in variants/", "a whole game file"]), "{l:#?}");
        assert!(!has(&l, &["error variants/"]), "{l:#?}");
        assert!(has(&l, &["error data/variants/A.bntx.zs", "outside romfs/ and variants/"]), "{l:#?}");
        assert!(
            has(
                &l,
                &["warning romfs/Pack/A.pack.zs", "in romfs/: a whole game file", "mod asset to-patch Pack/A.pack.zs"]
            ),
            "{l:#?}"
        );
    }

    #[test]
    fn an_animation_of_the_authors_is_kept_with_its_gltf() {
        let ex = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/examples/puffed-cucco/anims");
        let gltf = std::fs::read_to_string(ex.join("puff.gltf")).expect("the glTF");
        let anim = std::fs::read(ex.join("puff.anim.bfres")).expect("its file");
        let s = test_mod("lint-anim", json!({}), &[("anims/puff.gltf", &gltf)]);
        s.write("anims/puff.anim.bfres", &anim);
        let l = lint_of(s.path());
        assert!(!has(&l, &["anims/puff.anim.bfres"]), "{l:#?}");
        // (one byte of its curves changed: not what its glTF makes, so it may be the game's)
        let mut changed = anim.clone();
        let at = changed.len() - 9;
        changed[at] ^= 0x40;
        s.write("anims/puff.anim.bfres", &changed);
        assert!(has(&lint_of(s.path()), &["error anims/puff.anim.bfres", "a BFRES model, outside romfs/"]));
        // (and with no glTF beside it, the error says to keep it)
        std::fs::remove_file(s.path().join("anims/puff.gltf")).expect("removed");
        s.write("anims/puff.anim.bfres", &anim);
        assert!(has(&lint_of(s.path()), &["error anims/puff.anim.bfres", "kept with the glTF mod anim made it of"]));
    }

    #[test]
    fn comments_and_strings_are_not_code() {
        let s = test_mod(
            "lint-comments",
            json!({"permissions": ["state.read"]}),
            &[(
                "main.js",
                "import player from \"longshot/player\";\nconst t = `${player.state().life} \"x\"`;\n// player.set()\n\
                 const u = \"player.set(1)\";\n",
            )],
        );
        let l = lint_of(s.path());
        assert!(!l.iter().any(|x| x.starts_with("error") || x.contains("does not seem to use")), "{l:#?}");
    }

    #[test]
    fn an_anchored_mod_checks_no_files_in_its_own_folder() {
        let s = test_mod(
            "lint-anchor",
            json!({"anchor": "data"}),
            &[("main.js", "\nimport files from \"longshot/files\";\nfiles.json(\"data/not-in-this-mod.json\");\n")],
        );
        let l = lint_of(s.path());
        assert!(!has(&l, &["files.path"]), "{l:#?}");
    }

    #[test]
    fn a_campaign_leaves_its_inline_submods_code_to_their_own_check() {
        let s = test_mod(
            "lint-campaign",
            json!({"permissions": ["state.read"], "saves": "separate"}),
            &[
                ("main.js", "import player from \"longshot/player\";\nplayer.state();\n"),
                (
                    "mods/screen/mod.toml",
                    "id = \"mooki/test-mod.screen\"\nname = \"Screen\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\
                     api = \"0.1\"\nruntime = \"js\"\nentry = \"main.js\"\nanchor = \"data\"\npermissions = []\n\
                     [game]\nbuilds = [\"*\"]\n",
                ),
                ("mods/screen/main.js", "import files from \"longshot/files\";\nfiles.json(\"main-screen.json\");\n"),
            ],
        );
        let mut toml = std::fs::read_to_string(s.path().join("mod.toml")).expect("its manifest");
        toml.push_str("\n[campaign]\ntitle = \"A\"\n");
        s.write("mod.toml", toml);
        let l = lint_of(s.path());
        assert!(!has(&l, &["files.path"]), "the submod's anchored read is its own check's: {l:#?}");
        assert!(!l.iter().any(|x| x.starts_with("error")), "{l:#?}");
    }

    #[test]
    fn a_json_import_and_a_literal_path_are_checked_as_the_game_reads_them() {
        let s = test_mod(
            "lint-data",
            json!({}),
            &[
                (
                    "main.js",
                    "\nimport files from \"longshot/files\";\n\
                     import good from \"./data/good.json\" with { type: \"json\" };\n\
                     import bad from \"./data/bad.json\" with { type: \"json\" };\n\
                     import gone from \"./data/gone.json\" with { type: \"json\" };\n\
                     import bare from \"./data/good.json\";\n\
                     files.text(\"data/note.txt\");\n\
                     files.json(\"data/bad.json\");\n\
                     files.bytes(\"data/none.dat\");\n\
                     files.text(\"../up.txt\");\n\
                     files.text(\"test/fixture.txt\");\n\
                     files.exists(\"data/maybe.json\");\n",
                ),
                ("data/good.json", "{}"),
                ("data/bad.json", "{,}"),
                ("data/note.txt", "x"),
                ("test/fixture.txt", "x"),
            ],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["error main.js:4", "data/bad.json", "not JSON"]), "{l:#?}");
        assert!(has(&l, &["error main.js:5", "data/gone.json", "no such file"]), "{l:#?}");
        assert!(has(&l, &["error main.js:6", "with { type: \"json\" }"]), "{l:#?}");
        assert!(has(&l, &["error main.js:8", "files.json(\"data/bad.json\")", "not JSON"]), "{l:#?}");
        assert!(has(&l, &["error main.js:9", "data/none.dat", "no such file"]), "{l:#?}");
        assert!(has(&l, &["error main.js:10", "../up.txt"]), "{l:#?}");
        assert!(has(&l, &["error main.js:11", "test/fixture.txt", "a package leaves it out"]), "{l:#?}");
        for n in [3, 7, 12] {
            assert!(!has(&l, &[format!("main.js:{n}:").as_str()]), "line {n}: {l:#?}");
        }
    }

    /// An import takes 4 MB and 255 arrays and objects deep; `files.json()` what one value of the API holds.
    #[test]
    fn a_json_file_is_checked_by_the_limits_of_the_way_it_is_read() {
        let deep = |n: usize| "[".repeat(n) + &"]".repeat(n);
        let text = |bytes: usize| format!("\"{}\"", "x".repeat(bytes - 2));
        let most = api::value::VALUE_BYTES;
        let s = test_mod(
            "lint-json-limits",
            json!({}),
            &[
                (
                    "main.js",
                    "import files from \"longshot/files\";\n\
                     import a from \"./data/larger.json\" with { type: \"json\" };\n\
                     import b from \"./data/d255.json\" with { type: \"json\" };\n\
                     import c from \"./data/d256.json\" with { type: \"json\" };\n\
                     files.json(\"data/most.json\");\n\
                     files.json(\"data/larger.json\");\n\
                     files.json(\"data/d64.json\");\n\
                     files.json(\"data/d65.json\");\n\
                     files.json(\"data/d255.json\");\n\
                     files.text(\"data/larger.json\");\n",
                ),
                ("data/most.json", &text(most)),
                ("data/larger.json", &text(most + 1)),
                ("data/d64.json", &deep(64)),
                ("data/d65.json", &deep(65)),
                ("data/d255.json", &deep(255)),
                ("data/d256.json", &deep(256)),
            ],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["error main.js:4", "data/d256.json", "at most 255 arrays and objects deep"]), "{l:#?}");
        assert!(has(&l, &["error main.js:6", "files.json() refuses it", "262145 bytes", "import it"]), "{l:#?}");
        assert!(has(&l, &["error main.js:8", "files.json() refuses it", "more than 64 deep", "import it"]), "{l:#?}");
        assert!(has(&l, &["error main.js:9", "files.json() refuses it", "import it"]), "{l:#?}");
        for n in [2, 3, 5, 7, 10] {
            assert!(!has(&l, &[format!("main.js:{n}:").as_str()]), "line {n}: {l:#?}");
        }
    }

    #[test]
    fn a_min_nightly_needs_the_release_beside_it() {
        let of = |extra: serde_json::Value| {
            let m = test_mod("lint-nightly", extra, &[]);
            lint_of(m.path())
        };
        let says = ["warning mod.toml", "\"minNightly\" = 1748", "longshot >= x.y.z"];
        assert!(has(&of(json!({"minNightly": 1748})), &says));
        assert!(has(&of(json!({"minNightly": 1748, "dependencies": ["longshot < 9.0.0"]})), &says));
        assert!(!has(&of(json!({"minNightly": 1748, "dependencies": ["longshot >= 4.3.0"]})), &["minNightly"]));
        assert!(!has(&of(json!({"dependencies": ["longshot >= 4.3.0"]})), &["minNightly"]));
    }

    #[test]
    fn save_flags_raised_past_256_are_a_hint() {
        let flags = |n: usize| -> Vec<serde_json::Value> {
            (0..n).map(|i| json!({"id": format!("f{i}"), "kind": "switch"})).collect()
        };
        let s = test_mod(
            "lint-flags",
            json!({"permissions": ["storage"], "saveFlagsMax": 512, "saveFlags": flags(300)}),
            &[("main.js", "import { save } from \"longshot/storage\";\nsave.flags.get(\"f0\");\n")],
        );
        let l = lint_of(s.path());
        assert!(has(&l, &["hint", "300 save flags (raised past 256 by \"saveFlagsMax\")"]), "{l:#?}");
        let s = test_mod(
            "lint-flags-few",
            json!({"permissions": ["storage"], "saveFlags": flags(3)}),
            &[("main.js", "import { save } from \"longshot/storage\";\nsave.flags.get(\"f0\");\n")],
        );
        assert!(!lint_of(s.path()).iter().any(|x| x.contains("save flags (raised")));
    }

    #[test]
    fn the_owner_local_and_a_missing_licence() {
        let s = test_mod("lint-local", json!({"id": "local/x", "license": null}), &[]);
        let l = lint_of(s.path());
        assert!(has(&l, &["hint mod.toml", "\"local\" is for mods never published"]), "{l:#?}");
        assert!(has(&l, &["warning mod.toml", "no \"license\""]), "{l:#?}");
    }
}
