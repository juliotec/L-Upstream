//! A texture's part recoloured on the player's PC (`gfx.recolour`): which pixels are the part (a hue band, a chroma ramp
//! and a lightness window, each pixel a weight 0 to 1) and where each one moves, so the part's mean colour lands on the
//! picked one, its shading kept as brightness and two shades that differed in the game still differing. Steel and other
//! near-grey parts take the pixels of *little* chroma instead ([`Look::Metal`]), which a hue band cannot pick.
//!
//! Ported from ootrr's `randomizer/game/src/tex/shift.rs` (`Tint`) and the looks of its
//! `randomizer/cosmetics/src/colors.rs` (GPL-3.0-or-later, as Longshot), which recolour the same textures when a seed is
//! built; here the game's own texture is recoloured while the game runs, from the texture the game is served, decoded
//! by the renderer's decoder (`api::textures`). Values are the texture's as stored (sRGB for a colour texture).

/// sqrt(3).
const ROOT3: f32 = 1.732_050_8;
/// Rec. 709's luma weights, on linear values.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// Below this OKLab chroma (the part's colourful core's) a part counts as grey: it has no hue of its own to turn, so it
/// is painted the target outright. Above [`REL_FULL`] its own hues are kept.
const REL_FLOOR: f32 = 0.02;
const REL_FULL: f32 = 0.05;
/// OKLab chroma, at most.
const CHROMA_CAP: f32 = 0.37;
const CHROMA_BINS: usize = 370;
/// The part's chroma is that of its most colourful pixels: this share of them is under it.
const TOP_SHARE: f64 = 0.97;
/// Pixels at least this share of the part's chroma form its colourful core.
const CORE: f32 = 0.8;
/// How far past a lightness bound a pixel fades out of the part.
const LIGHT_EDGE: f32 = 0.06;

fn curve(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn uncurve(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The steps of [`srgb`]'s table over linear 0 to 1 (fine enough that a byte's round trip stays exact).
const TO_SRGB_STEPS: usize = 1 << 16;

/// sRGB bytes to linear, and linear back to bytes, by tables: a texture's pixels each pass through them several times.
struct Tables {
    lin: [f32; 256],
    srgb: Vec<u8>,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
fn tables() -> &'static Tables {
    static T: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    T.get_or_init(|| Tables {
        lin: std::array::from_fn(|v| uncurve(v as f32 / 255.0)),
        srgb: (0..=TO_SRGB_STEPS).map(|i| (curve(i as f32 / TO_SRGB_STEPS as f32) * 255.0).round() as u8).collect(),
    })
}

/// sRGB bytes to linear.
#[must_use]
pub fn lin(c: [u8; 3]) -> [f32; 3] {
    let t = &tables().lin;
    c.map(|v| t[usize::from(v)])
}

/// Linear to sRGB bytes.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
pub fn srgb(l: [f32; 3]) -> [u8; 3] {
    let t = &tables().srgb;
    l.map(|v| t[(v.clamp(0.0, 1.0) * TO_SRGB_STEPS as f32 + 0.5) as usize])
}

/// Luma of linear values.
#[must_use]
pub fn luma(l: [f32; 3]) -> f32 {
    LUMA[0] * l[0] + LUMA[1] * l[1] + LUMA[2] * l[2]
}

/// A colour's hue in degrees (0 red, 120 green, 240 blue) and its chroma, on the bytes as they are (0 to 255).
#[must_use]
pub fn hue(c: [f32; 3]) -> (f32, f32) {
    let a = c[0] - (c[1] + c[2]) / 2.0;
    let b = ROOT3 / 2.0 * (c[1] - c[2]);
    (b.atan2(a).to_degrees().rem_euclid(360.0), a.hypot(b))
}

/// The cube root of a light (0 for none or less): a guess from the float's bits, then two of Halley's steps, to a few
/// of an f32's last bits. Each pixel takes several, and the C library's is most of a recolour's time.
fn cbrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let step = |y: f32| {
        let cube = y * y * y;
        y * (cube + 2.0 * x) / (2.0 * cube + x)
    };
    step(step(f32::from_bits(x.to_bits() / 3 + 0x2A51_4067)))
}

/// Linear RGB to OKLab: lightness, then the green-red and blue-yellow axes.
#[must_use]
pub fn oklab(c: [f32; 3]) -> [f32; 3] {
    let l = cbrt(0.412_221_47 * c[0] + 0.536_332_55 * c[1] + 0.051_445_995 * c[2]);
    let m = cbrt(0.211_903_5 * c[0] + 0.680_699_5 * c[1] + 0.107_396_96 * c[2]);
    let s = cbrt(0.088_302_46 * c[0] + 0.281_718_85 * c[1] + 0.629_978_7 * c[2]);
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab back to linear RGB (not clamped).
#[must_use]
pub fn from_oklab(c: [f32; 3]) -> [f32; 3] {
    let l = (c[0] + 0.396_337_78 * c[1] + 0.215_803_76 * c[2]).powi(3);
    let m = (c[0] - 0.105_561_346 * c[1] - 0.063_854_17 * c[2]).powi(3);
    let s = (c[0] - 0.089_484_18 * c[1] - 1.291_485_5 * c[2]).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// How a part's pixels are picked, ootrr's looks: the chroma ramp each takes (on the bytes' chroma, 0 to 255).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Look {
    /// The hue band and the default ramp (chroma 10 to 40).
    #[default]
    Plain,
    /// A soft ramp (3 to 12): dull cloth keeps its weave.
    Cloth,
    /// Every pixel, greys too.
    Whole,
    /// The near-grey pixels only (full under chroma 14, none from 30), painted flat: steel blades, silver trim.
    Metal,
    /// All but the greyest pixels in one flat colour, the part's own hues dropped (a mirror's pastel rainbow).
    Sheen,
    /// Only strongly coloured pixels (55 to 80): the gold of a hilt, not the pale wrap beside it.
    Vivid,
}

impl Look {
    /// Its name, as `gfx.recolour` takes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Look::Plain => "plain",
            Look::Cloth => "cloth",
            Look::Whole => "whole",
            Look::Metal => "metal",
            Look::Sheen => "sheen",
            Look::Vivid => "vivid",
        }
    }

    /// The look named so.
    #[must_use]
    pub fn by_name(s: &str) -> Option<Look> {
        [Look::Plain, Look::Cloth, Look::Whole, Look::Metal, Look::Sheen, Look::Vivid]
            .into_iter()
            .find(|l| l.name() == s)
    }
}

/// What a mod asks: the colour, and which pixels are the part. Its numbers are kept as given (it is a key: the same
/// spec is the same image). The default: black, every hue, the plain look, every lightness,
/// full strength.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    /// The picked colour, sRGB.
    pub to: [u8; 3],
    /// A hue band: its middle in degrees and its half-width (1 to 180); `None` takes every hue.
    pub band: Option<(f32, f32)>,
    /// How the pixels are picked.
    pub look: Look,
    /// The OKLab lightness window, 0 to 1 (`(0, 1)`: every pixel).
    pub light: (f32, f32),
    /// How far the pixels move to the colour: 1 all the way, 0 not at all.
    pub strength: f32,
}

impl Default for Spec {
    fn default() -> Self {
        Spec { to: [0; 3], band: None, look: Look::Plain, light: (0.0, 1.0), strength: 1.0 }
    }
}

/// A number as a key: -0 is 0 and every NaN one NaN, so equal specs hash alike and a spec equals itself.
fn key(x: f32) -> u32 {
    if x == 0.0 {
        0
    } else if x.is_nan() {
        f32::NAN.to_bits()
    } else {
        x.to_bits()
    }
}

/// A spec's numbers as keys: its colour, band, look, lightness window and strength.
type Keys = ([u8; 3], Option<(u32, u32)>, Look, (u32, u32), u32);

impl Spec {
    /// Its numbers as keys ([`key`]): what equality and the hash both go by.
    fn keys(&self) -> Keys {
        let light = (key(self.light.0), key(self.light.1));
        (self.to, self.band.map(|(a, b)| (key(a), key(b))), self.look, light, key(self.strength))
    }
}

impl PartialEq for Spec {
    fn eq(&self, other: &Self) -> bool {
        self.keys() == other.keys()
    }
}

impl Eq for Spec {}

impl std::hash::Hash for Spec {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.keys().hash(h);
    }
}

impl Spec {
    /// The tint it makes, not fitted yet.
    #[must_use]
    pub fn tint(&self) -> Tint {
        let t = match self.band {
            Some((mid, span)) => Tint::new(self.to).band(mid, span),
            None => Tint::new(self.to),
        };
        let t = match self.look {
            Look::Plain => t,
            Look::Cloth => t.chroma(3.0, 12.0),
            Look::Whole => t.chroma(-1.0, 0.0),
            Look::Metal => t.grey(14.0, 30.0),
            Look::Sheen => t.chroma(3.5, 5.0).flat(),
            Look::Vivid => t.chroma(55.0, 80.0),
        };
        Tint { strength: self.strength, ..t.light(self.light.0, self.light.1) }
    }

    /// The RGBA8 pixels (as stored) recoloured in place, their alpha kept: false when no pixel is the part (nothing
    /// changed).
    pub fn apply(&self, rgba: &mut [u8]) -> bool {
        apply(std::slice::from_ref(self), rgba).is_empty()
    }
}

/// The RGBA8 pixels (as stored) recoloured in place by several parts, their alpha kept. Each part is picked and fitted
/// on the pixels as given, whatever the parts before it did, then they are applied in order: where two pick the same
/// pixel, the later one goes over the earlier. The places of the parts no pixel is (they change nothing).
pub fn apply(parts: &[Spec], rgba: &mut [u8]) -> Vec<usize> {
    Fitted::default().apply(parts, rgba)
}

/// The parts last fitted to a texture, for its next colour: a fit is of the texture's pixels and which of them the part
/// is, whatever colour they go to and how far. One is for one texture's own pixels.
#[derive(Debug, Clone, Default)]
pub struct Fitted(Vec<(Spec, Option<Tint>)>);

impl Fitted {
    /// [`apply`], the parts fitted only when they are not those fitted last.
    pub fn apply(&mut self, parts: &[Spec], rgba: &mut [u8]) -> Vec<usize> {
        let picks = |p: &Spec| Spec { to: [0; 3], strength: 1.0, ..*p };
        if self.0.len() != parts.len() || self.0.iter().zip(parts).any(|((was, _), p)| *was != picks(p)) {
            self.0 = parts.iter().map(|p| (picks(p), p.tint().fit(rgba))).collect();
        }
        let (mut tints, mut none) = (Vec::with_capacity(parts.len()), Vec::new());
        for (i, (p, (_, fit))) in parts.iter().zip(&self.0).enumerate() {
            match fit {
                Some(t) => tints.push(Tint { to: p.to, strength: p.strength, ..*t }.mover()),
                None => none.push(i),
            }
        }
        recolour(&tints, rgba);
        none
    }
}

/// The pixels moved by the tints, in order.
fn recolour(tints: &[Mover], rgba: &mut [u8]) {
    if tints.is_empty() {
        return;
    }
    std::thread::scope(|s| {
        for part in rgba.chunks_mut(part_bytes(rgba.len())) {
            s.spawn(move || {
                for p in part.as_chunks_mut::<4>().0 {
                    let c = [p[0], p[1], p[2]];
                    let was = lin(c);
                    let now = tints.iter().fold(was, |at, t| t.over(c, at));
                    if now != was {
                        p[..3].copy_from_slice(&srgb(now));
                    }
                }
            });
        }
    });
}

/// The pixels a thread takes at once, in bytes: the texture in up to 8 parts of at least 16,384 pixels.
fn part_bytes(len: usize) -> usize {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).clamp(1, 8);
    (len.div_ceil(threads).div_ceil(4) * 4).max(4 << 14)
}

/// `f` over the pixels in parts, on threads of their own, the results joined by `join` (in the parts' order).
fn in_parts<R: Send + Default>(rgba: &[u8], f: impl Fn(&[u8]) -> R + Sync, join: impl Fn(R, R) -> R) -> R {
    let f = &f;
    std::thread::scope(|s| {
        let parts: Vec<_> = rgba.chunks(part_bytes(rgba.len())).map(|part| s.spawn(move || f(part))).collect();
        parts.into_iter().map(|h| h.join().unwrap_or_default()).fold(R::default(), join)
    })
}

/// [`Tint::fit`]'s first pass: the part's weighted luma, OKLab a and b, and its chroma's spread.
struct Acc {
    sum: f64,
    wsum: f64,
    a: f64,
    b: f64,
    bins: [f64; CHROMA_BINS],
    sums: [f64; CHROMA_BINS],
}

impl Default for Acc {
    fn default() -> Self {
        Acc { sum: 0.0, wsum: 0.0, a: 0.0, b: 0.0, bins: [0.0; CHROMA_BINS], sums: [0.0; CHROMA_BINS] }
    }
}

impl Acc {
    fn add(mut self, o: Acc) -> Acc {
        self.sum += o.sum;
        self.wsum += o.wsum;
        self.a += o.a;
        self.b += o.b;
        for k in 0..CHROMA_BINS {
            self.bins[k] += o.bins[k];
            self.sums[k] += o.sums[k];
        }
        self
    }
}

/// A part's tint: which pixels (each a weight) and where they move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    /// The target colour, sRGB.
    pub to: [u8; 3],
    /// The hue band's middle, in degrees.
    pub mid: f32,
    /// Its half-width in degrees (180 or more: every hue).
    pub span: f32,
    /// The chroma ramp's start: no weight under it (full under it with `grey`).
    pub floor: f32,
    /// Its end: full weight from it (none from it with `grey`).
    pub full: f32,
    /// The part's mean luma (linear), once fitted.
    pub from: f32,
    /// The OKLab chroma of the part's most colourful pixels, once fitted.
    pub chroma: f32,
    /// The part's mean OKLab hue in radians, once fitted.
    pub angle: f32,
    /// Takes the near-grey pixels (metal, blades) instead of the colourful ones.
    pub grey: bool,
    /// Paints every pixel of the part the flat target scaled by its brightness: its own hues and chroma are not kept.
    pub flat: bool,
    /// The OKLab lightness window a pixel must sit in, with soft edges.
    pub light: (f32, f32),
    /// How much of the way a pixel of the part moves, 0 to 1 (the fit does not count it).
    pub strength: f32,
}

impl Tint {
    /// A tint toward `to`, every hue, the default ramp.
    #[must_use]
    pub fn new(to: [u8; 3]) -> Tint {
        Tint {
            to,
            mid: 0.0,
            span: 360.0,
            floor: 10.0,
            full: 40.0,
            from: 0.0,
            chroma: 0.0,
            angle: 0.0,
            grey: false,
            flat: false,
            light: (0.0, 1.0),
            strength: 1.0,
        }
    }

    /// Only hues within `span` degrees of `mid` (fading out to 1.5 times that).
    #[must_use]
    pub fn band(mut self, mid: f32, span: f32) -> Tint {
        self.mid = mid;
        self.span = span;
        self
    }

    /// The chroma ramp: none under `floor`, full from `full`.
    #[must_use]
    pub fn chroma(mut self, floor: f32, full: f32) -> Tint {
        self.floor = floor;
        self.full = full;
        self
    }

    /// Takes the pixels below `floor` chroma fully and fades them out by `full`: the near-grey metal of a blade or a
    /// trim, which a hue band cannot pick. Flat: the metal takes the target outright.
    #[must_use]
    pub fn grey(mut self, floor: f32, full: f32) -> Tint {
        self.grey = true;
        self.flat = true;
        self.floor = floor;
        self.full = full;
        self
    }

    /// Drops the part's own hues and chroma: every pixel takes the target, shaded.
    #[must_use]
    pub fn flat(mut self) -> Tint {
        self.flat = true;
        self
    }

    /// Keeps the part to pixels of OKLab lightness `lo..hi` (0 black, 1 white).
    #[must_use]
    pub fn light(mut self, lo: f32, hi: f32) -> Tint {
        self.light = (lo, hi);
        self
    }

    fn by_light(&self, c: [u8; 3]) -> f32 {
        let (lo, hi) = self.light;
        if lo <= 0.0 && hi >= 1.0 {
            return 1.0;
        }
        let l = oklab(lin(c))[0];
        let up = if lo <= 0.0 { 1.0 } else { ((l - lo) / LIGHT_EDGE + 0.5).clamp(0.0, 1.0) };
        let down = if hi >= 1.0 { 1.0 } else { ((hi - l) / LIGHT_EDGE + 0.5).clamp(0.0, 1.0) };
        up * down
    }

    /// How much a pixel is the part, 0 to 1.
    #[must_use]
    pub fn weight(&self, c: [u8; 3]) -> f32 {
        let f = c.map(f32::from);
        let (x, y) = (f[0] - (f[1] + f[2]) / 2.0, ROOT3 / 2.0 * (f[1] - f[2]));
        let chroma = (x * x + y * y).sqrt();
        let ramp = ((chroma - self.floor) / (self.full - self.floor)).clamp(0.0, 1.0);
        let by_chroma = if self.grey { 1.0 - ramp } else { ramp };
        if by_chroma <= 0.0 {
            return 0.0;
        }
        let by_light = self.by_light(c);
        if self.span >= 180.0 {
            return by_chroma * by_light;
        }
        let h = y.atan2(x).to_degrees().rem_euclid(360.0);
        let far = ((h - self.mid + 540.0).rem_euclid(360.0) - 180.0).abs();
        let by_hue = ((self.span * 1.5 - far) / (self.span * 0.5)).clamp(0.0, 1.0);
        by_hue * by_chroma * by_light
    }

    /// The tint fitted to a texture's RGBA8 pixels (its part's mean luma, chroma and hue): `None` when no pixel is the
    /// part.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
    pub fn fit(mut self, rgba: &[u8]) -> Option<Tint> {
        let Acc { sum, wsum, a, b, bins, sums } = in_parts(rgba, |part| self.acc(part), Acc::add);
        if wsum <= 0.0 || sum <= 0.0 {
            return None;
        }
        self.from = (sum / wsum) as f32;
        // (the part's chroma is its most colourful pixels', so a part mostly of near-grey weave around some cloth keeps
        // those greys muted after the turn while the cloth takes the target's full colour)
        let mut seen = 0.0;
        let mut at = CHROMA_BINS - 1;
        for (i, w) in bins.iter().enumerate() {
            seen += w;
            if seen >= wsum * TOP_SHARE {
                at = i;
                break;
            }
        }
        self.chroma = if bins[at] > 0.0 {
            (sums[at] / bins[at]) as f32
        } else {
            (at as f32 + 0.5) * CHROMA_CAP / CHROMA_BINS as f32
        };
        self.angle = b.atan2(a) as f32;
        // (lightness matched on the same colourful core, so the cloth takes the target's lightness; a grey part keeps
        // the mean of all its pixels)
        let keep = self.keep();
        if keep > 0.0 {
            let (cl, cw) = in_parts(rgba, |part| self.core(part), |x, y| (x.0 + y.0, x.1 + y.1));
            if cw > 0.0 && cl > 0.0 {
                self.from += keep * ((cl / cw) as f32 - self.from);
            }
        }
        Some(self)
    }

    /// [`Tint::fit`]'s sums over some pixels.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
    fn acc(&self, rgba: &[u8]) -> Acc {
        let mut acc = Acc::default();
        for p in rgba.as_chunks::<4>().0 {
            let c = [p[0], p[1], p[2]];
            let w = f64::from(self.weight(c)) * f64::from(p[3].max(1));
            if w <= 0.0 {
                continue;
            }
            let l = lin(c);
            acc.sum += w * f64::from(luma(l));
            acc.wsum += w;
            let lab = oklab(l);
            acc.a += w * f64::from(lab[1]);
            acc.b += w * f64::from(lab[2]);
            let c = lab[1].hypot(lab[2]);
            let k = ((c / CHROMA_CAP * CHROMA_BINS as f32) as usize).min(CHROMA_BINS - 1);
            acc.bins[k] += w;
            acc.sums[k] += w * f64::from(c);
        }
        acc
    }

    /// The colourful core's luma sum and weight over some pixels (once `chroma` is fitted).
    fn core(&self, rgba: &[u8]) -> (f64, f64) {
        let (mut cl, mut cw) = (0.0f64, 0.0f64);
        for p in rgba.as_chunks::<4>().0 {
            let c = [p[0], p[1], p[2]];
            let w = f64::from(self.weight(c)) * f64::from(p[3].max(1));
            if w <= 0.0 {
                continue;
            }
            let l = lin(c);
            let lab = oklab(l);
            if lab[1].hypot(lab[2]) >= self.chroma * CORE {
                cl += w * f64::from(luma(l));
                cw += w;
            }
        }
        (cl, cw)
    }

    /// How much of the part's own hues and chroma it keeps: none for a grey part, all for a colourful one.
    #[must_use]
    pub fn keep(&self) -> f32 {
        if self.flat {
            return 0.0;
        }
        ((self.chroma - REL_FLOOR) / (REL_FULL - REL_FLOOR)).clamp(0.0, 1.0)
    }

    /// A pixel recoloured (a fitted tint's).
    #[must_use]
    pub fn rgb(&self, c: [u8; 3]) -> [u8; 3] {
        let l = lin(c);
        let to = self.mover().over(c, l);
        if to == l { c } else { srgb(to) }
    }

    /// What moving a pixel needs of the target, worked out once (a fitted tint's).
    fn mover(self) -> Mover {
        let to = lin(self.to);
        let goal = oklab(to);
        let keep = self.keep();
        let turn = if keep > 0.0 {
            let (by, scale) = (goal[2].atan2(goal[1]) - self.angle, goal[1].hypot(goal[2]) / self.chroma);
            [by.cos() * scale, by.sin() * scale]
        } else {
            [0.0; 2]
        };
        Mover { tint: self, to, light: goal[0], keep, turn }
    }
}

/// A fitted tint about to move pixels.
struct Mover {
    tint: Tint,
    /// The target, linear.
    to: [f32; 3],
    /// Its OKLab lightness.
    light: f32,
    /// [`Tint::keep`].
    keep: f32,
    /// The turn from the part's mean hue to the target's, times the target's chroma over the part's: its cosine and sine.
    turn: [f32; 2],
}

impl Mover {
    /// `at` (linear: what the parts before made of the pixel) moved to where this tint takes the texture's own pixel
    /// `c`, as far as `c` is the part.
    fn over(&self, c: [u8; 3], at: [f32; 3]) -> [f32; 3] {
        let w = self.tint.weight(c) * self.tint.strength;
        if w <= 0.0 || self.tint.from <= 0.0 {
            return at;
        }
        let l = lin(c);
        let k = luma(l) / self.tint.from;
        let flat = self.to.map(|v| v * k);
        let to = if self.keep > 0.0 { self.turned(l, flat, k) } else { flat };
        [0, 1, 2].map(|i| at[i] + w * (to[i] - at[i]))
    }

    /// The pixel moved as the whole part moves, keeping its own place in it: its hue turned by the angle from the
    /// part's mean hue to the target's, its chroma scaled by the target's over the part's, its lightness following the
    /// flat tint's (the target at `k` times its light) as far as the pixel is colourful.
    fn turned(&self, l: [f32; 3], flat: [f32; 3], k: f32) -> [f32; 3] {
        let [light, a, b] = oklab(l);
        let own = ((a * a + b * b).sqrt() / self.tint.chroma).clamp(0.0, 1.0);
        // (OKLab's lightness goes by the cube root of the light)
        let light = light + own * (self.light * cbrt(k) - light);
        let [cos, sin] = self.turn;
        let (a, b) = (a * cos - b * sin, a * sin + b * cos);
        let chroma = (a * a + b * b).sqrt();
        let cap = if chroma > CHROMA_CAP { CHROMA_CAP / chroma } else { 1.0 };
        let rel = from_oklab([light, a * cap, b * cap]).map(|v| v.max(0.0));
        [0, 1, 2].map(|i| flat[i] + self.keep * (rel[i] - flat[i]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(c: [u8; 3], n: usize) -> Vec<u8> {
        (0..n).flat_map(|_| [c[0], c[1], c[2], 255]).collect()
    }

    fn put(px: &mut [u8], i: usize, c: [u8; 3]) {
        px[i * 4..i * 4 + 3].copy_from_slice(&c);
    }

    #[test]
    fn equal_specs_hash_alike_signed_zero_and_nan_too() {
        use std::hash::{BuildHasher, RandomState};
        let h = RandomState::new();
        let a = Spec { light: (0.0, 1.0), band: Some((0.0, 20.0)), ..Spec::default() };
        let b = Spec { light: (-0.0, 1.0), band: Some((-0.0, 20.0)), ..Spec::default() };
        assert_eq!(a, b);
        assert_eq!(h.hash_one(a), h.hash_one(b), "-0 and 0: one key");
        let n = Spec { light: (f32::NAN, 1.0), ..Spec::default() };
        let m = Spec { light: (-f32::NAN, 1.0), ..Spec::default() };
        assert_eq!(n, n, "a spec equals itself (Eq), NaN or not");
        assert_eq!((n == m), (h.hash_one(n) == h.hash_one(m)), "equal exactly when the hashes are");
        assert_ne!(a, Spec { light: (0.1, 1.0), ..a });
    }

    #[test]
    fn a_fitted_tint_moves_the_mean_colour_onto_the_target() {
        for to in [[255, 0, 0], [12, 200, 90], [250, 250, 250], [5, 5, 5], [128, 64, 200]] {
            let t = Tint::new(to).chroma(3.0, 12.0).fit(&flat([64, 82, 42], 4)).unwrap();
            let got = t.rgb([64, 82, 42]);
            for i in 0..3 {
                assert!((i32::from(got[i]) - i32::from(to[i])).abs() <= 2, "{to:?} {got:?}");
            }
        }
    }

    #[test]
    fn shading_is_kept_as_brightness() {
        let mut img = flat([60, 90, 40], 2);
        put(&mut img, 1, [30, 45, 20]);
        let t = Tint::new([200, 40, 40]).chroma(3.0, 12.0).fit(&img).unwrap();
        let (a, b) = (t.rgb([60, 90, 40]), t.rgb([30, 45, 20]));
        assert!(luma(lin(a)) > luma(lin(b)) * 3.0, "{a:?} {b:?}");
        assert!(a[0] > a[1] && b[0] > b[1]);
    }

    #[test]
    fn greys_and_colours_outside_the_band_are_left() {
        let t = Tint::new([255, 0, 255]).band(90.0, 40.0).fit(&flat([64, 82, 42], 2)).unwrap();
        assert_eq!(t.rgb([120, 120, 120]), [120, 120, 120]);
        assert_eq!(t.rgb([170, 60, 40]), [170, 60, 40]);
        assert_ne!(t.rgb([64, 82, 42]), [64, 82, 42]);
    }

    #[test]
    fn a_grey_tint_takes_the_light_metal_and_leaves_colour_and_dark_grip() {
        let (steel, grip, wood) = ([200, 202, 205], [40, 40, 42], [120, 80, 40]);
        let mut img = flat(steel, 3);
        put(&mut img, 1, grip);
        put(&mut img, 2, wood);
        let t = Tint::new([220, 40, 40]).grey(6.0, 18.0).light(0.5, 1.0).fit(&img).unwrap();
        assert_eq!((t.weight(steel), t.weight(grip), t.weight(wood)), (1.0, 0.0, 0.0));
        assert_eq!(t.rgb(grip), grip);
        assert_eq!(t.rgb(wood), wood);
        let got = t.rgb(steel);
        assert!(got[0] > 180 && got[1] < 70 && got[2] < 70, "{got:?}");
    }

    #[test]
    fn the_metal_look_turns_a_blade_and_leaves_a_violet_guard_and_gold() {
        // (the Master Sword's one texture: pale steel, the violet guard, the gold)
        let (steel, violet, gold) = ([196, 200, 206], [90, 60, 160], [200, 160, 60]);
        let mut img = flat(steel, 4);
        put(&mut img, 1, violet);
        put(&mut img, 2, gold);
        let spec = Spec { to: [220, 30, 30], look: Look::Metal, light: (0.55, 1.0), ..Spec::default() };
        assert_eq!(Spec::default().light, (0.0, 1.0), "the default takes every lightness");
        assert!(spec.apply(&mut img));
        assert_eq!(&img[4..7], &violet, "the guard keeps its violet");
        assert_eq!(&img[8..11], &gold, "the gold is kept");
        assert!(img[0] > 170 && img[1] < 80 && img[2] < 80, "the steel is red: {:?}", &img[..3]);
        assert_eq!(img[3], 255, "alpha kept");
    }

    #[test]
    fn parts_are_picked_from_the_texture_as_it_was_and_applied_in_order() {
        let (steel, violet, gold) = ([196, 200, 206], [90, 60, 160], [200, 160, 60]);
        let mut img = flat(steel, 4);
        put(&mut img, 1, violet);
        put(&mut img, 2, gold);
        // (the blade made violet: the second part, violet's, must not take it)
        let blade = Spec { to: violet, look: Look::Metal, light: (0.55, 1.0), ..Spec::default() };
        let guard = Spec { to: [30, 200, 60], band: Some((258.0, 30.0)), ..Spec::default() };
        let missing = Spec { to: [0; 3], band: Some((120.0, 10.0)), ..Spec::default() };
        assert_eq!(apply(&[blade, missing, guard], &mut img), [1], "the part that is not there, said");
        assert!(img[2] > img[1], "the blade is violet, not the guard's green: {:?}", &img[..3]);
        assert!(img[5] > img[4] && img[5] > img[6], "the guard is green: {:?}", &img[4..7]);
        assert_eq!(&img[8..11], &gold, "the gold is kept");
        // (two parts of the same pixels: the later goes over)
        let (red, blue) = ([220, 20, 20], [20, 20, 220]);
        let whole = |to| Spec { to, look: Look::Whole, ..Spec::default() };
        let mut a = flat(steel, 2);
        let mut b = a.clone();
        assert!(apply(&[whole(red), whole(blue)], &mut a).is_empty());
        assert!(whole(blue).apply(&mut b));
        assert_eq!(a, b);
    }

    #[test]
    fn a_kept_fit_gives_each_colour_what_a_fit_of_its_own_does() {
        let img: Vec<u8> = (0..64u8).flat_map(|i| [60 + i, 90, 40 + i * 2, 255]).collect();
        let band = Some((100.0, 60.0));
        let cloth = |to, strength| Spec { to, band, look: Look::Cloth, strength, ..Spec::default() };
        let whole = |to| Spec { to, look: Look::Whole, ..Spec::default() };
        let missing = Spec { look: Look::Vivid, light: (0.98, 1.0), ..Spec::default() };
        let mut kept = Fitted::default();
        // (new colours, another strength, then other parts)
        for parts in [
            vec![cloth([200, 30, 30], 1.0), missing],
            vec![cloth([30, 30, 200], 1.0), missing],
            vec![cloth([30, 30, 200], 0.5), missing],
            vec![whole([30, 200, 30])],
        ] {
            let (mut a, mut b) = (img.clone(), img.clone());
            assert_eq!(kept.apply(&parts, &mut a), apply(&parts, &mut b), "the parts that are not there");
            assert_eq!(a, b, "{parts:?}");
            assert_ne!(a, img);
        }
    }

    #[test]
    fn a_strength_moves_a_part_that_far() {
        let steel = [196, 200, 206];
        let red_at = |strength: f32| {
            let mut img = flat(steel, 2);
            assert!(Spec { to: [220, 30, 30], look: Look::Whole, strength, ..Spec::default() }.apply(&mut img));
            [img[0], img[1], img[2]]
        };
        assert_eq!(red_at(0.0), steel, "none: as it was");
        let (half, full) = (red_at(0.5), red_at(1.0));
        let mid = (lin(steel)[1] + lin(full)[1]) / 2.0;
        assert!((lin(half)[1] - mid).abs() < 0.01, "half way: {half:?} {full:?}");
        assert_ne!(Spec::default(), Spec { strength: 0.5, ..Spec::default() }, "another image");
    }

    #[test]
    fn the_cube_root_is_the_library_s() {
        for i in 1..=20_000u32 {
            let x = (i as f32 / 2_000.0).powi(3);
            assert!((cbrt(x) / x.cbrt() - 1.0).abs() < 1e-6, "{x}: {} {}", cbrt(x), x.cbrt());
        }
        assert_eq!((cbrt(0.0), cbrt(-1.0)), (0.0, 0.0));
    }

    #[test]
    fn oklab_round_trips() {
        for c in [[0u8, 0, 0], [255, 255, 255], [200, 30, 40], [12, 200, 90], [70, 60, 220]] {
            let back = srgb(from_oklab(oklab(lin(c))));
            for i in 0..3 {
                assert!((i32::from(back[i]) - i32::from(c[i])).abs() <= 1, "{c:?} {back:?}");
            }
        }
    }

    #[test]
    fn shades_that_differed_keep_their_difference_around_the_new_colour() {
        let (red, orange) = ([170, 30, 40], [190, 80, 30]);
        let mut img = flat(red, 2);
        put(&mut img, 1, orange);
        let t = Tint::new([40, 70, 220]).fit(&img).unwrap();
        let (a, b) = (t.rgb(red), t.rgb(orange));
        let hue_of = |c: [u8; 3]| {
            let p = oklab(lin(c));
            p[2].atan2(p[1]).to_degrees()
        };
        let was = hue_of(orange) - hue_of(red);
        let now = hue_of(b) - hue_of(a);
        assert!((now - was).abs() < 6.0, "hue gap was {was}, now {now}: {a:?} {b:?}");
        assert_ne!(a, b);
    }

    #[test]
    fn a_grey_part_takes_the_target_outright() {
        let t = Tint::new([30, 200, 60]).chroma(-1.0, 0.0).fit(&flat([128, 126, 130], 2)).unwrap();
        assert!(t.chroma < REL_FLOOR);
        let got = t.rgb([128, 126, 130]);
        assert!(got[1] > 150 && got[0] < 90, "{got:?}");
    }

    #[test]
    fn nothing_to_fit_changes_nothing() {
        assert!(Tint::new([1, 2, 3]).fit(&flat([128, 128, 128], 3)).is_none());
        let mut img = flat([128, 128, 128], 3);
        assert!(!Spec { to: [255, 0, 0], ..Spec::default() }.apply(&mut img));
        assert_eq!(img, flat([128, 128, 128], 3));
    }

    #[test]
    fn looks_are_named() {
        for l in [Look::Plain, Look::Cloth, Look::Whole, Look::Metal, Look::Sheen, Look::Vivid] {
            assert_eq!(Look::by_name(l.name()), Some(l));
        }
        assert_eq!(Look::by_name("steel"), None);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    #[test]
    #[ignore = "a timing, not a check: cargo test --release -- --ignored tint::bench"]
    fn a_768_texture_is_recoloured_in() {
        let mut px: Vec<u8> = (0..768u32 * 768)
            .flat_map(|i| {
                let v = (i.wrapping_mul(2_654_435_761) >> 8) as u8;
                [v, v.wrapping_add(3), v.wrapping_add(7), 255]
            })
            .collect();
        let spec = Spec { to: [220, 30, 30], look: Look::Metal, light: (0.55, 1.0), ..Spec::default() };
        let t0 = std::time::Instant::now();
        spec.apply(&mut px);
        eprintln!("768x768 metal: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        let spec = Spec { to: [220, 30, 30], band: Some((100.0, 45.0)), look: Look::Cloth, ..Spec::default() };
        let t0 = std::time::Instant::now();
        spec.apply(&mut px);
        eprintln!("768x768 cloth band: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        let own: Vec<u8> = (0..768u32 * 768)
            .flat_map(|i| {
                let v = (i.wrapping_mul(2_654_435_761) >> 26) as u8;
                [45 + v, 25 + v, 85 + v, 255]
            })
            .collect();
        let mut fitted = Fitted::default();
        for n in 0..4u8 {
            let mut px = own.clone();
            let spec = Spec { to: [220, 30, n * 50], look: Look::Whole, ..Spec::default() };
            let t0 = std::time::Instant::now();
            fitted.apply(&[spec], &mut px);
            eprintln!("768x768 whole, colour {n}: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        }
    }
}
