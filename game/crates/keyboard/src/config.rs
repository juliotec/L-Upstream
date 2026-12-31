//! `nn::swkbd::ShowKeyboardArg` as the game fills it, and the texts it passes in the encoding it chose.

use super::{Ask, Refused};

/// The bytes of a `ShowKeyboardArg` read here.
pub const CONFIG: usize = 0x3d0;
/// The most a text may have when the game gives no length.
const MOST: usize = 500;

const MODE: usize = 0x00;
const OK: (usize, usize) = (0x04, 9);
const REFUSED: usize = 0x1c;
const HEADER: (usize, usize) = (0x24, 65);
const SUB: (usize, usize) = (0xa6, 129);
const GUIDE: (usize, usize) = (0x1a8, 257);
const LONGEST: usize = 0x3ac;
const SHORTEST: usize = 0x3b0;
const PASSWORD: usize = 0x3b4;
const FORM: usize = 0x3b8;
const NEW_LINE: usize = 0x3bc;
const UTF8: usize = 0x3bd;
const INITIAL_AT: usize = 0x3c0;
const INITIAL_LENGTH: usize = 0x3c4;

/// UTF-16 up to its NUL.
fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> =
        bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

impl Ask {
    /// The question of `config` ([`CONFIG`] bytes); `work` is the game's work buffer, which has the text to start with.
    #[must_use]
    pub fn read(config: &[u8; CONFIG], work: &[u8]) -> Self {
        let word = |at: usize| u32::from_le_bytes([config[at], config[at + 1], config[at + 2], config[at + 3]]);
        let size = |at: usize| usize::try_from(word(at).cast_signed()).unwrap_or(0);
        let text = |(at, units): (usize, usize)| utf16(&config[at..at + units * 2]);
        let most = match size(LONGEST) {
            0 => MOST,
            n => n.min(MOST),
        };
        let initial = size(INITIAL_AT);
        let initial = work
            .get(initial..)
            .map_or(String::new(), |w| utf16(&w[..(size(INITIAL_LENGTH).min(MOST) * 2).min(w.len())]));
        Self {
            header: text(HEADER),
            sub: text(SUB),
            guide: text(GUIDE),
            initial,
            ok: text(OK),
            least: size(SHORTEST).min(most),
            most,
            digits: word(MODE) == 1,
            password: word(PASSWORD) != 0,
            lines: word(FORM) == 1 && config[NEW_LINE] != 0,
            refused: Refused(word(REFUSED)),
        }
    }

    /// Whether the config wants its texts back in UTF-8 (else UTF-16).
    #[must_use]
    pub fn utf8(config: &[u8; CONFIG]) -> bool {
        config[UTF8] != 0
    }
}

/// `text` as the game reads it, NUL-ended, at most `room` bytes: cut at a character when it is longer.
#[must_use]
pub fn encode(text: &str, utf8: bool, room: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let end = if utf8 { 1 } else { 2 };
    for c in text.chars() {
        let mut units = [0; 2];
        let mut bytes = [0; 4];
        let next: Vec<u8> = if utf8 {
            c.encode_utf8(&mut bytes).as_bytes().to_vec()
        } else {
            c.encode_utf16(&mut units).iter().flat_map(|u| u.to_le_bytes()).collect()
        };
        if out.len() + next.len() + end > room {
            break;
        }
        out.extend(next);
    }
    if room >= end {
        out.resize(out.len() + end, 0);
    }
    out
}

/// A message the game wrote in its text check's buffer, up to its NUL.
#[must_use]
pub fn message(bytes: &[u8], utf8: bool) -> String {
    if utf8 {
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    } else {
        utf16(bytes)
    }
}
