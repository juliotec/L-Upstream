//! What the engine's settings do to each other, the game's alone: the Quality preset's tables, Auto (this PC) (its
//! choice at a start, its Render resolution for the upscaler that runs, its tuning in play), a
//! low-spec first start, and the Render resolution held to the Upscaler's stops. The renderer reports facts (this PC's
//! hardware, what it measured in play) and runs the values it is given; it makes none of these rules. The Render
//! resolution's steps are also the renderer's (`gpu/vk/upscaler_rows.h`, which it runs): a test holds the two together.
//!
//! Values here are the options file's (a choice's `first` plus its index), as [`crate::options_store`] reads them.

/// The Upscaler row's canonical dense values (`game/upscalers.toml` order): Game's own, DLSS, FSR 3.1, FSR 4,
/// XeSS, Snapdragon GSR 2, MAKO Scaler, Off. Native AA at 100% is `{engine, twelfth = 12}`.
pub mod up {
    use host_sys::upscaler_spec::{UPSCALER_COUNT, Upscaler};

    /// The game's own network.
    pub const GAME: i64 = Upscaler::Game as i64;
    /// NVIDIA DLSS.
    pub const DLSS: i64 = Upscaler::Dlss as i64;
    /// AMD FSR 3.1.
    pub const FSR3: i64 = Upscaler::Fsr3 as i64;
    /// AMD FSR 4.
    pub const FSR4: i64 = Upscaler::Fsr4 as i64;
    /// Intel XeSS.
    pub const XESS: i64 = Upscaler::Xess as i64;
    /// Snapdragon GSR 2.
    pub const SGSR2: i64 = Upscaler::Sgsr2 as i64;
    /// MAKO's spatial upscaler.
    pub const MAKO: i64 = Upscaler::Mako as i64;
    /// No upscaler.
    pub const OFF: i64 = Upscaler::Off as i64;
    /// How many.
    pub const COUNT: i64 = UPSCALER_COUNT as i64;
}

fn spec_for(u: i64) -> &'static host_sys::upscaler_spec::UpscalerSpec {
    usize::try_from(u)
        .ok()
        .and_then(|i| host_sys::upscaler_spec::UPSCALER_SPECS.get(i))
        .unwrap_or(&host_sys::upscaler_spec::UPSCALER_SPECS[0])
}

fn percent(twelfth: i64) -> i64 {
    host_sys::scale_twelfth::percent_of_twelfth(twelfth)
}

/// `snap_render`: the Render resolution `v` on the stops the upscaler `u` takes.
#[must_use]
pub fn snap_render(u: i64, v: i64) -> i64 {
    i64::from(host_sys::upscaler_spec::snap_twelfth(spec_for(u).manual_twelfths, v))
}

/// The Render resolution Dynamic resolution's Off falls back to with none remembered: 8/12 (67 %).
pub const DEFAULT_FIXED_TWELFTH: i64 = host_sys::scale_twelfth::DEFAULT_FIXED_TWELFTH as i64;

/// Whether a Render resolution value is a fixed stop (a percentage), not Auto.
#[must_use]
pub fn fixed_stop(v: i64) -> bool {
    percent(v) != 0
}

/// `dynamic_resolution_on`: Dynamic resolution as its row shows it: on while Render resolution is Auto (0).
#[must_use]
pub fn dynamic_resolution_on(res: i64) -> bool {
    percent(res) == 0
}

/// `toggle_dynamic_resolution`: Dynamic resolution turned on or off, returning the new canonical Render resolution
/// twelfth (`0` = Auto when enabled; last fixed stop snapped to `u`'s manual stops when disabled), keeping the last
/// fixed stop in `last_fixed` across toggles (Quality 67 % with none). Never mutates `dlss`.
#[must_use]
pub fn toggle_dynamic_resolution(u: i64, res: i64, enable: bool, last_fixed: &mut i64) -> i64 {
    if enable {
        if percent(res) != 0 {
            *last_fixed = res;
        }
        return 0;
    }
    let pick = if percent(*last_fixed) != 0 { *last_fixed } else { DEFAULT_FIXED_TWELFTH };
    let snapped = snap_render(u, pick);
    if percent(snapped) != 0 { snapped } else { DEFAULT_FIXED_TWELFTH }
}

/// The capability that lets an Upscaler value run (`LsCapabilities.has`), `None` for those that always run.
fn upscaler_cap(u: i64) -> Option<&'static str> {
    spec_for(u).cap
}

/// The upscaler that runs for the Upscaler row's `u` on this PC: `u` when it can run here (`has` the capability's), else
/// the game's own, as the renderer falls back.
#[must_use]
pub fn running_upscaler(u: i64, has: impl Fn(&str) -> bool) -> i64 {
    if !(0..up::COUNT).contains(&u) {
        return up::GAME;
    }
    match upscaler_cap(u) {
        Some(cap) if !has(cap) => up::GAME,
        _ => u,
    }
}

/// The Quality preset's tiers' rows, Minimum to Ultra: Render resolution, Window scaling
/// filter, Sharpness, Frame pacing, Game speed and Profile.
/// Balanced, High, and Ultra ask for `12` (100%): on engines where 100% is full-scale Native AA (DLSS, FSR 4, XeSS),
/// [`preset_resolution_for`] caps `12` to `11` (92%) to match `main` and avoid 8 GB VRAM exhaustion with DLAA;
/// `Auto (this PC)` overrides resolution with `auto.resolution` / `best_step` (67% on temporal engines).
pub const PRESETS: [[i64; 6]; 5] = [
    [6, 2, 30, 1, 1, 1],  // Minimum (4GB VRAM / iGPU: 50%)
    [9, 2, 30, 1, 1, 0],  // Low (6GB VRAM: 75%)
    [12, 1, 30, 1, 1, 0], // Balanced (8GB VRAM: 100%)
    [12, 2, 40, 1, 1, 0], // High (12GB VRAM: 100%)
    [12, 2, 50, 1, 1, 0], // Ultra (16GB+ VRAM: 100%)
];
/// The keys of [`PRESETS`]' columns.
pub const PRESET_KEYS: [&str; 6] =
    ["resolution", "upscaling", "sharpness", "frame_pacing", "game_speed", "handheld_profile"];
/// The Quality preset's Auto (this PC).
pub const AUTO_PRESET: i64 = 6;

/// What Auto (this PC) chose for this PC (the renderer's `auto_choice`, from `LsCapabilities`): its tier (0 none yet),
/// Upscaler and Render resolution (0 the tier's).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutoChoice {
    /// 1 Minimum to 5 Ultra, 0 not known.
    pub tier: i64,
    /// Its Upscaler row value.
    pub upscaler: i64,
    /// Its Render resolution row value, 0 the tier's.
    pub resolution: i64,
}

impl AutoChoice {
    /// The choice for a game whose menu has the Upscaler row or not (`games::Game::without`): with none there is nothing to
    /// draw a smaller 3D up, so it stays on the game's own at the tier's Render resolution.
    #[must_use]
    pub fn with_upscaler_row(self, row: bool) -> Self {
        if row { self } else { Self { upscaler: up::GAME, resolution: 0, ..self } }
    }
}

/// Render resolution a preset tier's target maps to on `running`: caps `12` (100%) to `11` (92%) on engines whose
/// `100%` stop is full-scale Native AA (DLSS, FSR 4, XeSS), preserving `main`'s 92% ceiling on Balanced/High/Ultra.
fn preset_resolution_for(running: i64, target: i64) -> i64 {
    let capped = if target == 12 && spec_for(running).native_aa_label.is_some() { 11 } else { target };
    snap_render(running, capped)
}

/// The lines a Quality preset `p` sets, given the Upscaler row's value now and whether
/// an upscaler runs here. Custom (0) sets `memory_budget` alone; Auto (6) with no choice yet sets nothing. The preset
/// itself is not among them (the caller set it); the Shadow resolution's Auto is [`SHADOW_RESOLUTION`]'s.
#[must_use]
pub fn preset_lines(p: i64, dlss: i64, has: impl Fn(&str) -> bool, auto: AutoChoice) -> Vec<(&'static str, i64)> {
    if p == AUTO_PRESET {
        if auto.tier < 1 || auto.tier > 5 {
            return Vec::new();
        }
        // (the Upscaler first: the tier's Render resolution is snapped to it)
        let mut out = vec![("dlss", auto.upscaler)];
        out.extend(preset_lines(auto.tier, auto.upscaler, &has as &dyn Fn(&str) -> bool, AutoChoice::default()));
        let set = |out: &mut Vec<(&'static str, i64)>, k: &'static str, v: i64| {
            if let Some(l) = out.iter_mut().find(|l| l.0 == k) {
                l.1 = v;
            } else {
                out.push((k, v));
            }
        };
        if auto.tier == 1 {
            set(&mut out, "upscaling", 0);
            set(&mut out, "sharpness", 0);
        }
        set(&mut out, "handheld_profile", 0);
        if auto.resolution != 0 {
            set(&mut out, "resolution", snap_render(running_upscaler(auto.upscaler, &has), auto.resolution));
        }
        return out;
    }
    let mut out = Vec::new();
    if let Some(row) = usize::try_from(p - 1).ok().and_then(|i| PRESETS.get(i)) {
        out.extend(PRESET_KEYS.iter().zip(row).map(|(k, v)| (*k, *v)));
        let res = preset_resolution_for(running_upscaler(dlss, &has), row[0]);
        out[0].1 = res;
    }
    out.push(("memory_budget", p.clamp(0, 5)));
    out
}

/// The shadows system mod's setting a tier sets to its Auto (0): `(mod's key, value)`.
pub const SHADOW_RESOLUTION: (&str, i32) = ("shadow_resolution", 0);

/// A first start on a PC the renderer runs as low spec (`RX_VK_LOW_SPEC`, its capabilities' `low_spec`): Minimum's
/// rows, then the plain window scale, Minimum's mip trimming; the preset left as it is. `dlss`: the Upscaler row's value,
/// `has`: what runs here. With the Shadow resolution's Auto ([`SHADOW_RESOLUTION`]).
#[must_use]
pub fn low_spec_lines(dlss: i64, has: impl Fn(&str) -> bool) -> Vec<(&'static str, i64)> {
    vec![
        ("resolution", snap_render(running_upscaler(dlss, has), 6)),
        ("frame_pacing", 1),
        ("game_speed", 1),
        ("handheld_profile", 1),
        ("upscaling", 0),
        ("sharpness", 0),
        ("memory_budget", 1),
    ]
}

/// Whether Auto (this PC) sets its rows once the renderer knows the card: on a first start (no settings file) unless
/// `auto_off` (`RX_VK_AUTO_PRESET=0`, or a low-spec start); else on Auto when the hardware's `fingerprint` is not the
/// one it chose for before (`auto_for`, 0 none). A fingerprint of 0 (not known) sets nothing.
#[must_use]
pub fn auto_chooses(first: bool, preset: i64, fingerprint: u64, auto_for: u64, auto_off: bool) -> bool {
    if fingerprint == 0 || (first && auto_off) {
        return false;
    }
    first || (preset == AUTO_PRESET && fingerprint != auto_for)
}

/// The Render resolution Auto (this PC) moves to when the upscaler that runs is not the one it chose
/// (`resolution_for`): the tier's own while another runs and the resolution is still the choice's; the choice's again
/// once its upscaler runs and the resolution is the tier's own. `running`: the upscaler that runs for the Upscaler row,
/// `res` the Render resolution now; `None`: nothing to move.
#[must_use]
pub fn auto_resolution_for(auto: AutoChoice, running: i64, res: i64) -> Option<i64> {
    // (Off and the game's own never fall back: nothing is missing, so a step the tuning made to the tier's own share stays)
    if !(1..=5).contains(&auto.tier) || auto.upscaler == up::GAME || auto.upscaler == up::OFF || auto.resolution == 0 {
        return None;
    }
    let own = usize::try_from(auto.tier - 1).ok().and_then(|i| PRESETS.get(i)).map_or(0, |r| r[0]);
    let chosen = snap_render(auto.upscaler, auto.resolution);
    let to = if running != auto.upscaler && res == chosen && own != chosen {
        own
    } else if running == auto.upscaler && res == own && own != chosen {
        auto.resolution
    } else {
        return None;
    };
    let to = preset_resolution_for(running, to);
    (to != res).then_some(to)
}

/// What the renderer measured in play over its last windows (`LsRendererStatus.auto_load`, `gpu/vk/auto_settings.h`
/// `measure`): a fact, whatever the settings say; what to do with it is [`auto_tune`]'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    /// Frames missed (under 95 % of the cap) with the GPU over 90 % of the cap's frame time, the CPU not the limit.
    /// Whether a smaller picture would reach the cap is the renderer's other two bits ([`reach_gate`]).
    Over,
    /// Else frames missed, the GPU idle a quarter of the frame shown or more: the CPU holds it.
    CpuBound,
    /// The cap held, the GPU under 50 % of its frame time.
    Room,
    /// None of them (the GPU the limit where no smaller picture reaches the cap among them).
    Held,
}

impl Load {
    /// The status's number (`LS_LOAD_*`); `None` for 0, nothing measured yet.
    #[must_use]
    pub fn of(n: u8) -> Option<Self> {
        Some(match n {
            1 => Self::Over,
            2 => Self::CpuBound,
            3 => Self::Room,
            4 => Self::Held,
            _ => return None,
        })
    }
}

/// The most Render resolution steps Auto (this PC)'s tuning makes on one PC.
pub const AUTO_MAX_STEPS: i64 = 2;

/// A setting Auto (this PC)'s tuning lowers when frames are missed and the GPU is why ([`AUTO_RUNGS`]). Measured at
/// 4K in Hyrule Field on an RTX 5080, where 67 % to 100 % Render resolution cost 0.3 ms of a 3.9 ms frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rung {
    /// Sharpness to 0 % (the tier's 30 to 50 %): 0.2 ms.
    Sharpness,
    /// The DLSS model from the transformer (K) to NVIDIA's CNN ([`DLSS_MODEL_CNN`]): 0.7 ms, 11 % more frames. With DLSS
    /// beside the next frame (`RX_VK_ASYNC_DLSS`, now the default): 0.3 ms, 5 % more frames at 4K on an RTX 3080 Ti.
    DlssModel,
    /// The Render resolution one step smaller, at most [`AUTO_MAX_STEPS`] steps.
    Resolution,
}

/// The order Auto (this PC)'s tuning lowers its rungs in, one a measurement; the way back up is the other way round.
/// Sharpness last: a Render resolution a step smaller with sharpening kept drew crisper and faster than the larger one
/// at Sharpness 0 % (Radeon 860M, 1080p, every upscaler: 2 to 6 % more frames, where Sharpness to 0 % alone gave
/// about 1 %, nothing with MAKO). Reorder it here, and only here: no setting chooses it.
pub const AUTO_RUNGS: [Rung; 3] = [Rung::DlssModel, Rung::Resolution, Rung::Sharpness];

/// The DLSS model row's value for NVIDIA's CNN, preset E (`upscaler_rows.h` `MODEL_E`); its transformer K is 0.
pub const DLSS_MODEL_CNN: i64 = 4;

impl Rung {
    /// Its bit in [`Tuning::lowered`] (the Render resolution's steps are counted in [`Tuning::steps`]).
    const fn bit(self) -> u8 {
        match self {
            Self::Sharpness => 1,
            Self::DlssModel => 2,
            Self::Resolution => 0,
        }
    }
}

/// Whether the DLSS model rung changes what runs: DLSS runs (`running`, as [`running_upscaler`] says: none on AMD,
/// Intel or a card without it), its row is the transformer K (another is the player's), and the row decides the model:
/// `held`, the renderer's status says K already draws as the CNN on this card in DLSS's mode now
/// (`LS_ROW_DLSS_SMALL_VRAM`, `upscaler_rows.h` `cnn_for_vram`) or `RX_VK_DLSS_PRESET` holds the row.
#[must_use]
pub fn dlss_model_lowers(running: i64, model: i64, held: bool) -> bool {
    running == up::DLSS && model == 0 && !held
}

/// In [`Tuning::lowered`]: the player chose the DLSS model row (any value, K too), so it is theirs and no rung of
/// Auto's; kept when Auto's tuning begins again ([`Tuning::chosen_only`]).
pub const MODEL_CHOSEN: u8 = 4;

/// In [`Tuning::lowered`]: Auto set the CNN and the frames after it did not draw preset E (DLSS's feature was not made, or
/// DLSS stopped running): K put back, and the rung not tried again until Auto's tuning begins again.
pub const MODEL_UNDRAWN: u8 = 8;

/// In [`Tuning::lowered`]: the CNN Auto set was drawn (a measurement counted preset E): only then is it kept over a
/// restart. Until then a restart puts K back, so quitting before the first verdict leaves no CNN that never drew.
pub const MODEL_DREW: u8 = 16;

/// Auto (this PC)'s tuning so far, kept in the `auto_steps` setting (`<steps>,<went_down>[,<lowered>[,<undoing>]]`) so
/// a restart keeps the no-seesaw rule: at most [`AUTO_MAX_STEPS`] steps down, never one up after one down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tuning {
    /// The Render resolution steps made: up while none was down, else down, unless `undoing`.
    pub steps: i64,
    /// One of them, or a rung, was down.
    pub went_down: bool,
    /// The rungs it lowered ([`Rung::bit`]): only those are its own to put back; and [`MODEL_CHOSEN`].
    pub lowered: u8,
    /// After a step down, `steps` still counts its own steps up, undone one a measurement before any rung.
    pub undoing: bool,
}

impl Tuning {
    /// `auto_steps`'s text read (`"2,1"`, `"1,1,3"`, `"1,1,0,1"`); none for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut it = text.trim().split(',').map(|p| p.trim().parse::<i64>().ok());
        match (it.next().flatten(), it.next().flatten()) {
            (Some(s), Some(d)) => Self {
                steps: s.max(0),
                went_down: d != 0,
                lowered: it.next().flatten().and_then(|l| u8::try_from(l).ok()).unwrap_or(0),
                undoing: d != 0 && s > 0 && it.next().flatten().is_some_and(|u| u != 0),
            },
            _ => Self::default(),
        }
    }

    /// As `auto_steps` keeps it (a file from before the rungs reads the same).
    #[must_use]
    pub fn text(self) -> String {
        let (s, d, l) = (self.steps, u8::from(self.went_down), self.lowered);
        if self.undoing {
            format!("{s},{d},{l},1")
        } else if l == 0 {
            format!("{s},{d}")
        } else {
            format!("{s},{d},{l}")
        }
    }

    /// Its own steps up still to undo.
    #[must_use]
    pub const fn ups(self) -> i64 {
        if !self.went_down || self.undoing { self.steps } else { 0 }
    }

    /// Begun again: nothing made, the player's DLSS model kept theirs.
    #[must_use]
    pub const fn chosen_only(self) -> Self {
        Self { steps: 0, went_down: false, lowered: self.lowered & MODEL_CHOSEN, undoing: false }
    }

    /// Whether the CNN was tried and did not draw ([`MODEL_UNDRAWN`]).
    #[must_use]
    pub const fn model_undrawn(self) -> bool {
        self.lowered & MODEL_UNDRAWN != 0
    }

    /// Whether the CNN Auto set was seen drawing ([`MODEL_DREW`]).
    #[must_use]
    pub const fn model_drew(self) -> bool {
        self.lowered & MODEL_DREW != 0
    }

    /// Whether the player chose the DLSS model row.
    #[must_use]
    pub const fn model_chosen(self) -> bool {
        self.lowered & MODEL_CHOSEN != 0
    }

    /// Whether it lowered `r`.
    #[must_use]
    pub const fn has_lowered(self, r: Rung) -> bool {
        self.lowered & r.bit() != 0
    }

    /// `r` no longer its own to put back (the player chose it since).
    pub const fn forget(&mut self, r: Rung) {
        self.lowered &= !r.bit();
        if matches!(r, Rung::DlssModel) {
            self.lowered &= !MODEL_DREW;
        }
    }
}

/// What the tuning does with a measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tuned {
    /// The Render resolution to this: one step lighter or heavier.
    Step(i64),
    /// This rung to its lighter value (Sharpness 0, the DLSS model [`DLSS_MODEL_CNN`]).
    Lower(Rung),
    /// The CPU holds the frame rate: nothing changed, done for this run (not for good: early in play pipelines may
    /// still compile and textures stream in).
    CpuBound,
    /// Done on this PC (`auto_tuned` set to `auto_for`), the resolution kept.
    Settled,
}

/// The largest Render resolution the tuning raises to (`best_step`): Quality (67 %) for temporal engines, 100 %
/// for spatial engines; never a full-scale Native, whose larger images 8 GB cards ran out of memory with.
#[must_use]
pub fn best_step(u: i64) -> i64 {
    i64::from(spec_for(u).auto_tune_max_twelfth)
}

/// `step`: the upscaler `u`'s Render resolution step after `v` (`dir` > 0: the next, smaller one) or before it.
#[must_use]
pub fn step(u: i64, v: i64, dir: i64) -> i64 {
    i64::from(host_sys::upscaler_spec::step_twelfth(spec_for(u).manual_twelfths, v, dir))
}

/// `tune_step`: Auto (this PC)'s in-play tuning step after `v` (`dir` > 0: lighter, `dir` < 0: heavier).
/// Walks `auto_tune_twelfths` rather than the manual slider so Game's own still reaches 67% in two steps from 100%
/// (skipping manual 83%) and DLSS / FSR 4 / XeSS still step straight into their named modes
/// (Quality 67% -> Balanced 58% -> Performance 50% -> Ultra Performance 33%).
#[must_use]
pub fn tune_step(u: i64, v: i64, dir: i64) -> i64 {
    i64::from(host_sys::upscaler_spec::step_twelfth(spec_for(u).auto_tune_twelfths, v, dir))
}

/// The Render resolution steps Auto (this PC)'s tuning can still take: both, less the ones made; two while it undoes its own
/// steps up (they come first, then the tier's two below).
#[must_use]
pub const fn steps_left(t: Tuning) -> i64 {
    if t.ups() > 0 { AUTO_MAX_STEPS } else { AUTO_MAX_STEPS - t.steps }
}

/// The verdict where the renderer's reachability is taken over the steps Auto has left (the game's count, which the
/// renderer cannot see: after a restart, or undoing its own steps up, it would diverge): an [`Load::Over`] where a
/// Render resolution step is left to take and a picture that many steps down (`reach(n)`: the renderer's bit for one or
/// two) would not reach the cap is [`Load::Held`], as `main`. With none left (the smallest scale, both made, or the run
/// sets the Render resolution: `res_lowers` false) the other rungs are the game's to take, reached or not.
#[must_use]
pub fn reach_gate(
    load: Load,
    u: i64,
    res: i64,
    t: Tuning,
    res_lowers: bool,
    cpu_bound: bool,
    reach: impl Fn(i64) -> bool,
) -> Load {
    if load != Load::Over || percent(res) == 0 {
        return load;
    }
    let lighter = tune_step(u, res, 1);
    let left = steps_left(t);
    let can_step = res_lowers && lighter != 0 && percent(lighter) < percent(res) && left > 0;
    let reaches = can_step && reach(left.min(AUTO_MAX_STEPS));
    if cpu_bound {
        // (the renderer's Over here is only its two-step projection reaching: a CPU-bound frame rate is Over only where a
        // step Auto can still take reaches the cap; else it stays CPU-bound, nothing lowered)
        return if reaches { Load::Over } else { Load::CpuBound };
    }
    if can_step && !reaches { Load::Held } else { load }
}

/// Auto (this PC)'s tuning in play (the renderer's `auto_settings.h` rules, the game's now): `u` the upscaler that runs,
/// `res` the Render resolution, `lowers` whether a rung may move now (for the Render resolution: not set by this run,
/// either way; for the others: would change anything, its
/// value Auto's own, not the player's). Where frames are missed and the GPU is why, the first of [`AUTO_RUNGS`] that
/// can go lower does, one a measurement: the Render resolution one step smaller, at most [`AUTO_MAX_STEPS`]. With room
/// to spare and no step down before, one step larger, up to [`best_step`] (the rungs' way back up is the reverse order,
/// but the no-seesaw rule leaves only the Render resolution to rise, from the tier's own); else settled. `None`: no
/// steps to move along (Native, or Auto's dynamic share): nothing done.
#[must_use]
pub fn auto_tune(load: Load, u: i64, res: i64, t: &mut Tuning, lowers: impl Fn(Rung) -> bool) -> Option<Tuned> {
    if percent(res) == 0 {
        return None;
    }
    let (lighter, heavier) = (tune_step(u, res, 1), tune_step(u, res, -1));
    let can_lighter = lighter != 0 && percent(lighter) < percent(res);
    let can_heavier = heavier != 0 && percent(heavier) > percent(res) && percent(heavier) <= percent(best_step(u));
    // (a step up of its own is undone first, the way back being the reverse order: the tier's picture again)
    // (both its steps up spent too: each undone, one a measurement, before any rung or step below the tier's own)
    // (not where the run sets the Render resolution: nothing to undo then, and the other rungs go on)
    let undo_up = t.ups() > 0 && can_lighter && lowers(Rung::Resolution);
    let down = (load == Load::Over)
        .then(|| {
            AUTO_RUNGS.into_iter().find(|&r| match r {
                Rung::Resolution => can_lighter && lowers(r) && (undo_up || (t.ups() == 0 && t.steps < AUTO_MAX_STEPS)),
                Rung::DlssModel if t.model_chosen() || t.model_undrawn() => false,
                _ => !undo_up && !t.has_lowered(r) && lowers(r),
            })
        })
        .flatten();
    Some(match (load, down) {
        (_, Some(Rung::Resolution)) => {
            if undo_up {
                t.steps -= 1;
                t.undoing = t.steps > 0;
            } else {
                t.steps += 1;
            }
            t.went_down = true;
            Tuned::Step(lighter)
        }
        (_, Some(r)) => {
            t.lowered |= r.bit();
            t.undoing = t.ups() > 0;
            t.went_down = true;
            Tuned::Lower(r)
        }
        (Load::CpuBound, None) => Tuned::CpuBound,
        (Load::Room, None) if can_heavier && !t.went_down && t.steps < AUTO_MAX_STEPS && lowers(Rung::Resolution) => {
            t.steps += 1;
            Tuned::Step(heavier)
        }
        _ => Tuned::Settled,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn dynamic_resolution_toggles_as_the_renderers_row_did() {
        let mut last = DEFAULT_FIXED_TWELFTH;
        // (on from a fixed stop: Auto, the stop kept; off again: the stop back)
        assert_eq!(toggle_dynamic_resolution(up::DLSS, 7, true, &mut last), 0);
        assert_eq!(last, 7);
        assert!(dynamic_resolution_on(0) && !dynamic_resolution_on(7));
        assert_eq!(toggle_dynamic_resolution(up::DLSS, 0, false, &mut last), 7);
        // (on from fixed 100% Native AA: Auto, 12 kept; off: 12 again without touching dlss)
        assert_eq!(toggle_dynamic_resolution(up::DLSS, 12, true, &mut last), 0);
        assert_eq!(last, 12);
        assert_eq!(toggle_dynamic_resolution(up::DLSS, 0, false, &mut last), 12);
        assert!(!dynamic_resolution_on(12));
        // (none remembered: 8/12 = 67%)
        let mut none = 0;
        assert_eq!(toggle_dynamic_resolution(up::DLSS, 0, false, &mut none), DEFAULT_FIXED_TWELFTH);
    }

    use super::*;

    /// DLSS's Quality, 67 % (8/12).
    const QUALITY: i64 = DEFAULT_FIXED_TWELFTH;

    fn repo_file(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The numbers of `constexpr int <name>[] = {...};` in a C++ file.
    fn c_array(src: &str, name: &str) -> Vec<i64> {
        let at = src.find(&format!("constexpr int {name}[] = {{")).unwrap_or_else(|| panic!("{name} not found"));
        let body = &src[at..];
        let open = body.find('{').unwrap_or(0) + 1;
        let close = body.find('}').unwrap_or(0);
        body[open..close].split(',').map(|n| n.trim().parse().unwrap_or_else(|_| panic!("{name}: {n}"))).collect()
    }

    #[test]
    fn upscaler_spec_drives_render_resolution_stops() {
        use host_sys::upscaler_spec::{UPSCALER_SPECS, Upscaler, has_twelfth, spec_of};
        assert_eq!(spec_of(Upscaler::Game).manual_twelfths, UPSCALER_SPECS[up::GAME as usize].manual_twelfths);
        assert!(
            has_twelfth(spec_of(Upscaler::Game).manual_twelfths, 10),
            "Game's own manual stops include 83% (10/12)"
        );
        assert!(
            !has_twelfth(spec_of(Upscaler::Game).auto_tune_twelfths, 10),
            "Game's own Auto tuning omits 83% so two steps from 100% reach 67%"
        );
        assert_eq!(spec_of(Upscaler::Dlss).manual_twelfths, UPSCALER_SPECS[up::DLSS as usize].manual_twelfths);
        assert_eq!(spec_of(Upscaler::Fsr3).manual_twelfths, UPSCALER_SPECS[up::FSR3 as usize].manual_twelfths);
        assert_eq!(spec_of(Upscaler::Off).manual_twelfths, spec_of(Upscaler::Fsr3).manual_twelfths);
        assert_eq!(best_step(up::DLSS), 8);
        assert_eq!(best_step(up::XESS), 8);
        assert_eq!(best_step(up::GAME), 12);
        // (the DLSS model row's K and CNN E, Auto's DLSS model rung)
        let src = repo_file("gpu/vk/upscaler_rows.h");
        assert!(src.contains("enum { MODEL_K = 0, MODEL_M = 1, MODEL_L = 2, MODEL_DEFAULT = 3, MODEL_E = 4,"));
        assert_eq!(DLSS_MODEL_CNN, 4);
    }

    #[test]
    fn a_resolution_the_run_sets_does_not_stop_the_rungs_that_can_go() {
        // (two own steps up still to undo, the Render resolution not Auto's to move: Sharpness goes instead)
        let mut t = Tuning { steps: 1, went_down: false, lowered: 0, undoing: false };
        let lowers = |r| r != Rung::Resolution;
        assert_eq!(auto_tune(Load::Over, up::DLSS, 8, &mut t, lowers), Some(Tuned::Lower(Rung::DlssModel)));
        assert_eq!(auto_tune(Load::Over, up::DLSS, 8, &mut t, lowers), Some(Tuned::Lower(Rung::Sharpness)));
    }

    #[test]
    fn the_cnn_is_kept_over_a_restart_only_once_it_drew() {
        let mut t = Tuning { steps: 0, went_down: true, lowered: Rung::DlssModel.bit(), undoing: false };
        assert!(!t.model_drew());
        t.lowered |= MODEL_DREW;
        let again = Tuning::parse(&t.text());
        assert!(again.model_drew() && again.has_lowered(Rung::DlssModel));
        t.forget(Rung::DlssModel);
        assert!(!t.model_drew() && !t.has_lowered(Rung::DlssModel), "put back: not drawn any more either");
        assert!(!t.chosen_only().model_drew());
    }

    #[test]
    fn the_over_verdict_reaches_over_the_steps_left() {
        let none = Tuning::default();
        let reach_two = |n: i64| n >= 2;
        let reach_one = |n: i64| n >= 1;
        let never = |_: i64| false;
        let gate = |t: Tuning, res_lowers: bool, reach: &dyn Fn(i64) -> bool| {
            reach_gate(Load::Over, up::GAME, 8, t, res_lowers, false, reach)
        };
        assert_eq!(gate(none, true, &reach_two), Load::Over, "two steps left, two reach");
        assert_eq!(gate(none, true, &never), Load::Held, "two steps left, none reaches: as main");
        // (one spent, one left: the one step must reach, two reaching is no help)
        let one = Tuning { steps: 1, went_down: true, ..none };
        assert_eq!(steps_left(one), 1);
        assert_eq!(gate(one, true, &|n| n >= 2), Load::Held, "one step left, only two reach");
        assert_eq!(gate(one, true, &reach_one), Load::Over);
        // (both spent, or the run sets the row: the other rungs are reached, whatever the picture reaches)
        let two = Tuning { steps: 2, went_down: true, ..none };
        assert_eq!(gate(two, true, &never), Load::Over, "no step left");
        assert_eq!(gate(none, false, &never), Load::Over, "the run sets the Render resolution");
        // (undoing its own steps up: both of the tier's below are still to come, whatever the count)
        let undoing = Tuning { steps: 1, went_down: false, ..none };
        assert_eq!(steps_left(undoing), 2);
        assert_eq!(reach_gate(Load::Room, up::GAME, 8, none, true, false, never), Load::Room, "only Over is gated");
        // (a CPU-bound Over, the renderer's two-step projection reaching: Over only where a step left reaches)
        let cpu = |t: Tuning, reach: &dyn Fn(i64) -> bool| reach_gate(Load::Over, up::GAME, 8, t, true, true, reach);
        assert_eq!(cpu(none, &reach_two), Load::Over, "two steps left, two reach");
        assert_eq!(cpu(one, &|n| n >= 2), Load::CpuBound, "one step left, only two reach: still the CPU");
        assert_eq!(
            cpu(two, &reach_two),
            Load::CpuBound,
            "both steps spent, the bits set: nothing reachable, still the CPU"
        );
        assert_eq!(cpu(none, &never), Load::CpuBound);
        // (the smallest step already: nothing to step to)
        assert_eq!(reach_gate(Load::Over, up::GAME, 6, none, true, false, never), Load::Over);
    }

    #[test]
    fn off_uses_fsr3_steps() {
        use host_sys::upscaler_spec::{Upscaler, spec_of};
        assert_eq!(spec_of(Upscaler::Off).manual_twelfths, spec_of(Upscaler::Fsr3).manual_twelfths);
        assert_eq!(snap_render(up::OFF, 11), 11);
        assert_eq!(snap_render(up::OFF, 10), 10);
        assert_eq!(snap_render(up::OFF, 7), 7);
        assert_eq!(step(up::OFF, 12, 1), 11);
    }

    #[test]
    fn the_tiers_render_resolution_is_auto_settings() {
        // (Auto (this PC)'s tuning starts from its tier's Render resolution, gpu/vk/auto_settings.h kTierResolution,
        // index 0 none; the presets' column is the same)
        let tiers = c_array(&repo_file("gpu/vk/auto_settings.h"), "kTierResolution");
        assert_eq!(tiers[0], 0);
        assert_eq!(tiers[1..], PRESETS.map(|r| r[0]));
    }

    #[test]
    fn auto_leaves_the_3d_whole_in_a_game_without_the_upscaler_row() {
        let high = AutoChoice { tier: 4, upscaler: up::DLSS, resolution: 8 };
        let lines = preset_lines(AUTO_PRESET, 0, |_| true, high.with_upscaler_row(false));
        assert!(lines.contains(&("dlss", up::GAME)) && lines.contains(&("resolution", 12)), "{lines:?}");
        assert_eq!(high.with_upscaler_row(true), high);
    }

    #[test]
    fn auto_chooses_on_a_first_start_and_when_the_hardware_changes() {
        assert!(auto_chooses(true, 0, 7, 0, false), "a first start");
        assert!(!auto_chooses(true, 0, 7, 0, true), "RX_VK_AUTO_PRESET=0 or a low-spec first start: the defaults kept");
        assert!(!auto_chooses(true, 0, 0, 0, false), "no fingerprint yet: nothing");
        assert!(auto_chooses(false, AUTO_PRESET, 7, 6, false), "on Auto, another PC");
        assert!(!auto_chooses(false, AUTO_PRESET, 7, 7, false), "on Auto, the same PC");
        assert!(!auto_chooses(false, 3, 7, 6, false), "another preset: Auto never comes back by itself");
    }

    #[test]
    fn autos_render_resolution_follows_the_upscaler_that_runs() {
        // (High with DLSS Quality 67 % (8/12) chosen: the game's own runs instead (an old driver), back to the tier's own 100 % (12/12);
        // DLSS again, back to the choice; a step the tuning made is left alone)
        let high = AutoChoice { tier: 4, upscaler: up::DLSS, resolution: 8 };
        let chosen = snap_render(up::DLSS, 8);
        assert_eq!(auto_resolution_for(high, up::GAME, chosen), Some(12));
        assert_eq!(auto_resolution_for(high, up::DLSS, chosen), None, "DLSS chosen and running: as it is");
        assert_eq!(auto_resolution_for(high, up::DLSS, 12), Some(chosen), "DLSS running again at the tier's own");
        assert_eq!(tune_step(up::GAME, 12, 1), 9, "tuning's first down-step from 100 % is 75 %");
        assert_eq!(auto_resolution_for(high, up::GAME, tune_step(up::GAME, 12, 1)), None, "a step the tuning made");
        assert_eq!(step(up::GAME, 12, 1), 10, "manual Game's own step from 100 % lands on 83 %");
        assert_eq!(auto_resolution_for(high, up::GAME, step(up::GAME, 12, 1)), None, "manual 83 % is also left alone");
        // (Low with FSR 4 Performance 50 % (6/12), the game's own runs: Low's own 75 % (9/12))
        let low = AutoChoice { tier: 2, upscaler: up::FSR4, resolution: 6 };
        assert_eq!(auto_resolution_for(low, up::GAME, snap_render(up::FSR4, 6)), Some(9));
        let own = AutoChoice { tier: 3, upscaler: up::GAME, resolution: 0 };
        assert_eq!(auto_resolution_for(own, up::GAME, 12), None, "the game's own chosen: as it is");
        // (an integrated GPU beside 4 threads: Off at 33% (4/12), the tuning stepped it to 50% (6/12): not undone as a fallback)
        let off = AutoChoice { tier: 1, upscaler: up::OFF, resolution: 4 };
        assert_eq!(auto_resolution_for(off, up::OFF, 6), None, "Off chosen, tuned up to 50%: kept");
        assert_eq!(auto_resolution_for(off, up::OFF, 4), None, "Off chosen at 33%: as it is");
    }

    #[test]
    fn autos_tuning_steps_at_most_twice_and_never_back_up() {
        let none = |r| r == Rung::Resolution;
        let mut t = Tuning::default();
        // (the game's own at 100 % (12/12): frames missed with the GPU the cause -> 75 % (9/12), then 67 % (8/12) in two steps)
        assert_eq!(auto_tune(Load::Over, up::GAME, 12, &mut t, none), Some(Tuned::Step(9)));
        assert_eq!((t.steps, t.went_down), (1, true));
        assert_eq!(auto_tune(Load::Over, up::GAME, 9, &mut t, none), Some(Tuned::Step(8)), "second step reaches 67 %");
        assert_eq!(
            auto_tune(Load::Room, up::GAME, 8, &mut t, none),
            Some(Tuned::Settled),
            "after a step down, never up"
        );
        // (starting from manual 83 % (10/12) still steps down to 75 % -> 67 % and up to 100 %)
        let mut t = Tuning::default();
        assert_eq!(auto_tune(Load::Over, up::GAME, 10, &mut t, none), Some(Tuned::Step(9)));
        assert_eq!(auto_tune(Load::Over, up::GAME, 9, &mut t, none), Some(Tuned::Step(8)));
        let mut t = Tuning::default();
        assert_eq!(
            auto_tune(Load::Room, up::GAME, 9, &mut t, none),
            Some(Tuned::Step(12)),
            "room: one step heavier to 100 %"
        );
        assert_eq!(
            auto_tune(Load::Room, up::GAME, 12, &mut t, none),
            Some(Tuned::Settled),
            "at the best step: no further"
        );
        let mut t = Tuning::default();
        assert_eq!(
            auto_tune(Load::Room, up::DLSS, 8, &mut t, none),
            Some(Tuned::Settled),
            "DLSS's best is Quality, never Native"
        );
        let mut t = Tuning { steps: AUTO_MAX_STEPS, went_down: true, ..Tuning::default() };
        assert_eq!(auto_tune(Load::Over, up::GAME, 8, &mut t, none), Some(Tuned::Settled), "two steps: no third");
        let mut t = Tuning::default();
        assert_eq!(
            auto_tune(Load::CpuBound, up::GAME, 12, &mut t, none),
            Some(Tuned::CpuBound),
            "the CPU holds it: nothing changed"
        );
        assert_eq!(t.steps, 0);
        assert_eq!(
            auto_tune(Load::Over, up::GAME, 6, &mut t, none),
            Some(Tuned::Settled),
            "no lighter step left: kept"
        );
        assert_eq!(auto_tune(Load::Over, up::DLSS, 0, &mut t, none), None, "Auto's dynamic share: no steps");
        // (DLSS / FSR 4 / XeSS keep their 4-step Auto tuning ladder separate from the manual 92/83/75% stops:
        // an overload verdict from a saved 92% (11/12) moves straight to Quality 67% (8/12))
        let mut dlss_t = Tuning::default();
        assert_eq!(auto_tune(Load::Over, up::DLSS, 11, &mut dlss_t, none), Some(Tuned::Step(8)));
        assert_eq!(auto_tune(Load::Over, up::DLSS, 8, &mut dlss_t, none), Some(Tuned::Step(7)));
        assert_eq!(Tuning::parse("2,1"), Tuning { steps: 2, went_down: true, ..Tuning::default() });
        assert_eq!(Tuning::parse(""), Tuning::default());
        assert_eq!(Tuning { steps: 1, ..Tuning::default() }.text(), "1,0");
    }

    /// The GPU holds the frame rate back: the DLSS model first, then the Render resolution's two steps, then Sharpness,
    /// one a measurement (the renderer's measurement, 8 windows of 120 frames, is the wait between two), and never one
    /// back up after.
    #[test]
    fn autos_tuning_lowers_one_rung_a_measurement_sharpness_last() {
        let all = |_| true;
        let mut t = Tuning::default();
        let mut res = QUALITY;
        let mut made = Vec::new();
        for _ in 0..6 {
            match auto_tune(Load::Over, up::DLSS, res, &mut t, all) {
                Some(Tuned::Step(to)) => {
                    made.push(Rung::Resolution);
                    res = to;
                }
                Some(Tuned::Lower(r)) => made.push(r),
                _ => break,
            }
        }
        assert_eq!(made, [Rung::DlssModel, Rung::Resolution, Rung::Resolution, Rung::Sharpness], "one a measurement");
        assert_eq!(t, Tuning { steps: 2, went_down: true, lowered: 3, undoing: false });
        assert_eq!(Tuning::parse(&t.text()), t, "kept over a restart: {}", t.text());
        // (room to spare after a rung down: kept, settled; no seesaw)
        let mut t = Tuning::default();
        assert_eq!(auto_tune(Load::Over, up::DLSS, QUALITY, &mut t, all), Some(Tuned::Lower(Rung::DlssModel)));
        assert_eq!(auto_tune(Load::Room, up::DLSS, 6, &mut t, all), Some(Tuned::Settled), "never up after a rung down");
        // (frames held: nothing lowered)
        let mut t = Tuning::default();
        assert_eq!(auto_tune(Load::Held, up::DLSS, QUALITY, &mut t, all), Some(Tuned::Settled));
        assert_eq!(t, Tuning::default());
        // (a rung that would change nothing, or is the player's: the next one)
        let mut t = Tuning::default();
        let no_dlss_model = |r| r != Rung::DlssModel;
        assert_eq!(auto_tune(Load::Over, up::DLSS, QUALITY, &mut t, no_dlss_model), Some(Tuned::Step(7)));
        let mut t = Tuning::default();
        assert_eq!(
            auto_tune(Load::Over, up::GAME, 6, &mut t, no_dlss_model),
            Some(Tuned::Lower(Rung::Sharpness)),
            "no lighter step left: Sharpness"
        );
        let none = |r| r == Rung::Resolution;
        let mut t = Tuning::default();
        assert_eq!(
            auto_tune(Load::Over, up::GAME, 12, &mut t, none),
            Some(Tuned::Step(9)),
            "neither rung: the Render resolution, as before"
        );
    }

    /// A step up of its own, then frames missed: that step undone first (the tier's picture again), then the rungs.
    #[test]
    fn autos_own_step_up_is_undone_before_a_rung() {
        let all = |_| true;
        let mut t = Tuning::default();
        // (DLSS Balanced 58 %: room, up to Quality 67 %; then frames missed: back to 58 %, then the DLSS model)
        assert_eq!(auto_tune(Load::Room, up::DLSS, 7, &mut t, all), Some(Tuned::Step(QUALITY)));
        assert_eq!(auto_tune(Load::Over, up::DLSS, QUALITY, &mut t, all), Some(Tuned::Step(7)), "its own step undone");
        assert_eq!(auto_tune(Load::Over, up::DLSS, 7, &mut t, all), Some(Tuned::Lower(Rung::DlssModel)));
        // (both its steps spent going up, DLSS Performance 50 % to 58 % to 67 %: frames missed undo each, one a
        // measurement, before any rung; then the rungs and the two steps below the tier's own, never back up)
        let (bal, perf) = (7, 6);
        let mut t = Tuning::default();
        assert_eq!(auto_tune(Load::Room, up::DLSS, perf, &mut t, all), Some(Tuned::Step(bal)));
        assert_eq!(auto_tune(Load::Room, up::DLSS, bal, &mut t, all), Some(Tuned::Step(QUALITY)));
        assert_eq!(t.steps, AUTO_MAX_STEPS);
        assert_eq!(auto_tune(Load::Over, up::DLSS, QUALITY, &mut t, all), Some(Tuned::Step(bal)), "the second undone");
        assert_eq!(Tuning::parse(&t.text()), t, "kept over a restart: {}", t.text());
        assert_eq!(auto_tune(Load::Room, up::DLSS, bal, &mut t, all), Some(Tuned::Settled), "no seesaw");
        assert_eq!(auto_tune(Load::Over, up::DLSS, bal, &mut t, all), Some(Tuned::Step(perf)), "the first undone");
        assert_eq!(t.ups(), 0);
        assert_eq!(auto_tune(Load::Over, up::DLSS, perf, &mut t, all), Some(Tuned::Lower(Rung::DlssModel)));
        assert_eq!(auto_tune(Load::Over, up::DLSS, perf, &mut t, all), Some(Tuned::Step(4)));
    }

    /// A DLSS model the player chose, K as much as any other, is never Auto's rung, and stays theirs when Auto's tuning
    /// begins again.
    #[test]
    fn the_players_dlss_model_is_no_rung() {
        let all = |_| true;
        let mut t = Tuning { lowered: MODEL_CHOSEN, ..Tuning::default() };
        assert_eq!(auto_tune(Load::Over, up::DLSS, QUALITY, &mut t, all), Some(Tuned::Step(7)), "the model skipped");
        assert_eq!(Tuning::parse(&t.text()), t);
        let again = t.chosen_only();
        assert!(again.model_chosen() && again.steps == 0 && !again.went_down, "{again:?}");
        assert_eq!(Tuning::parse("1,1,0,1"), Tuning { steps: 1, went_down: true, lowered: 0, undoing: true });
        assert_eq!(Tuning::parse("0,1,0,1"), Tuning { went_down: true, ..Tuning::default() }, "nothing to undo");
    }

    /// The DLSS model rung changes nothing where DLSS does not run (AMD, Intel, the game's own), where the player chose
    /// another model, or where the row does not decide (K already the CNN on this card, `RX_VK_DLSS_PRESET`).
    #[test]
    fn the_dlss_model_rung_is_nvidias_transformer_alone() {
        assert!(dlss_model_lowers(up::DLSS, 0, false), "DLSS with K");
        for other in [up::GAME, up::FSR3, up::FSR4, up::XESS, up::SGSR2, up::OFF] {
            assert!(!dlss_model_lowers(other, 0, false), "{other}: no DLSS, nothing to lower");
        }
        assert!(!dlss_model_lowers(up::DLSS, 1, false), "the player's M: theirs");
        assert!(!dlss_model_lowers(up::DLSS, DLSS_MODEL_CNN, false), "the CNN already");
        assert!(!dlss_model_lowers(up::DLSS, 0, true), "K drawn as E on this card, or the switch holds the row");
    }

    #[test]
    fn a_low_spec_start_leaves_the_preset() {
        let low = low_spec_lines(up::GAME, |_| true);
        assert!(
            low.contains(&("resolution", 6)) && low.contains(&("memory_budget", 1)) && low.contains(&("upscaling", 0))
        );
        assert!(low.iter().all(|l| l.0 != "quality_preset"), "a low-spec start leaves the preset");
    }

    #[test]
    fn only_minimum_sets_the_handheld_profile() {
        let handheld: Vec<i64> = (1..AUTO_PRESET)
            .filter(|&p| preset_lines(p, up::GAME, |_| true, AutoChoice::default()).contains(&("handheld_profile", 1)))
            .collect();
        assert_eq!(handheld, [1]);
    }

    #[test]
    fn a_preset_snaps_its_resolution_to_the_upscaler() {
        let all = |_: &str| true;
        let none = |_: &str| false;
        // (Minimum's 50% (6/12) snaps directly; Balanced/High/Ultra cap 100% -> 92% (11/12) on Native-AA engines to match main)
        assert_eq!(preset_lines(1, up::DLSS, all, AutoChoice::default())[0], ("resolution", 6));
        assert_eq!(preset_lines(3, up::DLSS, all, AutoChoice::default())[0], ("resolution", 11));
        assert_eq!(preset_lines(3, up::FSR4, all, AutoChoice::default())[0], ("resolution", 11));
        assert_eq!(preset_lines(3, up::XESS, all, AutoChoice::default())[0], ("resolution", 11));
        assert_eq!(preset_lines(3, up::FSR3, all, AutoChoice::default())[0], ("resolution", 12));
        assert_eq!(preset_lines(3, up::GAME, all, AutoChoice::default())[0], ("resolution", 12));
        assert_eq!(preset_lines(3, up::DLSS, none, AutoChoice::default())[0], ("resolution", 12), "DLSS not here");
        assert_eq!(preset_lines(0, 0, all, AutoChoice::default()), [("memory_budget", 0)]);
        let a = preset_lines(AUTO_PRESET, 0, all, AutoChoice { tier: 1, upscaler: up::DLSS, resolution: 4 });
        assert!(
            a.contains(&("dlss", up::DLSS)) && a.contains(&("upscaling", 0)) && a.contains(&("handheld_profile", 0))
        );
        assert!(a.contains(&("resolution", 4)) && a.contains(&("memory_budget", 1)));
        assert!(preset_lines(AUTO_PRESET, 0, all, AutoChoice::default()).is_empty(), "no choice yet");
        assert_eq!(a[0], ("dlss", up::DLSS), "Auto's Upscaler first: the tier's Render resolution is snapped to it");
        for p in 0..=AUTO_PRESET {
            let auto = AutoChoice { tier: 3, upscaler: up::DLSS, resolution: 0 };
            assert!(
                preset_lines(p, 0, all, auto).iter().all(|l| l.0 != "output_res"),
                "{p}: no preset sets the Output resolution (read at the start, before the card is known)"
            );
        }
    }

    /// The settings a Quality preset sets (its columns, the Shadow resolution's Auto, the memory budget and the preset
    /// itself) turn the preset to Custom when they change, and every other saved setting is presetExempt and leaves it:
    /// but the Upscaler, which moves Render resolution to its own steps, so the preset's resolution may not hold.
    #[test]
    fn a_setting_no_preset_sets_leaves_the_preset_alone() {
        use api::settings::{SettingDecl, Store};
        let set: Vec<&str> =
            PRESET_KEYS.iter().copied().chain([SHADOW_RESOLUTION.0, "memory_budget", "quality_preset"]).collect();
        let decls: Vec<SettingDecl> =
            crate::options_store::area_decls().into_iter().filter(|d| d.store == Store::Options).collect();
        assert!(decls.len() >= 30, "{} saved settings", decls.len());
        for d in &decls {
            let wanted = !set.contains(&&*d.key) && d.key != "dlss";
            assert_eq!(d.preset_exempt, wanted, "{}: presetExempt", d.key);
        }
    }

    /// Frame generation, its multiplier, who makes the frames and the Game frame rate cap are no preset's: presetExempt,
    /// at once (no restart), and set by no preset's lines.
    #[test]
    fn presets_leave_frame_generation_and_the_frame_rate_cap() {
        let decls = crate::options_store::area_decls();
        for key in ["frame_generation", "frame_generation_multiplier", "frame_generation_by", "frame_rate_cap"] {
            let d = decls.iter().find(|d| d.key == key).unwrap_or_else(|| panic!("{key} declared"));
            assert!(d.preset_exempt && !d.restart, "{key}: a row a preset leaves alone, at once");
            for p in 0..=5 {
                assert!(
                    preset_lines(p, 0, |_| true, AutoChoice::default()).iter().all(|l| l.0 != key),
                    "{p} sets {key}"
                );
            }
            let auto = AutoChoice { tier: 3, upscaler: 1, resolution: 2 };
            assert!(preset_lines(AUTO_PRESET, 1, |_| true, auto).iter().all(|l| l.0 != key), "Auto sets {key}");
        }
        assert_eq!(decls.iter().find(|d| d.key == "frame_rate_cap").map(|d| &*d.label), Some("Game frame rate cap"));
    }
}
