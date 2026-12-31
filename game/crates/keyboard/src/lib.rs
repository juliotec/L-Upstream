//! The console's software keyboard (`nn::swkbd`), as a game uses it: it asks for a text ([`Ask`]), waits, may check what
//! was typed with a function of its own, and gets the text or a cancel. This is the state between the two sides, with no
//! game and no drawing: the host asks and waits ([`Desk::ask`], [`Desk::taken`]), the panel answers ([`Desk::accept`],
//! [`Desk::cancel`], [`Desk::go_on`]).

mod config;
#[cfg(test)]
mod tests;

pub use config::{CONFIG, encode, message};

/// A text's length as the console counts it: UTF-16 units.
#[must_use]
pub fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The characters a game refuses (the config's `InvalidCharFlagSet`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refused(pub u32);

impl Refused {
    /// The space.
    pub const SPACE: u32 = 1 << 1;
    /// `@`.
    pub const AT: u32 = 1 << 2;
    /// `%`.
    pub const PERCENT: u32 = 1 << 3;
    /// `/`.
    pub const SLASH: u32 = 1 << 4;
    /// `\`.
    pub const BACKSLASH: u32 = 1 << 5;
    /// 0 to 9.
    pub const DIGITS: u32 = 1 << 6;
    /// What no download code has: `O`, `I`, and all but capitals and digits.
    pub const OUTSIDE_CODE: u32 = 1 << 7;

    /// Whether `c` is refused.
    #[must_use]
    pub fn has(self, c: char) -> bool {
        let of = |flag: u32, is: bool| self.0 & flag != 0 && is;
        of(Self::SPACE, c == ' ')
            || of(Self::AT, c == '@')
            || of(Self::PERCENT, c == '%')
            || of(Self::SLASH, c == '/')
            || of(Self::BACKSLASH, c == '\\')
            || of(Self::DIGITS, c.is_ascii_digit())
            || of(Self::OUTSIDE_CODE, !(c.is_ascii_uppercase() || c.is_ascii_digit()) || c == 'O' || c == 'I')
    }
}

/// What a game asks to be typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    /// The line over the field.
    pub header: String,
    /// The smaller line under it.
    pub sub: String,
    /// Shown in the field while it is empty.
    pub guide: String,
    /// The text to start with.
    pub initial: String,
    /// The OK key's word; empty: the console's own.
    pub ok: String,
    /// The least length, UTF-16 units.
    pub least: usize,
    /// The most.
    pub most: usize,
    /// Digits alone (the console's number pad).
    pub digits: bool,
    /// A password.
    pub password: bool,
    /// Lines may be broken.
    pub lines: bool,
    /// The characters refused.
    pub refused: Refused,
}

/// Why a text will not do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Shorter than the least.
    Short,
    /// Longer than the most.
    Long,
    /// It has a character that is refused.
    Character(char),
}

impl Ask {
    /// Why `text` can't be the answer, `None` when it can.
    #[must_use]
    pub fn problem(&self, text: &str) -> Option<Problem> {
        let refused = |c: &char| {
            self.refused.has(*c) || self.digits && !c.is_ascii_digit() || c.is_control() && !(self.lines && *c == '\n')
        };
        if let Some(c) = text.chars().find(refused) {
            return Some(Problem::Character(c));
        }
        match length(text) {
            n if n > self.most => Some(Problem::Long),
            n if n < self.least => Some(Problem::Short),
            _ => None,
        }
    }
}

/// The game's answer to a text it checked (`nn::swkbd::TextCheckResult`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// It takes it.
    Good,
    /// It does not; its message.
    Bad(String),
    /// It asks the player whether to go on with it; its question.
    Sure(String),
    /// It does not, and says nothing.
    Silent,
}

/// What the game said of the text it checked last, on the panel until the player goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    /// Its text.
    pub text: String,
    /// A question: yes takes the text as it is.
    pub question: bool,
}

/// The player's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// This text, which the game may check first.
    Text(String),
    /// This text, which the game has checked, and the player confirmed.
    Sure(String),
    /// None.
    Cancelled,
}

/// The keyboard: at most one question open.
#[derive(Debug, Default)]
pub struct Desk {
    open: Option<Open>,
    serial: u32,
    asks: u32,
}

#[derive(Debug)]
struct Open {
    id: u32,
    ask: Ask,
    answer: Option<Answer>,
    /// The text the game checks, or was asked about.
    text: String,
    said: Option<Said>,
    seen: bool,
    steam: bool,
}

impl Desk {
    /// Moves on with every change.
    #[must_use]
    pub fn serial(&self) -> u32 {
        self.serial
    }

    fn change<R>(&mut self, f: impl FnOnce(&mut Option<Open>) -> R) -> R {
        self.serial = self.serial.wrapping_add(1);
        f(&mut self.open)
    }

    /// The game asks. False: another question is open.
    pub fn ask(&mut self, ask: Ask) -> bool {
        if self.open.is_some() {
            return false;
        }
        self.asks = self.asks.wrapping_add(1).max(1);
        let id = self.asks;
        self.change(|o| {
            *o = Some(Open { id, ask, answer: None, text: String::new(), said: None, seen: false, steam: false })
        });
        true
    }

    /// The question open, and what the game last said.
    #[must_use]
    pub fn asked(&self) -> Option<(&Ask, Option<&Said>)> {
        self.open.as_ref().map(|o| (&o.ask, o.said.as_ref()))
    }

    /// The open question's number: another for each; 0 for none.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.open.as_ref().map_or(0, |o| o.id)
    }

    /// Whether Steam's keyboard is up for the question: it types into the panel's field, which then has no keys of its own.
    #[must_use]
    pub fn steam(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.steam)
    }

    /// Steam's keyboard opened for the question, or the player went to the panel's own keys.
    pub fn set_steam(&mut self, up: bool) {
        self.change(|o| {
            if let Some(o) = o {
                o.steam = up;
            }
        });
    }

    /// A panel has the question.
    pub fn see(&mut self) {
        if let Some(o) = &mut self.open {
            o.seen = true;
        }
    }

    /// Whether a panel has the question.
    #[must_use]
    pub fn seen(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.seen)
    }

    /// The player's OK on `text`. False: nothing is asked, or the text will not do.
    pub fn accept(&mut self, text: &str) -> bool {
        let Some(o) = &mut self.open else { return false };
        if o.said.is_some() || o.ask.problem(text).is_some() {
            return false;
        }
        text.clone_into(&mut o.text);
        o.answer = Some(Answer::Text(text.to_owned()));
        true
    }

    /// The player cancels. False: nothing is asked.
    pub fn cancel(&mut self) -> bool {
        self.open.as_mut().is_some_and(|o| {
            o.answer = Some(Answer::Cancelled);
            true
        })
    }

    /// The player read what the game said: with `yes` its question answered so, the text is taken; else back to typing.
    /// False: the game said nothing.
    pub fn go_on(&mut self, yes: bool) -> bool {
        self.change(|o| {
            let Some(o) = o else { return false };
            let Some(said) = o.said.take() else { return false };
            if yes && said.question {
                o.answer = Some(Answer::Sure(o.text.clone()));
            }
            true
        })
    }

    /// The player's answer, once. The question stays open until [`Desk::close`]: the game may refuse it.
    pub fn taken(&mut self) -> Option<Answer> {
        self.open.as_mut()?.answer.take()
    }

    /// What the game found of the text ([`Answer::Text`]).
    pub fn checked(&mut self, found: Checked) {
        let said = match found {
            Checked::Bad(text) => Some(Said { text, question: false }),
            Checked::Sure(text) => Some(Said { text, question: true }),
            Checked::Good | Checked::Silent => None,
        };
        self.change(|o| {
            if let Some(o) = o {
                o.said = said;
            }
        });
    }

    /// The game has its answer.
    pub fn close(&mut self) {
        self.change(|o| *o = None);
    }
}
