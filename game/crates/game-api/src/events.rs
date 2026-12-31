//! A game's events started by name (`game.playEvent`).

use crate::actors::ActorRef;

/// An ask's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(pub i32);

/// Where an ask is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not sent yet.
    Waiting,
    /// The game took it: the event starts.
    Started,
    /// Not started, and why.
    Refused(String),
    /// Cancelled, or no such ticket.
    Gone,
}

/// A game's events, asked for by name. Any thread.
pub trait EventsGame: Send + Sync {
    /// The most characters an event's name has.
    fn name_max(&self) -> usize {
        0
    }
    /// Whether `name` can be an event's.
    fn valid_name(&self, _name: &str) -> bool {
        false
    }
    /// Asks for the event `name`, started by `starter` (`None`: the player's character). `None` when it cannot be an
    /// event's name, or as many asks as there may be wait already.
    fn ask(&self, _name: &str, _starter: Option<ActorRef>) -> Option<Ticket> {
        None
    }
    /// Where an ask is.
    fn state(&self, _ticket: Ticket) -> State {
        State::Gone
    }
    /// Drops an ask not sent yet, and forgets what came of one that was.
    fn cancel(&self, _ticket: Ticket) {}
}
