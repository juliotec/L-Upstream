//! The game's state as a whole: what the game is doing, the map, Link's age, the time of day, whether a map loads or
//! an event plays. The control bridge's samples and the mods' `game.state()` read here.
//!
//! Made for the acquire phase (the main thread, between its frames) and cheap enough for every frame there: a few
//! bounded guest reads (the flags', [`crate::flags`], and EventMgr's) and no lock, no allocation but the map's name,
//! no call into the game. Every read is bounded, never a fault, so any thread may call it.
//!
//! What may be mid-update: the game's background threads (actor create and delete, loading, placement) run through
//! the acquire phase, and that the job workers have joined there is not proven. A map change writes
//! `Sequence_CurrentBanc`, `Sequence_IsLoadingBanc` and EventMgr from those threads, so one read can hold the old
//! map's name with the new load's flag, or the reverse, for a frame: each field is as the game left it at its read,
//! never torn within a field (a String64's text is copied whole and ended; a Bool is one byte; EventMgr's pointer is 8
//! bytes). A field that cannot be read (outside the guest window, a flag the build does not have, a table being
//! resized) is `None`, never a guess.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicI64, Ordering};

use game_api::StateGame;
use game_api::state::MapEvent;
pub use game_api::state::{Mode, State};
use game_sites::MainThread;

use crate::flags::GameData;
use crate::layout::state as layout;
use crate::locations::Location;
use crate::{mem, watch};

/// Link updated within this long (ns of the host's clock): he is in play.
pub const PLAYER_PRESENT_NS: i64 = 250_000_000;
/// Within this long of Link's last update, a map is still loaded (a built-in mod's status keeps the place this long);
/// for as long as the game is held still by a pause, too.
pub const IN_MAP_NS: i64 = 90_000_000_000;

/// After a hold of the game ends ([`read`]'s `held`), how long a map whose Link has not updated for [`IN_MAP_NS`] still
/// reads as loaded: Link's update starts again a frame or a few later. The title's screen ends the wait at once.
pub const RESUME_NS: i64 = 2_000_000_000;

/// The time of day by the world's clock, 0 up to 24 (`game_state_hours`): `None` when not read.
#[must_use]
pub fn hours() -> Option<f64> {
    let aligned = |p: u64| (p != 0 && p & 7 == 0).then_some(p);
    let holder = mem::read::<u64>(Location::state_world.addr(), 0)?;
    let world = aligned(mem::read::<u64>(holder, 0)?)?;
    let clock = aligned(layout::WORLD_CLOCK.read(world)?)?;
    let vtable = layout::CLOCK_VTABLE.read(clock)?;
    let method = layout::CLOCK_TIME_METHOD.read(vtable)?;
    let expected = Location::state_worldClockTime.addr();
    if expected == 0 || method != expected {
        return None;
    }
    let record = aligned(layout::CLOCK_RECORD.read(clock)?)?;
    let flags = layout::RECORD_FLAGS.read(record)?;
    let seconds =
        if flags & layout::RECORD_LATE_BIT != 0 { layout::RECORD_SECONDS_LATE } else { layout::RECORD_SECONDS };
    Some(hours_of(seconds.read(record)?))
}

/// Seconds since midnight as hours: the query takes them modulo a day, as here.
fn hours_of(seconds: i32) -> f64 {
    const DAY: i64 = 86_400;
    i64::from(seconds).rem_euclid(DAY) as f64 / 3600.0
}

/// The map (`game_state_map`): the game's own name, `Some("")` when the flag holds none, `None` when not read.
#[must_use]
pub fn map(mgr: GameData) -> Option<String> {
    mgr.text(layout::FLAG_CURRENT_BANC)
}

/// The map a map change was asked for (`game_state_reserved_map`): GameSystemActor's ReserveBancChange, which every
/// change's event calls (an entrance, a warp, the host's own teleport and the mods' travel). `Some("")` when none is
/// reserved, `None` when not read.
#[must_use]
pub fn reserved_map(mgr: GameData) -> Option<String> {
    mgr.text(layout::FLAG_RESERVED_BANC)
}

/// Whether a map loads (`game_state_loading`), `None` when not read.
#[must_use]
pub fn loading(mgr: GameData) -> Option<bool> {
    mgr.bool(layout::FLAG_LOADING_BANC)
}

/// Whether Link is the child (`game_state_child`), `None` when not read.
#[must_use]
pub fn child(mgr: GameData) -> Option<bool> {
    mgr.bool(layout::FLAG_CHILDHOOD)
}

/// Whether an event plays (`game_state_event`): EventMgr's event, `None` when not read.
#[must_use]
pub fn event() -> Option<bool> {
    let holder = mem::read::<u64>(Location::state_eventMgr.addr(), 0)?;
    let events = mem::read::<u64>(holder, 0)?;
    layout::EVENTMGR_EVENT.read(events).map(|e| e != 0)
}

/// Non-faulting copy variant of [`event`] safe to call from non-game threads.
#[must_use]
pub fn event_copied() -> Option<bool> {
    let holder = mem::copy::<u64>(Location::state_eventMgr.addr(), 0).filter(|&p| p != 0 && p & 7 == 0)?;
    let events = mem::copy::<u64>(holder, 0).filter(|&p| p != 0 && p & 7 == 0)?;
    layout::EVENTMGR_EVENT.copy(events).map(|e| e != 0)
}

/// Whether an event (a conversation, a cutscene) is running: the event manager has an active event, the field the
/// game's `SeqQueryIsEventRunning` reads. No event manager reads as none (Sprint and walk's walk holds still then).
#[must_use]
pub fn event_running() -> bool {
    event() == Some(true)
}

/// Whether Link is playing or in an event now ([`Mode::Play`] or [`Mode::Movie`], the map not read): what changes in the
/// save then is mostly the player's doing: a save loaded from the title writes its flags before Link's update first
/// runs, and a map's load while it loads (one loaded from the pause menu writes them in play, after its map's load).
#[must_use]
pub fn in_play(mgr: GameData) -> bool {
    let since = crate::player::seen_ns().map(|seen| host_sys::time::now_ns() - seen);
    // (a pause is no play, held or not: the held read is [`held_still`], for [`read`]'s mode, and left out here.)
    matches!(
        mode_of(true, since, loading(mgr) == Some(true), event() == Some(true), crate::video::movie_playing(), false),
        Mode::Play | Mode::Movie
    )
}

/// The pause types that hold the game still for [`read`]'s mode: its own pause (its pause menu, the game over screen:
/// [`crate::pause::MENU_TYPES`]) and a mod's (`DebugPause`).
const HOLDING: u32 = crate::pause::MENU_TYPES | crate::pause::PauseType::Debug.bit();

/// When the game was last seen held still ([`held_still`]; ns of the host's clock, 0: not since the title showed).
static HELD_NS: AtomicI64 = AtomicI64::new(0);

/// Whether the game is held still, as [`mode_of`]'s `held`, with a map (`has_map`) whose Link last updated
/// `since_seen` ago, at `now`: [`held_by`] with the title's screen, the game's pause manager and the pause screen.
fn held_still(has_map: bool, since_seen: Option<i64>, now: i64) -> bool {
    held_by(
        has_map,
        since_seen,
        now,
        &HELD_NS,
        crate::menus::title_seen_ns,
        crate::pause::types,
        crate::menus::pause_up,
    )
}

/// [`held_still`] by its parts, in this order. Read only for a map whose Link has not updated for [`IN_MAP_NS`] less
/// [`RESUME_NS`]: before, a pause decides nothing, and nothing is read at every state read. Then the title: its screen
/// or the file select seen since Link's last update (`title_seen`, when it last updated: [`crate::menus::title_seen_ns`])
/// holds nothing, whatever the pause manager holds (back at the title from the game over screen, its pause stays set),
/// and ends a wait after a hold. A latch, not "up lately": the title's movie may stop its screen's updates. Then held
/// by a [`HOLDING`] type of the pause manager's (`types`, [`crate::pause::types`]), or where the manager cannot be
/// read, by the pause screen updated lately (`pause_screen`, the pause menu's own, not a panel's page); or let go less
/// than [`RESUME_NS`] ago (`last`: when it was last seen held) while Link's update has not started again.
fn held_by(
    has_map: bool,
    since_seen: Option<i64>,
    now: i64,
    last: &AtomicI64,
    title_seen: impl FnOnce() -> Option<i64>,
    types: impl FnOnce() -> Option<u32>,
    pause_screen: impl FnOnce() -> bool,
) -> bool {
    let Some(since) = since_seen.filter(|&since| has_map && since >= IN_MAP_NS - RESUME_NS) else {
        return false;
    };
    if title_seen().is_some_and(|at| at > now - since) {
        // (the title's screen since Link's last update: no save Link comes back to)
        last.store(0, Ordering::Relaxed);
        return false;
    }
    if types().map_or_else(pause_screen, |held| held & HOLDING != 0) {
        last.fetch_max(now, Ordering::Relaxed);
        return true;
    }
    let at = last.load(Ordering::Relaxed);
    at != 0 && (0..RESUME_NS).contains(&(now - at))
}

/// The mode by the host's rules, in this order: the title (no map, Link never updated, or not for [`IN_MAP_NS`] while
/// the game is not `held` still: [`held_still`], where the title's screen seen since comes first), a load, an event,
/// play (Link updated within [`PLAYER_PRESENT_NS`]), a movie, else paused. (Link does not update while the pause menu
/// is up, and a player may keep it up for minutes: #2980.) So paused is inferred: any other stop of Link's update reads
/// paused too, and back at the title it does until [`IN_MAP_NS`] has passed.
fn mode_of(has_map: bool, since_seen: Option<i64>, loading: bool, event: bool, movie: bool, held: bool) -> Mode {
    match since_seen {
        Some(since) if has_map && (since < IN_MAP_NS || held) => {
            if loading {
                Mode::Loading
            } else if event {
                Mode::Movie
            } else if since < PLAYER_PRESENT_NS {
                Mode::Play
            } else if movie {
                Mode::Movie
            } else {
                Mode::Paused
            }
        }
        _ => Mode::Title,
    }
}

/// The state now (`game_state_read`): `None` before the game's flags exist (the first frames: the title, nothing
/// read). On the title the map, the age and the time of day are left out (the flags keep the last save's, which are
/// not now's).
#[must_use]
pub fn read() -> Option<State> {
    let mgr = GameData::current()?;
    let mut s = State {
        map: map(mgr).filter(|m| !m.is_empty()),
        child: child(mgr),
        loading: loading(mgr),
        event: event(),
        hours: hours(),
        ..State::default()
    };
    let now = host_sys::time::now_ns();
    let since = crate::player::seen_ns().map(|seen| now - seen);
    let held = held_still(s.map.is_some(), since, now);
    s.mode = mode_of(
        s.map.is_some(),
        since,
        s.loading == Some(true),
        s.event == Some(true),
        crate::video::movie_playing(),
        held,
    );
    if s.mode == Mode::Title {
        s.map = None;
        s.child = None;
        s.hours = None;
    }
    Some(s)
}

/// Whether the player is at the title, for what ends with a playthrough (the mods' save data): the title's screen or the
/// file select seen since Link's last update, or Link not updated yet in this run. `None` before the game's flags exist.
///
/// Not [`Mode::Title`], which is also said of a game with no map, as in every load, and of one whose Link has not updated
/// for [`IN_MAP_NS`]: the end of a save's load from a pause menu open that long, a long scene, a PC back from sleep.
/// Every new game and every load from the title passes one of these two screens, and neither updates in a load, in play
/// or in the pause menu ([`crate::layout::menus::TITLE_SCREEN_VTABLE`]). So it holds from the title's first frame to
/// Link's first update in the save or the new game, however long the load takes.
#[must_use]
pub fn at_title() -> Option<bool> {
    GameData::current()?;
    let link = crate::player::seen_ns();
    Some(link.is_none_or(|link| crate::menus::title_seen_ns().is_some_and(|title| title > link)))
}

/// The hash of the save caption's place.
static CAPTION_PLACE: LazyLock<u32> = LazyLock::new(|| crate::flags::hash(b"CaptionData.LocationName"));

/// Whether Link is in play: his update recent, and no game menu, title or ocarina staff up.
fn play_of(updated: bool, menu: bool, title: bool, note_wait: crate::video::NoteWait) -> bool {
    updated && !menu && !title && note_wait != crate::video::NoteWait::Buttons
}

impl StateGame for crate::Game {
    fn read(&self) -> Option<State> {
        read()
    }
    fn at_title(&self) -> Option<bool> {
        at_title()
    }
    fn saved_place(&self) -> Option<String> {
        GameData::current()?.text(*CAPTION_PLACE)
    }
    fn watch_maps(&self, main: &MainThread, on: bool) {
        watch::maps(main, on);
    }
    fn take_map_events(&self, main: &MainThread) -> Vec<MapEvent> {
        watch::maps_poll(main)
    }
    fn map_loading(&self, main: &MainThread) -> bool {
        watch::maps_loading(main)
    }
    fn watch_saves(&self, on: bool) {
        watch::saves(on);
    }
    fn take_saves(&self) -> u32 {
        watch::saves_take()
    }
    /// Link's update ran in the last quarter second, and none of the game's menus (the pause menu, its pages), the title
    /// screen, the file select or the ocarina's wait for its notes is up: the screens drawn over the world keep their
    /// own left and right.
    fn in_play(&self) -> bool {
        // (his update's own record, `game_player_seen`: a fake game's is its thread's)
        let updated =
            crate::player::seen_ns().is_some_and(|t| host_sys::time::now_ns() - t < crate::session::PLAYER_SEEN_NS);
        play_of(updated, crate::menus::up_now(), crate::menus::title_up(), crate::video::note_wait())
    }
    fn menu_paused(&self) -> bool {
        crate::pause::types().is_some_and(|held| held & crate::pause::MENU_TYPES != 0)
    }
    fn set_hour(&self, hour: u8) -> bool {
        // (the Cheats page's Time of day)
        crate::debug::queue_action(crate::debug::HOUR_ACTION + i32::from(hour));
        true
    }
    fn hold(&self, main: &MainThread, on: bool) -> bool {
        crate::pause::hold(main, on)
    }
}

/// A game a load is seen in, for the tests of the crates above: its flags (the map, and whether one loads) and its pause
/// manager with `GamePause`'s count, in the stand-in host's memory.
#[cfg(any(test, feature = "fake"))]
pub mod fake {
    use host_sys::{call::CallResult, fake};

    use crate::layout::{flags, pause, state};
    use crate::locations::{Location, fake as locations};

    /// The game, its memory this test thread's.
    pub struct Game(());

    impl Game {
        const ROOT: u64 = 0x8600_0000;
        const FLAGS: u64 = Self::ROOT + 0x1000;
        const ENTRIES: u64 = Self::ROOT + 0x2000;
        const LOADING: u64 = Self::ENTRIES;
        const MAP: u64 = Self::ENTRIES + 0x200;
        const TEXT: u64 = Self::ROOT + 0x3000;
        const PAUSES: u64 = Self::ROOT + 0x4000;
        const PAUSE: u64 = Self::PAUSES + 0x100;

        /// The stand-in host's memory and this thread's locations made anew, with no map and nothing paused.
        #[must_use]
        #[expect(clippy::new_without_default, reason = "it resets the stand-in host")]
        pub fn new() -> Self {
            fake::reset();
            locations::reset();
            crate::menus::fake_title(None);
            fake::map(Self::ROOT, 0x5000);
            locations::set(Location::flags_manager, Self::ROOT);
            fake::write_u64(Self::ROOT, Self::ROOT + 8);
            fake::write_u64(Self::ROOT + 8, Self::FLAGS);
            for (container, flag, entry) in [
                (flags::BOOL, state::FLAG_LOADING_BANC, Self::LOADING),
                (flags::TEXT, state::FLAG_CURRENT_BANC, Self::MAP),
            ] {
                let header = Self::FLAGS + container.at;
                assert!(flags::HEADER_COUNT.write(header, 1) && flags::HEADER_SIZE.write(header, 1));
                assert!(flags::HEADER_ENTRIES.write(header, entry) && flags::HEADER_TABLE.write(header, entry + 0x180));
                fake::write_u32(entry + 0x180, flag);
            }
            fake::write_u64(Self::MAP + flags::TEXT.value, Self::TEXT);
            locations::set(Location::pause_manager, Self::ROOT + 0x20);
            fake::write_u64(Self::ROOT + 0x20, Self::PAUSES);
            assert!(pause::MGR_COUNT.write(Self::PAUSES, 1) && pause::MGR_ENTRIES.write(Self::PAUSES, Self::PAUSE));
            assert!(pause::ENTRY_HASH.write(Self::PAUSE, crate::flags::hash(b"GamePause")));
            for (location, addr) in [(Location::pause_request, 0x8100_0000), (Location::pause_release, 0x8100_0010)] {
                fake::add_function(addr, |_| CallResult::default());
                locations::set(location, addr);
            }
            Self(())
        }

        /// The map's name, ended by a 0 (`b"\0"`: no map).
        pub fn map(&self, name: &[u8]) {
            fake::write(Self::TEXT, name);
        }

        /// Whether a map loads.
        pub fn loading(&self, on: bool) {
            fake::write(Self::LOADING + flags::BOOL.value, &[u8::from(on)]);
        }

        /// The pause menu opened or closed.
        pub fn pause_menu(&self, up: bool) {
            assert!(pause::ENTRY_COUNT.write(Self::PAUSE, u32::from(up)));
        }

        /// Link's update, now.
        pub fn link_updates(&self) {
            crate::player::seen(Self::ROOT);
        }

        /// The title's screen last updated at `at` (`None`: never).
        pub fn title_screen(&self, at: Option<i64>) {
            crate::menus::fake_title(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locations::fake as locations;
    use host_sys::fake;

    #[test]
    fn the_mode_follows_the_hosts_rules_in_order() {
        const S: i64 = 1_000_000_000;
        assert_eq!(mode_of(false, Some(0), false, false, false, false), Mode::Title, "no map");
        assert_eq!(mode_of(true, None, false, false, false, false), Mode::Title, "Link never updated");
        assert_eq!(mode_of(true, Some(IN_MAP_NS), true, true, true, false), Mode::Title, "not for 90 s");
        assert_eq!(mode_of(true, Some(0), true, true, false, false), Mode::Loading, "a load first");
        assert_eq!(mode_of(true, Some(0), false, true, false, false), Mode::Movie, "an event next");
        assert_eq!(mode_of(true, Some(0), false, false, true, false), Mode::Play, "Link updated: play, a movie or not");
        assert_eq!(mode_of(true, Some(S), false, false, true, false), Mode::Movie, "not updated while a movie plays");
        assert_eq!(mode_of(true, Some(S), false, false, false, false), Mode::Paused);
        assert_eq!(mode_of(true, Some(PLAYER_PRESENT_NS - 1), false, false, false, false), Mode::Play);
    }

    /// In play: Link's update recent, and none of the screens drawn over the world up (the pause menu and its pages,
    /// the title and the file select, the ocarina's staff waiting for its buttons), each one alone enough to leave it.
    #[test]
    fn in_play_is_link_updated_with_no_menu_title_or_staff_up() {
        use crate::video::NoteWait;
        assert!(play_of(true, false, false, NoteWait::Off));
        assert!(play_of(true, false, false, NoteWait::Other), "a wait of an unknown kind is no staff of buttons");
        assert!(!play_of(false, false, false, NoteWait::Off), "Link not updated");
        assert!(!play_of(true, true, false, NoteWait::Off), "a game menu up");
        assert!(!play_of(true, false, true, NoteWait::Off), "the title or the file select up");
        assert!(!play_of(true, false, false, NoteWait::Buttons), "the ocarina's staff up");
        // (and what in_play reads: the screens the game noted)
        let _alone = crate::lock(&crate::menus::PAUSE_TESTS);
        crate::menus::forget_screens();
        fake::reset();
        fake::set_now(1);
        crate::player::seen(0);
        assert!(crate::Game.in_play(), "Link updated, nothing up");
        crate::menus::note_screen(crate::layout::menus::PAUSE_SCREEN_VTABLE);
        assert!(!crate::Game.in_play(), "the pause menu up");
        crate::menus::forget_screens();
        crate::menus::note_screen(crate::layout::menus::TITLE_SCREEN_VTABLE);
        assert!(!crate::Game.in_play(), "the title up");
        crate::menus::forget_screens();
        assert!(crate::Game.in_play());
    }

    #[test]
    fn a_pause_is_no_title_however_long_it_lasts() {
        // (Link does not update while the game's pause menu is up: a player who reads it, or the Insert menu over it,
        // for 90 s had the title, the Debug tab's inventory locked and its edits dropped (#2980), and the mods' save
        // data let go. The pause manager holds the pause for as long as it lasts, a frame late or not.)
        for since in [IN_MAP_NS, 10 * IN_MAP_NS] {
            assert_eq!(mode_of(true, Some(since), false, false, false, true), Mode::Paused, "{since} ns");
        }
        assert_eq!(
            mode_of(true, Some(IN_MAP_NS), false, false, false, false),
            Mode::Title,
            "the pause gone: the title"
        );
        assert_eq!(mode_of(false, Some(IN_MAP_NS), false, false, false, true), Mode::Title, "no map");
        assert_eq!(mode_of(true, None, false, false, false, true), Mode::Title, "Link never updated");
    }

    #[test]
    fn a_long_hold_let_go_is_no_title_while_link_starts_again() {
        // (A mod's game.pause(), or the pause menu, held 95 s, then let go: Link's update starts again a frame or so
        // later, and a read in between had the title, and the mods' save data let go with it. The wait is bounded,
        // and the title's screen ends it at once.)
        const S: i64 = 1_000_000_000;
        use crate::pause::PauseType;
        let last = AtomicI64::new(0);
        let at = 1_000 * S;
        // (Link last updated 95 s before `at`)
        // (`title`: when the title's screen last updated)
        let mode = |now: i64, types: u32, title: Option<i64>| {
            let since = Some(95 * S + now - at);
            let held =
                held_by(true, since, now, &last, || title, || Some(types), || unreachable!("the manager is read"));
            mode_of(true, since, false, false, false, held)
        };
        for t in [PauseType::Debug, PauseType::Game, PauseType::GameOver] {
            assert_eq!(mode(at, t.bit(), None), Mode::Paused, "{t:?} held");
        }
        assert_eq!(mode(at + S / 10, 0, None), Mode::Paused, "let go a moment ago, Link not updated yet");
        assert_eq!(mode(at + RESUME_NS - 1, 0, None), Mode::Paused);
        assert_eq!(mode(at + RESUME_NS, 0, None), Mode::Title, "Link never came back: the title");
        assert_eq!(mode(at + 3 * S, PauseType::Game.bit(), None), Mode::Paused);
        assert_eq!(
            mode(at + 3 * S + 1, 0, Some(at + 3 * S + 1)),
            Mode::Title,
            "the title's screen up: the title at once"
        );
        assert_eq!(mode(at + 3 * S + 2, 0, None), Mode::Title, "and the wait is over");
        let last = AtomicI64::new(0);
        let loading = PauseType::Loading.bit();
        assert!(!held_by(true, Some(95 * S), at, &last, || None, || Some(loading), || true), "a load holds nothing");
    }

    #[test]
    fn a_pause_left_counted_at_the_title_holds_nothing() {
        // (Link died, the game over screen stayed up past 90 s, then the title: the game keeps its game over pause
        // set at the title, so a read held by it never had the title. The Debug tab's inventory stayed unlocked and its
        // edit waiting reached the next save (#2980). The title's screen seen since Link's last update decides first;
        // its movie may stop the screen's updates, so it is when it was seen, not whether it is up.)
        const S: i64 = 1_000_000_000;
        use crate::pause::PauseType;
        use std::sync::atomic::Ordering;
        let game_over = PauseType::GameOver.bit();
        let last = AtomicI64::new(0);
        let at = 1_000 * S;
        // (Link last updated at `link`, the title's screen at `title`)
        let mode = |now: i64, link: i64, title: Option<i64>| {
            let since = Some(now - link);
            let held = held_by(true, since, now, &last, || title, || Some(game_over), || unreachable!("the manager"));
            mode_of(true, since, false, false, false, held)
        };
        let died = at - 95 * S;
        assert_eq!(mode(at, died, None), Mode::Paused, "the game over screen up 95 s");
        assert_eq!(mode(at + S, died, Some(at + S)), Mode::Title, "to the title, the game over pause still set");
        assert_eq!(mode(at + 11 * S, died, Some(at + S)), Mode::Title, "10 s on, the title's screen not updated since");
        assert_eq!(last.load(Ordering::Relaxed), 0, "and no wait after the hold");
        let loaded = at + 20 * S;
        assert_eq!(
            mode(loaded + 95 * S, loaded, Some(at + S)),
            Mode::Paused,
            "a save loaded from the title since: its game over screen up 95 s holds it"
        );
    }

    #[test]
    fn the_pause_manager_is_read_only_when_it_can_decide_the_mode() {
        // (Every state read, each frame's storage poll among them, would read the pause manager's table: only a map whose
        // Link has not updated for nearly IN_MAP_NS needs it, from RESUME_NS before, so that a hold let go then is seen.)
        let last = AtomicI64::new(0);
        let reads = std::cell::Cell::new(0);
        let held = |has_map: bool, since: Option<i64>| {
            let read = || {
                reads.set(reads.get() + 1);
                Some(crate::pause::PauseType::Game.bit())
            };
            held_by(has_map, since, 1_000 * IN_MAP_NS, &last, || None, read, || true)
        };
        for (has_map, since) in
            [(true, Some(0)), (true, Some(IN_MAP_NS - RESUME_NS - 1)), (false, Some(10 * IN_MAP_NS)), (true, None)]
        {
            assert!(!held(has_map, since), "{has_map} {since:?}");
        }
        assert_eq!(reads.get(), 0, "not read while it decides nothing");
        assert!(held(true, Some(IN_MAP_NS - RESUME_NS)));
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn without_the_pause_manager_only_the_pause_screen_holds_the_game() {
        // (A panel's page (the map, Key Items, Threads of Time) updates where the pause menu is not up: it is no pause.)
        use crate::layout::menus::{KEY_ITEMS_VTABLE, PANEL_FRAME_VTABLE, PAUSE_SCREEN_VTABLE, THREADS_VTABLE};
        use std::sync::atomic::Ordering;
        let _alone = crate::menus::PAUSE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        fake::reset();
        locations::reset();
        let now = 1;
        fake::set_now(now);
        crate::menus::forget_screens();
        HELD_NS.store(0, Ordering::Relaxed);
        assert!(crate::pause::types().is_none());
        for screen in [PANEL_FRAME_VTABLE, KEY_ITEMS_VTABLE, THREADS_VTABLE] {
            crate::menus::note_screen(screen);
            assert!(!held_still(true, Some(IN_MAP_NS), now), "screen {screen:#x}");
        }
        crate::menus::note_screen(PAUSE_SCREEN_VTABLE);
        assert!(held_still(true, Some(IN_MAP_NS), now), "the pause screen");
        crate::menus::forget_screens();
        HELD_NS.store(0, Ordering::Relaxed);
    }

    #[test]
    fn hours_are_the_seconds_modulo_a_day() {
        assert_eq!(hours_of(0), 0.0);
        assert_eq!(hours_of(43_200), 12.0);
        assert_eq!(hours_of(86_400 + 3_600), 1.0);
        assert_eq!(hours_of(-3_600), 23.0);
    }

    #[test]
    fn the_clock_is_read_only_through_the_games_method() {
        const SLOT: u64 = 0x8000_0000;
        const WORLD: u64 = 0x8001_0000;
        const CLOCK: u64 = 0x8002_0000;
        const VTABLE: u64 = 0x8003_0000;
        const RECORD: u64 = 0x8004_0000;
        fake::reset();
        locations::reset();
        for a in [SLOT, WORLD, CLOCK, VTABLE, RECORD] {
            fake::map(a, 0x1000);
        }
        locations::set(Location::state_world, SLOT);
        fake::write_u64(SLOT, SLOT + 0x100);
        fake::write_u64(SLOT + 0x100, WORLD);
        fake::write_u64(WORLD + 0x578, CLOCK);
        fake::write_u64(CLOCK, VTABLE);
        fake::write_u64(VTABLE + 0x30, 0x8100_0000);
        fake::write_u64(CLOCK + 0xd48, RECORD);
        fake::write_u32(RECORD + 8 + 0x20, 6 * 3600);
        fake::write_u32(RECORD + 8 + 0x50, 18 * 3600);
        assert_eq!(hours(), None, "the build names no clock method");
        locations::set(Location::state_worldClockTime, 0x8100_0000);
        assert_eq!(hours(), Some(6.0));
        fake::write(RECORD + 9, &[2]);
        assert_eq!(hours(), Some(18.0), "the flags' bit 1: the later time");
        fake::write_u64(VTABLE + 0x30, 0x8100_0004);
        assert_eq!(hours(), None, "a clock of another class");
    }

    #[test]
    fn an_event_is_eventmgrs_pointer() {
        const SLOT: u64 = 0x8000_0000;
        fake::reset();
        locations::reset();
        assert_eq!(event(), None, "no EventMgr named");
        fake::map(SLOT, 0x1000);
        locations::set(Location::state_eventMgr, SLOT);
        fake::write_u64(SLOT, SLOT + 0x100);
        fake::write_u64(SLOT + 0x100, SLOT + 0x200);
        assert_eq!(event(), Some(false));
        fake::write_u64(SLOT + 0x200 + 104, 0x1234_5678);
        assert_eq!(event(), Some(true));
        assert!(event_running());
    }
}
