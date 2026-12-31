//! Nintendo's picture fonts (`.bffnt`): a sheet of cells, one a character, their widths and which character is which. A game
//! draws its buttons' icons from one when its texts have pictures in them.

use build_core::{Error, Result};
use std::collections::BTreeMap;

/// A picture font of one sheet.
#[derive(Debug, PartialEq, Eq)]
pub struct PictureFont {
    /// A cell's size in pixels.
    pub cell: (usize, usize),
    /// How many cells there are across the sheet.
    pub columns: usize,
    /// The sheet's size in pixels.
    pub sheet: (usize, usize),
    /// Where the sheet's texture archive (BNTX) starts in the file.
    pub archive: usize,
    /// Each character's cell.
    glyphs: BTreeMap<u32, usize>,
    /// Where the widths are in the file: three bytes a cell (left, width, advance).
    widths: usize,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

impl PictureFont {
    /// The font in `b`, unpacked.
    pub fn read(b: &[u8]) -> Result<PictureFont> {
        Self::parse(b).ok_or_else(|| Error::format("bffnt", "not a picture font this reads"))
    }

    fn parse(b: &[u8]) -> Option<PictureFont> {
        (b.get(..4)? == b"FFNT").then_some(())?;
        let (mut at, mut sheet, mut widths) = (u16_at(b, 6)?, None, None);
        let mut glyphs = BTreeMap::new();
        // (the parts follow each other: the font's own, the sheet's with the sheet in it, the widths, the characters)
        while let Some(size) = u32_at(b, at + 4) {
            match b.get(at..at + 4)? {
                b"TGLP" if sheet.is_none() && b[at + 10] == 1 => {
                    let cell = (usize::from(b[at + 8]), usize::from(b[at + 9]));
                    let size = (u16_at(b, at + 24)?, u16_at(b, at + 26)?);
                    sheet = Some((cell, u16_at(b, at + 20)?, size, u32_at(b, at + 28)?));
                }
                b"CWDH" if widths.is_none() && u16_at(b, at + 8)? == 0 => widths = Some(at + 16),
                b"CMAP" => {
                    let (first, last) = (u32_at(b, at + 8)?, u32_at(b, at + 12)?);
                    for i in 0..=last.checked_sub(first)?.min(0xFFFF) {
                        let glyph = match u16_at(b, at + 16)? {
                            0 => u16_at(b, at + 24)? + i,
                            1 => u16_at(b, at + 24 + 2 * i)?,
                            _ => break,
                        };
                        if glyph != 0xFFFF {
                            glyphs.insert((first + i) as u32, glyph);
                        }
                    }
                }
                _ => {}
            }
            at = at.checked_add(size.max(8))?;
        }
        let (cell, columns, sheet, archive) = sheet?;
        (columns > 0 && b.get(archive..archive + 4)? == b"BNTX").then_some(())?;
        Some(PictureFont { cell, columns, sheet, archive, glyphs, widths: widths? })
    }

    /// The top left pixel of the cell of `code`, from the sheet's top left, inside the sheet (each cell has a pixel round it).
    pub fn cell_of(&self, code: u32) -> Option<(usize, usize)> {
        let glyph = *self.glyphs.get(&code)?;
        let (x, y) = (1 + glyph % self.columns * (self.cell.0 + 1), 1 + glyph / self.columns * (self.cell.1 + 1));
        (x + self.cell.0 <= self.sheet.0 && y + self.cell.1 <= self.sheet.1).then_some((x, y))
    }

    /// Where the widths of `code` are in the file.
    pub fn widths_of(&self, code: u32) -> Option<usize> {
        Some(self.widths + 3 * self.glyphs.get(&code)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_s_cell_and_widths() {
        let mut b = b"FFNT\xff\xfe\x14\0".to_vec();
        b.resize(0x14, 0);
        let mut sheet = b"TGLP".to_vec();
        sheet.extend(0x44u32.to_le_bytes());
        sheet.extend([10, 12, 1, 0]);
        sheet.extend([0; 8]); // (the sheet's size, the baseline, the format)
        for n in [3u16, 2, 64, 32] {
            sheet.extend(n.to_le_bytes());
        }
        sheet.extend(0x40u32.to_le_bytes());
        b.extend(sheet);
        b.resize(0x40, 0);
        b.extend(b"BNTX");
        b.resize(0x14 + 0x44, 0);
        let widths = b.len() + 16;
        b.extend(b"CWDH");
        b.extend(28u32.to_le_bytes());
        b.resize(b.len() + 20, 0);
        b.extend(b"CMAP");
        b.extend(32u32.to_le_bytes());
        for n in [0xE0A0u32, 0xE0A3, 1, 0] {
            b.extend(n.to_le_bytes());
        }
        for g in [0u16, 0xFFFF, 4, 1] {
            b.extend(g.to_le_bytes());
        }
        let f = PictureFont::read(&b).unwrap();
        assert_eq!((f.cell, f.sheet, f.archive), ((10, 12), (64, 32), 0x40));
        assert_eq!((f.cell_of(0xE0A0), f.cell_of(0xE0A2)), (Some((1, 1)), Some((12, 14))));
        assert_eq!((f.cell_of(0xE0A1), f.cell_of(0xE0A4)), (None, None));
        assert_eq!(f.widths_of(0xE0A2), Some(widths + 12));
        assert!(PictureFont::read(&b[..0x30]).is_err());
    }
}
