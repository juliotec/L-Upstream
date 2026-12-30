//! Rays (and shapes) against the running game's own collision: asked on the main thread, answered some frames later.

use game_sites::MainThread;

/// Rays waiting or being cast at once, every asker's together.
pub const RAYS: usize = 256;

/// The hits of one ray that asks for every hit along it, at most.
pub const ALL_MAX: usize = 16;

/// What a ray hits, by kind (the API's `RayKind`, in its order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// The ground, floors, walls, buildings, trees, fixed furniture.
    #[default]
    Ground = 0,
    /// Doors, chests, pots, rocks.
    Object = 1,
    /// Enemies and people.
    Character = 2,
    /// The player's character.
    Player = 3,
    /// Water's surface.
    Water = 4,
}

impl Kind {
    /// Every kind, in the API's order.
    pub const ALL: [Kind; 5] = [Kind::Ground, Kind::Object, Kind::Character, Kind::Player, Kind::Water];

    /// Its bit in a set of kinds.
    #[must_use]
    pub const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The scenery (the ground's kind alone): what a camera's ray stops at.
pub const KINDS_SCENERY: u8 = Kind::Ground.bit();
/// What a mod's ray hits unless it says otherwise: all but the player's character (a ray from him stops not on him at 0).
pub const KINDS_DEFAULT: u8 = Kind::Ground.bit() | Kind::Object.bit() | Kind::Character.bit() | Kind::Water.bit();

/// A shape swept from one place to another (a cast) or put at one (an overlap), in place of a ray: metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A sphere.
    Sphere {
        /// Its radius.
        radius: f32,
    },
    /// An upright capsule (along the world's up, as Link's body).
    Capsule {
        /// Its radius.
        radius: f32,
        /// Its centre to a cap's centre.
        half_height: f32,
    },
    /// A box along the world's axes.
    Box {
        /// Its half extents.
        half: [f32; 3],
    },
}

/// A ray asked: metres, y up.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ask {
    /// Its start.
    pub from: [f32; 3],
    /// Its end.
    pub to: [f32; 3],
    /// What it hits: [`Kind`] bits.
    pub kinds: u8,
    /// The actor (its address) whose bodies it passes through.
    pub past: Option<u64>,
    /// Every hit along it (at most [`ALL_MAX`], nearest first, each body once), not the nearest alone.
    pub all: bool,
    /// A shape swept from `from` to `to` in place of a ray.
    pub shape: Option<Shape>,
    /// The shape put at `from` (what it touches there), not swept: every hit.
    pub overlap: bool,
}

impl Ask {
    /// A ray against the scenery alone, its nearest hit (a camera's).
    #[must_use]
    pub const fn scenery(from: [f32; 3], to: [f32; 3]) -> Self {
        Self { from, to, kinds: KINDS_SCENERY, past: None, all: false, shape: None, overlap: false }
    }
}

/// One hit of a ray.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Hit {
    /// Where.
    pub position: [f32; 3],
    /// The surface's direction there.
    pub normal: [f32; 3],
    /// Metres from the ray's start.
    pub distance: f32,
    /// What it hit.
    pub kind: Kind,
    /// The hit body, as [`RaysGame::bodies`] names an actor's (0: none read).
    pub body: u64,
    /// The ray started inside it.
    pub inside: bool,
    /// A shape's centre when it touched (a ray's: `position`).
    pub center: [f32; 3],
}

/// A ray's answer: its nearest hit's fields, and an `all` ray's further hits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Answer {
    /// It hit something before its end (`Some(true)`), or not; `None` when it was not cast: there was no
    /// world to ask.
    pub hit: Option<bool>,
    /// Where it hit (the ray's end when it hit nothing).
    pub position: [f32; 3],
    /// The surface's direction there (a hit only).
    pub normal: [f32; 3],
    /// Metres from the start to `position`.
    pub distance: f32,
    /// What it hit (a hit only).
    pub kind: Kind,
    /// The hit body (a hit only; 0: none read).
    pub body: u64,
    /// The ray started inside what it hit.
    pub inside: bool,
    /// A shape's centre when it touched (a ray's: `position`; a miss: the sweep's end).
    pub center: [f32; 3],
    /// An `all` ray's hits after the nearest, nearest first.
    pub more: Vec<Hit>,
}

impl Answer {
    /// The answer of a cast's hits, nearest first: none, a miss.
    #[must_use]
    pub fn of(hits: Vec<Hit>) -> Self {
        let mut hits = hits.into_iter();
        let Some(h) = hits.next() else { return Self { hit: Some(false), ..Self::default() } };
        Self {
            hit: Some(true),
            position: h.position,
            normal: h.normal,
            distance: h.distance,
            kind: h.kind,
            body: h.body,
            inside: h.inside,
            center: h.center,
            more: hits.collect(),
        }
    }

    /// Every hit, nearest first (a miss or no cast: none).
    #[must_use]
    pub fn hits(&self) -> Vec<Hit> {
        if self.hit != Some(true) {
            return Vec::new();
        }
        let first = Hit {
            position: self.position,
            normal: self.normal,
            distance: self.distance,
            kind: self.kind,
            body: self.body,
            inside: self.inside,
            center: self.center,
        };
        core::iter::once(first).chain(self.more.iter().copied()).collect()
    }
}

/// How far over a column's ground its water is looked for, in metres: a cast costs by its length, and most places have none.
pub const DEEPEST: f32 = 60.0;

/// One place seen straight down from above.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Column {
    /// Where: x and z.
    pub at: [f32; 2],
    /// The heights it is looked at from and down to.
    pub from: f32,
    /// See `from`.
    pub to: f32,
    /// The highest of the ground's kind there (an answer's; `None`: nothing between the two).
    pub top: Option<f32>,
    /// The water's surface over that ground (`None`: none, or none in its first [`DEEPEST`] metres).
    pub water: Option<f32>,
}

/// A game's rays. Main thread.
pub trait RaysGame: Send + Sync {
    /// A ray asked: its slot, or `None` when every slot is taken or the game casts none.
    fn ask(&self, _main: &MainThread, _ask: &Ask) -> Option<usize> {
        None
    }
    /// The slot's answer once it was cast, and the slot freed; `None` while it waits.
    fn take(&self, _main: &MainThread, _slot: usize) -> Option<Answer> {
        None
    }
    /// The slot given up.
    fn cancel(&self, _main: &MainThread, _slot: usize) {}
    /// An asker has no ray left: a game with nothing else to cast stops looking for any.
    fn idle(&self, _main: &MainThread) {}
    /// The bodies of the actor at that address, as a [`Hit`] names one.
    fn bodies(&self, _actor: u64) -> Vec<u64> {
        Vec::new()
    }
    /// A batch of columns asked, cast when there is time for it. False: not taken, to be asked again (the batch before
    /// is not taken yet).
    fn columns_ask(&self, _main: &MainThread, _columns: Vec<Column>) -> bool {
        false
    }
    /// The batch's answers, once all of it is cast.
    fn columns_take(&self, _main: &MainThread) -> Option<Vec<Column>> {
        None
    }
    /// The batch given up.
    fn columns_cancel(&self, _main: &MainThread) {}
}
