//! On made-up sounds only: none of the game's is needed, or here.

use super::*;
use crate::bin::{put_u16, put_u32, u16_at};

const MARK: &str = "made_by=test";
/// The chunk a WAV has it in.
const NOTE: &[u8] = b"LIST\x1a\0\0\0INFOICMT\x0d\0\0\0made_by=test\0\0";

fn file(b: &[u8]) -> Result<Vec<u8>, String> {
    super::file(b, MARK)
}

/// A sound of `codec` whose channels have these pans and these bytes, `samples` long.
fn bwav(codec: u16, samples: u32, channels: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut b = vec![0u8; header(channels.len())];
    b[..4].copy_from_slice(b"BWAV");
    put_u16(&mut b, 4, 0xFEFF);
    put_u32(&mut b, 8, 0x1234_5678);
    put_u16(&mut b, 0x0e, channels.len() as u16);
    for (c, (pan, data)) in channels.iter().enumerate() {
        let (h, at) = (HEADER + c * CHANNEL, b.len() as u32);
        put_u16(&mut b, h, codec);
        put_u16(&mut b, h + 2, *pan);
        put_u32(&mut b, h + 4, 48_000);
        put_u32(&mut b, h + 8, samples);
        put_u32(&mut b, h + 0x30, at);
        put_u32(&mut b, h + 0x3c, u32::MAX);
        b.extend_from_slice(data);
    }
    b
}

/// A frame of ADPCM without prediction whose 14 samples are all `v` (-8 to 7).
fn flat(v: i8) -> Vec<u8> {
    let nibble = v as u8 & 0xF;
    let mut f = vec![0u8];
    f.extend([nibble << 4 | nibble; 7]);
    f
}

/// A channel's Opus data as the game keeps it: its header, then each packet after its size and its final range.
fn opus(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; 0x28];
    put_u32(&mut b, 0, 0x8000_0001);
    put_u32(&mut b, 4, 0x18);
    put_u32(&mut b, 0x0c, 48_000);
    put_u32(&mut b, 0x10, 0x20);
    put_u32(&mut b, 0x1c, 120);
    put_u32(&mut b, 0x20, 0x8000_0004);
    for p in packets {
        b.extend_from_slice(&(p.len() as u32).to_be_bytes());
        b.extend_from_slice(&[9; 4]);
        b.extend_from_slice(p);
    }
    let size = b.len() as u32 - 0x28;
    put_u32(&mut b, 0x24, size);
    b
}

/// A packet that says it is one mono frame of 20 ms, `n` bytes long after its first.
fn packet(n: usize, v: u8) -> Vec<u8> {
    let mut p = vec![31 << 3];
    p.resize(1 + n, v);
    p
}

/// An Ogg file's pages: each one's flags, place and packets.
fn pages(mut b: &[u8]) -> Vec<(u8, u64, Vec<Vec<u8>>)> {
    let mut all = Vec::new();
    while !b.is_empty() {
        assert_eq!(&b[..5], b"OggS\0");
        assert_eq!(u32_at(b, 18), Some(all.len() as u32), "the page's number");
        let sizes = &b[27..27 + usize::from(b[26])];
        let head = 27 + sizes.len();
        let len = head + sizes.iter().map(|&s| usize::from(s)).sum::<usize>();
        let mut plain = b[..len].to_vec();
        plain[22..26].fill(0);
        assert_eq!(u32_at(b, 22), Some(page_sum(&plain)));
        let (mut packets, mut open, mut at) = (Vec::new(), Vec::new(), head);
        for &s in sizes {
            open.extend_from_slice(&b[at..at + usize::from(s)]);
            at += usize::from(s);
            if s < 255 {
                packets.push(std::mem::take(&mut open));
            }
        }
        assert!(open.is_empty(), "a packet goes on past its page");
        all.push((b[5], u64::from_le_bytes(b[6..14].try_into().unwrap()), packets));
        b = &b[len..];
    }
    all
}

#[test]
fn a_page_s_checksum_is_the_one_the_format_names() {
    // (the CRC-32 of its polynomial, not reflected, from 0 and not inverted: its check value for these nine digits)
    assert_eq!(page_sum(b"123456789"), 0x89A1_897F);
}

#[test]
fn a_stereo_adpcm_sound_is_a_wav_of_its_samples() {
    let pcm: Vec<i16> = (0..400i16).flat_map(|k| [k * 20, -k * 10]).collect();
    let b = bwav::write(&pcm, 2, Some(28)).unwrap();
    let i = info(&b[..header(2)]).unwrap();
    let want =
        Info { codec: Codec::Adpcm, channels: 2, rate: 48_000, samples: 400, looped: Some((28, 400)), prefetch: false };
    assert_eq!((i, i.end()), (want, ".wav"));
    let w = file(&b).unwrap();
    assert_eq!(w[i.bytes(b.len() as u64) as usize..], *NOTE);
    assert_eq!((&w[..4], &w[8..16], &w[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
    assert_eq!((u32_at(&w, 4), u32_at(&w, 16), u32_at(&w, 40)), (Some(w.len() as u32 - 8), Some(16), Some(1600)));
    assert_eq!((u16_at(&w, 20), u16_at(&w, 22), u32_at(&w, 24)), (Some(1), Some(2), Some(48_000)));
    assert_eq!((u32_at(&w, 28), u16_at(&w, 32), u16_at(&w, 34)), (Some(192_000), Some(4), Some(16)));
    for ch in 0..2 {
        let c = bwav::channel(&b, ch).unwrap();
        let heard = bwav::adpcm_decode(&b[c.offset as usize..], 400, &c.coefs);
        let written: Vec<i16> = (0..400).map(|s| u16_at(&w, 44 + 4 * s + 2 * ch).unwrap() as i16).collect();
        assert_eq!(written, heard, "channel {ch}");
    }
}

#[test]
fn a_sound_of_six_channels_names_its_speakers_and_has_them_in_order() {
    // (the channels' order in the file is not their speakers')
    let pans = [5u16, 0, 2, 1, 4, 3];
    let b = bwav(1, 14, &pans.map(|p| (p, flat(p as i8 + 1))));
    let w = file(&b).unwrap();
    assert_eq!(w[68 + 14 * 12..], *NOTE);
    assert_eq!((u16_at(&w, 20), u16_at(&w, 22), u32_at(&w, 40)), (Some(0xFFFE), Some(6), Some(0x3F)));
    assert_eq!((u32_at(&w, 16), &w[44..60], &w[60..64]), (Some(40), &PCM_GUID[..], &b"data"[..]));
    let first: Vec<_> = (0..6).map(|k| u16_at(&w, 68 + 2 * k).unwrap()).collect();
    assert_eq!(first, [1, 2, 3, 4, 5, 6]);
    // four: the two in front and the two behind
    let w = file(&bwav(1, 14, &[0, 1, 4, 5].map(|p| (p, flat(1))))).unwrap();
    assert_eq!(u32_at(&w, 40), Some(0x33));
}

#[test]
fn a_mono_opus_sound_keeps_its_packets_as_they_are() {
    let packets: Vec<_> = (0..120).map(|k| packet(k * 9, k as u8)).collect();
    let samples = 120 * 960 - 500;
    let b = bwav(2, samples, &[(2, opus(&packets))]);
    assert_eq!(info(&b).unwrap().end(), ".ogg");
    let all = pages(&file(&b).unwrap());
    assert_eq!((all[0].0, all[0].1, all[1].0, all[1].1), (FIRST, 0, 0, 0));
    assert_eq!(all[0].2, [b"OpusHead\x01\x01\x78\x00\x80\xbb\x00\x00\x00\x00\x00".to_vec()]);
    assert_eq!(all[1].2, [b"OpusTags\x08\0\0\0longshot\x01\0\0\0\x0c\0\0\0made_by=test".to_vec()]);
    let sound: Vec<_> = all[2..].iter().flat_map(|p| p.2.clone()).collect();
    assert_eq!(sound, packets);
    let mut held = 0;
    for (k, page) in all[2..].iter().enumerate() {
        held += page.2.len() as u64 * 960;
        let last = k + 3 == all.len();
        let place = if last { 120 + u64::from(samples) } else { held };
        assert_eq!((page.0, page.1), (if last { LAST } else { 0 }, place), "page {k}");
    }
}

#[test]
fn frames_past_the_sound_s_end_are_left_out() {
    let packets: Vec<_> = (0..200).map(|k| packet(10, k as u8)).collect();
    let all = pages(&file(&bwav(2, 2000, &[(2, opus(&packets))])).unwrap());
    let last = all.last().unwrap();
    assert_eq!((all.len(), last.0, last.1, last.2.len()), (3, LAST, 2120, 3));
}

#[test]
fn an_opus_sound_of_six_channels_has_them_side_by_side() {
    let sizes = [3usize, 251, 252, 255, 256, 1275];
    let channels: Vec<_> = (0..6u16).map(|p| (p, opus(&[packet(sizes[usize::from(p)], p as u8)]))).collect();
    let all = pages(&file(&bwav(2, 800, &channels)).unwrap());
    // (family 1: left, centre, right, behind left, behind right, low)
    assert_eq!(all[0].2[0][18..], [1, 6, 0, 0, 2, 1, 4, 5, 3]);
    let mut rest = &all[2].2[0][..];
    for (c, &n) in sizes.iter().enumerate() {
        assert_eq!(rest[0], 31 << 3);
        rest = &rest[1..];
        if c < 5 {
            let (first, wide) = (usize::from(rest[0]), rest[0] >= 252);
            assert_eq!(first + if wide { 4 * usize::from(rest[1]) } else { 0 }, n);
            rest = &rest[1 + usize::from(wide)..];
        }
        assert_eq!(rest[..n], vec![c as u8; n]);
        rest = &rest[n..];
    }
    assert!(rest.is_empty());
}

#[test]
fn what_is_not_a_whole_sound_is_refused_with_its_reason() {
    let why = |b: &[u8]| file(b).unwrap_err();
    let good = bwav(1, 14, &[(2, flat(1))]);
    assert!(file(&good).is_ok());
    let with = |at: usize, v: u32| {
        let mut b = good.clone();
        put_u32(&mut b, at, v);
        b
    };
    assert!(super::file(&good, "no mark").is_err() && super::file(&good, &"=".repeat(1025)).is_err());
    assert!(why(b"RIFF").contains("not one of the game's sounds"));
    let mut b = good.clone();
    put_u16(&mut b, 0x0c, 1);
    assert!(why(&b).contains("only its beginning"));
    assert!(why(&with(HEADER, 7)).contains("codec 7"));
    assert!(why(&with(HEADER + 4, 0)).contains("0 Hz"));
    assert!(why(&with(HEADER + 8, 0)).contains("empty"));
    assert!(why(&with(HEADER + 8, 15)).contains("cut short"));
    assert!(why(&with(HEADER + 8, u32::MAX)).contains("at most 512"));
    assert!(why(&with(HEADER + 0x30, u32::MAX)).contains("cut short"));
    assert!(why(&bwav(1, 14, &[(0, flat(1)), (0, flat(1))])).contains("a speaker each"));
    // Opus: a stereo packet, one of two frames, one of 10 ms, fewer than its samples, channels of other lengths, one that starts later
    let sound = |samples, first: u8| {
        let mut p = packet(5, 1);
        p[0] = first;
        bwav(2, samples, &[(2, opus(&[p]))])
    };
    // (a packet's 960 samples, 120 of them left out at the start: 840 are heard, whole; up to those 120 more are said of
    // some of the game's own sounds, and the file ends where the packet does)
    for whole in [840, 841, 960] {
        let one = pages(&file(&sound(whole, 31 << 3)).unwrap());
        assert_eq!((one.len(), one[2].0, one[2].1), (3, LAST, 960), "{whole}");
    }
    assert_eq!(pages(&file(&sound(700, 31 << 3)).unwrap())[2].1, 820, "and where it says, in a longer one");
    assert!(why(&sound(961, 31 << 3)).contains("do not hold"));
    for first in [31 << 3 | 4, 31 << 3 | 1, 30 << 3] {
        assert!(why(&sound(840, first)).contains("one mono frame"), "{first:#x}");
    }
    let (one, two) = (opus(&[packet(5, 1)]), opus(&[packet(5, 1), packet(5, 1)]));
    assert!(why(&bwav(2, 900, &[(0, one.clone()), (1, two)])).contains("as many"));
    let mut late = one.clone();
    put_u32(&mut late, 0x1c, 121);
    assert!(why(&bwav(2, 800, &[(0, one.clone()), (1, late)])).contains("as many"));
    assert!(why(&bwav(2, 900, &[0, 1, 2].map(|p| (p, one.clone())))).contains("3 channels"));
}

#[test]
fn channels_that_name_the_same_packets_are_refused() {
    let packets: Vec<_> = (0..3).map(|k| packet(200, k)).collect();
    let mut b = bwav(2, 2000, &[(0, opus(&packets)), (1, opus(&packets))]);
    assert!(file(&b).is_ok());
    let first = bwav::channel(&b, 0).unwrap().offset;
    put_u32(&mut b, HEADER + CHANNEL + 0x30, first);
    // (its file cut to what one channel takes, as a damaged one would be: two of them don't fit in it)
    b.truncate(first as usize + 0x28 + 3 * 209);
    assert!(file(&b).unwrap_err().contains("share"));
}

#[test]
fn a_damaged_sound_is_never_a_panic() {
    let packets = [packet(3, 1), packet(300, 2)];
    let sounds = [
        bwav(1, 28, &[(0, [flat(1), flat(2)].concat()), (1, [flat(3), flat(4)].concat())]),
        bwav(2, 1900, &[(0, opus(&packets)), (1, opus(&packets))]),
    ];
    for b in sounds {
        assert!(file(&b).is_ok());
        for n in 0..b.len() {
            assert!(file(&b[..n]).is_err(), "cut at {n} of {}", b.len());
            for v in [0, 1, 0x7f, 0x80, 0xff] {
                let mut bad = b.clone();
                bad[n] = v;
                // (at most the size limit is made of it, and only when its samples are there)
                let _ = file(&bad);
            }
        }
    }
}
