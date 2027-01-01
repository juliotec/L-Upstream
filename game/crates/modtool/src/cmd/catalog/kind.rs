//! What the catalog holds besides a mod's own names: every entry of the game, by **kind** (a texture, a sound...), in
//! one searchable list, and written only when it is picked.
//!
//! - `mod catalog --list [--kinds K,...]` writes `list.jsonl`: a first line (the notice, the game's stamp, the kinds in
//!   it), then one [`Row`] a line. Nothing else of the game is written.
//! - `--find WORDS` prints the rows that hold every word.
//! - `--take KIND:NAME,...` writes those entries (`*` stands for any run of characters: `texture:*_Alb`). How many and
//!   how large is said first; more than [`ASK`] bytes are refused without `--yes`.
//!
//! A kind is one file beside this one: a type that is a [`Kind`], its `mod` line in `catalog.rs` and its place in
//! [`KINDS`]. It reads the game through [`Game`] and writes through [`To`], never the disk itself. Reading a format
//! belongs in the `content` crate. A file that does not read is a row with its reason ([`Row::unread`]) or an `Err`,
//! never a panic, and never the end of the run.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::super::data::Reader;
use super::needs::Needs;
use super::{Folder, Renderer, marked};
use crate::args::Args;
use crate::error::{Error, Result};
use crate::gamedata;
use crate::out::Out;

/// The kinds, in the list's order.
pub(super) const KINDS: [&dyn Kind; 8] = [
    &super::effect::Effects,
    &super::map::Maps,
    &super::material::Materials,
    &super::model::Models,
    &super::motion::Motions,
    &super::material::Shaders,
    &super::sound::Sounds,
    &super::texture::Textures,
];
/// The list's shape and what its rows are made by: raised with either, so that a list an older version left is made again
/// (2: the grounds' layers are textures of their own).
const LIST: u32 = 2;
/// The list's file.
pub(super) const LIST_FILE: &str = "list.jsonl";
/// The most bytes written without `--yes`.
const ASK: u64 = 2 << 30;
/// The most rows `--find` prints.
const SHOWN: usize = 200;
/// The most places `--find` prints of a row ([`Row::used`]); the rest are counted. The list has them all.
const USED_SHOWN: usize = 8;

/// One kind of the catalog's entries.
pub(crate) trait Kind: Sync {
    /// Its name on the command line and in a row: one lowercase word, singular (`texture`).
    fn name(&self) -> &'static str;
    /// The folders its files go in, each with what they end in (`("game/textures", ".png")`): `game/` and one name.
    fn folders(&self) -> &'static [(&'static str, &'static str)];
    /// How its files are written, a number: another one makes them again.
    fn writer(&self) -> u32;
    /// Whether the files of `row` are its own: a list is a file anyone may have written, and what a row names is removed
    /// before it is written again. One file, in one of the kind's folders, named as [`file`] does; a kind whose entries
    /// have others says which.
    fn owns(&self, row: &Row) -> bool {
        matches!(&row.files[..], [f] if self.folders().iter().any(|(folder, end)| *f == file(folder, &row.name, end)))
    }
    /// Every entry of the game. Names, tables and headers only: it must be quick over the whole game, and hold no file
    /// once its row is made.
    fn list(&self, game: &mut Game<'_>) -> Result<Vec<Row>>;
    /// About how many bytes `row` takes once written. Asked for the picked rows only, so it may read its file's header.
    fn size(&self, game: &mut Game<'_>, row: &Row) -> std::result::Result<u64, String>;
    /// Whether a map or a mod that has the names `needs` uses `row`.
    fn needed(&self, row: &Row, needs: &Needs) -> bool {
        needs.name(&row.name, &row.used)
    }
    /// The kind whose entries come with this one's when it is picked, if any (a model's pictures).
    fn brings(&self) -> Option<&'static str> {
        None
    }
    /// The names of those entries for `row`; one the game has not is passed over.
    fn brought(&self, _: &mut Game<'_>, _: &Row) -> std::result::Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Writes `row`: every one of [`Row::files`], through `to`. An `Err` is its reason, said by the run.
    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> std::result::Result<(), String>;
}

/// One entry of the list.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Row {
    /// Its name as a mod writes it, unique in its kind.
    pub(crate) name: String,
    /// The game's file it is read from.
    pub(crate) from: String,
    /// Where the game uses it: actors, maps, a character's name. Empty when nothing says.
    pub(crate) used: Vec<String>,
    /// How a mod uses it, a line it can copy. Empty when a mod can't yet.
    pub(crate) how: String,
    /// The files it is written as, by their place in the catalog ([`file`] makes one).
    pub(crate) files: Vec<String>,
    /// What else is good to know or to search by, a short name to a short value (its size, the pictures it uses).
    pub(crate) about: Map<String, Value>,
    /// Why it can't be written, when that is known already.
    pub(crate) unread: Option<String>,
}

impl Row {
    fn json(&self, kind: &str) -> Value {
        let mut v = json!({"kind": kind, "name": self.name, "from": self.from, "files": self.files});
        if !self.used.is_empty() {
            v["used"] = json!(self.used);
        }
        if !self.how.is_empty() {
            v["how"] = json!(self.how);
        }
        if !self.about.is_empty() {
            v["about"] = Value::Object(self.about.clone());
        }
        if let Some(why) = &self.unread {
            v["unread"] = json!(why);
        }
        v
    }

    /// A row of the list's file, with its kind; None for a line that is none.
    pub(super) fn of(v: &Value) -> Option<(String, Self)> {
        let texts = |k: &str| texts(&v[k]);
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        Some((
            v["kind"].as_str()?.to_owned(),
            Self {
                name: v["name"].as_str()?.to_owned(),
                from: text("from"),
                used: texts("used"),
                how: text("how"),
                files: texts("files"),
                about: v["about"].as_object().cloned().unwrap_or_default(),
                unread: v["unread"].as_str().map(str::to_owned),
            },
        ))
    }

    /// Whether each of `words` (lowercase) is in its kind, its name, its file, where it is used or what it is about.
    fn holds(&self, kind: &str, words: &[String]) -> bool {
        let about = if self.about.is_empty() { String::new() } else { Value::Object(self.about.clone()).to_string() };
        let text = [kind, &self.name, &self.from, &self.used.join("\n"), &about].join("\n").to_lowercase();
        words.iter().all(|w| text.contains(w.as_str()))
    }
}

/// The game a kind reads: its tables and files by [`Reader`] (`reader.read` unpacks one, `reader.under` lists a folder),
/// and its texture decoder when there is one.
pub(crate) struct Game<'r> {
    pub(crate) reader: Reader<'r>,
    pub(super) decoder: Option<Renderer>,
    /// The pass over the models that the materials and the shaders share, once one of them made it.
    pub(super) shading: Option<Rc<super::material::Scan>>,
    /// The words the materials' settings are named by, once read.
    pub(super) words: Option<Rc<content::assets::material_read::Names>>,
    /// Who plays each clip, once read.
    pub(super) players: Option<Rc<super::motion::Players>>,
    /// The bones of each model a clip was tried on; None for one that doesn't read.
    pub(super) bones: HashMap<String, Option<Rc<Vec<content::assets::bfres::Bone>>>>,
    /// The last file [`Game::file`] gave.
    last: Option<(String, Rc<Vec<u8>>)>,
}

impl<'r> Game<'r> {
    pub(super) fn new(reader: Reader<'r>, decoder: Option<Renderer>) -> Self {
        Self { reader, decoder, shading: None, words: None, players: None, bones: HashMap::new(), last: None }
    }

    /// A file of the game's that holds many entries, for a kind that writes them one at a time: the last one is kept.
    pub(super) fn file(&mut self, rel: &str) -> std::result::Result<Rc<Vec<u8>>, String> {
        if let Some((_, b)) = self.last.as_ref().filter(|(at, _)| at == rel) {
            return Ok(Rc::clone(b));
        }
        // (let go first: two large ones are never held at once)
        self.last = None;
        let b = Rc::new(self.reader.read(rel).map_err(|e| format!("not read: {e}"))?);
        self.last = Some((rel.to_owned(), Rc::clone(&b)));
        Ok(b)
    }
}

/// Where a kind writes: its own row's files alone, in the catalog's folder.
pub(crate) struct To<'f> {
    folder: &'f Folder,
    files: &'f [String],
    /// What was written, and its size.
    done: BTreeSet<String>,
    bytes: u64,
    lost: Option<String>,
    said: Vec<String>,
}

impl To<'_> {
    /// The row is written but for this: said by the run, and tried again by the next one that picks it.
    pub(crate) fn lost(&mut self, what: &str) {
        self.lost = Some(what.to_owned());
    }

    /// The row is written, and this is good to know of it: said by the run.
    pub(crate) fn say(&mut self, what: String) {
        self.said.push(what);
    }

    /// Writes `file`, one of the row's. A model, a clip, a picture or a sound without the catalog's mark
    /// ([`crate::gamedata::ASSET`]) is refused: nothing else tells `mod check` it is the game's once it is moved.
    pub(crate) fn put(&mut self, file: &str, bytes: &[u8]) -> std::result::Result<(), String> {
        if !self.files.iter().any(|f| f == file) {
            return Err(format!("{file} is not one of its files"));
        }
        if crate::gamedata::unmarked(file, bytes) {
            return Err(format!("{file} was made without the catalog's mark"));
        }
        self.folder.put(file, bytes).map_err(|e| e.to_string())?;
        self.done.insert(file.to_owned());
        self.bytes += bytes.len() as u64;
        Ok(())
    }
}

/// The place of the file of an entry: `folder` (one of the kind's), its name, `end`. A name with anything but letters,
/// digits, `_`, `-` and `.` has each replaced and its hash added, so two names never share a file.
pub(crate) fn file(folder: &str, name: &str, end: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    let safe: String = name.chars().map(|c| if plain(c) { c } else { '_' }).collect();
    if safe == name && !name.is_empty() && !name.starts_with('.') {
        return format!("{folder}/{name}{end}");
    }
    let hash = content::patch::flag_hash(name.as_bytes());
    format!("{folder}/{}-{hash:08x}{end}", safe.trim_start_matches('.'))
}

/// Whether the command line asks for the list or an entry of it.
pub(super) fn asked(a: &Args) -> bool {
    a.has("--list") || ["--find", "--take", "--kinds"].iter().any(|o| a.value(o).is_some())
}

fn kind_named<'k>(kinds: &[&'k dyn Kind], name: &str, option: &str) -> Result<&'k dyn Kind> {
    kinds.iter().find(|k| k.name() == name).copied().ok_or_else(|| {
        let all: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
        Error::Usage(format!("mod catalog: {option}: no kind {name:?} (there are: {})", all.join(", ")))
    })
}

/// `--take`'s picks: each `KIND:NAME`, its name maybe with `*`.
fn picks<'k>(kinds: &[&'k dyn Kind], a: &Args) -> Result<Vec<(&'k dyn Kind, String)>> {
    let each = a.values("--take").flat_map(|v| v.split(',')).map(str::trim).filter(|p| !p.is_empty());
    each.map(|p| {
        let (kind, name) = p.split_once(':').filter(|(_, n)| !n.is_empty()).ok_or_else(|| {
            Error::Usage(format!("mod catalog: --take {p}: a kind, a colon and a name (texture:*_Alb)"))
        })?;
        Ok((kind_named(kinds, kind, "--take")?, name.to_owned()))
    })
    .collect()
}

/// Whether `name` is `pattern`'s, whose `*` stand for any run of characters.
fn matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let Some(last) = parts.next_back() else { return rest.is_empty() };
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// The texts of a list.
pub(super) fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect()
}

/// The text of a JSON file of the catalog: the game-data notice first, whatever order an object's keys are written in
/// (the guard reads a file's start alone).
pub(super) fn noted(doc: &Value) -> String {
    let doc = doc.to_string();
    let rest = doc.strip_prefix('{').unwrap_or(&doc);
    format!("{{\"notice\":{}{}{rest}\n", json!(gamedata::NOTICE), if rest == "}" { "" } else { "," })
}

/// A number of bytes, to read.
fn large(bytes: u64) -> String {
    let mb = bytes / (1 << 20);
    match mb {
        0 => format!("{} KB", bytes.div_ceil(1 << 10)),
        1..=9999 => format!("{mb} MB"),
        _ => format!("{} GB", mb >> 10),
    }
}

/// The list's rows by kind: those of the file when they are of this game, the others read from the game (`again`: all). A
/// kind with a row whose files are not its own ([`Kind::owns`]) is read from the game too: none of its rows is trusted.
/// `met` gets the names two entries of a kind have: one of them is not in the list.
fn rows(
    kinds: &[&dyn Kind],
    wanted: &[&dyn Kind],
    game: &mut Game<'_>,
    folder: &Folder,
    stamp: &str,
    again: bool,
    met: &mut Vec<String>,
) -> Result<BTreeMap<String, Vec<Row>>> {
    let mut have: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    let text = std::fs::read_to_string(folder.path(LIST_FILE)).unwrap_or_default();
    let mut lines = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap_or_default());
    let head = lines.next().unwrap_or_default();
    if head["list"] == LIST && head["game"] == stamp {
        let named = head["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str);
        have = named.map(|k| (k.to_owned(), Vec::new())).collect();
        for (kind, row) in lines.filter_map(|v| Row::of(&v)) {
            let owned = |k: &&dyn Kind| k.name() == kind && (row.unread.is_some() || k.owns(&row));
            if !kinds.iter().any(owned) {
                have.remove(&kind);
            } else if let Some(rows) = have.get_mut(&kind) {
                rows.push(row);
            }
        }
    }
    let to_read: Vec<_> = wanted.iter().filter(|k| again || !have.contains_key(k.name())).collect();
    if to_read.is_empty() {
        return Ok(have);
    }
    for k in to_read {
        let mut rows = k.list(game)?;
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        rows.dedup_by(|a, b| {
            let same = a.name == b.name;
            if same {
                met.push(format!("{}:{}", k.name(), a.name));
            }
            same
        });
        have.insert(k.name().to_owned(), rows);
    }
    have.retain(|k, _| kinds.iter().any(|x| x.name() == k));
    let mut text = noted(&json!({"list": LIST, "game": stamp, "kinds": have.keys().collect::<Vec<_>>()}));
    for (kind, rows) in &have {
        for r in rows {
            text.push_str(&r.json(kind).to_string());
            text.push('\n');
        }
    }
    folder.put(LIST_FILE, text.as_bytes())?;
    Ok(have)
}

/// `mod catalog` with `--list`, `--find` or `--take`, in the catalog's folder `target` of the mod `id`; or, with `needs`,
/// what goes with those names.
pub(super) fn run(
    kinds: &[&dyn Kind],
    a: &Args,
    needs: Option<&Needs>,
    (id, stamp): (&str, &str),
    game: &mut Game<'_>,
    target: &Path,
    out: &mut Out,
) -> Result<()> {
    let mut picks = picks(kinds, a)?;
    if needs.is_none() && picks.is_empty() && !a.has("--list") && a.value("--find").is_none() {
        return Err(Error::Usage("mod catalog: --kinds goes with --list or --find, which it narrows".to_owned()));
    }
    let named = super::list_of(a.value("--kinds"));
    let mut wanted = named.iter().map(|k| kind_named(kinds, k, "--kinds")).collect::<Result<Vec<_>>>()?;
    if let Some(needs) = needs.filter(|_| wanted.is_empty()) {
        // (a file of stand-ins has models and pictures alone: the other kinds are long to list)
        wanted = kinds.iter().filter(|k| needs.code || ["model", "texture"].contains(&k.name())).copied().collect();
    } else if wanted.is_empty() {
        wanted = if picks.is_empty() { kinds.to_vec() } else { picks.iter().map(|(k, _)| *k).collect() };
    }
    // (each once, in their order: two picks of one kind are one list to read, and to search)
    let mut once = BTreeSet::new();
    wanted.retain(|k| once.insert(k.name()));
    let mut brought: Vec<&dyn Kind> = Vec::new();
    for (k, _) in &picks {
        if !wanted.iter().any(|w| w.name() == k.name()) {
            wanted.push(*k);
        }
    }
    let all = needs.map_or(&[][..], |_| &wanted[..]);
    for k in picks.iter().map(|(k, _)| k).chain(all) {
        let brings = k.brings().and_then(|b| kinds.iter().find(|x| x.name() == b)).copied();
        if let Some(b) = brings.filter(|b| !wanted.iter().chain(&brought).any(|w| w.name() == b.name())) {
            brought.push(b);
        }
    }
    let folder = Folder::open(target)?;
    let file = target.join("index.json");
    let fresh = || {
        json!({"catalog": super::SHAPE, "mod": id, "game": stamp, "actors": {}, "textures": {}, "maps": {},
            "characters": {}, "missing": []})
    };
    let mut index = match super::json_of(&file)? {
        Value::Null => fresh(),
        index => index,
    };
    let stale = index["game"] != stamp;
    if stale && needs.is_some() && index["maps"].as_object().is_none_or(Map::is_empty) {
        out.line("the catalog there is of another game, or another build of it: made again".to_owned());
        for f in super::listed(&index) {
            folder.forget(&f)?;
        }
        index = fresh();
    } else if stale {
        return Err(Error::Failed(format!(
            "--out {}: the catalog there is of another game, of another build of it, or of a run that stopped: `mod \
             catalog` with no --list, --find or --take makes it again first",
            target.display()
        )));
    }
    // (marked as game data before anything of the game is written)
    folder.put("index.json", marked(&index)?.as_bytes())?;
    let read: Vec<&dyn Kind> = wanted.iter().chain(&brought).copied().collect();
    let mut met = Vec::new();
    let rows = rows(kinds, &read, game, &folder, stamp, a.has("--list"), &mut met)?;
    for name in met.iter().take(SHOWN) {
        out.line(format!("{name}: two entries of the game have this name, only the first is listed"));
    }
    let list = List { kinds, rows };
    if a.has("--list") {
        for k in &wanted {
            let bad = list.of(*k).iter().filter(|r| r.unread.is_some()).count();
            let bad = if bad == 0 { String::new() } else { format!(", {bad} can't be read") };
            out.line(format!("{}: {}{bad}", k.name(), list.of(*k).len()));
        }
        out.line(format!("wrote {}", folder.path(LIST_FILE).display()));
    }
    let mut found = Vec::new();
    if let Some(words) = a.value("--find") {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        for k in &wanted {
            found.extend(list.of(*k).iter().filter(|r| r.holds(k.name(), &words)).map(|r| (k.name(), r)));
        }
        for (kind, r) in found.iter().take(SHOWN) {
            let mut used = r.used.iter().take(USED_SHOWN).cloned().collect::<Vec<_>>().join(", ");
            if r.used.len() > USED_SHOWN {
                used += &format!(" and {} more", r.used.len() - USED_SHOWN);
            }
            let used = if used.is_empty() { used } else { format!("  ({used})") };
            out.line(format!("{kind}:{}{used}", r.name));
        }
        if found.len() > SHOWN {
            out.line(format!("and {} more: they are all in {LIST_FILE}", found.len() - SHOWN));
        }
    }
    let shown: Vec<Value> = found.iter().take(SHOWN).map(|(k, r)| r.json(k)).collect();
    let mut unknown = Vec::new();
    if let Some(needs) = needs {
        for k in &wanted {
            let hits = list.of(*k).iter().filter(|r| k.needed(r, needs));
            picks.extend(hits.map(|r| (*k, r.name.clone())));
        }
        unknown = not_there(needs, game, &list)?;
        for name in &unknown {
            out.line(format!("not in your game: {name} (of another version, or of a mod): its stand-in stays"));
        }
        if picks.is_empty() {
            out.line("it names nothing of the game's to take".to_owned());
        }
    }
    let taken = take(&list, &picks, game, &folder, &mut index, a.has("--yes"), out)?;
    super::shown::write(&folder, &index)?;
    out.result(json!({"folder": target.display().to_string(), "found": found.len(), "rows": shown,
        "made": taken.made, "kept": taken.kept, "missing": taken.missing, "notes": taken.notes, "unknown": unknown}));
    Ok(())
}

/// The stand-ins of what this game has not, as `actor:NAME` and `texture:NAME`.
fn not_there(needs: &Needs, game: &mut Game<'_>, list: &List<'_>) -> Result<Vec<String>> {
    let actors: BTreeSet<String> = game.reader.table("ActorInfo")?.iter().map(super::super::data::row_id).collect();
    let textures: BTreeSet<&str> = list.rows.get("texture").into_iter().flatten().map(|r| r.name.as_str()).collect();
    let actors = needs.stand_ins("actor").filter(|n| !actors.contains(*n)).map(|n| format!("actor:{n}"));
    let textures = needs.stand_ins("texture").filter(|n| !textures.contains(n)).map(|n| format!("texture:{n}"));
    Ok(actors.chain(textures).collect())
}

/// The game's list, as far as it was read: each kind's rows.
struct List<'k> {
    kinds: &'k [&'k dyn Kind],
    rows: BTreeMap<String, Vec<Row>>,
}

impl List<'_> {
    fn of(&self, kind: &dyn Kind) -> &[Row] {
        self.rows.get(kind.name()).map_or(&[], Vec::as_slice)
    }
}

/// What became of the picked rows.
#[derive(Default)]
struct Taken {
    made: usize,
    kept: usize,
    /// What could not be written, with its reason.
    missing: Vec<String>,
    /// What is good to know of one that was.
    notes: Vec<String>,
}

/// Writes the picked rows.
fn take(
    list: &List<'_>,
    picks: &[(&dyn Kind, String)],
    game: &mut Game<'_>,
    folder: &Folder,
    index: &mut Value,
    yes: bool,
    out: &mut Out,
) -> Result<Taken> {
    let mut chosen: BTreeMap<(&str, &str), (&dyn Kind, &Row)> = BTreeMap::new();
    for (k, pattern) in picks {
        let before = chosen.len();
        let hits = list.of(*k).iter().filter(|r| matches(pattern, &r.name));
        chosen.extend(hits.map(|r| ((k.name(), r.name.as_str()), (*k, r))));
        if chosen.len() == before && !list.of(*k).iter().any(|r| matches(pattern, &r.name)) {
            return Err(Error::Failed(format!("--take {}:{pattern}: the game has none of that name", k.name())));
        }
    }
    let mut taken = index["taken"].as_object().cloned().unwrap_or_default();
    let Taken { mut made, mut kept, mut missing, mut notes } = Taken::default();
    let mut only_listed = 0usize;
    let (mut to_make, mut bytes) = (Vec::new(), 0u64);
    let mut seen = BTreeSet::new();
    while let Some(((kind, name), (k, r))) = chosen.pop_first() {
        if !seen.insert((kind, name)) {
            continue;
        }
        // (a kind that writes nothing: its row is all there is)
        if r.files.is_empty() && r.unread.is_none() {
            only_listed += 1;
            continue;
        }
        let key = format!("{kind}:{name}");
        let there = taken.get(&key).filter(|t| t["writer"] == k.writer());
        let there = there.filter(|_| r.files.iter().all(|f| folder.path(f).is_file()));
        // (what comes with it is picked with it, also when it is kept: one of them may be gone, or never was written. A
        // file that doesn't read is said when it is written)
        let with = k.brings().and_then(|b| list.kinds.iter().find(|x| x.name() == b));
        let mut bring = |names: &[String]| {
            let Some(b) = with else { return };
            let names: BTreeSet<&str> = names.iter().map(String::as_str).collect();
            let hits = list.of(*b).iter().filter(|r| names.contains(r.name.as_str()));
            chosen.extend(hits.map(|r| ((b.name(), r.name.as_str()), (*b, r))));
        };
        if let Some(t) = there {
            bring(&texts(&t["brings"]));
            kept += 1;
            continue;
        }
        // (looked at before the index lists it: the next run would take it for the catalog's)
        if let Some(why) = r.files.iter().find_map(|f| folder.mine(f).err()) {
            missing.push(format!("{key} ({why})"));
            continue;
        }
        let size = r.unread.clone().map_or_else(|| k.size(game, r), Err);
        match size {
            Ok(n) => {
                bytes = bytes.saturating_add(n);
                let brings = if with.is_some() { k.brought(game, r).unwrap_or_default() } else { Vec::new() };
                bring(&brings);
                to_make.push((key, k, r, brings));
            }
            Err(why) => missing.push(format!("{key} ({why})")),
        }
    }
    // (those of one file one after the other: it is read once)
    to_make.sort_by(|a, b| (a.1.name(), &a.2.from).cmp(&(b.1.name(), &b.2.from)));
    if !to_make.is_empty() {
        out.line(format!("{} to write, about {}", to_make.len(), large(bytes)));
        if bytes > ASK && !yes {
            return Err(Error::Failed(format!(
                "about {} is more than {}: pick fewer, or add --yes",
                large(bytes),
                large(ASK)
            )));
        }
    }
    // (listed before any is written, so a run that stops leaves no file the index doesn't know; with no writer yet, each
    // is made again by the next run that picks it)
    if !to_make.is_empty() {
        taken.extend(
            to_make.iter().map(|(key, _, r, _)| (key.clone(), json!({"files": r.files, "writer": Value::Null}))),
        );
        index["taken"] = Value::Object(taken.clone());
        folder.put("index.json", marked(index)?.as_bytes())?;
    }
    let mut size = 0u64;
    for (key, k, r, brings) in to_make {
        let mut to = To { folder, files: &r.files, done: BTreeSet::new(), bytes: 0, lost: None, said: Vec::new() };
        let done = r.files.iter().try_for_each(|f| folder.forget(f)).map_err(|e| e.to_string());
        let done = done.and_then(|()| k.write(game, r, &mut to));
        let left = r.files.iter().find(|f| !to.done.contains(*f)).map(|f| format!("{f} not written"));
        match done.and_then(|()| left.map_or(Ok(()), Err)) {
            Ok(()) => {
                notes.extend(to.said.drain(..).map(|what| format!("{key}: {what}")));
                let writer = if let Some(lost) = to.lost.take() {
                    missing.push(format!("{key} ({lost})"));
                    Value::Null
                } else {
                    json!(k.writer())
                };
                let mut entry = json!({"files": r.files, "writer": writer});
                if !brings.is_empty() {
                    entry["brings"] = json!(brings);
                }
                taken.insert(key, entry);
                made += 1;
                size += to.bytes;
            }
            Err(why) => {
                for f in &to.done {
                    folder.forget(f)?;
                }
                taken.remove(&key);
                missing.push(format!("{key} ({why})"));
            }
        }
    }
    if !picks.is_empty() {
        index["taken"] = Value::Object(taken);
        folder.put("index.json", marked(index)?.as_bytes())?;
        for m in missing.iter().take(SHOWN) {
            out.line(format!("missing: {m}"));
        }
        for n in notes.iter().take(SHOWN) {
            out.line(n.clone());
        }
        if only_listed > 0 {
            out.line(format!("{only_listed} have no file to write: what is known of them is in {LIST_FILE}"));
        }
        out.line(format!(
            "wrote {made} ({}), {kept} there already{} (made of your own game: never commit or ship it)",
            large(size),
            if missing.is_empty() { String::new() } else { format!(", {} missing", missing.len()) }
        ));
    }
    Ok(Taken { made, kept, missing, notes })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::super::tests::{fake_game, fake_mod};
    use super::*;
    use crate::cx::OutputMode;
    use crate::testing::{FakeBuilder, Scratch};

    /// A made-up kind: `plain` and `two/files` are written, `broken` fails half-way, `closed` is known not to read,
    /// `huge` says it is larger than what is written without being asked.
    struct Shells;

    impl Kind for Shells {
        fn name(&self) -> &'static str {
            "shell"
        }
        fn folders(&self) -> &'static [(&'static str, &'static str)] {
            &[("game/textures", ".png")]
        }
        fn writer(&self) -> u32 {
            3
        }
        fn owns(&self, row: &Row) -> bool {
            let of = |ends: &[&str]| ends.iter().map(|e| file("game/textures", &row.name, e)).collect::<Vec<_>>();
            row.files == of(&[".png"]) || row.files == of(&["_a.png", "_b.png"])
        }
        fn list(&self, _: &mut Game<'_>) -> Result<Vec<Row>> {
            let row = |name: &str, ends: &[&str]| Row {
                name: name.to_owned(),
                from: "Shell/All.bin".to_owned(),
                used: vec![format!("Beach_{name}")],
                files: ends.iter().map(|e| file("game/textures", name, e)).collect(),
                ..Row::default()
            };
            let closed = Row { unread: Some("a kind of file not read".to_owned()), ..row("closed", &[".png"]) };
            let two = &["_a.png", "_b.png"];
            Ok(vec![row("two/files", two), row("plain", &[".png"]), row("broken", two), closed, row("huge", &[".png"])])
        }
        fn size(&self, _: &mut Game<'_>, row: &Row) -> std::result::Result<u64, String> {
            Ok(if row.name == "huge" { ASK + 1 } else { 10 })
        }
        fn write(&self, _: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> std::result::Result<(), String> {
            assert!(to.put("game/textures/other.png", b"x").is_err(), "a file that is not the row's");
            assert!(to.put(&row.files[0], b"one").is_err(), "a picture without the mark");
            let index = std::fs::read(to.folder.path("index.json")).expect("the index");
            let index: Value = serde_json::from_slice(&index).expect("JSON");
            let listed = &index["taken"][format!("shell:{}", row.name)];
            assert_eq!(
                (&listed["files"], &listed["writer"]),
                (&json!(row.files), &Value::Null),
                "listed before it is written"
            );
            to.put(&row.files[0], b"one longshot_catalog")?;
            if row.name == "broken" {
                return Err("its second half is missing".to_owned());
            }
            row.files.iter().skip(1).try_for_each(|f| to.put(f, b"more longshot_catalog"))
        }
    }

    /// A run over the made-up kind: how it ended, and the index after it.
    fn shells(v: &Scratch, args: &[&str]) -> (Result<()>, Value) {
        let game = super::super::super::data::open_game_at(&v.path().join("game")).expect("the made-up game");
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let a = Args::parse("catalog", &args, &["--list", "--yes"], &["--kinds", "--find", "--take"]).expect("args");
        let reader = Reader::new(game.romfs.as_ref()).expect("its files");
        let mut open = Game::new(reader, None);
        let target = v.path().join("out");
        let mut out = Out::to(OutputMode::Text, Box::new(std::io::sink()));
        let r = run(&[&Shells], &a, None, ("me/m", "stamp"), &mut open, &target, &mut out);
        let index = std::fs::read(target.join("index.json")).unwrap_or_default();
        (r, serde_json::from_slice(&index).unwrap_or_default())
    }

    #[test]
    fn a_star_stands_for_any_run_of_characters() {
        for (pattern, name, is) in [
            ("Pot", "Pot", true),
            ("Pot", "Pot_A", false),
            ("Pot*", "Pot", true),
            ("*_Alb", "Pot_Alb", true),
            ("P*_A*b", "Pot_Alb", true),
            ("P*_A*b", "Pot_Alc", false),
            ("*", "", true),
            ("ab*ba", "aba", false),
        ] {
            assert_eq!(matches(pattern, name), is, "{pattern} {name}");
        }
    }

    #[test]
    fn a_row_keeps_every_place_it_is_used_in() {
        let used: Vec<String> = (0..40).map(|i| format!("Obj_Fake_{i}")).collect();
        let row = Row { name: "Fake".to_owned(), used: used.clone(), ..Row::default() };
        let back = Row::of(&row.json("model")).expect("a row").1;
        assert_eq!(back.used, used, "the list read again finds what the first run did");
        assert!(back.holds("model", &["obj_fake_39".to_owned()]));
    }

    #[test]
    fn two_names_never_share_a_file() {
        assert_eq!(file("game/sounds", "Se_Door-1.b", ".wav"), "game/sounds/Se_Door-1.b.wav");
        let odd = ["a/b", "a_b", "a:b", "../b", ".b", ""].map(|n| file("game/sounds", n, ".wav"));
        assert_eq!(odd.iter().collect::<BTreeSet<_>>().len(), odd.len(), "{odd:?}");
        assert!(odd.iter().all(|f| f.matches('/').count() == 2 && !f.contains("/.")), "{odd:?}");
    }

    #[test]
    fn a_picked_entry_is_written_once_and_a_broken_one_leaves_nothing() {
        let v = Scratch::new("catalog-shells");
        fake_game(&v, "game", &[]);
        let out = v.path().join("out/game/textures");
        let (r, index) = shells(&v, &["--take", "shell:plain,shell:t*,shell:broken,shell:closed"]);
        assert!(r.is_ok(), "{r:?}");
        let taken = index["taken"].as_object().expect("what was taken");
        let names: BTreeSet<&str> = taken.keys().map(String::as_str).collect();
        assert_eq!(names, BTreeSet::from(["shell:plain", "shell:two/files"]));
        let two = taken["shell:two/files"]["files"].as_array().expect("its files");
        assert!(two.iter().all(|f| v.path().join("out").join(f.as_str().expect("a path")).is_file()), "{two:?}");
        assert!(!out.join("broken_a.png").exists() && !out.join("closed.png").exists());

        // (kept: the file stays as it is; one that is gone is made again)
        std::fs::write(out.join("plain.png"), b"mine").expect("a change");
        assert!(shells(&v, &["--take", "shell:plain"]).0.is_ok());
        assert_eq!(std::fs::read(out.join("plain.png")).expect("it"), b"mine");
        std::fs::remove_file(out.join("plain.png")).expect("removed");
        assert!(shells(&v, &["--take", "shell:plain"]).0.is_ok());
        assert_eq!(std::fs::read(out.join("plain.png")).expect("it"), b"one longshot_catalog");
    }

    #[test]
    fn a_list_that_names_another_s_files_is_read_from_the_game_again() {
        let v = Scratch::new("catalog-shells-list");
        fake_game(&v, "game", &[]);
        assert!(shells(&v, &["--list"]).0.is_ok());
        let list = v.path().join("out").join(LIST_FILE);
        let good = std::fs::read_to_string(&list).expect("the list");
        std::fs::write(v.path().join("mine.txt"), b"mine").expect("a file beside it");
        for other in ["[\"index.json\"]", "[\"../mine.txt\"]", "[\"game/textures/huge.png\"]", "[]"] {
            let bad = good.replace("[\"game/textures/plain.png\"]", other);
            assert_ne!(bad, good);
            std::fs::write(&list, bad).expect("written");
            let (r, index) = shells(&v, &["--take", "shell:plain"]);
            assert!(r.is_ok(), "{other}: {r:?}");
            assert_eq!(index["taken"]["shell:plain"]["files"], json!(["game/textures/plain.png"]), "{other}");
            assert_eq!(std::fs::read_to_string(&list).expect("the list"), good, "{other}: made again");
            assert_eq!(std::fs::read(v.path().join("mine.txt")).expect("it"), b"mine");
        }
        // (a list an older version left lacks the rows only this one makes)
        let old = good.replace(&format!("\"list\":{LIST}"), &format!("\"list\":{}", LIST - 1));
        let old: String = old.lines().filter(|l| !l.contains("\"plain\"")).map(|l| format!("{l}\n")).collect();
        assert!(old.lines().count() < good.lines().count() && !old.contains(&format!("\"list\":{LIST}")));
        std::fs::write(&list, old).expect("written");
        assert!(shells(&v, &["--take", "shell:plain"]).0.is_ok());
        assert_eq!(std::fs::read_to_string(&list).expect("the list"), good, "an older version's: made again");
        // (a kind that writes one file an entry: that one alone is an entry's own)
        let row = |files: &[&str]| Row {
            name: "Pot".to_owned(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            ..Row::default()
        };
        let own = "game/textures/Pot.png";
        for (files, is) in [
            (&[own][..], true),
            (&[], false),
            (&[own, own], false),
            (&["game/textures/Pot_B.png"], false),
            (&["game/model-files/Pot.png"], false),
        ] {
            assert_eq!(super::super::texture::Textures.owns(&row(files)), is, "{files:?}");
        }
    }

    #[test]
    fn what_is_too_large_or_unknown_is_refused_before_anything_is_written() {
        let v = Scratch::new("catalog-large-take");
        fake_game(&v, "game", &[]);
        for (args, why) in [
            (&["--take", "shell:*"][..], "add --yes"),
            (&["--take", "shell:none*"], "the game has none of that name"),
            (&["--take", "sound:x"], "no kind \"sound\""),
            (&["--take", "plain"], "a kind, a colon and a name"),
            (&["--list", "--kinds", "stone"], "no kind \"stone\""),
            (&["--kinds", "shell"], "--kinds goes with --list or --find"),
        ] {
            let r = shells(&v, args).0.map_err(|e| e.to_string());
            assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{args:?}: {r:?}");
            assert!(!v.path().join("out/game/textures/plain.png").exists(), "{args:?}");
        }
        assert!(shells(&v, &["--take", "shell:*", "--yes"]).0.is_ok());
        assert!(v.path().join("out/game/textures/huge.png").is_file());
    }

    #[test]
    fn the_list_holds_every_entry_and_a_mod_s_own_run_keeps_what_was_taken() {
        let v = Scratch::new("catalog-list");
        fake_game(&v, "game", &["Obj_Fake_Pot", "Obj_Fake_Jar"]);
        let m = fake_mod(&v);
        let mut b = FakeBuilder::new("catalog-list");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let out_dir = out.to_string_lossy().into_owned();
        let run = |args: &[&str]| b.run(&[&["catalog", &*m, "--out", &*out_dir][..], args].concat());

        let (r, text) = run(&["--list", "--find", "pot TEXTURE"]);
        assert!(r.is_ok() && text.contains("texture:Obj_Fake_Pot_Alb") && !text.contains("Jar"), "{text}");
        let list = std::fs::read_to_string(out.join(LIST_FILE)).expect("the list");
        let lines: Vec<Value> = list.lines().map(|l| serde_json::from_str(l).expect("a line")).collect();
        assert!(gamedata::is_game_data(&out.join(LIST_FILE)) && list.starts_with("{\"notice\":"));
        assert_eq!(
            lines[0]["kinds"],
            json!(["effect", "map", "material", "model", "motion", "shader", "sound", "texture"])
        );
        let lines: Vec<Value> = lines.into_iter().filter(|l| l["kind"].is_null() || l["kind"] == "texture").collect();
        assert_eq!(lines[1]["name"], "Obj_Fake_Jar_Alb");
        assert_eq!(lines[2]["files"], json!(["game/textures/Obj_Fake_Pot_Alb.png"]));
        assert_eq!(Row::of(&lines[2]).map(|(k, r)| r.json(&k)).as_ref(), Some(&lines[2]), "a row reads back whole");
        assert!(!out.join("game/textures/Obj_Fake_Pot_Alb.png").exists(), "a list writes no picture");
        let (_, text) = run(&["--find", "alb", "--take", "texture:*Pot*,texture:*Jar*"]);
        assert_eq!(text.matches("texture:Obj_Fake_Pot_Alb\n").count(), 1, "two picks of a kind search it once: {text}");

        // (the made-up picture is none: said, with its reason, and nothing written)
        let (r, text) = run(&["--take", "texture:*Pot*"]);
        assert!(r.is_ok() && text.contains("texture:Obj_Fake_Pot_Alb (no picture in it)"), "{text}");
        assert!(run(&["--take", "texture:*", "--maps", "X"]).0.is_err(), "two runs in one");

        // (an entry taken before stays in the index after a run of the mod's own names)
        let mut index: Value =
            serde_json::from_slice(&std::fs::read(out.join("index.json")).expect("it")).expect("JSON");
        index["taken"] = json!({"texture:Kept": {"files": ["game/textures/Kept.png"], "writer": 1}});
        std::fs::write(out.join("index.json"), marked(&index).expect("text")).expect("written");
        std::fs::write(out.join("game/textures/Kept.png"), b"kept").expect("written");
        assert!(run(&["--actors", "Obj_Fake_Pot"]).0.is_ok());
        let after: Value = serde_json::from_slice(&std::fs::read(out.join("index.json")).expect("it")).expect("JSON");
        assert_eq!(after["taken"], index["taken"]);
        assert!(out.join("game/textures/Kept.png").is_file());
    }
}
