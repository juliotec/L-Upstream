//! The game's pictures (`Tex/`), each its first level as a PNG.

use content::assets::material_read::GROUNDS;
use content::textures::{Brti, Kind as Shape};

use super::Renderer;
use super::kind::{Game, Kind, Row, To, file};

/// The pictures.
pub(crate) struct Textures;

const FOLDER: (&str, &str) = ("game/textures", ".png");
/// How a picture is written, by a pick and by a mod's own run: another number makes them again (2: with the mark).
pub(super) const WRITER: u32 = 2;

impl Kind for Textures {
    fn name(&self) -> &'static str {
        "texture"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[FOLDER]
    }

    fn writer(&self) -> u32 {
        WRITER
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let files = game.reader.under("Tex");
        // (the grounds are drawn a layer at a time, so each layer is an entry too: a picture to lay on a mesh)
        let grounds = file_of(GROUNDS).0;
        let layers = match files.contains(&grounds) {
            true => game.reader.read(&grounds).ok().and_then(|b| picture(&b).ok()).map_or(0, |t| t.layers),
            false => 0,
        };
        let layers = (0..layers).map(|n| {
            let name = ground(n);
            let how = format!("the ground of the materials drawn with layer {n} of {GROUNDS}");
            let files = vec![file(FOLDER.0, &name, FOLDER.1)];
            Row { name, from: grounds.clone(), how, files, ..Row::default() }
        });
        let layers: Vec<Row> = layers.collect();
        let named = files.into_iter().filter_map(|from| {
            let name = from.strip_prefix("Tex/")?.strip_suffix(".bntx.zs")?.to_owned();
            let how = format!("in a model, an image whose uri is \"game:{name}\"");
            let files = vec![file(FOLDER.0, &name, FOLDER.1)];
            Some(Row { name, from, how, files, ..Row::default() })
        });
        Ok(named.chain(layers).collect())
    }

    fn size(&self, game: &mut Game<'_>, row: &Row) -> Result<u64, String> {
        let b = game.reader.read(&row.from).map_err(|e| format!("not read: {e}"))?;
        let t = picture(&b)?;
        // (a PNG of a picture takes about half of its plain pixels)
        let layers = if file_of(&row.name).1.is_some() { 1 } else { t.layers };
        let step = step(&t, layers);
        Ok(u64::from(t.width.div_ceil(step)) * u64::from(t.height.div_ceil(step)) * u64::from(layers) * 2)
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), String> {
        let b = game.reader.read(&row.from).map_err(|e| format!("not read: {e}"))?;
        let dec = game.decoder.as_ref().ok_or("no renderer found beside the game: --renderer FILE names it")?;
        to.put(&row.files[0], &png(&b, file_of(&row.name).1, dec)?)
    }
}

/// The most pixels one PNG has: a stack with more is written at half its size, a quarter...
const PIXELS_MAX: u64 = 32 << 20;
/// nn::gfx's BC6H, and its signed form.
const BRIGHT: u32 = 0x1F;
const SIGNED: u32 = 5;
/// nn::gfx's R8G8B8A8.
const PLAIN: u32 = 0x0B01;

/// A texture file's picture: its plain one, else its first.
fn picture(b: &[u8]) -> Result<Brti, String> {
    let mut all = content::textures::brtis(b, b.len() as u64).unwrap_or_default();
    let at = all.iter().position(|t| t.kind == Shape::Plain2d).unwrap_or(0);
    if at >= all.len() {
        return Err("no picture in it".to_owned());
    }
    match all.swap_remove(at) {
        t if matches!(t.kind, Shape::ThreeD | Shape::Other) => Err(format!("a {} picture, not read", t.kind.name())),
        t => Ok(t),
    }
}

/// The name of a layer of the grounds' picture, on its own.
pub(super) fn ground(layer: u32) -> String {
    format!("{GROUNDS}.{layer}")
}

/// The file of the game a picture of the catalog is in, and which layer of it that is (`None`: all of it).
pub(super) fn file_of(name: &str) -> (String, Option<u32>) {
    let layer = name.strip_prefix(GROUNDS).and_then(|n| n.strip_prefix('.')?.parse().ok());
    (format!("Tex/{}.bntx.zs", if layer.is_some() { GROUNDS } else { name }), layer)
}

/// How much smaller each side of `t`'s layers is written, for `layers` of them to be one PNG.
fn step(t: &Brti, layers: u32) -> u32 {
    let fits = |s: &u32| {
        let across = u64::from(t.width.div_ceil(*s));
        across * u64::from(t.height.div_ceil(*s)) * u64::from(layers) <= PIXELS_MAX
    };
    (0..16).map(|k| 1 << k).find(fits).unwrap_or(1 << 16)
}

/// A texture file's picture as a PNG: an array's layers and a sky's six faces one under the other, a bright-light one
/// with its light brought between black and white (`v / (1 + v)`). With `only`, that layer alone.
pub(super) fn png(b: &[u8], only: Option<u32>, dec: &Renderer) -> Result<Vec<u8>, String> {
    let t = picture(b)?;
    let layers = only.map_or(0..t.layers, |n| n..n.saturating_add(1));
    let count = layers.len() as u32;
    let step = step(&t, count);
    let (across, down) = (t.width.div_ceil(step), t.height.div_ceil(step));
    let mut all = Vec::new();
    for i in layers {
        let data = t.layer(b, i).ok_or("cut short")?;
        let rgba = layer(&t, data, dec).ok_or_else(|| format!("format {:#x} not decoded", t.format))?;
        for row in rgba.chunks_exact(t.width as usize * 4).step_by(step as usize) {
            all.extend(row.as_chunks::<4>().0.iter().step_by(step as usize).flatten());
        }
    }
    let mark = Some((crate::gamedata::ASSET, "a picture of your own game: never ship it"));
    down.checked_mul(count)
        .and_then(|down| content::assets::png::encode_rgba_with(across, down, &all, mark))
        .ok_or_else(|| "no picture in it".to_owned())
}

/// One layer as RGBA8.
fn layer(t: &Brti, data: &[u8], dec: &Renderer) -> Option<Vec<u8>> {
    if t.format >> 8 != BRIGHT {
        return dec.decode(t.format, t.width, t.height, t.gobs, data);
    }
    // (its blocks put in rows by the game's decoder, which takes each for four pixels of a plain picture)
    let blocks = dec.decode(PLAIN, t.width.div_ceil(4) * 4, t.height.div_ceil(4), t.gobs, data)?;
    Some(bright(&blocks, t.width as usize, t.height as usize, t.format & 0xFF == SIGNED))
}

/// A bright-light picture's `blocks`, in rows, as RGBA8.
fn bright(blocks: &[u8], width: usize, height: usize, signed: bool) -> Vec<u8> {
    let mut out = vec![255; width * height * 4];
    for (n, block) in blocks.as_chunks::<16>().0.iter().enumerate() {
        let (left, top) = (n % width.div_ceil(4) * 4, n / width.div_ceil(4) * 4);
        for (i, px) in content::textures::bright::block(block, signed).iter().enumerate() {
            let (x, y) = (left + i % 4, top + i / 4);
            if x < width && y < height {
                let to = (y * width + x) * 4;
                for (c, v) in px.iter().enumerate() {
                    let v = v.max(0.0);
                    out[to + c] = ((v / (1.0 + v)).powf(1.0 / 2.2) * 255.0).round() as u8;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(kind: Shape, layers: u32, width: u32, height: u32) -> Brti {
        let (format, levels, data, gobs) = (PLAIN, 1, 0, 0);
        Brti { name: "Made".into(), format, width, height, levels, kind, layers, data, size: 12, gobs }
    }

    #[test]
    fn a_stack_s_layers_are_as_large_as_each_other_or_refused() {
        let t = made(Shape::Array, 3, 1, 1);
        let b: Vec<u8> = (0..12).collect();
        assert_eq!(t.layer(&b, 2), Some(&b[8..12]));
        assert_eq!(t.layer(&b, 3), None);
        assert_eq!(t.layer(&b[..11], 0), None, "cut short");
        assert_eq!(made(Shape::Array, 5, 1, 1).layer(&b, 0), None);
    }

    #[test]
    fn a_stack_too_large_for_one_picture_is_made_smaller() {
        let whole = |t: Brti| step(&t, t.layers);
        assert_eq!(whole(made(Shape::Plain2d, 1, 4096, 4096)), 1);
        assert_eq!(whole(made(Shape::Array, 68, 8192, 8192)), 16);
        assert_eq!(whole(made(Shape::Cube, 6, 512, 512)), 1);
        assert_eq!(step(&made(Shape::Array, 90, 2048, 2048), 1), 1, "one layer of it is written as it is");
    }

    #[test]
    fn a_layer_of_the_grounds_is_found_in_their_file() {
        assert_eq!(file_of(&ground(29)), ("Tex/MaterialAlb.bntx.zs".to_owned(), Some(29)));
        for whole in ["MaterialAlb", "MaterialAlb.x", "Fake_Alb.01"] {
            assert_eq!(file_of(whole), (format!("Tex/{whole}.bntx.zs"), None));
        }
    }

    #[test]
    fn a_bright_picture_whose_side_is_no_multiple_of_four_is_whole() {
        // (red at its most, by content's own test)
        let block = (3u128 | (0x3FF << 5) | (0x3FF << 35)).to_le_bytes();
        let px = bright(&[block, block, block, block].concat(), 5, 6, false);
        assert_eq!(px.len(), 5 * 6 * 4);
        assert!(px.chunks(4).all(|p| p == [255, 0, 0, 255]));
    }
}
