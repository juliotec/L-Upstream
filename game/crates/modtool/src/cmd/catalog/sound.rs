//! The game's sounds, voices and music (`Sound/`, `Voice/`), each as a file to listen to: a WAV, or an Ogg Opus for one
//! the game keeps as Opus.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use content::assets::sound_read::{self, Codec, Info};
use content::plan::game_name_ok;
use content::xlink::LinkSet;
use serde_json::{Value, json};

use super::kind::{Game, Kind, Row, To, file};

/// The sounds.
pub(crate) struct Sounds;

/// Where they go, each folder with what its files end in: a catalog's folder has one ending.
const FOLDERS: [(&str, &str); 2] = [("game/sounds", ".wav"), ("game/sounds-ogg", ".ogg")];

/// The place of the sound `name`, a file that ends in `end`.
fn place(name: &str, end: &str) -> String {
    let folder = FOLDERS.iter().find(|(_, e)| *e == end).unwrap_or(&FOLDERS[0]).0;
    file(folder, name, end)
}

/// Sounds of the archives, each by its name: its archive and its header.
type Archived = HashMap<String, (String, Info)>;

/// Who plays a sound, by the sound links.
#[derive(Default)]
struct Played {
    /// The actors whose sound set has it.
    by: BTreeSet<String>,
    /// An actor and its key a mod can play it by: not Link, whose sounds are the game's to play.
    call: Option<(String, String)>,
    /// It is in a group of voices.
    voice: bool,
}

/// What each sound is played by: `actors` the actors of each set, by its name's hash.
fn played(sets: &[LinkSet<'_>], actors: &HashMap<u32, Vec<String>>) -> HashMap<String, Played> {
    let mut all: HashMap<String, Played> = HashMap::new();
    for set in sets {
        let by = actors.get(&set.hash).map(Vec::as_slice).unwrap_or_default();
        for c in &set.calls {
            let Some(asset) = c.asset else { continue };
            let p = all.entry(asset.to_owned()).or_default();
            p.voice |= c.group.is_some_and(|g| g.ends_with("Voice"));
            p.by.extend(by.iter().cloned());
            if c.top && p.call.is_none() {
                p.call = by.iter().find(|a| !a.starts_with("Player")).map(|a| (a.clone(), c.key.to_owned()));
            }
        }
    }
    all
}

/// The actors of each sound set, by its name's hash (each actor's SLink component names its set), and whether every
/// actor's file read.
fn actors(game: &mut Game<'_>) -> (HashMap<u32, Vec<String>>, bool) {
    let mut all: HashMap<u32, Vec<String>> = HashMap::new();
    let mut whole = true;
    for rel in game.reader.under("Pack/Actor") {
        let Some(actor) = rel.strip_prefix("Pack/Actor/").and_then(|r| r.strip_suffix(".pack.zs")) else { continue };
        let Ok(pack) = game.reader.read(&rel) else {
            whole = false;
            continue;
        };
        let Ok((doc, _)) = content::pack::component(&pack, actor, "SLink") else { continue };
        let set = doc.root.as_ref().and_then(|r| r.get("UserName")).and_then(content::byml::Node::text);
        if let Some(set) = set.filter(|s| !s.is_empty()) {
            all.entry(content::xlink::set_hash(set)).or_default().push(actor.to_owned());
        }
    }
    (all, whole)
}

/// The row of the sound `name` of the file `from`: `info` what its header says, when that was read; `linked` whether the
/// game's sound links were, so that one nothing plays is known to be so.
fn row(name: &str, from: &str, info: Option<&Info>, p: Option<&Played>, linked: bool) -> Row {
    let stream = from.ends_with(".bwav");
    let end = match info {
        Some(i) => i.end(),
        None if from.starts_with("Voice/") => ".ogg",
        None => ".wav",
    };
    let voice = from.starts_with("Voice/") || p.is_some_and(|p| p.voice);
    let mut r = Row { name: name.to_owned(), from: from.to_owned(), files: vec![place(name, end)], ..Row::default() };
    let sort = if name.starts_with("BGM_") {
        "music"
    } else if voice {
        "voice"
    } else {
        "effect"
    };
    r.about.insert("sort".into(), json!(sort));
    if let Some(i) = info {
        r.about.insert("seconds".into(), json!((i.seconds() * 100.0).round() / 100.0));
        r.about.insert("channels".into(), json!(i.channels));
        r.about.insert("rate".into(), json!(i.rate));
        if i.looped.is_some() {
            r.about.insert("loops".into(), json!(true));
        }
    }
    r.used = p.map(|p| p.by.iter().cloned().collect()).unwrap_or_default();
    if voice && r.used.is_empty() {
        r.about.insert("speaker".into(), json!("not known"));
    }
    if let Some((actor, key)) = p.and_then(|p| p.call.as_ref()) {
        // (the actor is not in every scene: with none there, nothing is played)
        r.how = format!(
            "const [near] = list({{ type: {}, limit: 1 }}); if (near) playSound(near.actor, {});",
            json!(actor),
            json!(key)
        );
        return r;
    }
    let play = if linked { "no call plays it by name" } else { "not known: the game's sound links don't all read" };
    r.about.insert("play".into(), json!(play));
    // (content.sound's own rule: a stream of Sound/, one or two channels of ADPCM)
    let replaced = info.is_some_and(|i| i.codec == Codec::Adpcm && i.channels <= 2);
    if stream && from.starts_with("Sound/Resource/Stream/") && replaced && game_name_ok(name) {
        r.how = format!("sound({{ replace: {}, file: \"my-sound.ogg\" }})", json!(name));
    }
    r
}

/// The mark its file carries: what tells `mod check` it is the game's.
fn mark(row: &Row) -> String {
    format!("{}={}", crate::gamedata::ASSET, row.name)
}

/// The sound of a row as the game keeps it.
fn bytes(game: &mut Game<'_>, row: &Row) -> Result<Vec<u8>, String> {
    let b = game.file(&row.from)?;
    if row.from.ends_with(".bwav") {
        return Ok(b.to_vec());
    }
    let all = content::bars::assets(&b)?;
    let whole = |s: &&[u8]| sound_read::info(s).is_ok_and(|i| !i.prefetch);
    let found = all.iter().filter(|a| a.name == row.name).filter_map(|a| a.sound).find(whole);
    found.map(<[u8]>::to_vec).ok_or_else(|| "not in its archive".to_owned())
}

impl Kind for Sounds {
    fn name(&self) -> &'static str {
        "sound"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &FOLDERS
    }

    fn writer(&self) -> u32 {
        1
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let mut files = game.reader.under("Sound");
        files.extend(game.reader.under("Voice"));
        // (a streamed sound's beginning is in an archive, with the whole one's header: what it is, without reading it)
        let (mut begun, mut short) = (Archived::new(), Archived::new());
        // (what doesn't read, by its name: the archive it is in, and why)
        let mut torn: BTreeMap<String, (String, String)> = BTreeMap::new();
        for rel in files.iter().filter(|f| f.ends_with(".bars.zs")) {
            let read = game.reader.read(rel).map_err(|e| format!("not read: {e}"));
            let all = read.as_ref().map_err(Clone::clone).and_then(|b| content::bars::assets(b));
            let all = match all {
                Ok(all) => all,
                Err(why) => {
                    torn.insert(rel.clone(), (rel.clone(), why));
                    continue;
                }
            };
            for (k, a) in all.into_iter().enumerate() {
                let name = if a.name.is_empty() { format!("{rel}#{k}") } else { a.name.clone() };
                match a.sound.ok_or("its archive has no sound for it".to_owned()).and_then(sound_read::info) {
                    Ok(_) if a.name.is_empty() => {
                        torn.insert(name, (rel.clone(), "a sound with no name".to_owned()));
                    }
                    Ok(i) => {
                        let all = if i.prefetch { &mut begun } else { &mut short };
                        all.entry(name).or_insert_with(|| (rel.clone(), i));
                    }
                    Err(why) => {
                        torn.entry(name).or_insert_with(|| (rel.clone(), why));
                    }
                }
            }
        }
        let links = game.reader.under("SLink2").into_iter().rfind(|f| f.ends_with(".bslnk.zs"));
        let links = links.and_then(|f| game.reader.read(&f).ok()).unwrap_or_default();
        let sets = content::xlink::sets(&links);
        let (by, whole) = if sets.is_ok() { actors(game) } else { Default::default() };
        let linked = whole && sets.is_ok();
        let played = played(&sets.unwrap_or_default(), &by);

        let mut rows = Vec::new();
        for rel in &files {
            let Some(name) = rel.rsplit('/').next().and_then(|f| f.strip_suffix(".bwav")) else { continue };
            short.remove(name);
            torn.remove(name);
            // (one with no beginning in an archive says what it is itself: read, and let go, one at a time)
            let own = || {
                let b = game.reader.read(rel).map_err(|e| format!("not read: {e}"))?;
                sound_read::info(&b)
            };
            let info = begun.remove(name).map_or_else(own, |(_, i)| Ok(i));
            let mut r = row(name, rel, info.as_ref().ok(), played.get(name), linked);
            r.unread = info.err();
            rows.push(r);
        }
        rows.extend(short.iter().map(|(name, (rel, i))| row(name, rel, Some(i), played.get(name), linked)));
        let cut = begun.into_iter().filter(|(name, _)| !short.contains_key(name));
        let cut = cut.map(|(name, (rel, _))| (name, (rel, "only its beginning is in the game's files".to_owned())));
        torn.extend(cut);
        let torn = torn.into_iter().filter(|(name, _)| !short.contains_key(name));
        rows.extend(torn.map(|(name, (from, why))| Row { name, from, unread: Some(why), ..Row::default() }));
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(rows)
    }

    fn size(&self, _: &mut Game<'_>, row: &Row) -> Result<u64, String> {
        let of = |k: &str| row.about.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        // (a WAV has two bytes a sample; the game's Opus is about 64 kb a second, a channel)
        let opus = row.files.first().is_some_and(|f| f.ends_with(".ogg"));
        let second = if opus { 8_000.0 } else { 2.0 * of("rate") };
        Ok(44 + (of("seconds") * of("channels") * second).round() as u64)
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), String> {
        let b = bytes(game, row)?;
        let end = sound_read::info(&b)?.end();
        let place = row.files.first().ok_or("it has no file")?;
        if !place.ends_with(end) {
            return Err(format!("it is kept otherwise than most of its folder: it would be a {end}"));
        }
        to.put(place, &sound_read::file(&b, &mark(row))?)
    }
}

#[cfg(test)]
mod tests {
    use content::assets::bwav;
    use content::xlink::{LinkCall, LinkSet};

    use super::super::super::data::{Reader, open_game_at};
    use super::*;
    use crate::testing::Scratch;

    /// An archive of one sound.
    fn archive(name: &str, sound: &[u8]) -> Vec<u8> {
        let mut b = b"BARS\0\0\0\0\xff\xfe\0\0\x01\0\0\0\0\0\0\0".to_vec();
        let mut amta = b"AMTA\0\0\0\0".to_vec();
        amta.extend_from_slice(&(17 + name.len() as u32).to_le_bytes());
        amta.extend_from_slice(&[1, 2, 3, 4]);
        amta.extend_from_slice(name.as_bytes());
        amta.push(0);
        b.extend_from_slice(&28u32.to_le_bytes());
        b.extend_from_slice(&(28 + amta.len() as u32).to_le_bytes());
        b.extend_from_slice(&amta);
        b.extend_from_slice(sound);
        b
    }

    #[test]
    fn a_made_up_game_s_sounds_are_listed_and_read_whole() {
        let v = Scratch::new("catalog-sounds");
        let whole = bwav::write(&[100; 480], 1, None).expect("a sound");
        let mut begun = whole.clone();
        begun[0x0c] = 1;
        let mut odd = whole.clone();
        odd[0x10] = 9;
        let zs = |b: &[u8]| build_assets::zs::compress(b);
        for (rel, b) in [
            ("Sound/Resource/Stream/BGM_Tide.bwav", whole.clone()),
            ("Sound/Resource/Tide.bars.zs", zs(&archive("BGM_Tide", &begun))),
            ("Sound/Resource/Shell.bars.zs", zs(&archive("SE_Shell", &whole))),
            ("Voice/Resource/Stream/Crab_Hello.bwav", whole.clone()),
            ("Voice/Resource/Stream/Crab_Torn.bwav", b"BWAV".to_vec()),
            ("Sound/Resource/Torn.bars.zs", zs(b"no archive")),
            ("Sound/Resource/Odd.bars.zs", zs(&archive("SE_Odd", &odd))),
            ("Sound/Resource/Cut.bars.zs", zs(&archive("SE_Cut", &begun))),
        ] {
            let at = v.path().join("mine/romfs").join(rel);
            std::fs::create_dir_all(at.parent().expect("a folder")).expect("made");
            std::fs::write(at, b).expect("written");
        }
        let files = open_game_at(&v.path().join("mine")).expect("the made-up game");
        let mut game = Game::new(Reader::new(files.romfs.as_ref()).expect("its files"), None);
        let mut rows = Sounds.list(&mut game).expect("the list");
        // (one that does not read is a row with its reason, and so is an archive)
        for (name, why) in [
            ("Crab_Torn", "cut short"),
            ("Sound/Resource/Torn.bars.zs", "not a sound archive"),
            ("SE_Odd", "codec 9"),
            ("SE_Cut", "only its beginning"),
        ] {
            let torn = rows.remove(rows.iter().position(|r| r.name == name).expect("its row"));
            assert!(torn.unread.as_ref().is_some_and(|w| w.contains(why)), "{name}: {torn:?}");
        }
        assert!(rows.iter().all(|r| r.unread.is_none() && r.about.contains_key("seconds")));
        assert!(rows.iter().all(|r| Sounds.owns(r)), "their rows are kept by the next run");
        let other = |end| Row { name: "BGM_Tide".to_owned(), files: vec![place("BGM_Tide", end)], ..Row::default() };
        assert!(Sounds.owns(&other(".ogg")), "one the game keeps as Opus");
        let seen: Vec<_> =
            rows.iter().map(|r| (r.name.as_str(), r.files[0].as_str(), r.about["sort"].as_str())).collect();
        assert_eq!(
            seen,
            [
                ("BGM_Tide", "game/sounds/BGM_Tide.wav", Some("music")),
                ("Crab_Hello", "game/sounds/Crab_Hello.wav", Some("voice")),
                ("SE_Shell", "game/sounds/SE_Shell.wav", Some("effect")),
            ]
        );
        assert_eq!(rows[0].how, "sound({ replace: \"BGM_Tide\", file: \"my-sound.ogg\" })");
        assert_eq!((&rows[0].about["seconds"], &rows[1].about["speaker"]), (&json!(0.01), &json!("not known")));
        // (this game has no sound links: nothing is claimed)
        let play = rows[2].about["play"].as_str().expect("what plays it");
        assert!(rows[2].how.is_empty() && play.starts_with("not known"), "{play}");
        for r in &rows {
            assert_eq!(bytes(&mut game, r).expect("its bytes")[..0x40], whole[..0x40]);
            assert_eq!(Sounds.size(&mut game, r), Ok(44 + 960));
            let made = sound_read::file(&whole, &mark(r)).expect("a file");
            assert!(!crate::gamedata::unmarked("a.wav", &made), "{} has no mark", r.name);
        }
    }

    #[test]
    fn a_sound_says_who_plays_it_and_by_which_key() {
        let call = |key, top, asset| LinkCall { key, top, asset: Some(asset), group: Some("ActorVoice") };
        let sets = [
            LinkSet { hash: 1, calls: vec![call("Hail", true, "V_Hail")] },
            LinkSet { hash: 2, calls: vec![call("Wave_A", false, "V_Wave"), call("Greeting", true, "V_Hail")] },
        ];
        let actors = HashMap::from([(1, vec!["Player".to_owned()]), (2, vec!["Crab".to_owned()])]);
        let all = played(&sets, &actors);
        let r = row("V_Hail", "Sound/Resource/Shell.bars.zs", None, all.get("V_Hail"), true);
        assert_eq!(
            (r.used.as_slice(), &r.about["sort"]),
            (&["Crab".to_owned(), "Player".to_owned()][..], &json!("voice"))
        );
        assert_eq!(
            r.how,
            "const [near] = list({ type: \"Crab\", limit: 1 }); if (near) playSound(near.actor, \"Greeting\");"
        );
        // (one of a container's choices: the game picks it, no key of its own plays it)
        let r = row("V_Wave", "Sound/Resource/Shell.bars.zs", None, all.get("V_Wave"), true);
        assert_eq!((r.used.len(), r.how.as_str(), &r.about["play"]), (1, "", &json!("no call plays it by name")));
        // (a stream is replaced by a name `content.sound` takes)
        let b = bwav::write(&[100; 480], 1, None).expect("a sound");
        let info = sound_read::info(&b).expect("its header");
        let how = |name: &str| row(name, &format!("Sound/Resource/Stream/{name}.bwav"), Some(&info), None, true).how;
        assert!(how("BGM_Tide").contains("replace: \"BGM_Tide\"") && how("BGM-Tide").is_empty());
    }
}
