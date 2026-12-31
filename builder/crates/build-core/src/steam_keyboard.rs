//! Steam's on-screen keyboard, opened for the game (build_driver::channel's `steam_keyboard`): Steam shows it for a link of
//! its own, as SDL asks for it, and the confined game opens no link. The links are here: the game says only on or off, and
//! the kind of text.

/// Whether Steam can show it: this start came from Steam on a Steam Deck, or in Big Picture. Linux alone: nobody has tried
/// it with Windows' Steam.
#[must_use]
pub fn there(env: impl Fn(&str) -> Option<String>) -> bool {
    cfg!(target_os = "linux")
        && ["SteamDeck", "SteamTenfoot", "SteamGamepadUI"].iter().any(|k| env(k).is_some_and(|v| v == "1"))
}

/// The link that opens it, for a text of one line, of several, or of digits.
#[must_use]
pub fn open(lines: bool, digits: bool) -> String {
    let mode = if digits { 3 } else { u8::from(lines) };
    format!("steam://open/keyboard?XPosition=0&YPosition=0&Width=0&Height=0&Mode={mode}")
}

/// The link that closes it.
pub const CLOSE: &str = "steam://close/keyboard";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_shows_it_on_a_deck_and_in_big_picture() {
        let with = |name: &'static str, v: &'static str| there(move |k| (k == name).then(|| v.into()));
        for name in ["SteamDeck", "SteamTenfoot", "SteamGamepadUI"] {
            assert_eq!(with(name, "1"), cfg!(target_os = "linux"));
            assert!(!with(name, "0"));
        }
        assert!(!there(|_| None));
        assert!(open(false, false).ends_with("Mode=0") && open(true, false).ends_with("Mode=1"));
        assert!(open(false, true).ends_with("Mode=3"));
    }
}
