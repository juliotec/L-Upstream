//! How the blades move, for an upscaler. The game writes the pools anew each frame, in another order and with the wind
//! already in the blades, so nothing it draws says where a blade was. A blade's root stays: a table by the root keeps each
//! frame's directions and lengths, and each blade near the camera is drawn once more into the motion image with its corners of this
//! frame and of the frame before (`shaders/motion.glsl`).

use game_renderer::{Buffer, By, Motion, Own, Program, READ_WORDS, Read, Shader, Work, frame, log, options, spirv};

use super::{POOL, counts_of};

/// The records, the pool's counts, this frame's table, the frame before's, the counts.
pub static KEYS: Shader = Shader::compute(c"turf_motion_keys", spirv!("oot/motion_keys.comp"), 5, 28);
/// The records, the pool's counts, the frame before's table.
pub static BLADES: Shader = Shader::motion(c"turf_motion", spirv!("oot/motion.vert"), spirv!("oot/motion.frag"), 3, 28);

/// Where the programs that draw a pool have its address.
const POOL_AT: u32 = 0x770;
/// The tables' slots, as powers of two: 5 MB to 80 MB a table.
pub const LEAST_SLOTS: u32 = 18;
const MOST_SLOTS: u32 = 22;
/// A slot: a tag, a direction and a length (`shaders/motion.glsl`).
const SLOT_BYTES: u64 = 20;
/// The most pools a frame has.
pub const MOST_POOLS: usize = 4;
/// The words of the counts, before four words of a draw's for each pool.
const COUNTS_BYTES: u64 = READ_WORDS as u64 * 4;
/// The frames between two counts of the blades: counting takes an atomic a blade.
const COUNT_EVERY: u32 = 16;
/// The frames between the lines that say how it goes.
const TELL: u64 = 600;

/// A table's slots for so many blades in reach: twice as many or more. Half full at most, 16 tries find a free one.
pub fn slots_for(blades: u32) -> u32 {
    (LEAST_SLOTS..MOST_SLOTS).find(|n| 1 << n >= u64::from(blades) * 2).unwrap_or(MOST_SLOTS)
}

/// How far from the camera the blades' own motion is drawn, and how: `motion=` in the options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    /// 0: every blade.
    pub reach: f32,
    /// Each pixel drawn gets one fixed motion, to see what is drawn.
    pub show: bool,
}

impl Drawn {
    /// Past it a blade is a few pixels and its own move under one: made frames were as sharp with 20 as with every
    /// blade, for a tenth of the time.
    pub const DEFAULT: Self = Self { reach: 20.0, show: false };

    /// `None`: off.
    pub fn parse(options: &str) -> Option<Self> {
        let word = options.split([',', ' ']).find_map(|w| w.strip_prefix("motion="));
        match word {
            Some("0") => None,
            Some("show") => Some(Self { show: true, ..Self::DEFAULT }),
            Some("all") => Some(Self { reach: 0.0, ..Self::DEFAULT }),
            Some(reach) => {
                let reach = reach.parse().ok().filter(|r: &f32| r.is_finite() && *r > 1.0);
                Some(reach.map_or(Self::DEFAULT, |reach| Self { reach, ..Self::DEFAULT }))
            }
            None => Some(Self::DEFAULT),
        }
    }
}

/// Whether each frame's table is cleared and its blades counted, as before the generations: `clear` in the options.
pub fn clears(options: &str) -> bool {
    options.split([',', ' ']).any(|w| w == "clear")
}

/// Which frame a slot of the tables is of, in eight bits of its tag: a table is cleared once in 255 frames and not in
/// each. 0: none, the tables are cleared (`shaders/motion.glsl`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Generation {
    pub now: u32,
    stale: [bool; 2],
}

impl Generation {
    pub const NEW: Self = Self { now: 0, stale: [true; 2] };

    /// The next frame's, its blades going into table `at`: whether that is cleared first.
    pub fn next(&mut self, at: usize) -> bool {
        self.now += 1;
        if self.now > 255 {
            *self = Self { now: 1, ..Self::NEW };
        }
        core::mem::replace(&mut self.stale[at], false)
    }
}

/// What a pool's blades go by in a frame, as the game's program read it at the draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Goes {
    pub eye: [f32; 3],
    pub origin: [f32; 3],
    /// The width a unit of distance, and the fade's two terms.
    pub shape: [f32; 3],
    pub unfaded: bool,
}

/// A draw of a pool.
#[derive(Clone, Copy, Debug)]
pub struct Noted {
    pub pool: u64,
    /// The blades of four triangles, not of one.
    pub ribbon: bool,
    /// Its depth target.
    pub depth: u64,
    pub records: Buffer,
    /// How many records there is room for.
    pub room: u32,
    pub counts: Buffer,
    pub goes: Goes,
    /// The game's cut on the blade's outline, 0 none.
    pub cut: f32,
}

impl Noted {
    /// Or why not.
    fn read(seen: &Work<'_>, program: &Program<'_>) -> Result<Self, &'static str> {
        let float = |bank, word: u32| f32::from_bits(seen.constant(bank, word * 4));
        let pool = seen.address(0, POOL_AT);
        if pool == 0 || pool & 3 != 0 {
            return Err("the draw's program names no pool");
        }
        // (the game's own pool when the game sorted it)
        let ours = POOL.room(pool).filter(|r| r.filled);
        let (records, room) = match ours {
            Some(room) => (room.buffer, room.records),
            None => {
                let bytes = 64 + u64::from(POOL.records) * u64::from(POOL.stride);
                (Buffer::game(pool, bytes, false).ok_or("the pool's memory is not the GPU's")?, POOL.records)
            }
        };
        let goes = Goes {
            eye: [47, 51, 55].map(|w| float(3, w)),
            origin: [16, 17, 18].map(|w| float(4, w)),
            shape: [87, 96, 97].map(|w| float(4, w)),
            unfaded: seen.constant(4, 24 * 4) & 1 << 18 != 0,
        };
        let cut = f32::from_bits(seen.fragment_constant(5, 108 * 4));
        if ![goes.eye, goes.origin, goes.shape].as_flattened().iter().all(|v| v.is_finite()) {
            return Err("the draw's constants are not numbers");
        }
        Ok(Self {
            pool,
            ribbon: program.tag == "grass-ribbon",
            depth: program.depth,
            records,
            room,
            counts: counts_of(pool).ok_or("the pool's counts are not the GPU's")?,
            goes,
            cut: if cut > 0.0 && cut <= 1.0 { cut } else { 0.0 },
        })
    }
}

/// The draws the motion is made of: one a pool, the first into the scene's depth if there is one, else the first.
pub fn pick(noted: &[Noted], scene: u64) -> Vec<Noted> {
    let mut picked: Vec<Noted> = Vec::new();
    for n in noted {
        if let Some(p) = picked.iter_mut().find(|p| p.pool == n.pool) {
            if n.depth == scene && p.depth != scene {
                *p = *n;
            }
        } else if picked.len() < MOST_POOLS {
            picked.push(*n);
        }
    }
    picked
}

/// How a frame's blades go into its table.
#[derive(Clone, Copy, Debug)]
pub struct Table {
    /// Its slots, as a power of two.
    pub slots: u32,
    pub generation: u32,
    /// What becomes of the blades is counted.
    pub counted: bool,
}

/// The shaders' push constants (`P` in `shaders/motion.glsl`, in its order). `then`: what the same kind of blade went by
/// the frame before; without it nothing is paired and the pool is not drawn.
pub fn push(n: &Noted, then: Option<&Goes>, number: usize, t: Table, drawn: Drawn, tolerance: u32) -> [u32; 28] {
    let (now, was) = (&n.goes, then.unwrap_or(&n.goes));
    let row = |v: [f32; 3], last: u32| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), last];
    let bits = [drawn.show, then.is_some(), t.counted].iter().rev().fold(0, |bits, on| bits << 1 | u32::from(*on));
    let mode = bits | (number as u32) << 8 | t.slots << 16 | t.generation << 24;
    let rows = [
        row(now.eye, (n.records.skip() + u64::from(POOL.header)) as u32),
        row(was.eye, ((n.counts.skip() + 12) / 4) as u32),
        row(now.origin, n.room),
        row(was.origin, u32::from(n.ribbon)),
        row(now.shape, u32::from(now.unfaded)),
        row(was.shape, u32::from(was.unfaded)),
        [n.cut.to_bits(), tolerance, drawn.reach.to_bits(), mode],
    ];
    core::array::from_fn(|i| rows[i / 4][i % 4])
}

/// The two tables, this frame's and the frame before's in turn, and the counts and draws' words of the frame.
struct Tables {
    slots: u32,
    tables: [Own; 2],
    now: usize,
    generation: Generation,
}

/// What is kept from draw to draw and frame to frame.
pub struct Kept {
    noted: Vec<Noted>,
    noted_in: u64,
    tables: Option<Tables>,
    work: Option<Own>,
    /// What each kind's pools went by in the frame `then_frame`, in the order they came: the game gives a pool another
    /// address each frame.
    then: [Vec<Goes>; 2],
    then_frame: u64,
    count: Option<Read>,
    /// The slots of the table they were counted in.
    counted_in: u32,
    /// The most blades in reach the GPU counted.
    blades: u32,
    /// The frames until they are counted again.
    uncounted: u32,
    /// The frames until the log says how it goes.
    quiet: u64,
    /// The log has said why blades got no motion of their own.
    said: bool,
}

impl Kept {
    pub const NONE: Self = Self {
        noted: Vec::new(),
        noted_in: 0,
        tables: None,
        work: None,
        then: [Vec::new(), Vec::new()],
        then_frame: 0,
        count: None,
        counted_in: 0,
        blades: 0,
        uncounted: 0,
        quiet: 0,
        said: false,
    };

    /// Why the blades get no motion of their own, in the log once: their picture is only a little softer without.
    fn none(&mut self, why: &str) {
        if !core::mem::replace(&mut self.said, true) {
            log(&format!("grass motion: none of the blades' own: {why}"));
        }
    }

    /// A draw of a pool into the scene's depth.
    pub fn note(&mut self, seen: &Work<'_>, program: &Program<'_>) {
        if !matches!(program.tag, "grass-blade" | "grass-ribbon") || Drawn::parse(options()).is_none() {
            return;
        }
        if self.noted_in != frame() {
            self.noted.clear();
            self.noted_in = frame();
        }
        if self.noted.len() < 64 {
            match Noted::read(seen, program) {
                Ok(noted) => self.noted.push(noted),
                Err(why) => self.none(why),
            }
        }
    }

    /// The two tables with that many slots or more, never made smaller. New ones have nothing of the frame before. With no
    /// memory for larger ones the smaller stay: a blade with no room in them keeps the motion under it.
    fn tables_for(&mut self, slots: u32) -> Option<&mut Tables> {
        if self.tables.as_ref().is_none_or(|t| t.slots < slots)
            && let (Some(a), Some(b)) = (Own::new(SLOT_BYTES << slots), Own::new(SLOT_BYTES << slots))
        {
            log(&format!("grass motion: 2 tables of {} MB", (SLOT_BYTES << slots) >> 20));
            self.tables = Some(Tables { slots, tables: [a, b], now: 0, generation: Generation::NEW });
            self.then_frame = 0;
        }
        self.tables.as_mut()
    }

    /// The blades of the frame's pools into its table and, those the frame before had too, into the motion image.
    pub fn draw(&mut self, work: &mut Work<'_>, motion: &Motion) {
        let noted = core::mem::take(&mut self.noted);
        // (noted in a frame that had no upscale; or this frame's second upscale, whose table is made)
        if noted.is_empty() || self.noted_in != motion.frame || self.then_frame == motion.frame {
            return;
        }
        let Some(drawn) = Drawn::parse(options()) else { return };
        if !KEYS.ready() || !BLADES.ready() {
            self.none("its shaders cannot run here");
            return;
        }
        let pools = pick(&noted, motion.depth);
        if self.work.is_none() {
            self.work = Own::new(COUNTS_BYTES + 16 * MOST_POOLS as u64);
        }
        let Some(counts) = self.work.as_ref().map(|w| **w) else { return };
        let clears = clears(options());
        self.quiet = self.quiet.saturating_sub(1);
        self.uncounted = self.uncounted.saturating_sub(1);
        self.take_count();
        let counted = self.count.is_none() && (clears || self.uncounted == 0);
        let Some(t) = self.tables_for(slots_for(self.blades)) else { return };
        let (slots, now, then) = (t.slots, *t.tables[t.now], *t.tables[t.now ^ 1]);
        let clear = clears || t.generation.next(t.now);
        let table = Table { slots, generation: if clears { 0 } else { t.generation.now }, counted };
        let paired = motion.last != 0 && self.then_frame == motion.last;

        if clear {
            work.fill(now, 0);
        }
        work.fill(counts, 0);
        work.barrier(By::Copy, By::Compute);
        let mut kinds: [Vec<Goes>; 2] = [Vec::new(), Vec::new()];
        let mut draws = Vec::new();
        for (number, p) in pools.iter().enumerate() {
            let kind = usize::from(p.ribbon);
            let was = self.then[kind].get(kinds[kind].len()).filter(|_| paired);
            let words = push(p, was, number, table, drawn, motion.tolerance);
            work.compute(&KEYS, &[p.records, p.counts, now, then, counts], &words, [p.room.div_ceil(64), 1, 1]);
            if was.is_some() {
                draws.push((p, words, counts.part(COUNTS_BYTES + 16 * number as u64, 16)));
            }
            kinds[kind].push(p.goes);
        }
        work.barrier(By::Compute, By::CopyAndDraw);
        if counted {
            self.count = work.read_back(&[counts.part(0, COUNTS_BYTES)]);
            self.counted_in = slots;
            self.uncounted = COUNT_EVERY;
        }
        for (p, words, vertices) in draws {
            work.draw_motion(&BLADES, &[p.records, p.counts, then], &words, vertices);
        }
        // (the next frame fills or writes what this one read)
        work.barrier(By::CopyAndDraw, By::Copy);
        self.then = kinds;
        self.then_frame = motion.frame;
        if let Some(t) = &mut self.tables {
            t.now ^= 1;
        }
    }

    /// What became of the blades of a frame that was counted, once the GPU has answered. The tables go by it.
    fn take_count(&mut self) {
        let [all, reach, kept, no_room, found, leaning, shared, ..] = match self.count.take().map(Read::done) {
            Some(Ok(words)) => words,
            Some(Err(later)) => {
                self.count = Some(later);
                return;
            }
            None => return,
        };
        self.blades = self.blades.max(reach);
        if self.quiet == 0 {
            self.quiet = TELL;
            let slots = self.counted_in;
            log(&format!(
                "grass motion: of {all} blades {reach} are in reach: {kept} kept in 2^{slots} slots ({no_room} had no room, \
                 {shared} share a slot), {found} were there the frame before, {leaning} of them leaning otherwise"
            ));
        }
    }
}
