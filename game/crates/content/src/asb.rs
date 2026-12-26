//! The command file of a game actor (`AS/<actor>.root.asb`): the names its behaviour asks an animation by ("Run",
//! "Attack"), each leading to a node, the clip or the group of clips it plays. A copy is made here in which some
//! commands play something else.
//!
//! The file: a header, the commands (their name, the node they start at), the nodes (their type, their data's place, a
//! number of their own the events of `AnimationEvent/AsNode/` go by), the nodes' data, other tables, and the names, last.
//! A node may be reached from several commands, so none of the game's is ever changed: a clip no node plays gets a
//! node of its own, after everything the file has, with the whole node table written again there. A game run has shown the
//! game follows the header to it.

use std::collections::{BTreeMap, BTreeSet};

use crate::assets::clips::like;
use crate::bin::{array_at, cstr_at, put_u32, u16_at, u32_at};
use crate::fnv;
use crate::json::Json;

/// The version of the game's files.
const VERSION: u32 = 0x41B;
/// Where the commands start; each one's size, and where in it its node is.
const COMMANDS: usize = 0x80;
const COMMAND: usize = 48;
const COMMAND_NODE: usize = 0x2C;
/// A node's size.
const NODE: usize = 36;
/// The type of a node that plays one clip.
const CLIP: u16 = 3;
/// A clip node's data: eight words (the second its clip's name), then how many links of each of six kinds it has, then
/// each link's place. A link of the first four kinds is two words, of the last two (events, what comes after) one.
const CLIP_DATA: usize = 0x2C;
/// The longest name read, its end included (a longer one is a damaged file's): a file may name one text many times.
const NAME: usize = 256;

/// What a command is to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Play {
    /// What another command plays.
    As(String),
    /// One clip, by its name.
    Clip(String),
}

/// The most commands of an actor a mod changes.
pub const COMMANDS_MAX: usize = 256;

/// The changes a pack's `commands.json` holds: each command with `{"as": <another>}` or `{"clip": <its name>}`.
/// `None` for a text that is not one.
#[must_use]
pub fn changes(text: &[u8]) -> Option<Vec<(String, Play)>> {
    let json = crate::json::parse(text).ok()?;
    let text = |v: &Json, k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
    let one = |(command, v): &(String, Json)| {
        let play = text(v, "as").map(Play::As).or_else(|| text(v, "clip").map(Play::Clip))?;
        Some((command.clone(), play))
    };
    json.as_object()?.iter().map(one).collect()
}

/// The changed file (`None` when no change could be made) and what to say of those that were not.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// The file.
    pub file: Option<Vec<u8>>,
    /// What there is to say of each command that was not simply changed.
    pub notes: Vec<Note>,
    /// What of it is the game's.
    pub game: Game,
}

/// What of a file made here is the game's: what the next change of it, another mod's, goes by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Game {
    /// How many of its nodes: the first ones.
    pub nodes: usize,
    /// Each command changed in it, with the node it starts at in the game's own file.
    pub starts: BTreeMap<String, usize>,
}

/// What is said of one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The command.
    pub command: String,
    /// Whether it plays what it did.
    pub kept: bool,
    /// The words.
    pub says: String,
}

/// The name at `at`; `None` for one that does not end within [`NAME`] bytes.
fn name_at(b: &[u8], at: usize) -> Option<&[u8]> {
    cstr_at(b.get(..at.saturating_add(NAME).min(b.len()))?, at)
}

/// A command file being read, its tables inside it.
struct Asb<'a> {
    b: &'a [u8],
    /// Each command's name and the node it starts at, in the file's order.
    commands: Vec<(&'a str, usize)>,
    nodes: usize,
    table: usize,
    names: usize,
}

impl<'a> Asb<'a> {
    fn open(b: &'a [u8]) -> Option<Asb<'a>> {
        let word = |at| u32_at(b, at).map(|v| v as usize);
        let (count, nodes, table, names) = (word(0xC)?, word(0x14)?, word(0x18)?, word(0x3C)?);
        let ours = b.starts_with(b"ASB ")
            && u32_at(b, 4)? == VERSION
            && names.checked_add(word(0x60)?)? == b.len()
            && names % 4 == 0
            && COMMANDS + count.checked_mul(COMMAND)? <= names
            && table.checked_add(nodes.checked_mul(NODE)?)? <= names;
        if !ours {
            return None;
        }
        let commands = (0..count)
            .map(|i| {
                let at = COMMANDS + COMMAND * i;
                let name = std::str::from_utf8(name_at(b, names.checked_add(word(at)?)?)?).ok()?;
                Some((name, word(at + COMMAND_NODE).filter(|n| *n < nodes)?))
            })
            .collect::<Option<_>>()?;
        Some(Asb { b, commands, nodes, table, names })
    }

    fn entry(&self, node: usize) -> &'a [u8] {
        &self.b[self.table + NODE * node..][..NODE]
    }

    /// Where a node's data is, for one that plays a clip.
    fn clip_data(&self, node: usize) -> Option<usize> {
        let e = self.entry(node);
        (u16_at(e, 0)? == CLIP).then(|| u32_at(e, 8).map(|p| p as usize)).flatten()
    }

    /// The clip a node plays, for one that plays a clip.
    fn clip(&self, node: usize) -> Option<&'a [u8]> {
        name_at(self.b, self.names.checked_add(u32_at(self.b, self.clip_data(node)?.checked_add(4)?)? as usize)?)
    }

    /// The data of a node that plays a clip, and where in it the words are that point into it.
    fn clip_node(&self, node: usize) -> Option<(&'a [u8], usize)> {
        let from = self.clip_data(node)?;
        let kinds: [u8; 12] = array_at(self.b, from + 0x20)?;
        let links: usize = kinds.iter().step_by(2).map(|n| usize::from(*n)).sum();
        let two: usize = kinds[..8].iter().step_by(2).map(|n| usize::from(*n)).sum();
        let size = CLIP_DATA + 4 * links + 4 * (links + two);
        let data = self.b.get(from..from.checked_add(size)?)?;
        let inside = |i| u32_at(data, CLIP_DATA + 4 * i).is_some_and(|p| (from..from + size).contains(&(p as usize)));
        (0..links).all(inside).then_some((data, links))
    }
}

/// `b`, a command file, with `changes` made: each a command and what it plays, a command once. `clips` are the names of
/// the actor's clips. `game` is [`Made::game`] of a file made here, `None` for one of the game's: a clip is looked for in
/// the game's nodes alone, and what a command sets off with a new clip is what it did in the game's file, never what
/// another mod's change gave it. A command that is to play as another plays what that one does in `b`, or the clip these
/// changes give it: never what a third gives it, so two may take each other's place.
///
/// # Errors
/// Why, for a file this does not read.
pub fn change(
    b: &[u8],
    changes: &[(String, Play)],
    clips: &BTreeSet<String>,
    game: Option<&Game>,
) -> Result<Made, &'static str> {
    let asb = Asb::open(b).ok_or("its command file is not of the version Longshot reads")?;
    let mut game = game.cloned().unwrap_or_else(|| Game { nodes: asb.nodes, ..Game::default() });
    game.nodes = game.nodes.min(asb.nodes);
    let start = |(command, now): &(&str, usize)| match game.starts.get(*command) {
        Some(node) if *node < game.nodes => *node,
        _ => *now,
    };
    let at: BTreeMap<&str, usize> = asb.commands.iter().enumerate().map(|(i, (name, _))| (*name, i)).collect();
    let mut made = Made::default();
    // (each new node's entry and data, the words of the data that point into it, and its clip)
    let mut new: Vec<(Vec<u8>, Vec<u8>, usize, &str)> = Vec::new();
    let mut given: BTreeMap<&str, usize> = BTreeMap::new();
    let mut all: Vec<String> = Vec::new();
    let mut no_command = |name: &str| {
        if all.is_empty() {
            all = asb.commands.iter().map(|(n, _)| (*n).to_owned()).collect();
        }
        format!("there is no command {name} ({})", like(&all, name))
    };
    // (a node that plays a clip has what the game sets off with it, a hit, a sound: one a command starts at, or the first)
    let mut there: BTreeMap<&[u8], Option<usize>> = BTreeMap::new();
    for (_, play) in changes {
        if let Play::Clip(clip) = play {
            there.insert(clip.as_bytes(), None);
        }
    }
    if !there.is_empty() {
        for node in asb.commands.iter().map(start).filter(|n| *n < game.nodes).chain(0..game.nodes) {
            if let Some(at @ None) = asb.clip(node).and_then(|clip| there.get_mut(clip)) {
                *at = Some(node);
            }
        }
    }
    for (command, play) in changes {
        let Play::Clip(clip) = play else { continue };
        let Some(&i) = at.get(command.as_str()) else {
            made.notes.push(keeps(command, no_command(command)));
            continue;
        };
        if !clips.contains(clip) {
            let why = if clips.is_empty() {
                format!("no animation file of the actor's can be read for the clip {clip}")
            } else {
                let has = like(&clips.iter().cloned().collect::<Vec<_>>(), clip);
                format!("no animation file of the actor's has the clip {clip} ({has})")
            };
            made.notes.push(keeps(command, format!("{command} plays what it did: {why}")));
            continue;
        }
        let root = start(&asb.commands[i]);
        // (its own node when that plays the clip already)
        let own = (asb.clip(root) == Some(clip.as_bytes())).then_some(root);
        let node = match own.or_else(|| there.get(clip.as_bytes()).copied().flatten()) {
            Some(node) => node,
            None => {
                let (entry, data, links) = match asb.clip_node(root) {
                    // (its own node played one clip: the same with another clip, what it sets off kept)
                    Some((data, links)) => (asb.entry(root).to_vec(), data.to_vec(), links),
                    None => {
                        if asb.clip(root).is_some() {
                            let says = format!("{command} plays {clip} without what the clip it had set off");
                            made.notes.push(Note { command: command.clone(), kept: false, says });
                        }
                        (plain(&asb, command), vec![0; CLIP_DATA], 0)
                    }
                };
                new.push((entry, data, links, clip));
                asb.nodes + new.len() - 1
            }
        };
        given.insert(command, node);
    }
    let picked = given.clone();
    for (command, play) in changes {
        let Play::As(other) = play else { continue };
        let node = at.get(other.as_str()).map(|i| picked.get(other.as_str()).copied().unwrap_or(asb.commands[*i].1));
        match (at.contains_key(command.as_str()), node) {
            (false, _) => made.notes.push(keeps(command, no_command(command))),
            (_, None) => {
                let says = format!("{command} plays what it did: {}", no_command(other));
                made.notes.push(keeps(command, says));
            }
            (_, Some(node)) => {
                given.insert(command, node);
            }
        }
    }
    let starts: Vec<(String, usize)> = given.keys().map(|c| ((*c).to_owned(), start(&asb.commands[at[c]]))).collect();
    game.starts.extend(starts);
    made.game = game;
    if given.is_empty() {
        return Ok(made);
    }
    // (all before the names stays where it is; the new nodes, when there are any, and the names come after it)
    let mut out = b[..asb.names].to_vec();
    for (command, node) in &given {
        put_u32(&mut out, COMMANDS + COMMAND * at[command] + COMMAND_NODE, *node as u32);
    }
    let mut names = b[asb.names..].to_vec();
    if !new.is_empty() {
        let table = out.len();
        put_u32(&mut out, 0x14, (asb.nodes + new.len()) as u32);
        put_u32(&mut out, 0x18, table as u32);
        out.extend_from_slice(&b[asb.table..asb.table + NODE * asb.nodes]);
        let mut to = out.len() + NODE * new.len();
        let mut all = Vec::new();
        for (entry, data, links, clip) in &mut new {
            let was = u32_at(entry, 8).unwrap_or(0);
            put_u32(entry, 8, to as u32);
            put_u32(data, 4, names.len() as u32);
            names.extend_from_slice(clip.as_bytes());
            names.push(0);
            for i in 0..*links {
                let p = u32_at(data, CLIP_DATA + 4 * i).unwrap_or(0);
                put_u32(data, CLIP_DATA + 4 * i, p - was + to as u32);
            }
            to += data.len();
            out.extend_from_slice(entry);
            all.extend_from_slice(data);
        }
        out.extend(all);
    }
    let start = out.len() as u32;
    put_u32(&mut out, 0x3C, start);
    put_u32(&mut out, 0x60, names.len() as u32);
    out.extend(names);
    made.file = Some(out);
    Ok(made)
}

/// The note of a command that plays what it did.
fn keeps(command: &str, says: String) -> Note {
    Note { command: command.to_owned(), kept: true, says }
}

/// The entry of a node of `command`'s own that plays a clip and sets nothing off, as the game's have it.
fn plain(asb: &Asb<'_>, command: &str) -> Vec<u8> {
    let mut e = vec![0; NODE];
    e[..4].copy_from_slice(&[CLIP as u8, 0, 0, 1]);
    // (where its list in another table would start: after the last node's)
    let last = asb.nodes.checked_sub(1).map(|n| asb.entry(n));
    put_u32(&mut e, 16, last.and_then(|l| Some(u32_at(l, 16)?.wrapping_add(u32::from(l[2])))).unwrap_or(0));
    // (its number: none of the file's, by the command's name)
    let half = fnv::mix_str(fnv::SEED, command);
    e[20..28].copy_from_slice(&half.to_le_bytes());
    e[28..36].copy_from_slice(&fnv::mix_str(half, "longshot").to_le_bytes());
    e
}

/// A small command file, for the tests here and in the merge's.
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;

    /// A node's type, its clip, and its links by kind.
    type Node = (u16, &'static str, &'static [(usize, u32)]);

    /// Commands `Run` and `Flee` at one group of two clips, `Wait` at a clip with an event and something after it,
    /// `Stop` at a clip `Wait` too, `Hit` at a group; and a clip `Swing`, with an event, no command starts at.
    pub(crate) fn file() -> Vec<u8> {
        let commands = [("Run", 0), ("Flee", 0), ("Wait", 3), ("Stop", 4), ("Hit", 6)];
        let nodes: [Node; 8] = [
            (7, "", &[]),
            (3, "Run_1", &[]),
            (3, "Run_2", &[]),
            (3, "Wait", &[(3, 5), (4, 6), (5, 7)]),
            (3, "Wait", &[(5, 7)]),
            (3, "Swing", &[(4, 6)]),
            (10, "", &[]),
            (12, "", &[]),
        ];
        let mut names = vec![0u8];
        let mut name = |s: &str| {
            names.extend_from_slice(s.as_bytes());
            names.push(0);
            (names.len() - s.len() - 1) as u32
        };
        let table = COMMANDS + COMMAND * commands.len();
        let mut b = vec![0u8; table + NODE * nodes.len()];
        b[..4].copy_from_slice(b"ASB ");
        put_u32(&mut b, 4, VERSION);
        for (at, v) in [(0xC, commands.len()), (0x14, nodes.len()), (0x18, table)] {
            put_u32(&mut b, at, v as u32);
        }
        for (i, (n, node)) in commands.iter().enumerate() {
            put_u32(&mut b, COMMANDS + COMMAND * i, name(n));
            put_u32(&mut b, COMMANDS + COMMAND * i + COMMAND_NODE, *node);
        }
        for (i, (kind, clip, links)) in nodes.iter().enumerate() {
            let (e, from) = (table + NODE * i, b.len());
            b[e] = *kind as u8;
            (b[e + 2], b[e + 3]) = (1, 1);
            put_u32(&mut b, e + 8, from as u32);
            b[e + 20..e + 36].fill(i as u8 + 1);
            b.extend([0; CLIP_DATA]);
            put_u32(&mut b, from + 4, name(clip));
            for (k, (lane, _)) in links.iter().enumerate() {
                b[from + 0x20 + 2 * lane] += 1;
                b[from + 0x21 + 2 * lane] = k as u8;
            }
            let mut to = b.len() + 4 * links.len();
            for (lane, _) in *links {
                b.extend((to as u32).to_le_bytes());
                to += if *lane < 4 { 8 } else { 4 };
            }
            for (lane, node) in *links {
                if *lane < 4 {
                    b.extend(9u32.to_le_bytes());
                }
                b.extend(node.to_le_bytes());
            }
        }
        let at = b.len() as u32;
        put_u32(&mut b, 0x3C, at);
        put_u32(&mut b, 0x60, names.len() as u32);
        b.extend(names);
        b
    }

    /// What each command of `b` plays: its node's clip and that clip's links, a node's number for a group.
    pub(crate) fn plays(b: &[u8]) -> Vec<String> {
        let asb = Asb::open(b).unwrap();
        let one = |(name, node): &(&str, usize)| {
            let Some((data, links)) = asb.clip_node(*node) else { return format!("{name}: node {node}") };
            let from = asb.clip_data(*node).unwrap();
            let clip = String::from_utf8_lossy(asb.clip(*node).unwrap()).into_owned();
            let to = |i| u32_at(data, u32_at(data, CLIP_DATA + 4 * i).unwrap() as usize - from).unwrap();
            let links: Vec<u32> = (0..links).map(to).collect();
            format!("{name}: {clip} {links:?}")
        };
        asb.commands.iter().map(one).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{file, plays};
    use super::*;

    fn clip(command: &str, name: &str) -> (String, Play) {
        (command.to_owned(), Play::Clip(name.to_owned()))
    }

    fn as_(command: &str, other: &str) -> (String, Play) {
        (command.to_owned(), Play::As(other.to_owned()))
    }

    const WAS: [&str; 5] = ["Run: node 0", "Flee: node 0", "Wait: Wait [9, 6, 7]", "Stop: Wait [7]", "Hit: node 6"];

    /// The names of an actor's clips.
    fn clips() -> BTreeSet<String> {
        ["A_Run", "B_Wait", "M_RunF", "M_Stand", "Swing", "Wait"].map(str::to_owned).into()
    }

    /// `file` with `changes`: what its commands play, and the notes.
    fn made(changes: &[(String, Play)]) -> (Vec<String>, Vec<String>) {
        let was = file();
        let m = change(&was, changes, &clips(), None).unwrap();
        let b = m.file.unwrap_or_else(|| was.clone());
        // (nothing the file had has moved or changed, but for the header's places and the commands' nodes)
        let asb = Asb::open(&was).unwrap();
        assert_eq!(b[asb.table..asb.names], was[asb.table..asb.names]);
        let now = Asb::open(&b).unwrap();
        assert_eq!(b[now.table..][..NODE * asb.nodes], was[asb.table..][..NODE * asb.nodes]);
        (plays(&b), m.notes.into_iter().map(|n| n.says).collect())
    }

    #[test]
    fn a_command_gets_a_clip_and_no_other_changes() {
        assert_eq!(plays(&file()), WAS);
        // (Run shares its group with Flee, Wait its clip's name with Stop: only the one asked for changes)
        let (now, notes) = made(&[clip("Run", "M_RunF"), clip("Wait", "M_Stand")]);
        let want = ["Run: M_RunF []", "Flee: node 0", "Wait: M_Stand [9, 6, 7]", "Stop: Wait [7]", "Hit: node 6"];
        assert_eq!((now, notes.len()), (want.map(str::to_owned).to_vec(), 0));
        // (a clip the actor plays somewhere comes with what it sets off there; of two, the one a command starts at)
        let (now, _) = made(&[clip("Hit", "Swing"), clip("Run", "Wait")]);
        assert_eq!((now[4].as_str(), now[0].as_str()), ("Hit: Swing [6]", "Run: Wait [9, 6, 7]"));
        // (one it plays itself: as it does, not as the other command that plays it)
        assert_eq!(made(&[clip("Stop", "Wait")]).0, WAS);
    }

    #[test]
    fn a_command_plays_as_another_does_or_as_its_new_clip() {
        let (now, _) = made(&[as_("Hit", "Run"), clip("Run", "M_RunF"), as_("Stop", "Flee")]);
        assert_eq!([&now[4], &now[3]], ["Hit: M_RunF []", "Stop: node 0"]);
        // (two that take each other's place: neither follows the other's change)
        let (now, _) = made(&[as_("Wait", "Run"), as_("Run", "Wait")]);
        assert_eq!([&now[0], &now[2]], ["Run: Wait [9, 6, 7]", "Wait: node 0"]);
    }

    #[test]
    fn what_cannot_be_changed_is_said_and_the_rest_made() {
        let (now, notes) = made(&[clip("Run", "Gone"), as_("Stop", "wait"), clip("Rum", "X"), as_("Hit", "Flee")]);
        assert_eq!(now[4], "Hit: node 0");
        assert_eq!(now[..4], WAS[..4]);
        assert_eq!(
            notes,
            [
                "Run plays what it did: no animation file of the actor's has the clip Gone (it has A_Run, B_Wait, M_RunF, \
                 M_Stand, Swing, Wait)",
                "there is no command Rum (it has Run, Flee, Hit, Stop, Wait)",
                "Stop plays what it did: there is no command wait (it has Wait)",
            ]
        );
        // (what the clip it had sets off lies outside that node: a node with nothing, and it is said)
        let mut odd = file();
        let (at, end) = (Asb::open(&odd).unwrap().clip_data(3).unwrap() + CLIP_DATA, odd.len() as u32);
        put_u32(&mut odd, at, end);
        let m = change(&odd, &[clip("Wait", "A_Run")], &clips(), None).unwrap();
        assert_eq!(plays(&m.file.unwrap())[2], "Wait: A_Run []");
        let says = "Wait plays A_Run without what the clip it had set off".to_owned();
        assert_eq!(m.notes, [Note { command: "Wait".into(), kept: false, says }]);
        let none = change(&file(), &[clip("Run", "Gone")], &BTreeSet::new(), None).unwrap();
        assert!(none.notes[0].says.ends_with("can be read for the clip Gone"), "{:?}", none.notes);
        let none = change(&file(), &[clip("Run", "Gone")], &clips(), None).unwrap();
        assert!(none.file.is_none(), "nothing to change: no file");
        assert!(change(b"ASB nonsense", &[], &clips(), None).is_err());
        // (a command whose name does not end where a name does: not a file of the game's)
        let mut long = file();
        let names = u32_at(&long, 0x3C).unwrap();
        let end = u32_at(&long, 0x60).unwrap();
        put_u32(&mut long, COMMANDS, end);
        long.extend([b'a'; NAME]);
        long.push(0);
        let size = long.len() as u32 - names;
        put_u32(&mut long, 0x60, size);
        assert!(change(&long, &[clip("Wait", "Swing")], &clips(), None).is_err());
    }

    /// The made file is one the next mod's changes are made to.
    #[test]
    fn a_changed_file_is_changed_again() {
        let again = |b: &[u8], changes: &[_], game: Option<Game>| {
            let m = change(b, changes, &clips(), game.as_ref()).unwrap();
            (m.file.unwrap(), Some(m.game))
        };
        let (once, game) = again(&file(), &[clip("Run", "A_Run")], None);
        let (twice, game) = again(&once, &[clip("Wait", "B_Wait"), as_("Hit", "Run")], game);
        let starts = [("Hit", 6), ("Run", 0), ("Wait", 3)].map(|(c, n)| (c.to_owned(), n)).into();
        assert_eq!(game, Some(Game { nodes: 8, starts }), "the game's");
        let want = ["Run: A_Run []", "Flee: node 0", "Wait: B_Wait [9, 6, 7]", "Stop: Wait [7]", "Hit: A_Run []"];
        assert_eq!(plays(&twice), want);
        // (a clip only the other's change plays: this command keeps what its own set off, not what that one's does)
        assert_eq!(plays(&again(&twice, &[clip("Stop", "B_Wait")], game).0)[3], "Stop: B_Wait [7]");
        // (nor what the clip another change gave this very command does)
        let (swing, game) = again(&file(), &[clip("Run", "Swing"), clip("Wait", "Swing")], None);
        assert_eq!((&*plays(&swing)[0], &*plays(&swing)[2]), ("Run: Swing [6]", "Wait: Swing [6]"));
        let over = plays(&again(&swing, &[clip("Run", "M_RunF"), clip("Wait", "A_Run")], game).0);
        assert_eq!((&*over[0], &*over[2]), ("Run: M_RunF []", "Wait: A_Run [9, 6, 7]"));
    }

    /// Whatever a file holds, changing it ends.
    #[test]
    fn a_damaged_file_never_stops_the_start() {
        let whole = file();
        let changes = [clip("Run", "M_RunF"), clip("Wait", "M_Stand"), clip("Hit", "Swing"), as_("Flee", "Stop")];
        for at in (0..whole.len()).step_by(4) {
            let _ = change(&whole[..at], &changes, &clips(), None);
            for v in [0, 1, 0xff, 0x100, 0x7fff_fff0, u32::MAX] {
                let mut b = whole.clone();
                b[at..(at + 4).min(whole.len())].copy_from_slice(&u32::to_le_bytes(v)[..4.min(whole.len() - at)]);
                let _ = change(&b, &changes, &clips(), None);
            }
        }
    }
}
