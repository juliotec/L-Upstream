//! Where each control is in the pictures of the controls page: the game's Pro Controller (the Switch face), and Longshot's own
//! drawings of the others (`build_assets::prompts::controllers`).

use build_assets::prompts::controllers::{self, Parts, Places};

/// The game's Pro Controller's parts (the Switch face's picture).
pub fn switch_parts() -> Parts {
    Parts::new(Places {
        axis: 1159.0,
        sticks: [(348.0, 227.0, 48.0), (683.0, 348.0, 48.0)],
        dpad: (455.0, 348.0, 45.0, 17.0),
        face: ([(800.0, 168.0), (731.0, 227.0), (869.0, 227.0), (800.0, 286.0)], 32.0),
        back: (477.0, 161.0, 19.0),
        home: (631.0, 227.0, 21.0),
        shoulders: [(375.0, 39.0), (290.0, 60.0)],
        ..Places::default()
    })
}

/// A face's picture's parts (the Switch: the game's Pro Controller); `None` for the keyboard.
pub fn parts(face: &str) -> Option<Parts> {
    if face == "switch" { Some(switch_parts()) } else { controllers::parts(face) }
}
