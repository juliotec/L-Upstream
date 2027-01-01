//! The buttons of a game that draws them from pictures: an icon sheet ([`crate::bffnt`]), pictures with a button in them. What
//! is made is every face's icons drawn as the game draws its own; the game's side puts them where the player's controls want
//! them, at the start and as the controls change (`game/crates/prompt-files/src/pictures.rs`, which also has the files'
//! format). The game's files are not copied: the parts written over are kept ([`super::base`]).

use super::controllers;
use super::faces::{self, PADDLE, PADS};
use super::guide::Guide;
use super::icons::Icons;
use super::{Making, base, keys};
use crate::raster::{Filter, Image};
use crate::texture::{Texture, astc, gob_offset};
use build_base::key::{Key, sha1_hex};
use build_base::{Error, Result, fsx};
use content::assets::bc7;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The files' version.
const VERSION: u32 = 3;
/// The recipe's: raised when the same inputs would make another output.
const RECIPE: &str = "prompts pictures 6"; // (6: which file each was made from; 5: the controller's picture; 4: samples of one file alone; 3: an empty unit; 2: an icon beside another at half the size)
const PART: &str = "prompts.pictures";

/// The controls after the Switch's buttons ([`faces::SW`]): the left stick's ways up, down, left and right.
pub const STICK: [u32; 4] = [16, 17, 18, 19];
/// ... and the whole right stick.
pub const RIGHT_STICK: u32 = 20;

/// The input of a control the game's own picture is right for no input of.
const NONE: u32 = u32::MAX;

/// How a texture keeps what is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// RGBA8 pixels.
    Pixel,
    /// ASTC 4x4 blocks (sRGB).
    Block,
    /// BC7 blocks (sRGB).
    Bc7,
}

impl Unit {
    fn side(self) -> usize {
        match self {
            Unit::Pixel => 1,
            Unit::Block | Unit::Bc7 => 4,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Unit::Pixel => 4,
            Unit::Block | Unit::Bc7 => 16,
        }
    }

    /// The pixels of one, row by row; `None` when it is a block this does not read.
    fn read(self, unit: &[u8]) -> Option<Vec<[u8; 4]>> {
        match self {
            Unit::Pixel => Some(vec![unit.try_into().ok()?]),
            Unit::Block => Some(astc::decode_block(unit.try_into().ok()?, 4, 4, true)),
            Unit::Bc7 => Some(bc7::decode(unit.try_into().ok()?)?.to_vec()),
        }
    }
}

/// How the game draws its buttons in a file: a light button, its letter dark, a dark line round it.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    /// How its texture is kept.
    pub unit: Unit,
    /// A cell's size in pixels.
    pub cell: (usize, usize),
    /// The largest icon, its line included.
    pub icon: (usize, usize),
    /// The line's width.
    pub line: usize,
    /// The line's grey.
    pub line_grey: u8,
    /// Its alpha.
    pub line_alpha: u8,
    /// The button's grey.
    pub body: u8,
    /// The letter's.
    pub mark: u8,
    /// Icons start at the cell's left, as a font's do, with their widths beside them; else they are in its middle.
    pub font: bool,
}

/// A place that shows a control.
#[derive(Clone, Debug)]
pub struct Cell {
    /// Its texture, `data` in the file.
    pub texture: Texture,
    /// Its top left pixel.
    pub at: (usize, usize),
    /// Whether the texture is kept bottom up.
    pub up: bool,
    /// Where its widths are in the file.
    pub widths: Option<usize>,
    /// What it shows: a Switch button's number, or several shown together.
    pub controls: Vec<u32>,
}

/// One of the game's files.
pub struct File {
    /// Its path under the romfs; for a texture alone, its name.
    pub path: String,
    /// Its bytes, unpacked.
    pub bytes: Vec<u8>,
    /// Where its texture archive starts; `None`: it is one texture's data alone, out of a file the game reads in its own way,
    /// which the game's code tells the game side of once it is in memory.
    pub archive: Option<usize>,
    /// Which of the styles its buttons have.
    pub style: usize,
    /// Its places.
    pub cells: Vec<Cell>,
}

/// An icon in a style: RGBA of a cell, and how wide it is.
#[derive(Clone)]
pub struct Drawn {
    /// The picture.
    pub image: Image,
    /// Its width in pixels.
    pub width: usize,
}

/// What a game's pictures are.
pub struct Pictures {
    /// Its files.
    pub files: Vec<File>,
    /// The styles they are drawn in.
    pub styles: Vec<Style>,
    /// The game's own icon of each Switch button ([`faces::SW`]'s order) in each style: the Switch face's, and the other
    /// controllers' D-pad, which looks alike on all of them.
    pub own: Vec<Vec<Option<Drawn>>>,
    /// The game's bold font, unwrapped, for the keys' words.
    pub label: Option<Vec<u8>>,
    /// Its pictures of the controller, each in one of the files.
    pub guides: Vec<Guide>,
}

/// How far each pixel of `shape` (0 or 255) is from its nearest lit one, in fifths of a pixel (chamfer 5, 7, 11).
fn distance(shape: &Image) -> Vec<u32> {
    let (w, h) = (shape.width as i64, shape.height as i64);
    let mut d: Vec<u32> = shape.data.iter().map(|&v| if v > 127 { 0 } else { u32::MAX / 2 }).collect();
    const NEAR: [(i64, i64, u32); 8] =
        [(-1, 0, 5), (0, -1, 5), (-1, -1, 7), (1, -1, 7), (-1, -2, 11), (1, -2, 11), (-2, -1, 11), (2, -1, 11)];
    let mut pass = |sign: i64, at: &mut dyn Iterator<Item = i64>| {
        for i in at {
            let (x, y) = (i % w, i / w);
            for (dx, dy, far) in NEAR {
                let (nx, ny) = (x + sign * dx, y + sign * dy);
                if (0..w).contains(&nx) && (0..h).contains(&ny) {
                    d[i as usize] = d[i as usize].min(d[(ny * w + nx) as usize] + far);
                }
            }
        }
    };
    pass(1, &mut (0..w * h));
    pass(-1, &mut (0..w * h).rev());
    d
}

/// How many times larger an icon is drawn than shown.
const LARGE: usize = 4;

impl Style {
    /// The style of icons shown together, `across` beside each other and `down` under each other in a cell.
    fn part(&self, across: usize, down: usize) -> Style {
        // (whole units)
        let unit = self.unit.side();
        let side = (self.cell.0 / across).min(self.cell.1 / down) / unit * unit;
        Style { cell: (side, side), icon: (side, side), line: self.line.div_ceil(2), font: false, ..*self }
    }

    /// The icon of `pad` in this style.
    fn draw(&self, icons: &Icons, pad: usize) -> Option<Drawn> {
        let room = (self.icon.0 - 2 * self.line, self.icon.1 - 2 * self.line);
        // (a wide icon as wide as there is room: the square it is drawn in is that wide)
        let m = icons.masks(pad, room.0.max(room.1) * LARGE);
        let (x0, y0, x1, y1) = m.shape.bbox()?;
        let (w, h) = (x1 - x0, y1 - y0);
        let scale = (room.0 as f64 / w as f64).min(room.1 as f64 / h as f64).min(1.0 / LARGE as f64);
        let edge = self.line as f64 / scale;
        let around = edge.ceil() as i64 + 1;
        let cut = |i: &Image| i.crop(x0 as i64 - around, y0 as i64 - around, x1 as i64 + around, y1 as i64 + around);
        let (shape, holes) = (cut(&m.shape), cut(&m.holes));
        let far = distance(&shape);
        let line = Image {
            data: far.iter().map(|&d| if f64::from(d) <= edge * 5.0 { 255 } else { 0 }).collect(),
            ..shape.clone()
        };
        let size = |v: usize| ((v as f64 * scale).round() as usize).max(1);
        let (tw, th) = (size(shape.width), size(shape.height));
        let fit = |i: &Image| i.resize(tw, th, Filter::Box);
        let (shape, holes, line) = (fit(&shape), fit(&holes), fit(&line));
        let mut picture = Image::rgba(tw, th);
        for y in 0..th {
            for x in 0..tw {
                let part = |i: &Image| f64::from(i.at(x, y)) / 255.0;
                let (body, mark) = (part(&shape), part(&holes).min(part(&shape)));
                let round = (1.0 - body) * part(&line) * f64::from(self.line_alpha) / 255.0;
                let alpha = body + round;
                let light = (body - mark) * f64::from(self.body)
                    + mark * f64::from(self.mark)
                    + round * f64::from(self.line_grey);
                let v = if alpha > 0.0 { (light / alpha).round() as u8 } else { 0 };
                picture.px_mut(x, y).copy_from_slice(&[v, v, v, (alpha * 255.0).round() as u8]);
            }
        }
        let (x0, y0, x1, y1) = picture.bbox()?;
        Some(self.placed(&picture.crop(x0 as i64, y0 as i64, x1 as i64, y1 as i64)))
    }

    /// `icon` where this style has it in a cell.
    fn placed(&self, icon: &Image) -> Drawn {
        let mut image = Image::rgba(self.cell.0, self.cell.1);
        let x = if self.font { 0 } else { (self.cell.0 - icon.width.min(self.cell.0)) / 2 };
        image.place(icon, x as i64, ((self.cell.1 - icon.height.min(self.cell.1)) / 2) as i64);
        Drawn { image, width: icon.width }
    }

    /// The game's own `icon` of the style `of`, in this one: its size, its letter's grey and its line.
    pub fn restyled(&self, icon: &Drawn, of: &Style) -> Option<Drawn> {
        let (x0, y0, x1, y1) = icon.image.bbox()?;
        let cut = icon.image.crop(x0 as i64, y0 as i64, x1 as i64, y1 as i64);
        // (a tall one, a stick with its arrow, as large as the cell takes)
        let scale = (self.icon.0 as f64 / of.icon.0 as f64)
            .min(self.icon.1 as f64 / of.icon.1 as f64)
            .min(self.cell.1 as f64 / cut.height as f64);
        let size = |v: usize| ((v as f64 * scale).round() as usize).max(1);
        // (the colours by their alpha, so an edge takes none from beside it)
        let mut light = cut.channel(0).multiply(&cut.channel(3));
        let mut alpha = cut.channel(3);
        light = light.resize(size(cut.width), size(cut.height), Filter::Bicubic);
        alpha = alpha.resize(size(cut.width), size(cut.height), Filter::Bicubic);
        let mut out = Image::rgba(light.width, light.height);
        let grey = |v: f64| {
            let (from, to) = (f64::from(of.body - of.mark), f64::from(self.body - self.mark));
            if v < f64::from(of.body) { f64::from(self.body) - (f64::from(of.body) - v) * to / from } else { v }
        };
        for y in 0..out.height {
            for x in 0..out.width {
                let a = f64::from(alpha.at(x, y));
                // (the line and the button it goes round, each by how much of the pixel it is)
                let line = f64::from(of.line_alpha);
                let body = ((a - line) / (255.0 - line)).clamp(0.0, 1.0);
                let round = (1.0 - body) * (a / line).min(1.0) * f64::from(self.line_alpha) / 255.0;
                let alpha = body + round;
                if alpha > 0.0 {
                    // (what the line gives, taken off: the button's own grey)
                    let edge = (1.0 - body) * (a / line).min(1.0) * line / 255.0 * f64::from(of.line_grey);
                    let own = f64::from(light.at(x, y)) - edge;
                    let v = if body > 0.0 { grey((own / body).min(255.0)).max(0.0) } else { 0.0 };
                    let v = ((v * body + round * f64::from(self.line_grey)) / alpha).round() as u8;
                    out.px_mut(x, y).copy_from_slice(&[v, v, v, (alpha * 255.0).round() as u8]);
                }
            }
        }
        Some(self.placed(&out))
    }

    /// The left bearing, the width and the advance of an icon this wide, as the game's own font has them.
    fn widths(&self, width: usize) -> [u32; 3] {
        if !self.font {
            return [0, self.cell.0 as u32, self.cell.0 as u32];
        }
        let advance = (width + 16).min(self.cell.0 + 6).max(width);
        [((advance - width) / 2) as u32, width as u32, advance as u32]
    }

    /// An icon's units, row by row.
    fn encoded(&self, image: &Image) -> Vec<u8> {
        if self.unit == Unit::Pixel {
            return image.data.clone();
        }
        let mut out = Vec::with_capacity(image.width * image.height);
        for by in 0..image.height / 4 {
            for bx in 0..image.width / 4 {
                let texels: [[u8; 4]; 16] =
                    std::array::from_fn(|k| image.px(bx * 4 + k % 4, by * 4 + k / 4).try_into().expect("RGBA"));
                out.extend(match self.unit {
                    Unit::Bc7 => bc7::block(texels.as_flattened().try_into().expect("16 pixels"), true),
                    _ => astc::encode_block(&texels, true),
                });
            }
        }
        out
    }
}

/// The file's texture as the cells' units see it: its GOBs a row.
fn row(t: &Texture, unit: Unit) -> usize {
    (t.width.div_ceil(unit.side()) * unit.bytes()).div_ceil(64)
}

fn put(out: &mut Vec<u8>, n: impl TryInto<u32>) {
    out.extend(n.try_into().unwrap_or(NONE).to_le_bytes());
}

/// `pictures.bin`: the files and their places.
fn places(files: &[File], styles: &[Style]) -> Vec<u8> {
    let mut out = b"HPPC".to_vec();
    put(&mut out, VERSION);
    put(&mut out, files.len());
    for f in files {
        let unit = styles[f.style].unit;
        put(&mut out, f.path.len());
        out.extend(f.path.as_bytes());
        // (which file of the game's: its SHA-1's first 16 digits)
        out.extend(u64::from_str_radix(&sha1_hex(&f.bytes)[..16], 16).unwrap_or_default().to_le_bytes());
        put(&mut out, f.archive.map_or(NONE, |at| at as u32));
        put(&mut out, f.style);
        put(&mut out, f.cells.len());
        for c in &f.cells {
            put(&mut out, c.texture.data);
            put(&mut out, c.texture.gobs);
            put(&mut out, row(&c.texture, unit));
            put(&mut out, c.at.0 / unit.side());
            put(&mut out, c.at.1 / unit.side());
            put(&mut out, u32::from(c.up));
            put(&mut out, c.widths.unwrap_or(0));
            put(&mut out, c.controls.len());
            for &n in &c.controls {
                put(&mut out, n);
            }
        }
    }
    out
}

/// Where a block of a file's texture is in it; `None` for a file with no place.
fn block_at(f: &File, (bx, by): (usize, usize)) -> Option<usize> {
    let t = &f.cells.first()?.texture;
    Some(t.data + gob_offset(bx * 16, by, t.gobs, row(t, Unit::Block)))
}

/// The game's bytes under all that may be written in `f`, one of `of`'s files; why not, when a place is not in the file.
fn under(f: &File, of: &Pictures) -> std::result::Result<Vec<u8>, &'static str> {
    let (files, style) = (&of.files, &of.styles[f.style]);
    let (side, bytes) = (style.unit.side(), style.unit.bytes());
    let mut ranges = vec![(0, 16)];
    for c in &f.cells {
        for y in 0..style.cell.1 / side {
            for x in 0..style.cell.0 / side {
                let x = (c.at.0 / side + x) * bytes;
                ranges.push((
                    c.texture.data + gob_offset(x, c.at.1 / side + y, c.texture.gobs, row(&c.texture, style.unit)),
                    bytes,
                ));
            }
        }
        ranges.extend(c.widths.map(|at| (at, 3)));
    }
    for g in of.guides.iter().filter(|g| files.get(g.file).is_some_and(|its| its.path == f.path)) {
        let (x0, y0, x1, y1) = g.area;
        for by in y0 as usize / 4..=y1 as usize / 4 {
            ranges.extend((x0 as usize / 4..=x1 as usize / 4).filter_map(|bx| Some((block_at(f, (bx, by))?, 16))));
        }
    }
    if ranges.iter().any(|(at, n)| at + n > f.bytes.len()) {
        return Err("a button's place is past its end");
    }
    let others: Vec<_> = files.iter().filter(|o| o.path != f.path).map(|o| (&o.bytes[..], o.archive)).collect();
    base::archive_base(&f.bytes, f.archive, &ranges, &others).ok_or("its textures are not the ones known")
}

/// One face's `pictures.bin`.
fn face_file(face: &str, icons: Option<&Icons>, of: &Pictures, dump: Option<&std::path::Path>) -> Result<Vec<u8>> {
    let keyboard = face == "keyboard";
    let button = |pad: usize| faces::DEFAULT.iter().position(|d| *d == PADS[pad]);
    let is_way = |pad: usize| ["up", "down", "left", "right"].contains(&PADS[pad]);
    let theirs = |pad: usize| face == "switch" || is_way(pad) || !icons.is_some_and(|i| i.has(pad));
    let mut out = b"HPPF".to_vec();
    put(&mut out, VERSION);
    for (b, pad) in faces::DEFAULT.iter().enumerate() {
        let own = !keyboard && theirs(faces::pad(pad)) && of.own.iter().all(|own| own[b].is_some());
        put(&mut out, if own { faces::pad(pad) as u32 } else { NONE });
    }
    put(&mut out, of.styles.len());
    for (style, own) in of.styles.iter().zip(&of.own) {
        let (pair, four) = (style.part(2, 1), style.part(3, 2));
        let mut found = Vec::new();
        for input in 0..if keyboard { 257 } else { PADS.len() } {
            let own = (!keyboard && input < PADDLE && theirs(input)).then(|| own[button(input)?].clone()).flatten();
            let sizes = [style, &pair, &four];
            let drawn: Option<Vec<Drawn>> = match (own, icons) {
                (Some(own), _) => {
                    let parts = sizes[1..].iter().map(|s| s.restyled(&own, style));
                    std::iter::once(Some(own.clone())).chain(parts).collect()
                }
                (None, Some(icons)) if keyboard || icons.has(input) => {
                    sizes.iter().map(|s| s.draw(icons, input)).collect()
                }
                _ => continue,
            };
            found.extend(drawn.map(|d| (input, d)));
        }
        put(&mut out, style.unit.bytes());
        for s in [style, &pair, &four] {
            put(&mut out, s.cell.0 / s.unit.side());
            put(&mut out, s.cell.1 / s.unit.side());
        }
        out.extend(style.encoded(&Image::rgba(style.unit.side(), style.unit.side())));
        put(&mut out, found.len());
        for (input, sizes) in &found {
            put(&mut out, *input);
            for n in style.widths(sizes[0].width) {
                put(&mut out, n);
            }
            for (size, icon) in ["", "pair-", "four-"].iter().zip(sizes) {
                out.extend(style.encoded(&icon.image));
                if let Some(d) = dump {
                    let name = format!("{size}{}-{input:03x}.png", if style.font { "font" } else { "picture" });
                    fsx::write_atomic(&d.join(face).join(name), &icon.image.png())?;
                }
            }
        }
    }
    let mut drawn = Vec::new();
    for g in &of.guides {
        drawn.extend(g.layers(face)?.map(|layers| (g.file, layers)));
    }
    put(&mut out, drawn.len());
    for (file, layers) in &drawn {
        put(&mut out, *file);
        put(&mut out, layers.len());
        for l in layers {
            put(&mut out, l.when.len());
            for (button, input) in &l.when {
                put(&mut out, *button);
                put(&mut out, *input);
            }
            put(&mut out, l.blocks.len());
            for (at, bytes) in &l.blocks {
                put(&mut out, block_at(&of.files[*file], *at).unwrap_or_default());
                out.extend(bytes);
            }
        }
    }
    Ok(out)
}

/// The game's own icons of the Switch's buttons in `file`: what each cell that shows one of them has now.
pub fn own_icons(file: &File, style: &Style) -> Vec<Option<Drawn>> {
    let (side, bytes) = (style.unit.side(), style.unit.bytes());
    (0..faces::SW.len() as u32)
        .map(|b| {
            let c = file.cells.iter().find(|c| c.controls == [b])?;
            let mut cell = Image::rgba(style.cell.0, style.cell.1);
            for y in 0..cell.height / side {
                for x in 0..cell.width / side {
                    let ty = c.at.1 / side + if c.up { cell.height / side - 1 - y } else { y };
                    let at = gob_offset((c.at.0 / side + x) * bytes, ty, c.texture.gobs, row(&c.texture, style.unit));
                    let at = c.texture.data.checked_add(at)?;
                    for (k, px) in style.unit.read(file.bytes.get(at..at + bytes)?)?.iter().enumerate() {
                        // (a block's pixel nothing shows of may have any colour)
                        if px[3] > 0 || side == 1 {
                            cell.px_mut(x * side + k % side, y * side + k / side).copy_from_slice(px);
                        }
                    }
                }
            }
            let (_, _, x1, _) = cell.bbox()?;
            Some(Drawn { image: cell, width: x1 })
        })
        .collect()
}

impl Making<'_> {
    /// Every face's icons for the game's `pictures`, read by `read` from its files at `paths` when they are to be made again.
    /// Files that are not the ones known keep the game's own buttons.
    pub fn pictures(
        &mut self,
        recipe: &str,
        paths: &[&str],
        make: impl FnOnce(&Self) -> Result<std::result::Result<Pictures, String>>,
    ) -> Result<()> {
        let mut key = Key::new();
        key.text("recipe", RECIPE).text("game", recipe);
        for p in paths {
            self.key(&mut key, p)?;
        }
        for face in faces::all_faces() {
            key.text(face, &controllers::png(face).map(sha1_hex).unwrap_or_default());
        }
        let kenney = super::kenney_fonts(self.sources, self.cache, &mut key)?;
        if self.kept(PART, &key)? {
            return Ok(());
        }
        let list = self.out.join("pictures.bin");
        // (made last, so the game side finds all of them or none)
        fsx::remove_file(&list)?;
        let of = match make(self)? {
            Ok(of) => of,
            Err(why) => {
                self.report.warn("prompts_pictures", format!("The game keeps its own button icons: {why}."));
                return Ok(());
            }
        };
        let mut outputs = Vec::new();
        for (i, f) in of.files.iter().enumerate() {
            match under(f, &of) {
                Ok(base) => {
                    let path = self.out.join(format!("pictures/{i}.base"));
                    fsx::write_atomic(&path, &base)?;
                    outputs.push(path);
                }
                Err(why) => {
                    self.report
                        .warn("prompts_pictures", format!("The game keeps its own button icons: {}: {why}.", f.path));
                    return Ok(());
                }
            }
        }
        let names = faces::all_faces();
        let (next, done) = (AtomicUsize::new(0), Mutex::new(Ok(Vec::<PathBuf>::new())));
        let (out, dump) = (self.out, self.options.dump.as_deref());
        let one = |face: &str| -> Result<PathBuf> {
            let font = |name: &str| kenney.get(name).map(Vec::as_slice);
            let icons = match face {
                "keyboard" => {
                    let k = font(keys::FONT).ok_or_else(|| Error::format(keys::FONT, "Kenney's font is missing"))?;
                    Some(Icons::keys(of.label.as_deref(), k)?)
                }
                // (the game's own, but for the paddles, which are the same on every face)
                "switch" => Some(Icons::paddles(font(faces::PADDLE_FONT))?),
                _ => {
                    let own = faces::face(face).and_then(|f| font(f.font));
                    Some(Icons::new(face, &[], own, font(faces::PADDLE_FONT))?)
                }
            };
            let path = out.join(face).join("pictures.bin");
            fsx::write_atomic(&path, &face_file(face, icons.as_ref(), &of, dump)?)?;
            Ok(path)
        };
        std::thread::scope(|s| {
            for _ in 0..self.options.jobs.clamp(1, names.len()) {
                s.spawn(|| {
                    while let Some(face) = names.get(next.fetch_add(1, Ordering::SeqCst)) {
                        let made = one(face);
                        let mut done = done.lock().unwrap_or_else(|p| p.into_inner());
                        match (made, done.as_mut()) {
                            (Ok(path), Ok(paths)) => paths.push(path),
                            (Err(e), Ok(_)) => *done = Err(e),
                            (_, Err(_)) => {}
                        }
                    }
                });
            }
        });
        outputs.extend(done.into_inner().unwrap_or_else(|p| p.into_inner())?);
        fsx::write_atomic(&list, &places(&of.files, &of.styles))?;
        outputs.push(list);
        self.record(PART, &key, &outputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks of zeros are drawn in the format's error colour: what is empty is a block that says so.
    #[test]
    fn an_empty_unit_shows_nothing() {
        let mut style = Style {
            unit: Unit::Pixel,
            cell: (96, 84),
            icon: (92, 80),
            line: 4,
            line_grey: 0,
            line_alpha: 191,
            body: 247,
            mark: 33,
            font: false,
        };
        assert_eq!(style.encoded(&Image::rgba(1, 1)), [0; 4]);
        style.unit = Unit::Block;
        let block: [u8; 16] = style.encoded(&Image::rgba(4, 4)).try_into().unwrap();
        assert!(astc::decode_block(&block, 4, 4, true).iter().all(|p| p[3] == 0));
        assert_eq!(astc::decode_block(&[0; 16], 4, 4, true)[0], [255, 0, 255, 255], "why it is not zeros");
        style.unit = Unit::Bc7;
        let block = style.encoded(&Image::rgba(4, 4));
        assert!(style.unit.read(&block).unwrap().iter().all(|p| p[3] == 0));
        // (the parts of a cell, in whole blocks)
        assert_eq!((style.part(2, 1).cell, style.part(3, 2).cell), ((48, 48), (32, 32)));
    }
}
