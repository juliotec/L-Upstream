//! How many blades there are and where: the numbers `shaders/population.comp` runs on.

/// Blade counts, offsets, the end ring and the whole demand, as the shader keeps them.
pub const RING_BYTES: u64 = (8192 * 2 + 2) * 4;
/// The most blades the Density setting gives a patch.
pub const MOST_IN_A_PATCH: u32 = 150;
const BASE_FADE_POWER: f32 = 1.25;
/// The patches' pitch in the field Density is tuned for.
const REFERENCE_PITCH: f32 = 0.25;

/// The Density setting for an area whose patches are `pitch` apart. A finer atlas packs as many more patches into the same
/// ground at the same blades each: it gets fewer a patch, so the ground is as dense. A coarser one stays as it is.
pub fn quota(density: u32, pitch: Option<f32>) -> u32 {
    match pitch {
        Some(pitch) if density != 0 && pitch < REFERENCE_PITCH => {
            let ratio = pitch / REFERENCE_PITCH;
            ((density as f32 * ratio * ratio).round() as u32).max(1)
        }
        _ => density,
    }
}

/// The share of the grass round the player, the rest being round the camera: all of it while the camera is as near as
/// play has it, none once it is far away (a fly-over, a photo camera), and both circles in between. One circle sliding from
/// one to the other would cover neither where the reach is short.
pub fn player_share(camera: [f32; 3], player: [f32; 3]) -> f32 {
    const NEAR: f32 = 10.0;
    const FAR: f32 = 20.0;
    let apart = (camera[0] - player[0]).hypot(camera[2] - player[2]);
    if apart.is_nan() || apart >= FAR {
        return 0.0;
    }
    if apart <= NEAR {
        return 1.0;
    }
    let t = (FAR - apart) / (FAR - NEAR);
    t * t * (3.0 - 2.0 * t)
}

/// The one point the rings and the game's own range are measured from: it goes from the camera to the player with the
/// share, and never jumps.
pub fn centre(camera: [f32; 3], player: [f32; 3], share: f32) -> [f32; 3] {
    if share >= 1.0 {
        return player;
    }
    core::array::from_fn(|i| camera[i] + share * (player[i] - camera[i]))
}

/// The settings the grass is drawn with, together: a sample of the GPU's counts says which it is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Blades a patch, 0 none.
    pub density: u32,
    /// How far the grass goes.
    pub reach: u32,
    /// Where it begins to thin, in hundredths of the reach.
    pub fade_start: u32,
}

impl Settings {
    pub const NONE: Self = Self { density: 0, reach: 0, fade_start: 0 };
}

/// The fade grows steeper when the pools' draws would take more workgroups than the device runs, which would drop
/// blades where they stand, and eases again, a step at a time, once there has been room to spare for a while. A step back
/// makes up to 2.25 times the blades on even ground, so it is taken at a third of the limit and does not lead to and fro.
///
/// The exponent drawn with goes to a new power's over many frames, so that no blade comes or goes at once.
#[derive(Debug)]
pub struct AutoFade {
    settings: Settings,
    power: u32,
    since: u64,
    /// The counts in a row with room to spare.
    spare: u32,
    exponent: f32,
}

impl AutoFade {
    pub const NEW: Self = Self { settings: Settings::NONE, power: 0, since: 0, spare: 0, exponent: BASE_FADE_POWER };
    const STEEPEST: u32 = 64;
    /// The counts before a step back, five seconds or so.
    pub const PATIENCE: u32 = 300;

    /// The power of the fade to draw `frame` with.
    pub fn begin(&mut self, settings: Settings, frame: u64) -> u32 {
        if self.power == 0 || self.settings != settings {
            *self = Self { settings, power: 1, since: frame, ..Self::NEW };
        }
        self.power
    }

    /// The exponent of the next frame's fade, and whether it is the power's by now. A step makes no blade longer by more
    /// than a tenth (`blade_growth` in `shaders/population.comp`); towards a steeper fade it is three times as long, as
    /// blades are missing until then.
    pub fn exponent(&mut self) -> (f32, bool) {
        let to = fade_exponent(self.power);
        let step = 0.25 * self.exponent / self.settings.reach.max(6) as f32;
        self.exponent = to.clamp(self.exponent - step, self.exponent + 3.0 * step);
        (self.exponent, self.exponent == to)
    }

    /// The GPU's count of a frame drawn with that power. Whether the fade changed.
    pub fn observe(&mut self, settings: Settings, power: u32, frame: u64, groups: u32, limit: u32) -> bool {
        // (one of other settings, or of before the last change, says nothing of this fade)
        let of_this = settings == self.settings && power == self.power && frame >= self.since;
        if !of_this {
            return false;
        }
        self.spare = if groups <= limit / 3 { self.spare + 1 } else { 0 };
        let power = if groups > limit {
            (self.power + (self.power / 2).max(1)).min(Self::STEEPEST)
        } else if self.power > 1 && self.spare >= Self::PATIENCE {
            (self.power * 2).div_ceil(3).min(self.power - 1)
        } else {
            self.power
        };
        let changed = power != self.power;
        if changed {
            *self = Self { power, since: frame, spare: 0, ..*self };
        }
        changed
    }
}

/// The exponent of the thinning, for that power.
pub fn fade_exponent(power: u32) -> f32 {
    BASE_FADE_POWER + (power - 1) as f32
}

/// The room a list of `demand` blades gets: an eighth more, in whole steps.
pub fn room_for(demand: u32) -> u32 {
    const STEP: u64 = 65_536;
    let demand = u64::from(demand);
    u32::try_from((demand + demand / 8).next_multiple_of(STEP)).unwrap_or(u32::MAX)
}

/// The shader's push constants (`Controls` there, in its order).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    pub player: [f32; 2],
    pub camera: [f32; 2],
    pub player_share: f32,
    pub pitch: f32,
    pub reach: f32,
    pub fade_start: f32,
    pub patch_radius_min: f32,
    pub patch_radius_step: f32,
    pub inverse_reference_radius: f32,
    pub tiles: u32,
    pub terrain_base: u32,
    pub quota: u32,
    pub budget: u32,
    pub list_base: u32,
    pub dispatch_base: u32,
    pub mode: Mode,
    pub fade_exponent: f32,
    pub layout_word: u32,
}

/// The shader's passes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    /// Counts the blades of each ring.
    #[default]
    Count = 0,
    /// Gives each ring its place in the list, up to the budget.
    Place = 1,
    /// Writes them.
    Write = 2,
    /// Holds a pool's draw to the workgroups the device runs.
    Limit = 3,
    /// Makes the blades of a pool shorter that have just come, and those at the edge of the grass.
    Grow = 4,
}

impl Controls {
    pub fn words(&self) -> [u32; 20] {
        let f = f32::to_bits;
        [
            f(self.player[0]),
            f(self.player[1]),
            f(self.camera[0]),
            f(self.camera[1]),
            f(self.player_share),
            f(self.pitch),
            f(self.reach),
            f(self.fade_start),
            f(self.patch_radius_min),
            f(self.patch_radius_step),
            f(self.inverse_reference_radius),
            self.tiles,
            self.terrain_base,
            self.quota,
            self.budget,
            self.list_base,
            self.dispatch_base,
            self.mode as u32,
            f(self.fade_exponent),
            self.layout_word,
        ]
    }
}

/// The atlas's range of patch sizes: the smallest, a step of its 255, and one over the middle.
pub fn footprint(min: f32, max: f32) -> [f32; 3] {
    let valid = min.is_finite() && max.is_finite() && min >= 0.0 && max > 0.0 && min <= max;
    if valid { [min, (max - min) / 255.0, 2.0 / (min + max)] } else { [1.0, 0.0, 1.0] }
}
