//! Whether a file is a movie the game's own player can play ([`check`]), read from its header.

use std::path::Path;

/// How much of a file's start [`check`] looks at, at most: a WebM made for playing has its header and its tracks there.
const HEAD: usize = 64 << 10;

/// The largest picture: the game's movies' own.
const SIZE: (u64, u64) = (1920, 1080);

/// Whether the game can play the movie at `file`: `Err` with why not.
pub fn check(file: &Path) -> Result<(), String> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(HEAD as u64).read_to_end(&mut head))
        .map_err(|e| format!("it cannot be read: {e}"))?;
    check_head(&head)
}

/// [`check`], from the file's first [`HEAD`] bytes: a WebM whose picture is AV1, 8 bits a colour, 4:2:0, 16:9 and at
/// most [`SIZE`]. The codec is the picture's track's own, not a name found somewhere in the file.
fn check_head(head: &[u8]) -> Result<(), String> {
    let mut top = Elements(head);
    let Some((EBML, header)) = top.next() else {
        return Err("not a WebM (no EBML header)".into());
    };
    match child(header, DOC_TYPE).map(text) {
        Some(t) if t == "webm" => {}
        Some(t) => return Err(format!("a file of the type `{t}`, not a WebM (a Matroska .mkv is not taken)")),
        None => return Err("not a WebM (its header does not say what it is)".into()),
    }
    let Some((_, segment)) = top.find(|(id, _)| *id == SEGMENT) else {
        return Err("a WebM with nothing in it".into());
    };
    // (the clusters are the pictures: what comes after them is not at the file's start)
    let Some((_, tracks)) = Elements(segment).take_while(|(id, _)| *id != CLUSTER).find(|(id, _)| *id == TRACKS) else {
        return Err("a WebM whose tracks are not at its start: encode it again".into());
    };
    let video = Elements(tracks)
        .filter(|(id, _)| *id == TRACK)
        .map(|(_, t)| t)
        .find(|t| child(t, TRACK_KIND).map(uint) == Some(1))
        .ok_or("a WebM with no picture")?;
    let codec = child(video, CODEC).map(text).unwrap_or_default();
    if codec != "V_AV1" {
        return Err(format!("a WebM whose picture is `{codec}`, not AV1 (`V_AV1`), which the game's movies are"));
    }
    // (AV1CodecConfigurationRecord: a marker and its version, 1, in the first byte; the depth and the colour's sampling
    // in the third. A file without it, or with another version's, says nothing of its colours here)
    let Some(&[0x81, profile, colour, ..]) = child(video, CODEC_PRIVATE) else {
        return Err(
            "a WebM that does not say its picture's colours (no AV1 configuration record): encode it again".into()
        );
    };
    if colour & 0x60 != 0 {
        return Err("its picture has more than 8 bits a colour: make it 8 (`-pix_fmt yuv420p`)".into());
    }
    // (0x10: grey alone, which has both of 4:2:0's bits and no colour planes)
    if profile >> 5 != 0 || colour & 0x1C != 0x0C {
        return Err("its picture is not 4:2:0: make it so (`-pix_fmt yuv420p`)".into());
    }
    let picture = child(video, PICTURE).unwrap_or_default();
    let (w, h) = (child(picture, WIDTH).map_or(0, uint), child(picture, HEIGHT).map_or(0, uint));
    if w == 0 || h == 0 {
        return Err("a WebM that does not say its picture's size".into());
    }
    if w > SIZE.0 || h > SIZE.1 {
        return Err(format!("its picture is {w}x{h}, and {}x{} is the largest", SIZE.0, SIZE.1));
    }
    // (a size rounded to whole pixels is 16:9 too, 854x480: under a pixel of either side)
    if (w * 9).abs_diff(h * 16) >= 16 {
        return Err(format!("its picture is {w}x{h}, not 16:9: put bars around it"));
    }
    Ok(())
}

const EBML: u32 = 0x1A45_DFA3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK: u32 = 0xAE;
const TRACK_KIND: u32 = 0x83;
const CODEC: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const PICTURE: u32 = 0xE0;
const WIDTH: u32 = 0xB0;
const HEIGHT: u32 = 0xBA;
const CLUSTER: u32 = 0x1F43_B675;

/// The elements of an EBML body, one after the other: each one's id and bytes. One that goes on past the bytes there
/// are (or whose length the file leaves open) has what is there; one with a broken head ends them.
struct Elements<'a>(&'a [u8]);

impl<'a> Iterator for Elements<'a> {
    type Item = (u32, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let id_len = self.0.first()?.leading_zeros() as usize + 1;
        if id_len > 4 {
            return None;
        }
        let (id, rest) = self.0.split_at_checked(id_len)?;
        let size_len = rest.first()?.leading_zeros() as usize + 1;
        if size_len > 8 {
            return None;
        }
        let (size, rest) = rest.split_at_checked(size_len)?;
        let open = (1u64 << (7 * size_len)) - 1;
        let size = uint(size) & open;
        // (all ones: a length not known when the file was written)
        let len = if size == open { usize::MAX } else { usize::try_from(size).unwrap_or(usize::MAX) };
        let (body, rest) = rest.split_at(len.min(rest.len()));
        self.0 = rest;
        Some((u32::try_from(uint(id)).ok()?, body))
    }
}

/// The first element `id` right inside `body`.
fn child(body: &[u8], id: u32) -> Option<&[u8]> {
    Elements(body).find(|(i, _)| *i == id).map(|(_, b)| b)
}

/// A big-endian number of up to 8 bytes (of a longer one, the last 8).
fn uint(b: &[u8]) -> u64 {
    b.iter().fold(0, |n, b| (n << 8) | u64::from(*b))
}

/// A name of the file, cut to what fits a log line.
fn text(b: &[u8]) -> String {
    let b = &b[..b.len().min(40)];
    String::from_utf8_lossy(b).trim_end_matches('\0').escape_debug().to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn el(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.push(0x10); // (a size of 4 bytes)
        v.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        v.extend_from_slice(body);
        v
    }

    /// A WebM's start: its document type, its title (words anyone writes), its sound's track, then its picture's
    /// codec, colours and size.
    pub(crate) fn webm(kind: &str, title: &str, codec: &str, colour: u8, size: (u16, u16)) -> Vec<u8> {
        webm_with(kind, title, codec, Some(&[0x81, 0x09, colour, 0]), size)
    }

    /// [`webm`], with `record` as its AV1 configuration record (`None`: it has none).
    fn webm_with(kind: &str, title: &str, codec: &str, record: Option<&[u8]>, (w, h): (u16, u16)) -> Vec<u8> {
        let picture = [el(&[0xB0], &w.to_be_bytes()), el(&[0xBA], &h.to_be_bytes())].concat();
        let video = [
            el(&[0x83], &[1]),
            el(&[0x86], codec.as_bytes()),
            el(&[0xE0], &picture),
            record.map(|r| el(&[0x63, 0xA2], r)).unwrap_or_default(),
        ];
        let sound = [el(&[0x83], &[2]), el(&[0x86], b"A_OPUS")];
        let tracks = [el(&[0xAE], &sound.concat()), el(&[0xAE], &video.concat())].concat();
        let mut v = el(&[0x1A, 0x45, 0xDF, 0xA3], &el(&[0x42, 0x82], kind.as_bytes()));
        // (a segment of open length)
        v.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        v.extend(el(&[0x15, 0x49, 0xA9, 0x66], &el(&[0x7B, 0xA9], title.as_bytes())));
        v.extend(el(&[0x16, 0x54, 0xAE, 0x6B], &tracks));
        v.extend(el(&[0x1F, 0x43, 0xB6, 0x75], &[0; 64]));
        v
    }

    const HD: (u16, u16) = (1920, 1080);

    #[test]
    fn a_movie_the_game_plays_is_a_webm_of_av1_as_its_own_are() {
        assert_eq!(check_head(&webm("webm", "a title", "V_AV1", 0x0C, HD)), Ok(()));
        assert_eq!(check_head(&webm("webm", "a title", "V_AV1", 0x0C, (1280, 720))), Ok(()));
        assert_eq!(
            check_head(&webm("webm", "a title", "V_AV1", 0x0C, (854, 480))),
            Ok(()),
            "16:9 but for the rounding"
        );
        let said = |b: &[u8]| check_head(b).unwrap_err();
        assert!(said(b"\0\0\0\x20ftypisom").contains("no EBML"));
        assert!(said(b"").contains("no EBML"));
        assert!(said(&webm("matroska", "", "V_AV1", 0x0C, HD)).contains("`matroska`"));
        assert!(said(&webm("webm", "", "V_AV1", 0x4C, HD)).contains("8 bits"));
        assert!(said(&webm("webm", "", "V_AV1", 0x00, HD)).contains("4:2:0"));
        assert!(said(&webm("webm", "", "V_AV1", 0x1C, HD)).contains("4:2:0"), "grey alone");
        assert!(said(&webm("webm", "", "V_AV1", 0x0C, (3840, 2160))).contains("3840x2160"));
        assert!(said(&webm("webm", "", "V_AV1", 0x0C, (1440, 1080))).contains("not 16:9"));
        assert!(said(&webm("webm", "", "V_AV1", 0x0C, (1918, 1080))).contains("not 16:9"), "two pixels off");
    }

    #[test]
    fn a_movies_codec_is_its_pictures_tracks_whatever_the_file_says_elsewhere() {
        let vp9 = webm("webm", "made from V_AV1", "V_VP9", 0x0C, HD);
        assert!(check_head(&vp9).unwrap_err().contains("`V_VP9`"));
    }

    /// Every field a rule reads is one a file must have: with it missing, cut short or of another version, the file is
    /// refused, never taken unread.
    #[test]
    fn a_movie_that_leaves_out_what_is_checked_is_refused() {
        let records: [Option<&[u8]>; 5] =
            [None, Some(&[]), Some(&[0x81]), Some(&[0x81, 0x09]), Some(&[0x82, 0x09, 0x0C, 0])];
        for record in records {
            let why = check_head(&webm_with("webm", "", "V_AV1", record, HD)).unwrap_err();
            assert!(why.contains("configuration record"), "{record:?}: {why}");
        }
        // (each of the others renamed to an id nothing reads)
        let whole = webm("webm", "", "V_AV1", 0x0C, HD);
        let ids: [(&str, &[u8]); 9] = [
            ("the document type", &[0x42, 0x82]),
            ("the segment", &[0x18, 0x53, 0x80, 0x67]),
            ("the tracks", &[0x16, 0x54, 0xAE, 0x6B]),
            ("the picture's kind", &[0x83, 0x10, 0, 0, 1, 1]),
            ("the picture's codec", &[0x86, 0x10, 0, 0, 5, b'V']),
            ("the picture's record", &[0x63, 0xA2]),
            ("the picture", &[0xE0, 0x10]),
            ("its width", &[0xB0, 0x10]),
            ("its height", &[0xBA, 0x10]),
        ];
        for (what, id) in ids {
            let at = whole.windows(id.len()).position(|w| w == id).unwrap_or_else(|| panic!("{what}: not in the file"));
            let mut b = whole.clone();
            b[at] ^= 0x01;
            assert!(check_head(&b).is_err(), "{what} left out");
        }
    }

    #[test]
    fn a_damaged_file_is_an_error_or_a_movie_never_a_panic() {
        let whole = webm("webm", "a title", "V_AV1", 0x0C, HD);
        for n in 0..whole.len() {
            let _ = check_head(&whole[..n]);
            for bits in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
                let mut b = whole.clone();
                b[n] = bits;
                let _ = check_head(&b);
            }
        }
    }
}
