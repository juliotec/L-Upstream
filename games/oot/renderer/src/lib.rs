//! The game's simulated grass, made by Longshot ([`README.md`](../README.md)). The game lists the blades in reach of the
//! camera, sorts them into two pools and draws those. With the grass setting on Longshot, its list is left out and
//! [`population`] fills one from the game's own map of patches, as dense and as far as the settings say; the game's
//! sorting and drawing go on, with room for as many blades as there are. [`motion`] tells an upscaler how each blade
//! moves.

mod motion;
mod population;
mod terrain;
#[cfg(test)]
mod tests;

use game_renderer::lists::{self, List, Lists, Point, Records, Variant};
use game_renderer::{
    Buffer, By, GameRenderer, Motion, Own, Package, Program, Read, Shader, State, Work, frame, log, max_groups,
    max_mesh_groups, player, setting, spirv,
};
use population::{AutoFade, Controls, Mode, RING_BYTES, Settings};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The terrain, the rings, the blade list and the counts of the work it starts.
static POPULATION: Shader = Shader::compute(c"turf_population", spirv!("oot/population.comp"), 4, 20);

/// The game's list of blades, and each of the two pools it sorts them into.
static BLADES: List = List { name: "blade list", header: 16, stride: 8, records: 143_360 };
static POOL: List = List { name: "blade pool", header: 16, stride: 48, records: 138_240 };
/// Where the program that sorts them has the pools' addresses.
const POOLS_AT: [u32; 2] = [0x60, 0x70];
/// The blades of a pool a mesh workgroup draws.
const BLADES_A_GROUP: u32 = 32;

static LISTS: Lists = Lists {
    name: "sim-turf-actor",
    variants: &[
        Variant {
            tag: Some("grass-pools"),
            records: &[
                Records { list: &BLADES, at: None, less: 1, stores: 0 },
                Records { list: &POOL, at: Some(POOLS_AT[0]), less: 0, stores: 10 },
                Records { list: &POOL, at: Some(POOLS_AT[1]), less: 0, stores: 10 },
            ],
            // (its fade by distance, which is from the camera: from the middle of Longshot's grass)
            point: Some(Point { bank: 3, from: 64, scale: 392, bias: 396 }),
        },
        Variant { tag: None, records: &[Records { list: &POOL, at: None, less: 0, stores: 0 }], point: None },
    ],
};

/// The package's rendering.
pub static RENDERER: Package = Package::new(
    &["grass-list", "grass-pools", "grass-blade", "grass-ribbon"],
    &[&POPULATION, &motion::KEYS, &motion::BLADES],
    &GRASS,
)
.with_lists(&LISTS);

static GRASS: Grass = Grass { kept: Mutex::new(Kept::NONE), motion: Mutex::new(motion::Kept::NONE) };

struct Grass {
    kept: Mutex<Kept>,
    motion: Mutex<motion::Kept>,
}

struct Kept {
    /// Longshot's grass is on.
    on: bool,
    settings: Settings,
    fade: AutoFade,
    /// What the last grass was drawn with: the power 0 while its exponent is on the way to another.
    drawn: (Settings, u32),
    /// The blades of each ring round the middle, for the list at each address.
    rings: Vec<(u64, Own)>,
    counts: Vec<Counts>,
    /// The grass that was filled last, and its atlas, until its pools are sorted.
    filled: Option<(Controls, Buffer)>,
    said: bool,
}

/// What the GPU counted of a frame's grass, on its way back.
struct Counts {
    read: Read,
    /// The list, and the two pools.
    lists: [u64; 3],
    settings: Settings,
    fade: u32,
    frame: u64,
}

impl Kept {
    const NONE: Self = Self {
        on: false,
        settings: Settings::NONE,
        fade: AutoFade::NEW,
        drawn: (Settings::NONE, 0),
        rings: Vec::new(),
        counts: Vec::new(),
        filled: None,
        said: false,
    };

    /// The counts that came: the lists get room for every blade there was, and the fade goes by how near the pools' draws
    /// are to what the device runs.
    fn take_counts(&mut self) {
        for c in core::mem::take(&mut self.counts) {
            let words = match c.read.done() {
                Ok(words) => words,
                Err(read) => {
                    self.counts.push(Counts { read, ..c });
                    continue;
                }
            };
            let [pools, demand] = [words[0].max(words[4]), words[8]];
            let room = population::room_for(demand);
            // (the list starts a dispatch, a workgroup for 64 blades)
            for (list, address, most) in [
                (&BLADES, c.lists[0], max_groups().saturating_mul(64)),
                (&POOL, c.lists[1], u32::MAX),
                (&POOL, c.lists[2], u32::MAX),
            ] {
                if list.room(address).is_some_and(|r| demand > r.records) {
                    list.want(address, room.min(most));
                }
            }
            if self.fade.observe(c.settings, c.fade, c.frame, pools, max_mesh_groups()) {
                log(&format!(
                    "grass: {demand} blades make {pools} mesh workgroups of {}: the fade goes from {} to {}",
                    max_mesh_groups(),
                    c.fade,
                    self.fade.begin(c.settings, c.frame)
                ));
            }
        }
    }
}

/// In a state's first word: Longshot's grass is on, there is a player, and the list is Longshot's (a state it was taken
/// with). The player's place is in the three words after it.
const ON: u64 = 1;
const PLAYER: u64 = 2;
const TAKEN: u64 = 4;

fn state_of(on: bool, player: Option<[f32; 3]>) -> State {
    let [x, y, z] = player.unwrap_or_default().map(|v| u64::from(v.to_bits()));
    let bits = if on { ON } else { 0 } | if player.is_some() { PLAYER } else { 0 };
    State { words: [bits | x << 32, y | z << 32] }
}
fn has(state: State, bit: u64) -> bool {
    state.words[0] & bit != 0
}
fn player_of(state: State) -> Option<[f32; 3]> {
    let [a, b] = state.words;
    has(state, PLAYER).then(|| [a >> 32, b & 0xffff_ffff, b >> 32].map(|v| f32::from_bits(v as u32)))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl GameRenderer for Grass {
    fn settings(&self) {
        let number = |key| setting(key).unwrap_or(0).max(0) as u32;
        let mut kept = lock(&self.kept);
        kept.on = setting(c"sim_turf_actor_renderer") == Some(1);
        kept.settings = Settings {
            density: number(c"sim_turf_actor_blades"),
            reach: number(c"sim_turf_actor_reach"),
            fade_start: number(c"sim_turf_actor_fade_start"),
        };
    }

    fn submitted(&self) -> State {
        let on = lock(&self.kept).on;
        state_of(on, if on { player() } else { None })
    }

    /// The game's list of blades is left out while Longshot fills it. Who fills a list is settled here, once a frame: the
    /// sorting of it may be of another submission.
    fn found(&self, work: &mut Work<'_>, program: &Program<'_>) -> bool {
        if program.tag != "grass-list" {
            return true;
        }
        let list = work.address(0, program.values[0] as u32);
        let ours = list != 0 && has(program.state, ON);
        if ours {
            let [bits, rest] = program.state.words;
            lists::take(list, &State { words: [bits | TAKEN, rest] });
        } else {
            lists::leave(list);
        }
        !ours
    }

    /// The list is filled right before the game sorts it.
    fn before(&self, work: &mut Work<'_>, program: &Program<'_>) -> bool {
        if program.tag != "grass-pools" || !has(program.state, TAKEN) {
            return true;
        }
        let mut kept = lock(&self.kept);
        kept.take_counts();
        let filled = POPULATION.ready() && kept.fill(work, program).is_some();
        if !filled && !core::mem::replace(&mut kept.said, true) {
            log("grass: the blade list to fill was not found: none is drawn");
        }
        filled
    }

    fn after(&self, work: &mut Work<'_>, program: &Program<'_>) {
        if program.tag == "grass-pools" && has(program.state, TAKEN) {
            let mut kept = lock(&self.kept);
            kept.count(work, program);
            let Some((controls, atlas)) = kept.filled.take() else { return };
            // (a pool has no more blades than the list. Few devices run fewer workgroups than the most it can have)
            if controls.budget.div_ceil(BLADES_A_GROUP) > max_mesh_groups() {
                limit(work);
            }
            grow(work, &controls, atlas);
        }
    }

    fn drawn(&self, seen: &Work<'_>, program: &Program<'_>) {
        lock(&self.motion).note(seen, program);
    }

    fn motion(&self, work: &mut Work<'_>, frame: &Motion) {
        lock(&self.motion).draw(work, frame);
    }
}

fn float(work: &Work<'_>, byte: u32) -> f32 {
    f32::from_bits(work.constant(3, byte))
}

/// The word of a list's buffer its records begin at.
fn first_record(list: &List, buffer: Buffer) -> u32 {
    ((buffer.skip() + u64::from(list.header)) / 4) as u32
}

/// The first words of a list, which its program or draw is started by.
fn counts_of(list: u64) -> Option<Buffer> {
    Buffer::game(list, 16, true)
}

impl Kept {
    /// The rings' buffer of the list at `address`.
    fn rings_of(&mut self, address: u64) -> Option<Buffer> {
        let at = match self.rings.iter().position(|(a, _)| *a == address) {
            Some(at) => at,
            None => {
                self.rings.push((address, Own::new(RING_BYTES)?));
                self.rings.len() - 1
            }
        };
        Some(*self.rings[at].1)
    }

    fn fill(&mut self, work: &mut Work<'_>, program: &Program<'_>) -> Option<()> {
        let address = program.indirect;
        let list = BLADES.room(address)?;
        let counts = counts_of(address)?;
        let pools = POOLS_AT.map(|at| POOL.room(work.address(0, at)));
        let [Some(first), Some(second)] = pools else { return None };
        // (a blade goes into either pool)
        let budget = list.records.min(first.records).min(second.records);
        let rings = self.rings_of(address)?;

        let player = player_of(program.state);
        // (where the program's own range is from. No place in it: there is no camera yet)
        let camera = [64, 68, 72].map(|at| float(work, at));
        let at_player = player.unwrap_or_default();
        let camera = if camera.iter().all(|v| v.abs() <= 1e6) { camera } else { at_player };
        let share = population::player_share(camera, at_player);
        let centre = population::centre(camera, at_player, share);
        // (a circle with no share is put on the other one, so it adds no ring and no tile)
        let of_player = if share > 0.0 { at_player } else { camera };
        let of_camera = if share < 1.0 { camera } else { at_player };

        let pitch = Some(float(work, 152) / 32.0).filter(|p| p.is_finite() && *p >= 0.01);
        let terrain = player.and(pitch).and_then(|_| terrain::read(work));
        let settings = self.settings;
        let fade = self.fade.begin(settings, frame());
        let (fade_exponent, there) = self.fade.exponent();
        self.drawn = (settings, if there { fade } else { 0 });
        let [patch_radius_min, patch_radius_step, inverse_reference_radius] =
            population::footprint(float(work, 312), float(work, 316));
        let mut controls = Controls {
            player: [of_player[0], of_player[2]],
            camera: [of_camera[0], of_camera[2]],
            player_share: share,
            pitch: pitch.unwrap_or(1.0),
            reach: settings.reach as f32,
            fade_start: settings.fade_start as f32 / 100.0,
            patch_radius_min,
            patch_radius_step,
            inverse_reference_radius,
            tiles: terrain.map_or(0, |t| t.tiles),
            terrain_base: terrain.map_or(0, |t| (t.buffer.skip() / 4) as u32),
            quota: player.map_or(0, |_| population::quota(settings.density, pitch)),
            budget,
            list_base: first_record(&BLADES, list.buffer),
            dispatch_base: (counts.skip() / 4) as u32,
            mode: Mode::Count,
            fade_exponent,
            layout_word: work.constant(3, 0x60),
        };

        // (the list's first words are the variant's point: LISTS)
        work.write(list.buffer, &centre.map(f32::to_bits));
        work.fill(rings, 0);
        work.barrier(By::Any, By::Any);
        let atlas = terrain.map_or(Buffer::NONE, |t| t.buffer);
        let buffers = [atlas, rings, list.buffer, counts];
        for mode in [Mode::Count, Mode::Place, Mode::Write] {
            controls.mode = mode;
            let tiles = if controls.quota == 0 { 0 } else { controls.tiles };
            let groups = if mode == Mode::Place { 1 } else { tiles };
            if groups != 0 {
                work.compute(&POPULATION, &buffers, &controls.words(), [groups, 1, 1]);
                work.barrier(By::Any, By::Any);
            }
        }
        self.filled = Some((controls, atlas));
        Some(())
    }

    /// The counts of what was just sorted, asked back.
    fn count(&mut self, work: &mut Work<'_>, program: &Program<'_>) {
        let pools = POOLS_AT.map(|at| work.address(0, at));
        let Some(rings) = self.rings_of(program.indirect) else { return };
        let [Some(first), Some(second)] = pools.map(counts_of) else { return };
        let words = |b: Buffer| b.part(b.skip(), 16);
        work.barrier(By::Compute, By::Copy);
        let read = work.read_back(&[words(first), words(second), rings.part(RING_BYTES - 4, 4)]);
        let (settings, fade) = self.drawn;
        let lists = [program.indirect, pools[0], pools[1]];
        self.counts.extend(read.map(|read| Counts { read, lists, settings, fade, frame: frame() }));
    }
}

/// Each pool's draw is held to the workgroups the device runs.
fn limit(work: &mut Work<'_>) {
    let pools = POOLS_AT.map(|at| counts_of(work.address(0, at)));
    work.barrier(By::Any, By::Any);
    for counts in pools.into_iter().flatten() {
        let controls = Controls {
            mode: Mode::Limit,
            budget: max_mesh_groups(),
            dispatch_base: (counts.skip() / 4) as u32,
            ..Controls::default()
        };
        work.compute(&POPULATION, &[Buffer::NONE, Buffer::NONE, Buffer::NONE, counts], &controls.words(), [1, 1, 1]);
    }
    work.barrier(By::Any, By::Any);
}

/// The pools' blades that have just come and those at the edge of the grass `of` made from `atlas` are cut shorter.
fn grow(work: &mut Work<'_>, of: &Controls, atlas: Buffer) {
    work.barrier(By::Compute, By::Compute);
    for address in POOLS_AT.map(|at| work.address(0, at)) {
        let (Some(room), Some(counts)) = (POOL.room(address), counts_of(address)) else { continue };
        let controls = Controls {
            mode: Mode::Grow,
            list_base: first_record(&POOL, room.buffer),
            dispatch_base: (counts.skip() / 4) as u32,
            ..*of
        };
        let buffers = [atlas, Buffer::NONE, room.buffer, counts];
        work.compute(&POPULATION, &buffers, &controls.words(), [of.budget.div_ceil(64), 1, 1]);
    }
    work.barrier(By::Compute, By::Any);
}
