//! The event flows as they run: each action and query step the game takes, and the event playing now. Read-only.

/// What kind of step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An action: the actor does something.
    Action,
    /// A query: the actor is asked, and the flow branches on the answer.
    Query,
}

/// One of a step's parameters.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    /// A whole number.
    Int(i32),
    /// A yes or no.
    Bool(bool),
    /// A number.
    Float(f32),
    /// A text.
    Text(String),
    /// Whole numbers.
    Ints(Vec<i32>),
    /// Yes or no, each.
    Bools(Vec<bool>),
    /// Numbers (a position is three).
    Floats(Vec<f32>),
    /// Texts.
    Texts(Vec<String>),
    /// A kind the game's reader does not read.
    Other(u8),
}

/// A step the game took.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// The flowchart context that ran it ([`FlowsGame::context_names`] says whether it is the event's).
    pub context: u64,
    /// The flowchart the step is in (a subflow's own).
    pub flow: String,
    /// The event's name in its flowchart (`Event12`).
    pub event: String,
    /// Action or query.
    pub kind: Kind,
    /// The actor's name (`Player_Event`).
    pub actor: String,
    /// The actor's sub name, often empty.
    pub actor_sub: String,
    /// The action's or query's name (`EventPlayerWait`).
    pub name: String,
    /// Its parameters by name, in the file's order.
    pub params: Vec<(String, Param)>,
    /// A query's answer (the case the flow takes when one matches), `None` for an action.
    pub answer: Option<i32>,
}

/// The event playing: its flowchart and entry point, as its context started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playing {
    /// Which event: another value is another event.
    pub id: u64,
    /// Its flowchart's name, empty when it cannot be read.
    pub flow: String,
    /// Its entry point's name, empty when it cannot be read.
    pub entry: String,
}

/// A game's event flows. Called on the main thread.
pub trait FlowsGame: Send + Sync {
    /// Keeps the steps the game takes, or stops and drops what was kept.
    fn watch(&self, _on: bool) {}
    /// Whether the steps are kept.
    fn watch_on(&self) -> bool {
        false
    }
    /// The steps since the last take, oldest first.
    fn take(&self) -> Vec<Step> {
        Vec::new()
    }
    /// The event playing now, `None` when none.
    fn playing(&self) -> Option<Playing> {
        None
    }
    /// Whether the flowchart context `context` (a [`Step`]'s) is the event's own: `None` when it is not (an actor's own
    /// flow, another event's), else the flowchart and entry point it runs, each empty when it cannot be read.
    fn context_names(&self, _event: &Playing, _context: u64) -> Option<(String, String)> {
        None
    }
}
