//! The Phive container (the wrapper of the game's collision files) and the Havok tagfile inside it, read and written: what a
//! mod's own collision is laid out in.
//!
//! ```text
//! +0x00        "Phive\0"
//! +0x06  u16   version
//! +0x08  u16   byte order mark 0xFEFF
//! +0x0A  u8    file type (0 a shape, 2 a static compound)
//! +0x0B  u8    N, the section slots
//! +0x0C  u32xN the sections' offsets, then u32xN their sizes
//!              zeros to 16 bytes, then the sections end to end, each at a 16-byte boundary
//! ```
//!
//! The slots in use come first; the one after the last section in use is empty and points at the file's end, and every later
//! one is 0. A tagfile is a tree of chunks: a big-endian u32 (the size, its head of 8 bytes included; bit 30: it holds data,
//! clear: chunks), four letters, the body. `TAG0` holds `SDKV`, `DATA` (the objects), `TYPE` (the classes) and `INDX`
//! (`ITEM`: the objects' types and places). The layout rules were read from the player's own game, whose 5,877 shapes are
//! written back byte for byte by them (docs/dev/reference/content.md#collision).
//!
//! Derived from phive-bfres-tools (MIT):
//!
//! > Copyright (c) 2026 dyst
//! >
//! > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//! > documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//! > the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//! > to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//! >
//! > The above copyright notice and this permission notice shall be included in all copies or substantial portions of
//! > the Software.
//! >
//! > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//! > THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! > AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
//! > CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//! > IN THE SOFTWARE.

use super::{CollisionError, R, bad};

const DATA_BIT: u32 = 0x4000_0000;
const SIZE_MASK: u32 = 0x3FFF_FFFF;
/// Chunks nested, at most.
const DEPTH: usize = 8;

/// A Phive file: its header's own fields and its sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phive {
    /// The header's version.
    pub version: u16,
    /// What it is of (0 a shape, 2 a static compound).
    pub file_type: u8,
    /// Every slot's section, empty or not.
    pub sections: Vec<Vec<u8>>,
    /// The slots with an offset: the sections in use and the end marker after them.
    pub used: usize,
}

fn align16(n: usize) -> usize {
    (n + 15) & !15
}

fn header_size(slots: usize) -> usize {
    align16(0x0C + 8 * slots)
}

impl Phive {
    /// A file read.
    pub fn parse(b: &[u8]) -> R<Phive> {
        let word = |at: usize| crate::bin::u32_at(b, at).unwrap_or(0) as usize;
        if b.len() < 0x10 || &b[..6] != b"Phive\0" || crate::bin::u16_at(b, 8) != Some(0xFEFF) {
            return bad("not a Phive file");
        }
        let slots = usize::from(b[0x0B]);
        let head = header_size(slots);
        if b.len() < head {
            return bad("a Phive file shorter than its header");
        }
        // (each is read to a copy of its own: sections over each other could ask for many times the file)
        let (mut sections, mut used, mut whole) = (Vec::with_capacity(slots), 0, head);
        for i in 0..slots {
            let (o, n) = (word(0x0C + 4 * i), word(0x0C + 4 * (slots + i)));
            if o == 0 && n == 0 {
                sections.push(Vec::new());
                continue;
            }
            let section = o.checked_add(n).filter(|_| o >= head).and_then(|end| b.get(o..end));
            let Some(section) = section else { return bad(format!("a Phive file whose section {i} is outside it")) };
            whole += n;
            if whole > b.len() {
                return bad("a Phive file whose sections are larger than it is");
            }
            used = i + 1;
            sections.push(section.to_vec());
        }
        let version = crate::bin::u16_at(b, 6).unwrap_or(0);
        Ok(Phive { version, file_type: b[0x0A], sections, used })
    }

    /// The file.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let slots = self.sections.len();
        let mut at = header_size(slots);
        let mut places = vec![(0usize, 0usize); slots];
        for (place, s) in places.iter_mut().zip(&self.sections).take(self.used) {
            at = align16(at);
            *place = (at, s.len());
            at += s.len();
        }
        let mut out = vec![0u8; at];
        out[..6].copy_from_slice(b"Phive\0");
        crate::bin::put_u16(&mut out, 6, self.version);
        crate::bin::put_u16(&mut out, 8, 0xFEFF);
        out[0x0A] = self.file_type;
        out[0x0B] = slots as u8;
        for (i, (&(o, n), s)) in places.iter().zip(&self.sections).enumerate() {
            crate::bin::put_u32(&mut out, 0x0C + 4 * i, o as u32);
            crate::bin::put_u32(&mut out, 0x0C + 4 * (slots + i), n as u32);
            out[o..o + n].copy_from_slice(&s[..n]);
        }
        out
    }
}

/// A chunk of a tagfile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Its four letters.
    pub tag: [u8; 4],
    /// What it holds.
    pub body: Body,
}

/// A chunk's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// Bytes.
    Data(Vec<u8>),
    /// Chunks.
    Chunks(Vec<Chunk>),
}

impl Chunk {
    /// The first chunk in it of that name.
    #[must_use]
    pub fn child(&self, tag: &[u8; 4]) -> Option<&Chunk> {
        match &self.body {
            Body::Chunks(list) => list.iter().find(|c| &c.tag == tag),
            Body::Data(_) => None,
        }
    }

    /// Its bytes.
    #[must_use]
    pub fn data(&self) -> Option<&[u8]> {
        match &self.body {
            Body::Data(d) => Some(d),
            Body::Chunks(_) => None,
        }
    }

    /// A tagfile's `DATA` and its items (a type and flags, a place in `DATA`, a count).
    pub fn parts(&self) -> R<(&[u8], Vec<[u32; 3]>)> {
        let data = self.child(b"DATA").and_then(Chunk::data);
        let items = self.child(b"INDX").and_then(|i| i.child(b"ITEM")).and_then(Chunk::data);
        let (Some(data), Some(items)) = (data, items) else { return bad("a tagfile without its objects") };
        let word = |c: &[u8], k: usize| crate::bin::u32_at(c, 4 * k).unwrap_or(0);
        Ok((data, items.as_chunks::<12>().0.iter().map(|c| [word(c, 0), word(c, 1), word(c, 2)]).collect()))
    }

    /// The tagfile with other objects: this `DATA` and these items, the rest (the SDK's version, the classes) as it is.
    #[must_use]
    pub fn with_objects(&self, data: Vec<u8>, items: &[[u32; 3]]) -> Chunk {
        let items: Vec<u8> = items.iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
        let Body::Chunks(tops) = &self.body else { return self.clone() };
        let made = |c: &Chunk| match (&c.tag, &c.body) {
            (b"DATA", _) => Chunk { tag: c.tag, body: Body::Data(data.clone()) },
            (b"INDX", Body::Chunks(list)) => {
                let inner = list.iter().map(|x| match &x.tag {
                    b"ITEM" => Chunk { tag: x.tag, body: Body::Data(items.clone()) },
                    // (every link is relative: no pointer is patched)
                    b"PTCH" => Chunk { tag: x.tag, body: Body::Data(Vec::new()) },
                    _ => x.clone(),
                });
                Chunk { tag: c.tag, body: Body::Chunks(inner.collect()) }
            }
            _ => c.clone(),
        };
        Chunk { tag: self.tag, body: Body::Chunks(tops.iter().map(made).collect()) }
    }

    fn size(&self) -> usize {
        8 + match &self.body {
            Body::Data(d) => d.len(),
            Body::Chunks(list) => list.iter().map(Chunk::size).sum(),
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        let bit = if matches!(self.body, Body::Data(_)) { DATA_BIT } else { 0 };
        out.extend_from_slice(&(bit | self.size() as u32).to_be_bytes());
        out.extend_from_slice(&self.tag);
        match &self.body {
            Body::Data(d) => out.extend_from_slice(d),
            Body::Chunks(list) => list.iter().for_each(|c| c.write(out)),
        }
    }
}

fn head(b: &[u8], at: usize) -> Option<u32> {
    crate::bin::u32_at(b, at).map(u32::swap_bytes)
}

fn chunks(b: &[u8], depth: usize) -> R<Vec<Chunk>> {
    if depth > DEPTH {
        return bad("a tagfile nested too deep");
    }
    let (mut out, mut at) = (Vec::new(), 0);
    while at < b.len() {
        let word = head(b, at).unwrap_or(0);
        let size = (word & SIZE_MASK) as usize;
        let chunk = if size >= 8 { at.checked_add(size).and_then(|end| b.get(at..end)) } else { None };
        let Some(chunk) = chunk.filter(|_| word & !(SIZE_MASK | DATA_BIT) == 0) else {
            return bad("a tagfile whose chunk is past its end");
        };
        let mut tag = [0; 4];
        tag.copy_from_slice(&chunk[4..8]);
        let inner = &chunk[8..];
        let body =
            if word & DATA_BIT != 0 { Body::Data(inner.to_vec()) } else { Body::Chunks(chunks(inner, depth + 1)?) };
        out.push(Chunk { tag, body });
        at += size;
    }
    Ok(out)
}

/// A tagfile read: its one `TAG0` chunk (zeros to 16 bytes after it, as a section holds it).
pub fn tagfile(b: &[u8]) -> R<Chunk> {
    let size = (head(b, 0).unwrap_or(0) & SIZE_MASK) as usize;
    let Some(whole) = b.get(..size).filter(|_| size >= 8) else { return bad("not a tagfile") };
    let mut top = chunks(whole, 0)?;
    if top.len() != 1 || &top[0].tag != b"TAG0" {
        return bad("not a tagfile");
    }
    Ok(top.remove(0))
}

/// A tagfile's bytes, zeros to 16 bytes after it.
#[must_use]
pub fn tagfile_bytes(tag0: &Chunk) -> Vec<u8> {
    let mut out = Vec::with_capacity(tag0.size() + 15);
    tag0.write(&mut out);
    out.resize(align16(out.len()), 0);
    out
}

/// The number of a class in a tagfile's `TYPE` chunk, by its name (one without template parameters).
pub fn class(tag0: &Chunk, name: &str) -> R<u32> {
    let find = || -> Option<u32> {
        let ty = tag0.child(b"TYPE")?;
        let names = ty.child(b"TST1")?.data()?;
        let wanted = names.split(|&c| c == 0).position(|s| s == name.as_bytes())? as u64;
        let list = ty.child(b"TNA1")?.data()?;
        let mut at = 0;
        let count = varint(list, &mut at)?;
        for i in 1..count {
            let (of, params) = (varint(list, &mut at)?, varint(list, &mut at)?);
            if of == wanted && params == 0 {
                return u32::try_from(i).ok();
            }
            for _ in 0..params {
                varint(list, &mut at)?;
                varint(list, &mut at)?;
            }
        }
        None
    };
    find().ok_or_else(|| CollisionError(format!("the game's collision has no class {name}")))
}

/// A big-endian number, its length in its first byte's top bits.
fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let first = *b.get(*at)?;
    let more = first.leading_ones() as usize;
    if more > 4 {
        return None;
    }
    let mut v = u64::from(first & (0x7F >> more));
    for k in 0..more {
        v = v << 8 | u64::from(*b.get(*at + 1 + k)?);
    }
    *at += 1 + more;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::tag0;
    use super::*;

    #[test]
    fn a_container_and_its_tagfile_read_back() {
        let tag = tag0(&["hknpShape", "hkUint8"], vec![1, 2, 3], &[[0, 0, 0], [0x1000_0001, 0, 1]]);
        let p = Phive {
            version: 0x202,
            file_type: 2,
            sections: vec![tagfile_bytes(&tag), vec![7; 5], Vec::new(), Vec::new()],
            used: 3,
        };
        let b = p.to_bytes();
        assert_eq!(b.len() % 16, 0, "the end marker is at 16 bytes");
        let back = Phive::parse(&b).unwrap();
        assert_eq!(back, p);
        let t = tagfile(&back.sections[0]).unwrap();
        assert_eq!(t, tag);
        assert_eq!(t.parts().unwrap(), (&[1u8, 2, 3][..], vec![[0, 0, 0], [0x1000_0001, 0, 1]]));
        assert_eq!((class(&t, "hkUint8").unwrap(), class(&t, "hknpShape").unwrap()), (2, 1));
        assert!(class(&t, "hkNone").is_err());
        assert!(Phive::parse(b"nope").is_err() && Phive::parse(&b[..0x20]).is_err());
        // (the second section where the first is: each is inside the file, and together they are more than it)
        let mut over = b.clone();
        let first: [u8; 4] = b[0x0C..0x10].try_into().unwrap();
        let long: [u8; 4] = b[0x1C..0x20].try_into().unwrap();
        over[0x10..0x14].copy_from_slice(&first);
        over[0x20..0x24].copy_from_slice(&long);
        let why = Phive::parse(&over).unwrap_err().to_string();
        assert!(why.contains("larger than it is"), "{why}");
        assert!(tagfile(&[0; 16]).is_err());
        let mut at = 0;
        assert_eq!(varint(&[0xC1, 0x02, 0x03], &mut at), Some(0x1_0203));
    }
}
