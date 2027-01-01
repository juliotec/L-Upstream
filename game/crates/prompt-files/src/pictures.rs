//! The buttons a game draws from pictures: an icon sheet whose cells each show one button, and pictures with a button drawn in
//! them. Each shows the input the player's controls have for its button, as the face in use draws it.
//!
//! The builder makes the files (`builder/crates/build-assets/src/prompts/pictures.rs` writes them, a game's package says what
//! goes in), in the game folder's `prompts/`:
//!
//! ```text
//! pictures.bin: "HPPC", u32 version, u32 files, each: u32 length and its path in the RomFS, u64 a hash of the file it was
//!     made from, u32 where its texture archive starts (NONE: the file is one texture's data alone, and its path a name:
//!     [`loaded`]), u32 the look its buttons have, u32 cells, each: u32 where its texture's data is in the file, u32 its GOBs a
//!     block, u32 its GOBs a row, u32 x, u32 y (the cell's first unit), u32 1 when its rows go up, u32 its widths' place in the
//!     file (0 none), u32 controls (1, or 2 to 4 shown together), u32 each
//! pictures/<file>.base: the game's bytes under all that may be written ([`crate::base`])
//! <face>/pictures.bin: "HPPF", u32 version, u32 for each of the 16 buttons the input the game's own picture is right for
//!     ([`NONE`]: none), u32 looks, each: u32 the bytes of a unit (a pixel, or an encoded block), u32 w, u32 h (a cell's
//!     units), then of an icon shown with one more and of one shown with three; an empty unit; u32 icons, each: u32 input, u32 left, u32 width, u32 advance (in pixels), its
//!     units row by row, in the three sizes; u32 the pictures of the controller, each: u32 its file, u32 layers, each: u32
//!     conditions, each: u32 control, u32 the input it is on, then u32 blocks, each: u32 where it is in the file, its 16 bytes
//! ```
//!
//! A control is a Switch button (`HOS_SW_*`, 0 to 15), a way of the left stick (16 up, 17 down, 18 left, 19 right) or the right
//! stick (20), which only the keyboard face has inputs for. An input is a pad's (`HOS_PAD_*`) or, on the keyboard face, a key
//! code, or the mouse's movement ([`MOUSE`]).

use crate::base::{Base, Run, patch_file};
use crate::region::{Data, Range, Region, guest_read};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// The files' version.
pub const VERSION: u32 = 3;
/// No input.
pub const NONE: u32 = u32::MAX;
/// The Switch's buttons.
pub const BUTTONS: usize = 16;
/// The buttons, the left stick's ways and the right stick.
pub const CONTROLS: usize = BUTTONS + 5;
/// The input of the right stick on the keyboard's face.
pub const MOUSE: u32 = 0x100;
/// The console's own face (`HOS_PROMPT_SWITCH`).
const SWITCH: usize = 0;
/// The keyboard's face (`HOS_PROMPT_KEYBOARD`).
const KEYBOARD: usize = 5;

/// What the player's controls have for each control: its first pad input, or its first key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    /// The face (`HOS_PROMPT_*`).
    pub face: usize,
    /// Each control's input on it.
    pub inputs: [u32; CONTROLS],
}

impl Shown {
    /// From the host's list (`host/prompts_parts.h` BINDS): the buttons' pad inputs, their keys, the movement keys.
    #[must_use]
    pub fn of(face: usize, binds: &[i32]) -> Shown {
        let keys = face == KEYBOARD;
        let inputs = std::array::from_fn(|c| {
            let at = match (keys, c) {
                (false, 0..BUTTONS) => c,
                (false, _) => return NONE,
                (true, 20) => return MOUSE,
                (true, _) => BUTTONS + c,
            };
            // (no pad input is -1, no key 0)
            binds.get(at).copied().filter(|&v| v >= i32::from(keys)).map_or(NONE, |v| v as u32)
        });
        Shown { face, inputs }
    }
}

/// A place in a file that shows a control.
struct Cell {
    data: u32,
    gobs: u32,
    row: u32,
    x: u32,
    y: u32,
    up: bool,
    widths: u32,
    controls: Vec<u32>,
}

struct Icon {
    input: u32,
    widths: [u8; 3],
    /// Its units in each of [`Look::sizes`].
    units: [Vec<u8>; 3],
}

/// How the buttons in a file are drawn: the bytes of a unit, a cell's size in units, that of an icon shown with one more and of
/// one shown with three, and each input's icon.
struct Look {
    unit: usize,
    sizes: [(usize, usize); 3],
    /// A unit with nothing in it (an encoded block is not one of zeros).
    empty: Vec<u8>,
    icons: Vec<Icon>,
}

struct Face {
    own: [u32; BUTTONS],
    looks: Vec<Look>,
    /// The pictures of the controller, by their file.
    guides: Vec<(u32, Vec<Layer>)>,
}

/// Blocks of a picture of the controller, there while each of these controls is on this input: later ones over earlier.
struct Layer {
    when: Vec<(u32, u32)>,
    blocks: Vec<(u32, [u8; 16])>,
}

/// An icon's units, how many there are across, and where in the cell its first is.
type Tile<'a> = (&'a [u8], usize, (usize, usize));

/// Bytes to write over a file.
type Written = (u32, Vec<u8>);

struct Read<'a>(&'a [u8]);

impl<'a> Read<'a> {
    fn bytes(&mut self, n: u32) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n as usize)?;
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }
    fn list<T>(&mut self, mut each: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        (0..self.u32()?).map(|_| each(self)).collect()
    }
    fn head(&mut self, magic: &[u8; 4]) -> Option<()> {
        (self.bytes(4)? == magic && self.u32()? == VERSION).then_some(())
    }
}

impl Face {
    fn parse(bytes: &[u8]) -> Option<Face> {
        let mut r = Read(bytes);
        r.head(b"HPPF")?;
        let mut own = [0; BUTTONS];
        for o in &mut own {
            *o = r.u32()?;
        }
        let looks = r.list(|r| {
            let mut n = || r.u32().filter(|n| (1..=1024).contains(n)).map(|n| n as usize);
            let unit = n()?;
            let sizes = [(n()?, n()?), (n()?, n()?), (n()?, n()?)];
            let [cell, pair, four] = sizes;
            let fits = [4, 16].contains(&unit)
                && (pair.0 * 2 <= cell.0 && pair.1 <= cell.1)
                && (four.0 * 3 <= cell.0 && four.1 * 2 <= cell.1);
            let empty = r.bytes(unit as u32)?.to_vec();
            let icons = r.list(|r| {
                let (input, left, width, advance) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
                let mut units = |(w, h): (usize, usize)| r.bytes((w * h * unit) as u32).map(<[u8]>::to_vec);
                let units = [units(cell)?, units(pair)?, units(four)?];
                Some(Icon { input, widths: [left, width, advance].map(|n| n.min(255) as u8), units })
            })?;
            fits.then_some(Look { unit, sizes, empty, icons })
        })?;
        let guides = r.list(|r| {
            let layers = |r: &mut Read<'_>| -> Option<Layer> {
                let when = r.list(|r| Some((r.u32()?, r.u32()?)))?;
                let blocks = r.list(|r| Some((r.u32()?, r.bytes(16)?.try_into().ok()?)))?;
                Some(Layer { when, blocks })
            };
            Some((r.u32()?, r.list(layers)?))
        })?;
        Some(Face { own, looks, guides })
    }

    /// The picture of the controller in `file`, whose cells are `cells`, as these controls have it; nothing: the game's own
    /// is right (the console's controller, every button the picture names or `cells` show on its own input), or the face has
    /// none of ours.
    fn guide(&self, file: u32, cells: &[Cell], shown: &Shown, out: &mut Vec<Written>) {
        let Some((_, layers)) = self.guides.iter().find(|g| g.0 == file) else { return };
        let input = |c: u32| shown.inputs.get(c as usize).copied().unwrap_or(NONE);
        let named = layers.iter().flat_map(|l| &l.when).map(|(c, _)| c);
        let mut buttons = cells.iter().flat_map(|c| &c.controls).chain(named).filter(|&&c| c < BUTTONS as u32);
        if shown.face == SWITCH && buttons.all(|&c| input(c) != NONE && self.own[c as usize] == input(c)) {
            return;
        }
        let mut blocks = BTreeMap::new();
        for l in layers.iter().filter(|l| l.when.iter().all(|&(c, i)| input(c) == i)) {
            blocks.extend(l.blocks.iter().map(|(off, b)| (*off, b)));
        }
        let first = out.len();
        for (off, bytes) in blocks {
            match out[first..].last_mut() {
                Some((o, data)) if *o + data.len() as u32 == off => data.extend(bytes),
                _ => out.push((off, bytes.to_vec())),
            }
        }
    }

    /// `cell` as these controls show it, in `look`; nothing: the game's own picture stays (it is right, the control has no
    /// input, or the face has no icon for it).
    fn cell(&self, look: &Look, cell: &Cell, shown: &Shown, out: &mut Vec<Written>) {
        let input = |c: u32| shown.inputs.get(c as usize).copied().unwrap_or(NONE);
        if cell.controls.iter().all(|&c| self.own.get(c as usize).is_some_and(|&own| own == input(c))) {
            return;
        }
        let icon = |&c: &u32| look.icons.iter().find(|i| i.input == input(c));
        let Some(icons) = cell.controls.iter().map(icon).collect::<Option<Vec<_>>>() else { return };
        let (w, h) = look.sizes[0];
        if let [icon] = icons[..] {
            cell.write(look, &[(&icon.units[0], w, (0, 0))], icon.widths, out);
            return;
        }
        // (two keys side by side, or four as the movement keys lie: the first over the second, the others beside that)
        let (size, places, across, rows): (_, &[(usize, usize)], _, _) =
            if icons.len() > 2 { (2, &[(1, 0), (1, 1), (0, 1), (2, 1)], 3, 2) } else { (1, &[(0, 0), (1, 0)], 2, 1) };
        let (sw, sh) = look.sizes[size];
        let (left, top) = ((w - across * sw) / 2, (h - rows * sh) / 2);
        let tiles: Vec<Tile<'_>> = icons
            .iter()
            .zip(places)
            .map(|(i, (x, y))| (&i.units[size][..], sw, (left + x * sw, top + y * sh)))
            .collect();
        cell.write(look, &tiles, [0, w.min(255) as u8, w.min(255) as u8], out);
    }
}

/// A byte's place in a block-linear texture (x in bytes): the Switch 2's GOB (`gpu/render/rx_nvn.cpp bl_offset`).
#[must_use]
pub fn gob_offset(x: u32, y: u32, gobs: u32, row: u32) -> u32 {
    (y / (8 * gobs)) * 512 * gobs * row
        + (x / 64) * 512 * gobs
        + (y % (8 * gobs) / 8) * 512
        + (((x & 63) >> 5) << 8
            | ((y & 7) >> 2) << 7
            | ((x & 31) >> 4) << 6
            | ((y >> 1) & 1) << 5
            | (y & 1) << 4
            | (x & 15))
}

impl Cell {
    /// The cell's units, empty but for `tiles`, where the file keeps them, and its widths.
    fn write(&self, look: &Look, tiles: &[Tile<'_>], widths: [u8; 3], out: &mut Vec<Written>) {
        let ((w, h), unit) = (look.sizes[0], look.unit);
        let mut cell = look.empty.repeat(w * h);
        for (units, across, (x, y)) in tiles {
            for (row, from) in units.chunks_exact(across * unit).enumerate() {
                let at = ((y + row) * w + x) * unit;
                cell[at..at + from.len()].copy_from_slice(from);
            }
        }
        let mut pieces: Vec<(u32, &[u8])> = Vec::with_capacity(w * h);
        for (row, units) in cell.chunks_exact(w * unit).enumerate() {
            let y = self.y + if self.up { h - 1 - row } else { row } as u32;
            for (x, bytes) in units.chunks_exact(unit).enumerate() {
                let x = (self.x + x as u32) * unit as u32;
                pieces.push((self.data + gob_offset(x, y, self.gobs, self.row), bytes));
            }
        }
        pieces.sort_unstable_by_key(|p| p.0);
        let first = out.len();
        for (off, bytes) in pieces {
            match out[first..].last_mut() {
                Some((o, data)) if *o + data.len() as u32 == off => data.extend(bytes),
                _ => out.push((off, bytes.to_vec())),
            }
        }
        if self.widths != 0 {
            out.push((self.widths, widths.to_vec()));
        }
    }
}

/// One of the game's files.
struct File {
    path: String,
    /// The hash of the game's file it was made from.
    from: u64,
    /// Where its texture archive starts ([`NONE`]: it is a texture's data alone).
    archive: u32,
    look: u32,
    base: Arc<Base>,
    cells: Vec<Cell>,
    /// Its data, once served.
    data: Option<Data>,
    region: Region,
    /// What was served, and what its memory shows.
    served: Vec<Range>,
    served_as: Option<Shown>,
    now: Option<Shown>,
}

/// A game's pictures.
struct Pictures {
    dir: PathBuf,
    files: Vec<File>,
    faces: [Option<Option<Face>>; KEYBOARD + 1],
}

const FACES: [&str; KEYBOARD + 1] = ["switch", "xbox", "ps4", "ps5", "steamdeck", "keyboard"];

impl Pictures {
    fn read(dir: &Path) -> Option<Pictures> {
        let bytes = std::fs::read(dir.join("pictures.bin")).ok()?;
        let mut r = Read(&bytes);
        r.head(b"HPPC")?;
        let mut n = 0;
        let files = r.list(|r| {
            let len = r.u32()?;
            let path = String::from_utf8(r.bytes(len)?.to_vec()).ok()?;
            let (from, archive, look) = (r.u64()?, r.u32()?, r.u32()?);
            let cells = r.list(|r| {
                let (data, gobs, row) = (r.u32()?, r.u32()?, r.u32()?);
                let (x, y, up, widths) = (r.u32()?, r.u32()?, r.u32()? != 0, r.u32()?);
                let controls = r.list(Read::u32)?;
                (gobs > 0 && (1..=4).contains(&controls.len())).then_some(Cell {
                    data,
                    gobs,
                    row,
                    x,
                    y,
                    up,
                    widths,
                    controls,
                })
            })?;
            let base = Base::parse(std::fs::read(dir.join(format!("pictures/{n}.base"))).ok()?)?;
            n += 1;
            Some(File {
                path,
                from,
                archive,
                look,
                base: Arc::new(base),
                cells,
                data: None,
                region: Region::default(),
                served: Vec::new(),
                served_as: None,
                now: None,
            })
        })?;
        Some(Pictures { dir: dir.to_owned(), files, faces: Default::default() })
    }

    /// The runs `file` shows these controls with, in their order.
    fn runs(&mut self, file: usize, shown: &Shown) -> Vec<Written> {
        let Some(slot) = self.faces.get_mut(shown.face) else { return Vec::new() };
        let dir = &self.dir;
        let face = slot.get_or_insert_with(|| {
            let bytes = std::fs::read(dir.join(FACES[shown.face]).join("pictures.bin")).ok()?;
            Face::parse(&bytes)
        });
        let Some(face) = face else { return Vec::new() };
        let (n, file, mut out) = (file as u32, &self.files[file], Vec::new());
        face.guide(n, &file.cells, shown, &mut out);
        if let Some(look) = face.looks.get(file.look as usize) {
            for cell in &file.cells {
                face.cell(look, cell, shown, &mut out);
            }
        }
        out
    }

    /// Which of the files the game opens (`key`: its path in the RomFS, lower case).
    fn find(&self, key: &str) -> Option<usize> {
        self.files.iter().position(|f| f.path.eq_ignore_ascii_case(key))
    }

    /// [`serve`].
    fn serve(&mut self, file: usize, shown: &Shown, made: &Path) -> Option<PathBuf> {
        let written = self.runs(file, shown);
        let f = self.files.get_mut(file)?;
        // (by its whole path: files of one name in several folders, as one for each language, are each their own)
        let base = Path::new(&f.path).file_name()?.to_string_lossy();
        let name = format!("{:016x}-{base}", eat(EMPTY, f.path.to_ascii_lowercase().as_bytes()));
        let (out, key) = (made.join(&name), made.join(format!("{name}.key")));
        let runs = as_runs(&written);
        let want = format!("{:016x}", hash(shown, &written, f.from));
        let kept = || out.is_file() && std::fs::read_to_string(&key).is_ok_and(|k| k == want);
        let ok = runs.is_empty() || kept() || {
            let _ = std::fs::remove_file(&key);
            patch_file(&f.path, &f.base, runs.clone(), &out) && std::fs::write(&key, &want).is_ok()
        };
        if !ok {
            host_sys::log::info(&format!("prompts: {}: not made from this game's file: its own buttons stay", f.path));
            return None;
        }
        f.data = Data::of(&f.base, u64::from(f.archive), &runs);
        f.region.src = Some(Arc::clone(&f.base));
        f.served = runs.iter().map(|r| (r.off, r.data.len() as u32)).collect();
        f.served_as = Some(*shown);
        (!runs.is_empty()).then_some(out)
    }

    /// [`pool`].
    fn pool(&mut self, mem: u64, size: u64) {
        for f in self.files.iter_mut().filter(|f| f.region.base == 0 && f.archive != NONE) {
            let Some(at) = f.data.as_ref().and_then(|d| d.file_of(mem, size)) else { continue };
            f.region.base = at;
            f.region.lo = mem;
            f.region.hi = mem.saturating_add(size);
            f.region.ranges = f.served.clone();
            f.now = f.served_as;
            // (the whole file is there round its texture's data: the widths beside them are written too)
            let mut head = [0u8; 16];
            if f.base.at(0, &mut head) && guest_read(at, 16).is_some_and(|q| q == head) {
                f.region.lo = at.min(mem);
                f.region.hi = f.region.hi.max(at.saturating_add(f.base.size));
            }
            host_sys::log::info(&format!("prompts: {} at {at:#x}: new controls show in it at once", f.path));
            return;
        }
    }

    /// [`loaded`].
    fn loaded(&mut self, at: u64, size: u64) -> bool {
        let Some(end) = at.checked_add(size) else { return false };
        let is = |f: &File| f.archive == NONE && f.base.size == size;
        for f in self.files.iter_mut().filter(|f| is(f)) {
            if f.data.is_none() {
                f.data = Data::alone(&f.base, &[]);
            }
            if !f.data.as_ref().is_some_and(|d| d.is_at(at, at, end)) {
                continue;
            }
            f.region = Region { src: Some(Arc::clone(&f.base)), base: at, lo: at, hi: end, ..Region::default() };
            f.now = None;
            return true;
        }
        false
    }

    /// [`pool_gone`].
    fn pool_gone(&mut self, mem: u64) {
        for f in self.files.iter_mut().filter(|f| f.region.base != 0) {
            let data = f.data.as_ref().map_or(0, |d| d.off);
            if [data, u64::from(f.archive)].iter().any(|at| f.region.base.wrapping_add(*at) == mem) {
                f.region.base = 0;
                f.now = None;
            }
        }
    }

    /// [`show`].
    fn show(&mut self, shown: &Shown) {
        for i in 0..self.files.len() {
            if self.files[i].region.base == 0 || self.files[i].now == Some(*shown) {
                continue;
            }
            // (a texture alone has no pool of its own to tell when the game puts something else there)
            let f = &mut self.files[i];
            let (at, end) = (f.region.lo, f.region.hi);
            if f.archive == NONE && !f.data.as_ref().is_some_and(|d| d.is_at(at, at, end)) {
                f.region.base = 0;
                continue;
            }
            let runs = self.runs(i, shown);
            let f = &mut self.files[i];
            let put = f.region.put_runs(&as_runs(&runs));
            f.now = Some(*shown);
            let outside = if put.outside > 0 { format!(", {} outside its memory", put.outside) } else { String::new() };
            let face = FACES.get(shown.face).unwrap_or(&"?");
            host_sys::log::info(&format!("prompts: now {face} buttons in {}: {} runs{outside}", f.path, put.written));
        }
    }
}

fn as_runs(written: &[Written]) -> Vec<Run<'_>> {
    written.iter().enumerate().map(|(i, (off, data))| Run { off: *off, idx: i as u32, data }).collect()
}

/// FNV-1a: of nothing, and of bytes after what `h` is of.
const EMPTY: u64 = 0xcbf2_9ce4_8422_2325;
fn eat(h: u64, b: &[u8]) -> u64 {
    b.iter().fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// What a file served is made of: which file of the game's (`from`), these controls, what is written.
fn hash(shown: &Shown, written: &[Written], from: u64) -> u64 {
    let h = eat(eat(EMPTY, &from.to_le_bytes()), &(shown.face as u32).to_le_bytes());
    written.iter().fold(h, |h, (off, data)| eat(eat(h, &off.to_le_bytes()), data))
}

static PICTURES: OnceLock<Option<Mutex<Pictures>>> = OnceLock::new();

/// The game folder's pictures (`dir`: its `prompts/`), read at the first call; `None`: the game has none.
fn pictures(dir: Option<&Path>) -> Option<MutexGuard<'static, Pictures>> {
    let all = match dir {
        Some(dir) => PICTURES.get_or_init(|| Pictures::read(dir).map(Mutex::new)),
        None => PICTURES.get()?,
    };
    all.as_ref().map(|p| p.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Whether the game whose `prompts/` is `dir` draws its buttons from pictures.
pub fn here(dir: &Path) -> bool {
    pictures(Some(dir)).is_some()
}

/// Whether the game opens one of the pictures' files (`key`: a path in the RomFS, lower case).
pub fn file(key: &str) -> bool {
    pictures(None).is_some_and(|p| p.find(key).is_some())
}

/// The file at `key` as these controls show it, in the folder `made`: its path, or `None` when the game's own is to be served
/// (nothing in it changes, or it is another file than the build's). Its memory is looked for from now on.
pub fn serve(key: &str, shown: &Shown, made: &Path) -> Option<PathBuf> {
    let mut p = pictures(None)?;
    let file = p.find(key)?;
    p.serve(file, shown, made)
}

/// The game made a memory pool of `size` bytes at `mem`: over the data of one of the files served?
pub fn pool(mem: u64, size: u64) {
    if let Some(mut p) = pictures(None) {
        p.pool(mem, size);
    }
}

/// The game has read `size` bytes of a texture into the memory at `at`: whether they are one of the files that are a texture's
/// data alone. Its buttons are shown there from now on ([`show`]), as long as its bytes are there.
pub fn loaded(at: u64, size: u64) -> bool {
    pictures(None).is_some_and(|mut p| p.loaded(at, size))
}

/// The game finalized the memory pool at `mem`: nothing is written there any more.
pub fn pool_gone(mem: u64) {
    if let Some(mut p) = pictures(None) {
        p.pool_gone(mem);
    }
}

/// These controls shown in every file the game has loaded that shows others.
pub fn show(shown: &Shown) {
    if let Some(mut p) = pictures(None) {
        p.show(shown);
    }
}

/// Whether a file served was found where the game keeps it: a change shows at once.
#[must_use]
pub fn found() -> bool {
    pictures(None).is_some_and(|p| p.files.iter().any(|f| f.region.base != 0))
}

#[cfg(test)]
mod tests;
