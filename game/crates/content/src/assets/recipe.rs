//! The output recipes the content stage's plan writes in place of a file's bytes ([`crate::plan`]'s `OutputFile::Copy`
//! with a `from` of `bntx:`, `bwav:` or `zs:`), and what makes each: the writer reads the mod's file, then hands it
//! here. Ported from `host/modapi/content.c`'s `make_bntx`, `make_bwav` and its `zs:` case.
//!
//! - `bntx:<bc7|rgba8>-<srgb|unorm>:<file>`: a model's texture, the mod's PNG (or KTX2) image made a one-texture
//!   BNTX named for the output's file ([`make_bntx`]); the writer stores it as a zstd frame.
//! - `bwav:<loop>:<file>`: a sound made the game's stream ([`super::bwav::from_sound`], after the writer decoded the
//!   mod's Ogg Vorbis or WAV file and read the game's stream's header).
//! - `zs:<file>`: a plain file of the mod's served as a zstd frame.
//! - `collision:<spec, in hex>:<file>`: a map's collision, the mod's `.glb` made a static compound ([`crate::collision`])
//!   by the game's own ([`crate::collision::TEMPLATE`]); the writer stores it as a zstd frame.

use super::{bntx, ktx2, png};

/// The largest side of a model's texture made from an image.
pub const SIDE: u32 = super::SIDE;

/// An output's recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipe<'a> {
    /// A model's texture made a BNTX.
    Bntx {
        /// Encoded BC7, or left RGBA8.
        bc7: bool,
        /// sRGB colour, or unorm data.
        srgb: bool,
        /// The mod's image, its path in the mod's folder.
        file: &'a str,
    },
    /// A sound made the game's stream.
    Bwav {
        /// `"game"`, `"none"` or the sample its loop starts at.
        how: &'a str,
        /// The mod's sound, its path in the mod's folder.
        file: &'a str,
    },
    /// A map's collision.
    Collision {
        /// What the mod says of it (its JSON, in hex: a recipe's parts are parted by colons).
        spec: &'a str,
        /// The mod's model, its path in the mod's folder.
        file: &'a str,
    },
    /// A file of the mod's served as a zstd frame.
    Zs {
        /// Its path in the mod's folder.
        file: &'a str,
    },
}

impl<'a> Recipe<'a> {
    /// The recipe of an output's `from`; `None` for a plain path (a file copied as it is).
    #[must_use]
    pub fn parse(from: &'a str) -> Option<Recipe<'a>> {
        if let Some(rest) = from.strip_prefix("bntx:") {
            let (fmt, file) = rest.split_once(':')?;
            let (enc, space) = fmt.split_once('-')?;
            let bc7 = match enc {
                "bc7" => true,
                "rgba8" => false,
                _ => return None,
            };
            let srgb = match space {
                "srgb" => true,
                "unorm" => false,
                _ => return None,
            };
            return Some(Recipe::Bntx { bc7, srgb, file });
        }
        if let Some(rest) = from.strip_prefix("bwav:") {
            let (how, file) = rest.split_once(':')?;
            return Some(Recipe::Bwav { how, file });
        }
        if let Some(rest) = from.strip_prefix("collision:") {
            let (spec, file) = rest.split_once(':')?;
            return Some(Recipe::Collision { spec, file });
        }
        from.strip_prefix("zs:").map(|file| Recipe::Zs { file })
    }

    /// The mod's file it is made from.
    #[must_use]
    pub fn file(&self) -> &'a str {
        match *self {
            Recipe::Bntx { file, .. }
            | Recipe::Bwav { file, .. }
            | Recipe::Collision { file, .. }
            | Recipe::Zs { file } => file,
        }
    }
}

/// A model's texture's BNTX (`bntx:` recipe): the image (`image`, the bytes of `file`: a PNG, or a KTX2 when its
/// name ends in `.ktx2`) made a BNTX whose texture is named for the output `rel` (its file name without `.bntx.zs`),
/// encoded as the recipe says. Or why not, naming the file.
pub fn make_bntx(rel: &str, bc7: bool, srgb: bool, file: &str, image: &[u8]) -> Result<Vec<u8>, String> {
    let name = texture_name(rel);
    let img = if file.to_ascii_lowercase().ends_with(".ktx2") {
        ktx2::decode_rgba(image, SIDE).map_err(|e| format!("{file}: {e}"))?
    } else {
        png::decode_rgba(image, SIDE).map_err(|e| format!("{file}: {e}"))?
    };
    let format = match (bc7, srgb) {
        (true, true) => bntx::format::BC7_SRGB,
        (true, false) => bntx::format::BC7_UNORM,
        (false, true) => bntx::format::RGBA8_SRGB,
        (false, false) => bntx::format::RGBA8_UNORM,
    };
    bntx::from_rgba(name, format, [2, 3, 4, 5], &img.rgba, img.width, img.height).map_err(|e| format!("{file}: {e}"))
}

/// The texture an output's file holds: its file name without `.bntx.zs`.
fn texture_name(rel: &str) -> &str {
    let base = rel.rsplit('/').next().unwrap_or(rel);
    base.strip_suffix(".bntx.zs").or_else(|| base.strip_suffix(".bntx")).unwrap_or(base)
}

/// A game's one-texture BNTX (`file`) with its texture named for the output `rel`, its picture as it is: the game's icons
/// are each named as their file. `None` when it is not one this writes (not a plain 2D texture, or another layout).
#[must_use]
pub fn renamed_bntx(rel: &str, file: &[u8]) -> Option<Vec<u8>> {
    let t = bntx::info(file).filter(|t| t.depth == 1 && t.layers == 1)?;
    let data = file.get(t.data as usize..(t.data + t.size) as usize)?;
    bntx::write_tiled(texture_name(rel), t.format, t.width, t.height, t.levels, t.bh_log2, t.comp, data).ok()
}

/// A collision's recipe for what the mod says of it (JSON) and its model.
#[must_use]
pub fn collision(spec: &str, file: &str) -> String {
    let hex: String = spec.bytes().map(|b| format!("{b:02x}")).collect();
    format!("collision:{hex}:{file}")
}

/// What a collision's recipe says (its `spec`).
#[must_use]
pub fn collision_spec(spec: &str) -> Option<crate::json::Json> {
    let pairs = spec.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).ok());
    let text: Option<Vec<u8>> = pairs.map(|c| c.and_then(|c| u8::from_str_radix(c, 16).ok())).collect();
    crate::json::parse(&text?).ok()
}

/// The map whose ground a `collision:` recipe is, "" when it is none's (a walking mesh, checked for nothing).
#[must_use]
pub fn collision_map(from: &str) -> String {
    let Some(Recipe::Collision { spec, .. }) = Recipe::parse(from) else { return String::new() };
    let of = collision_spec(spec).filter(|s| crate::collision::walk_at(s).is_none());
    of.map_or_else(String::new, |s| crate::plan::ground::map_of(&s).to_owned())
}

/// The game's file a `collision:` recipe is made of: a ground's, or a walking mesh's.
#[must_use]
pub fn collision_template(from: &str) -> &'static str {
    match Recipe::parse(from) {
        Some(Recipe::Collision { spec, .. }) => {
            collision_spec(spec).map_or(crate::collision::TEMPLATE, |s| crate::collision::template_of(&s))
        }
        _ => crate::collision::TEMPLATE,
    }
}

/// What is seen as a `collision:` recipe is made.
pub enum Seen<'a> {
    /// The ground, before the compound is made of it.
    Ground(&'a crate::collision::Shape),
    /// Something to say of it.
    Said(String),
}

/// A map's collision (`collision:` recipe), of the game's compound and the mod's model. Or why not, naming the file. The
/// model is read once: `looked` is given the spec and what is [`Seen`]. `scenery` adds the game's objects placed in the map
/// to it, and gives what to say of them ([`crate::plan::Content::add_scenery`]). A spec with a `walk` is a map's
/// walking mesh ([`crate::collision::walking`]), of the game's shape.
pub fn make_collision(
    spec: &str,
    file: &str,
    template: &[u8],
    model: Result<&[u8], String>,
    scenery: &dyn Fn(&crate::json::Json, &mut crate::collision::Shape) -> Vec<String>,
    looked: &mut dyn FnMut(&crate::json::Json, Seen<'_>),
) -> Result<Vec<u8>, String> {
    let spec = collision_spec(spec).ok_or_else(|| format!("{file}: not a collision's"))?;
    let shape = model.map_err(crate::collision::CollisionError).and_then(|m| crate::collision::shape(&spec, m));
    let shape = shape.map(|mut s| {
        for said in scenery(&spec, &mut s) {
            looked(&spec, Seen::Said(said));
        }
        s
    });
    if let Some(at) = crate::collision::walk_at(&spec) {
        let named = shape.map(|s| s.mesh).map_err(|e| crate::collision::CollisionError(format!("{file}: {e}")));
        let (made, said) = crate::collision::walking(template, named, at).map_err(|e| format!("{file}: {e}"))?;
        if let Some(said) = said {
            looked(&spec, Seen::Said(said));
        }
        return Ok(made);
    }
    let shape = shape.map_err(|e| format!("{file}: {e}"))?;
    looked(&spec, Seen::Ground(&shape));
    crate::collision::build(template, &spec, &shape).map_err(|e| format!("{file}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_collisions_recipe_says_what_the_mod_says_of_it() {
        let from = collision(r#"{"map": "M:1"}"#, "maps/a:b.glb");
        let Some(Recipe::Collision { spec, file }) = Recipe::parse(&from) else { panic!("{from}") };
        assert_eq!(file, "maps/a:b.glb");
        let none = |_: &crate::json::Json, _: &mut crate::collision::Shape| Vec::new();
        assert!(
            make_collision(spec, file, b"", Ok(b"nope"), &none, &mut |_, _| {})
                .unwrap_err()
                .starts_with("maps/a:b.glb: ")
        );
        assert_eq!(
            make_collision("zz", "a.glb", b"", Ok(b""), &none, &mut |_, _| {}).unwrap_err(),
            "a.glb: not a collision's"
        );
    }

    #[test]
    fn recipes_parse_and_a_plain_path_is_none() {
        assert_eq!(
            Recipe::parse("bntx:bc7-srgb:tex/skin.png"),
            Some(Recipe::Bntx { bc7: true, srgb: true, file: "tex/skin.png" })
        );
        assert_eq!(
            Recipe::parse("bntx:rgba8-unorm:a:b.ktx2"),
            Some(Recipe::Bntx { bc7: false, srgb: false, file: "a:b.ktx2" })
        );
        assert_eq!(
            Recipe::parse("bwav:game:sounds/theme.ogg"),
            Some(Recipe::Bwav { how: "game", file: "sounds/theme.ogg" })
        );
        assert_eq!(Recipe::parse("zs:anim/a.bfres").map(|r| r.file()), Some("anim/a.bfres"));
        assert_eq!(Recipe::parse("bntx:bc6-srgb:x.png"), None);
        assert_eq!(Recipe::parse("models/a.bfres"), None);
    }

    #[test]
    fn a_png_or_a_ktx2_image_is_made_a_bntx_named_for_its_output() {
        let px = [255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 9, 9, 9, 9];
        let png = png::encode_rgba(2, 2, &px).unwrap();
        let b = make_bntx("romfs/Tex/Mine_0.bntx.zs", false, true, "skin.png", &png).unwrap();
        let info = bntx::info(&b).unwrap();
        assert_eq!((info.name.as_str(), info.format, info.width), ("Mine_0", bntx::format::RGBA8_SRGB, 2));
        let mut ktx = vec![0u8; 104];
        ktx[..12].copy_from_slice(&ktx2::IDENTIFIER);
        for (at, v) in [(12usize, 37u32), (20, 2), (24, 2), (36, 1)] {
            ktx[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        ktx[80..88].copy_from_slice(&104u64.to_le_bytes());
        ktx[88..96].copy_from_slice(&16u64.to_le_bytes());
        ktx.extend_from_slice(&px);
        let b = make_bntx("romfs/Tex/Mine_1.bntx.zs", true, false, "skin.KTX2", &ktx).unwrap();
        assert_eq!(bntx::info(&b).unwrap().format, bntx::format::BC7_UNORM);
        assert!(make_bntx("romfs/Tex/X.bntx.zs", true, true, "skin.png", b"no").unwrap_err().starts_with("skin.png: "));
    }

    #[test]
    fn a_games_texture_is_named_for_its_output_and_its_picture_kept() {
        let px: Vec<u8> = (0..20 * 12 * 4).map(|i| (i * 31 % 256) as u8).collect();
        let named = |name| bntx::from_rgba(name, bntx::format::BC7_SRGB, [2, 3, 4, 5], &px, 20, 12).unwrap();
        let b = renamed_bntx("romfs/UI/Tex/Icon/Item_M1_Hook.bntx.zs", &named("Item_Hookshot")).unwrap();
        assert!(b == named("Item_M1_Hook"), "the same file as the texture written under that name");
        assert_eq!(renamed_bntx("romfs/UI/Tex/Icon/X.bntx.zs", b"no texture"), None);
    }

    #[test]
    fn a_png_written_reads_back() {
        let px: Vec<u8> = (0..5 * 3 * 4).map(|i| (i * 37 % 256) as u8).collect();
        let png = png::encode_rgba(5, 3, &px).unwrap();
        let img = png::decode_rgba(&png, 0).unwrap();
        assert_eq!((img.width, img.height, img.rgba), (5, 3, px));
        assert_eq!(png::encode_rgba(5, 3, &[0; 4]), None);
    }
}
