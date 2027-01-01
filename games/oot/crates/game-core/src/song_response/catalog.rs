//! Resolve positions from the user's mounted game. No wave names, hashes, sample
//! positions or per-song tables are part of the build. Work is bounded to one
//! preparation per requested standard song, never a read from the audio thread.

mod handoff;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};

use content::assets::bwav::{CHANNEL, HEADER};
use host_sys::romfs;

const N: usize = crate::ocarina::SONGS as usize - 1;
const RESOURCE: &str = "Sound/Resource";
const STREAM: &str = "Sound/Resource/Stream";
const MAX_FILE: usize = 4 << 20;
const PREFIX: usize = 256;

// A native tail can outlive the last mod, the request and a map load. The
// original encoded streams are immutable and bounded by N * MAX_FILE. Scratch
// for the decoder is discarded as each stream is processed.
struct Prepared {
    wave: Vec<u8>,
    start: u32,
    ramp: u32,
    history: [[i16; 2]; 3],
}

static WAVES: [OnceLock<Option<Prepared>>; N] = [const { OnceLock::new() }; N];
static REQUESTED: AtomicU16 = AtomicU16::new(0);

pub(super) fn open(song: u8) -> bool {
    let Some(Some(s)) = WAVES.get(usize::from(song)).and_then(OnceLock::get) else { return false };
    host_sys::audio_window::open(&s.wave, s.start, s.ramp, &s.history)
}

// A missing asset is a cached absence for this song alone. Neither a missing
// file nor a late worker keeps a previous rule published or stalls a frame.
pub(super) fn prepare(mask: u16, names: &[&'static str]) {
    let Some(names) = names.get(..N) else { return };
    request(&REQUESTED, mask, |todo| {
        let names = names.to_vec();
        std::thread::Builder::new()
            .name("field response".into())
            .spawn(move || {
                let catalog = Sources::read();
                for (i, slot) in WAVES.iter().enumerate() {
                    if todo & (1 << i) != 0 {
                        let _ = slot.set(catalog.as_ref().and_then(|c| c.resolve(i, &names)));
                    }
                }
            })
            .is_ok()
    });
}

// A failed launch never examined the assets. Let a later registration try
// these songs again without undoing other workers' claims or polling each frame.
fn request(requested: &AtomicU16, mask: u16, launch: impl FnOnce(u16) -> bool) {
    let todo = mask & !requested.fetch_or(mask, Ordering::AcqRel);
    if todo != 0 && !launch(todo) {
        requested.fetch_and(!todo, Ordering::AcqRel);
    }
}

fn safe(name: &str) -> bool {
    name.len() < 256 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)) && !name.contains("..")
}

fn single<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

// Match a single distinctive word of a public Song name, ignoring case and
// possessives. Both the token and its owning song must be unambiguous.
fn identifies(song: &str, token: &str) -> bool {
    let mut rest = song;
    while !rest.is_empty() {
        let end = rest.bytes().skip(1).position(|c| c.is_ascii_uppercase()).map_or(rest.len(), |n| n + 1);
        let word = rest[..end].to_ascii_lowercase();
        let stem = word.strip_suffix('s').unwrap_or(&word);
        if stem.len() >= 3 && !matches!(stem, "the" | "song") && (token.contains(stem) || stem.contains(token)) {
            return true;
        }
        rest = &rest[end..];
    }
    false
}

fn source_for(names: &[&str], file: &str) -> Option<usize> {
    if !safe(file) {
        return None;
    }
    let lower = file.to_ascii_lowercase();
    let mut parts = lower.strip_suffix(".bwav")?.split(|c: char| !c.is_ascii_alphabetic()).filter(|s| !s.is_empty());
    let prefix = parts.next()?;
    let token = parts.next()?;
    if !prefix.contains("ocar") || token.len() < 3 || parts.next().is_some() {
        return None;
    }
    single(names.iter().enumerate().filter_map(|(i, name)| identifies(name, token).then_some(i)))
}

struct Sources {
    archive: Vec<u8>,
    pairs: Vec<(usize, usize)>,
    streams: Vec<romfs::Entry>,
}

fn word(bytes: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(i..i.checked_add(4)?)?.try_into().ok()?))
}

fn short(bytes: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(i..i.checked_add(2)?)?.try_into().ok()?))
}

impl Sources {
    fn read() -> Option<Self> {
        // The instrument's own archive, excluding other resources whose name merely contains it.
        let archive = single(
            romfs::list(RESOURCE)?.into_iter().filter(|e| !e.is_dir && e.name.eq_ignore_ascii_case("ocarina.bars.zs")),
        )?;
        let data = romfs::read_zs_named(&format!("{RESOURCE}/{}", archive.name), 16 << 20, Some("zs.zsdic"))?;
        Self::parse(data, romfs::list(STREAM)?)
    }

    fn parse(archive: Vec<u8>, streams: Vec<romfs::Entry>) -> Option<Self> {
        if !archive.starts_with(b"BARS") || short(&archive, 8)? != 0xfeff {
            return None;
        }
        let count = word(&archive, 12)? as usize;
        if !(1..=4096).contains(&count) || 16 + count * 12 > archive.len() {
            return None;
        }
        let mut pairs = Vec::with_capacity(count);
        for i in 0..count {
            let at = 16 + count * 4 + i * 8;
            pairs.push((word(&archive, at)? as usize, word(&archive, at + 4)? as usize));
        }
        Some(Self { archive, pairs, streams })
    }

    fn resolve(&self, index: usize, names: &[&str]) -> Option<Prepared> {
        let file = single(self.streams.iter().filter(|f| !f.is_dir && source_for(names, &f.name) == Some(index)))?;
        let wave = romfs::read(&format!("{STREAM}/{}", file.name), MAX_FILE)?;
        let source = Wave::parse(&wave)?;
        let &(info, _) =
            single(self.pairs.iter().filter(|&&(_, p)| self.archive.get(p..).is_some_and(|b| source.matches(b))))?;
        let metadata = self.archive.get(info..)?;
        let size = word(metadata, 8)? as usize;
        let cues = Cues::read(metadata.get(..size)?, source.frames, source.rate)?;
        let (start, ramp, history) = handoff::resolve(&source, &cues)?;
        Some(Prepared { wave, start: start as u32, ramp: ramp as u32, history })
    }
}

struct Wave<'a> {
    data: &'a [u8],
    channels: usize,
    rate: usize,
    frames: usize,
}

impl<'a> Wave<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        if !data.starts_with(b"BWAV") || short(data, 4)? != 0xfeff || short(data, 12)? != 0 {
            return None;
        }
        let channels = usize::from(short(data, 14)?);
        let rate = word(data, HEADER + 4)? as usize;
        let frames = word(data, HEADER + 8)? as usize;
        if !(2..=3).contains(&channels) || !(8000..=96000).contains(&rate) || !(rate..=rate * 30).contains(&frames) {
            return None;
        }
        let bytes = frames.div_ceil(14) * 8;
        let mut after = HEADER + CHANNEL * channels;
        for i in 0..channels {
            let h = HEADER + CHANNEL * i;
            let start = word(data, h + 52)? as usize;
            if short(data, h)? != 1
                || usize::from(short(data, h + 2)?) != i
                || word(data, h + 4)? as usize != rate
                || word(data, h + 8)? as usize != frames
                || word(data, h + 12)? as usize != frames
                || word(data, h + 48)? as usize != start
                || word(data, h + 60)? != u32::MAX
                || start < after
                || start.checked_add(bytes)? > data.len()
            {
                return None;
            }
            after = start + bytes;
            for k in 0..i {
                let g = HEADER + CHANNEL * k;
                let other = word(data, g + 52)? as usize;
                if data[g + 16..g + 48] == data[h + 16..h + 48]
                    && data[other..other + PREFIX] == data[start..start + PREFIX]
                {
                    return None;
                }
            }
        }
        Some(Self { data, channels, rate, frames })
    }

    fn matches(&self, prefetch: &[u8]) -> bool {
        prefetch.starts_with(b"BWAV")
            && short(prefetch, 14) == Some(self.channels as u16)
            && (0..self.channels).all(|ch| {
                let h = HEADER + CHANNEL * ch;
                let Some(off) = word(prefetch, h + 52).map(|p| p as usize) else { return false };
                let Some(start) = word(self.data, h + 52).map(|p| p as usize) else { return false };
                prefetch.get(h..h + 8) == self.data.get(h..h + 8)
                    && prefetch.get(h + 16..h + 48) == self.data.get(h + 16..h + 48)
                    && (HEADER + CHANNEL * self.channels..=65536).contains(&off)
                    && prefetch.get(off..off + PREFIX) == self.data.get(start..start + PREFIX)
            })
    }
}

// Read only distinct cue positions from the asset's metadata. A malformed,
// sparse or ambiguous marker table is not a request for a guessed time.
struct Cues {
    opening: Vec<usize>,
    other: Vec<usize>,
}

impl Cues {
    fn read(data: &[u8], frames: usize, rate: usize) -> Option<Self> {
        if !data.starts_with(b"AMTA") {
            return None;
        }
        let count = word(data, 80)? as usize;
        if !(4..=64).contains(&count) || 84 + count * 16 > data.len() {
            return None;
        }
        let mut cues = Self { opening: Vec::new(), other: Vec::new() };
        let mut last = 0;
        for i in 0..count {
            let row = 84 + i * 16;
            let name_at = row + 4 + word(data, row + 4)? as usize;
            let text = data.get(name_at..)?;
            let end = text.iter().take(129).position(|&b| b == 0)?;
            let label = std::str::from_utf8(&text[..end]).ok()?.to_ascii_lowercase();
            let at = word(data, row + 8)? as usize;
            if label.is_empty() || !label.is_ascii() || at < last || at >= frames {
                return None;
            }
            last = at;
            let times =
                if label.contains("play") || label.contains("note") { &mut cues.other } else { &mut cues.opening };
            if times.last() != Some(&at) {
                times.push(at);
            }
        }
        ((4..12).contains(&cues.opening.len()) && cues.opening[0] < rate * 3 / 100 && spaced(&cues.opening, rate))
            .then_some(cues)
    }

    fn supports(&self, start: usize, rate: usize) -> bool {
        let Some(&last) = self.opening.last() else { return false };
        let join = start + start.div_ceil(2);
        let mut prior = last;
        for &at in self.other.iter().filter(|&&at| at > last + rate * 55 / 1000 && at <= join) {
            if !spaced(&[prior, at], rate) {
                return false;
            }
            prior = at;
        }
        start > last
    }
}

// At the renderer's bounded catch-up rate, leave three nominal game steps
// between distinct primary cues. Do not synthesise missing updates.
fn spaced(times: &[usize], rate: usize) -> bool {
    times.windows(2).all(|p| p[1].saturating_sub(p[0]) * 20 >= rate * 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_launch_releases_only_its_own_songs_for_the_next_registration() {
        let requested = AtomicU16::new(1);
        request(&requested, 3, |todo| {
            assert_eq!(todo, 2);
            request(&requested, 4, |_| true);
            false
        });
        assert_eq!(requested.load(Ordering::Acquire), 5);
        request(&requested, 7, |todo| {
            assert_eq!(todo, 2);
            true
        });
        assert_eq!(requested.load(Ordering::Acquire), 7);
        request(&requested, 7, |_| panic!("already requested"));
    }

    #[test]
    fn every_lookup_requires_one_unambiguous_standard_response() {
        let names = ["firstAnswer", "secondAnswer"];
        assert_eq!(source_for(&names, "ocar_first.bwav"), Some(0));
        assert_eq!(source_for(&names, "Ocar_Second.bwav"), Some(1));
        for file in ["ocar_answer.bwav", "ocar_first_demo.bwav", "preview_first.bwav", "../ocar_first.bwav"] {
            assert_eq!(source_for(&names, file), None);
        }
        assert!(single([1, 1].into_iter()).is_none());
        assert!(single(std::iter::empty::<u32>()).is_none());
    }

    #[test]
    fn malformed_sources_and_rushed_cues_leave_playback_alone() {
        assert!(Wave::parse(&[]).is_none());
        assert!(Wave::parse(b"BWAV").is_none());
        assert!(Sources::parse(b"BARS".to_vec(), Vec::new()).is_none());
        assert!(Cues::read(b"AMTA", 1000, 100).is_none());
        assert!(!spaced(&[10, 11], 100));
        assert!(spaced(&[10, 25], 100));
        let mut c = Cues { opening: vec![0, 20, 40, 60], other: vec![80] };
        assert!(c.supports(85, 100));
        assert!(!c.supports(60, 100));
        c.other.push(89);
        assert!(!c.supports(85, 100));
    }
}
