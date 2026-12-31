//! Another player's controls, in a game several can play on one screen: `system/controls`' own declarations under that
//! player's keys (`player2.stick_range`), so a row of theirs has player 1's range, words and checks. A player has player
//! 1's controls until [`OWN`] is on; their rows are on the menu's page `player2`, the Bindings page of that player. Player
//! 1's keys are the declarations' own, and a game for one has no others.

use std::borrow::Cow;

use crate::mods::Manifest;

use super::decl::{Codec, Format, NativeUse, Section, SettingDecl, SettingKind, SettingValue, Store};

/// The mod whose settings they are.
pub const MOD: &str = "system/controls";
/// Whether a player has controls of their own.
pub const OWN: &str = "own";
/// The layout preset, whose Auto goes by the player's own controller.
pub const LAYOUT: &str = "layout_preset";
/// The button that puts a player's bindings back to their defaults.
pub const RESET: &str = "bindings_reset";
/// What a player can have of their own, in the page's order, beside each of the Switch's buttons' gamepad inputs and [`RESET`].
pub const SETTINGS: [&str; 6] =
    [LAYOUT, "stick_dead_zone_percent", "stick_range", "vibration", "rumble_strength", "motion_controls"];

/// Player `player`'s key of `key`, players counted from 0: player 1's is `key` itself.
#[must_use]
pub fn key(player: usize, key: &str) -> String {
    if player == 0 { key.to_owned() } else { format!("player{}.{key}", player + 1) }
}

/// The page of player `player`'s controls (`player2`), also their table in settings.toml.
#[must_use]
pub fn page(player: usize) -> String {
    format!("player{}", player + 1)
}

/// The player whose page or table `name` is, from 1 (player 2) on.
#[must_use]
pub fn of_page(name: &str) -> Option<usize> {
    let n = name.strip_prefix("player")?;
    n.parse().ok().filter(|p: &usize| (2..=8).contains(p) && !n.starts_with('0')).map(|p| p - 1)
}

/// A key's player and that player's name for it: `player2.stick_range` is `(1, "stick_range")`, `stick_range` player 1's.
#[must_use]
pub fn split(key: &str) -> (usize, &str) {
    key.split_once('.').and_then(|(page, k)| Some((of_page(page)?, k))).unwrap_or((0, key))
}

/// A built-in mod's manifest, with the settings of players 2 to `players` in [`MOD`]'s: what the game's registry holds.
#[must_use]
pub fn with_players(mut m: Manifest, players: usize) -> Manifest {
    if m.id == MOD {
        let theirs = decls(&m.settings, players);
        m.settings.to_mut().extend(theirs);
    }
    m
}

/// The declarations of players 2 to `players`, from `controls`, [`MOD`]'s.
#[must_use]
pub fn decls(controls: &[SettingDecl], players: usize) -> Vec<SettingDecl> {
    (1..players)
        .flat_map(|player| {
            let settings = SETTINGS.iter().filter_map(|k| controls.iter().find(|d| d.key == *k));
            let bindings = controls.iter().filter(|d| is_switch_button(&d.key));
            let reset = controls.iter().filter(|d| d.key == RESET);
            std::iter::once(own(player))
                .chain(settings.chain(bindings).chain(reset).zip(1..).map(move |(d, order)| theirs(d, player, order)))
        })
        .collect()
}

/// Whether `key` binds one of the Switch's buttons, the first controls: what every player presses.
fn is_switch_button(key: &str) -> bool {
    key.strip_prefix("bind_").is_some_and(|name| binds::NAMES[..binds::SWITCH_N].contains(&name))
}

/// The switch of a player's own controls.
fn own(player: usize) -> SettingDecl {
    SettingDecl {
        key: key(player, OWN).into(),
        kind: SettingKind::Toggle,
        default: SettingValue::Bool(false),
        label: Cow::Borrowed(OWN_LABEL),
        help: Cow::Borrowed(OWN_HELP),
        section: Section { tab: page(player).into(), heading: "".into(), order: 0, after: None, before: None },
        restart: false,
        preset_exempt: true,
        store: Store::Options,
        legacy_id: None,
        renamed_from: Vec::new(),
        shown_if: None,
        locked_by: None,
        preset_values: None,
        format: Format::default(),
        native: NativeUse::default(),
    }
}

/// [`OWN`]'s label and help.
pub const OWN_LABEL: &str = "Controls of their own";
/// See [`OWN_LABEL`].
pub const OWN_HELP: &str = "Off: the same as player 1's, their changes too. On: starts as a copy of them, to change for this \
                            player alone. Turning it off again forgets the changes.";

/// [`RESET`]'s help and question on another player's page: player 1's name the menu's buttons too, which are theirs alone.
pub const RESET_HELP: &str = "Puts this player's bindings back to the defaults.";
/// See [`RESET_HELP`].
pub const RESET_CONFIRM: &str = "Put this player's bindings back to the defaults?";

/// Player 1's declaration `d` as player `player`'s row, at place `order` of their page.
fn theirs(d: &SettingDecl, player: usize, order: i32) -> SettingDecl {
    let mut d = d.clone();
    // (what binds a control goes under the page's headings as player 1's does, the settings at its top)
    let heading = if matches!(d.kind, SettingKind::Binding { .. }) || d.key == RESET {
        d.section.heading.clone()
    } else {
        Cow::Borrowed("")
    };
    d.section = Section { tab: page(player).into(), heading, order, after: None, before: None };
    d.key = key(player, &d.key).into();
    d.shown_if = Some(key(player, OWN).into());
    // (a control's inputs are its player's `pad_` lines; its Toggle is player 1's alone, so its row holds no value)
    if matches!(d.kind, SettingKind::Binding { .. }) {
        d.store = Store::Run;
        d.native.codec = Codec::Int;
    }
    if d.kind == SettingKind::Button {
        d.help = Cow::Borrowed(RESET_HELP);
        d.native.confirm = Some(RESET_CONFIRM.to_owned());
    }
    // (Auto's hint says the first controller: theirs follows their own, as the page's title says whose it is)
    if let (true, SettingKind::Choice { hints, .. }) = (split(&d.key).1 == LAYOUT, &mut d.kind)
        && let Some(auto) = hints.to_mut().last_mut()
    {
        *auto = "";
    }
    // (the snapshot, the switches and the old names are player 1's; the host reads a player's from its own record)
    d.native.abi.clear();
    d.native.switch = None;
    d.native.legacy_choice = None;
    // (its texts by the facts are of player 1's controller)
    d.native.text_when.clear();
    d.legacy_id = None;
    d.renamed_from.clear();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls() -> Vec<SettingDecl> {
        let text = include_str!("../../../../mods/controls/mod.toml");
        crate::manifest::native::parse(text).expect("system/controls' manifest").manifest.settings.to_vec()
    }

    #[test]
    fn a_players_keys_are_player_1s_under_their_name() {
        assert_eq!(
            (key(0, "stick_range"), key(1, "stick_range")),
            ("stick_range".into(), "player2.stick_range".into())
        );
        assert_eq!((split("player2.pad_a"), split("pad_a")), ((1, "pad_a"), (0, "pad_a")));
        assert_eq!(split("me/mod.player2"), (0, "me/mod.player2"), "no player's page");
        assert_eq!(
            ["player1", "player2", "player8", "player9", "player02", "players"].map(of_page),
            [None, Some(1), Some(7), None, None, None]
        );
    }

    #[test]
    fn a_game_for_one_has_player_1s_alone() {
        assert!(decls(&controls(), 1).is_empty());
    }

    #[test]
    fn each_other_player_has_the_same_rows_shown_once_they_are_their_own() {
        let one = controls();
        let all = decls(&one, 3);
        let rows = |page: &str| all.iter().filter(|d| d.section.tab == page).collect::<Vec<_>>();
        assert_eq!(rows("player2").len(), rows("player3").len());
        assert_eq!(rows("player2").len() + rows("player3").len(), all.len());
        for d in rows("player2") {
            let (player, k) = split(&d.key);
            assert_eq!(player, 1, "{}", d.key);
            if k == OWN {
                continue;
            }
            let theirs = one.iter().find(|o| o.key == k).unwrap_or_else(|| panic!("{k} is player 1's too"));
            assert_eq!((&d.default, &d.label), (&theirs.default, &theirs.label));
            assert_eq!(d.kind == theirs.kind, k != LAYOUT, "{}: Auto follows their own controller", d.key);
            assert_eq!(d.help == theirs.help, k != RESET, "{}: player 1's names the menu's buttons too", d.key);
            assert_eq!(d.shown_if.as_deref(), Some("player2.own"));
            assert!(d.native.abi.is_empty(), "{}: the snapshot is player 1's", d.key);
        }
        assert!(
            SETTINGS.iter().all(|s| rows("player2").iter().any(|d| split(&d.key).1 == *s)),
            "every one is declared"
        );
        assert!(rows("player2").iter().any(|d| d.key == "player2.bind_a"));
        let bound = rows("player2").iter().filter(|d| matches!(d.kind, SettingKind::Binding { .. })).count();
        assert_eq!(bound, binds::SWITCH_N, "the Switch's buttons, no key's control nor a shortcut of player 1's");
    }
}
