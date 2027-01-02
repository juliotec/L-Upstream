//! Hold and button combos as the host applies them (`host/nn_hid.c`, through `longshot-game`'s `game_binds_press`):
//! one read's inputs of a set in, each control's slots that are down out. Only while some slot has a rule
//! ([`crate::Table::ruled`]); with none, the host maps its inputs as it always has.
//!
//! - A press of an input is a chord when a modifier of one of its bindings is held already: those bindings are its
//!   own, and the modifier is used. Otherwise it is the input's own press.
//! - An input whose press has a Hold binding, or that is some binding's modifier, waits: held for
//!   [`LONG_TICKS`] its Hold bindings go down until it is let go; let go before (and, a modifier, not used) its
//!   Press bindings are held for [`TAP_TICKS`]. So a short press there comes at the release, and the game's own holds
//!   on that input (the shield, Z-targeting, the spin attack, the bow, a held Hookshot's aim, Sprint) are a Hold's
//!   or a chord's to give. Any other input's bindings are down while it is.
//! - Timed by the game's clock, in its ticks (1/60 s), so the same inputs at the same game frames give the same
//!   controls.
//! - A read where the host's Insert menu has the input, or the first after a read this set was not given (the window
//!   behind another one), or new bindings, starts again: what was held waits until it is let go, and nothing waiting
//!   goes down. While the ocarina waits for a note ([`Mode::Notes`]) the rules stand aside: an input's bindings with no
//!   rule press at once. An input with none plays one note all the same, of the ocarina's own buttons ([`PLAYS`]): a
//!   chord whose modifier is held, else a Hold, else a chord; any other control there (a D-pad shortcut, which puts
//!   the ocarina away) stays up.
//!   An input held when the wait ends gives on what it gave in it until it is let go, as a button with no rule does:
//!   no rule for that press (no Hold later, no short press at its release, not a modifier), so a held note, B that
//!   put the ocarina away, or the song list's button stays down and does not bring the wait back. The clock going back
//!   starts again too.

use crate::control::{A, B, X, Y, ZL};
use crate::{N, Rule, Set, Slots, has_rules};

/// The ocarina's own buttons while it waits for a note: its five notes' (A, X, Y, L and R), B, which puts it away, and
/// ZL, held for the song sheet.
const PLAYS: [usize; 7] = [A, B, X, Y, 6, 7, ZL];

/// How long an input is held before its Hold bindings go down: half a second of the game's clock.
pub const LONG_TICKS: i64 = 30;
/// How long a press that waited for its release is held: 0.1 s, a few of the game's frames.
pub const TAP_TICKS: i64 = 6;

/// How long a control is up between two presses that waited, at the least, and down for each: two ticks, one frame of a game
/// that reads 30 times a second, so it sees each. Presses closer than that together (over 15 a second) are one.
pub const GAP_TICKS: i64 = 2;

/// What a read is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Play: the rules apply.
    Play,
    /// The ocarina waits for a note: each input's bindings with no rule (with none, one of [`PLAYS`]), at once.
    Notes,
    /// The inputs are not the game's (the host's Insert menu has them): nothing, and a start again.
    Away,
}

/// One input's press.
#[derive(Debug, Clone, Copy, Default)]
struct Input {
    /// Down since this tick; `None` up.
    since: Option<i64>,
    /// The modifier this press is a chord with; `None` its own press.
    with: Option<u8>,
    /// Used as a modifier while down: nothing of its own press follows.
    used: bool,
    /// Its Hold bindings went down.
    long: bool,
    /// Down through a start again or the ocarina's wait: nothing but `kept` until it is let go.
    blocked: bool,
    /// Down through the ocarina's wait: the slots it gave there, given on while it is held (bit 2 × control + slot).
    kept: u64,
    /// The press that waited, held from this tick until that one, and its modifier; kept for the gap after it.
    tap: Option<(i64, i64, Option<u8>)>,
}

/// A binding as the rules see it.
#[derive(Debug, Clone, Copy)]
struct Binding {
    /// Its bit in the slots out: 2 × control + slot.
    bit: u32,
    input: u8,
    rule: Rule,
}

/// A set's presses, read by read.
#[derive(Debug, Clone)]
pub struct Press {
    set: Set,
    inputs: [Input; 256],
    /// The read last given, its tick and the bindings it had.
    last: Option<(u32, i64, Slots)>,
}

/// Whether `input` is down in `held` (a bit each, input 0 the first word's lowest).
fn down(held: &[u64; 4], input: u8) -> bool {
    held[usize::from(input >> 6)] >> (input & 63) & 1 != 0
}

impl Press {
    /// A set's presses, none down.
    #[must_use]
    pub fn new(set: Set) -> Self {
        Self { set, inputs: [Input::default(); 256], last: None }
    }

    /// The bindings of the controls that take rules, in this set.
    fn bindings(&self, slots: &Slots) -> Vec<Binding> {
        let mut out = Vec::new();
        for i in (0..N).filter(|&i| has_rules(i)) {
            for k in 0..2 {
                let (input, with) = match self.set {
                    Set::Pad => (u8::try_from(slots.pad[i][k]).ok(), u8::try_from(slots.pad_with[i][k]).ok()),
                    Set::Key => {
                        (Some(slots.key[i][k]).filter(|c| *c != 0), Some(slots.key_with[i][k]).filter(|c| *c != 0))
                    }
                };
                let long = slots.long[i] >> (k + if self.set == Set::Key { 2 } else { 0 }) & 1 != 0;
                if let (Some(input), Ok(bit)) = (input, u32::try_from(2 * i + k)) {
                    out.push(Binding { bit, input, rule: Rule { with, long } });
                }
            }
        }
        out
    }

    /// One read: `held` the inputs down now (a bit each), `now` the game's clock in ticks, `read` the host's count of
    /// its reads. Returns the slots down, bit 2 × control + slot.
    pub fn step(&mut self, slots: &Slots, held: &[u64; 4], now: i64, read: u32, mode: Mode) -> u64 {
        // (the first read starts fresh: what is held then is pressed then. A clock that went back, as the wall clock's
        // ticks give way to the game's, starts again too: a tap held "until" the old clock's tick would never end)
        let again = mode == Mode::Away
            || self.last.is_some_and(|(r, t, s)| r.wrapping_add(1) != read || now < t || s != *slots);
        self.last = Some((read, now, *slots));
        let all = self.bindings(slots);
        if again || mode == Mode::Notes {
            for (c, p) in (0..=u8::MAX).zip(self.inputs.iter_mut()) {
                *p = Input { blocked: down(held, c), ..Input::default() };
            }
        }
        match mode {
            Mode::Away => return 0,
            Mode::Notes => {
                // (each input held its bindings with no rule; with none such one of the ocarina's own buttons: a
                // chord whose modifier is held, else a Hold, else a chord, the first of them. So a button that has
                // only a Hold still plays its note, two combos on it play one, and a chord's D-pad shortcut on it does
                // not put the ocarina away)
                let rank = |b: &Binding| match b.rule {
                    Rule { with: None, long: false } => Some(0),
                    _ if !PLAYS.contains(&(b.bit as usize / 2)) => None,
                    Rule { with: Some(m), .. } if down(held, m) => Some(1),
                    Rule { with: None, .. } => Some(2),
                    Rule { .. } => Some(3),
                };
                let first = |input: u8| {
                    all.iter().filter(|o| o.input == input).filter_map(|o| rank(o).map(|r| (r, o.bit))).min()
                };
                let notes: Vec<Binding> = all
                    .iter()
                    .filter(|b| {
                        down(held, b.input)
                            && match (rank(b), first(b.input)) {
                                (Some(0), _) => true,
                                (Some(r), Some(f)) => (r, b.bit) == f,
                                _ => false,
                            }
                    })
                    .copied()
                    .collect();
                for b in &notes {
                    self.inputs[usize::from(b.input)].kept |= 1 << b.bit;
                }
                return notes.iter().fold(0, |m, b| m | 1 << b.bit);
            }
            Mode::Play => {}
        }
        // (an input waits when its press has a Hold binding, or, its own press, when it is a modifier)
        let waits = |input: u8, with: Option<u8>| {
            all.iter().any(|b| b.input == input && b.rule.with == with && b.rule.long)
                || (with.is_none() && all.iter().any(|b| b.rule.with == Some(input)))
        };
        // (the presses first, then which of them are chords, so a modifier pressed in the same read counts and is used,
        // and then the releases, so a modifier used in this read is used before its own release is weighed)
        let pressed: Vec<u8> = (0..=u8::MAX)
            .filter(|&c| {
                down(held, c) && self.inputs[usize::from(c)].since.is_none() && !self.inputs[usize::from(c)].blocked
            })
            .collect();
        for &c in &pressed {
            // (a tap still being given runs its course: pressed again at once, the press before is not cut short)
            let tap = self.inputs[usize::from(c)].tap;
            self.inputs[usize::from(c)] = Input { since: Some(now), tap, ..Input::default() };
        }
        for &c in &pressed {
            // (a chord with a modifier held: of this input's bindings' modifiers, the one pressed last)
            let held_with = |m: u8| down(held, m) && !self.inputs[usize::from(m)].blocked;
            let with = all
                .iter()
                .filter_map(|b| b.rule.with.filter(|&m| b.input == c && held_with(m)))
                .max_by_key(|&m| (self.inputs[usize::from(m)].since, std::cmp::Reverse(m)));
            self.inputs[usize::from(c)].with = with;
            if let Some(m) = with {
                self.inputs[usize::from(m)].used = true;
            }
        }
        for (c, p) in (0..=u8::MAX).zip(self.inputs.iter_mut()) {
            if down(held, c) {
                continue;
            }
            if p.since.is_some() && !p.blocked && waits(c, p.with) && !p.long && !p.used {
                // (let go again soon after the press before: that one ends here, if it has not, and this one comes once the
                //  control has been up for the gap; the one before not given for that long yet: the two are one)
                let from = match p.tap {
                    Some((from, ..)) if now < from + GAP_TICKS => from,
                    Some((_, until, _)) => now.max(now.min(until) + GAP_TICKS),
                    None => now,
                };
                p.tap = Some((from, from + TAP_TICKS, p.with));
            }
            *p = Input { tap: p.tap.filter(|(_, until, _)| now < *until + GAP_TICKS), ..Input::default() };
        }
        let mut out = 0u64;
        for b in &all {
            let p = &mut self.inputs[usize::from(b.input)];
            let tapped = !b.rule.long
                && p.tap.is_some_and(|(from, until, with)| (from..until).contains(&now) && with == b.rule.with);
            let on = match p.since {
                _ if p.blocked => p.kept >> b.bit & 1 != 0,
                Some(since) if p.with == b.rule.with => {
                    if b.rule.long {
                        p.long |= !p.used && now - since >= LONG_TICKS;
                        p.long
                    } else {
                        tapped || !waits(b.input, b.rule.with)
                    }
                }
                Some(_) | None => tapped,
            };
            out |= u64::from(on) << b.bit;
        }
        out
    }
}
