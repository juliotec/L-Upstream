use super::*;

fn put(config: &mut [u8], at: usize, text: &str) {
    for (i, u) in text.encode_utf16().enumerate() {
        config[at + 2 * i..at + 2 * i + 2].copy_from_slice(&u.to_le_bytes());
    }
}

fn config() -> [u8; CONFIG] {
    let mut c = [0; CONFIG];
    put(&mut c, 0x04, "Go");
    put(&mut c, 0x24, "Your name");
    put(&mut c, 0xa6, "Up to ten");
    put(&mut c, 0x1a8, "Name");
    c[0x3ac] = 10;
    c[0x3b0] = 1;
    c[0x3bd] = 1;
    c[0x3c0] = 4;
    c[0x3c4] = 3;
    c
}

#[test]
fn a_config_is_read_whole() {
    let mut work = [0; 16];
    put(&mut work, 4, "Éa😀");
    let ask = Ask::read(&config(), &work);
    assert_eq!((ask.header.as_str(), ask.sub.as_str(), ask.guide.as_str()), ("Your name", "Up to ten", "Name"));
    assert_eq!((ask.ok.as_str(), ask.least, ask.most), ("Go", 1, 10));
    assert_eq!(ask.initial, "Éa\u{fffd}", "three units: the pair is cut");
    assert!(!ask.password && !ask.lines && !ask.digits && Ask::utf8(&config()));
    // (no length given, a start outside the buffer)
    let mut c = config();
    (c[0x3ac], c[0x3c0]) = (0, 200);
    let ask = Ask::read(&c, &work);
    assert_eq!((ask.most, ask.initial.as_str()), (500, ""));
}

#[test]
fn a_text_must_fit_and_have_no_refused_character() {
    let ask = Ask { least: 2, most: 4, ..Ask::default() };
    assert_eq!(ask.problem("a"), Some(Problem::Short));
    assert_eq!(ask.problem("abcd"), None);
    assert_eq!(ask.problem("ab😀c"), Some(Problem::Long), "a pair is two units");
    assert_eq!(ask.problem("a\nb"), Some(Problem::Character('\n')));
    assert_eq!(Ask { lines: true, ..ask.clone() }.problem("a\nb"), None);
    assert_eq!(Ask { digits: true, ..ask.clone() }.problem("12a"), Some(Problem::Character('a')));
    let refused = |flags| Ask { refused: Refused(flags), ..ask.clone() };
    assert_eq!(refused(Refused::SPACE).problem("a b"), Some(Problem::Character(' ')));
    assert_eq!(refused(Refused::OUTSIDE_CODE).problem("ABO"), Some(Problem::Character('O')));
    assert_eq!(refused(Refused::OUTSIDE_CODE).problem("AB12"), None);
}

#[test]
fn an_answer_is_taken_once_and_the_game_may_refuse_it() {
    let mut d = Desk::default();
    assert!(!d.accept("Bea") && !d.cancel());
    let ask = Ask { least: 1, most: 10, ..Ask::default() };
    assert!(d.ask(ask.clone()));
    assert!(!d.ask(ask), "one at a time");
    assert!(!d.accept(""), "too short");
    assert!(d.accept("Bad"));
    assert_eq!(d.taken(), Some(Answer::Text("Bad".into())));
    assert_eq!(d.taken(), None);
    d.checked(Checked::Bad("Not that".into()));
    assert_eq!(d.asked().unwrap().1.unwrap().text, "Not that");
    assert!(!d.accept("Bea"), "its message is read first");
    assert!(d.go_on(true));
    assert_eq!(d.taken(), None, "a message is no question");
    assert!(d.accept("Bea"));
    d.taken();
    d.checked(Checked::Sure("Really?".into()));
    assert!(d.go_on(true));
    assert_eq!(d.taken(), Some(Answer::Sure("Bea".into())));
    d.close();
    assert!(d.asked().is_none() && !d.go_on(true));
}

#[test]
fn a_text_goes_back_in_the_games_encoding() {
    assert_eq!(encode("é", true, 16), [0xc3, 0xa9, 0]);
    assert_eq!(encode("é", false, 16), [0xe9, 0, 0, 0]);
    assert_eq!(encode("aé", true, 3), [b'a', 0], "cut at a character");
    assert_eq!(encode("a", false, 1), []);
    assert_eq!(message(b"No\0rest", true), "No");
    assert_eq!(message(&[b'N', 0, b'o', 0, 0, 0, b'x', 0], false), "No");
}
