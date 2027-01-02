use super::control::{A, ACT_FIRST, ACT_LAST, B, HUD, LS, PLUS, SPRINT, WALK, X, Y, ZL};
use super::*;

const R: usize = 6 + 1;
const RS: usize = 5;
const ZR: usize = 9;
const MOVE_UP: usize = 16;
const CAM_UP: usize = 20;
const NOTE_L: usize = 24;
const EAST: i32 = pad::EAST;
const SOUTH: i32 = pad::SOUTH;
const NORTH: i32 = pad::NORTH;
const LSTICK: i32 = pad::LSTICK;
const RSTICK: i32 = 8;
const LPADDLE: i32 = 18;
const PADDLE: i32 = 17;
const SHIFT: i32 = 0x10;

fn key(c: u8) -> i32 {
    i32::from(c)
}

fn file(text: &str) -> Table {
    Table::from_lines(|k| {
        text.lines().filter_map(|l| l.split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v.to_owned())
    })
    .0
}

/// The table written as the file's lines and read back, as the next start does.
fn restarted(t: &Table) -> Table {
    let lines = t.lines();
    Table::from_lines(|k| lines.iter().find(|(n, v)| n == k && !v.is_empty()).map(|(_, v)| v.clone())).0
}

#[test]
fn sprint_turned_on_keeps_its_buttons_over_a_restart() {
    let mut t = Table::default();
    t.sprint_layout(true);
    let mut again = restarted(&t);
    assert_eq!(again, t);
    assert_eq!((again.pad(SPRINT, 0), again.key(SPRINT, 0), again.pad(LS, 0)), (LSTICK, SHIFT, -1));
    again.sprint_layout(false);
    assert_eq!(again, Table::default(), "off after a restart puts back what on moved");
}

#[test]
fn a_new_install_gives_sprint_nothing_until_turned_on() {
    let mut t = Table::default();
    assert_eq!((t.pad(SPRINT, 0), t.key(SPRINT, 0)), (-1, 0));
    assert_eq!((t.key(B, 0), t.pad(LS, 0)), (SHIFT, LSTICK));
    t.sprint_layout(true);
    assert_eq!((t.key(B, 0), t.pad(B, 0)), (key(b'V'), SOUTH));
    assert_eq!((t.pad(LS, 0), t.pad(LS, 1), t.key(LS, 0)), (-1, -1, 0x11));
    let once = t.clone();
    t.sprint_layout(true);
    assert_eq!(t, once, "on again moves nothing");
    t.sprint_layout(false);
    assert_eq!(t, Table::default());
}

#[test]
fn sprints_layout_leaves_what_the_player_chose() {
    // (LS has a second input: it keeps it)
    let mut t = file("pad_ls=7,17\n");
    t.sprint_layout(true);
    assert_eq!((t.pad(SPRINT, 0), t.pad(LS, 0), t.pad(LS, 1)), (LSTICK, PADDLE, -1));
    t.sprint_layout(false);
    assert_eq!((t.pad(SPRINT, 0), t.pad(LS, 0), t.pad(LS, 1)), (-1, LSTICK, PADDLE));

    let rebound = "key_b=66,0\nkey_x=16,0\npad_ls=8\npad_rs=7\n";
    let mut t = file(rebound);
    t.sprint_layout(true);
    assert_eq!(t, file(rebound), "B, Shift and the press rebound: all kept");

    // (V already Y's: B keeps Shift, Sprint gets no key, the press still)
    let mut t = file("key_y=1,86\n");
    t.sprint_layout(true);
    assert_eq!((t.key(B, 0), t.key(Y, 1), t.key(SPRINT, 0), t.pad(SPRINT, 0)), (SHIFT, key(b'V'), 0, LSTICK));

    let own = "key_sprint=71,0\npad_sprint=18\n";
    let mut t = file(own);
    t.sprint_layout(true);
    t.sprint_layout(false);
    assert_eq!(t, file(own), "Sprint bound by the player");
}

#[test]
fn turning_sprint_off_keeps_later_edits() {
    // (the same input chosen again: it is the player's from then on)
    let mut t = Table::default();
    t.sprint_layout(true);
    t.set(Set::Key, SPRINT, 0, SHIFT);
    t.set(Set::Pad, SPRINT, 0, LSTICK);
    let mut t = restarted(&t);
    t.sprint_layout(false);
    assert_eq!((t.key(SPRINT, 0), t.pad(SPRINT, 0)), (SHIFT, LSTICK));

    // (B's V and LS's input rebound: left as they are)
    let mut t = Table::default();
    t.sprint_layout(true);
    t.set(Set::Key, B, 0, key(b'V'));
    t.set(Set::Pad, LS, 0, PADDLE);
    t.sprint_layout(false);
    assert_eq!((t.key(SPRINT, 0), t.key(B, 0)), (0, key(b'V')));
    assert_eq!((t.pad(SPRINT, 0), t.pad(LS, 0)), (LSTICK, PADDLE));

    // (Sprint's key rebound: B, left alone, goes back to the now free Shift)
    let mut t = Table::default();
    t.sprint_layout(true);
    t.set(Set::Key, SPRINT, 0, key(b'G'));
    t.sprint_layout(false);
    assert_eq!((t.key(SPRINT, 0), t.key(B, 0), t.pad(LS, 0)), (key(b'G'), SHIFT, LSTICK));

    // (... unless the player gave Shift to X since)
    let mut t = Table::default();
    t.sprint_layout(true);
    t.set(Set::Key, SPRINT, 0, key(b'G'));
    t.set(Set::Key, X, 1, SHIFT);
    t.sprint_layout(false);
    assert_eq!((t.key(B, 0), t.key(X, 1)), (key(b'V'), SHIFT));
}

#[test]
fn the_files_lines_are_read_over_the_defaults() {
    let t = file("key_move_up=90,0\npad_move_up=0\npad_a=1,17\npad_b=0\npad_x=3,99\n");
    assert_eq!(t.key(MOVE_UP, 0), key(b'Z'));
    assert_eq!(t.pad(MOVE_UP, 0), -1, "no gamepad input for a keys-only control");
    assert_eq!((t.pad(A, 0), t.pad(A, 1)), (EAST, PADDLE));
    assert_eq!(t.pad(B, 1), -1, "an old one-value line");
    assert_eq!(t.pad(X, 1), -1, "an input past the pad's");
    assert_eq!(t.key(PLUS, 0), 9);
    // (a file from before Walk that gave Caps Lock away: Walk has no key)
    let (t, taken) = Table::from_lines(|k| (k == "key_a").then(|| "20,0".to_owned()));
    assert!(taken && t.key(WALK, 0) == 0);
}

#[test]
fn a_number_too_long_to_hold_is_no_input() {
    let long = "9".repeat(40);
    let t = file(&format!("pad_a={long}\nkey_a={long},{long}\nsprint_auto_bind={long}\n"));
    assert_eq!((t.pad(A, 0), t.key(A, 0), t.key(A, 1), t.sprint_auto()), (-1, 0, 0, 0));
}

#[test]
fn a_gamepad_input_trades_places_and_leaves_no_button_without_one() {
    let mut t = file("pad_a=1,17\n");
    t.set(Set::Pad, B, 1, PADDLE);
    assert_eq!((t.pad(A, 1), t.pad(B, 1)), (-1, PADDLE));
    t.set(Set::Pad, B, 1, -1);
    t.set(Set::Pad, A, 1, PADDLE);
    let y = t.pad(Y, 0);
    t.set(Set::Pad, B, 1, y);
    assert_eq!((t.pad(B, 1), t.pad(Y, 0)), (-1, y), "another's only input into an empty slot: refused");
    t.set(Set::Pad, B, 1, EAST);
    assert_eq!((t.pad(B, 1), t.pad(A, 0), t.pad(A, 1)), (EAST, PADDLE, -1));
    t.set(Set::Pad, CAM_UP, 0, SOUTH);
    assert_eq!(t.pad(CAM_UP, 0), -1);
}

#[test]
fn a_key_is_taken_from_the_others_but_not_by_notes_or_the_hud() {
    let mut t = Table::default();
    t.set(Set::Key, CAM_UP, 0, key(b'E'));
    assert_eq!((t.key(A, 0), t.key(CAM_UP, 0)), (0, key(b'E')));
    t.set(Set::Key, NOTE_L, 0, key(b'E'));
    t.set(Set::Key, HUD, 0, key(b'E'));
    assert_eq!(t.key(CAM_UP, 0), key(b'E'));
    t.set(Set::Key, NOTE_L, 1, 1);
    assert_eq!(t.key(NOTE_L, 1), 0, "a note is never a mouse button");
}

#[test]
fn defaults_and_one_controls_reset() {
    let mut t = Table::default();
    assert!((0..N).all(|i| t.is_default(i, false, false)));
    assert!(t.is_default(N, false, false));
    t.set(Set::Pad, A, 1, PADDLE);
    assert!(!t.is_default(A, false, false));
    assert!(!t.is_default(SPRINT, true, false), "Sprint on: Shift and the left stick, not yet bound");
    t.set(Set::Pad, ZL, 1, LPADDLE);
    t.set(Set::Key, ZL, 0, key(b'Q'));
    t.set(Set::Key, ZL, 1, 0);
    t.set(Set::Key, R, 0, key(b'P'));
    t.reset(ZL, false, false);
    assert!(t.is_default(ZL, false, false) && !t.is_default(R, false, false));
    t.reset(N, false, false);
    assert_eq!(t.key(R, 0), key(b'P'));

    t.apply_preset(1);
    t.set(Set::Key, A, 0, key(b'Q'));
    t.reset(A, false, true);
    assert!(t.is_default(A, false, true));
    assert_eq!(t.pad(A, 0), pad::SOUTH);
    assert_eq!(t.pad(B, 0), pad::EAST);
}

#[test]
fn reset_all_lays_sprint_out_again_while_it_is_on() {
    let mut t = file("key_a=80,0\n");
    t.reset_all(false);
    assert_eq!(t, Table::default());
    t.reset_all(true);
    assert_eq!((t.key(SPRINT, 0), t.pad(SPRINT, 0)), (SHIFT, LSTICK));
}

#[test]
fn a_rebind_asks_before_it_takes_an_input() {
    let mut t = Table::default();
    let bit = |c: usize| 1u64 << c;
    assert_eq!(t.rebind(Set::Key, X, 0, key(b'E'), 0), (false, bit(A)));
    assert_eq!((t.key(X, 0), t.key(A, 0)), (0x20, key(b'E')));
    t.set(Set::Key, Y, 0, key(b'E'));
    assert_eq!(t.rebind(Set::Key, X, 0, key(b'E'), bit(A)), (false, bit(Y)));
    assert!(t.rebind(Set::Key, X, 0, key(b'E'), bit(Y)).0);
    assert_eq!((t.key(X, 0), t.key(Y, 0)), (key(b'E'), 0));

    t.set(Set::Pad, A, 1, PADDLE);
    assert_eq!(t.rebind(Set::Pad, X, 0, EAST, 0), (false, bit(A)));
    assert_eq!((t.pad(X, 0), t.pad(A, 0)), (NORTH, EAST));
    assert!(t.rebind(Set::Pad, X, 0, EAST, bit(A)).0);
    assert_eq!((t.pad(X, 0), t.pad(A, 0), t.pad(A, 1)), (EAST, PADDLE, -1));
    let (done, conflicts) = t.rebind(Set::Pad, Y, 1, EAST, 0);
    assert!(!done);
    assert!(t.rebind(Set::Pad, Y, 1, EAST, conflicts).0);
    assert_eq!((t.pad(Y, 1), t.pad(X, 0)), (EAST, -1));
    assert_eq!(t.rebind(Set::Pad, NOTE_L, 0, EAST, 0), (true, 0));
    assert_eq!(t.pad(Y, 1), EAST);
}

#[test]
fn a_swap_gives_each_control_the_old_input_and_a_probe_changes_nothing() {
    let mut t = Table::default();
    let before = t.clone();
    assert_eq!(t.rebind(Set::Key, X, 0, key(b'E'), REBIND_PROBE), (false, 1 << A));
    assert_eq!(t, before);
    assert!(t.rebind(Set::Key, X, 0, key(b'E'), (1 << A) | REBIND_SWAP | REBIND_ONE_KEY).0);
    assert_eq!((t.key(X, 0), t.key(A, 0)), (key(b'E'), 0x20));
    assert!(t.rebind(Set::Pad, RS, 0, LSTICK, (1 << LS) | REBIND_SWAP).0);
    assert_eq!((t.pad(RS, 0), t.pad(LS, 0)), (LSTICK, RSTICK));
}

#[test]
fn each_layout_preset_gives_the_faces_also_after_one_was_cleared() {
    let want = [[EAST, SOUTH, NORTH, 2], [SOUTH, EAST, 2, NORTH], [SOUTH, EAST, NORTH, 2]];
    let faces = [A, B, X, Y];
    for from in 0..3 {
        for cleared in faces {
            for preset in 0..3 {
                let mut t = Table::default();
                t.apply_preset(from);
                t.set(Set::Pad, cleared, 0, -1);
                t.apply_preset(preset);
                let want = want[usize::try_from(preset).unwrap_or(0)];
                assert_eq!(faces.map(|f| t.pad(f, 0)), want, "from {from}, {cleared} cleared, {preset}");
                assert_eq!(t.detect_preset(0, preset), preset);
            }
        }
    }
    // (South ZL's only input and A cleared: Xbox / PC cannot give A South)
    let mut t = Table::default();
    t.set(Set::Pad, ZL, 0, SOUTH);
    t.set(Set::Pad, A, 0, -1);
    t.apply_preset(1);
    assert_eq!((t.pad(ZL, 0), t.detect_preset(0, 1)), (SOUTH, 4));
}

#[test]
fn the_switch_2_pro_preset_gives_every_button_the_pads_own() {
    for from in 0..3 {
        for cleared in 0..SWITCH_N {
            let mut t = Table::default();
            t.apply_preset(from);
            t.set(Set::Pad, cleared, 0, -1);
            t.apply_preset(3);
            assert!((0..SWITCH_N).all(|i| t.pad(i, 0) == PAD_DEFAULT[i]), "from {from}, {cleared} cleared");
            assert_eq!((t.detect_preset(1, 3), t.detect_preset(1, 0), t.detect_preset(0, 3)), (3, 0, 0));
        }
    }
    let mut t = Table::default();
    t.set(Set::Pad, A, 1, PADDLE);
    t.apply_preset(1);
    assert_eq!((t.pad(A, 1), t.detect_preset(0, 1)), (PADDLE, 1), "second inputs kept");
    assert_eq!((ZR, t.pad(ZR, 0)), (9, 16));
}

#[test]
fn plus_is_tab_alone_by_default_and_a_files_own_choice_is_kept() {
    // (#1992: Enter, which controller software sends for a pad's A, is not Plus; an older file's Tab and Enter is moved
    // before the table reads it, longshot-game's migrate_controls)
    let t = Table::default();
    assert_eq!((t.key(PLUS, 0), t.key(PLUS, 1)), (9, 0));
    assert_eq!(file("key_plus=13,0\n").key(PLUS, 0), 13);
}

#[test]
fn the_note_controls_start_unset_and_share_inputs() {
    let mut t = Table::default();
    assert!((NOTE_L..=28).all(|i| t.key(i, 0) == 0 && t.pad(i, 0) == -1));
    t.set(Set::Key, B, 0, key(b'V'));
    t.set(Set::Key, 26, 0, key(b'V'));
    assert_eq!((t.key(B, 0), t.key(26, 0)), (key(b'V'), key(b'V')));
    t.set(Set::Pad, NOTE_L, 0, EAST);
    assert_eq!(t.pad(A, 0), EAST, "a note takes nothing");
    t.set(Set::Pad, B, 0, EAST);
    assert_eq!(t.pad(NOTE_L, 0), EAST, "and nothing is taken from it");
}

const MOVE_LEFT: usize = 18;
const L: usize = 6;
const MINUS: usize = 11;

#[test]
fn each_keyboard_layout_puts_every_default_key_at_its_us_place() {
    // (by the US letter A to Z: each keyboard's key at that place, as Windows names it)
    const ROWS: [&str; KEYBOARDS] = [
        "QWERTYUIOP ASDFGHJKL ZXCVBNM",
        "AZERTYUIOP QSDFGHJKL WXCVBNM",
        "QWERTZUIOP ASDFGHJKL YXCVBNM",
        "',.PYFGCRL AOEUIDHTN ;QJKXBM",
        "QWFPGJLUY; ARSTDHNEI ZXCVBKM",
    ];
    let us = ROWS[0].bytes().filter(|c| *c != b' ');
    let oem = |c: u8| match c {
        b'\'' => 0xDE,
        b',' => 0xBC,
        b'.' => 0xBE,
        b';' => 0xBA,
        c => c,
    };
    for (keyboard, row) in ROWS.iter().enumerate() {
        let theirs: Vec<u8> = row.bytes().filter(|c| *c != b' ').map(oem).collect();
        for (place, code) in us.clone().zip(theirs) {
            assert_eq!(key_on(keyboard, place), code, "keyboard {keyboard}, the US {}", place as char);
        }
        let all: std::collections::BTreeSet<u8> = (b'A'..=b'Z').map(|c| key_on(keyboard, c)).collect();
        assert_eq!(all.len(), 26, "keyboard {keyboard}: two places, one key");
    }
}

#[test]
fn azerty_moves_wasd_to_zqsd_and_keeps_a_key_the_player_chose() {
    let mut t = Table::default();
    t.set(Set::Key, X, 0, key(b'G'));
    t.set_keyboard(1, false);
    let moves = [16, 17, 18, 19].map(|i| t.key(i, 0));
    assert_eq!(moves, b"ZSQD".map(key));
    assert_eq!((t.key(L, 0), t.key(ZL, 0), t.key(MINUS, 0)), (key(b'A'), key(b'W'), key(b'M')));
    assert_eq!(t.key(X, 0), key(b'G'), "the player's own key stays");
    assert!((0..N).filter(|&i| i != X).all(|i| t.is_default(i, false, false)), "the rest is AZERTY's defaults");
    let again = restarted(&t);
    assert_eq!((again.keyboard(), again.key(MOVE_UP, 0)), (1, key(b'Z')), "kept over a restart");
    t.set_keyboard(0, false);
    assert_eq!(t.key(MOVE_UP, 0), key(b'W'), "QWERTY again");
    assert_eq!(t.key(X, 0), key(b'G'));
}

#[test]
fn a_default_whose_new_key_the_player_took_is_left_empty() {
    let mut t = Table::default();
    t.set(Set::Key, X, 0, key(b'Q')); // (L's Q taken: L has no key)
    t.set_keyboard(1, false);
    assert_eq!((t.key(X, 0), t.key(MOVE_LEFT, 0)), (key(b'Q'), 0), "AZERTY's Q is the player's X");
    assert_eq!(t.key(L, 0), 0, "L had lost its key to X");
}

#[test]
fn a_note_sharing_the_new_key_does_not_empty_the_default() {
    let mut t = Table::default();
    t.set(Set::Key, NOTE_L, 0, key(b'Q')); // (a note shares its key with the rest)
    t.set_keyboard(1, false);
    assert_eq!((t.key(NOTE_L, 0), t.key(MOVE_LEFT, 0)), (key(b'Q'), key(b'Q')), "AZERTY's Q is both");
}

#[test]
fn reset_and_sprint_follow_the_keyboard() {
    let mut t = Table::default();
    t.set_keyboard(3, false);
    t.sprint_layout(true);
    assert_eq!(t.key(B, 0), key(b'K'), "Dvorak's key at the US V");
    assert_eq!(t.key(MOVE_UP, 0), 0xBC);
    t.set(Set::Key, MOVE_UP, 0, key(b'W'));
    t.reset_all(true);
    assert_eq!((t.keyboard(), t.key(MOVE_UP, 0), t.key(B, 0)), (3, 0xBC, key(b'K')));
    t.set_keyboard(4, true);
    assert_eq!((t.key(MOVE_UP, 0), t.key(B, 0), t.key(SPRINT, 0)), (key(b'W'), key(b'V'), SHIFT));
    assert!((0..N).all(|i| t.is_default(i, true, false)), "Colemak's defaults, Sprint on");
}

#[test]
fn a_default_a_layout_left_empty_comes_back_when_the_collision_goes_away() {
    let mut t = Table::default();
    t.set(Set::Key, X, 0, key(b'Q')); // (L's Q taken: L has no key)
    t.set_keyboard(1, false);
    assert_eq!(t.key(MOVE_LEFT, 0), 0, "AZERTY's Q is the player's X");
    let kept = restarted(&t);
    assert_eq!(kept.key(MOVE_LEFT, 0), 0, "still empty over a restart");
    t.set_keyboard(0, false);
    assert_eq!((t.key(MOVE_LEFT, 0), t.key(X, 0)), (key(b'A'), key(b'Q')), "QWERTY's A is free: given back");
    let mut again = kept;
    again.set_keyboard(0, false);
    assert_eq!(again.key(MOVE_LEFT, 0), key(b'A'), "given back after a restart too");
}

#[test]
fn a_slot_the_player_emptied_is_not_given_back_by_a_layout() {
    let mut t = Table::default();
    t.set(Set::Key, X, 0, key(b'Q'));
    t.set_keyboard(1, false);
    t.set(Set::Key, MOVE_LEFT, 0, key(b'G')); // (the player binds it, then clears it)
    t.set(Set::Key, MOVE_LEFT, 0, 0);
    t.set_keyboard(0, false);
    assert_eq!(t.key(MOVE_LEFT, 0), 0, "the player's own empty slot stays empty");
}

#[test]
fn b_on_v_the_player_chose_stays_on_v() {
    let mut t = Table::default();
    t.set(Set::Pad, SPRINT, 0, -1);
    t.set(Set::Key, SPRINT, 0, SHIFT); // (Shift is Sprint's: B's default is V)
    t.set(Set::Key, B, 0, key(b'V'));
    assert_eq!(t.sprint_auto(), 0, "Sprint's layout did not put B on V");
    t.set_keyboard(3, true);
    assert_eq!(t.key(B, 0), key(b'V'), "the player's V stays on Dvorak");
}

#[test]
fn only_the_note_controls_take_the_right_sticks_ways() {
    let mut t = Table::default();
    let ways = pad::RS_UP..=pad::RS_RIGHT;
    for (i, way) in (NOTE_L + 1..=28).zip(ways.clone()) {
        t.set(Set::Pad, i, 0, way);
        assert_eq!(t.pad(i, 0), way, "note {i}");
    }
    assert_eq!(t.rebind(Set::Pad, NOTE_L, 1, pad::RS_DOWN, 0), (true, 0), "a note and its way, shared");
    assert_eq!(t.pad(NOTE_L, 1), pad::RS_DOWN);
    let r = t.pad(R, 0);
    t.set(Set::Pad, R, 0, pad::RS_UP);
    assert_eq!(t.pad(R, 0), r, "a Switch button takes no way");
    assert_eq!(t.rebind(Set::Pad, R, 0, pad::RS_UP, 0), (false, 0));
    assert_eq!(t.rebind(Set::Pad, SPRINT, 1, pad::RS_UP, 0), (false, 0));
    for code in [21, 25, 30] {
        assert_eq!(t.rebind(Set::Pad, NOTE_L, 0, code, 0), (false, 0), "{code}: no input a note takes");
    }
    let back = restarted(&t);
    assert_eq!((25..=28).map(|i| back.pad(i, 0)).collect::<Vec<_>>(), ways.clone().collect::<Vec<_>>());
    assert_eq!(back.pad(NOTE_L, 1), pad::RS_DOWN);
    assert_eq!(file(&format!("pad_r={}", pad::RS_UP)).pad(R, 0), -1, "a file's way on a Switch button: none");
    assert!(ways.clone().all(|w| pad_takes(NOTE_L, w) && !pad_takes(R, w) && !pad_takes(SPRINT, w)));
}

#[test]
fn the_faces_are_where_the_games_a_b_x_y_are() {
    let mut t = Table::default();
    assert_eq!(t.faces(), chord::NINTENDO_FACES);
    t.apply_preset(1);
    assert_eq!(t.faces(), [1 << SOUTH, 1 << EAST, 1 << 2, 1 << NORTH], "Xbox / PC");
    let slots = |control: usize, slot: usize| match (control, slot) {
        (A, 1) => NORTH,
        (Y, 0) => 2,
        (Y, 1) => 18,
        _ => -1,
    };
    assert_eq!(faces_of(slots), [1 << NORTH, 0, 0, 1 << 2 | 1 << 18], "a face's both inputs, either slot");
}

#[test]
fn the_hud_shortcut_s_button_presses_no_control_as_in_play() {
    let mut t = Table::default();
    let a = t.binding(Set::Pad, A, 0);
    let raw = 1u32 << a;
    assert_eq!(t.controls_pressed(raw), 1, "A's input: the game's A");
    // (the Toggle HUD shortcut on that input: it owns it, the game reads no A from it)
    t.set(Set::Pad, HUD, 0, a);
    assert_eq!(t.binding(Set::Pad, A, 0), a, "A keeps it in the table");
    assert_eq!(t.controls_pressed(raw), 0);
}

#[test]
fn the_in_play_layout_moves_no_other_control() {
    for preset in 0..=3 {
        let mut before = Table::default();
        before.apply_preset(preset);
        let mut t = before.clone();
        t.apply_in_play(1);
        assert_eq!(t.detect_in_play(), 1);
        assert!((0..ACT_FIRST).all(|i| t.pad(i, 0) == before.pad(i, 0) && t.key(i, 0) == before.key(i, 0)));
        assert_eq!(restarted(&t), t, "kept over a restart");
        // (a Layout preset chosen after it leaves it, and no In play layout undoes it)
        t.apply_preset(1);
        assert_eq!(t.detect_in_play(), 1);
        t.apply_preset(preset);
        t.apply_in_play(0);
        assert_eq!(t, before);
    }
}

#[test]
fn each_in_play_layout_is_its_own() {
    let mut t = Table::default();
    for (layout, inputs) in
        [(3, [EAST, SOUTH, pad::WEST, NORTH, SOUTH, SOUTH]), (1, [SOUTH, EAST, pad::WEST, NORTH, SOUTH, NORTH])]
    {
        t.apply_in_play(layout);
        assert_eq!((ACT_FIRST..=ACT_LAST).map(|i| t.pad(i, 0)).collect::<Vec<_>>(), inputs, "{layout}");
        assert_eq!(t.detect_in_play(), layout);
        assert_eq!(restarted(&t).detect_in_play(), layout, "kept over a restart");
    }
    let before = t.clone();
    t.apply_in_play(2);
    assert_eq!(t, before, "Custom binds nothing");
}

#[test]
fn an_in_play_control_shares_its_input() {
    let mut t = Table::default();
    let (a, b) = (t.pad(A, 0), t.key(B, 0));
    t.set(Set::Pad, ACT_FIRST, 0, a);
    t.set(Set::Key, ACT_FIRST, 0, b);
    t.set(Set::Key, ACT_LAST, 0, b);
    assert_eq!((t.pad(A, 0), t.key(B, 0)), (a, b), "the Switch's buttons keep theirs");
    assert_eq!((t.pad(ACT_FIRST, 0), t.key(ACT_FIRST, 0), t.key(ACT_LAST, 0)), (a, b, b));
    assert_eq!(t.detect_in_play(), 2, "Custom");
    t.set(Set::Key, ACT_FIRST, 1, 1);
    assert_eq!(t.key(ACT_FIRST, 1), 0, "never a mouse click");
    t.set(Set::Pad, ACT_FIRST, 0, -1);
    assert_eq!(t.detect_in_play(), 2, "keys alone: Custom too");
    t.apply_in_play(0);
    assert_eq!(t, Table::default(), "the game's layout clears the keys");
}

#[test]
fn an_in_play_control_s_prompt_is_the_face_on_its_input() {
    let mut t = Table::default();
    assert_eq!(t.slots().act_faces(false)[0], None);
    t.apply_in_play(1);
    // (Nintendo: the bottom button is the game's B; Xbox / PC: its A)
    assert_eq!(t.slots().act_faces(false)[0], Some(B));
    t.apply_preset(1);
    assert_eq!(t.slots().act_faces(false)[0], Some(A));
    assert_eq!(t.slots().act_inputs(false), [0, 1, 2, 3, 0, 3].map(Some));
    assert_eq!((t.slots().act_inputs(true), t.slots().act_faces(true)), ([None; 6], [None; 6]), "no key bound");
    assert_eq!(t.slots().act_faces(false), [A, B, X, Y, A, Y].map(Some));
}

#[test]
fn an_in_play_control_in_the_file_is_no_mouse_click_and_has_no_line_until_it_is_set() {
    let t = file("key_act_jump=1,74\nkey_a=1\n");
    assert_eq!((t.key(ACT_FIRST, 0), t.key(ACT_FIRST, 1), t.key(A, 0)), (0, 74, 1));
    let mut t = Table::default();
    let act =
        |t: &Table| t.lines().into_iter().filter(|(k, v)| k.contains("_act_") && !v.is_empty()).collect::<Vec<_>>();
    assert_eq!(act(&t), []);
    t.set(Set::Pad, ACT_FIRST, 0, 9);
    assert_eq!(act(&t), [("pad_act_jump".to_owned(), "9".to_owned())]);
    let empty = file("pad_act_jump=\nkey_act_jump=\n");
    assert_eq!(empty, Table::default(), "taken away again");
}

#[test]
fn a_games_own_keys_stand_in_for_the_named_controls_alone() {
    let keys = keys_with([("r", [b'R', vk::LBUTTON]), ("y", [b'V', 0]), ("nothing", [b'N', 0])].into_iter());
    assert_eq!((keys[R], keys[Y]), ([b'R', vk::LBUTTON], [b'V', 0]));
    assert!((0..N).filter(|i| ![R, Y].contains(i)).all(|i| keys[i] == KEY_DEFAULT[i]));
}

// ---- Hold and button combos: the rules beside a slot's input, and the host's reads (press.rs) ----

use super::press::{GAP_TICKS, LONG_TICKS, Mode, Press, TAP_TICKS};

/// The gamepad's shoulder inputs (`HOS_PAD_*`): L and R's, ZL's and ZR's by default.
const SHOULDER_L: i32 = 9;
const TRIGGER_L: i32 = 15;
const TRIGGER_R: i32 = 16;
const WEST: i32 = pad::WEST;

fn long() -> Rule {
    Rule { with: None, long: true }
}

fn with(input: i32) -> Rule {
    Rule { with: u8::try_from(input).ok(), long: false }
}

fn bit(i: usize) -> u64 {
    1 << i
}

#[test]
fn a_file_without_rules_writes_no_rule_lines_and_its_input_lines_as_before() {
    let t = Table::default();
    assert!(!t.ruled());
    assert!(
        t.lines().iter().filter(|(k, _)| k.starts_with("with_") || k.starts_with("long_")).all(|(_, v)| v.is_empty()),
        "no line for a control with no rule: a file stays byte for byte as it was"
    );
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, with(TRIGGER_L), 0).0);
    let lines = t.lines();
    let line = |k: &str| lines.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(line("pad_x"), Some("3"), "the input's own line is as an older build reads it (atoi)");
    assert_eq!(line("with_x"), Some("15,-1,0,0"));
    assert_eq!(line("long_x"), Some("0,0,0,0"));
    assert_eq!(line("with_a"), Some(""));
    assert_eq!(restarted(&t), t, "the rule over a restart");
}

#[test]
fn rules_are_read_from_their_lines_where_they_mean_something() {
    let t = file("with_x=15,-1,16,0\nlong_x=0,1,0,1\nlong_a=1,1,1,1\nwith_b=0,0,0,0\nwith_walk=1,1,1,1\nlong_ls=1\n");
    assert_eq!(t.rule(Set::Pad, X, 0), with(TRIGGER_L));
    assert_eq!(t.rule(Set::Key, X, 0), with(16), "a key's modifier is its code: 16 Shift");
    assert_eq!(t.rule(Set::Pad, X, 1), long(), "a rule on an empty slot waits for its input");
    assert_eq!(t.rule(Set::Key, X, 1), long());
    assert_eq!((t.rule(Set::Pad, A, 0), t.rule(Set::Key, A, 0), t.rule(Set::Pad, A, 1)), (long(), long(), long()));
    assert_eq!(t.rule(Set::Pad, B, 0), Rule::default(), "B's own input as its modifier is none");
    assert_eq!(t.rule(Set::Key, WALK, 0), Rule::default(), "Walk takes no rules");
    assert_eq!(t.rule(Set::Pad, LS, 0), long(), "a short line: the slots it names");
}

#[test]
fn a_rebind_compares_the_input_the_modifier_and_the_mode_together() {
    let mut t = Table::default();
    assert_eq!(t.rebind(Set::Pad, X, 1, EAST, 0), (false, bit(A)), "A's press of its input");
    // (Hold first, on X's empty slot, then A's input: a binding of its own, beside A's press)
    assert_eq!(t.rebind_rule(Set::Pad, X, 1, long(), 0), (true, 0));
    assert_eq!(t.rebind(Set::Pad, X, 1, EAST, 0), (true, 0), "a Hold of A's input is another binding");
    assert_eq!((t.pad(A, 0), t.pad(X, 1), t.rule(Set::Pad, X, 1)), (EAST, EAST, long()));
    // (another Hold of it is taken: asked first, then swapped)
    assert!(t.rebind_rule(Set::Pad, Y, 0, long(), 0).0);
    assert_eq!(t.rebind(Set::Pad, Y, 0, EAST, 0), (false, bit(X)));
    assert!(t.rebind(Set::Pad, Y, 0, EAST, bit(X) | REBIND_SWAP).0);
    assert_eq!((t.pad(X, 1), t.rule(Set::Pad, X, 1), t.pad(Y, 0)), (WEST, long(), EAST), "X has Y's old Hold");
    // (a chord with ZL's trigger: its own binding, and the same chord again is taken)
    assert!(t.rebind_rule(Set::Pad, B, 0, with(TRIGGER_L), 0).0);
    assert_eq!((t.pad(B, 0), t.pad(ZL, 0)), (SOUTH, TRIGGER_L), "ZL keeps its own press of the trigger");
    assert_eq!(t.rebind_rule(Set::Pad, R, 0, with(TRIGGER_L), REBIND_PROBE), (true, 0), "R's input with ZL: free");
    assert!(t.rebind(Set::Pad, R, 0, SOUTH, 0).0, "R takes B's input, and the chord stays B's");
    assert_eq!((t.pad(R, 0), t.pad(B, 0), t.rule(Set::Pad, B, 0)), (SOUTH, SOUTH, with(TRIGGER_L)));
    assert_eq!(t.rebind_rule(Set::Pad, R, 0, with(TRIGGER_L), 0), (false, bit(B)), "R's chord is B's already");
    // (a modifier is another input, of the same set)
    assert_eq!(t.rebind_rule(Set::Pad, B, 0, with(SOUTH), 0), (false, 0));
    assert_eq!(t.rebind_rule(Set::Pad, B, 0, with(PAD_N), 0), (false, 0));
    assert_eq!(t.rebind_rule(Set::Key, A, 0, with(0x01), 0), (true, 0), "a mouse button can be a key's");
}

#[test]
fn a_control_without_rules_shares_no_input_with_a_rule() {
    // (Move forward's key goes down whatever is held with it: W with Shift is still W for it)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Key, A, 0, with(SHIFT), 0).0);
    assert_eq!(t.rebind(Set::Key, A, 0, key(b'W'), REBIND_ONE_KEY), (false, bit(MOVE_UP)));
    assert_eq!(t.rebind_rule(Set::Pad, NOTE_L, 0, long(), 0), (false, 0), "the notes take no rules");
    assert_eq!(t.rebind_rule(Set::Pad, HUD, 0, long(), 0), (false, 0), "nor does the HUD shortcut");
    assert!(t.rebind_rule(Set::Pad, SPRINT, 0, long(), 0).0, "Sprint is a button: it does, for the input to come");
    t.sprint_layout(true);
    assert_eq!((t.pad(SPRINT, 0), t.rule(Set::Pad, SPRINT, 0)), (LSTICK, long()));
}

#[test]
fn a_reset_and_the_defaults_clear_the_rules() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Key, A, 0, long(), 0).0);
    assert!(t.ruled() && !t.is_default(A, false, false));
    t.reset(A, false, false);
    assert!(!t.ruled() && t.is_default(A, false, false));
    assert!(t.rebind_rule(Set::Pad, B, 0, with(TRIGGER_L), 0).0);
    t.reset_all(false);
    assert_eq!(t, Table::default());
    // (an input taken from a slot takes its rule with it: the same binding, Space held)
    assert!(t.rebind_rule(Set::Key, X, 0, long(), 0).0);
    assert!(t.rebind_rule(Set::Key, Y, 0, long(), 0).0);
    t.set(Set::Key, Y, 0, key(b' '));
    assert_eq!((t.key(X, 0), t.rule(Set::Key, X, 0)), (0, Rule::default()));
}

/// A host's reads of one set, the bindings of `t`, one read a tick unless told.
struct Reads {
    press: Press,
    slots: Slots,
    read: u32,
}

impl Reads {
    fn new(set: Set, t: &Table) -> Self {
        Self { press: Press::new(set), slots: *t.slots(), read: 0 }
    }

    /// One read at tick `now` with `inputs` held.
    fn at(&mut self, now: i64, inputs: &[i32], mode: Mode) -> u64 {
        let mut held = [0u64; 4];
        for &c in inputs {
            let c = usize::try_from(c).expect("an input");
            held[c / 64] |= 1 << (c % 64);
        }
        self.read += 1;
        self.press.step(&self.slots, &held, now, self.read, mode)
    }

    /// Reads at each tick of `ticks` with `inputs` held: the ticks at which `control`'s slot `slot` was down.
    fn down(&mut self, ticks: std::ops::Range<i64>, inputs: &[i32], control: usize, slot: usize) -> Vec<i64> {
        ticks.filter(|&n| self.at(n, inputs, Mode::Play) >> (2 * control + slot) & 1 != 0).collect()
    }
}

#[test]
fn a_binding_on_an_input_with_no_rule_follows_it() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0); // (a rule elsewhere: the host steps the reads)
    let mut r = Reads::new(Set::Pad, &t);
    assert_eq!(r.down(0..5, &[SOUTH], B, 0), [0, 1, 2, 3, 4], "B's press at once, the whole time");
    assert_eq!(r.down(5..7, &[], B, 0), Vec::<i64>::new(), "and let go at once");
}

#[test]
fn a_long_press_delays_the_short_press_to_its_release() {
    // (A's input, East, as X's Hold)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert!(r.down(0..10, &[EAST], A, 0).is_empty(), "A waits while East is down");
    let short = r.down(10..30, &[], A, 0);
    assert_eq!(short, (10..10 + TAP_TICKS).collect::<Vec<_>>(), "a short press: A at the release, for a tap");
    let held = r.down(30..100, &[EAST], X, 0);
    assert_eq!(held.first(), Some(&(30 + LONG_TICKS)), "held: X once the Hold is reached");
    assert_eq!(held.len(), usize::try_from(100 - 30 - LONG_TICKS).expect("ticks"), "and X until let go");
    assert!(r.down(100..110, &[], A, 0).is_empty(), "a Hold gives no short one");
}

#[test]
fn a_waiting_input_pressed_again_at_once_keeps_its_tap() {
    // (East waits, X's Hold there: let go, then pressed again a tick later, A's tap is still given in full)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert!(r.down(0..5, &[EAST], A, 0).is_empty());
    assert_eq!(r.down(5..6, &[], A, 0), [5], "the tap starts at the release");
    let again = r.down(6..20, &[EAST], A, 0);
    assert_eq!(again, (6..5 + TAP_TICKS).collect::<Vec<_>>(), "pressed again: the tap runs its course, no more");
    assert_eq!(r.down(20..30, &[], A, 0), (20..20 + TAP_TICKS).collect::<Vec<_>>(), "the second press's own tap");
}

/// The runs of ticks in a row in `ticks`: each one's first and last.
fn runs(ticks: &[i64]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &n in ticks {
        match out.last_mut() {
            Some((_, last)) if *last + 1 == n => *last = n,
            _ => out.push((n, n)),
        }
    }
    out
}

#[test]
fn quick_presses_of_a_waiting_input_are_each_their_own() {
    // (East waits, X's Hold there. A game that counts presses, 30 reads a second, must see A down two ticks at least for
    //  each, and up two at least between them)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    // (A's presses with East let go at each tick of `releases`, pressed a tick before)
    let presses = |releases: &[i64]| {
        let mut r = Reads::new(Set::Pad, &t);
        let seen: Vec<i64> = (0..releases[releases.len() - 1] + 30)
            .filter(|n| {
                let held: &[i32] = if releases.contains(&(n + 1)) { &[EAST] } else { &[] };
                r.at(*n, held, Mode::Play) >> (2 * A) & 1 != 0
            })
            .collect();
        runs(&seen)
    };
    assert_eq!(presses(&[2]), [(2, 1 + TAP_TICKS)], "one press: a tap from its release");
    // (the second let go while the first is given, on the tick it ends, in the gap after it, and later)
    for second in 4..=14 {
        let seen = presses(&[2, second]);
        let [(first, end), (start, last)] = seen[..] else {
            panic!("let go at 2 and {second}: two presses, seen {seen:?}")
        };
        assert!(first == 2 && end > first, "let go at 2 and {second}: the first at once, two ticks at least: {seen:?}");
        assert!(start - end > GAP_TICKS, "let go at 2 and {second}: up {GAP_TICKS} ticks at least between: {seen:?}");
        assert!((second..=second + GAP_TICKS).contains(&start), "let go at {second}: then, or a gap later: {seen:?}");
        assert_eq!(last - start + 1, TAP_TICKS, "let go at {second}: a whole tap: {seen:?}");
    }
    // (ten in a row, 15 a second: the quickest a game at 30 reads a second can be given)
    let ten: Vec<i64> = (0..10).map(|i| 2 + 4 * i).collect();
    let seen = presses(&ten);
    assert_eq!(seen.len(), 10, "ten presses: {seen:?}");
    assert!(
        seen.iter().all(|(from, to)| to > from) && seen.windows(2).all(|w| w[1].0 - w[0].1 > GAP_TICKS),
        "{seen:?}"
    );
    // (quicker than that, a turbo button's 30 a second: every other one is given, and the last)
    let turbo: Vec<i64> = (0..20).map(|i| 2 + 2 * i).collect();
    let seen = presses(&turbo);
    assert_eq!(seen.len(), 11, "twenty presses at 30 a second: {seen:?}");
    assert!(
        seen.iter().all(|(from, to)| to > from) && seen.windows(2).all(|w| w[1].0 - w[0].1 > GAP_TICKS),
        "{seen:?}"
    );
    // (several reads in one tick: the first tap ended at tick 8, East pressed in a later read of it and let go at 9)
    let mut r = Reads::new(Set::Pad, &t);
    let mut seen = r.down(1..2, &[EAST], A, 0);
    seen.extend(r.down(2..9, &[], A, 0));
    seen.extend(r.down(8..9, &[EAST], A, 0));
    seen.extend(r.down(9..30, &[], A, 0));
    assert_eq!(runs(&seen), [(2, 7), (10, 9 + TAP_TICKS)], "up at ticks 8 and 9");
}

#[test]
fn the_mouse_wheel_takes_no_hold_whichever_is_set_first() {
    let wheel = 0x0E;
    // (the wheel first: Hold is refused, and the slot stays Press)
    let mut t = Table::default();
    assert!(t.rebind(Set::Key, X, 0, wheel, REBIND_ONE_KEY).0);
    assert_eq!(
        t.rebind_rule(Set::Key, X, 0, long(), 0),
        (false, 0),
        "Hold on the wheel is refused, no control asked about"
    );
    assert_eq!((t.key(X, 0), t.rule(Set::Key, X, 0)), (wheel, Rule::default()));
    // (Hold first, on a slot with a key and on an empty one: the notch bound there is a press)
    let mut t = Table::default();
    t.set(Set::Key, X, 1, 0);
    for slot in 0..2 {
        assert!(t.rebind_rule(Set::Key, X, slot, long(), 0).0);
        let code = wheel + i32::try_from(slot).expect("a slot");
        assert!(t.rebind(Set::Key, X, slot, code, REBIND_ONE_KEY).0);
        assert_eq!((t.key(X, slot), t.rule(Set::Key, X, slot)), (code, Rule::default()), "slot {slot}: Press");
    }
    assert_eq!(t.rebind_combo(Set::Key, Y, 0, wheel, long(), 0), (false, 0), "set together: refused");
    // (a combo with the wheel pressed second is fine; the wheel held first is not)
    assert!(t.rebind_combo(Set::Key, Y, 0, wheel, with(0x11), 0).0, "Ctrl held, then a notch");
    assert!(!t.rebind_combo(Set::Key, Y, 1, 0x52, with(wheel), 0).0, "a notch held, then R");
    // (a file that says so: read as Press, its modifier none)
    let t = file("key_x=14,82\nlong_x=0,0,1,1\nwith_x=-1,-1,0,15\n");
    assert_eq!((t.key(X, 0), t.rule(Set::Key, X, 0)), (wheel, Rule::default()));
    assert_eq!((t.key(X, 1), t.rule(Set::Key, X, 1)), (82, long()), "R beside it keeps its Hold");
    // (the same number is a gamepad's input too: its Hold is its own)
    let mut t = Table::default();
    assert!(t.rebind_combo(Set::Pad, X, 1, TRIGGER_L, long(), 0).0);
    assert_eq!(t.rule(Set::Pad, X, 1), long());
}

#[test]
fn a_game_hold_on_a_waiting_input_is_only_a_tap() {
    // (R, the shield, on the left shoulder with a Hold of ZR there: R no longer holds; the Hold does)
    let mut t = Table::default();
    assert!(t.rebind(Set::Pad, R, 0, SHOULDER_L, bit(6)).0);
    assert!(t.rebind_rule(Set::Pad, ZR, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, ZR, 0, SHOULDER_L, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    let mut shield = r.down(0..90, &[SHOULDER_L], R, 0);
    shield.extend(r.down(90..120, &[], R, 0));
    assert!(shield.is_empty(), "held past the Hold: R is never given");
    assert_eq!(r.down(120..125, &[SHOULDER_L], R, 0).len(), 0);
    assert_eq!(r.down(125..140, &[], R, 0).len(), usize::try_from(TAP_TICKS).expect("ticks"), "tapped: R as a tap");
}

#[test]
fn a_modifiers_own_press_waits_for_its_release_and_a_chord_uses_it() {
    // (B on South with ZL's trigger held: the trigger is a modifier, so ZL's own press of it waits)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, B, 0, with(TRIGGER_L), 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert!(r.down(0..5, &[TRIGGER_L], ZL, 0).is_empty(), "ZL waits while its trigger is down");
    assert_eq!(r.down(5..20, &[], ZL, 0).len(), usize::try_from(TAP_TICKS).expect("ticks"), "and comes at the release");
    // (the chord: the trigger, then South)
    assert!(r.at(20, &[TRIGGER_L], Mode::Play) == 0);
    let chord: Vec<_> = (21..30).filter(|&n| r.at(n, &[TRIGGER_L, SOUTH], Mode::Play) & 1 << (2 * B) != 0).collect();
    assert_eq!(chord.len(), 9, "B while South is down with the trigger held before it");
    assert!(r.down(30..60, &[], ZL, 0).is_empty(), "a modifier used gives no press of its own");
    // (South first, then the trigger: South's own press, which has no binding, and no chord)
    assert!(r.at(60, &[SOUTH], Mode::Play) == 0);
    assert!(r.down(61..70, &[SOUTH, TRIGGER_L], B, 0).is_empty(), "a modifier held after the input makes no chord");
}

#[test]
fn a_chord_can_wait_for_a_long_press_too() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Key, X, 0, Rule { with: Some(0x10), long: true }, 0).0); // (Shift + Space, held)
    assert!(t.rebind_rule(Set::Key, Y, 0, with(SHIFT), 0).0);
    assert!(t.rebind(Set::Key, Y, 0, key(b' '), REBIND_ONE_KEY).0); // (Shift + Space, pressed)
    let mut r = Reads::new(Set::Key, &t);
    let (space, shift) = (key(b' '), SHIFT);
    assert!(r.at(0, &[shift], Mode::Play) == 0);
    assert!(r.down(1..10, &[shift, space], Y, 0).is_empty());
    assert_eq!(r.down(10..20, &[shift], Y, 0).len(), usize::try_from(TAP_TICKS).expect("ticks"), "short: Y");
    let x = r.down(20..80, &[shift, space], X, 0);
    assert_eq!(x.first(), Some(&(20 + LONG_TICKS)), "long: X");
    assert!(r.down(80..90, &[], B, 0).is_empty(), "Shift, used, never gives B (Shift is B's)");
}

#[test]
fn the_ocarinas_notes_take_the_plain_bindings_at_once() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    let notes: Vec<_> = (0..50).filter(|&n| r.at(n, &[EAST], Mode::Notes) & 1 << (2 * A) != 0).collect();
    assert_eq!(notes.len(), 50, "while the ocarina waits for a note, A at once and held: its note");
    assert_eq!(r.at(50, &[EAST], Mode::Notes) & 1 << (2 * X), 0, "never the Hold");
    assert!(r.down(51..120, &[EAST], X, 0).is_empty(), "the ocarina put away: East held, its Hold never follows");
    assert!(r.down(120..130, &[], A, 0).is_empty(), "and its release gives no short press");
}

#[test]
fn the_games_clock_times_the_presses_not_the_reads() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    // (two reads a tick, then one every third tick: the Hold at the same tick of the game's)
    for every in [1, 3] {
        let mut r = Reads::new(Set::Pad, &t);
        let mut first = None;
        for n in (0..60).step_by(every) {
            for _ in 0..2 {
                if r.at(n, &[EAST], Mode::Play) & 1 << (2 * X) != 0 {
                    first = first.or(Some(n));
                }
            }
        }
        assert_eq!(first, Some(LONG_TICKS), "reads every {every} tick(s)");
    }
}

#[test]
fn after_the_menu_or_a_missed_read_what_is_held_waits_until_let_go() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert!(r.down(0..10, &[EAST], A, 0).is_empty());
    assert_eq!(r.at(10, &[EAST], Mode::Away), 0, "the Insert menu has the inputs");
    assert!(r.down(11..60, &[EAST], X, 0).is_empty(), "held through it: no Hold");
    assert!(r.down(60..70, &[], A, 0).is_empty(), "and no short press at its release");
    // (a read this set was not given: the window behind another one)
    assert!(r.down(70..75, &[EAST], A, 0).is_empty());
    r.read += 1;
    assert!(r.down(75..80, &[], A, 0).is_empty(), "the release after a missed read gives nothing");
    assert_eq!(r.down(80..85, &[SOUTH], B, 0).len(), 5, "a new press is the game's again");
}

#[test]
fn sprint_on_a_waiting_input_is_given_at_its_release() {
    let mut t = Table::default();
    t.sprint_layout(true); // (Sprint on the left stick's press)
    assert!(t.rebind_rule(Set::Pad, Y, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, Y, 0, LSTICK, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert!(r.down(0..10, &[LSTICK], SPRINT, 0).is_empty(), "Sprint waits for the release");
    assert_eq!(r.down(10..20, &[], SPRINT, 0).len(), usize::try_from(TAP_TICKS).expect("ticks"));
    assert_eq!(r.down(20..60, &[LSTICK], Y, 0).len(), usize::try_from(40 - LONG_TICKS).expect("ticks"));
}

#[test]
fn bindings_changed_start_the_reads_again() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert!(r.down(0..10, &[EAST], A, 0).is_empty());
    assert!(t.rebind(Set::Pad, Y, 0, SOUTH, bit(B)).0);
    r.slots = *t.slots();
    assert!(r.down(10..60, &[EAST], X, 0).is_empty(), "held through the change: waits until let go");
}

#[test]
fn a_button_with_only_a_rule_still_plays_its_note() {
    // (X only as a Hold of the top button: the ocarina out, the top button plays X at once)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert_ne!(r.at(0, &[NORTH], Mode::Notes) & 1 << (2 * X), 0);
}

#[test]
fn a_note_on_a_hold_does_not_press_the_chord_that_puts_the_ocarina_away() {
    // (A only as a Hold of the right button, and that button with the left stick's click is D-pad left, the ocarina's
    //  shortcut: the ocarina out, the right button is A's note alone, not D-pad left too)
    const DPAD_LEFT: usize = 12;
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, A, 0, long(), 0).0);
    assert!(t.rebind_rule(Set::Pad, DPAD_LEFT, 0, with(LSTICK), 0).0);
    assert!(t.rebind(Set::Pad, DPAD_LEFT, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    for n in 0..50 {
        assert_eq!(r.at(n, &[EAST], Mode::Notes), 1 << (2 * A), "tick {n}: A's note, and nothing that ends it");
    }
    // (that button with the shortcut alone: no note, and the ocarina stays out)
    assert!(t.rebind(Set::Pad, A, 0, NORTH, bit(X)).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert_eq!(r.at(0, &[EAST], Mode::Notes), 0, "the shortcut's second button alone: nothing");
}

#[test]
fn an_input_held_through_the_ocarinas_wait_and_play_stays_down_on_every_tick() {
    // (the song sheet's button, ZL with no rule, and one Hold elsewhere (Y's): held while the wait ends and begins
    //  again (the sheet opens, the wait ends), ZL stays down while it is held, as with no rule at all)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, Y, 0, long(), 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    let mut seen = Vec::new();
    for (ticks, mode) in [(0..20, Mode::Notes), (20..40, Mode::Play), (40..60, Mode::Notes), (60..80, Mode::Play)] {
        for n in ticks {
            seen.push((n, r.at(n, &[TRIGGER_L], mode)));
        }
    }
    let wrong: Vec<_> = seen.iter().filter(|(_, got)| *got != 1 << (2 * ZL)).collect();
    assert!(wrong.is_empty(), "expected ZL alone on each of ticks 0 to 79, seen otherwise at (tick, slots): {wrong:?}");
    assert!(r.down(80..90, &[], ZL, 0).is_empty(), "let go: up at once");
}

#[test]
fn zl_only_as_a_hold_still_opens_the_song_sheet_while_the_ocarina_waits() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, ZL, 0, long(), 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert_eq!(r.at(0, &[TRIGGER_L], Mode::Notes), 1 << (2 * ZL), "the left trigger in the wait: ZL at once");
}

#[test]
fn two_combos_on_one_button_play_one_note_the_one_whose_first_input_is_held() {
    // (the left button is X with ZL held first and Y with ZR held first, and nothing alone)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, Y, 0, with(TRIGGER_R), 0).0);
    assert!(t.rebind_rule(Set::Pad, X, 0, with(TRIGGER_L), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, WEST, 0).0);
    let notes = 1 << (2 * X) | 1 << (2 * Y);
    let mut r = Reads::new(Set::Pad, &t);
    assert_eq!(
        r.at(0, &[TRIGGER_R, WEST], Mode::Notes) & notes,
        1 << (2 * Y),
        "ZR held, then the left button: Y alone"
    );
    assert_eq!(
        r.at(1, &[TRIGGER_L, WEST], Mode::Notes) & notes,
        1 << (2 * X),
        "ZL held, then the left button: X alone"
    );
    assert_eq!(r.at(2, &[WEST], Mode::Notes) & notes, 1 << (2 * X), "neither held: one note, the first control's");
}

#[test]
fn a_note_held_as_the_ocarinas_wait_ends_gives_that_note_alone_until_let_go() {
    // (East is A and, held, X: the note A; held on as the song ends, A stays down as a plain button does, X's Hold does
    //  not follow, and the release gives no short press of A)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    for n in 0..10 {
        assert_eq!(r.at(n, &[EAST], Mode::Notes), 1 << (2 * A), "tick {n}: the note");
    }
    for n in 10..100 {
        assert_eq!(r.at(n, &[EAST], Mode::Play), 1 << (2 * A), "tick {n}: A held on, never X's Hold");
    }
    assert!(r.down(100..110, &[], A, 0).is_empty(), "let go: no short press");
    let hold = 40 - usize::try_from(LONG_TICKS).expect("ticks");
    assert_eq!(r.down(110..150, &[EAST], X, 0).len(), hold, "then a new press has its Hold");
}

#[test]
fn b_held_as_it_puts_the_ocarina_away_stays_down_and_is_no_modifier() {
    // (B on the bottom button, also the first of a combo for D-pad left with the right button: B held as the ocarina
    //  goes away stays down as with no rule, and the right button pressed then is its own, A, not the combo)
    const DPAD_LEFT: usize = 12;
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, DPAD_LEFT, 0, with(SOUTH), 0).0);
    assert!(t.rebind(Set::Pad, DPAD_LEFT, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    assert_eq!(r.at(0, &[SOUTH], Mode::Notes), 1 << (2 * B), "B in the wait: it puts the ocarina away");
    for n in 1..20 {
        assert_eq!(r.at(n, &[SOUTH], Mode::Play), 1 << (2 * B), "tick {n}: B held on");
    }
    for n in 20..30 {
        let b_and_a = 1 << (2 * B) | 1 << (2 * A);
        assert_eq!(r.at(n, &[SOUTH, EAST], Mode::Play), b_and_a, "tick {n}: B and A, not D-pad left");
    }
    assert!(r.down(30..40, &[], B, 0).is_empty(), "let go: B up, no short press");
}

#[test]
fn a_clock_that_goes_back_starts_the_reads_again() {
    // (the wall clock's ticks, then the game's, far lower: a tap must not last until the old tick)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 0, long(), 0).0);
    assert!(t.rebind(Set::Pad, X, 0, EAST, 0).0);
    let mut r = Reads::new(Set::Pad, &t);
    let wall = 1_000_000;
    assert!(r.down(wall..wall + 5, &[EAST], A, 0).is_empty());
    assert_eq!(r.down(wall + 5..wall + 6, &[], A, 0), [wall + 5], "the tap begins");
    assert!(r.down(100..110, &[], A, 0).is_empty(), "the game's clock: started again, the tap gone");
}

#[test]
fn sprints_layout_moves_rules_with_the_inputs_it_moves() {
    // (LS's second input, a paddle held long, becomes its first when Sprint takes the stick's press, and back)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, LS, 1, long(), 0).0);
    assert!(t.rebind(Set::Pad, LS, 1, PADDLE, 0).0);
    t.sprint_layout(true);
    assert_eq!((t.pad(LS, 0), t.rule(Set::Pad, LS, 0), t.rule(Set::Pad, LS, 1)), (PADDLE, long(), Rule::default()));
    assert_eq!((t.pad(SPRINT, 0), t.rule(Set::Pad, SPRINT, 0)), (LSTICK, Rule::default()));
    t.sprint_layout(false);
    assert_eq!((t.pad(LS, 0), t.rule(Set::Pad, LS, 0)), (LSTICK, Rule::default()));
    assert_eq!((t.pad(LS, 1), t.rule(Set::Pad, LS, 1)), (PADDLE, long()));
    // (the stick's press held long on LS is the player's: Sprint leaves it)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, LS, 0, long(), 0).0);
    t.sprint_layout(true);
    assert_eq!((t.pad(SPRINT, 0), t.pad(LS, 0)), (-1, LSTICK));
    // (Shift held first for E is in use: Sprint takes no Shift, which would make it wait)
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Key, A, 0, with(SHIFT), 0).0);
    t.set(Set::Key, B, 0, key(b'G'));
    t.sprint_layout(true);
    assert_eq!(t.key(SPRINT, 0), 0);
}

#[test]
fn a_rule_waiting_for_its_input_changes_nothing_yet() {
    let mut t = Table::default();
    assert!(t.rebind_rule(Set::Pad, X, 1, long(), 0).0);
    assert!(!t.ruled(), "no input in the slot: the host reads as before");
    assert_eq!(file("with_x=,,16,0\n").rule(Set::Pad, X, 0), Rule::default(), "an empty field is no modifier");
    // (a slot's input chosen as its own modifier: the modifier goes)
    assert!(t.rebind_rule(Set::Pad, B, 0, with(TRIGGER_L), 0).0);
    assert!(t.rebind(Set::Pad, B, 0, TRIGGER_L, bit(ZL)).0);
    assert_eq!((t.pad(B, 0), t.rule(Set::Pad, B, 0)), (TRIGGER_L, Rule::default()));
}
