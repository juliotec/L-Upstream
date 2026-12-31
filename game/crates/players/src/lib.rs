//! Which controller is whose. A game played by one has every controller, the keyboard and the mouse as player 1's
//! ([`Seats::divided`] false: the way of every game that never asks for more). Once a game asks for several players, or
//! the player says so on the Players page, each controller is a player's own.
//!
//! No host in here: the pads' poll tells what is open ([`Seats::poll`]), the game's thread asks ([`Seats::ask`]), the
//! Players page moves controllers and answers. The keyboard and mouse are always player 1's, so player 1 is there with no
//! controller at all: one controller moved to player 2 and a keyboard are two players.

/// The most players there are: the console's Npad No.1 to No.8.
pub const MOST: usize = 8;
/// A test's controllers' ids: past any SDL gives.
pub const TEST: u32 = 0x7fff_0000;

/// A controller open now, as a poll of the pads sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// Its id for this opening, never 0.
    pub id: u32,
    /// Its USB vendor and product: what it is known by when it comes back.
    pub make: (u16, u16),
    /// Its name.
    pub name: String,
    /// Whether a button of it went down since the last poll.
    pub pressed: bool,
}

/// A controller and the player whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    pad: Pad,
    /// The player's index; `None`: nobody's (it does nothing until it presses a button, or is given to one).
    player: Option<usize>,
}

/// The game's question for controllers: how many players it wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    /// At least.
    pub min: usize,
    /// At most.
    pub max: usize,
}

/// The players, and the controllers each has.
#[derive(Clone, Debug)]
pub struct Seats {
    most: usize,
    divided: bool,
    pads: Vec<Held>,
    /// The make each player's controller had when it went: the next of that make is theirs again.
    kept: [Option<(u16, u16)>; MOST],
    /// The players whose controller the game disconnected, a bit each: until a press of it, or the game's next question.
    away: u32,
    asked: Option<Ask>,
    answer: Option<usize>,
    last: u32,
    serial: u32,
}

impl Seats {
    /// The players of a game that takes `most`.
    #[must_use]
    pub fn new(most: usize) -> Self {
        Self {
            most: most.clamp(1, MOST),
            divided: false,
            pads: Vec::new(),
            kept: [None; MOST],
            away: 0,
            asked: None,
            answer: None,
            last: 0,
            serial: 0,
        }
    }

    /// How many the game takes.
    #[must_use]
    pub fn most(&self) -> usize {
        self.most
    }

    /// Whether each controller is a player's own now.
    #[must_use]
    pub fn divided(&self) -> bool {
        self.divided
    }

    /// Moves on at each change a page shows.
    #[must_use]
    pub fn serial(&self) -> u32 {
        self.serial
    }

    /// The controllers open now, in the order they came, each with its player's index ([`Seats::player_of`]).
    pub fn pads(&self) -> impl Iterator<Item = (&Pad, Option<usize>)> {
        self.pads.iter().map(|h| (&h.pad, if self.divided { h.player } else { Some(0) }))
    }

    /// The controller whose button went down last, by its id; 0 before any.
    #[must_use]
    pub fn last(&self) -> u32 {
        self.last
    }

    /// The player a controller plays for now: player 1 for all of them while they are not divided.
    #[must_use]
    pub fn player_of(&self, id: u32) -> Option<usize> {
        if !self.divided {
            return Some(0);
        }
        self.pads.iter().find(|h| h.pad.id == id).and_then(|h| h.player)
    }

    /// The players there now, a bit each: player 1 always, the others while a controller is theirs.
    #[must_use]
    pub fn there(&self) -> u32 {
        let own = |h: &Held| h.player.map_or(0, |p| 1 << p);
        if self.divided { self.pads.iter().fold(1, |bits, h| bits | own(h)) & !self.away } else { 1 }
    }

    /// The controllers open now, all of them, in any order.
    pub fn poll(&mut self, open: &[Pad]) {
        let gone = |h: &Held| !open.iter().any(|p| p.id == h.pad.id);
        let changed = self.pads.iter().any(gone) || open.len() != self.pads.len();
        for h in self.pads.iter().filter(|h| gone(h)) {
            if let Some(p) = h.player {
                self.kept[p] = Some(h.pad.make);
            }
        }
        self.pads.retain(|h| !gone(h));
        for pad in open {
            if let Some(h) = self.pads.iter_mut().find(|h| h.pad.id == pad.id) {
                h.pad.pressed = pad.pressed;
                // (its name can come late: Steam's stand-in learns the controller behind it)
                if h.pad.name != pad.name {
                    h.pad.name.clone_from(&pad.name);
                    self.serial += 1;
                }
            } else {
                let player = self.back(pad.make).or_else(|| self.free());
                self.pads.push(Held { pad: pad.clone(), player });
            }
        }
        for h in self.pads.iter().filter(|h| h.pad.pressed) {
            self.away &= !h.player.map_or(0, |p| 1 << p);
            self.serial += u32::from(self.last != h.pad.id);
            self.last = h.pad.id;
        }
        // (one that is nobody's joins by a press, while there is room)
        for i in 0..self.pads.len() {
            if self.divided && self.pads[i].player.is_none() && self.pads[i].pad.pressed {
                self.pads[i].player = self.free();
                self.serial += u32::from(self.pads[i].player.is_some());
            }
        }
        self.serial += u32::from(changed);
        self.enough();
    }

    /// A question open is answered once as many players are there as the game can take.
    fn enough(&mut self) {
        if self.asked.is_some_and(|ask| self.count() >= ask.max) {
            self.settle(true);
        }
    }

    fn taken(&self, player: usize) -> bool {
        self.pads.iter().any(|h| h.player == Some(player))
    }

    /// The player whose controller of this make went, if nobody took the place since.
    fn back(&mut self, make: (u16, u16)) -> Option<usize> {
        let p = (0..self.most).find(|&p| self.kept[p] == Some(make) && !self.taken(p))?;
        self.kept[p] = None;
        Some(p)
    }

    fn free(&self) -> Option<usize> {
        (0..self.most).find(|&p| !self.taken(p))
    }

    /// Each controller a player's own, or all of them player 1's: not while a question is open, which waits for several.
    pub fn divide(&mut self, on: bool) {
        let on = (on || self.asked.is_some()) && self.most > 1;
        self.serial += u32::from(self.divided != on);
        self.divided = on;
        self.away = 0;
    }

    /// A controller given to a player (`None`: to nobody). The controllers that player had go to its old one, so two
    /// players trade places. False: no such controller or player.
    pub fn give(&mut self, id: u32, player: Option<usize>) -> bool {
        let Some(at) = self.pads.iter().position(|h| h.pad.id == id) else { return false };
        if player.is_some_and(|p| p >= self.most) {
            return false;
        }
        let was = self.pads[at].player;
        if was == player {
            return true;
        }
        if player.is_some() {
            for h in self.pads.iter_mut().filter(|h| h.player == player) {
                h.player = was;
            }
        }
        self.pads[at].player = player;
        self.kept = [None; MOST];
        self.serial += 1;
        self.enough();
        true
    }

    /// The game disconnects a player's controller (`DisconnectNpad`): on a console it is off until a button of it is
    /// pressed. The last one after player 1 gone, the game is one player's again. Player 1's stays, as the keyboard does.
    pub fn disconnect(&mut self, player: usize) {
        if !self.divided || player == 0 || player >= self.most {
            return;
        }
        self.away |= 1 << player;
        self.serial += 1;
        if self.there() == 1 {
            self.divide(false);
        }
    }

    /// Two players trade their controllers (`SwapNpadAssignment`).
    pub fn swap(&mut self, a: usize, b: usize) {
        if a.max(b) >= self.most || a == b {
            return;
        }
        for h in &mut self.pads {
            h.player = match h.player {
                Some(p) if p == a => Some(b),
                Some(p) if p == b => Some(a),
                p => p,
            };
        }
        self.serial += 1;
    }

    /// How many players there are from player 1 on with none left out between.
    #[must_use]
    pub fn count(&self) -> usize {
        self.there().trailing_ones() as usize
    }

    /// The game asks for controllers. `Some`: the answer at once. For one player at most, the controllers are all player
    /// 1's again. For more, each is a player's own from here, and when there are enough the game has as many as there are;
    /// too few leaves the question open ([`Seats::asked`]) until as many as the game can take are there, or
    /// [`Seats::settle`].
    pub fn ask(&mut self, ask: Ask) -> Option<usize> {
        (self.asked, self.answer) = (None, None);
        let max = ask.max.clamp(1, self.most);
        if max < 2 {
            self.divide(false);
            return Some(1);
        }
        let ask = Ask { min: ask.min.clamp(1, max), max };
        self.divide(true);
        self.close_gaps();
        if self.count() >= ask.min {
            return Some(self.count().min(max));
        }
        self.asked = Some(ask);
        self.serial += 1;
        None
    }

    /// The question open now.
    #[must_use]
    pub fn asked(&self) -> Option<Ask> {
        self.asked
    }

    /// The Players page's answer to the question: go on with who is there, or not (`yes` false: no players, what a console's
    /// player who closes the screen gives). False: none is open, or there are too few to go on.
    pub fn settle(&mut self, yes: bool) -> bool {
        let Some(ask) = self.asked else { return false };
        if yes {
            self.close_gaps();
            if self.count() < ask.min {
                return false;
            }
        }
        self.asked = None;
        if !yes {
            self.divide(false);
        }
        self.answer = Some(if yes { self.count().min(ask.max) } else { 0 });
        self.serial += 1;
        true
    }

    /// The answer, taken once by the thread that asked.
    pub fn answered(&mut self) -> Option<usize> {
        self.answer.take()
    }

    /// The players moved down so that none is left out between two (the game counts them from player 1). Player 1 is
    /// always there.
    fn close_gaps(&mut self) {
        for p in 1..self.most {
            if self.taken(p) {
                continue;
            }
            let Some(next) = (p + 1..self.most).find(|&n| self.taken(n)) else { return };
            for h in self.pads.iter_mut().filter(|h| h.player == Some(next)) {
                h.player = Some(p);
            }
        }
    }
}

#[cfg(test)]
mod tests;
