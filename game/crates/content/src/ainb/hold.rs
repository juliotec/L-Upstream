//! The map's reveal held: the game's after-load graph (`Sequence/AfterChangeBanc.module.ainb`) changed so that, once a
//! map is loaded, the loading screen stays up while a game flag says so (`api::map_hold`, for the mods' `holdMap`).
//!
//! **Where.** The graph, after a load: it sets `Sequence_IsLoadingBanc` false (the host's `mapLoaded`), runs
//! `SceneBeginning.module`, then (every way through it: a boot event or none) reaches the one node that releases the
//! `SceneBeginning` pause, and after it the sequence that closes the HUD and the loading screen
//! (`CloseLoadingFade.module`). The hold goes before that release: the map is loaded and its actors can be made, the
//! scene's pause still keeps the world and Link still, and the loading screen is up.
//!
//! **How.** Four nodes are added, the game's own wait-while loop (the graph's first node waits for the main event so: a
//! bool selector fed by a query, its `True` child an end that goes back to the selector at the next update, its `False`
//! child an end that goes on), fed by `SeqQueryGetNonStructGameDataBool` of [`FLAG`]:
//!
//! ```text
//! (every end's transition to the release) -> hold? --True--> end -> hold?
//!                                            --False-> end -> the release (as before)
//! ```
//!
//! The selector and its two ends are copies of the game's (the first wait's), their links set to the new nodes; the
//! query is made as the game's own graphs have it (`ChangeBanc.module`'s reads of a flag). With the flag false the
//! graph goes on as the game's, one update later. Only the ways from an end (`SeqOneShotEnd`: no boot event, or one
//! skipped) go through it; a boot event's (`SeqExecuteKeepRequestEvent`) goes to the release as the game's: through
//! the wait, a new game stayed in its opening's movie (played 2026-12-08), so a load with a boot event is not held.
//! Nor is an entrance's arrival (its walk in, asked through its starter actor): the boot event's choices are read
//! as the graph goes by, so a wait anywhere on those ways changes the game's way: before `IsSkipBootEvent`'s choice a
//! new game with its opening skipped went down the opening's way, black; before the choice on the arrival's starter
//! (`SeqQueryEventSubstituteStarterMgrTryGetActor`) the arrival's walk never started and its screen stayed black
//! (both played 2026-12-08). Those are held by the event itself instead: the arrival's flow waits on the same flag
//! at its start, under its own black fade (`api::map_hold::arrival_patch`).
//!
//! **The flag** is Longshot's own, [`FLAG`]: a session bool added to the game's flag list beside the graph (the host's
//! flags patch, `api::map_hold`), false unless the host sets it. The host sets it only after a load is over and clears
//! it when the hold ends. (Not one of the game's: its `Sequence_IsAlreadyResetForLoadSave`, read and cleared by the map
//! change, is left true by a new game's own reset, which then held the first map's screen for good, played
//! 2026-12-08.) Where the flag list has no such flag, the query reads false and the graph goes on as the game's.
//!
//! The bytes are the game's (or a mod's copy), so nothing in them is trusted: a graph of any other shape is refused.

use super::add::murmur3;
use super::model::{BODY, IMM_SIZE, IN_SIZE, Model, ModelError, NODE, OUT_SIZE};
use crate::bin::{put_u16, put_u32, u16_at, u32_at};

/// The flag the hold waits on (see the module's notes).
pub const FLAG: &str = "Longshot_MapHold";
/// The graph, as `content::layers::key` spells its path.
pub const GRAPH: &str = "sequence/afterchangebanc.module.ainb";

const SELECTOR_BOOL: u16 = 7;
/// Link groups (a body's (count, first) pairs at +0x90).
const LINK_INPUT: usize = 0;
const LINK_CHILD: usize = 2;
const LINK_TRANSITION: usize = 3;
/// The io arrays: in and out of each type in turn (int, bool, float, string, ...).
const IO_INT_IN: usize = 0;
const IO_BOOL_IN: usize = 2;
const IO_BOOL_OUT: usize = 3;
const IO_STRING_IN: usize = 6;
/// An unconnected input's flags at its default, and with a value given (the game's).
const F_DEFAULT: u32 = 0x0180_0000;
const F_GIVEN: u32 = 0x0080_0000;

/// What a change did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// The hold was added.
    Changed,
    /// The graph waits on the flag already (a copy changed before): left as it is.
    Already,
}

/// Why a graph was left untouched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    /// Not a graph the model reads back the same.
    #[error("not a graph the model reads: {0}")]
    NotAGraph(ModelError),
    /// No one release of the scene's pause, or nothing goes to it.
    #[error("not one release of the scene's pause with transitions to it")]
    NoRelease,
    /// No wait-while loop of the game's to copy (the first wait for the main event).
    #[error("no wait loop of the game's to copy")]
    NoLoop,
    /// The resident updates are not one 4-byte entry a transition, in order.
    #[error("the transitions' resident updates are not the shape the hold knows")]
    Resident,
    /// The graph would have too many nodes.
    #[error("the graph would have too many nodes")]
    TooManyNodes,
    /// A node copied names entries outside its arrays.
    #[error("a node's parameters or inputs are outside their arrays")]
    Ranges,
    /// The graph made is not one the model reads back.
    #[error("the graph made is not one the model reads back: {0}")]
    Unreadable(ModelError),
}

fn name_of(m: &Model, i: usize) -> Option<&str> {
    m.nodes.get(i).and_then(|nd| u32_at(&nd.rec, 8)).and_then(|o| m.str(o))
}

/// The input entries of node `i` of io array `j`: (first, count).
/// None, (0, 0), when the range is outside its array ([`Model::range_of`]).
fn io_range(m: &Model, i: usize, j: usize) -> (usize, usize) {
    if m.range_of(i, 6 + j).is_none() {
        return (0, 0);
    }
    let b = &m.nodes[i].body;
    (u32_at(b, 0x30 + 8 * j).unwrap_or(0) as usize, u32_at(b, 0x34 + 8 * j).unwrap_or(0) as usize)
}

/// The string input `name` of node `i`, when given as a value.
fn string_input<'m>(m: &'m Model, i: usize, name: &str) -> Option<&'m str> {
    let (first, count) = io_range(m, i, IO_STRING_IN);
    (first..first + count).find_map(|k| {
        let e = m.io[IO_STRING_IN].get(16 * k..16 * k + 16)?;
        (m.str(u32_at(e, 0)?)? == name).then(|| m.str(u32_at(e, 12)?)).flatten()
    })
}

/// The body offset (relative) of node `i`'s `k`-th link entry of group `lt`.
fn link_at(m: &Model, i: usize, lt: usize, k: usize) -> Option<usize> {
    let nd = &m.nodes[i];
    if k >= m.link_count(i, lt) {
        return None;
    }
    let at = usize::from(*nd.body.get(0x91 + 2 * lt)?) + k;
    (at < nd.nlinks).then(|| u32_at(&nd.body, BODY + 4 * at).map(|o| o as usize)).flatten()
}

fn link_to(m: &Model, i: usize, lt: usize, k: usize) -> Option<usize> {
    let o = link_at(m, i, lt, k)?;
    u32_at(&m.nodes[i].body, o).map(|t| t as usize)
}

/// A GUID of the node's own: of the tree's name, a salt and its place, none of the file's.
fn guid(m: &Model, rec: &mut [u8; NODE], what: &str) {
    let file = m.str_bytes(m.h[super::model::h::FILE]).unwrap_or(b"").to_vec();
    for salt in 0u32.. {
        for q in 0..4 {
            let mut seed = file.clone();
            seed.extend_from_slice(format!("/longshot-hold/{what}/{salt}/{q}").as_bytes());
            put_u32(rec, 0x2C + 4 * q, murmur3(&seed));
        }
        if !m.nodes.iter().any(|nd| nd.rec[0x2C..0x3C] == rec[0x2C..0x3C]) {
            break;
        }
    }
}

/// A copy of node `i`'s immediate parameters and io entries at the end of their arrays, its body's ranges set to them.
/// [`Refused::Ranges`] when a range is outside its array (the model's checked reader, [`Model::range_of`]).
fn copy_entries(m: &mut Model, i: usize) -> Result<Vec<u8>, Refused> {
    let mut body = m.nodes[i].body.clone();
    for (t, &sz) in IMM_SIZE.iter().enumerate() {
        let src = m.range_of(i, t).ok_or(Refused::Ranges)?.to_vec();
        let at = m.imm[t].len() / sz;
        m.imm[t].extend_from_slice(&src);
        put_u32(&mut body, 8 * t, at as u32);
    }
    for j in 0..12 {
        let o = 0x30 + 8 * j;
        let sz = if j & 1 == 1 { OUT_SIZE[j / 2] } else { IN_SIZE[j / 2] };
        let src = m.range_of(i, 6 + j).ok_or(Refused::Ranges)?.to_vec();
        let at = m.io[j].len() / sz;
        m.io[j].extend_from_slice(&src);
        put_u32(&mut body, o, at as u32);
    }
    Ok(body)
}

/// The hold added to the after-load graph `bytes`: the graph changed, or why it was left as it is.
///
/// # Errors
///
/// [`Refused`] when the graph is not the shape the hold knows.
pub fn hold_reveal(bytes: &[u8]) -> Result<(Vec<u8>, Held), Refused> {
    build(bytes)
}

fn build(bytes: &[u8]) -> Result<(Vec<u8>, Held), Refused> {
    let mut m = Model::read(bytes).map_err(Refused::NotAGraph)?;
    let n = m.nodes.len();

    // Already held: a query of the flag in the graph.
    if (0..n).any(|i| {
        name_of(&m, i) == Some("SeqQueryGetNonStructGameDataBool")
            && string_input(&m, i, "GameDataFullName") == Some(FLAG)
    }) {
        return Ok((bytes.to_vec(), Held::Already));
    }

    // The release of the scene's pause, and the transitions to it.
    let releases: Vec<usize> = (0..n)
        .filter(|&i| {
            name_of(&m, i) == Some("SeqOneShotReleasePause") && {
                let (f, c) = io_range(&m, i, IO_STRING_IN);
                (f..f + c).any(|k| {
                    m.io[IO_STRING_IN]
                        .get(16 * k..16 * k + 16)
                        .is_some_and(|e| u32_at(e, 12).and_then(|o| m.str(o)) == Some("SceneBeginning"))
                })
            }
        })
        .collect();
    let [release] = releases[..] else { return Err(Refused::NoRelease) };
    // (only the ends' ways: the event's ways (a boot event's `SeqExecuteKeepRequestEvent`, a new game's opening) go on
    // to the release as the game's, as through the wait a new game stayed in its opening's movie, played 2026-12-08)
    let mut into: Vec<(usize, usize)> = Vec::new();
    for i in (0..n).filter(|&i| name_of(&m, i) == Some("SeqOneShotEnd")) {
        for k in 0..m.link_count(i, LINK_TRANSITION) {
            if link_to(&m, i, LINK_TRANSITION, k) == Some(release) {
                into.push((i, k));
            }
        }
    }
    if into.is_empty() {
        return Err(Refused::NoRelease);
    }

    // The game's wait loop: a bool selector fed by a query, each child an end with one transition (True's back to it).
    let looped = (0..n).find_map(|s| {
        let nd = &m.nodes[s];
        if u16_at(&nd.rec, 0) != Some(SELECTOR_BOOL) || m.link_count(s, LINK_INPUT) != 1 {
            return None;
        }
        if m.link_count(s, LINK_CHILD) != 2 || io_range(&m, s, IO_BOOL_IN).1 != 1 {
            return None;
        }
        let (t, f) = (link_to(&m, s, LINK_CHILD, 0)?, link_to(&m, s, LINK_CHILD, 1)?);
        let end = |e: usize| {
            name_of(&m, e) == Some("SeqOneShotEnd") && m.nodes[e].nlinks == 1 && m.link_count(e, LINK_TRANSITION) == 1
        };
        (end(t) && end(f) && link_to(&m, t, LINK_TRANSITION, 0) == Some(s)).then_some((s, t, f))
    });
    let Some((sel, end_t, end_f)) = looped else { return Err(Refused::NoLoop) };

    // The resident updates: one pointer a transition, then one 4-byte entry each, in order.
    let nres = m.nres;
    if m.resident.len() != 8 * nres || (0..nres).any(|k| u32_at(&m.resident, 4 * k) != Some((4 * nres + 4 * k) as u32))
    {
        return Err(Refused::Resident);
    }
    if n + 4 > super::model::NODES_MAX {
        return Err(Refused::TooManyNodes);
    }
    let (q, s, et, ef) = (n, n + 1, n + 2, n + 3);

    // The query: SeqQueryGetNonStructGameDataBool of the flag, as the game's graphs have it.
    {
        let name = "SeqQueryGetNonStructGameDataBool";
        let mut rec = [0u8; NODE];
        put_u16(&mut rec, 0, 0);
        rec[6] = 1;
        put_u32(&mut rec, 8, m.string(name));
        put_u32(&mut rec, 0xC, murmur3(name.as_bytes()));
        put_u32(&mut rec, 0x20, (m.attidx.len() / 4) as u32);
        guid(&m, &mut rec, "query");
        let mut body = vec![0u8; BODY];
        let mut imm = [0u8; 12];
        put_u32(&mut imm, 0, m.string("OutputOnlyOnEnter"));
        put_u32(&mut body, 8, (m.imm[1].len() / 12) as u32);
        put_u32(&mut body, 12, 1);
        m.imm[1].extend_from_slice(&imm);
        let input = |m: &mut Model, j: usize, nm: &str, flags: u32, value: u32| {
            let mut e = [0u8; 16];
            put_u32(&mut e, 0, m.string(nm));
            put_u16(&mut e, 4, 0xFFFF);
            put_u32(&mut e, 8, flags);
            put_u32(&mut e, 12, value);
            let at = (m.io[j].len() / 16) as u32;
            m.io[j].extend_from_slice(&e);
            at
        };
        let a = input(&mut m, IO_INT_IN, "GameDataIndex", F_DEFAULT, u32::MAX);
        put_u32(&mut body, 0x30 + 8 * IO_INT_IN, a);
        put_u32(&mut body, 0x34 + 8 * IO_INT_IN, 1);
        let a = input(&mut m, IO_BOOL_IN, "IsDirect", F_DEFAULT, 0);
        put_u32(&mut body, 0x30 + 8 * IO_BOOL_IN, a);
        put_u32(&mut body, 0x34 + 8 * IO_BOOL_IN, 1);
        let flag = m.string(FLAG);
        let a = input(&mut m, IO_STRING_IN, "GameDataFullName", F_GIVEN, flag);
        put_u32(&mut body, 0x30 + 8 * IO_STRING_IN, a);
        put_u32(&mut body, 0x34 + 8 * IO_STRING_IN, 1);
        let out = m.string("Value") | 0x8000_0000;
        put_u32(&mut body, 0x30 + 8 * IO_BOOL_OUT, (m.io[IO_BOOL_OUT].len() / 4) as u32);
        put_u32(&mut body, 0x34 + 8 * IO_BOOL_OUT, 1);
        m.io[IO_BOOL_OUT].extend_from_slice(&out.to_le_bytes());
        m.append(&rec, &body, 0).ok_or(Refused::TooManyNodes)?;
    }

    // The selector: the game's, fed by the query, its children the two new ends.
    {
        let mut rec = m.nodes[sel].rec;
        guid(&m, &mut rec, "selector");
        let mut body = copy_entries(&mut m, sel)?;
        let f = u32_at(&body, 0x30 + 8 * IO_BOOL_IN).unwrap_or(0) as usize;
        put_u16(&mut m.io[IO_BOOL_IN], 16 * f + 4, q as u16);
        put_u16(&mut m.io[IO_BOOL_IN], 16 * f + 6, 0);
        // (its query: the new one, by its place among the queries)
        let ordinal = m.nodes[..q].iter().filter(|nd| nd.rec[6] & 1 == 1).count() as u32;
        put_u16(&mut rec, 0x24, (m.query.len() / 4) as u16);
        put_u16(&mut rec, 0x26, 1);
        m.query.extend_from_slice(&ordinal.to_le_bytes());
        let nl = m.nodes[sel].nlinks;
        let at = |lt: usize, k: usize, m: &Model| link_at(m, sel, lt, k);
        let (i0, t0, f0) = (at(LINK_INPUT, 0, &m), at(LINK_CHILD, 0, &m), at(LINK_CHILD, 1, &m));
        let (Some(i0), Some(t0), Some(f0)) = (i0, t0, f0) else { return Err(Refused::NoLoop) };
        put_u32(&mut body, i0, q as u32);
        put_u32(&mut body, t0, et as u32);
        put_u32(&mut body, f0, ef as u32);
        m.append(&rec, &body, nl).ok_or(Refused::TooManyNodes)?;
    }

    // The two ends: the game's, True's back to the selector, False's on to the release; each a new resident update.
    let mut flags_new = Vec::new();
    for (src, to, what) in [(end_t, s, "true"), (end_f, release, "false")] {
        let mut rec = m.nodes[src].rec;
        guid(&m, &mut rec, what);
        let mut body = copy_entries(&mut m, src)?;
        let o = link_at(&m, src, LINK_TRANSITION, 0).ok_or(Refused::NoLoop)?;
        let k = u32_at(&body, o + 4).ok_or(Refused::Resident)? as usize;
        let flag = u32_at(&m.resident, 4 * nres + 4 * k).ok_or(Refused::Resident)?;
        put_u32(&mut body, o, to as u32);
        put_u32(&mut body, o + 4, (nres + flags_new.len()) as u32);
        flags_new.push(flag);
        m.append(&rec, &body, 1).ok_or(Refused::TooManyNodes)?;
    }
    let total = nres + flags_new.len();
    let mut res = Vec::with_capacity(8 * total);
    for k in 0..total {
        res.extend_from_slice(&((4 * total + 4 * k) as u32).to_le_bytes());
    }
    res.extend_from_slice(&m.resident[4 * nres..]);
    for f in &flags_new {
        res.extend_from_slice(&f.to_le_bytes());
    }
    m.resident = res;
    m.nres = total;

    // Every end's transition to the release now to the hold.
    for (i, k) in into {
        let o = link_at(&m, i, LINK_TRANSITION, k).ok_or(Refused::NoRelease)?;
        put_u32(&mut m.nodes[i].body, o, s as u32);
    }

    let out = m.write().map_err(Refused::Unreadable)?;
    Model::read(&out).map_err(Refused::Unreadable)?;
    Ok((out, Held::Changed))
}

// (compiled for the `testkit` too: its made-up file, crate::testkit)
#[cfg(any(test, feature = "testkit"))]
#[cfg_attr(not(test), allow(dead_code, unused_imports))]
pub(crate) mod tests {
    use super::*;

    /// A node appended to `m`: its type and name, its links by group (each its target and its word: a transition's
    /// resident index, else a name's string), in the game's layout (a pointer table, then 8-byte entries).
    fn node(m: &mut Model, kind: u16, name: &str, groups: &[(usize, &[(usize, u32)])]) -> usize {
        let flat: Vec<(usize, usize, u32)> = (0..10)
            .flat_map(|g| groups.iter().filter(move |(gg, _)| *gg == g))
            .flat_map(|(g, ls)| ls.iter().map(move |&(t, w)| (*g, t, w)))
            .collect();
        let tot = flat.len();
        let mut body = vec![0u8; BODY + 12 * tot];
        for g in 0..10 {
            body[0x90 + 2 * g] = flat.iter().filter(|f| f.0 == g).count() as u8;
            body[0x91 + 2 * g] = flat.iter().position(|f| f.0 == g).unwrap_or(0) as u8;
        }
        for (k, &(_, target, word)) in flat.iter().enumerate() {
            let at = BODY + 4 * tot + 8 * k;
            put_u32(&mut body, BODY + 4 * k, at as u32);
            put_u32(&mut body, at, target as u32);
            put_u32(&mut body, at + 4, word);
        }
        let mut rec = [0u8; NODE];
        put_u16(&mut rec, 0, kind);
        put_u32(&mut rec, 8, m.string(name));
        m.append(&rec, &body, tot).expect("room")
    }

    /// One input entry of io array `j` for node `i` (its name, its value a string's offset), the node's range set.
    fn input(m: &mut Model, i: usize, j: usize, name: &str, value: u32) {
        let mut e = [0u8; 16];
        put_u32(&mut e, 0, m.string(name));
        put_u32(&mut e, 12, value);
        let first = (m.io[j].len() / 16) as u32;
        m.io[j].extend_from_slice(&e);
        put_u32(&mut m.nodes[i].body, 0x30 + 8 * j, first);
        put_u32(&mut m.nodes[i].body, 0x34 + 8 * j, 1);
    }

    /// A made-up after-load graph of the shape the hold knows (none of the game's bytes): an end going to the one
    /// release of the scene's pause, and the game's wait loop (a bool selector fed by a query, its True end back to
    /// it, its False end on to the release). Each transition one resident update, in order.
    pub(crate) fn after_load() -> Vec<u8> {
        let mut m = crate::ainb::model::tests::sample(&[]);
        let (release, sel, yes, no, query) = (1, 2, 3, 4, 5);
        node(&mut m, 0, "SeqOneShotEnd", &[(LINK_TRANSITION, &[(release, 0)])]);
        node(&mut m, 0, "SeqOneShotReleasePause", &[]);
        let word = m.string("");
        node(&mut m, SELECTOR_BOOL, "", &[(LINK_INPUT, &[(query, word)]), (LINK_CHILD, &[(yes, word), (no, word)])]);
        node(&mut m, 0, "SeqOneShotEnd", &[(LINK_TRANSITION, &[(sel, 1)])]);
        node(&mut m, 0, "SeqOneShotEnd", &[(LINK_TRANSITION, &[(release, 2)])]);
        node(&mut m, 0, "SeqQueryIsPlayingMainEvent", &[]);
        let scene = m.string("SceneBeginning");
        input(&mut m, release, IO_STRING_IN, "Name", scene);
        input(&mut m, sel, IO_BOOL_IN, "Input", 0);
        m.nres = 3;
        m.resident = [12u32, 16, 20, 7, 8, 9].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write().expect("written")
    }

    /// The rewrite with no file of the game's (CI has none): the graph is held (four nodes; the
    /// end that went to the release goes to the new selector, which reads the flag), read back by both readers, and
    /// held already.
    #[test]
    fn a_made_up_graph_is_held() {
        let b = after_load();
        let before = Model::read(&b).expect("a graph the model reads");
        let n = before.nodes.len();
        let (out, held) = hold_reveal(&b).expect("held");
        assert_eq!(held, Held::Changed);
        let m = Model::read(&out).expect("read back");
        assert_eq!(m.nodes.len(), n + 4);
        let (q, s, et, ef) = (n, n + 1, n + 2, n + 3);
        assert_eq!(link_to(&m, 0, LINK_TRANSITION, 0), Some(s), "the end's way to the release goes to the hold");
        // (every end's way to the release, the game's own wait's way out too, goes through the hold)
        assert_eq!(link_to(&m, 4, LINK_TRANSITION, 0), Some(s), "the wait's way out goes through the hold");
        assert_eq!(link_to(&m, 3, LINK_TRANSITION, 0), Some(2), "the game's own wait loops as before");
        assert_eq!(name_of(&m, q), Some("SeqQueryGetNonStructGameDataBool"));
        assert_eq!(string_input(&m, q, "GameDataFullName"), Some(FLAG));
        assert_eq!(link_to(&m, s, LINK_INPUT, 0), Some(q));
        assert_eq!((link_to(&m, s, LINK_CHILD, 0), link_to(&m, s, LINK_CHILD, 1)), (Some(et), Some(ef)));
        assert_eq!(link_to(&m, et, LINK_TRANSITION, 0), Some(s), "True: back to the hold");
        assert_eq!(link_to(&m, ef, LINK_TRANSITION, 0), Some(1), "False: on to the release");
        assert_eq!(m.nres, 5, "one resident update for each new end");
        assert_eq!(hold_reveal(&out).expect("again").1, Held::Already);
        // (a graph with no end to the release is refused, untouched)
        let mut m = Model::read(&b).unwrap();
        for end in [0, 4] {
            let o = link_at(&m, end, LINK_TRANSITION, 0).unwrap();
            put_u32(&mut m.nodes[end].body, o, 5);
        }
        assert!(matches!(hold_reveal(&m.write().unwrap()), Err(Refused::NoRelease)));
    }

    #[test]
    fn a_graph_of_another_shape_is_refused() {
        assert!(matches!(hold_reveal(b"not a graph"), Err(Refused::NotAGraph(_))));
    }

    #[test]
    fn a_node_whose_ranges_leave_their_arrays_is_refused_not_a_panic() {
        // (BeanBot 8403 F13: an immediate parameter range past its array)
        let mut m = crate::ainb::model::tests::sample(&["A", "B"]);
        assert!(copy_entries(&mut m, 0).is_ok(), "in range: copied");
        let mut m = crate::ainb::model::tests::sample(&["A", "B"]);
        put_u32(&mut m.nodes[0].body, 0, 1000);
        put_u32(&mut m.nodes[0].body, 4, 2);
        assert!(matches!(copy_entries(&mut m, 0), Err(Refused::Ranges)));
        // (an io range too: none read, none iterated)
        let mut m = crate::ainb::model::tests::sample(&["A", "B"]);
        put_u32(&mut m.nodes[0].body, 0x30 + 8 * IO_STRING_IN, 0);
        put_u32(&mut m.nodes[0].body, 0x34 + 8 * IO_STRING_IN, u32::MAX);
        assert_eq!(io_range(&m, 0, IO_STRING_IN), (0, 0));
        assert!(matches!(copy_entries(&mut m, 0), Err(Refused::Ranges)));
    }

    #[test]
    fn murmur3_is_the_games() {
        assert_eq!(murmur3(b"SeqQueryIsPlayingMainEvent"), 0xc6d1_e4ce);
    }
}

#[cfg(test)]
mod the_games {
    use super::*;

    /// The game's graph, when a test run points at it (`LONGSHOT_TEST_AFTER_CHANGE_BANC`): changed, read back, and
    /// changed again as `Already`.
    #[test]
    fn the_games_graph_is_held() {
        let Ok(p) = std::env::var("LONGSHOT_TEST_AFTER_CHANGE_BANC") else { return };
        let b = std::fs::read(p).expect("the graph");
        let (out, held) = hold_reveal(&b).expect("held");
        assert_eq!(held, Held::Changed);
        let m = Model::read(&out).expect("read back");
        assert_eq!(m.nodes.len(), Model::read(&b).unwrap().nodes.len() + 4);
        let a = crate::ainb::Ainb::read(&out).expect("the in-place reader takes it");
        assert!(a.to_json().is_some());
        assert_eq!(hold_reveal(&out).expect("again").1, Held::Already);
    }
}
