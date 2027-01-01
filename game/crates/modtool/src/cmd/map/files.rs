//! A map's JSON and the files beside it, and whose each part is: an export replaces and takes away only what an export
//! before made and nobody changed. Everything else, in the JSON as in the folder, is the author's.

use content::binpatch::sha256;
use content::json::{self, Json};
use content::plan::whole;

use super::glb::text;
use super::make::{Files, LISTS};
use crate::cmd::blender::scene::Props;
use crate::error::{Error, Result};

/// In every JSON this writes, as `made.by`.
pub(super) const MADE_BY: &str = "Longshot.exe mod map";
/// Bytes of a map's JSON and values in one of its lists, at most.
const MOST: usize = 1 << 30;
/// What a map's file begins with.
const FIRST: [&str; 3] = ["id", "like", "name"];

/// A file of the mod's by its path: its bytes, or `None` where there is none.
pub(super) type Read<'r> = &'r dyn Fn(&str) -> Option<Vec<u8>>;

/// The JSON that is where the map's is to be written, when it is a map's: an export's, or one its author wrote (it has an
/// `id` or a `like`). Else it is something else, and stays.
pub(super) fn earlier(data: &[u8], file: &str) -> Result<Json> {
    let old = json::parse_sized(data, MOST, MOST).ok();
    let is_map = |d: &Json| is_made(d) || d.get("id").is_some() || d.get("like").is_some();
    old.filter(is_map).ok_or_else(|| {
        Error::Failed(format!(
            "{file} is there and no map (or no JSON): it is not replaced. Move it away, or give the .blend another name"
        ))
    })
}

/// The JSON of a map an export wrote in; `None` for any other file.
pub(crate) fn made_by_us(text: &[u8]) -> Option<Json> {
    let named = text.windows(MADE_BY.len()).any(|w| w == MADE_BY.as_bytes());
    named.then(|| json::parse_sized(text, MOST, MOST).ok()).flatten().filter(is_made)
}

/// Whether an export of this command wrote in it.
fn is_made(doc: &Json) -> bool {
    doc.get("made").and_then(|m| m.get("by")).and_then(Json::as_str) == Some(MADE_BY)
}

/// What a file's bytes are known again by.
pub(super) fn digest(data: &[u8]) -> String {
    sha256(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// What a value is known again by, however its text is laid out.
fn mark(value: &Json) -> String {
    fn sorted(v: &Json) -> Json {
        match v {
            Json::Array(v) => Json::Array(v.iter().map(sorted).collect()),
            Json::Object(v) => {
                let mut v: Props = v.iter().map(|(k, v)| (k.clone(), sorted(v))).collect();
                v.sort_by(|a, b| a.0.cmp(&b.0));
                Json::Object(v)
            }
            v => v.clone(),
        }
    }
    digest(sorted(value).to_text().as_bytes())[..16].to_owned()
}

fn members(v: Option<&Json>) -> &[(String, Json)] {
    v.and_then(Json::as_object).unwrap_or_default()
}

// ---- the JSON: what Blender has of it, and what its author wrote

/// The .blend of an export.
pub(super) struct Source {
    /// Its path from the JSON's folder, or its name alone when it is not in the mod.
    pub(super) name: String,
    /// What its bytes are known again by, when it is in the mod.
    pub(super) hash: Option<String>,
}

/// What the exports before made of this .blend: its record in the JSON (`made.sources`).
pub(super) fn record<'d>(doc: Option<&'d Json>, name: &str) -> Option<&'d Json> {
    let sources = members(doc.and_then(|d| d.get("made")).and_then(|m| m.get("sources")));
    let last = |p: &str| p.rsplit('/').next().unwrap_or_default().to_owned();
    sources.iter().find(|(k, _)| k == name).or(sources.iter().find(|(k, _)| last(k) == last(name))).map(|(_, r)| r)
}

/// The JSON to write, and what is worth saying: `new` ([`super::make`]'s) in the one that is there. Only what an export
/// made, as it made it, is replaced or taken away: what the author wrote or changed stays, whatever Blender has.
pub(super) fn merged(new: &Json, old: Option<&Json>, source: &Source, files: &Files) -> (Json, Vec<String>) {
    let before = members(record(old, &source.name).and_then(|r| r.get("entries")));
    let mut pick = Pick { before, entries: Props::new(), notes: Vec::new() };
    // (a map that says what it is like needs no code, and so an id: the file's own name, where nobody gave one)
    let has = |key: &str| new.get(key).is_some() || old.is_some_and(|d| d.get(key).is_some());
    let named = before.iter().any(|(k, _)| k == "id") || !has("id");
    let id = (has("like") && new.get("id").is_none() && named).then(|| text(id_of(&source.name)));
    let schema = old.and_then(|d| d.get("$schema")).cloned().unwrap_or_else(|| text(whole::SCHEMA_URL));
    let mut doc: Props = vec![("$schema".to_owned(), schema)];
    let mut keys: Vec<&str> = FIRST.to_vec();
    for (k, _) in members(old).iter().chain(members(Some(new))) {
        if !keys.contains(&&**k) && !LISTS.contains(&&**k) && !["$schema", "made"].contains(&&**k) {
            keys.push(k);
        }
    }
    for key in keys {
        let ours = new.get(key).or(id.as_ref().filter(|_| key == "id"));
        let value = pick.one(key, &format!("\"{key}\""), old.and_then(|d| d.get(key)), ours);
        doc.extend(value.map(|v| (key.to_owned(), v)));
    }
    for list in LISTS {
        let of = |d: Option<&Json>| d.and_then(|d| d.get(list)).and_then(Json::as_array).unwrap_or_default().to_vec();
        let id = |e: &Json| e.get("id").and_then(Json::as_str).map(str::to_owned);
        let mut theirs = of(old);
        let mut all = Vec::new();
        for ours in of(Some(new)) {
            let id = id(&ours).unwrap_or_default();
            let there = theirs.iter().position(|e| e.get("id").and_then(Json::as_str) == Some(&*id));
            let there = there.map(|i| theirs.remove(i));
            all.extend(pick.one(&format!("{list}/{id}"), &format!("{list} {id}"), there.as_ref(), Some(&ours)));
        }
        for e in theirs {
            match id(&e) {
                Some(id) => all.extend(pick.one(&format!("{list}/{id}"), &format!("{list} {id}"), Some(&e), None)),
                None => all.push(e),
            }
        }
        doc.push((list.to_owned(), Json::Array(all)));
    }
    let Pick { entries, mut notes, .. } = pick;
    let files = files.iter().map(|(p, data)| (p.clone(), text(digest(data)))).collect();
    let mut mine: Props = source.hash.iter().map(|h| ("sha256".to_owned(), text(h))).collect();
    mine.extend([("files".to_owned(), Json::Object(files)), ("entries".to_owned(), Json::Object(entries))]);
    let doc = Json::Object(doc);
    worth_saying(&doc, &mut notes);

    // (the other .blend files' records, and what other tools keep here, stay)
    let made_before = old.and_then(|d| d.get("made"));
    let same = record(old, &source.name);
    let others = members(made_before.and_then(|m| m.get("sources"))).iter();
    let mut sources: Props = others.filter(|(_, r)| !same.is_some_and(|s| std::ptr::eq(s, r))).cloned().collect();
    sources.push((source.name.clone(), Json::Object(mine)));
    let mut made = vec![("by".to_owned(), text(MADE_BY)), ("sources".to_owned(), Json::Object(sources))];
    made.extend(members(made_before).iter().filter(|(k, _)| k != "by" && k != "sources").cloned());
    let Json::Object(mut doc) = doc else { return (Json::Null, notes) };
    doc.push(("made".to_owned(), Json::Object(made)));
    (Json::Object(doc), notes)
}

/// A map's id of its .blend's path: its name's letters and digits, with a capital.
pub(super) fn id_of(blend: &str) -> String {
    let name = blend.rsplit('/').next().unwrap_or_default();
    let name = name.rsplit_once('.').map_or(name, |(n, _)| n);
    let plain = name.chars().filter(char::is_ascii_alphanumeric).skip_while(char::is_ascii_digit).take(24);
    let id: String = plain.enumerate().map(|(i, c)| if i == 0 { c.to_ascii_uppercase() } else { c }).collect();
    if id.is_empty() { "Map".into() } else { id }
}

/// The choice between the file's and Blender's.
struct Pick<'b> {
    before: &'b [(String, Json)],
    entries: Props,
    notes: Vec<String>,
}

impl Pick<'_> {
    /// Which of the two goes in the file (`None`: it is in neither, or taken out): `called`, for what is said of it.
    fn one(&mut self, key: &str, called: &str, theirs: Option<&Json>, ours: Option<&Json>) -> Option<Json> {
        let was = self.before.iter().find(|(k, _)| k == key).and_then(|(_, m)| m.as_str());
        let now = ours.map(mark);
        self.entries.extend(now.iter().map(|m| (key.to_owned(), text(m))));
        let Some(theirs) = theirs else {
            if was.is_some() && ours.is_some() {
                self.notes.push(format!(
                    "{called} was taken out of the file, and is Blender's again: to leave it out, hide or delete it in Blender"
                ));
            }
            return ours.cloned();
        };
        let there = mark(theirs);
        if was == Some(&*there) {
            return ours.cloned();
        }
        match (now.as_deref(), was) {
            (Some(now), was) if Some(now) != was && now != there => self.notes.push(format!(
                "{called} is as you wrote it in the file, not as it is in Blender now: to take Blender's, delete it from \
                 the file and export again"
            )),
            (None, Some(_)) => {
                self.notes.push(format!("{called} is no more in Blender, and stays: you changed it in the file"));
            }
            _ => {}
        }
        Some(theirs.clone())
    }
}

/// What a map's file may lack and does not say by itself in the game.
fn worth_saying(doc: &Json, notes: &mut Vec<String>) {
    let list = |key: &str| doc.get(key).and_then(Json::as_array).unwrap_or_default();
    let member = |e: &Json, key: &str| e.get(key).and_then(Json::as_str).unwrap_or_default().to_owned();
    let here: Vec<String> = list("entrances").iter().map(|e| member(e, "id")).collect();
    for e in list("exits") {
        let to = member(e, "to");
        // (another mod's has its name before the `:`)
        let name = to.strip_prefix(':').unwrap_or(&to);
        if !name.contains(':') && !here.iter().any(|i| i == name) {
            notes.push(format!(
                "exit {}: {name} is no entrance of this file: write it in \"entrances\" (with the \"map\" it is in, when it is \
                 not in this one), or in another of the mod's maps",
                member(e, "id")
            ));
        }
    }
    if doc.get("like").is_none() {
        notes.push(
            "the map says no \"like\", what it starts from (outside, inside, nothing, or one of the game's maps): pick its \
             Base in the Map panel (`mod catalog --open`), or give the scene a property like, and the map needs no code"
                .into(),
        );
    }
}

/// The JSON as it is written: a definition a line, and in `made` a file or an entry a line.
pub(super) fn written(doc: &Json) -> String {
    format!("{}\n", laid_out(doc, 0, 0))
}

/// A value, its members or entries a line each down to where they are whole definitions.
fn laid_out(v: &Json, depth: usize, made: usize) -> String {
    let (open, lines, close) = match v {
        Json::Array(v) if depth == 1 && made == 0 && !v.is_empty() => {
            ('[', v.iter().map(line).collect::<Vec<_>>(), ']')
        }
        Json::Object(v) if !v.is_empty() && (depth == 0 || made > 0) => {
            let member = |(k, v): &(String, Json)| {
                let made = if made > 0 { made + 1 } else { usize::from(depth == 0 && k == "made") };
                format!("{}: {}", text(k.as_str()), laid_out(v, depth + 1, made))
            };
            ('{', v.iter().map(member).collect(), '}')
        }
        v => return line(v),
    };
    let (outer, inner) = ("  ".repeat(depth), "  ".repeat(depth + 1));
    format!("{open}\n{inner}{}\n{outer}{close}", lines.join(&format!(",\n{inner}")))
}

/// A value on a line, with a space after each comma and colon.
fn line(v: &Json) -> String {
    match v {
        Json::Array(list) => format!("[{}]", list.iter().map(line).collect::<Vec<_>>().join(", ")),
        Json::Object(members) => {
            let member = |(k, v): &(String, Json)| format!("{}: {}", text(k.as_str()), line(v));
            format!("{{{}}}", members.iter().map(member).collect::<Vec<_>>().join(", "))
        }
        v => v.to_text(),
    }
}

// ---- the files beside it

/// The files an export's record says it wrote, each with its digest.
fn files_of(record: Option<&Json>) -> &[(String, Json)] {
    members(record.and_then(|r| r.get("files")))
}

/// Whether the file at `path` is as the export before (`old`, its [`record`]) wrote it: a name alone says nothing, as the author may
/// have a picture of that name, or have changed the file since.
fn is_ours(path: &str, old: Option<&Json>, read: Read) -> bool {
    let known = files_of(old).iter().rev().find(|(p, _)| p.to_lowercase() == path.to_lowercase());
    known.is_some_and(|(_, d)| read(path).is_some_and(|data| d.as_str() == Some(&*digest(&data))))
}

/// The files of `files` that would take the place of one the export before did not write: the author's.
pub(super) fn in_the_way(files: &Files, old: Option<&Json>, read: Read) -> Vec<String> {
    let taken = |(p, data): &(&String, &Vec<u8>)| read(p).is_some_and(|d| d != **data) && !is_ours(p, old, read);
    files.iter().filter(taken).map(|(p, _)| p.clone()).collect()
}

/// The files of `files` that are there already with the very same bytes, and not by the export before: the author's
/// too. They serve as they are; none is written, nor said to be this export's, so that no later one replaces or removes
/// it.
pub(super) fn theirs_alike(files: &Files, old: Option<&Json>, read: Read) -> Vec<String> {
    let alike = |(p, data): &(&String, &Vec<u8>)| read(p).as_ref() == Some(*data) && !is_ours(p, old, read);
    files.iter().filter(alike).map(|(p, _)| p.clone()).collect()
}

/// The files of the export before that this one has no more and the JSON (`doc`) does not name: those it wrote and nobody
/// changed, right in `folder`. (What the old JSON says is only text: it may hold any path. A picture the author keeps there is never one.)
pub(super) fn left_over(old: Option<&Json>, doc: &Json, files: &Files, folder: &str, read: Read) -> Vec<String> {
    let mut now: Vec<String> = files.keys().map(|p| p.to_lowercase()).collect();
    paths(doc, folder, &mut |p| now.push(p.to_lowercase()));
    let gone = |p: &String| !now.contains(&p.to_lowercase()) && is_ours(p, old, read);
    let mut out: Vec<String> = of_before(old, folder).into_iter().filter(gone).collect();
    out.sort();
    out
}

/// The files of `folder` the export before says it wrote, of a name only an export gives: those [`left_over`] may take away.
pub(super) fn of_before(old: Option<&Json>, folder: &str) -> Vec<String> {
    files_of(old).iter().map(|(p, _)| p.clone()).filter(|p| is_an_exports(p, folder)).collect()
}

/// Whether `path` has a name only an export gives: a ground, a part of the look, a picture of one colour (an `x` before
/// it when another file had the name).
fn is_an_exports(path: &str, folder: &str) -> bool {
    let Some(name) = path.strip_prefix(folder).and_then(|p| p.strip_prefix('/')) else { return false };
    let name = name.trim_start_matches('x');
    let between = |start: &str, end: &str, of: fn(char) -> bool| {
        let middle = name.strip_prefix(start).and_then(|n| n.strip_suffix(end));
        middle.is_some_and(|m| !m.is_empty() && m.chars().all(of))
    };
    matches!(name, "ground.glb" | "navmesh.glb")
        || between("look-", ".glb", |c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || between("flat-", ".png", |c| c.is_ascii_digit() || c.is_ascii_lowercase() || c == '-')
}

/// The files in `folder` a map's JSON names, each given to `put`.
pub(super) fn paths(value: &Json, folder: &str, put: &mut dyn FnMut(&str)) {
    match value {
        Json::Object(v) => v.iter().for_each(|(_, v)| paths(v, folder, put)),
        Json::Array(v) => v.iter().for_each(|v| paths(v, folder, put)),
        Json::String(s) if s.strip_prefix(folder).is_some_and(|s| s.starts_with('/')) => put(s),
        _ => {}
    }
}

/// The .blend files a map's JSON was made from that are others now: each one's path in the mod. `path` is the JSON's.
/// One that is not there is not missed: a mod need not ship it.
pub(crate) fn changed_since(path: &str, doc: &Json, read: Read) -> Vec<String> {
    let sources = members(doc.get("made").and_then(|m| m.get("sources")));
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    let changed = |(name, record): &(String, Json)| {
        let hash = record.get("sha256").and_then(Json::as_str)?;
        let blend = in_mod(folder, name)?;
        read(&blend).is_some_and(|data| digest(&data) != hash).then_some(blend)
    };
    sources.iter().filter_map(changed).collect()
}

/// A path from `folder` of a mod as one from the mod's own folder; `None` for one that leaves it.
fn in_mod(folder: &str, path: &str) -> Option<String> {
    let mut out: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            ".." => drop(out.pop()?),
            "" | "." => return None,
            part if part.contains(['\\', ':']) => return None,
            part => out.push(part),
        }
    }
    Some(out.join("/"))
}

/// `path` of a mod as one from `folder` of it: what [`in_mod`] reads.
pub(super) fn from_folder(folder: &str, path: &str) -> String {
    let (from, to): (Vec<&str>, Vec<&str>) =
        (folder.split('/').filter(|p| !p.is_empty()).collect(), path.split('/').collect());
    let same = from.iter().zip(&to[..to.len() - 1]).take_while(|(a, b)| a == b).count();
    let mut out = vec![".."; from.len() - same];
    out.extend(&to[same..]);
    out.join("/")
}
