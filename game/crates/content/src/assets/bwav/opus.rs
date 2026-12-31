//! A BWAV of codec 2 (Opus) made from a mod's sound, in the place of one of the game's Opus streams: the title's music,
//! 6 channels of Opus, begun from a prefetch the title's event archive
//! keeps. No game file is in it: the layout is the one `host/audio_source.h` reads and `host/nn_codec.c` decodes, and
//! the encoding is the caller's ([`Encoder`]: in the game, the libopus it decodes with).
//!
//! Codec 2, as this writes it (the header and channel tables as [DSP-ADPCM's](super), the coefficients and ADPCM
//! context left 0):
//!
//! - Each channel's data where the game's stream has it (its channel table's offset, which the prefetch's copy of the
//!   table names too: the game goes on in each channel from there, in whichever file is served), packets of a constant
//!   size that fills the room to the next (the title's: 161 bytes, 64.4 kb/s): an Opus header chunk (u32 `0x80000001`, its size 0x18, then version 0,
//!   1 channel, 0 (u16: the frame's size is in each packet), 48000 (u32), the data chunk's offset 0x20 (u32), 0, 0,
//!   the pre-skip (u32)), a data chunk (u32 `0x80000004`, the packets' bytes), then packets: big-endian [size (u32),
//!   the encoder's final range (u32), the Opus packet], one a 20 ms frame (960 samples, mono).
//! - Only a stream that does not loop is written: a loop would have to start where a packet does.
//!
//! The game plays such a stream's first samples from its prefetch, which the event archive keeps and a mod's file does
//! not replace, then goes on in the stream file at the prefetch's end. The writer leaves the `lead` the caller gives
//! (the prefetch's length) silent: what the game's prefetch plays there (the title's: silence, measured) is not
//! doubled or cut, and the sound starts after it. The stream keeps the game's length and its CRC field, which tie it
//! to that prefetch.

use super::{CHANNEL, HEADER, NO_LOOP, RATE, align, channel, channels, crc_of, is_prefetch};
use crate::bin::{put_u16, put_u32};

/// Samples in a packet: 20 ms at 48 kHz.
pub const FRAME: usize = 960;
/// The decoder's pre-skip the header names: the encoder's look-ahead in its restricted low-delay mode (2.5 ms), as the
/// game's streams have it. The encoder is fed that many more samples at the end, so the last is whole.
pub const PRE_SKIP: usize = 120;
/// Channels at most.
pub const MAX_CHANNELS: usize = 8;
/// The codec's number in a channel's table.
pub const CODEC: u16 = 2;
/// Bits a second a channel, at most (where the game's stream leaves more room) and at least.
pub const MAX_BITS: u32 = 96_000;
/// See [`MAX_BITS`].
pub const MIN_BITS: u32 = 6_000;
/// The bytes of a channel's chunk headers, before its packets.
const CHUNKS: usize = 0x28;
/// The bytes before each packet: its length and its final range.
const PACKET_HEAD: usize = 8;

/// An Opus encoder of one channel at 48 kHz (restricted low delay), as the writer drives it: a fresh one for each
/// channel, made for a constant bitrate (each packet `bits / 400` bytes, so a channel fills the room the game's has),
/// fed [`FRAME`] samples at a time.
pub trait Encoder {
    /// One frame's packet and the encoder's final range after it.
    fn encode(&mut self, frame: &[i16]) -> Result<(Vec<u8>, u32), String>;
}

/// The game's Opus stream a sound replaces, from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    /// Its channels (the title's: 6).
    pub channels: usize,
    /// Its samples a channel: the made stream has as many.
    pub samples: usize,
    /// Its CRC field: the made stream has the same, which its prefetch carries too.
    pub crc: u32,
    /// The channels the sound's left and right go to (those of pan 0 and 1; a mono stream's one channel twice).
    pub left: usize,
    /// See `left`.
    pub right: usize,
    /// Where each channel's data starts in the game's file. The title's prefetch (its event archive's copy of these
    /// tables) names them, and the game reads each channel on from there in whichever file is served: a made stream
    /// puts its channels at the same places, or the game reads channels past the first from the middle of another's
    /// packets (and plays them silent).
    pub at: [u32; MAX_CHANNELS],
}

/// The game's stream `head` starts (its first bytes: 0x200 holds 6 channels' tables): `Err` with why it is not an
/// Opus stream this writes in its place.
pub fn stream(game: &str, head: &[u8]) -> Result<Stream, String> {
    let n = channels(head)
        .filter(|_| !is_prefetch(head))
        .ok_or_else(|| format!("the game's {game} is not a stream's BWAV"))?;
    if HEADER + n * CHANNEL > head.len() {
        return Err(format!("the game's {game}: its {n} channels' tables are past the bytes read"));
    }
    if n == 0 || n > MAX_CHANNELS {
        return Err(format!("the game's {game} is {n} channels: an Opus stream of 1 to {MAX_CHANNELS} is replaced"));
    }
    let first = channel(head, 0).ok_or_else(|| format!("the game's {game} has no channel"))?;
    let (mut left, mut right) = (0, 0);
    let mut at = [0u32; MAX_CHANNELS];
    for c in 0..n {
        let ch = channel(head, c).ok_or_else(|| format!("the game's {game} has no channel {c}"))?;
        if ch.codec != CODEC {
            return Err(format!("the game's {game} is codec {} (channel {c}), not Opus", ch.codec));
        }
        if ch.rate != RATE || ch.samples != first.samples {
            return Err(format!("the game's {game}: its channels differ in rate or length"));
        }
        if ch.loop_end != NO_LOOP {
            return Err(format!("the game's {game} loops: only an Opus stream that plays once is replaced yet"));
        }
        at[c] = ch.offset;
        let after = if c == 0 { align(HEADER + n * CHANNEL) as u32 } else { at[c - 1] + 1 };
        if ch.offset < after || !(ch.offset as usize).is_multiple_of(0x40) {
            return Err(format!(
                "the game's {game}: its channel {c}'s data is not where a stream's is (after the last)"
            ));
        }
        match ch.pan {
            0 => left = c,
            1 => right = c,
            _ => {}
        }
    }
    if n == 1 {
        right = left;
    }
    Ok(Stream { channels: n, samples: first.samples as usize, crc: crc_of(head).unwrap_or(0), left, right, at })
}

/// The constant bitrate whose packets fill the narrowest room the game's stream has between two channels' data (its
/// chunks' headers, then each frame's packet and its head), within [`MIN_BITS`]..=[`MAX_BITS`].
fn bits_for(stream: &Stream) -> Result<u32, String> {
    let packets = (stream.samples + PRE_SKIP).div_ceil(FRAME);
    let room = stream.at[..stream.channels].windows(2).map(|w| (w[1] - w[0]) as usize).min();
    let Some(room) = room else { return Ok(MAX_BITS) };
    let bytes = room.saturating_sub(CHUNKS) / packets.max(1);
    let bits = (bytes.saturating_sub(PACKET_HEAD) * 8 * RATE as usize / FRAME) as u32;
    if bits < MIN_BITS {
        return Err(format!("the game's stream leaves {room} bytes a channel: too few for its {packets} packets"));
    }
    Ok(bits.min(MAX_BITS))
}

/// One channel's data: the header and data chunks, then each frame's packet.
fn channel_data(samples: &[i16], encoder: &mut dyn Encoder) -> Result<Vec<u8>, String> {
    let mut packets = Vec::new();
    let mut frame = [0i16; FRAME];
    let fed = (samples.len() + PRE_SKIP).div_ceil(FRAME) * FRAME;
    for at in (0..fed).step_by(FRAME) {
        for (k, s) in frame.iter_mut().enumerate() {
            *s = samples.get(at + k).copied().unwrap_or(0);
        }
        let (packet, range) = encoder.encode(&frame)?;
        if packet.is_empty() || packet.len() > 1275 {
            return Err(format!("the Opus encoder made a packet of {} bytes", packet.len()));
        }
        packets.extend_from_slice(&(packet.len() as u32).to_be_bytes());
        packets.extend_from_slice(&range.to_be_bytes());
        packets.extend_from_slice(&packet);
    }
    let mut d = vec![0u8; 0x28];
    put_u32(&mut d, 0, 0x8000_0001);
    put_u32(&mut d, 4, 0x18);
    d[9] = 1;
    put_u32(&mut d, 0x0c, RATE);
    put_u32(&mut d, 0x10, 0x20);
    put_u32(&mut d, 0x1c, PRE_SKIP as u32);
    put_u32(&mut d, 0x20, 0x8000_0004);
    put_u32(&mut d, 0x24, packets.len() as u32);
    d.extend_from_slice(&packets);
    Ok(d)
}

/// A sound of 48 kHz (`left` and `right`, the same length; a mono sound gives the same twice) made the game's Opus
/// `stream`: `lead` samples of silence, then the sound, cut to the stream's length (faded out over its last half
/// second when cut) or ended with silence. Its left and right go to the stream's channels of pan 0 and 1, the others
/// silent. Each channel is put where the game's is ([`Stream::at`]), at the constant bitrate that fills the room between
/// them (the title's: 64.4 kb/s, as the game's own; at most [`MAX_BITS`]). `encoder` makes a fresh encoder for a channel
/// at the bits a second given.
pub fn write(
    left: &[i16],
    right: &[i16],
    stream: &Stream,
    lead: usize,
    encoder: &mut dyn FnMut(u32) -> Result<Box<dyn Encoder>, String>,
) -> Result<Vec<u8>, String> {
    if left.len() != right.len() {
        return Err("a sound's left and right differ in length".into());
    }
    if lead >= stream.samples {
        return Err(format!("the lead of {lead} samples leaves no room in the stream's {}", stream.samples));
    }
    let bits = bits_for(stream)?;
    let mut encoder = || encoder(bits);
    let room = stream.samples - lead;
    let place = |side: &[i16]| -> Vec<i16> {
        let mut out = vec![0i16; stream.samples];
        let n = side.len().min(room);
        out[lead..lead + n].copy_from_slice(&side[..n]);
        if side.len() > room {
            let fade = (RATE as usize / 2).min(n);
            for i in 0..fade {
                let at = lead + n - fade + i;
                out[at] = (f64::from(out[at]) * (1.0 - i as f64 / fade as f64)) as i16;
            }
        }
        out
    };
    let mut made: Vec<Option<std::rc::Rc<Vec<u8>>>> = vec![None; stream.channels];
    let l = std::rc::Rc::new(channel_data(&place(left), encoder()?.as_mut())?);
    made[stream.left] = Some(l.clone());
    if stream.right != stream.left {
        made[stream.right] = Some(std::rc::Rc::new(if left == right {
            (*l).clone()
        } else {
            channel_data(&place(right), encoder()?.as_mut())?
        }));
    }
    if made.iter().any(Option::is_none) {
        let silent = std::rc::Rc::new(channel_data(&vec![0; stream.samples], encoder()?.as_mut())?);
        for m in made.iter_mut().filter(|m| m.is_none()) {
            *m = Some(silent.clone());
        }
    }
    let data: Vec<std::rc::Rc<Vec<u8>>> = made.into_iter().flatten().collect();
    let at: Vec<usize> = stream.at[..stream.channels].iter().map(|&a| a as usize).collect();
    for (c, d) in data.iter().enumerate() {
        if let Some(&next) = at.get(c + 1)
            && at[c] + d.len() > next
        {
            return Err(format!(
                "channel {c} made {} bytes, past the {} the game's stream has for it (an encoder not at a constant bitrate?)",
                d.len(),
                next - at[c]
            ));
        }
    }
    let end = align(at[stream.channels - 1] + data[stream.channels - 1].len());
    let mut b = vec![0u8; end];
    b[..4].copy_from_slice(b"BWAV");
    put_u16(&mut b, 4, 0xFEFF);
    put_u16(&mut b, 6, 1);
    put_u32(&mut b, 8, stream.crc);
    put_u16(&mut b, 0x0e, stream.channels as u16);
    let n32 = stream.samples as u32;
    for (c, d) in data.iter().enumerate() {
        b[at[c]..at[c] + d.len()].copy_from_slice(d);
        let h = HEADER + c * CHANNEL;
        put_u16(&mut b, h, CODEC);
        put_u16(&mut b, h + 2, if stream.channels == 1 { 2 } else { c as u16 });
        put_u32(&mut b, h + 4, RATE);
        put_u32(&mut b, h + 8, n32);
        put_u32(&mut b, h + 0x0c, n32);
        put_u32(&mut b, h + 0x30, at[c] as u32);
        put_u32(&mut b, h + 0x34, at[c] as u32);
        put_u32(&mut b, h + 0x38, 1);
        put_u32(&mut b, h + 0x3c, NO_LOOP);
    }
    Ok(b)
}

/// A made stream's channel `ch` read back: its packets ([final range, packet]), for a check of what was written.
pub fn packets(b: &[u8], ch: usize) -> Option<Vec<(u32, Vec<u8>)>> {
    let c = channel(b, ch).filter(|c| c.codec == CODEC)?;
    let at = c.offset as usize;
    let word = |o: usize| b.get(o..o + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    if word(at)? != 0x8000_0001 || word(at + 0x20)? != 0x8000_0004 {
        return None;
    }
    let end = at + 0x28 + word(at + 0x24)? as usize;
    let mut p = at + 0x28;
    let mut out = Vec::new();
    while p < end {
        let be = |o: usize| b.get(o..o + 4).map(|w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]));
        let n = be(p)? as usize;
        out.push((be(p + 4)?, b.get(p + 8..p + 8 + n)?.to_vec()));
        p += 8 + n;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in encoder: each packet the frame's first sample and its peak, so a test sees what each frame held.
    struct Echo;
    impl Encoder for Echo {
        fn encode(&mut self, frame: &[i16]) -> Result<(Vec<u8>, u32), String> {
            let peak = frame.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            let mut p = vec![0xF8];
            p.extend_from_slice(&peak.to_be_bytes());
            Ok((p, u32::from(peak)))
        }
    }
    fn echo(_bits: u32) -> Result<Box<dyn Encoder>, String> {
        Ok(Box::new(Echo))
    }
    /// The bytes the game's stream has a channel in [`game_head`].
    const STRIDE: u32 = 0x1000;

    /// A game-like 6-channel Opus stream's header: pans 0 to 5, `samples` long, no loop.
    fn game_head(channels: usize, samples: u32) -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[..4].copy_from_slice(b"BWAV");
        put_u16(&mut b, 4, 0xFEFF);
        put_u16(&mut b, 6, 1);
        put_u32(&mut b, 8, 0x1234_5678);
        put_u16(&mut b, 0x0e, channels as u16);
        for c in 0..channels {
            let h = HEADER + c * CHANNEL;
            put_u16(&mut b, h, CODEC);
            put_u16(&mut b, h + 2, c as u16);
            put_u32(&mut b, h + 4, RATE);
            put_u32(&mut b, h + 8, samples);
            put_u32(&mut b, h + 0x0c, samples);
            put_u32(&mut b, h + 0x3c, NO_LOOP);
            for o in [0x30, 0x34] {
                put_u32(&mut b, h + o, 0x200 + STRIDE * c as u32);
            }
        }
        b
    }

    #[test]
    fn the_game_s_opus_stream_is_read_and_others_refused() {
        let s = stream("t.bwav", &game_head(6, 96_000)).unwrap();
        let mut at = [0; MAX_CHANNELS];
        for (c, a) in at.iter_mut().take(6).enumerate() {
            *a = 0x200 + STRIDE * c as u32;
        }
        assert_eq!(s, Stream { channels: 6, samples: 96_000, crc: 0x1234_5678, left: 0, right: 1, at });
        let mut adpcm = game_head(2, 96_000);
        put_u16(&mut adpcm, HEADER, 1);
        assert!(stream("t.bwav", &adpcm).unwrap_err().contains("not Opus"));
        for (field, other) in [(4, RATE / 2), (8, 95_999)] {
            let mut uneven = game_head(6, 96_000);
            put_u32(&mut uneven, HEADER + CHANNEL + field, other);
            assert!(stream("t.bwav", &uneven).is_err_and(|e| e.contains("differ in rate or length")), "{field}");
        }
        let mut looping = game_head(6, 96_000);
        put_u32(&mut looping, HEADER + 0x3c, 100);
        assert!(stream("t.bwav", &looping).unwrap_err().contains("loops"));
        let mut prefetch = game_head(6, 96_000);
        put_u16(&mut prefetch, 0x0c, 1);
        assert!(stream("t.bwav", &prefetch).is_err(), "a prefetch is no stream");
        let mut backwards = game_head(6, 96_000);
        put_u32(&mut backwards, HEADER + CHANNEL + 0x30, 0x100);
        assert!(stream("t.bwav", &backwards).unwrap_err().contains("not where"));
    }

    #[test]
    fn each_channel_is_where_the_game_s_is_at_the_bitrate_that_fills_its_room() {
        // (the title's own: 6 channels 0xCB6C0 bytes apart, 4930 packets: 161 bytes each, 64.4 kb/s)
        let mut head = game_head(6, 4_731_937);
        for c in 0..6 {
            put_u32(&mut head, HEADER + c * CHANNEL + 0x30, 0x200 + 0xCB6C0 * c as u32);
        }
        let s = stream("t.bwav", &head).unwrap();
        assert_eq!(bits_for(&s), Ok(64_400));
        // (a stream with no room between channels to speak of: refused; one channel: the most)
        let small = stream("t.bwav", &game_head(6, 960_000)).unwrap();
        assert!(bits_for(&small).unwrap_err().contains("too few"));
        assert_eq!(bits_for(&stream("t.bwav", &game_head(1, 960_000)).unwrap()), Ok(MAX_BITS));
        // (the stand-in's 3-byte packets: each channel written at the game's place, the header naming it)
        let s = stream("t.bwav", &game_head(6, 9_600)).unwrap();
        let mut asked = Vec::new();
        let b = write(&[1; 4_800], &[2; 4_800], &s, 0, &mut |bits| {
            asked.push(bits);
            echo(bits)
        })
        .unwrap();
        assert!(asked.iter().all(|&b| b == MAX_BITS), "room to spare: the most");
        for c in 0..6 {
            assert_eq!(channel(&b, c).unwrap().offset, 0x200 + STRIDE * c as u32);
            assert_eq!(&b[0x200 + STRIDE as usize * c..][..4], &0x8000_0001u32.to_le_bytes());
        }
        // (a channel made bigger than its room: refused, not written over the next)
        struct Big;
        impl Encoder for Big {
            fn encode(&mut self, _: &[i16]) -> Result<(Vec<u8>, u32), String> {
                Ok((vec![0; 1000], 0))
            }
        }
        let err = write(&[1; 4_800], &[2; 4_800], &s, 0, &mut |_| Ok(Box::new(Big))).unwrap_err();
        assert!(err.contains("past the"), "{err}");
    }

    #[test]
    fn the_sound_follows_the_lead_on_pans_0_and_1_and_the_rest_is_silent() {
        let s = stream("t.bwav", &game_head(6, 9_600)).unwrap();
        let left = vec![1000i16; 4_800];
        let right = vec![-2000i16; 4_800];
        let b = write(&left, &right, &s, 1_920, &mut echo).unwrap();
        assert_eq!(crc_of(&b), Some(0x1234_5678), "the game's CRC field, which its prefetch carries");
        assert_eq!(channels(&b), Some(6));
        for c in 0..6 {
            let ch = channel(&b, c).unwrap();
            assert_eq!((ch.codec, ch.pan, ch.samples, ch.loop_end), (CODEC, c as u16, 9_600, NO_LOOP));
            assert_eq!(ch.offset % 0x40, 0, "on a 0x40 boundary");
            let p = packets(&b, c).unwrap();
            // (the length and the pre-skip, in whole frames: 9600 + 120 -> 11 frames)
            assert_eq!(p.len(), 11);
            let peaks: Vec<u32> = p.iter().map(|(r, _)| *r).collect();
            match c {
                0 => assert_eq!(peaks, [0, 0, 1000, 1000, 1000, 1000, 1000, 0, 0, 0, 0]),
                1 => assert_eq!(peaks, [0, 0, 2000, 2000, 2000, 2000, 2000, 0, 0, 0, 0]),
                _ => assert!(peaks.iter().all(|&v| v == 0), "channel {c} silent"),
            }
        }
    }

    #[test]
    fn a_sound_longer_than_the_stream_is_cut_with_a_fade() {
        let s = stream("t.bwav", &game_head(2, 48_000)).unwrap();
        let side = vec![8000i16; 96_000];
        let b = write(&side, &side, &s, 0, &mut echo).unwrap();
        let p = packets(&b, 0).unwrap();
        assert_eq!(p.len(), 51);
        assert_eq!(p[0].0, 8000);
        assert!(p[26].0 < 8000 && p[26].0 > 7000, "fading from half a second before the end");
        assert!(p[49].0 < 400, "nearly silent at the end: {}", p[49].0);
        assert!(write(&side, &side, &s, 48_000, &mut echo).is_err(), "a lead with no room");
    }
}
