//! A picture of the controller with lines from its labels to the controls they are on, for a game that draws one: each face's
//! controller in the game's own look, the controls in use lit, and the lines going where the player's bindings have them.
//!
//! The game says how it draws ([`Look`]), where the picture is and which labels it has ([`Guide`]); its own controller, for the
//! Switch's face, it takes from its picture ([`Controller::of_game`]), the others are Longshot's drawings
//! ([`super::controllers`]). What is made is the blocks of the game's texture that change: those of a face's controller, then
//! those of each label on each input, laid over them on the game side as the bindings are (`game/crates/prompt-files`).

use super::controllers::{self, BODY, BUTTON, MARK, Parts, ends};
use super::faces::{self, PADDLE, PADS};
use super::lines::{self, DOWN, Grid, route};
use crate::raster::{Filter, Image};
use crate::texture::astc;
use build_base::Result;
use std::collections::{BTreeMap, HashMap};

/// How the game draws a controller. A pair of greys is the picture's from its top to its bottom.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// The controller's body.
    pub body: (u8, u8),
    /// Its buttons and sticks.
    pub button: (u8, u8),
    /// The letters on them.
    pub mark: u8,
    /// A control in use, and the lines.
    pub lit: [u8; 3],
    /// The letter on one.
    pub lit_mark: u8,
    /// How thick a line is.
    pub line: i64,
}

/// What a label is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// A Switch button (its number): the input it is on.
    Button(u32),
    /// The left stick, which is what it is on every controller.
    Stick,
}

/// Where the line of a label starts, which way it goes, and what for.
#[derive(Clone, Copy, Debug)]
pub struct Label {
    /// What its line ends on.
    pub end: End,
    /// Its first pixel, the middle of its thickness.
    pub at: (i64, i64),
    /// Its way ([`lines::DIRS`]).
    pub toward: usize,
    /// How many steps of [`STEP`] pixels it goes before it turns: another number for each label, so that two of them never run
    /// along the same row.
    pub stub: i64,
}

/// A rectangle (x0, y0, x1, y1), its last row and column in it.
pub type Rect = (i64, i64, i64, i64);

/// A game's picture of a controller.
pub struct Guide {
    /// The game's file it is in ([`super::pictures::Pictures::files`]).
    pub file: usize,
    /// It as the game has it (RGBA).
    pub game: Image,
    /// ... and with nothing where the controller and the lines were.
    pub background: Image,
    /// The game's own controller there: the Switch face's.
    pub own: Controller,
    /// Where lines may go; nothing past it changes.
    pub area: Rect,
    /// What lines keep off, but one that has to cross it to leave its label.
    pub walls: Vec<Rect>,
    /// The labels.
    pub labels: Vec<Label>,
    /// The look.
    pub look: Look,
    /// Where the middle of a drawing goes, and how large it is drawn (1: 1160 pixels across).
    pub place: ((f64, f64), f64),
}

/// How far a drawing is moved up or down from [`Guide::place`] to have its stick in the row of the stick's label.
const NUDGE: f64 = 30.0;
/// The lines' grid, and how far they keep off what they pass (less, when there is no way so).
pub const STEP: i64 = 4;
const BEND: i64 = 32;
const CROSS: i64 = 20;
const CLEAR: [f64; 3] = [8.0, 4.0, 2.0];

/// A controller where it is in a game's picture (images of the picture's size): as it is, and with every control lit.
#[derive(Clone)]
pub struct Controller {
    plain: Image,
    lit: Image,
    parts: Parts,
    /// Each input's control: how much of each pixel is it.
    controls: Vec<(&'static str, Image)>,
}

fn mix(a: u8, b: u8, part: f64) -> u8 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * part).round() as u8
}

/// Which pixels of `im` belong to the control `pad`: what is not one of its black lines, from the control's place on.
/// `button`: the darkest grey a button has there.
fn control(im: &Image, parts: &Parts, pad: &str, button: u8) -> Image {
    let mut out = Image::grey(im.width, im.height);
    let Some((px, py, r)) = parts.get(pad) else { return out };
    let (w, h) = (im.width as i64, im.height as i64);
    let open = |x: i64, y: i64| {
        (0..w).contains(&x) && (0..h).contains(&y) && {
            let p = im.px(x as usize, y as usize);
            p[3] > 250 && f64::from(p[0]) >= 0.6 * f64::from(button)
        }
    };
    let middle = |a: &str, b: &str| {
        let (a, b) = (parts.get(a).unwrap_or_default(), parts.get(b).unwrap_or_default());
        ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
    };
    let (cx, cy) = middle("up", "down");
    let side = usize::from(pad.starts_with('r'));
    // (a cross is one shape: an arm of it is what is nearer to it than to the others; and some shoulders are one bar)
    let its = |x: i64, y: i64| {
        let (x, y) = (x as f64, y as f64);
        match pad {
            "up" => cy - y >= (x - cx).abs(),
            "down" => y - cy >= (x - cx).abs(),
            "left" => cx - x >= (y - cy).abs(),
            "right" => x - cx >= (y - cy).abs(),
            _ if r == 0.0 => (parts.shoulders[side].0..=parts.shoulders[side].1).contains(&x),
            _ => true,
        }
    };
    let mut todo = Vec::new();
    if r == 0.0 {
        let x = px as i64;
        todo.extend((0..h).find(|&y| open(x, y)).map(|y| (x, y)));
    } else {
        // (all that is in it, as its letter may cut it; of a stick its cap)
        let reach = if pad.ends_with("stick") { r * 0.5 } else { r * 0.75 };
        for y in (py - reach) as i64..=(py + reach) as i64 {
            for x in (px - reach) as i64..=(px + reach) as i64 {
                if (x as f64 - px).hypot(y as f64 - py) <= reach && open(x, y) {
                    todo.push((x, y));
                }
            }
        }
    }
    while let Some((x, y)) = todo.pop() {
        if !open(x, y) || !its(x, y) || out.at(x as usize, y as usize) > 0 {
            continue;
        }
        out.px_mut(x as usize, y as usize)[0] = 255;
        todo.extend(lines::DIRS.map(|(dx, dy)| (x + dx, y + dy)));
    }
    out
}

/// What each pixel of one of our drawings is: the grey of the nearest whole one, its body's or a button's.
fn fills(im: &Image) -> Vec<u8> {
    let (w, h) = (im.width, im.height);
    let mut out = vec![0u8; w * h];
    let mut next: Vec<usize> = Vec::new();
    for (i, p) in im.data.as_chunks::<4>().0.iter().enumerate() {
        if p[3] > 250 && (p[0] == BODY || p[0] == BUTTON) {
            out[i] = p[0];
            next.push(i);
        }
    }
    while !next.is_empty() {
        for i in std::mem::take(&mut next) {
            let (x, y) = (i % w, i / w);
            let near = [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)];
            for (_, n) in near.into_iter().filter(|n| n.0) {
                if out[n] == 0 && im.data[n * 4 + 3] > 0 {
                    out[n] = out[i];
                    next.push(n);
                }
            }
        }
    }
    out
}

/// One of our drawings in a game's look, plain and lit.
fn recoloured(im: &Image, look: &Look) -> (Image, Image) {
    let fills = fills(im);
    let (_, y0, _, y1) = im.bbox().unwrap_or((0, 0, 1, 1));
    // (how much of a pixel is a black line; a little thicker than drawn, as it is shown smaller)
    let mut line = Image::grey(im.width, im.height);
    for (i, p) in im.data.as_chunks::<4>().0.iter().enumerate().filter(|&(i, _)| fills[i] > 0) {
        line.data[i] = ((1.0 - (f64::from(p[0]) / f64::from(fills[i])).min(1.0)) * 255.0).round() as u8;
    }
    let line = line.rank(3, true);
    let (mut plain, mut lit) = (im.clone(), im.clone());
    for (i, p) in im.data.as_chunks::<4>().0.iter().enumerate().filter(|&(i, _)| fills[i] > 0) {
        let down = ((i / im.width) as f64 - y0 as f64) / (y1 - y0) as f64;
        let button = fills[i] == BUTTON;
        let (top, bottom) = if button { look.button } else { look.body };
        let grey = mix(top, bottom, down);
        let mark = ((f64::from(p[0]) - f64::from(fills[i])) / f64::from(MARK - fills[i])).clamp(0.0, 1.0);
        let ink = |fill: u8, letter: u8| mix(mix(fill, letter, mark), 0, f64::from(line.data[i]) / 255.0);
        for k in 0..3 {
            plain.data[i * 4 + k] = ink(grey, look.mark);
            lit.data[i * 4 + k] = ink(look.lit[k], look.lit_mark);
        }
    }
    (plain, lit)
}

impl Controller {
    /// The game's own, from `plain`: its picture with the controller alone, no control lit. `shoulders`: which of its pixels
    /// (255) are the shoulders, as they may have no line round them.
    #[must_use]
    pub fn of_game(plain: Image, shoulders: &Image, parts: Parts, look: &Look) -> Controller {
        let (light, dark) = (look.button.0.max(look.button.1), look.button.0.min(look.button.1));
        let mut lit = plain.clone();
        for p in lit.data.as_chunks_mut::<4>().0 {
            let v = f64::from(p[0]);
            let mark = ((v - f64::from(light)) / (f64::from(look.mark) - f64::from(light))).clamp(0.0, 1.0);
            for (k, c) in look.lit.into_iter().enumerate() {
                p[k] = mix(0, mix(c, look.lit_mark, mark), (v / f64::from(dark)).min(1.0));
            }
        }
        let half = |side: usize| {
            let (x0, x1) = parts.shoulders[side];
            let mut out = Image::grey(plain.width, plain.height);
            out.place(&shoulders.crop(x0 as i64, 0, x1 as i64 + 1, plain.height as i64), x0 as i64, 0);
            out
        };
        let its = |pad: &str| match parts.get(pad) {
            Some((_, _, 0.0)) => half(usize::from(pad.starts_with('r'))),
            _ => control(&plain, &parts, pad, dark),
        };
        let controls = PADS[..PADDLE].iter().map(|&p| (p, its(p))).collect();
        Controller { plain, lit, parts, controls }
    }

    /// Our drawing of the face's, for `guide`; `None` for a face with none.
    fn of_face(face: &str, guide: &Guide) -> Result<Option<Controller>> {
        let (Some(im), Some(parts)) = (controllers::drawing(face)?, controllers::parts(face)) else { return Ok(None) };
        let ((cx, cy), scale) = guide.place;
        let Some((x0, y0, x1, y1)) = im.bbox() else { return Ok(None) };
        let left = (cx - (x0 + x1) as f64 / 2.0 * scale).round();
        let mut top = (cy - (y0 + y1) as f64 / 2.0 * scale).round();
        let row = guide.labels.iter().find(|l| l.end == End::Stick || l.toward < DOWN).map(|l| l.at.1 as f64);
        if let (Some(row), Some((_, y, _))) = (row, parts.get("lstick")) {
            let off = (row - (top + y * scale)).round();
            top += if off.abs() <= NUDGE { off } else { 0.0 };
        }
        let size = |v: usize| (v as f64 * scale).round() as usize;
        let small = (size(im.width), size(im.height));
        let placed = |im: &Image| {
            let mut out = Image::new(guide.game.width, guide.game.height, im.channels, &[0; 4][..im.channels]);
            out.place(&im.resize(small.0, small.1, Filter::Box), left as i64, top as i64);
            out
        };
        let (plain, lit) = recoloured(&im, &guide.look);
        let controls = PADS[..PADDLE].iter().map(|&p| (p, placed(&control(&im, &parts, p, BUTTON)))).collect();
        let at = |(x, y): (f64, f64)| (left + x * scale, top + y * scale);
        let moved = Parts {
            points: parts.points.iter().map(|&(p, (x, y, r))| (p, (at((x, y)).0, at((x, y)).1, r * scale))).collect(),
            boxes: parts
                .boxes
                .iter()
                .map(|&(x0, y0, x1, y1)| {
                    let (a, b) = (at((x0, y0)), at((x1, y1)));
                    (a.0, a.1, b.0, b.1)
                })
                .collect(),
            shoulders: parts.shoulders.map(|(x0, x1)| (at((x0, 0.0)).0, at((x1, 0.0)).0)),
        };
        Ok(Some(Controller { plain: placed(&plain), lit: placed(&lit), parts: moved, controls }))
    }

    /// The controller's top edge in a column.
    fn top(&self, x: i64) -> Option<i64> {
        let x = usize::try_from(x).ok().filter(|&x| x < self.plain.width)?;
        (0..self.plain.height).find(|&y| self.plain.px(x, y)[3] > 127).map(|y| y as i64)
    }

    /// `im` with the control `pad` lit.
    fn light(&self, im: &mut Image, pad: &str) {
        let Some((_, control)) = self.controls.iter().find(|c| c.0 == pad) else { return };
        for (i, &part) in control.data.iter().enumerate().filter(|(_, part)| **part > 0) {
            let part = f64::from(part) / 255.0;
            for k in i * 4..i * 4 + 3 {
                im.data[k] = mix(im.data[k], self.lit.data[k], part);
            }
        }
    }
}

/// A 4 x 4 block's texels.
type Block = [[u8; 4]; 16];

fn block(im: &Image, (bx, by): (usize, usize)) -> Block {
    std::array::from_fn(|k| im.px(bx * 4 + k % 4, by * 4 + k / 4).try_into().expect("RGBA"))
}

/// Blocks to write, by their row and column in the texture, when each of these controls is on this input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// (a Switch button, a pad input), none: always.
    pub when: Vec<(u32, u32)>,
    /// The blocks, encoded.
    pub blocks: Vec<((usize, usize), [u8; 16])>,
}

impl Guide {
    /// What a face shows, the first layer first: its controller, then each button on each input its controller has, then two
    /// of them where both have something in one block. `None`: the game's own picture stays, on the keyboard's face.
    pub fn layers(&self, face: &str) -> Result<Option<Vec<Layer>>> {
        let ours;
        let controller = if face == "switch" {
            &self.own
        } else if let Some(c) = Controller::of_face(face, self)? {
            ours = c;
            &ours
        } else {
            return Ok(None);
        };
        let mut known: HashMap<Block, [u8; 16]> = HashMap::new();
        let mut encode = |b: Block| *known.entry(b).or_insert_with(|| astc::encode_block(&b, true));
        let all = || {
            let (x0, y0, x1, y1) = self.area;
            let across = move || x0 as usize / 4..=x1 as usize / 4;
            (y0 as usize / 4..=y1 as usize / 4).flat_map(move |by| across().map(move |bx| (bx, by)))
        };
        let changed = |new: &Image, old: &Image| -> BTreeMap<(usize, usize), Block> {
            all().map(|at| (at, block(new, at))).filter(|(at, b)| *b != block(old, *at)).collect()
        };

        let mut base = self.background.clone();
        over(&mut base, &controller.plain);
        let mut stays = Image::grey(base.width, base.height);
        for l in self.labels.iter().filter(|l| l.end == End::Stick) {
            stays = stays.lighter(&self.line(controller, l, "lstick", &stays));
            controller.light(&mut base, "lstick");
            self.paint(&mut base, &stays);
        }
        let near = stays.rank(5, true);
        let first = changed(&base, &self.game).into_iter().map(|(at, b)| (at, encode(b))).collect();
        let mut layers = vec![Layer { when: Vec::new(), blocks: first }];

        // (the switch's own default is there too: with one button moved, the others are drawn as the rest)
        let mut each = Vec::new();
        for l in &self.labels {
            let End::Button(button) = l.end else { continue };
            for pad in &PADS[..PADDLE] {
                if controller.parts.get(pad).is_none() {
                    continue;
                }
                let mut im = base.clone();
                controller.light(&mut im, pad);
                self.paint(&mut im, &self.line(controller, l, pad, &near));
                each.push(((button, faces::pad(pad) as u32), changed(&im, &base)));
            }
        }
        for (when, blocks) in &each {
            let blocks = blocks.iter().map(|(at, b)| (*at, encode(*b))).collect();
            layers.push(Layer { when: vec![*when], blocks });
        }
        for (i, (one, its)) in each.iter().enumerate() {
            for (other, theirs) in each[i + 1..].iter().filter(|o| o.0.0 != one.0) {
                let mut blocks = Vec::new();
                for (at, a) in its {
                    let Some(b) = theirs.get(at).filter(|b| *b != a) else { continue };
                    let was = block(&base, *at);
                    let line = |t: [u8; 4]| t[..3] == self.look.lit && t[3] == 255;
                    let both = std::array::from_fn(|k| if a[k] == was[k] || line(b[k]) { b[k] } else { a[k] });
                    blocks.push((*at, encode(both)));
                }
                if !blocks.is_empty() {
                    layers.push(Layer { when: vec![*one, *other], blocks });
                }
            }
        }
        Ok(Some(layers))
    }

    /// The line from `label` to the control `pad`, white on black; nothing when there is no way.
    fn line(&self, controller: &Controller, label: &Label, pad: &str, stays: &Image) -> Image {
        let size = self.game.size();
        let Some(mut part) = controller.parts.get(pad) else { return Image::grey(size.0, size.1) };
        let (x, y) = (label.at.0 as f64, label.at.1 as f64);
        if part.2 == 0.0 {
            // (a shoulder's top edge, where it is nearest to the label, but not in another label's column: their lines would be
            // one)
            let (x0, x1) = controller.parts.shoulders[usize::from(pad.starts_with('r'))];
            part.0 = x.max(x0 + CLEAR[0]).min(x1 - CLEAR[0]).round();
            let others = self.labels.iter().filter(|l| l.toward == DOWN && l.at != label.at);
            if let Some(o) = others.map(|l| l.at.0 as f64).find(|o| (o - part.0).abs() < 2.0 * CLEAR[0]) {
                part.0 = o + 2.0 * CLEAR[0] * (part.0 - x).signum();
            }
            part.1 = controller.top(part.0 as i64).map_or(part.1, |y| y as f64 + 1.0);
        }
        // (straight, when that is still on the control)
        let level = label.toward < DOWN;
        let (along, own) = if level { (&mut part.1, y) } else { (&mut part.0, x) };
        if part.2 > 0.0 && (*along - own).abs() <= part.2 / 2.0 {
            *along = own;
        }
        let mut goals = ends(pad, part, 0);
        if part.2 == 0.0 {
            goals.retain(|g| g.1 == DOWN);
        }
        // (a shoulder's trigger and bumper are one shape)
        let its = match pad {
            "ltrigger" | "lshoulder" => ["ltrigger", "lshoulder"],
            "rtrigger" | "rshoulder" => ["rtrigger", "rshoulder"],
            _ => [pad; 2],
        };
        let blocked = |clear: f64, (px, py): (f64, f64)| {
            let own = if level { py == y } else { px == x };
            controller.parts.blocks((px, py), |p| p, clear, &its)
                || (!own
                    && self.walls.iter().any(|&(x0, y0, x1, y1)| {
                        (x0 as f64..=x1 as f64).contains(&px) && (y0 as f64..=y1 as f64).contains(&py)
                    }))
        };
        let grid = Grid { area: self.area, step: STEP, bend: BEND, cross: CROSS, stub: label.stub, early: true };
        let way = CLEAR
            .iter()
            .find_map(|&clear| route(&grid, label.at, label.toward, &|x, y| blocked(clear, (x, y)), stays, &goals));
        way.map_or_else(|| Image::grey(size.0, size.1), |way| lines::draw(size, &way, self.look.line))
    }

    /// A line in its colour over `im`, whole pixels, and that colour in the clear ones beside it, so its edge keeps it.
    fn paint(&self, im: &mut Image, line: &Image) {
        let [r, g, b] = self.look.lit;
        let (w, h) = (im.width, im.height);
        for (x, y) in (0..w * h).filter(|&i| line.data[i] > 0).map(|i| (i % w, i / w)) {
            for (nx, ny) in (y.max(1) - 1..=(y + 1).min(h - 1))
                .flat_map(|ny| (x.max(1) - 1..=(x + 1).min(w - 1)).map(move |nx| (nx, ny)))
            {
                let px = im.px_mut(nx, ny);
                if px[3] == 0 {
                    px.copy_from_slice(&[r, g, b, 0]);
                }
            }
            im.px_mut(x, y).copy_from_slice(&[r, g, b, 255]);
        }
    }
}

/// `top` over `im`.
fn over(im: &mut Image, top: &Image) {
    for (p, t) in im.data.as_chunks_mut::<4>().0.iter_mut().zip(top.data.as_chunks::<4>().0) {
        let (a, under) = (f64::from(t[3]) / 255.0, f64::from(p[3]) / 255.0);
        let alpha = a + under * (1.0 - a);
        if t[3] == 0 || alpha == 0.0 {
            continue;
        }
        for k in 0..3 {
            p[k] = ((f64::from(t[k]) * a + f64::from(p[k]) * under * (1.0 - a)) / alpha).round() as u8;
        }
        p[3] = (alpha * 255.0).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::super::controllers::Places;
    use super::super::lines::{LEFT, RIGHT};
    use super::*;

    const SIZE: (usize, usize) = (880, 480);
    const LOOK: Look =
        Look { body: (140, 80), button: (70, 60), mark: 180, lit: [250, 180, 30], lit_mark: 30, line: 3 };
    const LABELS: [Label; 4] = [
        Label { end: End::Button(6), at: (300, 11), toward: DOWN, stub: 5 },
        Label { end: End::Button(7), at: (580, 11), toward: DOWN, stub: 8 },
        Label { end: End::Button(0), at: (820, 200), toward: LEFT, stub: 3 },
        Label { end: End::Stick, at: (60, 200), toward: RIGHT, stub: 4 },
    ];

    /// An invented game's picture: a slab with round buttons.
    fn guide() -> Guide {
        let parts = Parts::new(Places {
            axis: 880.0,
            sticks: [(300.0, 200.0, 30.0), (520.0, 280.0, 30.0)],
            dpad: (380.0, 280.0, 26.0, 12.0),
            face: ([(580.0, 160.0), (540.0, 200.0), (620.0, 200.0), (580.0, 240.0)], 18.0),
            back: (380.0, 160.0, 10.0),
            home: (440.0, 200.0, 12.0),
            shoulders: [(330.0, 100.0), (300.0, 100.0)],
            shoulder: (250.0, 360.0),
            boxes: vec![],
        });
        let mut plain = Image::rgba(SIZE.0, SIZE.1);
        let mut shoulders = Image::grey(SIZE.0, SIZE.1);
        for (x, y) in (100..400).flat_map(|y| (200..680).map(move |x| (x, y))) {
            let shoulder = y < 116 && parts.shoulders.iter().any(|s| (s.0..=s.1).contains(&(x as f64)));
            let off = |&(_, (px, py, r)): &(&str, (f64, f64, f64))| (x as f64 - px).hypot(y as f64 - py) - r;
            let near = parts.points.iter().filter(|p| p.1.2 > 0.0).map(off).fold(f64::MAX, f64::min);
            let grey = match near {
                _ if shoulder => 60,
                n if n < -2.0 => 65,
                n if n < 0.0 => 0,
                _ => 110,
            };
            plain.px_mut(x, y).copy_from_slice(&[grey, grey, grey, 255]);
            shoulders.px_mut(x, y)[0] = if shoulder { 255 } else { 0 };
        }
        Guide {
            file: 0,
            game: plain.clone(),
            background: Image::rgba(SIZE.0, SIZE.1),
            own: Controller::of_game(plain, &shoulders, parts, &LOOK),
            area: (56, 8, 823, 471),
            walls: Vec::new(),
            labels: LABELS.to_vec(),
            look: LOOK,
            place: ((440.0, 250.0), 0.55),
        }
    }

    /// The picture with every layer whose controls are on these inputs, as the game side lays them.
    fn shown(guide: &Guide, layers: &[Layer], on: &[(u32, u32)]) -> Image {
        let mut im = guide.game.clone();
        for l in layers.iter().filter(|l| l.when.iter().all(|w| on.contains(w))) {
            for ((bx, by), bytes) in &l.blocks {
                for (k, px) in astc::decode_block(bytes, 4, 4, true).into_iter().enumerate() {
                    im.px_mut(bx * 4 + k % 4, by * 4 + k / 4).copy_from_slice(&px);
                }
            }
        }
        im
    }

    fn lit(im: &Image, (x, y): (i64, i64)) -> bool {
        let p = im.px(x as usize, y as usize);
        p[3] == 255 && (0..3).all(|k| p[k].abs_diff(LOOK.lit[k]) < 12)
    }

    /// Whether lit pixels lead from a label to the control `pad`.
    fn leads(im: &Image, label: &Label, controller: &Controller, pad: &str) -> bool {
        let control = &controller.controls.iter().find(|c| c.0 == pad).unwrap().1;
        let (mut seen, mut todo) = (vec![false; im.width * im.height], vec![label.at]);
        while let Some((x, y)) = todo.pop() {
            let i = y as usize * im.width + x as usize;
            if std::mem::replace(&mut seen[i], true) || !lit(im, (x, y)) {
                continue;
            }
            if control.data[i] == 255 {
                return true;
            }
            // (over the control's black line: a line ends just inside it)
            todo.extend((-3..=3).flat_map(|d| [(x + d, y), (x, y + d)]));
        }
        false
    }

    fn controller(guide: &Guide, face: &str) -> Controller {
        Controller::of_face(face, guide).unwrap().unwrap_or_else(|| guide.own.clone())
    }

    #[test]
    fn each_label_s_line_goes_to_the_control_it_is_on_and_that_one_is_lit() {
        let guide = guide();
        for face in ["switch", "xbox", "ps5", "steamdeck"] {
            let layers = guide.layers(face).unwrap().unwrap();
            let its = controller(&guide, face);
            let none = shown(&guide, &layers, &[]);
            assert!(leads(&none, &LABELS[3], &its, "lstick"), "{face}: the stick's line is always there");
            for pad in &PADS[..PADDLE] {
                let on = (0, faces::pad(pad) as u32);
                let im = shown(&guide, &layers, &[on]);
                assert!(leads(&im, &LABELS[2], &its, pad), "{face}: no line to {pad}");
                assert!(!lit(&im, LABELS[0].at), "{face}: a line from a label on nothing");
                // (what is lit of any other control is under the line or shared: a trigger and its bumper)
                for (other, control) in its.controls.iter().filter(|c| c.0 != *pad && c.0 != "lstick") {
                    let mine = &its.controls.iter().find(|c| c.0 == *pad).unwrap().1;
                    let of = control.data.iter().enumerate().filter(|(i, v)| **v == 255 && mine.data[*i] == 0);
                    let at: Vec<_> = of.map(|(i, _)| ((i % im.width) as i64, (i / im.width) as i64)).collect();
                    let on = at.iter().filter(|p| lit(&im, **p)).count();
                    assert!(on * 2 <= at.len(), "{face}: {other} is lit for {pad}");
                }
            }
        }
    }

    #[test]
    fn labels_are_shown_together_and_a_paddle_has_no_line() {
        let guide = guide();
        let layers = guide.layers("xbox").unwrap().unwrap();
        let its = controller(&guide, "xbox");
        let pad = |p: &str| faces::pad(p) as u32;
        // (crossed over: their lines share blocks)
        for on in [["rshoulder", "lshoulder", "up"], ["west", "back", "ltrigger"], ["south", "south", "south"]] {
            let when = [(6, pad(on[0])), (7, pad(on[1])), (0, pad(on[2]))];
            let im = shown(&guide, &layers, &when);
            for (label, on) in LABELS.iter().zip(on) {
                assert!(leads(&im, label, &its, on), "{on}");
            }
        }
        let im = shown(&guide, &layers, &[(6, pad("lpaddle1"))]);
        assert_eq!(im, shown(&guide, &layers, &[]), "the controller, with nothing lit for it");
        assert!(guide.layers("keyboard").unwrap().is_none(), "the game's picture");
    }

    #[test]
    fn nothing_changes_outside_the_area() {
        let guide = guide();
        let (x0, y0, x1, y1) = guide.area;
        for l in guide.layers("steamdeck").unwrap().unwrap() {
            for ((bx, by), _) in l.blocks {
                assert!((x0 / 4..=x1 / 4).contains(&(bx as i64)) && (y0 / 4..=y1 / 4).contains(&(by as i64)));
            }
        }
    }
}
