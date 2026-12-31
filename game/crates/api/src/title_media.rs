//! The title screen's video (`game.titleMenu`'s `setVideo`): a file served in place of the game's while the game runs.
//! The game package names the title movie (a WebM of AV1, decoded by `host/nn_video.c`), opened when the title
//! starts playing it, through the package's RomFS hook, which asks [`served`] first.
//! A change shows the next time the title opens the file: set before the title shows, it is the title's from its start.
//! The mod's file is served as it is, checked to be one the game plays ([`crate::movies::check`]).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// What is served now.
#[derive(Debug, Default)]
struct Served {
    /// The video served at the title movie's path.
    video: Option<PathBuf>,
    /// The title opened the video since it was set (said once in the log).
    opened: bool,
}

/// Whether anything is served: [`served`]'s fast way out, every file open.
static LIVE: AtomicBool = AtomicBool::new(false);
static SERVED: Mutex<Served> = Mutex::new(Served { video: None, opened: false });

fn served_lock() -> std::sync::MutexGuard<'static, Served> {
    SERVED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn relive(s: &Served) {
    LIVE.store(s.video.is_some(), Ordering::Release);
}

/// The host file to serve for the RomFS path `rel` in the layers' place (`hos_mods_romfs`): the title's video, while
/// a mod's is set and `rel` matches the game package's `movie` path. Any thread; one atomic load when nothing is set.
#[must_use]
pub fn served(rel: &str, movie: &str) -> Option<PathBuf> {
    if !LIVE.load(Ordering::Acquire) {
        return None;
    }
    if !rel.trim_start_matches('/').eq_ignore_ascii_case(movie) {
        return None;
    }
    let mut s = served_lock();
    let file = s.video.clone()?;
    if !std::mem::replace(&mut s.opened, true) {
        host_sys::log::info(&format!("title screen: the title opens its video: {}", file.display()));
    }
    Some(file)
}

/// The title's video from the next time the title opens it: `Some` a checked WebM (a host path), `None` the game's.
/// Whether it changed.
pub fn set_video(file: Option<PathBuf>) -> bool {
    let mut s = served_lock();
    if s.video == file {
        return false;
    }
    s.video = file;
    s.opened = false;
    relive(&s);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "Movie/Title.webm";

    #[test]
    fn served_follows_what_is_set_in_any_case() {
        let _alone = crate::textures::title_look_alone();
        assert_eq!(served(VIDEO, VIDEO), None);
        assert!(set_video(Some(PathBuf::from("/c/title.webm"))));
        assert!(!set_video(Some(PathBuf::from("/c/title.webm"))), "the same: no change");
        assert_eq!(served("movie/title.WEBM", VIDEO), Some(PathBuf::from("/c/title.webm")));
        assert_eq!(served("/Movie/Title.webm", VIDEO), Some(PathBuf::from("/c/title.webm")));
        assert_eq!(served("Movie/Other.webm", VIDEO), None);
        set_video(None);
        assert_eq!(served(VIDEO, VIDEO), None);
    }
}
