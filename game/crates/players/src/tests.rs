use super::*;

fn pad(id: u32, product: u16) -> Pad {
    Pad { id, make: (0x57e, product), name: format!("Pad {id}"), pressed: false }
}

fn whose(s: &Seats) -> Vec<Option<usize>> {
    s.pads().map(|(_, p)| p).collect()
}

#[test]
fn a_game_for_one_never_divides_them() {
    let mut s = Seats::new(1);
    s.poll(&[pad(1, 1), pad(2, 2)]);
    s.divide(true);
    assert!(!s.divided());
    assert_eq!((s.player_of(1), s.player_of(2), s.there()), (Some(0), Some(0), 1));
    assert_eq!(s.ask(Ask { min: 1, max: 4 }), Some(1));
}

#[test]
fn until_a_game_asks_every_controller_is_player_ones() {
    let mut s = Seats::new(4);
    s.poll(&[pad(1, 1), pad(2, 2)]);
    assert_eq!((s.player_of(2), s.there(), s.count()), (Some(0), 1, 1));
    assert_eq!(s.ask(Ask { min: 2, max: 4 }), Some(2), "one each, in the order they came");
    assert_eq!((s.player_of(1), s.player_of(2), s.there()), (Some(0), Some(1), 3));
    assert_eq!(s.ask(Ask { min: 1, max: 1 }), Some(1), "alone again");
    assert_eq!((s.divided(), s.player_of(2)), (false, Some(0)));
}

#[test]
fn a_question_with_too_few_waits_for_its_answer() {
    let mut s = Seats::new(4);
    s.poll(&[pad(1, 1)]);
    assert_eq!(s.ask(Ask { min: 2, max: 2 }), None);
    assert_eq!(s.asked(), Some(Ask { min: 2, max: 2 }));
    assert!(!s.settle(true), "still too few");
    assert!(s.give(1, Some(1)), "the keyboard is player 1, the controller player 2");
    assert_eq!((s.answered(), s.answered(), s.asked()), (Some(2), None, None), "enough: answered");
}

#[test]
fn more_could_play_so_the_player_says_when_to_go_on() {
    let mut s = Seats::new(4);
    s.poll(&[pad(1, 1)]);
    assert_eq!(s.ask(Ask { min: 2, max: 4 }), None);
    s.poll(&[pad(1, 1), pad(2, 2)]);
    assert_eq!(s.answered(), None);
    assert!(s.settle(true));
    assert_eq!(s.answered(), Some(2));
}

#[test]
fn a_question_closed_is_no_players() {
    let mut s = Seats::new(4);
    s.ask(Ask { min: 3, max: 4 });
    assert!(s.settle(false));
    assert_eq!((s.answered(), s.divided()), (Some(0), false));
    assert!(!s.settle(false), "none is open");
}

#[test]
fn no_more_than_the_game_asks_for() {
    let mut s = Seats::new(4);
    s.poll(&[pad(1, 1), pad(2, 2), pad(3, 3)]);
    assert_eq!(s.ask(Ask { min: 1, max: 2 }), Some(2));
}

#[test]
fn a_controller_back_is_its_players_again() {
    let mut s = Seats::new(4);
    s.divide(true);
    s.poll(&[pad(1, 1), pad(2, 2), pad(3, 3)]);
    s.poll(&[pad(1, 1), pad(3, 3)]);
    assert_eq!(s.there(), 0b101);
    s.poll(&[pad(1, 1), pad(3, 3), pad(9, 2)]);
    assert_eq!((s.player_of(9), s.there()), (Some(1), 0b111));
    s.poll(&[pad(3, 3), pad(9, 2)]);
    s.poll(&[pad(3, 3), pad(9, 2), pad(10, 7)]);
    assert_eq!(s.player_of(10), Some(0), "another make takes the first free place");
}

#[test]
fn two_players_trade_places() {
    let mut s = Seats::new(2);
    s.divide(true);
    s.poll(&[pad(1, 1), pad(2, 2)]);
    assert!(s.give(2, Some(0)));
    assert_eq!(whose(&s), [Some(1), Some(0)]);
    s.swap(0, 1);
    assert_eq!(whose(&s), [Some(0), Some(1)]);
    assert!(!s.give(2, Some(2)) && !s.give(7, Some(0)));
}

#[test]
fn one_too_many_joins_when_it_presses_and_there_is_room() {
    let mut s = Seats::new(2);
    s.divide(true);
    let mut third = pad(3, 3);
    third.pressed = true;
    s.poll(&[pad(1, 1), pad(2, 2), third.clone()]);
    assert_eq!(s.player_of(3), None);
    s.poll(&[pad(1, 1), third.clone()]);
    assert_eq!(s.player_of(3), Some(1));
    assert!(s.give(3, None));
    third.pressed = false;
    s.poll(&[pad(1, 1), third]);
    assert_eq!(s.player_of(3), None, "out until it presses again");
}

#[test]
fn the_game_counts_players_without_a_gap() {
    let mut s = Seats::new(4);
    s.divide(true);
    s.poll(&[pad(1, 1), pad(2, 2), pad(3, 3)]);
    s.give(2, None);
    assert_eq!(s.count(), 1);
    assert_eq!(s.ask(Ask { min: 1, max: 4 }), Some(2));
    assert_eq!(whose(&s), [Some(0), None, Some(1)]);
}

#[test]
fn the_serial_moves_on_with_what_a_page_shows() {
    let mut s = Seats::new(4);
    s.divide(true);
    let mut was = s.serial();
    let mut moved = |s: &Seats| {
        let on = s.serial() != was;
        was = s.serial();
        on
    };
    s.poll(&[pad(1, 1)]);
    assert!(moved(&s));
    s.poll(&[pad(1, 1)]);
    assert!(!moved(&s), "the same controllers");
    s.poll(&[pad(2, 1)]);
    assert!(moved(&s), "one gone and another here");
}

#[test]
fn a_controller_the_game_disconnects_is_back_at_a_press() {
    let mut s = Seats::new(4);
    s.divide(true);
    let mut second = pad(2, 2);
    s.poll(&[pad(1, 1), second.clone(), pad(3, 3)]);
    s.disconnect(1);
    s.disconnect(0);
    assert_eq!(s.there(), 0b101);
    second.pressed = true;
    s.poll(&[pad(1, 1), second.clone(), pad(3, 3)]);
    assert_eq!(s.there(), 0b111);
    s.disconnect(1);
    s.disconnect(2);
    assert!(!s.divided(), "player 1 alone has them all");
    assert_eq!(s.ask(Ask { min: 1, max: 4 }), Some(3), "a question brings them back");
}

#[test]
fn a_question_open_keeps_the_controllers_apart() {
    let mut s = Seats::new(4);
    s.poll(&[pad(1, 1)]);
    assert_eq!(s.ask(Ask { min: 2, max: 2 }), None);
    s.divide(false);
    assert!(s.divided(), "the game still waits for a second player");
    s.poll(&[pad(1, 1), pad(2, 2)]);
    assert_eq!(s.answered(), Some(2));
    s.divide(false);
    assert!(!s.divided(), "answered: the player's choice again");
    // (closed without an answer, they are player 1's again)
    s.poll(&[pad(1, 1)]);
    assert_eq!(s.ask(Ask { min: 2, max: 2 }), None);
    assert!(s.settle(false));
    assert_eq!((s.divided(), s.answered()), (false, Some(0)));
}
