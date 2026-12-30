//! The button-prompt faces: everything that differs between controllers, in one place.
//!
//! To add a face: an entry in [`FACES`], its `HOS_PROMPT_*` in `gpu/vk/vk_api.h` (in this order, after the Switch),
//! its name in `host/prompts_faces.h` (generated from these tables: [`c_header`]), and the Insert menu's names for it
//! (`gpu/vk/settings/`).
//!
//! Each face has: the Kenney Input Prompts font its icons come from (`third_party/kenney_input`) and its glyph names'
//! prefix; each pad input's glyph (`/name`: the whole name; one left out keeps the game's icon; no Guide: the makers'
//! logos are their trademarks); the controller for the pause menu's controls page, drawn like the game's Pro
//! Controller ([`Drawing`]; a hand-made picture in the face's folder takes its place); and where each pad input is in
//! that picture ([`Parts`]), for the page's leader lines.

/// The `HOS_PAD_*` inputs (`gpu/vk/vk_api.h`), in order.
pub const PADS: [&str; 21] = [
    "south",
    "east",
    "west",
    "north",
    "back",
    "guide",
    "start",
    "lstick",
    "rstick",
    "lshoulder",
    "rshoulder",
    "up",
    "down",
    "left",
    "right",
    "ltrigger",
    "rtrigger",
    "rpaddle1",
    "lpaddle1",
    "rpaddle2",
    "lpaddle2",
];

/// The first paddle in [`PADS`] (`HOS_PAD_RPADDLE1`): each face has icons of its own for the inputs before it.
pub const PADDLE: usize = 17;

/// The font of the paddles' icons, in `third_party/kenney_input`: the Steam Deck's, the one with back buttons.
pub const PADDLE_FONT: &str = "kenney_input_steam_deck.otf";

/// The paddles' glyphs in [`PADDLE_FONT`], in [`PADS`] order, the same on every face: named as the Controls page names
/// them (host-sys `pad_name`).
pub const PADDLE_ICON: [&str; 4] =
    ["steamdeck_button_r4", "steamdeck_button_l4", "steamdeck_button_r5", "steamdeck_button_l5"];

/// A pad input's number.
pub fn pad(name: &str) -> usize {
    PADS.iter().position(|p| *p == name).expect("a pad input")
}

/// The Switch buttons, in `HOS_SW_*` order.
pub const SW: [&str; 16] =
    ["a", "b", "x", "y", "ls", "rs", "l", "r", "zl", "zr", "plus", "minus", "left", "up", "right", "down"];

/// A Switch button's number.
pub fn sw(name: &str) -> usize {
    SW.iter().position(|p| *p == name).expect("a Switch button")
}

/// The Switch buttons' code points in the game's font, in `HOS_SW_*` order.
pub const SWITCH: [u32; 16] = [
    0xE040, 0xE041, 0xE042, 0xE043, 0xE056, 0xE057, 0xE044, 0xE045, 0xE046, 0xE047, 0xE04B, 0xE04C, 0xE062, 0xE060,
    0xE063, 0xE061,
];

/// Longshot's default pad input for each Switch button (`game/crates/binds`: by position, A the right face
/// button).
pub const DEFAULT: [&str; 16] = [
    "east",
    "south",
    "north",
    "west",
    "lstick",
    "rstick",
    "lshoulder",
    "rshoulder",
    "ltrigger",
    "rtrigger",
    "start",
    "back",
    "left",
    "up",
    "right",
    "down",
];

/// The game's own icon for each pad input before the paddles (in [`PADS`] order): what the Switch face shows.
pub const SWITCH_ICON: [u32; PADDLE] = [
    0xE041, 0xE040, 0xE043, 0xE042, 0xE04C, 0xE04A, 0xE04B, 0xE056, 0xE057, 0xE044, 0xE045, 0xE060, 0xE061, 0xE062,
    0xE063, 0xE046, 0xE047,
];

/// The icons that do not follow the controls, by the Kenney glyph's name after the face's prefix: the whole d-pad (the
/// sticks keep the game's icons, right for any controller).
pub const STATIC: [(u32, &str); 3] =
    [(0xE049, "dpad"), (0xE064, "dpad_vertical_outline"), (0xE065, "dpad_horizontal_outline")];

/// A controller face.
#[derive(Clone, Copy, Debug)]
pub struct Face {
    /// Its name (`host/prompts_faces.h`).
    pub name: &'static str,
    /// Its Kenney font, in `third_party/kenney_input`.
    pub font: &'static str,
    /// The glyph names' prefix.
    pub prefix: &'static str,
    /// Each pad input's glyph after the prefix (`/name`: the whole name).
    pub icons: &'static [(&'static str, &'static str)],
}

impl Face {
    /// A pad input's Kenney glyph name, if the face has one.
    pub fn icon(&self, pad: &str) -> Option<String> {
        self.icons.iter().find(|i| i.0 == pad).map(|i| match i.1.strip_prefix('/') {
            Some(whole) => whole.to_string(),
            None => format!("{}{}", self.prefix, i.1),
        })
    }
}

/// The d-pad's arms, the same names in each of Kenney's fonts.
macro_rules! dpad_icons {
    ($($rest:tt)*) => {
        &[
            ("up", "dpad_up_outline"),
            ("down", "dpad_down_outline"),
            ("left", "dpad_left_outline"),
            ("right", "dpad_right_outline"),
            $($rest)*
        ]
    };
}

/// The faces after the Switch's, in `HOS_PROMPT_*` order (the keyboard is last, `keys`).
pub const FACES: [Face; 4] = [
    Face {
        name: "xbox",
        font: "kenney_input_xbox_series.otf",
        prefix: "xbox_",
        icons: dpad_icons!(
            ("south", "button_a"),
            ("east", "button_b"),
            ("west", "button_x"),
            ("north", "button_y"),
            ("back", "button_view"),
            ("start", "button_menu"),
            ("lshoulder", "lb"),
            ("rshoulder", "rb"),
            ("ltrigger", "lt"),
            ("rtrigger", "rt"),
            ("lstick", "ls"),
            ("rstick", "rs"),
        ),
    },
    Face {
        name: "ps4",
        font: "kenney_input_playstation_series.otf",
        prefix: "playstation_",
        icons: dpad_icons!(
            ("south", "button_cross"),
            ("east", "button_circle"),
            ("west", "button_square"),
            ("north", "button_triangle"),
            ("back", "/playstation4_button_share"),
            ("start", "/playstation4_button_options"),
            ("lshoulder", "trigger_l1"),
            ("rshoulder", "trigger_r1"),
            ("ltrigger", "trigger_l2"),
            ("rtrigger", "trigger_r2"),
            ("lstick", "button_l3"),
            ("rstick", "button_r3"),
        ),
    },
    Face {
        name: "ps5",
        font: "kenney_input_playstation_series.otf",
        prefix: "playstation_",
        icons: dpad_icons!(
            ("south", "button_cross"),
            ("east", "button_circle"),
            ("west", "button_square"),
            ("north", "button_triangle"),
            ("back", "/playstation5_button_create"),
            ("start", "/playstation5_button_options"),
            ("lshoulder", "trigger_l1"),
            ("rshoulder", "trigger_r1"),
            ("ltrigger", "trigger_l2"),
            ("rtrigger", "trigger_r2"),
            ("lstick", "button_l3"),
            ("rstick", "button_r3"),
        ),
    },
    Face {
        name: "steamdeck",
        font: "kenney_input_steam_deck.otf",
        prefix: "steamdeck_",
        icons: dpad_icons!(
            ("south", "button_a"),
            ("east", "button_b"),
            ("west", "button_x"),
            ("north", "button_y"),
            ("back", "button_view"),
            ("start", "button_options"),
            ("lshoulder", "button_l1"),
            ("rshoulder", "button_r1"),
            ("ltrigger", "button_l2"),
            ("rtrigger", "button_r2"),
        ),
    },
];

/// Every face, in `HOS_PROMPT_*` order: the Switch, [`FACES`], the keyboard.
pub fn all_faces() -> Vec<&'static str> {
    std::iter::once("switch").chain(FACES.iter().map(|f| f.name)).chain(std::iter::once("keyboard")).collect()
}

/// A face by name (not the Switch's or the keyboard's).
pub fn face(name: &str) -> Option<&'static Face> {
    FACES.iter().find(|f| f.name == name)
}

/// `host/prompts_faces.h`, the host's copy of these tables (`host/prompts_face.c`, `host/prompts_binds.c`): every face's
/// name in `HOS_PROMPT_*` order, each Switch button's [`DEFAULT`] pad input, the pad inputs each face has an icon for,
/// and a `_Static_assert` for each `HOS_PROMPT_*`, `HOS_PAD_*` and
/// `HOS_SW_*` the files are made by, so `gpu/vk/vk_api.h` numbering them otherwise stops the host's compile. The test
/// below keeps the file the same as this.
pub fn c_header() -> String {
    let faces = all_faces();
    let up = |s: &str| s.to_ascii_uppercase();
    let mut h = String::from(
        "/* Generated from builder/crates/build-assets/src/prompts/faces.rs (all_faces, PADS, SW, DEFAULT, FACES' icons: c_header). Do not\n   \
         edit: change faces.rs and run PROMPTS_FACES_H=write cargo test -p build-assets prompts_faces_h. Included by\n   \
         host/prompts_face.c and prompts_binds.c after gpu/vk/vk_api.h: the build makes its files by these numbers, so vk_api.h numbering a\n   \
         face, a pad input or a Switch button otherwise stops the host's compile. */\n#pragma once\n\n",
    );
    h += "/* each face's name (its folder under prompts/), in HOS_PROMPT_* order */\n";
    let names: Vec<String> = faces.iter().map(|f| format!("\"{f}\"")).collect();
    h += &format!("#define HOS_PROMPT_FACE_NAMES {{{}}}\n", names.join(", "));
    h += "/* the pad input whose icon an unbound Switch button shows (DEFAULT), in HOS_SW_* order */\n";
    let pads: Vec<String> = DEFAULT.iter().map(|p| format!("HOS_PAD_{}", up(p))).collect();
    h += &format!("#define HOS_PROMPT_SWITCH_PADS {{{}}}\n", pads.join(", "));
    h += "/* the pad inputs each face has an icon for (bit HOS_PAD_*; the paddles' on all), in HOS_PROMPT_* order; the keyboard's shows the\n   \
          Switch's for a button on no key */\n";
    let icons: Vec<String> = faces
        .iter()
        .map(|f| (0..PADS.len()).filter(move |&p| p >= PADDLE || face(f).is_none_or(|f| f.icon(PADS[p]).is_some())))
        .map(|has| format!("{:#x}", has.fold(0u32, |bits, p| bits | 1 << p)))
        .collect();
    h += &format!("#define HOS_PROMPT_FACE_ICONS {{{}}}\n\n", icons.join(", "));
    h += &format!("_Static_assert(HOS_PROMPT_N == {}, \"faces.rs: {} faces\");\n", faces.len(), faces.len());
    for (i, f) in faces.iter().enumerate() {
        h += &format!("_Static_assert(HOS_PROMPT_{} == {i}, \"faces.rs all_faces: {f}\");\n", up(f));
    }
    h += &format!("_Static_assert(HOS_PAD_ART_N == {}, \"faces.rs: {} pad inputs\");\n", PADS.len(), PADS.len());
    for (i, p) in PADS.iter().enumerate() {
        h += &format!("_Static_assert(HOS_PAD_{} == {i}, \"faces.rs PADS: {p}\");\n", up(p));
    }
    h += &format!("_Static_assert(HOS_SW_N == {}, \"faces.rs: {} Switch buttons\");\n", SW.len(), SW.len());
    for (i, s) in SW.iter().enumerate() {
        h += &format!("_Static_assert(HOS_SW_{} == {i}, \"faces.rs SW: {s}\");\n", up(s));
    }
    h
}

#[cfg(test)]
mod tests {
    /// `host/prompts_faces.h` is [`super::c_header`]'s (`PROMPTS_FACES_H=write`: written so).
    #[test]
    fn prompts_faces_h() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../host/prompts_faces.h");
        let want = super::c_header();
        if std::env::var_os("PROMPTS_FACES_H").is_some_and(|v| v == "write") {
            std::fs::write(&path, &want).unwrap();
        }
        let got = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            got == want,
            "{} is not faces.rs's tables: run PROMPTS_FACES_H=write cargo test -p build-assets prompts_faces_h\n{want}",
            path.display()
        );
    }
}
