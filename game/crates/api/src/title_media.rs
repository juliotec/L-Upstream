//! The title screen's video and music (`game.titleMenu`'s `setVideo` and `setMusic`): files served in place of
//! the game's while the game runs. The game package names the title's movie (a WebM of AV1, its pictures decoded by
//! `host/nn_video.c`) and the stream played beside it ([`TitleMusic`]); each is opened when the title starts playing
//! it, through the package's RomFS hook, which asks [`served`] first. So a change shows the next time the title opens
//! the file: set before the title shows, it is the title's from its start.
//!
//! The video is the mod's file as it is (checked to be one the game plays, [`crate::movies::check`]). The music is the
//! mod's Ogg Vorbis or WAV file made the game's own stream format, on one thread of its own and kept in the cache
//! (`modcache/title-screen/`, named by the file's contents and the start of the game's stream), so the next start with
//! the same file makes nothing; the ones used last are kept. Until it is made the game's music plays.
//! The game's stream says which format: 1 or 2 channels of DSP-ADPCM as `longshot/content`'s `sound` makes them
//! (`content::assets::bwav`, its channels and loop), or Opus (`content::assets::bwav::opus`, the title's in the game:
//! 6 channels, the music on the two of pan 0 and 1, encoded by the game's own libopus, `host_sys::opus`). The title
//! plays its Opus stream's first [`TitleMusic::prefetch`] samples from the prefetch its event archive keeps (silence),
//! which a mod's file does not replace, so the music starts after them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use game_api::title_menu::TitleMusic;

use crate::services::host::AudioDecode;

/// A music file read, at most (as `content.sound`'s).
pub const MUSIC_FILE_MAX: usize = 16 << 20;
/// A music file's samples, decoded, at most (128 MiB: about 11 minutes of 48 kHz stereo).
const MUSIC_PCM_MAX: usize = 128 << 20;
/// The cache's folder for made music, under the game folder's `modcache/`.
const CACHE: &str = "title-screen";
/// What a made file's name starts with: changed when the making changes, so an old one is not served.
const MADE_VERSION: &str = "music-4";
/// Made music files kept beside the one asked for, the ones used last ([`clear_old`]).
const KEPT: usize = 4;

/// What is served now, and the music being made.
#[derive(Debug, Default)]
struct Served {
    /// The video served at the title movie's path.
    video: Option<PathBuf>,
    /// The made music served in place of the title's.
    music: Option<PathBuf>,
    /// Bumped by each `set_music`: a making whose number is no longer this one is dropped.
    music_wanted: u64,
    /// The music asked for last (as named in the log), until a reset: being made, served, or failed.
    music_asked: Option<String>,
    /// Its file while it is being made or served ([`ask_music`]): asked for again, nothing starts over.
    music_file: Option<PathBuf>,
    /// The making asked for and not begun (its number, its name in the log, its file): a later one takes its place.
    to_make: Option<(u64, String, PathBuf)>,
    /// The thread that makes music runs ([`make_waiting`]): one at a time, however often a mod changes the music.
    making: bool,
    /// The title opened the video, the music, since each was set (said once in the log).
    opened: [bool; 2],
}

/// Whether anything is served: [`served`]'s fast way out, every file open.
static LIVE: AtomicBool = AtomicBool::new(false);
static SERVED: Mutex<Served> = Mutex::new(Served {
    video: None,
    music: None,
    music_wanted: 0,
    music_asked: None,
    music_file: None,
    to_make: None,
    making: false,
    opened: [false; 2],
});
/// The game folder's `modcache/` (`None` before the start: no music is made).
static CACHE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn served_lock() -> std::sync::MutexGuard<'static, Served> {
    SERVED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn relive(s: &Served) {
    LIVE.store(s.video.is_some() || s.music.is_some(), Ordering::Release);
}

/// At the start: the cache folder music is made in.
pub fn start(cache_dir: &Path) {
    *CACHE_DIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(cache_dir.join(CACHE));
}

/// The host file to serve for the RomFS path `rel` in the layers' place (`hos_mods_romfs`): the title's video or its
/// made music, while set and `rel` matches the game package's `movie` or `music` path. Any thread; one atomic load when
/// nothing is set.
#[must_use]
pub fn served(rel: &str, movie: &str, music: &str) -> Option<PathBuf> {
    if !LIVE.load(Ordering::Acquire) {
        return None;
    }
    let rel = rel.trim_start_matches('/');
    let mut s = served_lock();
    let (i, file) = if rel.eq_ignore_ascii_case(movie) {
        (0, s.video.clone()?)
    } else if rel.eq_ignore_ascii_case(music) {
        (1, s.music.clone()?)
    } else {
        return None;
    };
    if !std::mem::replace(&mut s.opened[i], true) {
        host_sys::log::info(&format!(
            "title screen: the title opens its {}: {}",
            ["video", "music"][i],
            file.display()
        ));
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
    s.opened[0] = false;
    relive(&s);
    true
}

/// The game's stream that the title's music is: its first bytes (0x200: two channels' tables), from the RomFS.
fn game_stream_head(title: TitleMusic) -> Option<Vec<u8>> {
    host_sys::romfs::head(&host_sys::romfs::case(title.stream)?, 0x200)
}

/// Whether the game's title music can be replaced: `Err` with why not (the game's stream is neither DSP-ADPCM that
/// [`content::assets::bwav::from_sound`] makes nor Opus that [`content::assets::bwav::opus::write`] makes). A game
/// whose RomFS does not answer (the fake game) is let through: it makes no music.
pub fn music_replaceable(title: TitleMusic) -> Result<(), String> {
    match game_stream_head(title) {
        Some(head) => music_kind(title, &head).map(|_| ()),
        None => Ok(()),
    }
}

/// The game's music stream's format, from its `head`.
enum Kind {
    Adpcm(content::assets::bwav::Stream),
    Opus(content::assets::bwav::opus::Stream),
}

fn music_kind(title: TitleMusic, head: &[u8]) -> Result<Kind, String> {
    use content::assets::bwav;
    match bwav::channel(head, 0) {
        Some(c) if c.codec == bwav::opus::CODEC => bwav::opus::stream(title.stream, head).map(Kind::Opus),
        _ => bwav::stream(title.stream, head).map(Kind::Adpcm),
    }
}

/// A music file's made stream: `sound` (an Ogg Vorbis or WAV file's bytes) decoded and made the game's stream whose
/// `head` is given (its format and channels, its loop, 48 kHz).
pub fn make_music(
    title: TitleMusic,
    sound: &[u8],
    head: &[u8],
    decoder: Option<&dyn AudioDecode>,
) -> Result<Vec<u8>, String> {
    use content::assets::bwav;
    let kind = music_kind(title, head)?;
    let pcm = crate::services::audio_mix::decode_whole(sound, MUSIC_PCM_MAX, decoder)?;
    let channels = usize::from(pcm.channels);
    match kind {
        Kind::Adpcm(stream) => bwav::from_sound(&pcm.samples, channels, pcm.rate, stream, "game"),
        Kind::Opus(stream) => {
            let at48 = bwav::resample(&pcm.samples, channels, pcm.rate).map_err(|e| e.to_string())?;
            let side =
                |c: usize| -> Vec<i16> { at48.iter().skip(c.min(channels - 1)).step_by(channels).copied().collect() };
            let (left, right) = (side(0), side(1));
            let mut encoder = |bits: u32| -> Result<Box<dyn bwav::opus::Encoder>, String> {
                Ok(Box::new(OpusEncoder(host_sys::opus::Encoder::new(bits)?)))
            };
            bwav::opus::write(&left, &right, &stream, title.prefetch, &mut encoder)
        }
    }
}

/// The game's libopus, as the Opus writer drives an encoder.
struct OpusEncoder(host_sys::opus::Encoder);
impl content::assets::bwav::opus::Encoder for OpusEncoder {
    fn encode(&mut self, frame: &[i16]) -> Result<(Vec<u8>, u32), String> {
        self.0.encode(frame)
    }
}

/// The made file's name for a music file's bytes and the game's stream's `head`: the making's, and one SHA-256 of both
/// contents' (a file found under the name is served as it is; the head says the channels' places, the length and the
/// CRC field the made stream takes, so a game update that changes them has the music made again).
fn made_name(sound: &[u8], head: &[u8]) -> String {
    use crate::system::{hex, sha256};
    format!("{MADE_VERSION}-{}.bwav", hex(&sha256(&[sha256(sound), sha256(head)].concat())))
}

/// The music asked for noted in `s`, its making waiting ([`Served::to_make`]): its number, `None` when that very file
/// is being made or served.
fn ask_music(s: &mut Served, sound: Option<(String, PathBuf)>) -> Option<u64> {
    if sound.is_some() && s.music_file.as_ref() == sound.as_ref().map(|(_, file)| file) {
        return None;
    }
    s.music_wanted += 1;
    s.music = None;
    s.music_asked = sound.as_ref().map(|(what, _)| what.clone());
    s.music_file = sound.as_ref().map(|(_, file)| file.clone());
    s.to_make = sound.map(|(what, file)| (s.music_wanted, what, file));
    Some(s.music_wanted)
}

/// The making `wanted` came to nothing: the game's music plays, and the same file asked for again is tried again. Said
/// in the log, unless a later call replaced it.
fn music_failed(wanted: u64, what: &str, why: &str) {
    let mut s = served_lock();
    if s.music_wanted == wanted {
        s.music_file = None;
        host_sys::log::warn(&format!("title screen: {what}: {why}: the game's music plays"));
    }
}

/// The music `file` (named `what` in the log) made the game's stream in `dir`, or found made there: the made file.
fn made_music(title: TitleMusic, dir: &Path, what: &str, file: &Path) -> Result<PathBuf, String> {
    let bytes = read_capped(file, MUSIC_FILE_MAX)?;
    let head = game_stream_head(title).ok_or_else(|| format!("the game has no {}", title.stream))?;
    let made = dir.join(made_name(&bytes, &head));
    if !made.is_file() {
        let t0 = std::time::Instant::now();
        let bwav = make_music(title, &bytes, &head, Some(&crate::services::ogg::Ogg))?;
        publish(dir, &made, &bwav)?;
        host_sys::log::info(&format!(
            "title screen: {what} made the title's music stream in {:.1} s ({})",
            t0.elapsed().as_secs_f64(),
            made.display()
        ));
    }
    clear_old(dir, &made);
    Ok(made)
}

/// The cache kept small: `made` is marked used now, and of the other made files (this version's or an older one's) the
/// [`KEPT`] used last stay. What cannot be read or removed is left for the next time.
fn clear_old(dir: &Path, made: &Path) {
    let _ = std::fs::File::options().append(true).open(made).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    let mut old: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("music-") && name.ends_with(".bwav") && e.path() != made
        })
        .filter_map(|e| Some((e.metadata().ok().filter(std::fs::Metadata::is_file)?.modified().ok()?, e.path())))
        .collect();
    old.sort();
    let gone = old.len().saturating_sub(KEPT);
    for (_, file) in old.drain(..gone) {
        let _ = std::fs::remove_file(file);
    }
}

/// The title's music from the next time the title opens it: `Some((title, what, file))`, for the game's `title`, an Ogg Vorbis or WAV file (named
/// `what` in the log), read and made the game's stream on the music's thread (or found made in the cache), `None` the
/// game's. The file being made or served already: nothing starts over ([`set_video`]'s rule). A making a later call
/// replaced is never begun, or dropped once made. Logs when it is served, or why not.
pub fn set_music(sound: Option<(TitleMusic, String, PathBuf)>) {
    let title = sound.as_ref().map(|(title, ..)| *title);
    {
        let mut s = served_lock();
        if ask_music(&mut s, sound.map(|(_, what, file)| (what, file))).is_none() {
            return;
        }
        relive(&s);
        if s.making || s.to_make.is_none() {
            return;
        }
        s.making = true;
    }
    let dir = CACHE_DIR.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let (Some(dir), Some(title)) = (dir, title) else {
        make_waiting(&|_, _| Err("no cache folder to make the music in".into()));
        return;
    };
    let maker = move || make_waiting(&|what, file| made_music(title, &dir, what, file));
    if let Err(e) = std::thread::Builder::new().name("title music".into()).spawn(maker) {
        make_waiting(&|_, _| Err(format!("its thread could not start ({e})")));
    }
}

/// The music's thread: what waits is made with `make` (its name in the log, its file) and served, until nothing waits.
fn make_waiting(make: &dyn Fn(&str, &Path) -> Result<PathBuf, String>) {
    loop {
        let (wanted, what, file) = {
            let mut s = served_lock();
            let Some(next) = s.to_make.take() else {
                s.making = false;
                return;
            };
            next
        };
        match make(&what, &file) {
            Ok(made) => music_made(wanted, &what, made),
            Err(e) => music_failed(wanted, &what, &e),
        }
    }
}

/// The making `wanted` came to `made`: served from now, unless a later call replaced it.
fn music_made(wanted: u64, what: &str, made: PathBuf) {
    let mut s = served_lock();
    if s.music_wanted != wanted {
        return;
    }
    s.music = Some(made);
    s.opened[1] = false;
    relive(&s);
    host_sys::log::info(&format!("title screen: {what} is the title's music from its next start"));
}

/// `bytes` written as the made file `made` in `dir`: through a temporary file of this program's own, renamed into
/// place at once; one already there (another program's making) is as good.
fn publish(dir: &Path, made: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = made.with_extension(format!("{}.part", std::process::id()));
    let done = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&tmp, bytes))
        .and_then(|()| std::fs::rename(&tmp, made));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    match done {
        Err(_) if made.is_file() => Ok(()),
        d => d.map_err(|e| format!("{} cannot be written: {e}", made.display())),
    }
}

/// A whole file of at most `limit` bytes.
fn read_capped(file: &Path, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut out))
        .map_err(|e| format!("it cannot be read: {e}"))?;
    if out.len() > limit {
        return Err(format!("more than {} MB", limit >> 20));
    }
    Ok(out)
}

/// The music asked for last (as named in the log: the mod's file), `None` for the game's: the fake game's view, which
/// makes none.
#[must_use]
pub fn music_asked() -> Option<String> {
    served_lock().music_asked.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "Movie/Title.webm";
    const SONG: TitleMusic = TitleMusic { stream: "Sound/Title.bwav", prefetch: 49_152 };

    /// A mod that changes the music again and again has one making running and one waiting, the last it asked for.
    #[test]
    fn music_changed_over_and_over_is_made_one_at_a_time_and_the_last_is_served() {
        let _alone = crate::textures::title_look_alone();
        let sound = |file: &str| Some((SONG, format!("a/m's {file}"), PathBuf::from(file)));
        // (as while the music's thread runs: the calls start no other)
        served_lock().making = true;
        set_music(sound("first.ogg"));
        let begun = std::cell::RefCell::new(Vec::new());
        make_waiting(&|_, file| {
            begun.borrow_mut().push(file.to_path_buf());
            if begun.borrow().len() == 1 {
                for _ in 0..50 {
                    set_music(sound("one.ogg"));
                    set_music(sound("two.ogg"));
                }
            }
            Ok(Path::new("/made").join(file))
        });
        assert_eq!(*begun.borrow(), [PathBuf::from("first.ogg"), PathBuf::from("two.ogg")]);
        assert_eq!(
            served(SONG.stream, VIDEO, SONG.stream),
            Some(PathBuf::from("/made/two.ogg")),
            "the first's making is dropped"
        );
        assert!(!served_lock().making, "the next music starts the thread again");
        // (put back while it waits: nothing is made)
        served_lock().making = true;
        set_music(sound("one.ogg"));
        set_music(None);
        make_waiting(&|_, file| panic!("made {}", file.display()));
        assert_eq!((served(SONG.stream, VIDEO, SONG.stream), music_asked()), (None, None));
        // (put back while it is made: what comes of it is dropped)
        served_lock().making = true;
        set_music(sound("one.ogg"));
        make_waiting(&|_, file| {
            set_music(None);
            Ok(Path::new("/made").join(file))
        });
        assert_eq!(
            (served(SONG.stream, VIDEO, SONG.stream), music_asked()),
            (None, None),
            "put back while it was made"
        );
        // (one that cannot be made: the game's plays, and the same file asked for again is made again)
        served_lock().making = true;
        set_music(sound("one.ogg"));
        make_waiting(&|_, _| Err("damaged".into()));
        assert_eq!(served(SONG.stream, VIDEO, SONG.stream), None, "the game's music plays");
        served_lock().making = true;
        set_music(sound("one.ogg"));
        make_waiting(&|_, file| Ok(Path::new("/made").join(file)));
        assert_eq!(
            served(&SONG.stream.to_uppercase(), VIDEO, SONG.stream),
            Some(PathBuf::from("/made/one.ogg")),
            "tried again"
        );
        set_music(None);
    }

    #[test]
    fn a_made_file_is_written_whole_and_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("title-media-publish-{}", std::process::id()));
        let made = dir.join("m.bwav");
        for k in 0..2u8 {
            assert_eq!(publish(&dir, &made, &[k; 4096]), Ok(()));
            assert_eq!(std::fs::read(&made).unwrap(), [k; 4096]);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "the made file alone");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_music_used_last_is_kept_and_older_made_files_go() {
        let dir = std::env::temp_dir().join(format!("title-media-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hour = |n: u64| std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(3600 * n);
        let file = |name: &str, at: u64| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_modified(hour(at)).unwrap();
        };
        // (the one asked for is the oldest on the disk: found made there, it is used now)
        for (i, name) in ["music-4-a.bwav", "music-3-b.bwav", "music-4-c.bwav", "music-4-d.bwav"].iter().enumerate() {
            file(name, 1 + i as u64);
        }
        for (i, name) in ["music-4-e.bwav", "music-4-f.bwav", "notes.txt", "music-4-g.1-0.part"].iter().enumerate() {
            file(name, 10 + i as u64);
        }
        let left = || {
            let mut names: Vec<_> =
                std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names.join(" ")
        };
        clear_old(&dir, &dir.join("music-4-a.bwav"));
        assert_eq!(
            left(),
            "music-4-a.bwav music-4-c.bwav music-4-d.bwav music-4-e.bwav music-4-f.bwav music-4-g.1-0.part notes.txt",
            "the oldest of the others alone is gone, and no other file"
        );
        // (another asked for: the first was used after the rest, so an older one goes in its place)
        file("music-4-h.bwav", 20);
        clear_old(&dir, &dir.join("music-4-h.bwav"));
        assert_eq!(
            left(),
            "music-4-a.bwav music-4-d.bwav music-4-e.bwav music-4-f.bwav music-4-g.1-0.part music-4-h.bwav notes.txt"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn served_follows_what_is_set_in_any_case() {
        let _alone = crate::textures::title_look_alone();
        assert_eq!(served(VIDEO, VIDEO, SONG.stream), None);
        assert!(set_video(Some(PathBuf::from("/c/title.webm"))));
        assert!(!set_video(Some(PathBuf::from("/c/title.webm"))), "the same: no change");
        assert_eq!(served("movie/title.WEBM", VIDEO, SONG.stream), Some(PathBuf::from("/c/title.webm")));
        assert_eq!(served("/Movie/Title.webm", VIDEO, SONG.stream), Some(PathBuf::from("/c/title.webm")));
        assert_eq!(served("Movie/Other.webm", VIDEO, SONG.stream), None);
        assert_eq!(served(SONG.stream, VIDEO, SONG.stream), None, "no music set");
        set_video(None);
        assert_eq!(served(VIDEO, VIDEO, SONG.stream), None);
    }

    #[test]
    fn music_is_made_the_game_streams_shape() {
        // (a mono WAV of 0.1 s at 24 kHz, made a looping stereo stream: the game's, as a head of a two-channel one)
        let mut wav = Vec::new();
        let samples = 2400u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&[16, 0, 0, 0, 1, 0, 1, 0]);
        wav.extend_from_slice(&24_000u32.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&[2, 0, 16, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 2).to_le_bytes());
        for i in 0..samples {
            wav.extend_from_slice(&((i as i16 % 200) * 50).to_le_bytes());
        }
        let game = content::assets::bwav::write(&vec![0i16; 2 * 4800], 2, Some(0)).unwrap();
        let made = make_music(SONG, &wav, &game[..0x200.min(game.len())], None).unwrap();
        assert_eq!(content::assets::bwav::channels(&made), Some(2), "the game stream's channels");
        let c = content::assets::bwav::channel(&made, 0).unwrap();
        assert_eq!((c.rate, c.samples), (48_000, 4800), "resampled to 48 kHz");
        assert_ne!(c.loop_end, u32::MAX, "it loops, as the game's does");
        assert!(make_music(SONG, b"not a sound", &game[..0x200.min(game.len())], None).is_err());
        assert_eq!(made_name(&wav, &game), made_name(&wav.clone(), &game.clone()));
        assert_ne!(made_name(&wav, &game), made_name(&wav[..wav.len() - 2], &game));
        let mut updated = game.clone();
        updated[0x10 + 0x30] ^= 0x40;
        assert_ne!(made_name(&wav, &game), made_name(&wav, &updated), "a game update that moves a channel");
    }

    /// Two files of one length and one CRC-32 (they differ by its polynomial) are two pieces of music.
    #[test]
    fn two_music_files_never_share_a_made_file() {
        let one: Vec<u8> = (0..16).collect();
        let mut other = one.clone();
        for (b, x) in other[4..].iter_mut().zip([0x41, 0x06, 0x71, 0xDB, 0x01]) {
            *b ^= x;
        }
        assert_ne!(one, other);
        assert_eq!(content::crc::crc32(&one), content::crc::crc32(&other));
        assert_ne!(made_name(&one, b"head"), made_name(&other, b"head"));
        assert_ne!(made_name(&one, &one), made_name(&one, &other), "a game stream's head too");
    }

    #[test]
    fn the_same_music_asked_for_again_starts_nothing_over() {
        let mut s = Served::default();
        let sound = |file: &str| Some(("a/m's t.ogg".to_owned(), PathBuf::from(file)));
        let first = ask_music(&mut s, sound("/m/t.ogg")).expect("a making");
        s.music = Some(PathBuf::from("/c/made.bwav"));
        assert_eq!(ask_music(&mut s, sound("/m/t.ogg")), None);
        assert!(s.music.is_some() && s.music_wanted == first, "the made music still served");
        assert!(ask_music(&mut s, sound("/m/other.ogg")).is_some_and(|n| n > first));
        assert_eq!((&s.music, s.music_file.as_deref()), (&None, Some(Path::new("/m/other.ogg"))));
        assert!(ask_music(&mut s, None).is_some());
        assert_eq!((&s.music_asked, &s.music_file), (&None, &None), "the game's again");
        assert!(ask_music(&mut s, sound("/m/other.ogg")).is_some(), "asked for anew after it");
    }

    #[test]
    fn music_is_made_the_title_s_opus_stream_after_its_prefetch() {
        use content::assets::bwav;
        // (a stereo WAV of 0.5 s at 48 kHz: left 1000, right -2000; the game's stream a head of 6 Opus channels of 3 s)
        let frames = 24_000u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&[16, 0, 0, 0, 1, 0, 2, 0]);
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&192_000u32.to_le_bytes());
        wav.extend_from_slice(&[4, 0, 16, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&1000i16.to_le_bytes());
            wav.extend_from_slice(&(-2000i16).to_le_bytes());
        }
        let mut head = vec![0u8; 0x200];
        head[..4].copy_from_slice(b"BWAV");
        head[4..6].copy_from_slice(&0xFEFFu16.to_le_bytes());
        head[8..12].copy_from_slice(&0x246F_0C05u32.to_le_bytes());
        head[0x0e] = 6;
        for c in 0..6 {
            let h = 0x10 + c * 0x4c;
            head[h] = 2;
            head[h + 2] = c as u8;
            head[h + 4..h + 8].copy_from_slice(&48_000u32.to_le_bytes());
            head[h + 8..h + 12].copy_from_slice(&144_000u32.to_le_bytes());
            head[h + 0x3c..h + 0x40].copy_from_slice(&u32::MAX.to_le_bytes());
            // (each channel's data where the game's is, 0x2000 bytes apart: the made stream's are there too)
            for o in [0x30, 0x34] {
                head[h + o..h + o + 4].copy_from_slice(&(0x200 + 0x2000 * c as u32).to_le_bytes());
            }
        }
        let made = make_music(SONG, &wav, &head, None).unwrap();
        for c in 0..6 {
            assert_eq!(bwav::channel(&made, c).unwrap().offset, 0x200 + 0x2000 * c as u32, "channel {c} at the game's");
        }
        assert_eq!(bwav::crc_of(&made), Some(0x246F_0C05), "the game's CRC field, which ties it to the prefetch");
        assert_eq!(bwav::channels(&made), Some(6));
        // (the stand-in encoder's packets carry each frame's peak: silence through the prefetch, then the music)
        let peaks = |c| bwav::opus::packets(&made, c).unwrap().iter().map(|(r, _)| *r).collect::<Vec<u32>>();
        let first = SONG.prefetch.div_ceil(960);
        let left = peaks(0);
        assert!(left[..SONG.prefetch / 960].iter().all(|&p| p == 0), "silent through the prefetch");
        assert_eq!(left[first], 1000);
        assert_eq!(peaks(1)[first], 2000);
        assert!(peaks(4).iter().all(|&p| p == 0), "the other channels silent");
    }
}
