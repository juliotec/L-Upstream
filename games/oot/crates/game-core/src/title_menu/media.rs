//! The title screen's own logo textures, video and music, for `game.titleMenu`.

use game_api::title_menu::{LogoPart, TitleMusic};

/// The title's movie, as the game opens it (RomFS path).
pub const VIDEO: &str = "Event/Movie/Dm_Title_0005.webm";

/// The title's music: the stream its movie plays beside it. The title plays the first second from the music's prefetch
/// (`Sound/Resource/Event_Dm_Title_0005.bars.zs`, silent) before it goes on in the stream.
pub const MUSIC: TitleMusic = TitleMusic { stream: "Sound/Resource/Stream/Dm_Title_0005.bwav", prefetch: 49_152 };

/// The logo's other textures, `Logo_<this>_<language>_00`: its two glows, its words alone (they shimmer over the title's
/// logo; the common layout has a glow of theirs) and the shape its smoke rises from.
const LOGO_MASKS: [&str; 5] = ["GlowL", "GlowS", "Text", "Text_Glow", "Effect"];

/// Which part of the logo the index's texture `name` of `file` is, if any, and of which language's (`USEU`).
#[must_use]
pub fn title_logo_part<'a>(file: &str, name: &'a str) -> Option<(LogoPart, &'a str)> {
    let f = file.strip_prefix("UI/Layout2Archive/")?;
    if !(f.starts_with("Title.") || f.starts_with("Common.")) {
        return None;
    }
    let rest = name.strip_prefix("Logo_")?.strip_suffix("_00")?;
    // (a region's two capitals, then two letters: `Text` or `Glow` alone is no language)
    let language = |s: &str| match s.as_bytes() {
        [a, b, c, d] => {
            a.is_ascii_uppercase() && b.is_ascii_uppercase() && c.is_ascii_alphabetic() && d.is_ascii_alphabetic()
        }
        _ => false,
    };
    if language(rest) {
        return Some((LogoPart::Logo, rest));
    }
    let (mask, of) = rest.rsplit_once('_')?;
    (LOGO_MASKS.contains(&mask) && language(of)).then_some((LogoPart::Mask, of))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_logo_is_each_languages_logo_and_what_is_drawn_of_its_shape() {
        let t = "UI/Layout2Archive/Title.Product.100.Nin_Ounce_NVN2.bntx.zs";
        let c = "UI/Layout2Archive/Common.Product.100.Nin_Ounce_NVN2.bntx.zs";
        assert_eq!(title_logo_part(t, "Logo_USEU_00"), Some((LogoPart::Logo, "USEU")));
        assert_eq!(title_logo_part(c, "Logo_JPja_00"), Some((LogoPart::Logo, "JPja")));
        for (f, n, of) in [
            (t, "Logo_GlowL_USEU_00", "USEU"),
            (t, "Logo_GlowS_KRko_00", "KRko"),
            (t, "Logo_Text_USEU_00", "USEU"),
            (c, "Logo_Text_TWzh_00", "TWzh"),
            (c, "Logo_Text_Glow_CNzh_00", "CNzh"),
            (t, "Logo_Effect_JPja_00", "JPja"),
        ] {
            assert_eq!(title_logo_part(f, n), Some((LogoPart::Mask, of)), "{f}:{n}");
        }
        for (f, n) in [
            (t, "Logo_Text_00"),
            (t, "Logo_Other_USEU_00"),
            (t, "TitleLogoAura_00"),
            ("Tex/Logo_USEU_00.bntx.zs", "Logo_USEU_00"),
        ] {
            assert_eq!(title_logo_part(f, n), None, "{f}:{n}");
        }
    }
}
