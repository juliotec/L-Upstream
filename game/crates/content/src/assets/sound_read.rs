//! One of the game's sounds (a BWAV) made a file the player's own programs open: what `mod catalog` writes of a sound,
//! on the player's PC, from their own game. Nothing of the game is here: the header is read by [`bwav`](super::bwav).
//!
//! - **DSP-ADPCM** (codec 1) is decoded, as the game's mixer decodes it, into a WAV of 16-bit PCM.
//! - **Opus** (codec 2) is not decoded: its packets are put as they are in an Ogg Opus file (RFC 7845). The game keeps
//!   each channel as a mono stream of its own (one 20 ms frame a packet, after an 8-byte header), so a file of several
//!   channels holds as many mono streams, side by side in each Ogg packet (RFC 6716, appendix B).
//!
//! A channel's pan is its speaker: 0 left, 1 right, 2 centre, 3 the low one, 4 and 5 behind, left and right (a mono
//! sound's is 2). That 3 is the low one is taken from the others' places, the order a WAV has them in.
//!
//! A sound archive (BARS) keeps short sounds whole, and only the beginning of a streamed one (its prefetch): that one
//! is refused here, the whole sound being the stream file of its name.
//!
//! Each file made carries its caller's mark, a `NAME=value` text: a comment in an Ogg file, the `ICMT` (its comment) of
//! a WAV.
//!
//! A damaged file is an error, never a panic, and nothing is made that is larger than [`MAX_BYTES`].

use super::bwav::{self, CHANNEL, HEADER};
use crate::bin::{array_at, u32_at};

/// The largest file made of a sound.
pub const MAX_BYTES: u64 = 512 << 20;

/// The longest mark.
const MARK_MAX: usize = 1024;
/// Samples in one of the game's Opus frames (20 ms at 48 kHz), and the only rate they have.
const FRAME: u64 = 960;
const OPUS_RATE: u32 = 48_000;
/// Frames in one page of an Ogg file: a second.
const PAGE_FRAMES: usize = 50;

/// How a sound's samples are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// DSP-ADPCM: made a WAV.
    Adpcm,
    /// Opus: put in an Ogg file as it is.
    Opus,
}

/// What a sound's header says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// How its samples are kept.
    pub codec: Codec,
    /// Its channels, 1 to 8.
    pub channels: usize,
    /// Its rate.
    pub rate: u32,
    /// Its samples, a channel.
    pub samples: u32,
    /// Where it loops, when it does: from the first sample to the one before the second.
    pub looped: Option<(u32, u32)>,
    /// Only the beginning of a streamed sound is here.
    pub prefetch: bool,
}

impl Info {
    /// What the file made of it ends in.
    #[must_use]
    pub const fn end(&self) -> &'static str {
        match self.codec {
            Codec::Adpcm => ".wav",
            Codec::Opus => ".ogg",
        }
    }

    /// How long it is, played once.
    #[must_use]
    pub fn seconds(&self) -> f64 {
        f64::from(self.samples) / f64::from(self.rate)
    }

    /// About how large the file made of it is, from its own size `from`.
    #[must_use]
    pub fn bytes(&self, from: u64) -> u64 {
        match self.codec {
            Codec::Adpcm => wav_head(self.channels) as u64 + u64::from(self.samples) * self.channels as u64 * 2,
            Codec::Opus => from,
        }
    }
}

/// What the sound `b` starts is. Its header is enough: 0x10 bytes and 0x4c a channel (0x270 for any).
pub fn info(b: &[u8]) -> Result<Info, String> {
    let channels = bwav::channels(b).ok_or("not one of the game's sounds (BWAV), or its header is cut short")?;
    let first = bwav::channel(b, 0).ok_or("it has no channel")?;
    for c in 1..channels {
        let other = bwav::channel(b, c).ok_or("a channel's header is cut short")?;
        if (other.codec, other.rate, other.samples) != (first.codec, first.rate, first.samples) {
            return Err(format!("its channels 0 and {c} differ in codec, rate or length"));
        }
    }
    let codec = match first.codec {
        1 => Codec::Adpcm,
        2 => Codec::Opus,
        n => return Err(format!("codec {n} is not read")),
    };
    if !(1_000..=192_000).contains(&first.rate) {
        return Err(format!("a rate of {} Hz", first.rate));
    }
    if codec == Codec::Opus && first.rate != OPUS_RATE {
        return Err(format!("Opus at {} Hz: only {OPUS_RATE} is read", first.rate));
    }
    let looped = (first.loop_end != u32::MAX && first.loop_start < first.loop_end && first.loop_end <= first.samples)
        .then_some((first.loop_start, first.loop_end));
    Ok(Info { codec, channels, rate: first.rate, samples: first.samples, looped, prefetch: bwav::is_prefetch(b) })
}

/// The whole sound `b` as a file: a WAV or an Ogg Opus one ([`Info::end`]), with the comment `mark` (`NAME=value`).
pub fn file(b: &[u8], mark: &str) -> Result<Vec<u8>, String> {
    if mark.len() > MARK_MAX || !mark.contains('=') {
        return Err("its mark is no NAME=value, or too long".into());
    }
    let i = info(b)?;
    if i.prefetch {
        return Err("only its beginning is here: the whole sound is the stream of its name".into());
    }
    if i.samples == 0 {
        return Err("it is empty".into());
    }
    let size = i.bytes(b.len() as u64);
    if size > MAX_BYTES {
        return Err(format!("{} MB as a file: at most {} are written", size >> 20, MAX_BYTES >> 20));
    }
    match i.codec {
        Codec::Adpcm => wav(b, &i, mark),
        Codec::Opus => ogg(b, &i, mark),
    }
}

/// Each channel's table with its speaker (its pan), in the speakers' order; `Err` when two have the same one, or one is
/// no speaker.
fn speakers(b: &[u8], channels: usize) -> Result<Vec<bwav::Channel>, String> {
    let mut all: Vec<_> = (0..channels).filter_map(|c| bwav::channel(b, c)).collect();
    all.sort_by_key(|c| c.pan);
    if all.len() != channels || all.iter().any(|c| c.pan > 5) || all.windows(2).any(|w| w[0].pan == w[1].pan) {
        return Err("its channels are not a speaker each".into());
    }
    Ok(all)
}

// ---- WAV ----

/// A WAV's header's size: more than two channels name their speakers in a longer one.
const fn wav_head(channels: usize) -> usize {
    if channels > 2 { 68 } else { 44 }
}

/// The sub-format of a longer header: plain PCM.
const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];

fn wav(b: &[u8], i: &Info, mark: &str) -> Result<Vec<u8>, String> {
    let (n, wide) = (i.samples as usize, i.channels * 2);
    let channels = speakers(b, i.channels)?;
    let need = bwav::adpcm_bytes(n);
    // (every channel's samples are found before anything is made: what a file says of its length is not believed)
    let data: Vec<&[u8]> = channels
        .iter()
        .map(|c| (c.offset as usize).checked_add(need).and_then(|end| b.get(c.offset as usize..end)))
        .collect::<Option<_>>()
        .ok_or("its samples are cut short")?;

    // (the comment: a NUL ends it, and a chunk is of an even size)
    let mut comment = mark.as_bytes().to_vec();
    comment.push(0);
    let said = comment.len() as u32;
    comment.resize(comment.len().next_multiple_of(2), 0);

    let (head, bytes) = (wav_head(i.channels), n * wide);
    let mut out = Vec::with_capacity(head + bytes + 20 + comment.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((head - 8 + bytes + 20 + comment.len()) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&((head - 28) as u32).to_le_bytes());
    let long = i.channels > 2;
    out.extend_from_slice(&(if long { 0xFFFEu16 } else { 1 }).to_le_bytes());
    out.extend_from_slice(&(i.channels as u16).to_le_bytes());
    out.extend_from_slice(&i.rate.to_le_bytes());
    out.extend_from_slice(&(i.rate * wide as u32).to_le_bytes());
    out.extend_from_slice(&(wide as u16).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    if long {
        out.extend_from_slice(&22u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(&channels.iter().fold(0u32, |m, c| m | (1 << c.pan)).to_le_bytes());
        out.extend_from_slice(&PCM_GUID);
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(bytes as u32).to_le_bytes());
    out.resize(head + bytes, 0);
    for (k, (c, data)) in channels.iter().zip(data).enumerate() {
        for (s, v) in bwav::adpcm_decode(data, n, &c.coefs).into_iter().enumerate() {
            let at = head + s * wide + 2 * k;
            out[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
    }
    out.extend_from_slice(b"LIST");
    out.extend_from_slice(&(12 + comment.len() as u32).to_le_bytes());
    out.extend_from_slice(b"INFOICMT");
    out.extend_from_slice(&said.to_le_bytes());
    out.extend_from_slice(&comment);
    Ok(out)
}

// ---- Ogg Opus ----

/// A channel's Opus packets, read one by one: counted, then again as they are written. No list of them is kept, as a
/// damaged file can name millions.
#[derive(Clone, Copy)]
struct Packets<'a> {
    rest: &'a [u8],
    /// The samples to leave out at its start.
    skip: u32,
}

const CUT: &str = "its Opus packets are cut short";

impl<'a> Packets<'a> {
    fn of(b: &'a [u8], c: &bwav::Channel) -> Result<Self, String> {
        let at = c.offset as usize;
        let word = |k: usize| at.checked_add(k).and_then(|o| u32_at(b, o)).ok_or(CUT);
        if word(0)? != 0x8000_0001 || word(0x10)? != 0x20 || word(0x20)? != 0x8000_0004 {
            return Err("its Opus header is not the one the game writes".into());
        }
        let (skip, size) = (word(0x1c)?, word(0x24)? as usize);
        let rest = b.get(at + 0x28..).and_then(|r| r.get(..size)).ok_or(CUT)?;
        Ok(Self { rest, skip })
    }

    /// How many there are, each read.
    fn count(mut self) -> Result<u64, String> {
        let mut n = 0;
        while !self.rest.is_empty() {
            self.packet()?;
            n += 1;
        }
        Ok(n)
    }

    /// The next one, without its header.
    fn packet(&mut self) -> Result<&'a [u8], String> {
        let n = array_at::<4>(self.rest, 0).map(u32::from_be_bytes).ok_or(CUT)? as usize;
        let packet = self.rest.get(8..).and_then(|r| r.get(..n)).ok_or(CUT)?;
        // (its first byte: how it was made and how long it is, one channel or two, and how many frames)
        let toc = *packet.first().ok_or("an empty Opus packet")?;
        let twenty_ms = match toc >> 3 {
            k @ 0..12 => k % 4 == 1,
            k @ 12..16 => k % 2 == 1,
            k => k % 4 == 3,
        };
        if !twenty_ms || toc & 7 != 0 || n > 1276 {
            return Err("an Opus packet that is not one mono frame of 20 ms".into());
        }
        self.rest = &self.rest[8 + n..];
        Ok(packet)
    }
}

/// The channels' order in an Ogg Opus file (RFC 7845, 5.1.1.2), as speakers.
fn ogg_order(channels: usize) -> Option<&'static [u16]> {
    match channels {
        1 => Some(&[2]),
        2 => Some(&[0, 1]),
        6 => Some(&[0, 2, 1, 4, 5, 3]),
        _ => None,
    }
}

fn ogg(b: &[u8], i: &Info, mark: &str) -> Result<Vec<u8>, String> {
    let channels = speakers(b, i.channels)?;
    let order = ogg_order(i.channels).ok_or_else(|| format!("Opus of {} channels is not written", i.channels))?;
    let mapping: Vec<u8> = order
        .iter()
        .map(|&p| channels.iter().position(|c| c.pan == p).map(|k| k as u8))
        .collect::<Option<_>>()
        .ok_or("its channels are not the speakers of a file of as many")?;
    let mut streams = channels.iter().map(|c| Packets::of(b, c)).collect::<Result<Vec<_>, _>>()?;
    // (each has its own: what is written is then no larger than what was read)
    if streams.iter().map(|s| s.rest.len() as u64).sum::<u64>() > b.len() as u64 {
        return Err("its channels share their Opus packets".into());
    }
    let (skip, count) = (streams[0].skip, streams[0].count()?);
    for s in &streams[1..] {
        if s.count()? != count || s.skip != skip {
            return Err("its channels have not as many Opus packets each".into());
        }
    }
    let held = count * FRAME;
    if count == 0 || held < u64::from(i.samples) || u64::from(skip) >= held {
        return Err("its Opus packets do not hold its samples".into());
    }
    // (the sound's end, after what is left out at its start: no frame past it is written, and the last one's samples
    // past it are not played. 946 of the game's 7,786 Opus sounds, all but one of them voice lines, have no frame for
    // their last samples, 119 at most, 2.5 ms: the file made of one ends where its frames do)
    let last = (u64::from(skip) + u64::from(i.samples)).min(held);
    let count = last.div_ceil(FRAME);
    let skip = u16::try_from(skip).map_err(|_| "its Opus header is not the one the game writes")?;

    let mut head = b"OpusHead\x01".to_vec();
    head.push(i.channels as u8);
    head.extend_from_slice(&skip.to_le_bytes());
    head.extend_from_slice(&i.rate.to_le_bytes());
    head.extend_from_slice(&[0, 0]);
    if i.channels == 1 {
        head.push(0);
    } else {
        head.extend_from_slice(&[1, i.channels as u8, 0]);
        head.extend_from_slice(&mapping);
    }
    let maker = b"longshot";
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&(maker.len() as u32).to_le_bytes());
    tags.extend_from_slice(maker);
    tags.extend_from_slice(&1u32.to_le_bytes());
    tags.extend_from_slice(&(mark.len() as u32).to_le_bytes());
    tags.extend_from_slice(mark.as_bytes());

    let mut out = Pages { out: Vec::with_capacity(b.len()), serial: bwav::crc_of(b).unwrap_or(0), page: 0 };
    out.put(FIRST, 0, &[head]);
    out.put(0, 0, &[tags]);
    let (mut at, mut read) = (0, 0);
    let mut page: Vec<Vec<u8>> = Vec::with_capacity(PAGE_FRAMES);
    while at < count {
        while read < count && page.len() < PAGE_FRAMES {
            page.push(together(&mut streams)?);
            read += 1;
        }
        // (a page holds at most 255 pieces of 255 bytes: as many frames as fit, the others for the next)
        let (mut pieces, mut fit) = (0, 0);
        for p in &page {
            pieces += p.len() / 255 + 1;
            if pieces > 255 {
                break;
            }
            fit += 1;
        }
        if fit == 0 {
            return Err("an Opus packet too large for a page".into());
        }
        at += fit as u64;
        let (flags, place) = if at == count { (LAST, last) } else { (0, at * FRAME) };
        out.put(flags, place, &page[..fit]);
        page.drain(..fit);
    }
    Ok(out.out)
}

/// The channels' next packets as one: each but the last with its frame's length after its first byte (RFC 6716,
/// appendix B: a packet that says where it ends).
fn together(streams: &mut [Packets<'_>]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let all = streams.len();
    for (c, s) in streams.iter_mut().enumerate() {
        let p = s.packet()?;
        if c + 1 == all {
            out.extend_from_slice(p);
            continue;
        }
        let n = p.len() - 1;
        out.push(p[0]);
        if n < 252 {
            out.push(n as u8);
        } else {
            // (252 to 255, then the rest in fours)
            let low = 252 + (n & 3);
            out.extend_from_slice(&[low as u8, ((n - low) / 4) as u8]);
        }
        out.extend_from_slice(&p[1..]);
    }
    Ok(out)
}

const FIRST: u8 = 2;
const LAST: u8 = 4;

/// An Ogg file as its pages are written.
struct Pages {
    out: Vec<u8>,
    serial: u32,
    page: u32,
}

impl Pages {
    /// One page of whole packets: at most 255 pieces, the caller's to see to.
    fn put(&mut self, flags: u8, place: u64, packets: &[Vec<u8>]) {
        let from = self.out.len();
        self.out.extend_from_slice(b"OggS\0");
        self.out.push(flags);
        self.out.extend_from_slice(&place.to_le_bytes());
        self.out.extend_from_slice(&self.serial.to_le_bytes());
        self.out.extend_from_slice(&self.page.to_le_bytes());
        self.out.extend_from_slice(&[0; 4]);
        let mut pieces = Vec::new();
        for p in packets {
            pieces.resize(pieces.len() + p.len() / 255, 255);
            pieces.push((p.len() % 255) as u8);
        }
        self.out.push(pieces.len() as u8);
        self.out.extend_from_slice(&pieces);
        for p in packets {
            self.out.extend_from_slice(p);
        }
        let sum = page_sum(&self.out[from..]);
        self.out[from + 22..from + 26].copy_from_slice(&sum.to_le_bytes());
        self.page += 1;
    }
}

/// An Ogg page's checksum (RFC 3533: 0x04c11db7, the high bit first, from 0), its own four bytes taken as 0.
fn page_sum(page: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut v = (i as u32) << 24;
            let mut k = 0;
            while k < 8 {
                v = if v & 0x8000_0000 != 0 { (v << 1) ^ 0x04C1_1DB7 } else { v << 1 };
                k += 1;
            }
            t[i] = v;
            i += 1;
        }
        t
    };
    page.iter().fold(0, |sum, &x| (sum << 8) ^ TABLE[usize::from((sum >> 24) as u8 ^ x)])
}

/// The size of a sound's header for `channels` channels: what [`info`] needs of it.
#[must_use]
pub const fn header(channels: usize) -> usize {
    HEADER + channels * CHANNEL
}

#[cfg(test)]
mod tests;
