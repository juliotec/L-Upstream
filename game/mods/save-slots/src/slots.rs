//! More slots: the caption manager made for N slots, the slot choosers over them, a saved slot's caption refreshed
//! past the 6th, and the save cards drawn for each save they show.
//!
//! The game keeps 6 slots (Master Quest's: the same 6 as `slot_06` to `slot_11`). Its caption manager, what Continue,
//! Load and the save list show of each slot, is one 0xb8-byte object with two arrays of 6 record pointers inside it
//! (normal at +8, Master Quest at +72: `{num i32, max i32, ptrs}`). Its records are made later, one per place up to
//! `max`, and the lists are as long as `max`. So the manager is allocated 16 bytes a slot bigger
//! (`save.captionMgrSize`) and, once constructed, both arrays point into that tail with N places
//! (`save.captionMgrMade`). Each quest has its own array and folder mapping.
//!
//! The list shows its entries on 6 reused cards; a card's base, hearts, Autosave badge and screenshot are drawn into a
//! texture by a capture pane once, so a card reused for a 7th save kept the 1st's picture. The game re-arms a layout's
//! captures with `f_8045b200` (`saves.rearmCaptures`), as another card's fill does at its end; `save.cardFill` does the
//! same for each save card as it is filled.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use game_core::call;
use game_core::locations::Location;
use game_core::mem;
use game_sites::SiteCx;
use guest::GuestCtx;

use crate::choose::{self, AutoReq, Now, Rec};
use crate::config::{self, Boot};
use crate::layout as l;
use crate::log;

// ---- the caption manager, made for N slots (engine callbacks: the game makes it as it boots)

/// `save.captionMgrSize` (replace `mov w0, #0xb8`): the size the manager is allocated with, room for two arrays of N
/// pointers after it when the run has more slots. The instruction's work is done here in every case.
pub fn on_caption_mgr_size(cx: &mut SiteCx<'_, '_>) -> i32 {
    let made_for = config::made(Boot::read());
    let extra = u64::try_from(made_for).unwrap_or(0) * 16;
    cx.guest().set_x(0, l::MGR_SIZE + extra);
    0
}

/// `save.captionMgrMade` (replace `mov x0, x20`, after the constructor): both arrays pointed into the tail, N places
/// each. The instruction's work (x0 = x20) is done here in every case.
pub fn on_caption_mgr_made(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let mgr = g.x(20);
    g.set_x(0, mgr);
    let n = config::made_for();
    if n == 0 || mgr == 0 {
        return 0;
    }
    let n = n as u64;
    let tail = mgr + l::MGR_SIZE;
    let cleared = (0..2 * n).all(|i| mem::write::<u64>(tail, 8 * i, 0));
    let pointed = cleared
        && mem::write::<u64>(mgr, l::MGR_NORMAL + 8, tail)
        && mem::write::<u32>(mgr, l::MGR_NORMAL + 4, n as u32)
        && mem::write::<u64>(mgr, l::MGR_MQ + 8, tail + 8 * n)
        && mem::write::<u32>(mgr, l::MGR_MQ + 4, n as u32);
    if !pointed {
        log::say(format!("save slots: the caption manager's arrays could not be pointed at {n} places: the game's 6"));
        return 0;
    }
    log::say(format!(
        "save slots: the caption manager holds {n} slots (autosaves {}; manual saves in the rest)",
        config::auto_limit()
    ));
    0
}

// ---- the records

/// The caption manager, as the list and the refresh reach it (`[[saves.captionRef]]`), 0 when there is none.
#[must_use]
pub fn caption_manager() -> u64 {
    mem::read_ptr(Location::saves_captionRef.addr(), 0).and_then(|r| mem::read_ptr(r, 0)).unwrap_or(0)
}

/// How many records of the manager's active array hold a save (the array is kept newest first, the empty records
/// after: the game sorts it as it loads and after each save), `None` when it cannot be read.
#[must_use]
pub fn saves_held(mgr: u64) -> Option<u32> {
    let (num, ptrs) = active_array(mgr)?;
    Some(
        (0..u64::from(num))
            .filter(|&i| {
                mem::read_ptr(ptrs, 8 * i).is_some_and(|r| mem::read::<u8>(r, l::REC_USABLE).unwrap_or(0) & 1 != 0)
            })
            .count() as u32,
    )
}

/// Whether the active array has a record with no save in it and a caption heap, a slot a new save can take (#3509: a
/// record without a heap draws a blank card), with room left for the autosaves ([`keeps_autosave_room`]); `None` when
/// the manager cannot be read.
#[must_use]
pub fn has_free(mgr: u64) -> Option<bool> {
    let (num, ptrs) = active_array(mgr)?;
    let room = caption_room(mgr)?;
    let (mut free, mut manual) = (false, 0);
    for i in 0..u64::from(num) {
        let Some(r) = mem::read_ptr(ptrs, 8 * i).filter(|&r| has_caption_heap(r)) else { continue };
        let Some(usable) = mem::read::<u8>(r, l::REC_USABLE).map(|u| u & 1 != 0) else { continue };
        free |= !usable;
        manual += usize::from(usable && mem::read::<u8>(r, l::REC_AUTOSAVE) != Some(1));
    }
    Some(free && keeps_autosave_room(manual, room as usize, num as usize, config::auto_limit()))
}

/// Whether one more manual save leaves the autosaves their room (#3509): with `room` of the `total` records with a
/// caption heap (0 < room < total), the manual saves among them stay below `room - min(auto_limit, room - 1)`, so the
/// autosaves keep as many slots with a heap as they are kept in (one manual save at least). The autosaves already held
/// need no count: while a slot with a heap is free they are below that too, and with none free there is no new save.
/// With no record with a heap, or all of them, always (the choosers then go by every slot, as read).
#[must_use]
pub fn keeps_autosave_room(manual: usize, room: usize, total: usize, auto_limit: i32) -> bool {
    if room == 0 || room >= total {
        return true;
    }
    let autos = usize::try_from(auto_limit).unwrap_or(0).min(room - 1);
    manual + autos < room
}

/// Whether a record has its caption heap (`+0x20`).
fn has_caption_heap(rec: u64) -> bool {
    rec != 0 && mem::read_ptr(rec, l::REC_CAPTION_HEAP).is_some_and(|h| h != 0)
}

/// How many records of the active array have a caption heap: the slots `0..room` a save can be shown from (the game
/// gives the records made first a heap, and record i holds slot i as it loads), `None` when the manager cannot be read.
/// The first answer from a ready manager (every record of both arrays made) is said in the log, once a run.
#[must_use]
pub fn caption_room(mgr: u64) -> Option<u32> {
    static SAID: AtomicBool = AtomicBool::new(false);
    let count = |off: u64| -> Option<(u32, u32)> {
        let num = mem::read::<u32>(mgr, off)?;
        if num > l::MAX_RECORDS {
            return None;
        }
        let ptrs = if num > 0 { mem::read_ptr(mgr, off + 8)? } else { 0 };
        let with = (0..u64::from(num)).filter(|&i| mem::read_ptr(ptrs, 8 * i).is_some_and(has_caption_heap)).count();
        Some((with as u32, num))
    };
    let mq = mem::read::<u8>(mgr, l::MGR_MQ_MODE)? != 0;
    let room = count(if mq { l::MGR_MQ } else { l::MGR_NORMAL })?.0;
    if !SAID.load(Ordering::Relaxed) && ready(mgr) && !SAID.swap(true, Ordering::Relaxed) {
        let (normal, num) = count(l::MGR_NORMAL).unwrap_or((0, 0));
        let master = count(l::MGR_MQ).map_or(0, |c| c.0);
        // (the manual saves Save as New lets there be: the records with a heap, less the autosaves' room)
        let autos = u32::try_from(config::auto_limit()).unwrap_or(0).min(normal.saturating_sub(1));
        let cap = if normal == 0 || normal >= num { normal } else { normal - autos };
        let takes = if normal == 0 {
            "Save as New takes no slot".to_owned()
        } else if normal >= num {
            "every slot has room: Save as New takes any free one".to_owned()
        } else {
            format!("Save as New takes at most {cap} manual saves beside {autos} autosaves")
        };
        log::say(format!(
            "save slots: {normal} of {num} records have room for a caption (Master Quest: {master}); {takes} (#3509)"
        ));
    }
    Some(room)
}

/// The records of slots `0..room` alone, in the array's order, one a slot (a usable one first; an unusable one after
/// them where none is read), when fewer than all of them have a caption heap (#3509): the choosers then never pick a
/// slot past them, and with all of those held they answer as with every slot held. With no record with a heap (Master
/// Quest beside 50 normal records) or all of them, as read. It goes by slot number (`slot < room`), where `entries_with`
/// and `has_free` look at each record's heap: the two agree because record i holds slot i at load, and the records with a
/// heap are the first `room` made.
fn within_room(recs: Vec<Rec>, at: Vec<u64>, room: u32) -> (Vec<Rec>, Vec<u64>) {
    let room = room as usize;
    if room == 0 || room >= recs.len() {
        return (recs, at);
    }
    let mut seen: Vec<Option<usize>> = vec![None; room];
    let mut kept: Vec<(Rec, u64)> = Vec::with_capacity(room);
    for (r, a) in recs.into_iter().zip(at) {
        let Some(s) = usize::try_from(r.slot).ok().filter(|&s| s < room) else { continue };
        match seen[s] {
            None => {
                seen[s] = Some(kept.len());
                kept.push((r, a));
            }
            Some(k) if r.usable && !kept[k].0.usable => kept[k] = (r, a),
            Some(_) => {}
        }
    }
    for (s, _) in seen.iter().enumerate().filter(|(_, k)| k.is_none()) {
        kept.push((Rec { slot: s as i32, ..Rec::default() }, 0));
    }
    kept.into_iter().unzip()
}

/// The active array of the manager: `(num, ptrs)`.
fn active_array(mgr: u64) -> Option<(u32, u64)> {
    let mq = mem::read::<u8>(mgr, l::MGR_MQ_MODE)? != 0;
    let arr = mgr + if mq { l::MGR_MQ } else { l::MGR_NORMAL };
    let num = mem::read::<u32>(arr, 0)?;
    let ptrs = if num > 0 { mem::read_ptr(arr, 8)? } else { 0 };
    (num <= l::MAX_RECORDS).then_some((num, ptrs))
}

/// Whether the manager is there and ready, as both choosers require: state 4, every record of both arrays in state 5.
fn ready(mgr: u64) -> bool {
    if mgr == 0 || mem::read::<u8>(mgr, l::MGR_STATE) != Some(l::MGR_READY) {
        return false;
    }
    [l::MGR_NORMAL, l::MGR_MQ].iter().all(|&off| {
        let arr = mgr + off;
        let Some(count) = mem::read::<u32>(arr, 0) else { return false };
        if count > l::MAX_RECORDS {
            return false;
        }
        let ptrs = if count > 0 { mem::read_ptr(arr, 8).unwrap_or(0) } else { 0 };
        (0..u64::from(count)).all(|i| {
            mem::read_ptr(ptrs, 8 * i).is_some_and(|r| r != 0 && mem::read::<u8>(r, l::REC_STATE) == Some(l::REC_READY))
        })
    })
}

/// A guest string in a buffer of `cap` bytes, as the game cuts it (its last byte a NUL), at most [`l::PLACE_MAX`] - 1.
fn read_string(ptr: u64, cap: i32) -> String {
    let mut limit = l::PLACE_MAX - 1;
    if let Ok(c) = usize::try_from(cap)
        && c > 0
    {
        limit = limit.min(c - 1);
    }
    let mut out = Vec::new();
    for k in 0..limit as u64 {
        match mem::read::<u8>(ptr, k) {
            Some(0) | None => break,
            Some(b) => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The records of slots `0..n` of the active array (an unusable one where there is none), and each one's address.
fn read_records(mgr: u64, n: usize) -> (Vec<Rec>, Vec<u64>) {
    let (count, ptrs) = active_array(mgr).unwrap_or((0, 0));
    let mut recs = Vec::with_capacity(n);
    let mut at = Vec::with_capacity(n);
    for i in 0..n {
        let slot = i as i32;
        let rec = if (i as u32) < count { mem::read_ptr(ptrs, 8 * i as u64).unwrap_or(0) } else { 0 };
        at.push(rec);
        if rec == 0 {
            recs.push(Rec { slot, ..Rec::default() });
            continue;
        }
        let u32_at = |off: u64| mem::read::<u32>(rec, off).unwrap_or(0);
        let byte = |off: u64| mem::read::<u8>(rec, off).unwrap_or(0);
        let mut r = Rec {
            slot: u32_at(l::REC_SLOT) as i32,
            usable: byte(l::REC_USABLE) & 1 != 0,
            autosave: byte(l::REC_AUTOSAVE),
            flag1435: byte(l::REC_FLAG_1435),
            date: core::array::from_fn(|k| u32_at(l::REC_DATE + 4 * k as u64)),
            ..Rec::default()
        };
        if r.usable && r.flag1435 == 1 {
            // (the game reads +560 of these alone)
            let p = mem::read_ptr(rec, l::REC_PLACE).unwrap_or(0);
            r.place = read_string(p, u32_at(l::REC_PLACE_CAP) as i32);
        }
        recs.push(r);
    }
    (recs, at)
}

/// The scratch frame below the hooked function's stack, where the game's functions run.
fn frame(g: &GuestCtx<'_>) -> u64 {
    (g.sp() - l::FRAME_BELOW) & !0xf
}

/// The current place's string (`saves.placeNow`), `None` when the call was refused.
fn place_now(g: &mut GuestCtx<'_>, frame: u64) -> Option<String> {
    let buf = frame + l::FRAME_PLACE;
    let data = frame + l::FRAME_PLACE_DATA;
    if !(mem::write::<u64>(buf, 0, data)
        && mem::write::<u32>(buf, 8, l::FRAME_PLACE_CAP)
        && mem::write::<u8>(data, 0, 0)
        && mem::write::<u8>(data, 127, 0))
    {
        return None;
    }
    call::at_sp(g, Location::saves_placeNow, frame, &[buf]).ok()?;
    let p = mem::read_ptr(buf, 0)?;
    Some(read_string(p, mem::read::<i32>(buf, 8)?))
}

/// The clock's now as calendar fields (`saves.clockNow`, then `saves.calendar` over 1970-01-01, a Thursday, as the
/// game fills it).
fn clock_now(g: &mut GuestCtx<'_>, frame: u64) -> Option<[u32; 6]> {
    let secs = frame + l::FRAME_SECS;
    let cal = frame + l::FRAME_CAL;
    mem::write::<u64>(secs, 0, 0).then_some(())?;
    call::at_sp(g, Location::saves_clockNow, frame, &[secs]).ok()?;
    for (i, v) in [1970u32, 1, 1, 4, 0, 0, 0].iter().enumerate() {
        mem::write::<u32>(cal, 4 * i as u64, *v).then_some(())?;
    }
    call::at_sp(g, Location::saves_calendar, frame, &[secs, cal]).ok()?;
    let f = |k: u64| mem::read::<u32>(cal, 4 * k);
    // (year, month, day, weekday, hour, minute, second: the weekday left out)
    Some([f(0)?, f(1)?, f(2)?, f(4)?, f(5)?, f(6)?])
}

// ---- the choosers' glue (engine callbacks: outcome sites)

/// An autosave's choice: its slot (-1 none), the autosaves held and the limit kept, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Auto {
    slot: i32,
    autos: usize,
    limit: i32,
}

/// The autosave's slot over the records of slots `0..n` of the manager's active array: each usable record's "later
/// than the clock" asked of `later` (the game's `saves.dateLater` of its address; `None`, refused: no choice), then
/// [`choose::choose_auto`] with `auto_limit` autosaves kept (the game's 6, 5 beside a manual save).
///
/// While some records have a caption heap and some none (#3509), the choice is over the slots with one
/// ([`within_room`]), and the autosaves there keep one of them for a manual save (at most `room - 1`, as Save as New
/// leaves them: [`keeps_autosave_room`]), so that autosaves alone never leave the first manual save a blank card or an
/// autosave to replace. When none of those slots fits, the game's own choice over all of them stands, so that the cap
/// never keeps an autosave the game would write: past the slots with a heap (a blank card, as before), or none when the
/// game's rules refuse it too. Should that choice be the slot kept for a manual save, the autosave takes the first
/// free slot past them instead. With none free, rotate an eligible autosave or decline the write.
fn auto_choice(
    mgr: u64,
    n: usize,
    rq: AutoReq,
    now: &Now,
    auto_limit: i32,
    many_manual: bool,
    mut later: impl FnMut(u64) -> Option<bool>,
) -> Option<Auto> {
    let (mut recs, at) = read_records(mgr, n);
    for (r, &a) in recs.iter_mut().zip(&at) {
        // (the game asks of the newest alone; asking of each changes nothing)
        if r.usable {
            r.in_future = later(a)?;
        }
    }
    let choose = |recs: &[Rec], most: i32| {
        let mut limit = auto_limit.max(1);
        if !many_manual && choose::first_manual(recs) != -1 {
            limit -= 1; // (the game's 6, 5 beside a manual save)
        }
        let limit = limit.min(most);
        let autos = recs.iter().filter(|r| r.usable && r.autosave == 1).count();
        let slot = if limit < 1 {
            -1 // (one slot with a heap: the manual save's)
        } else {
            choose::choose_auto(recs, rq, now, usize::try_from(limit).unwrap_or(1), many_manual)
        };
        Auto { slot, autos, limit }
    };
    let (kept, _) = within_room(recs.clone(), at, caption_room(mgr).unwrap_or(0));
    if kept.len() == recs.len() {
        return Some(choose(&recs, i32::MAX)); // (no record with a heap, or all of them: as read)
    }
    let room = i32::try_from(kept.len()).unwrap_or(i32::MAX);
    // An overflow save still counts toward the player's limit. At capacity
    // let the full chooser rotate the oldest eligible save across both pools.
    let total = recs.iter().filter(|r| r.usable && r.autosave == 1).count();
    if many_manual && total >= auto_limit.max(1) as usize {
        return Some(choose(&recs, i32::MAX));
    }
    let auto = choose(&kept, room - 1);
    if auto.slot != -1 {
        return Some(Auto { autos: total, ..auto });
    }
    // (no slot with a heap fits: the game's own choice over every slot, so that the cap never keeps an autosave the
    // game would write; -1, the game's rules refuse it too)
    let mut all = choose(&recs, i32::MAX);
    let free = |s: i32| !recs.iter().any(|r| r.usable && r.slot == s);
    if (0..room).contains(&all.slot) && free(all.slot) {
        // (the slot kept for a manual save: the autosave takes the first free one past the slots with a heap)
        let past = i32::try_from(recs.len()).unwrap_or(i32::MAX);
        all.slot = (room..past).find(|&s| free(s)).unwrap_or_else(|| {
            // With no free overflow slot, rotate an eligible existing autosave
            // across both pools. A protected list returns -1 and leaves the
            // first manual record intact, even below the configured limit.
            if total == 0 { -1 } else { choose::choose_auto(&recs, rq, now, total, many_manual) }
        });
    }
    if all.slot >= room {
        log::once(
            "save slots: no slot with a caption heap for the autosave: it goes past them, its card blank (#3509)",
        );
    }
    Some(all)
}

/// `save.chooseAuto` (Save_ChooseSlot's entry, can return; x0 the request): the autosave's slot over N, written where
/// the game writes it (`req+0`, `req+4 = 3`), and the function returns. The game's own while the run's counts are the
/// game's, or the manager is not ready, or a call is refused.
pub fn on_choose_auto(cx: &mut SiteCx<'_, '_>) -> i32 {
    if !config::on() {
        return 0;
    }
    let g = cx.guest();
    let req = g.x(0);
    let mgr = mem::read_ptr(Location::saves_manager.addr(), 0).unwrap_or(0);
    if req == 0 || !ready(mgr) {
        return 0;
    }
    let n = config::slot_count() as usize;
    let many_manual = n as i32 > l::GAME_SLOTS;
    let fr = frame(g);
    let Some(place) = place_now(g, fr) else { return 0 };
    let Some(date) = clock_now(g, fr) else { return 0 };
    let now = Now { date, place };
    let rq = AutoReq {
        near_place: mem::read::<u8>(req, l::REQ_FLAGS).unwrap_or(0) >> 4 & 1 != 0,
        window: mem::read::<u32>(req, l::REQ_WINDOW).unwrap_or(0),
    };
    let later = |a: u64| call::at_sp(g, Location::saves_dateLater, fr, &[a]).ok().map(|v| v & 1 != 0);
    let Some(Auto { slot, autos, limit }) = auto_choice(mgr, n, rq, &now, config::auto_limit(), many_manual, later)
    else {
        return 0;
    };
    if !(mem::write::<u32>(req, l::REQ_SLOT, slot as u32) && mem::write::<u8>(req, l::REQ_STATE, l::REQ_CHOSEN)) {
        return 0; // (the request cannot be written: the game's own choice)
    }
    log::say(format!(
        "save slots: an autosave into slot_{slot:02} ({autos} autosaves of {limit} kept, {n} slots; same-place {}, window {} s)",
        u8::from(rq.near_place),
        rq.window
    ));
    1
}

/// The slot the save list's player picked for the next manual save (-1: none, the game's rule). It stays until set
/// again: the query can be asked more than once for one save. Any thread.
static PICKED: AtomicU32 = AtomicU32::new(u32::MAX);

/// Sets the picked slot (negative: none).
pub fn set_picked(slot: i32) {
    PICKED.store(if slot < 0 { u32::MAX } else { slot as u32 }, Ordering::Relaxed);
}

/// The picked slot, -1 for none.
#[must_use]
pub fn picked() -> i32 {
    match PICKED.load(Ordering::Relaxed) {
        u32::MAX => -1,
        s => s as i32,
    }
}

/// Only visible manuals are candidates for an implicit overwrite. If autosaves
/// occupy every visible slot, an ordinary Save may use an empty overflow slot
/// but must leave hidden saves alone, even if there is no room left.
fn manual_choice(mgr: u64, n: usize, pick: i32, place: impl FnOnce() -> Option<String>) -> Option<i32> {
    if pick >= 0 {
        return Some(pick);
    }
    let (recs, at) = read_records(mgr, n);
    let (kept, _) = within_room(recs.clone(), at, caption_room(mgr).unwrap_or(0));
    let all_auto = kept.iter().all(|r| r.usable && r.autosave == 1);
    if kept.len() < recs.len() && all_auto {
        let free = (0..n as i32).find(|&slot| !recs.iter().any(|r| r.usable && r.slot == slot));
        return Some(free.unwrap_or(-1));
    }
    let here = if all_auto { place()? } else { String::new() };
    Some(choose::choose_manual(&kept, &here, pick))
}

/// `save.chooseManual` (the manual save query's evaluate, can return; x0 the node): the slot written to the node's
/// output (the pick, else the game's rule over N), with the game's notice of a changed value, and the function returns.
pub fn on_choose_manual(cx: &mut SiteCx<'_, '_>) -> i32 {
    if !config::on() {
        return 0;
    }
    let g = cx.guest();
    let node = g.x(0);
    let mgr = caption_manager();
    if node == 0 || !ready(mgr) {
        return 0; // (the game's function answers 0 then)
    }
    let out = mem::read::<u64>(node, l::QUERY_OUT).unwrap_or(0);
    let dst = out & !3;
    if dst == 0 {
        return 0;
    }
    let n = config::slot_count() as usize;
    let Some(value) = manual_choice(mgr, n, picked(), || place_now(g, frame(g))) else { return 0 };
    if out & 2 != 0 && mem::read::<u32>(dst, 0) != Some(value as u32) {
        // (the game's notice of a changed value: its TLS word's top bit, set again)
        if let Some(owner) = mem::read_ptr(Location::saves_noticeOwner.addr(), 0).filter(|o| *o != 0) {
            // (nn::os's GetTlsValue and SetTlsValue, as the game calls them: the calling thread's slot)
            let tls = mem::read::<u32>(owner, l::NOTICE_TLS).unwrap_or(0);
            if host_sys::thread::tls_get(tls) >> 31 & 1 != 0 {
                host_sys::thread::tls_set(tls, l::NOTICE_SET);
            }
        }
    }
    if !mem::write::<u32>(dst, 0, value as u32) {
        return 0;
    }
    1
}

// ---- after a save, and the cards

/// The record a save into `slot` refreshes, of the first `num` places of an array: the usable one that holds the slot,
/// else an unused record in the destination slot’s heap pool, else the first unused one; `None` when there is none.
fn refresh_record(ptrs: u64, num: u64, slot: u32) -> Option<u64> {
    let place = |i: u64| mem::read_ptr(ptrs, 8 * i).unwrap_or(0);
    let usable = |r: u64| mem::read::<u8>(r, l::REC_USABLE).unwrap_or(0) & 1 != 0;
    let heaped = u64::from(slot) < (0..num).map(place).filter(|&r| has_caption_heap(r)).count() as u64;
    (0..num)
        .map(place)
        .find(|&r| r != 0 && usable(r) && mem::read::<u32>(r, l::REC_SLOT) == Some(slot))
        .or_else(|| (0..num).map(place).find(|&r| r != 0 && has_caption_heap(r) == heaped && !usable(r)))
        .or_else(|| (0..num).map(place).find(|&r| r != 0 && !usable(r)))
}

/// `save.captionRefresh` (the refresh's entry, can return; x0 points at the slot just saved): the game looks for that
/// slot's record among the first 6 places only, else the first unused one; past 6 it refreshed a null record. Done
/// here over all N: the record found refreshed, the latest slot set, the arrays sorted again, and "a save exists".
pub fn on_caption_refresh(cx: &mut SiteCx<'_, '_>) -> i32 {
    let n = config::made_for();
    if n == 0 {
        return 0;
    }
    let g = cx.guest();
    let at = g.x(0);
    let mgr = caption_manager();
    let (Some(slot), true) = (mem::read::<u32>(at, 0), mgr != 0) else { return 0 };
    let Some((num, ptrs)) = active_array(mgr) else { return 0 };
    let num = u64::from(num).min(n as u64);
    let rec = refresh_record(ptrs, num, slot);
    let Some(rec) = rec else {
        log::say(format!(
            "save slots: no caption record for slot_{slot:02} after its save ({num} places): its card is not refreshed"
        ));
        return 1;
    };
    // (the slot, as the game passes it on to the record's re-init, which writes it into the record's +4)
    let _ = call::at(g, Location::saves_recordRefresh, &[rec, u64::from(slot)]);
    let rec_slot = u64::from(mem::read::<u32>(rec, l::REC_SLOT).unwrap_or(slot));
    let _ = call::at(g, Location::saves_setLatest, &[mgr, rec_slot]);
    let _ = call::at(g, Location::saves_sortCaptions, &[mgr]);
    let _ = mem::write::<u8>(mgr, l::MGR_HAS_SAVE, 1);
    if mem::read::<u8>(mgr, l::MGR_MQ_MODE) == Some(1) {
        let _ = mem::write::<u8>(mgr, l::MGR_HAS_SAVE_MQ, 1);
    }
    1
}

/// `save.cardFill` (a save card's fill, x0 the card): its captures taken again when it is next drawn. Only with more
/// slots: 6 cards for 6 saves are never reused.
pub fn on_card_fill(cx: &mut SiteCx<'_, '_>) -> i32 {
    if config::made_for() == 0 {
        return cx.next();
    }
    let g = cx.guest();
    let card = g.x(0);
    let layout = if card != 0 { mem::read_ptr(card, l::CARD_LAYOUT).unwrap_or(0) } else { 0 };
    if layout != 0 {
        // (the call puts back the context's registers: the fill's arguments stay)
        let _ = call::at(g, Location::saves_rearmCaptures, &[layout]);
    }
    cx.next()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MGR: u64 = 0x8600_0000;
    const PTRS: u64 = MGR + 0x400;
    const RECS: u64 = 0x8601_0000;
    const STRIDE: u64 = 0x600;
    /// A record's address (record i of the boot's order), and its caption heap's (the first 13 made have one, #3509).
    const fn rec_at(i: u64) -> u64 {
        RECS + STRIDE * i
    }
    const HEAP: u64 = 0x8604_0000;
    const CAPTION_HEAP: u64 = 0x20;

    /// One caption record laid out: its slot, a caption heap or none, and its save (none, a manual save 0 or an
    /// autosave 1, saved in the year `age`: a larger one newer), the save's place under the place test (`protect`).
    #[derive(Clone, Copy)]
    struct Lay {
        slot: u32,
        heap: bool,
        save: Option<u8>,
        age: u32,
        protect: bool,
    }

    /// The game's record `i` at boot: slot i, a heap when i < 13, no save.
    fn boot(i: u32) -> Lay {
        Lay { slot: i, heap: i < 13, save: None, age: 0, protect: false }
    }

    /// A manager in its ready state, its normal array the records `lay` in that order (record `k` at [`rec_at`]`(k)`);
    /// no Master Quest record.
    fn manager(lay: &[Lay]) {
        host_sys::fake::reset();
        host_sys::fake::map(MGR, 0x5_0000);
        assert!(mem::write::<u8>(MGR, l::MGR_STATE, l::MGR_READY) && mem::write::<u8>(MGR, l::MGR_MQ_MODE, 0));
        assert!(mem::write::<u32>(MGR, l::MGR_NORMAL, lay.len() as u32));
        assert!(mem::write::<u32>(MGR, l::MGR_NORMAL + 4, lay.len() as u32));
        assert!(mem::write::<u64>(MGR, l::MGR_NORMAL + 8, PTRS) && mem::write::<u32>(MGR, l::MGR_MQ, 0));
        for (k, r) in lay.iter().enumerate() {
            let rec = rec_at(k as u64);
            assert!(mem::write::<u64>(PTRS, 8 * k as u64, rec) && mem::write::<u8>(rec, l::REC_STATE, l::REC_READY));
            assert!(mem::write::<u32>(rec, l::REC_SLOT, r.slot));
            assert!(mem::write::<u64>(rec, CAPTION_HEAP, if r.heap { HEAP + 0x100 * k as u64 } else { 0 }));
            assert!(mem::write::<u8>(rec, l::REC_USABLE, if r.save.is_some() { 0xff } else { 0xfc }));
            assert!(mem::write::<u8>(rec, l::REC_AUTOSAVE, r.save.unwrap_or(0)));
            assert!(mem::write::<u8>(rec, l::REC_FLAG_1435, u8::from(r.protect)));
            assert!(mem::write::<u32>(rec, l::REC_DATE, r.age));
        }
    }

    /// The autosave's slot over the manager as [`on_choose_auto`] reads it (50 slots, no date later than now).
    fn auto_slot(auto_limit: i32) -> i32 {
        let now = Now::default();
        auto_choice(MGR, 50, AutoReq::default(), &now, auto_limit, true, |_| Some(false)).expect("chosen").slot
    }

    #[test]
    fn protected_autosave_refresh_leaves_the_manual_heap_free() {
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for slot in 0..12 {
            save_into(slot, 1, 2000, true);
        }
        let slot = u32::try_from(auto_slot(13)).unwrap();
        assert!(slot >= 13);
        let rec = refresh_record(PTRS, 50, slot).unwrap();
        assert!(!has_caption_heap(rec));
        assert!(mem::write::<u32>(rec, l::REC_SLOT, slot));
        assert!(mem::write::<u8>(rec, l::REC_USABLE, 0xff));
        assert!(mem::write::<u8>(rec, l::REC_AUTOSAVE, 1));
        let manual = manual_choice(MGR, 50, -1, || Some(String::new())).unwrap();
        assert_eq!(manual, 12);
        assert!(has_caption_heap(refresh_record(PTRS, 50, manual as u32).unwrap()));
    }

    #[test]
    fn full_overflow_cannot_take_the_first_manual_caption() {
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for slot in 0..12 {
            save_into(slot, 1, 2000, true);
        }
        for slot in 13..50 {
            save_into(slot, 0, 2001, false);
        }
        assert_eq!(auto_slot(13), -1, "no replaceable auto or free overflow record");
        assert_eq!(manual_choice(MGR, 50, -1, || None), Some(12));
        assert!(has_caption_heap(refresh_record(PTRS, 50, 12).unwrap()));
        save_into(37, 1, 1999, false);
        assert_eq!(auto_slot(40), 37, "an eligible overflow autosave still rotates");
        save_into(5, 1, 1998, false);
        assert_eq!(auto_slot(13), 5, "an eligible visible autosave still rotates");
    }

    #[test]
    fn ordinary_save_preserves_hidden_manual_saves() {
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for slot in 0..15 {
            save_into(slot, u8::from(slot < 13), 2000, false);
        }
        assert_eq!(manual_choice(MGR, 50, -1, || None), Some(15));
        for slot in 15..50 {
            save_into(slot, 0, 2001, false);
        }
        assert_eq!(manual_choice(MGR, 50, -1, || None), Some(-1));
        assert_eq!(manual_choice(MGR, 50, 14, || None), Some(14));
    }

    #[test]
    fn overflow_autosaves_count_toward_the_limit() {
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for slot in 13..19 {
            save_into(slot, 1, 2000 + slot as u32, false);
        }
        assert_eq!(auto_slot(6), 13);
    }

    /// #3509: 10 manual saves and 3 autosaves in the 13 records with a caption heap (made before), 37 records without
    /// one unused: the autosave takes an autosave's slot, not a record without a heap.
    #[test]
    fn an_autosave_never_goes_into_a_record_without_a_caption_heap() {
        let lay: Vec<Lay> = (0..50)
            .map(|i| match i {
                0..10 => Lay { save: Some(0), age: 2000 + i, ..boot(i) },
                10..13 => Lay { save: Some(1), age: 2000 + i, ..boot(i) },
                _ => boot(i),
            })
            .collect();
        manager(&lay);
        let slot = auto_slot(6);
        assert!(
            (0..13).contains(&slot),
            "the autosave went into slot {slot}, whose record has no caption heap: a blank card (#3509)"
        );
        assert_eq!(slot, 10, "the oldest autosave's, as with every slot held");
    }

    /// #3509: a manual save with no pick (the game's own confirm) goes over the first manual save in the array, the
    /// newest: one made before in a record without a caption heap is passed over for one with a heap.
    #[test]
    fn a_manual_save_never_goes_into_a_record_without_a_caption_heap() {
        let mut lay = vec![Lay { save: Some(0), age: 2030, ..boot(20) }];
        lay.extend((0..13).map(|i| Lay { save: Some(if i < 7 { 0 } else { 1 }), age: 2000 + i, ..boot(i) }));
        lay.extend((13..50).filter(|&i| i != 20).map(boot));
        manager(&lay);
        let slot = manual_choice(MGR, 50, -1, || Some(String::new())).unwrap();
        assert!(
            (0..13).contains(&slot),
            "the manual save went over slot {slot}, whose record has no caption heap: a blank card (#3509)"
        );
    }

    /// #3509: after a save into a slot no record holds, the refresh takes an unused record with a caption heap before
    /// one without, whatever their order in the array (here a record without a heap first).
    #[test]
    fn the_refresh_after_a_new_save_takes_a_record_with_a_caption_heap() {
        let mut lay: Vec<Lay> = (0..12).map(|i| Lay { save: Some(0), age: 2000 + i, ..boot(i) }).collect();
        lay.push(boot(13));
        lay.push(boot(12));
        lay.extend((14..50).map(boot));
        manager(&lay);
        assert_eq!(refresh_record(PTRS, 50, 3), Some(rec_at(3)), "a slot's own usable record");
        let rec = refresh_record(PTRS, 50, 12).expect("a record");
        assert_eq!(
            rec,
            rec_at(13),
            "the save into slot 12 refreshed the record at {rec:#x}, which has no caption heap: a blank card (#3509)"
        );
    }

    /// #3509's stopgap: manual saves made before hold all 13 slots with a heap, no autosave among them: the autosave
    /// still goes somewhere (past them, a blank card, as before), never nowhere.
    #[test]
    fn an_autosave_is_written_when_manual_saves_hold_every_slot_with_a_caption_heap() {
        let lay: Vec<Lay> =
            (0..50).map(|i| if i < 13 { Lay { save: Some(0), age: 2000 + i, ..boot(i) } } else { boot(i) }).collect();
        manager(&lay);
        assert_eq!(auto_slot(6), 13, "no slot with a heap fits: the autosave goes where it went, not nowhere (-1)");
        // every one of the 50 held by a manual save: none, as before
        let all: Vec<Lay> = (0..50).map(|i| Lay { save: Some(0), age: 2000 + i, ..boot(i) }).collect();
        manager(&all);
        assert_eq!(auto_slot(6), -1);
    }

    /// #3509: the fallback past the slots with a heap is for the cap alone. The autosaves are all there and the game's
    /// own rules refuse every one (a full list, each place-protected with the same-place rule off: `full_auto`): the
    /// game writes no autosave, and the fallback must not write one into a record without a heap (a blank card)
    /// instead.
    #[test]
    fn an_autosave_is_not_written_when_the_game_itself_refuses_it() {
        let lay: Vec<Lay> = (0..50)
            .map(|i| match i {
                0..7 => Lay { save: Some(0), age: 2000 + i, ..boot(i) },
                7..13 => Lay { save: Some(1), age: 2000 + i, protect: true, ..boot(i) },
                _ => boot(i),
            })
            .collect();
        manager(&lay);
        assert_eq!(
            auto_slot(6),
            -1,
            "the game's own rules refused the autosave: none is written, not a blank card past the heaps (#3509)"
        );
        // (manual saves hold every slot with a heap and no autosave is among them: the cap is the reason, and it goes
        // where it went, blank, so that autosaving never stops)
        let lay: Vec<Lay> =
            (0..50).map(|i| if i < 13 { Lay { save: Some(0), age: 2000 + i, ..boot(i) } } else { boot(i) }).collect();
        manager(&lay);
        assert_eq!(auto_slot(6), 13);
    }

    #[test]
    fn save_as_new_leaves_the_autosaves_their_room() {
        // 13 of 50 with a heap, 6 autosaves kept: 7 manual saves at most
        assert!(keeps_autosave_room(6, 13, 50, 6) && !keeps_autosave_room(7, 13, 50, 6));
        // more autosaves kept than slots with a heap: one manual save at most
        assert!(keeps_autosave_room(0, 13, 50, 13) && !keeps_autosave_room(1, 13, 50, 13));
        assert!(!keeps_autosave_room(1, 13, 50, 40));
        // none kept (no such setting, the slider's least is 1): every slot with a heap
        assert!(keeps_autosave_room(12, 13, 50, 0) && keeps_autosave_room(12, 13, 50, -3));
        // one slot with a heap: its one manual save
        assert!(keeps_autosave_room(0, 1, 50, 6) && !keeps_autosave_room(1, 1, 50, 6));
        // no record with a heap (Master Quest beside 50 normal ones), or all of them: no limit here
        assert!(keeps_autosave_room(49, 0, 50, 6) && keeps_autosave_room(49, 50, 50, 6));
        assert!(keeps_autosave_room(5, 6, 6, 6), "the game's own 6");
    }

    /// #3509: a fresh quest, Save as New as often as the list lets it, autosaves between: every autosave finds a slot
    /// with a caption heap, whatever the autosaves kept.
    #[test]
    fn a_fresh_quest_always_has_a_slot_with_a_caption_heap_for_its_autosave() {
        use crate::menu::{ListRec, entries_with};
        for limit in [1, 2, 6, 12, 13, 40, 49] {
            let mut recs: Vec<Rec> = (0..50).map(|slot| Rec { slot, ..Rec::default() }).collect();
            let at: Vec<u64> = (0..50).collect();
            let now = Now::default();
            for step in 0..400u32 {
                let date = [2000 + step, 0, 0, 0, 0, 0];
                if step % 3 != 2 {
                    let list: Vec<ListRec> = recs
                        .iter()
                        .map(|r| ListRec { slot: r.slot, usable: r.usable, autosave: r.autosave, caption: r.slot < 13 })
                        .collect();
                    let new = entries_with(&list, limit).1;
                    if new >= 0 {
                        recs[new as usize] = Rec { slot: new, usable: true, date, ..Rec::default() };
                    }
                    continue;
                }
                let (kept, _) = within_room(recs.clone(), at.clone(), 13);
                let slot = choose::choose_auto(&kept, AutoReq::default(), &now, limit as usize, true);
                assert!((0..13).contains(&slot), "autosaves kept {limit}, step {step}: the autosave's slot {slot}");
                recs[slot as usize] = Rec { slot, usable: true, autosave: 1, date, ..Rec::default() };
            }
            let manual = recs.iter().filter(|r| r.usable && r.autosave != 1).count();
            assert_eq!(manual, 13 - limit.min(12) as usize, "autosaves kept {limit}: the manual saves made");
        }
    }

    /// #3509's stopgap: an overwrite refreshes the slot's own record, a heap or none (a save made before), and the
    /// refresh takes an unused record without a heap only when none with one is left.
    #[test]
    fn the_refresh_falls_back_to_a_record_without_a_caption_heap() {
        let mut lay: Vec<Lay> = (0..13).map(|i| Lay { save: Some(0), age: 2000 + i, ..boot(i) }).collect();
        lay.push(Lay { save: Some(0), age: 1999, ..boot(20) });
        lay.extend((13..50).filter(|&i| i != 20).map(boot));
        manager(&lay);
        assert_eq!(refresh_record(PTRS, 50, 20), Some(rec_at(13)), "slot 20's own record, saved over");
        assert_eq!(refresh_record(PTRS, 50, 14), Some(rec_at(14)), "every one with a heap held: the first unused");
    }

    /// #3509: `within_room` keeps the slots numbered `0..room` while `has_free` (and the Save's list) look at each
    /// record's own heap. They agree while the game gives the first `room` records a heap and record i holds slot i at
    /// load, which it does; laid out so that they disagree, each view stays its own: a slot below `room` stays in the
    /// choosers' view without a heap, and a heap at a slot past `room` is no slot of theirs (it is `has_free`'s).
    #[test]
    fn the_two_views_of_a_slot_agree_only_while_the_heap_follows_its_number() {
        // (heaps on the records of slots 0..9 and 40: `room` counts 11; no save anywhere, so the autosave count does
        // not matter to the room check)
        let lay: Vec<Lay> = (0..50).map(|i| Lay { heap: i < 10 || i == 40, age: 2000 + i, ..boot(i) }).collect();
        manager(&lay);
        assert_eq!(caption_room(MGR), Some(11), "the heaps counted, wherever their slots are");
        let (recs, at) = read_records(MGR, 50);
        let (capped, _) = within_room(recs, at, 11);
        assert_eq!(capped.len(), 11);
        assert!(
            capped.iter().any(|r| r.slot == 10),
            "slot 10 is below the count: the choosers see it, though its record has no heap"
        );
        assert!(
            !capped.iter().any(|r| r.slot == 40),
            "slot 40's record has a heap, but its number is past the count: not the choosers'"
        );
        assert_eq!(
            has_free(MGR),
            Some(true),
            "has_free goes by the heap: the free record of slot 40 is a slot for one"
        );
    }

    #[test]
    fn a_place_string_is_cut_as_the_game_cuts_it() {
        host_sys::fake::reset();
        host_sys::fake::map(0x8400_0000, 0x1000);
        assert!(mem::write_bytes(0x8400_0000, 0, b"Kakariko Village\0"));
        assert_eq!(read_string(0x8400_0000, 0x80), "Kakariko Village");
        assert_eq!(read_string(0x8400_0000, 5), "Kaka", "its last byte the NUL");
        assert_eq!(read_string(0x8400_0000, -1), "Kakariko Village", "a capacity of none: to the NUL");
        assert_eq!(read_string(0, 0x80), "", "no string");
    }

    #[test]
    fn the_choosers_keep_to_the_slots_with_a_caption_heap() {
        // 50 slots, the first 13 with a heap (#3509): 13 manual saves in them, the rest unused
        let rec = |slot: i32, usable: bool, autosave: u8| Rec { slot, usable, autosave, ..Rec::default() };
        let recs: Vec<Rec> = (0..50).map(|s| rec(s, s < 13, 0)).collect();
        let at: Vec<u64> = (0..50).map(|s| 0x1000 + s).collect();
        let now = Now::default();
        let req = AutoReq::default();
        assert_eq!(choose::choose_auto(&recs, req, &now, 6, true), 13, "as read: a slot past the heaps");
        let (capped, capped_at) = within_room(recs.clone(), at.clone(), 13);
        assert_eq!(capped.len(), 13);
        assert_eq!(capped_at[4], 0x1004, "each record's address kept beside it");
        assert_eq!(choose::choose_manual(&capped, "", -1), 0, "the first manual save in the array's order");
        assert_eq!(choose::choose_auto(&capped, req, &now, 6, true), -1, "every slot with a heap held: none");
        // an autosave among them: the autosave is replaced, as with every slot held
        let mut with_auto = recs.clone();
        with_auto[7].autosave = 1;
        let (capped, _) = within_room(with_auto, at.clone(), 13);
        assert_eq!(choose::choose_auto(&capped, req, &now, 6, true), 7);
        // one slot with a heap free: it, also when the array's order is not the slots'
        let mut free = recs.clone();
        free[12].usable = false;
        free.reverse();
        let (capped, _) = within_room(free, at.clone(), 13);
        assert_eq!(capped[0].slot, 12, "the array's order kept");
        assert_eq!(choose::choose_auto(&capped, req, &now, 6, true), 12);
        assert_eq!(choose::choose_manual(&capped, "", -1), 11, "the newest manual save, first in the array");
        // a slot no record is read for: an unused one in its place, after the others
        let mut gap = recs.clone();
        (gap[12].slot, gap[12].usable) = (40, false);
        let (capped, capped_at) = within_room(gap, at.clone(), 13);
        assert_eq!((capped.len(), capped[12].slot, capped[12].usable, capped_at[12]), (13, 12, false, 0));
        // no record with a heap (Master Quest beside 50 normal ones), or all of them: as read
        assert_eq!(within_room(recs.clone(), at.clone(), 0).0, recs);
        assert_eq!(within_room(recs.clone(), at, 50).0, recs);
    }

    #[test]
    fn the_pick_is_kept_until_set_again() {
        set_picked(7);
        assert_eq!(picked(), 7);
        assert_eq!(picked(), 7, "asked twice for one save");
        set_picked(-3);
        assert_eq!(picked(), -1, "a negative pick is none");
    }

    /// A save written into the record of `slot` as the game leaves it at boot (record i, slot i): an autosave (1) or a
    /// manual save (0), saved in the year `age`, its place under the place test or not (`protect`; the current place
    /// is empty, so every such record is protected).
    fn save_into(slot: i32, save: u8, age: u32, protect: bool) {
        let rec = rec_at(slot as u64);
        assert!(mem::write::<u8>(rec, l::REC_USABLE, 0xff) && mem::write::<u8>(rec, l::REC_AUTOSAVE, save));
        assert!(mem::write::<u8>(rec, l::REC_FLAG_1435, u8::from(protect)) && mem::write::<u32>(rec, l::REC_DATE, age));
    }

    /// Whether the record of `slot` holds an autosave.
    fn holds_autosave(slot: i32) -> bool {
        let rec = rec_at(slot as u64);
        mem::read::<u8>(rec, l::REC_USABLE).is_some_and(|u| u & 1 != 0)
            && mem::read::<u8>(rec, l::REC_AUTOSAVE) == Some(1)
    }

    /// #3509: a fresh quest played on autosaves alone before its first manual save. However many autosaves are kept,
    /// they leave one slot with a caption heap free, and the first manual save (the game's own confirm, no pick) goes
    /// into it: never past the slots with a heap (a blank card), never over an autosave.
    #[test]
    fn autosaves_alone_leave_the_first_manual_save_a_slot_with_a_caption_heap() {
        for protect in [false, true] {
            for limit in [6, 12, 13, 40] {
                manager(&(0..50).map(boot).collect::<Vec<_>>());
                for step in 0..60u32 {
                    let slot = auto_slot(limit);
                    if slot < 0 {
                        continue; // (every autosave protected at a full list: the game writes none either)
                    }
                    if !protect {
                        assert!(
                            (0..13).contains(&slot),
                            "autosaves kept {limit}, step {step}: an autosave into slot {slot}, which has no caption \
                             heap: a blank card (#3509)"
                        );
                    }
                    save_into(slot, 1, 2000 + step, protect);
                }
                let slot = manual_choice(MGR, 50, -1, || Some(String::new())).unwrap();
                assert!(
                    (0..13).contains(&slot),
                    "autosaves kept {limit} (protected: {protect}): the first manual save into slot {slot}, which has \
                     no caption heap: a blank card (#3509)"
                );
                assert!(
                    !holds_autosave(slot),
                    "autosaves kept {limit} (protected: {protect}): the first manual save over the autosave in slot \
                     {slot}: the slot left for it was taken"
                );
            }
        }
    }

    /// #3509: autosaves made before hold every slot with a caption heap (a run without the cap, or more autosaves
    /// kept than those slots): an ordinary Save (no pick) never saves over one of them unasked. It goes where the game
    /// sent it before, the first slot no save holds.
    #[test]
    fn an_ordinary_save_never_replaces_an_autosave_unasked() {
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for s in 0..13 {
            save_into(s, 1, 2000 + s as u32, false);
        }
        let slot = manual_choice(MGR, 50, -1, || Some(String::new())).unwrap();
        assert!(!holds_autosave(slot), "the manual save went over the autosave in slot {slot} with no choice asked");
        assert_eq!(slot, 13, "where the game sent it before: the first slot no save holds");
    }

    /// #3509: the cap on the slots with a caption heap never keeps an autosave the game would write. Eight manual
    /// saves and five autosaves hold the 13 slots with a heap, six autosaves kept and all five protected by the place
    /// rule: below their limit, the game writes the autosave into the first free slot (13, past the heaps, blank, as
    /// before). Six of them at the limit: the game's own rules refuse it, and none is written.
    #[test]
    fn an_autosave_below_its_limit_is_written_where_the_game_writes_it() {
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for s in 0..13 {
            save_into(s, u8::from(s >= 8), 2000 + s as u32, s >= 8);
        }
        assert_eq!(auto_slot(6), 13, "five protected autosaves of six kept: the game writes this one, so must we");
        manager(&(0..50).map(boot).collect::<Vec<_>>());
        for s in 0..13 {
            save_into(s, u8::from(s >= 7), 2000 + s as u32, s >= 7);
        }
        assert_eq!(auto_slot(6), -1, "six protected autosaves of six kept: the game writes none, nor do we");
    }
}
