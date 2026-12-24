//! A map load that does not end, said in the log with what the game still asks for (#4183).
//!
//! A load can wait for good: a file that is missing or damaged is asked for again and again, or a step of the game's
//! waits for something that never comes. The loading screen goes on presenting, so nothing crashes and no stall is
//! seen, and the log of such a run did not say that a map was loading, nor which.
//!
//! [`presented`] times the load, once a present. A load over [`TELL_NS`] is told: the maps, the last game files opened,
//! and the files asked for after its first [`LATE_NS`], the most asked for first, each with what is wrong with its
//! start if anything is. Files asked for over and over point at the file; none asked for, at a step of the game's.
//!
//! [`note_open`] is told each game file's open (`hos_stand_in_damaged`, from `nn_fs.c`'s OpenFile): one atomic load
//! while no map loads. A file's start is read only once a load is late, on the thread that opens it.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::fixes::damaged_files;
use crate::flags::GameData;
use crate::lock;

/// How long into a load the files asked for start to be counted: past any load that ends by itself on a PC that runs
/// the game well, so what is asked for then is what the load still waits for.
pub const LATE_NS: i64 = 30_000_000_000;
/// How long a load runs before it is told, once.
pub const TELL_NS: i64 = 60_000_000_000;
/// Presents further apart than this are the game held (Pause in background, the PC asleep): not the load's time.
const HELD_NS: i64 = 5_000_000_000;
/// The last files opened that are kept.
const LAST: usize = 6;
/// The files counted once a load is late, at most.
const COUNTED: usize = 256;
/// The files a telling names, at most.
const NAMED: usize = 12;

/// One file asked for once the load was late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    times: u32,
    /// What is wrong with it, `None` when its start reads as it should.
    fault: Option<&'static str>,
}

/// What a present saw of the load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Nothing to tell.
    Quiet,
    /// The load runs for this long now (ns): told.
    Stuck(i64),
    /// A load that was told ended, after this long (ns).
    Ended(i64),
}

/// The load that runs, if one does.
#[derive(Debug)]
struct Watch {
    /// When it began, on the host's clock.
    since: Option<i64>,
    /// The last present's time.
    seen: i64,
    /// It runs for [`LATE_NS`] or longer.
    late: bool,
    /// It was told.
    told: bool,
    last: VecDeque<String>,
    asked: BTreeMap<String, Asked>,
}

impl Watch {
    const fn new() -> Self {
        Self { since: None, seen: 0, late: false, told: false, last: VecDeque::new(), asked: BTreeMap::new() }
    }

    fn step(&mut self, loading: bool, now_ns: i64) -> Step {
        if !loading {
            let ended = match self.since {
                Some(since) if self.told => Step::Ended(now_ns - since),
                _ => Step::Quiet,
            };
            *self = Self::new();
            return ended;
        }
        let gap = now_ns - self.seen;
        self.seen = now_ns;
        let since = self.since.get_or_insert(now_ns);
        if *since != now_ns && gap > HELD_NS {
            *since += gap;
        }
        let ran = now_ns - *since;
        self.late = ran >= LATE_NS;
        if !self.told && ran >= TELL_NS {
            self.told = true;
            return Step::Stuck(ran);
        }
        Step::Quiet
    }

    fn opened(&mut self, file: &str) {
        if self.last.back().is_some_and(|f| f == file) {
            return;
        }
        if self.last.len() == LAST {
            self.last.pop_front();
        }
        self.last.push_back(file.to_owned());
    }

    /// Counts a file asked for in a late load: `false` when it is not known yet, so its start is to be looked at.
    fn again(&mut self, file: &str) -> bool {
        match self.asked.get_mut(file) {
            Some(a) => {
                a.times = a.times.saturating_add(1);
                true
            }
            None => self.asked.len() >= COUNTED,
        }
    }

    fn first(&mut self, file: &str, fault: Option<&'static str>) {
        // (the load ended while the file was looked at, or another thread's ask of it was first)
        if self.late && !self.again(file) {
            self.asked.insert(file.to_owned(), Asked { times: 1, fault });
        }
    }

    /// The telling's lines.
    fn lines(&self, ran_ns: i64, from: &str, to: &str) -> Vec<String> {
        let named = |text: String| if text.is_empty() { "none".to_owned() } else { text };
        let last: Vec<&str> = self.last.iter().map(String::as_str).collect();
        let mut out = vec![format!(
            "load: the map load has not ended after {} s (the map now: {}, the one asked for: {}); the last game files \
             opened: {}",
            ran_ns / 1_000_000_000,
            named(from.to_owned()),
            named(to.to_owned()),
            named(last.join(", "))
        )];
        let late = LATE_NS / 1_000_000_000;
        if self.asked.is_empty() {
            out.push(format!("load: no game file asked for since its first {late} s: it waits for something else"));
            return out;
        }
        let files = self.asked.len();
        out.push(format!("load: {files} game files asked for since its first {late} s, the most asked for:"));
        let mut files: Vec<_> = self.asked.iter().collect();
        // (a file with a fault first, then by its count; the sort keeps the names' order)
        files.sort_by_key(|(_, a)| (a.fault.is_none(), core::cmp::Reverse(a.times)));
        for (file, a) in files.into_iter().take(NAMED) {
            let fault = a.fault.map_or_else(String::new, |f| format!(": {f}"));
            out.push(format!("load:   {file}, asked for {}x{fault}", a.times));
        }
        out
    }
}

/// What is wrong with a game file whose first bytes are `head` (`None`: none could be read).
fn fault(file: &str, head: Option<&[u8]>) -> Option<&'static str> {
    match head {
        None => Some("not found, or it could not be read"),
        Some(h) if file.ends_with(".zs") && !damaged_files::starts_as_zstd(h) => {
            Some("damaged (no zstd data where it starts)")
        }
        Some(_) => None,
    }
}

static WATCH: Mutex<Watch> = Mutex::new(Watch::new());
/// A load runs: [`WATCH`] holds it. What [`note_open`] asks first.
static LOADING: AtomicBool = AtomicBool::new(false);

/// The game presented a frame, at `now_ns` on the host's clock. The present's thread.
pub fn presented(now_ns: i64) {
    // (the flag stays set on the title screen, and a movie may play over a load)
    let loading = crate::session::loading() && !crate::menus::title_up() && !crate::video::movie_playing();
    if !loading && !LOADING.load(Ordering::Relaxed) {
        return;
    }
    let mut w = lock(&WATCH);
    LOADING.store(loading, Ordering::Relaxed);
    let lines = match w.step(loading, now_ns) {
        Step::Quiet => return,
        Step::Ended(ran) => vec![format!("load: the map load ended after {} s", ran / 1_000_000_000)],
        Step::Stuck(ran) => {
            let mgr = GameData::current();
            let from = mgr.and_then(crate::state::map).unwrap_or_default();
            let to = mgr.and_then(crate::state::reserved_map).unwrap_or_default();
            w.lines(ran, &from, &to)
        }
    };
    drop(w);
    for line in &lines {
        host_sys::log::warn(line);
    }
}

/// The game opens a file to read: `guest` its path (`content:/Model/...`), `path` the host path it is read from. Any
/// thread, its virtual core given up.
pub fn note_open(guest: &str, path: &str) {
    if !LOADING.load(Ordering::Relaxed) {
        return;
    }
    // (the game's own files alone: a save's path is the player's)
    let Some(file) = guest.strip_prefix("content:/") else { return };
    {
        let mut w = lock(&WATCH);
        if w.since.is_none() {
            return;
        }
        w.opened(file);
        if !w.late || w.again(file) {
            return;
        }
    }
    // (read with the lock let go: a drive may be slow, and the present takes the lock)
    let head = damaged_files::head(path);
    lock(&WATCH).first(file, fault(file, head.as_deref()));
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000_000_000;

    /// A load that presents once a second, from and to these seconds: the last present's step.
    fn load(w: &mut Watch, from: i64, to: i64) -> Step {
        (from..=to).map(|s| w.step(true, s * S)).last().unwrap()
    }

    #[test]
    fn the_time_the_game_is_held_is_not_the_load_s() {
        let mut w = Watch::new();
        assert_eq!(load(&mut w, 5, 25), Step::Quiet);
        assert_eq!(load(&mut w, 600, 639), Step::Quiet, "20 s, then 39 after the pause");
        assert_eq!(w.step(true, 640 * S), Step::Stuck(60 * S));
    }

    #[test]
    fn a_load_that_ends_in_time_is_not_told() {
        let mut w = Watch::new();
        assert_eq!(load(&mut w, 5, 34), Step::Quiet);
        assert!(!w.late);
        assert_eq!(w.step(false, 40 * S), Step::Quiet);
        assert!(w.since.is_none());
    }

    #[test]
    fn a_load_that_does_not_end_is_told_once_and_its_end_too() {
        let mut w = Watch::new();
        assert_eq!(load(&mut w, 5, 64), Step::Quiet);
        assert!(w.late);
        assert_eq!(w.step(true, 65 * S), Step::Stuck(60 * S));
        assert_eq!(load(&mut w, 66, 400), Step::Quiet);
        assert_eq!(w.step(false, 401 * S), Step::Ended(396 * S));
        assert_eq!(w.step(false, 402 * S), Step::Quiet);
        assert_eq!(w.step(true, 403 * S), Step::Quiet, "the next load starts its own time");
    }

    #[test]
    fn the_file_asked_for_again_and_again_is_named_and_a_damaged_one_first() {
        let mut w = Watch::new();
        let _ = w.step(true, 0);
        w.opened("Pack/A.pack.zs");
        let _ = load(&mut w, 1, LATE_NS / S);
        w.first("Model/Whole.bfres.zs", None);
        assert!(w.again("Model/Whole.bfres.zs"));
        assert!(w.again("Model/Whole.bfres.zs"));
        assert!(!w.again("Model/Bad.bfres.zs"), "its start is to be looked at");
        w.first("Model/Bad.bfres.zs", fault("Model/Bad.bfres.zs", Some(&[0; 4])));
        let lines = w.lines(TELL_NS, "Village", "Graveyard");
        assert_eq!(
            lines,
            [
                "load: the map load has not ended after 60 s (the map now: Village, the one asked for: Graveyard); the \
                 last game files opened: Pack/A.pack.zs",
                "load: 2 game files asked for since its first 30 s, the most asked for:",
                "load:   Model/Bad.bfres.zs, asked for 1x: damaged (no zstd data where it starts)",
                "load:   Model/Whole.bfres.zs, asked for 3x",
            ]
        );
    }

    #[test]
    fn a_load_that_asks_for_no_file_says_so() {
        let mut w = Watch::new();
        let _ = w.step(true, 0);
        let _ = load(&mut w, 1, LATE_NS / S);
        let lines = w.lines(TELL_NS, "", "");
        assert!(lines[0].contains("the map now: none"), "{}", lines[0]);
        assert_eq!(lines[1], "load: no game file asked for since its first 30 s: it waits for something else");
    }

    #[test]
    fn what_is_kept_is_bounded() {
        let mut w = Watch::new();
        let _ = w.step(true, 0);
        let _ = load(&mut w, 1, LATE_NS / S);
        for i in 0..COUNTED + 10 {
            let file = format!("Model/{i}.bfres.zs");
            w.opened(&file);
            w.first(&file, None);
        }
        assert_eq!((w.last.len(), w.asked.len()), (LAST, COUNTED));
        assert_eq!(w.lines(TELL_NS, "a", "b").len(), 2 + NAMED);
    }

    #[test]
    fn a_files_start_says_what_is_wrong_with_it() {
        assert_eq!(fault("Tex/a.bntx.zs", Some(&[0x28, 0xb5, 0x2f, 0xfd])), None);
        assert!(fault("Tex/a.bntx.zs", Some(&[0; 4])).is_some());
        assert!(fault("Tex/a.bntx.zs", Some(&[])).is_some(), "cut to nothing");
        assert_eq!(fault("Sound/a.bwav", Some(&[0; 4])), None, "no .zs: its start is not known");
        assert!(fault("Sound/a.bwav", None).is_some());
    }
}
