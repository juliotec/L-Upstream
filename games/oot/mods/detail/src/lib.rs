//! Model and vegetation hooks adapted from siantm (#3082) and Jiro113 (#1784). Steady model detail: [`steady`].
mod steady;

use api::error::ApiError;
use api::mods::{Mod, ModCx, ModError};
use api::services::LogLevel;
use api::services::native::SiteHandler;
use api::settings::{SettingValue, view_distance as view};
use game_core::camera::{lens, steady as ask};
use game_core::mem;
use game_sites::{SharedSiteFn, SiteCx, SiteId};
use guest::GuestCtx;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

/// Native mod id.
pub const ID: &str = "system/detail";
/// A model-detail site's register past the 32 vector ones: the model in x(n - [`MODEL`]). Each such site is where a
/// model has read the scene's model LOD coefficient (scene+0xd90), which is scaled there, never where the scene stores
/// it: a read takes whatever the game stored, and a change of the setting reaches every model at once. A model with a
/// progressive transition (its +0x8b bit 0: the trees) keeps the game's own coefficient: scaled, a far pine drew as a
/// bare trunk (#3929), as the older port of these hooks found (#227).
const MODEL: usize = 32;
/// The flag of a model with a progressive transition: bit 0 of its byte at +0x8b.
const PROGRESSIVE: (u64, u8) = (0x8b, 1);
const SITES: [(&str, usize, &[usize]); 11] = [
    ("lod.modelCoefRead1", 0, &[4, MODEL + 25]),
    ("lod.modelCoefRead2", 0, &[4, MODEL + 24]),
    ("lod.modelCoefRead3", 0, &[4, MODEL + 25]),
    ("lod.modelCoefRead4", 0, &[10, MODEL + 22]),
    ("lod.modelCoefRead5", 0, &[5, MODEL + 8]),
    ("lod.modelCoefRead6", 0, &[5, MODEL + 20]),
    ("lod.modelCoefRead7", 0, &[4, MODEL + 20]),
    ("lod.modelCoefRead8", 0, &[5, MODEL + 23]),
    ("foliage.lodDistances", 1, &[8, 9, 11, 12, 13, 0]),
    ("foliage.undergrowthDistances", 1, &[8, 0]),
    ("foliage.groundDetail", 2, &[]),
];
const FACTORS: [&[f32]; 3] =
    [&[0.75, 0.88, 1., 1.25, 1.5, 2.], &[0.6, 0.75, 1., 1.25, 1.5], &[1., 1., 1.5, 2., 2.5, 3., 3.5, 4.]];

fn ground(end: f32, squared: f32, f: f32) -> Option<(f32, f32)> {
    if !(end > 0. && end < 1e9 && squared > 0. && squared < 1e9) {
        return None;
    }
    Some((end * f, squared * f * f))
}
fn apply(g: &mut GuestCtx<'_>, regs: &[usize], f: f32) {
    if f == 1. {
        return;
    }
    if regs.is_empty() {
        let sp = g.sp();
        if let (Some(a), Some(b)) = (mem::read::<f32>(sp, 0x16c), mem::read::<f32>(sp, 0x2b0))
            && let Some((end, sq)) = ground(a, b, f)
        {
            let _ = mem::write(sp, 0x16c, end);
            let _ = mem::write(sp, 0x2b0, sq);
        }
    } else if let &[coef, model] = regs
        && model >= MODEL
    {
        let model = g.x(model - MODEL);
        if model == 0 || !mem::read::<u8>(model, PROGRESSIVE.0).is_some_and(|b| b & PROGRESSIVE.1 != 0) {
            g.set_vreg_f32(coef, g.vreg_f32(coef) * f);
        }
    } else {
        for &reg in regs {
            g.set_vreg_f32(reg, g.vreg_f32(reg) * f);
        }
    }
}
// Both effects use the original per-view input on every draw, never the last scaled value.
const EFFECTS: [(&str, &str); 2] =
    [("bloom_resolution", "bloom.resolutionScale"), ("fog_resolution_limit", "volumeFog.resScale")];
const FOG_MOD: &str = "system/fog";
const FOG_OFF_KEY: &str = "fog_volumetric_off";
const FOG_PRESET_KEY: &str = "fog_preset";
const FOG_GROUND_ENABLED_KEY: &str = "fog_ground_enabled";
const FOG_SKY_ENABLED_KEY: &str = "fog_sky_enabled";
/// `system/fog` `fog_preset` choice indices matching `gpu/vk/settings/fog_settings.h`.
const FOG_PRESET_CLEAR_GROUND: i64 = 2;
const FOG_PRESET_CLEAR_SKY: i64 = 3;
const FOG_PRESET_FULLY_CLEAR: i64 = 4;
const FOG_PRESET_CUSTOM: i64 = 5;
/// `volumeFog.resScale` cap when both volumetric fog layers are off (`32x18x24` froxels).
const FOG_OFF_SCALE: f32 = 0.25;
/// `volumeFog.resScale` `[X, Y, Z]` cap when Ground fog is off and only distant Sky fog runs (`64x36x24`).
const FOG_SKY_ONLY_SCALES: [f32; 3] = [0.5, 0.5, 0.25];
const DOF_KEY: &str = "depth_of_field";
const DOF_SITE: &str = "dof.enable";
/// The register holding the DoF object's enable byte (`w8`) at `dof.enable`.
const DOF_ENABLE_REG: usize = 8;

fn disable_dof(g: &mut GuestCtx<'_>) {
    g.set_w(DOF_ENABLE_REG, 0);
}

fn on_dof_enable(scx: &mut SiteCx<'_, '_>) -> i32 {
    let answer = scx.next();
    disable_dof(scx.guest());
    answer
}
/// Choice index selecting automatic low-VRAM scaling for `bloom_resolution` and `fog_resolution_limit`.
const EFFECT_AUTO: i64 = 3;
/// Lowest discrete-GPU VRAM (MiB) where automatic low-VRAM effect scaling reaches its floor (`0.50`).
const LOW_VRAM_FLOOR_MB: u32 = 2048;
/// Discrete-GPU VRAM ceiling (MiB) for automatic low-VRAM effect scaling, matching `device_policy.h` (`3584 MiB`).
const LOW_VRAM_CEIL_MB: u32 = 3584;
/// Minimum automatic resolution scale applied to bloom and volumetric fog on low-VRAM discrete GPUs.
const LOW_VRAM_MIN_SCALE: f32 = 0.50;

fn scale(choice: i64) -> f32 {
    match choice {
        0 => 0.5,
        1 => 0.75,
        _ => 1.0,
    }
}
/// Smooth low-VRAM resolution scale for bloom and volumetric fog on discrete GPUs with `< 3584 MiB`:
/// linear from `0.50` at `<= 2048 MiB` to `1.00` at `>= 3584 MiB` (e.g. `2816 MiB` -> `0.75`).
/// Integrated GPUs, unknown VRAM (`0`), and `>= 3584 MiB` discrete GPUs return `1.00`.
fn low_vram_effect_scale(vram_mb: u32, integrated: bool) -> f32 {
    if integrated || vram_mb == 0 || vram_mb >= LOW_VRAM_CEIL_MB {
        return 1.0;
    }
    if vram_mb <= LOW_VRAM_FLOOR_MB {
        return LOW_VRAM_MIN_SCALE;
    }
    let span = (LOW_VRAM_CEIL_MB - LOW_VRAM_FLOOR_MB) as f32;
    let t = (vram_mb - LOW_VRAM_FLOOR_MB) as f32 / span;
    LOW_VRAM_MIN_SCALE + (1.0 - LOW_VRAM_MIN_SCALE) * t
}
fn effective_effect_scale(choice: i64, vram_mb: u32, integrated: bool) -> f32 {
    if choice == EFFECT_AUTO { low_vram_effect_scale(vram_mb, integrated) } else { scale(choice) }
}
/// Active `(ground_off, sky_off)` layer state from `system/fog` settings.
fn fog_layers_off(volumetric_off: bool, preset: i64, ground_enabled: i64, sky_enabled: i64) -> (bool, bool) {
    if volumetric_off {
        return (true, true);
    }
    match preset {
        FOG_PRESET_FULLY_CLEAR => (true, true),
        FOG_PRESET_CLEAR_GROUND => (true, false),
        FOG_PRESET_CLEAR_SKY => (false, true),
        FOG_PRESET_CUSTOM => (ground_enabled == 0, sky_enabled == 0),
        _ => (false, false),
    }
}
/// Per-axis `[X, Y, Z]` cap for `volumeFog.resScale` based on active Ground/Sky fog layers.
/// Always takes `min` with `limit` so a lower explicit or low-VRAM Auto cap is never raised.
/// Disabled on Direct3D 12 (`renderer == 1`), where Vulkan fog overrides do not run.
fn fog_scales(limit: f32, volumetric_off: bool, preset: i64, ground_enabled: i64, sky_enabled: i64) -> [f32; 3] {
    let (ground_off, sky_off) = fog_layers_off(volumetric_off, preset, ground_enabled, sky_enabled);
    if ground_off && sky_off {
        let cap = limit.min(FOG_OFF_SCALE);
        [cap, cap, cap]
    } else if ground_off {
        [limit.min(FOG_SKY_ONLY_SCALES[0]), limit.min(FOG_SKY_ONLY_SCALES[1]), limit.min(FOG_SKY_ONLY_SCALES[2])]
    } else {
        [limit, limit, limit]
    }
}
/// Live fog layer state: prefers `settings_link::now()` (which `republish()` updates across per-area switches,
/// `fog_use_global_settings` toggles, and `fog_reset_*`), falling back to `Published` settings when no host
/// snapshot has been published yet. Returns `[limit; 3]` on Direct3D 12 (`renderer == 1`), where `system/fog` overrides
/// are inactive and full volumetric fog renders on screen.
fn live_fog_scales(
    limit: f32,
    fallback_off: bool,
    fallback_preset: i64,
    fallback_ground: i64,
    fallback_sky: i64,
) -> [f32; 3] {
    if host_sys::settings_link::status().is_some_and(|s| s.renderer == 1) {
        return [limit, limit, limit];
    }
    if let Some(s) = host_sys::settings_link::now() {
        fog_scales(
            limit,
            s.fog_volumetric_off != 0,
            i64::from(s.fog_preset),
            i64::from(s.fog_ground_enabled),
            i64::from(s.fog_sky_enabled),
        )
    } else {
        fog_scales(limit, fallback_off, fallback_preset, fallback_ground, fallback_sky)
    }
}
fn capped(value: f32, cap: f32) -> Option<f32> {
    (cap < 1.0 && value.is_finite() && value > cap).then_some(cap)
}
fn apply_fog_scales(g: &mut GuestCtx<'_>, scales: [f32; 3]) {
    if scales == [1.0, 1.0, 1.0] {
        return;
    }
    let fog = g.x(19);
    if fog == 0 {
        return;
    }
    for (offset, cap) in [0x1168, 0x116c, 0x1170].into_iter().zip(scales) {
        if let Some(v) = mem::read::<f32>(fog, offset).and_then(|v| capped(v, cap)) {
            let _ = mem::write(fog, offset, v);
        }
    }
}
fn effect(g: &mut GuestCtx<'_>, site: &str, factor: f32) {
    if factor == 1.0 {
        return;
    }
    if site == "bloom.resolutionScale" {
        g.set_vreg_f32(10, g.vreg_f32(10) * factor);
    } else if site == "volumeFog.resScale" {
        apply_fog_scales(g, [factor, factor, factor]);
    }
}
#[derive(Default)]
/// Main-thread settings shared with the foliage and scene workers.
pub struct Detail {
    revision: usize,
    effects: [Arc<AtomicU32>; 2],
    factors: [Arc<AtomicU32>; 3],
    dof_off: Option<SiteHandler>,
    /// Steady model detail's handlers, on the sites only while the setting is on or the head asks ([`wanted`]), and
    /// when its line was last said (ns).
    steady: Vec<SiteHandler>,
    steady_told: i64,
    /// The camera's pose source asked for steady decisions at the last refresh (`game_core::camera::steady`).
    asked: bool,
    /// The line "on while the head drives the camera" was said, and its pair is owed when the ask ends.
    said_on: bool,
    /// Latched `(vram_mb, integrated)` from `capabilities()`, read once after the renderer publishes `vk`.
    vram_caps: Option<(u32, bool)>,
    /// Whether the automatic low-VRAM bloom/fog scaling line has been logged.
    said_low_vram: bool,
}

/// Whether Steady model detail's handlers are wanted: the row's own choice, on while the camera's pose source asks for
/// steady decisions (the headset's head in Third person: `game_core::camera::steady`).
#[must_use]
fn wanted(row: bool, asked: bool) -> bool {
    row || asked
}

/// Steady model detail's setting.
const STEADY: &str = "steady_detail";
/// How often steady model detail's line is said while its handlers are on.
const STEADY_EVERY_NS: i64 = 30_000_000_000;
impl Detail {
    fn refresh(&mut self, cx: &mut ModCx<'_>) {
        self.revision = view::revision();
        let row = matches!(cx.settings().get(STEADY), Ok(SettingValue::Bool(true)));
        let asked = ask::asked();
        let changed = asked != self.asked;
        if changed {
            self.asked = asked;
            steady::set_watching(asked);
        }
        let steady = wanted(row, asked);
        if steady != !self.steady.is_empty() {
            self.set_steady(cx, steady);
        }
        // (the pair of lines: "on" once the head's ask put the handlers on that the row would not, "again" when that
        // ask ends)
        if changed && asked && !row && !self.steady.is_empty() {
            self.said_on = true;
            cx.api.log(LogLevel::Info, "steady model detail: on while the head drives the camera");
        } else if changed && !asked && self.said_on {
            self.said_on = false;
            cx.api.log(LogLevel::Info, "steady model detail: the row's own choice again");
        }
        if self.vram_caps.is_none()
            && let Some(c) = host_sys::settings_link::capabilities()
        {
            // ("laptop" in caps.cpp is set strictly for VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU)
            self.vram_caps = Some((c.vram_mb, c.has("laptop")));
        }
        let (vram_mb, integrated) = self.vram_caps.unwrap_or((0, false));
        let auto_scale = low_vram_effect_scale(vram_mb, integrated);
        let mut auto_applied = [false; 2];
        for (i, ((key, _), factor)) in EFFECTS.into_iter().zip(&self.effects).enumerate() {
            let choice = match cx.settings().get(key) {
                Ok(SettingValue::Int(c)) => c,
                _ => EFFECT_AUTO,
            };
            let value = effective_effect_scale(choice, vram_mb, integrated);
            auto_applied[i] = choice == EFFECT_AUTO && auto_scale < 1.0;
            factor.store(value.to_bits(), Ordering::Relaxed);
        }
        if !self.said_low_vram && (auto_applied[0] || auto_applied[1]) {
            self.said_low_vram = true;
            let what = match auto_applied {
                [true, true] => "bloom and fog",
                [true, false] => "bloom",
                _ => "fog",
            };
            cx.api.log(
                LogLevel::Info,
                &format!(
                    "detail: {what} resolution scaled to {:.0}% (low VRAM, {vram_mb} MB discrete GPU)",
                    auto_scale * 100.0
                ),
            );
        }
        for (i, f) in self.factors.iter().enumerate() {
            let (key, auto) = view::ROWS[i];
            let choice = match cx.settings().get(key) {
                Ok(SettingValue::Int(c)) => c,
                _ => auto,
            };
            let n = usize::try_from(view::resolve(i, choice, view::current())).unwrap_or(usize::MAX);
            f.store(FACTORS[i].get(n).copied().unwrap_or(1.).to_bits(), Ordering::Relaxed);
        }
    }

    fn follow_dof(&mut self, cx: &mut ModCx<'_>) -> Result<(), ModError> {
        let enabled = cx.settings().get_bool(DOF_KEY).unwrap_or(true);
        if enabled {
            if let Some(h) = self.dof_off.take() {
                cx.api.site_handler_remove(h);
            }
        } else if self.dof_off.is_none() {
            self.dof_off = Some(cx.api.site_handler_fn(DOF_SITE, 0, on_dof_enable)?);
        }
        Ok(())
    }
}
impl Detail {
    /// Steady model detail's handlers on or off (the row, or the head's ask: [`wanted`]): put on the sites or taken
    /// off, so with them off nothing of it runs at the sites, and the core keeps camera zero's lens only while they are
    /// on.
    fn set_steady(&mut self, cx: &mut ModCx<'_>, on: bool) {
        for handler in self.steady.drain(..) {
            cx.api.site_handler_remove(handler);
        }
        lens::keep_own(on);
        if !on {
            steady::retire();
            return;
        }
        let round = steady::forget();
        // (the counts start with the line: none left from before the handlers went off)
        steady::take();
        steady::take_watched();
        let mut sites: Vec<(&'static str, SharedSiteFn)> = vec![
            ("lod.snapshotBuilt", Arc::new(move |scx: &mut SiteCx<'_, '_>| steady::on_built(scx, round))),
            ("lod.modelSize", Arc::new(move |scx: &mut SiteCx<'_, '_>| steady::on_routine(scx, round))),
        ];
        for (name, item, offset, snapshot, place) in steady::INLINE {
            sites.push((
                name,
                Arc::new(move |scx: &mut SiteCx<'_, '_>| steady::on_inline(scx, item, offset, snapshot, place, round)),
            ));
        }
        for (name, item, offset, value, read) in steady::READS {
            sites.push((
                name,
                Arc::new(move |scx: &mut SiteCx<'_, '_>| steady::on_read(scx, item, offset, value, read, round)),
            ));
        }
        let added = all_or_none(
            cx,
            sites,
            |cx: &mut ModCx<'_>, name, handler| cx.api.site_handler(name, 0, handler),
            |cx: &mut ModCx<'_>, handler| cx.api.site_handler_remove(handler),
        );
        match added {
            Ok(handlers) => {
                self.steady = handlers;
                self.steady_told = host_sys::time::now_ns();
            }
            Err((name, e)) => {
                lens::keep_own(false);
                steady::retire();
                cx.api.log(LogLevel::Warn, &format!("steady model detail: {name}: {e}; it does nothing"));
            }
        }
    }
}

/// Each of `items` put on with `add`, all or none: at the first that fails, the ones already on are taken off with
/// `remove`, in the order they were put on, and the name that failed comes back with its error.
fn all_or_none<C, T, H, E>(
    cx: &mut C,
    items: Vec<(&'static str, T)>,
    add: impl Fn(&mut C, &'static str, T) -> Result<H, E>,
    remove: impl Fn(&mut C, H),
) -> Result<Vec<H>, (&'static str, E)> {
    let mut on = Vec::with_capacity(items.len());
    for (name, item) in items {
        match add(cx, name, item) {
            Ok(handler) => on.push(handler),
            Err(e) => {
                for handler in on {
                    remove(cx, handler);
                }
                return Err((name, e));
            }
        }
    }
    Ok(on)
}
impl Mod for Detail {
    fn start(&mut self, cx: &mut ModCx<'_>) -> Result<(), ModError> {
        cx.api.require(api::bindings::Permission::HooksUnsafe)?;
        if SiteId::by_name(DOF_SITE).is_none() {
            return Err(ApiError::not_available(&format!("the hook site {DOF_SITE}")).into());
        }
        self.refresh(cx);
        for (name, row, regs) in SITES {
            let factor = self.factors[row].clone();
            let handler = move |scx: &mut SiteCx<'_, '_>| {
                let answer = scx.next();
                apply(scx.guest(), regs, f32::from_bits(factor.load(Ordering::Relaxed)));
                answer
            };
            let _ = cx.api.site_handler(name, 0, Arc::new(handler))?;
        }
        let fog_off = cx.settings().published_of::<bool>(FOG_MOD, FOG_OFF_KEY).ok();
        let fog_preset = cx.settings().published_of::<i64>(FOG_MOD, FOG_PRESET_KEY).ok();
        let fog_ground = cx.settings().published_of::<i64>(FOG_MOD, FOG_GROUND_ENABLED_KEY).ok();
        let fog_sky = cx.settings().published_of::<i64>(FOG_MOD, FOG_SKY_ENABLED_KEY).ok();
        for ((_, site), value) in EFFECTS.into_iter().zip(&self.effects) {
            let factor = value.clone();
            if site == "volumeFog.resScale" {
                let fog_off = fog_off.clone();
                let fog_preset = fog_preset.clone();
                let fog_ground = fog_ground.clone();
                let fog_sky = fog_sky.clone();
                let handler = move |scx: &mut SiteCx<'_, '_>| {
                    let answer = scx.next();
                    let limit = f32::from_bits(factor.load(Ordering::Relaxed));
                    let scales = live_fog_scales(
                        limit,
                        fog_off.as_ref().is_some_and(|p| p.get()),
                        fog_preset.as_ref().map_or(0, |p| p.get()),
                        fog_ground.as_ref().map_or(-1, |p| p.get()),
                        fog_sky.as_ref().map_or(-1, |p| p.get()),
                    );
                    apply_fog_scales(scx.guest(), scales);
                    answer
                };
                let _ = cx.api.site_handler(site, 0, Arc::new(handler))?;
            } else {
                let handler = move |scx: &mut SiteCx<'_, '_>| {
                    let answer = scx.next();
                    let limit = f32::from_bits(factor.load(Ordering::Relaxed));
                    effect(scx.guest(), site, limit);
                    answer
                };
                let _ = cx.api.site_handler(site, 0, Arc::new(handler))?;
            }
        }
        self.follow_dof(cx)?;
        Ok(())
    }
    fn frame(&mut self, cx: &mut ModCx<'_>) {
        let mut caps_arrived = false;
        if self.vram_caps.is_none()
            && let Some(c) = host_sys::settings_link::capabilities()
        {
            // ("laptop" in caps.cpp is set strictly for VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU)
            self.vram_caps = Some((c.vram_mb, c.has("laptop")));
            caps_arrived = true;
        }
        if self.revision != view::revision() || self.asked != ask::asked() || caps_arrived {
            self.refresh(cx);
        }
        if self.steady.is_empty() {
            return;
        }
        let now = host_sys::time::now_ns();
        if now - self.steady_told >= STEADY_EVERY_NS {
            self.steady_told = now;
            let [steady, behind, other, unlike, unread, full, picked, missed] = steady::take();
            let [again, moved, game_moved] = steady::take_watched();
            // (the held check's part only while it runs: the head asks)
            let held = if self.asked || again > 0 {
                format!(
                    "; of {again} watched models seen again, {moved} changed their steady size, \
                     {game_moved} their size by the game's rule"
                )
            } else {
                String::new()
            };
            cx.api.log(
                LogLevel::Info,
                &format!(
                    "steady model detail: {steady} models by distance, {behind} more with their middle on or \
                     behind the view's plane, {picked} level picks given them; {other} of other views left; \
                     {unlike} not read as their place, {unread} with a value missing or unusable, {missed} picks \
                     given the game's value, {full} views with no slot{held}"
                ),
            );
        }
    }
    fn setting_changed(&mut self, cx: &mut ModCx<'_>, key: &str) {
        if key == DOF_KEY {
            let _ = self.follow_dof(cx);
        } else {
            self.refresh(cx);
        }
    }
    fn stop(&mut self, _cx: &mut ModCx<'_>) {
        self.dof_off = None;
        // (a start after this sees the ask as new: the check and its line come back with it)
        self.asked = false;
        self.said_on = false;
        self.vram_caps = None;
        self.said_low_vram = false;
        steady::set_watching(false);
        self.steady.clear();
        lens::keep_own(false);
        steady::retire();
    }
}
api::native_mod!(Detail::default(), keys: [
    "lod_distance", "foliage_distance", "ground_detail_distance", "view_distance_preset", "bloom_resolution", "depth_of_field", "fog_resolution_limit",
    "steady_detail"
]);
#[test]
fn the_head_turns_steady_model_detail_on_and_the_row_keeps_its_own_otherwise() {
    // (the row, the head asking) -> the handlers wanted
    for (row, asked, want) in [(false, false, false), (true, false, true), (false, true, true), (true, true, true)] {
        assert_eq!(wanted(row, asked), want, "row {row}, head asking {asked}: expected {want}");
    }
}
#[test]
fn a_registration_that_fails_takes_off_every_handler_put_on_before_it() {
    // (handlers put on and taken off, in a log; the third of five fails)
    let names = ["a", "b", "c", "d", "e"];
    let mut log: Vec<String> = Vec::new();
    let added = all_or_none(
        &mut log,
        names.iter().map(|&n| (n, ())).collect(),
        |log: &mut Vec<String>, name, ()| {
            if name == "c" {
                return Err("refused");
            }
            log.push(format!("on {name}"));
            Ok(name)
        },
        |log: &mut Vec<String>, name| log.push(format!("off {name}")),
    );
    assert_eq!(added, Err(("c", "refused")), "the name that failed, with its error");
    assert_eq!(log, ["on a", "on b", "off a", "off b"], "nothing of it left on a site");
    let mut log: Vec<String> = Vec::new();
    let added = all_or_none(
        &mut log,
        names.iter().map(|&n| (n, ())).collect(),
        |_: &mut Vec<String>, name, ()| Ok::<_, ()>(name),
        |log: &mut Vec<String>, name| log.push(format!("off {name}")),
    );
    assert_eq!(added, Ok(names.to_vec()), "all put on, none taken off");
    assert!(log.is_empty());
}

#[test]
fn ground_keeps_fade_shape() {
    assert_eq!(ground(35., 125., 4.), Some((140., 2000.)));
    assert_eq!(ground(0., 125., 4.), None);
    assert_eq!(ground(35., f32::NAN, 4.), None);
}

#[test]
fn a_progressive_tree_reads_the_games_own_model_lod_coefficient() {
    // #3929: the scene's model LOD coefficient passes the model-detail sites (factor row 0) on its way to a model:
    // where the scene stores it (lod.modelStartCoef*) if the mod hooks the store, then where a model reads it if the
    // mod hooks the reads. At 200% a model with a progressive transition (model+0x8b bit 0: the trees) must end with
    // the game's own coefficient (scaled, a far pine drew as a bare trunk); every other model with twice it.
    use host_sys::fake;
    let model = 0x9200_0000;
    let rows = |store: bool| -> Vec<_> {
        SITES.iter().filter(|s| s.1 == 0 && s.0.starts_with("lod.modelStartCoef") == store).collect()
    };
    // (the fix hooks the reads alone; main hooked the stores alone, and this test is first run there)
    let (stores, reads) = (rows(true), rows(false));
    assert!(!stores.is_empty() || !reads.is_empty(), "no model-detail site");
    // (the guest as a site sees it: every x register the model, every s register the coefficient)
    let at = |regs: &[usize], coef: f32| {
        let mut raw = guest::Ctx::zeroed();
        raw.x.fill(model);
        let mut g = GuestCtx::new(&mut raw);
        for v in 0..32 {
            g.set_vreg_f32(v, coef);
        }
        apply(&mut g, regs, 2.0);
        g.vreg_f32(regs[0])
    };
    // (bit 0 alone: the byte's other bits don't exempt a model)
    for (flags, want) in [(0_u8, 2.0_f32), (1, 1.0), (2, 2.0), (3, 1.0)] {
        fake::reset();
        fake::map(model, 0x100);
        assert!(mem::write(model, 0x8b, flags));
        let stored: Vec<(&str, f32)> = if stores.is_empty() {
            vec![("the game's store", 1.0)]
        } else {
            stores.iter().map(|s| (s.0, at(s.2, 1.0))).collect()
        };
        for (store, coef) in stored {
            let read: Vec<(&str, f32)> = if reads.is_empty() {
                vec![("the stored value", coef)]
            } else {
                reads.iter().map(|r| (r.0, at(r.2, coef))).collect()
            };
            for (site, value) in read {
                assert_eq!(
                    value, want,
                    "{store}, then {site}: model flags {flags:#x} read {value} at 200%, not {want}"
                );
            }
        }
    }
}

#[test]
fn each_model_read_site_names_the_registers_its_table_entry_uses() {
    // (the handler finds the coefficient and the model by the registers in SITES: the site's args must say the same)
    let table = include_str!("../sites.toml");
    let mut reads = 0;
    for (name, _, regs) in SITES {
        let &[coef, model] = regs else { continue };
        if model < MODEL {
            continue;
        }
        reads += 1;
        let site = table.split("[[site]]").find(|s| s.contains(&format!("name = \"{name}\""))).expect(name);
        let args = site.lines().find(|l| l.starts_with("args = ")).expect(name);
        let want = format!("args = [\"x{}:ptr:model\", \"s{coef}:f32:coef\"]", model - MODEL);
        assert_eq!(args, want, "{name}");
    }
    assert_eq!(reads, 8, "the eight places a model reads the coefficient");
}

#[test]
fn effects_leave_original_and_lower_fog_scales_alone() {
    assert_eq!(scale(0), 0.5);
    assert_eq!(scale(1), 0.75);
    assert_eq!(scale(2), 1.0);
    assert_eq!(scale(-1), 1.0);
    assert_eq!(capped(0.7, scale(0)), Some(0.5));
    assert_eq!(capped(0.7, scale(1)), None);
    assert_eq!(capped(1.2, scale(2)), None);
    assert_eq!(capped(f32::NAN, scale(0)), None);
}

#[test]
fn effect_sites_only_touch_their_own_values() {
    use host_sys::fake;
    let fog = 0x9100_0000;
    fake::reset();
    fake::map(fog, 0x1200);
    let mut raw = guest::Ctx::zeroed();
    raw.x[19] = fog;
    let mut g = GuestCtx::new(&mut raw);
    g.set_vreg_f32(10, 0.25);
    let offsets = [0x1168, 0x116c, 0x1170];
    for (offset, value) in offsets.into_iter().zip([1.0_f32, 0.4, 0.7]) {
        assert!(mem::write(fog, offset, value));
    }
    let read = || offsets.map(|offset| mem::read::<f32>(fog, offset).unwrap());
    for (_, site) in EFFECTS {
        effect(&mut g, site, scale(2));
    }
    assert_eq!(g.vreg_f32(10), 0.25);
    assert_eq!(read(), [1.0, 0.4, 0.7]);
    effect(&mut g, EFFECTS[0].1, scale(1));
    assert_eq!(g.vreg_f32(10), 0.1875);
    assert_eq!(read(), [1.0, 0.4, 0.7]);
    effect(&mut g, EFFECTS[1].1, scale(0));
    assert_eq!(g.vreg_f32(10), 0.1875);
    assert_eq!(read(), [0.5, 0.4, 0.5]);
}

#[test]
fn dof_site_clears_enable_register_without_touching_the_object() {
    use host_sys::fake;
    let dof = 0x9300_0000;
    fake::reset();
    fake::map(dof, 0x1100);
    assert!(mem::write(dof, 0x10e0, 1_u8));
    let mut raw = guest::Ctx::zeroed();
    raw.x[0] = dof;
    raw.x[DOF_ENABLE_REG] = 0xffff_ffff_0000_0001;
    let mut g = GuestCtx::new(&mut raw);
    disable_dof(&mut g);
    assert_eq!(g.x(0), dof);
    assert_eq!(g.x(DOF_ENABLE_REG), 0);
    assert_eq!(mem::read::<u8>(dof, 0x10e0), Some(1), "guest memory stays untouched");

    let table = include_str!("../sites.toml");
    let site = table.split("[[site]]").find(|s| s.contains(&format!("name = \"{DOF_SITE}\""))).expect(DOF_SITE);
    let args = site.lines().find(|l| l.starts_with("args = ")).expect(DOF_SITE);
    assert_eq!(args, format!("args = [\"x0:ptr:dof\", \"w{DOF_ENABLE_REG}:u8:enable\"]"));
}

#[test]
fn depth_of_field_setting_installs_and_removes_its_hook() {
    use std::sync::{Arc, LazyLock};

    use api::ModId;
    use api::disk::MemDisk;
    use api::manifest::{Reader, file, parse};
    use api::perms::Grants;
    use api::services::Services;
    use api::settings::Store;
    use game_sites::{MainThread, chain};

    static MANIFEST: LazyLock<api::mods::Manifest> = LazyLock::new(manifest);
    host_sys::fake::reset();
    assert!(MANIFEST.sites.contains(&DOF_SITE));
    let decl = MANIFEST.settings.iter().find(|s| s.key.as_ref() == DOF_KEY).expect("depth_of_field setting");
    assert_eq!(decl.default, SettingValue::Bool(true));
    assert_eq!(decl.store, Store::Options);
    assert!(decl.preset_exempt);
    assert_eq!((decl.section.tab.as_ref(), decl.section.heading.as_ref()), ("graphics", "detail"));

    let site = SiteId::by_name(DOF_SITE).expect(DOF_SITE);
    assert!(!site.is_outcome());

    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::new(MemDisk::new()));
    let json = file::to_value(include_bytes!("../mod.toml")).unwrap().to_string();
    let parsed = Arc::new(parse(json.as_bytes(), Reader::System).unwrap());
    let id = ModId::new(parsed.id.as_str());
    let grants = Grants::from_names(["hooks.unsafe"]);
    services.set_native(&id, &MANIFEST);
    services.mod_starting(&main, &id, &parsed, &grants, true);

    let hit = || {
        let mut raw = guest::Ctx::zeroed();
        raw.x[DOF_ENABLE_REG] = 1;
        let _ = chain::fake_hit(site, &mut raw);
        raw.x[DOF_ENABLE_REG] as u32
    };

    let mut detail = Detail::default();
    {
        let mut cx = services.cx(&main, &id, grants.clone());
        detail.start(&mut cx).unwrap();
    }
    assert!(detail.dof_off.is_none(), "dormant while Depth of field is On");
    assert_eq!(hit(), 1);

    {
        let mut cx = services.cx(&main, &id, grants.clone());
        cx.settings().set(DOF_KEY, &SettingValue::Bool(false)).unwrap();
        detail.setting_changed(&mut cx, DOF_KEY);
    }
    assert!(detail.dof_off.is_some(), "active while Depth of field is Off");
    assert_eq!(hit(), 0);

    {
        let mut cx = services.cx(&main, &id, grants.clone());
        cx.settings().set(DOF_KEY, &SettingValue::Bool(true)).unwrap();
        detail.setting_changed(&mut cx, DOF_KEY);
    }
    assert!(detail.dof_off.is_none(), "dormant again when turned back On");
    assert_eq!(hit(), 1);

    {
        let mut cx = services.cx(&main, &id, grants.clone());
        cx.settings().set(DOF_KEY, &SettingValue::Bool(false)).unwrap();
        detail.setting_changed(&mut cx, DOF_KEY);
    }
    assert_eq!(hit(), 0);
    services.mod_stopped(&main, &id);
    assert_eq!(hit(), 1, "undo journal removes the handler when the mod stops");

    services.mod_starting(&main, &id, &parsed, &grants, true);
    let mut restarted = Detail::default();
    {
        let mut cx = services.cx(&main, &id, grants.clone());
        assert_eq!(cx.settings().get_bool(DOF_KEY), Ok(false), "the saved Off survives the restart");
        restarted.start(&mut cx).unwrap();
    }
    assert!(restarted.dof_off.is_some(), "a start with Depth of field saved Off hooks at once");
    assert_eq!(hit(), 0);
    services.mod_stopped(&main, &id);
}

#[cfg(test)]
static SETTINGS_LINK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn volumetric_fog_off_caps_resolution_without_altering_saved_limit() {
    let _guard = SETTINGS_LINK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    host_sys::settings_link::fake_skip_cinematics(false);
    host_sys::settings_link::fake_set(None, None);
    use std::sync::{Arc, LazyLock};

    use api::ModId;
    use api::disk::MemDisk;
    use api::manifest::{Reader, file, parse};
    use api::perms::Grants;
    use api::services::Services;
    use game_sites::{MainThread, chain};
    use host_sys::fake;

    static MANIFEST: LazyLock<api::mods::Manifest> = LazyLock::new(manifest);
    fake::reset();
    let fog = 0x9400_0000;
    let offsets = [0x1168, 0x116c, 0x1170];
    let site = SiteId::by_name("volumeFog.resScale").expect("volumeFog.resScale");

    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::new(MemDisk::new()));
    let fog_json = file::to_value(include_bytes!("../../../../../game/mods/fog/mod.toml")).unwrap().to_string();
    let fog_parsed = Arc::new(parse(fog_json.as_bytes(), Reader::System).unwrap());
    let fog_id = ModId::new(fog_parsed.id.as_str());
    let fog_decls: Vec<api::settings::SettingDecl> =
        fog_parsed.settings.iter().map(api::settings::decl::decl_of).collect();
    services.settings.get_mut().declare_native(fog_id.as_str(), fog_parsed.version, &fog_decls);
    services.mod_starting(&main, &fog_id, &fog_parsed, &Grants::default(), true);

    let json = file::to_value(include_bytes!("../mod.toml")).unwrap().to_string();
    let parsed = Arc::new(parse(json.as_bytes(), Reader::System).unwrap());
    let id = ModId::new(parsed.id.as_str());
    let grants = Grants::from_names(["hooks.unsafe"]);
    services.set_native(&id, &MANIFEST);
    services.mod_starting(&main, &id, &parsed, &grants, true);

    let hit = |input: [f32; 3]| {
        fake::reset();
        fake::map(fog, 0x1200);
        for (offset, value) in offsets.into_iter().zip(input) {
            assert!(mem::write(fog, offset, value));
        }
        let mut raw = guest::Ctx::zeroed();
        raw.x[19] = fog;
        let _ = chain::fake_hit(site, &mut raw);
        offsets.map(|offset| mem::read::<f32>(fog, offset).unwrap())
    };
    let set_fog_off = |services: &mut Services, off: bool| {
        services
            .settings
            .get_mut()
            .native_set(
                &main,
                services.storage.get_mut(),
                fog_id.as_str(),
                "fog_volumetric_off",
                &SettingValue::Bool(off),
            )
            .unwrap();
        let _ = services.settings.get_mut().fire(&main, services.storage.get_mut(), &[]);
    };

    let mut detail = Detail::default();
    {
        let mut cx = services.cx(&main, &id, grants.clone());
        detail.start(&mut cx).unwrap();
    }

    // Matrix of fog_volumetric_off (false/true) x fog_resolution_limit (50%, 75%, Original),
    // including a scale already below 25% (0.2) that must stay untouched.
    for (limit, off_want) in [(0_i64, [0.5, 0.2, 0.5]), (1, [0.75, 0.2, 0.7]), (2, [1.0, 0.2, 0.7])] {
        set_fog_off(&mut services, false);
        {
            let mut cx = services.cx(&main, &id, grants.clone());
            cx.settings().set("fog_resolution_limit", &SettingValue::Int(limit)).unwrap();
            detail.setting_changed(&mut cx, "fog_resolution_limit");
        }
        assert_eq!(hit([1.0, 0.2, 0.7]), off_want, "fog_volumetric_off=false, limit={limit}");

        set_fog_off(&mut services, true);
        assert_eq!(hit([1.0, 0.2, 0.7]), [0.25, 0.2, 0.25], "fog_volumetric_off=true, limit={limit}");
        assert_eq!(
            services.settings.borrow().native_get(
                &main,
                &services.storage.borrow(),
                id.as_str(),
                "fog_resolution_limit"
            ),
            Ok(SettingValue::Int(limit)),
            "saved fog_resolution_limit must stay unchanged"
        );

        // Live restore back to Off (false) returns the saved limit.
        set_fog_off(&mut services, false);
        assert_eq!(hit([1.0, 0.2, 0.7]), off_want, "live restore fog_volumetric_off=false, limit={limit}");
    }

    services.mod_stopped(&main, &id);

    // Restart with fog_volumetric_off saved On (true) and fog_resolution_limit saved Original (2).
    set_fog_off(&mut services, true);
    services.mod_starting(&main, &id, &parsed, &grants, true);
    let mut restarted = Detail::default();
    {
        let mut cx = services.cx(&main, &id, grants);
        cx.settings().set("fog_resolution_limit", &SettingValue::Int(2)).unwrap();
        restarted.start(&mut cx).unwrap();
    }
    assert_eq!(hit([1.0, 0.2, 0.7]), [0.25, 0.2, 0.25], "start with fog_volumetric_off saved true");
    assert_eq!(
        services.settings.borrow().native_get(&main, &services.storage.borrow(), id.as_str(), "fog_resolution_limit"),
        Ok(SettingValue::Int(2))
    );
    services.mod_stopped(&main, &id);
    services.mod_stopped(&main, &fog_id);
}

#[test]
fn layer_and_preset_aware_fog_scaling_tracks_ground_and_sky_layers() {
    let _guard = SETTINGS_LINK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use std::sync::{Arc, LazyLock};

    use api::ModId;
    use api::disk::MemDisk;
    use api::manifest::{Reader, file, parse};
    use api::perms::Grants;
    use api::services::Services;
    use game_sites::{MainThread, chain};
    use host_sys::fake;
    use host_sys::settings_abi::LsSettings;
    use host_sys::settings_link::{self, LsRendererStatus};

    settings_link::fake_skip_cinematics(false);
    settings_link::fake_set(None, None);

    // Pure scale matrix (including limit = 0.5 / 0.75 interaction with low-VRAM Auto / explicit caps)
    assert_eq!(fog_scales(1.0, true, 0, -1, -1), [0.25, 0.25, 0.25], "master off -> 0.25");
    assert_eq!(fog_scales(0.5, true, 0, -1, -1), [0.25, 0.25, 0.25], "master off with 50% limit -> 0.25");
    assert_eq!(fog_scales(1.0, false, FOG_PRESET_FULLY_CLEAR, -1, -1), [0.25, 0.25, 0.25], "Fully clear -> 0.25");
    assert_eq!(fog_scales(0.75, false, FOG_PRESET_FULLY_CLEAR, -1, -1), [0.25, 0.25, 0.25], "Fully clear 75% -> 0.25");
    assert_eq!(
        fog_scales(1.0, false, FOG_PRESET_CLEAR_GROUND, -1, -1),
        [0.5, 0.5, 0.25],
        "Clear Ground -> 0.5/0.5/0.25"
    );
    assert_eq!(
        fog_scales(0.5, false, FOG_PRESET_CLEAR_GROUND, -1, -1),
        [0.5, 0.5, 0.25],
        "Clear Ground 50% -> 0.5/0.5/0.25"
    );
    assert_eq!(
        fog_scales(0.75, false, FOG_PRESET_CLEAR_GROUND, -1, -1),
        [0.5, 0.5, 0.25],
        "Clear Ground 75% -> 0.5/0.5/0.25"
    );
    assert_eq!(
        fog_scales(1.0, false, FOG_PRESET_CLEAR_SKY, -1, -1),
        [1.0, 1.0, 1.0],
        "Clear Sky keeps ground fog full"
    );
    assert_eq!(fog_scales(0.5, false, FOG_PRESET_CLEAR_SKY, -1, -1), [0.5, 0.5, 0.5], "Clear Sky respects 50% limit");
    assert_eq!(fog_scales(1.0, false, 0, -1, -1), [1.0, 1.0, 1.0], "Game's keeps full");
    assert_eq!(fog_scales(1.0, false, FOG_PRESET_CUSTOM, 0, 0), [0.25, 0.25, 0.25], "Custom both off -> 0.25");
    assert_eq!(fog_scales(1.0, false, FOG_PRESET_CUSTOM, 0, -1), [0.5, 0.5, 0.25], "Custom ground off -> 0.5/0.5/0.25");
    assert_eq!(fog_scales(1.0, false, FOG_PRESET_CUSTOM, 1, 0), [1.0, 1.0, 1.0], "Custom ground on -> full");

    static MANIFEST: LazyLock<api::mods::Manifest> = LazyLock::new(manifest);
    fake::reset();
    let fog = 0x9500_0000;
    let offsets = [0x1168, 0x116c, 0x1170];
    let site = SiteId::by_name("volumeFog.resScale").expect("volumeFog.resScale");

    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::new(MemDisk::new()));
    let fog_json = file::to_value(include_bytes!("../../../../../game/mods/fog/mod.toml")).unwrap().to_string();
    let fog_parsed = Arc::new(parse(fog_json.as_bytes(), Reader::System).unwrap());
    let fog_id = ModId::new(fog_parsed.id.as_str());
    let fog_decls: Vec<api::settings::SettingDecl> =
        fog_parsed.settings.iter().map(api::settings::decl::decl_of).collect();
    services.settings.get_mut().declare_native(fog_id.as_str(), fog_parsed.version, &fog_decls);
    services.mod_starting(&main, &fog_id, &fog_parsed, &Grants::default(), true);

    let json = file::to_value(include_bytes!("../mod.toml")).unwrap().to_string();
    let parsed = Arc::new(parse(json.as_bytes(), Reader::System).unwrap());
    let id = ModId::new(parsed.id.as_str());
    let grants = Grants::from_names(["hooks.unsafe"]);
    services.set_native(&id, &MANIFEST);
    services.mod_starting(&main, &id, &parsed, &grants, true);

    let hit = |input: [f32; 3]| {
        fake::reset();
        fake::map(fog, 0x1200);
        for (offset, value) in offsets.into_iter().zip(input) {
            assert!(mem::write(fog, offset, value));
        }
        let mut raw = guest::Ctx::zeroed();
        raw.x[19] = fog;
        let _ = chain::fake_hit(site, &mut raw);
        offsets.map(|offset| mem::read::<f32>(fog, offset).unwrap())
    };
    let set_fog_int = |services: &mut Services, key: &str, val: i64| {
        services
            .settings
            .get_mut()
            .native_set(&main, services.storage.get_mut(), fog_id.as_str(), key, &SettingValue::Int(val))
            .unwrap();
        let _ = services.settings.get_mut().fire(&main, services.storage.get_mut(), &[]);
    };

    let mut detail = Detail::default();
    {
        let mut cx = services.cx(&main, &id, grants.clone());
        cx.settings().set("fog_resolution_limit", &SettingValue::Int(2)).unwrap();
        detail.start(&mut cx).unwrap();
    }

    assert_eq!(hit([1.0, 0.8, 0.9]), [1.0, 0.8, 0.9], "Game's preset leaves Original untouched");

    set_fog_int(&mut services, FOG_PRESET_KEY, 1);
    assert_eq!(hit([1.0, 0.8, 0.9]), [1.0, 0.8, 0.9], "Less close Fog leaves Original untouched");

    set_fog_int(&mut services, FOG_PRESET_KEY, FOG_PRESET_CLEAR_SKY);
    assert_eq!(hit([1.0, 0.8, 0.9]), [1.0, 0.8, 0.9], "Clear Sky leaves Original untouched");

    set_fog_int(&mut services, FOG_PRESET_KEY, FOG_PRESET_CLEAR_GROUND);
    assert_eq!(hit([1.0, 0.8, 0.9]), [0.5, 0.5, 0.25], "Clear Ground caps XY=0.5, Z=0.25");

    set_fog_int(&mut services, FOG_PRESET_KEY, FOG_PRESET_FULLY_CLEAR);
    assert_eq!(hit([1.0, 0.8, 0.9]), [0.25, 0.25, 0.25], "Fully clear caps XYZ=0.25");

    // Simulate per-area switch / fog_reset_ground: Published<i64> stays Custom Ground=0, while
    // settings_link::now() republishes Area B (Ground=-1, Sky=-1) -> must restore Original immediately.
    set_fog_int(&mut services, FOG_PRESET_KEY, FOG_PRESET_CUSTOM);
    set_fog_int(&mut services, FOG_GROUND_ENABLED_KEY, 0);
    set_fog_int(&mut services, FOG_SKY_ENABLED_KEY, 0);
    assert_eq!(hit([1.0, 0.8, 0.9]), [0.25, 0.25, 0.25], "Custom both off via Published fallback");

    static AREA_B_RESTORED: LazyLock<LsSettings> = LazyLock::new(|| LsSettings {
        fog_preset: FOG_PRESET_CUSTOM as i32,
        fog_ground_enabled: -1,
        fog_sky_enabled: -1,
        ..LsSettings::new(0)
    });
    assert!(settings_link::apply(&AREA_B_RESTORED, &AREA_B_RESTORED));
    assert_eq!(
        hit([1.0, 0.8, 0.9]),
        [1.0, 0.8, 0.9],
        "settings_link::now() overrides stale Published<i64> on per-area/reset transitions"
    );

    static AREA_A_CLEAR_GROUND: LazyLock<LsSettings> = LazyLock::new(|| LsSettings {
        fog_preset: FOG_PRESET_CUSTOM as i32,
        fog_ground_enabled: 0,
        fog_sky_enabled: 1,
        ..LsSettings::new(0)
    });
    assert!(settings_link::apply(&AREA_A_CLEAR_GROUND, &AREA_A_CLEAR_GROUND));
    assert_eq!(hit([1.0, 0.8, 0.9]), [0.5, 0.5, 0.25], "settings_link::now() applies Area A Ground Off");

    // Direct3D 12 (renderer == 1) must disable layer-aware fog scaling (full volumetric fog renders on screen).
    settings_link::fake_set(None, Some(LsRendererStatus { renderer: 1, ..Default::default() }));
    assert_eq!(hit([1.0, 0.8, 0.9]), [1.0, 0.8, 0.9], "D3D12 keeps full fog resolution");

    // Vulkan (renderer == 0) re-enables layer-aware fog scaling.
    settings_link::fake_set(None, Some(LsRendererStatus { renderer: 0, ..Default::default() }));
    assert_eq!(hit([1.0, 0.8, 0.9]), [0.5, 0.5, 0.25], "Vulkan applies layer-aware scaling");

    // Clean up global fake settings_link state for sibling tests.
    settings_link::fake_skip_cinematics(false);
    settings_link::fake_set(None, None);
    services.mod_stopped(&main, &id);
    services.mod_stopped(&main, &fog_id);
}

#[test]
fn low_vram_effect_scale_ramps_smoothly_for_discrete_gpus_and_respects_overrides() {
    assert_eq!(low_vram_effect_scale(0, false), 1.0, "unknown VRAM stays 1.0");
    assert_eq!(low_vram_effect_scale(1536, false), 0.5, "below 2048 MiB clamps to 0.50");
    assert_eq!(low_vram_effect_scale(2048, false), 0.5, "2048 MiB discrete GPU gets 0.50");
    assert_eq!(low_vram_effect_scale(2816, false), 0.75, "midpoint 2816 MiB gets 0.75");
    assert_eq!(low_vram_effect_scale(3584, false), 1.0, "3584 MiB discrete GPU stays 1.00");
    assert_eq!(low_vram_effect_scale(4096, false), 1.0, "4096 MiB discrete GPU stays 1.00");
    assert_eq!(low_vram_effect_scale(2048, true), 1.0, "integrated GPU stays 1.00");
    assert_eq!(low_vram_effect_scale(1024, true), 1.0, "integrated GPU stays 1.00 even below 2048 MiB");

    assert_eq!(effective_effect_scale(EFFECT_AUTO, 2048, false), 0.5, "Auto scales on 2 GB dGPU");
    assert_eq!(effective_effect_scale(EFFECT_AUTO, 2816, false), 0.75, "Auto ramps at 2816 MiB dGPU");
    assert_eq!(effective_effect_scale(EFFECT_AUTO, 3584, false), 1.0, "Auto stays 1.00 at 3584 MiB");
    assert_eq!(effective_effect_scale(EFFECT_AUTO, 2048, true), 1.0, "Auto stays 1.00 on integrated GPU");
    assert_eq!(effective_effect_scale(EFFECT_AUTO, 0, false), 1.0, "Auto stays 1.00 on unknown VRAM");
    assert_eq!(effective_effect_scale(2, 2048, false), 1.0, "explicit Original overrides Auto");
    assert_eq!(effective_effect_scale(1, 2048, false), 0.75, "explicit 75% overrides Auto");
    assert_eq!(effective_effect_scale(0, 4096, false), 0.5, "explicit 50% still works on >= 4 GB dGPU");
}

#[test]
fn frame_applies_low_vram_scale_after_delayed_caps_and_yields_to_explicit_choice() {
    let _guard = SETTINGS_LINK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use std::sync::{Arc, LazyLock};

    use api::ModId;
    use api::disk::MemDisk;
    use api::manifest::{Reader, file, parse};
    use api::perms::Grants;
    use api::services::Services;
    use game_sites::MainThread;
    use host_sys::settings_link::{self, LsCapabilities};

    static MANIFEST: LazyLock<api::mods::Manifest> = LazyLock::new(manifest);
    host_sys::fake::reset();
    settings_link::fake_set(None, None);

    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::new(MemDisk::new()));
    let json = file::to_value(include_bytes!("../mod.toml")).unwrap().to_string();
    let parsed = Arc::new(parse(json.as_bytes(), Reader::System).unwrap());
    let id = ModId::new(parsed.id.as_str());
    let grants = Grants::from_names(["hooks.unsafe"]);
    let version = api::manifest::Version::parse(&MANIFEST.version, false).unwrap();
    services.set_native(&id, &MANIFEST);
    services.settings.get_mut().declare_native(id.as_str(), version, &MANIFEST.settings);
    services.mod_starting(&main, &id, &parsed, &grants, true);

    let mut detail = Detail::default();
    {
        let mut cx = services.cx(&main, &id, grants.clone());
        detail.start(&mut cx).unwrap();
    }
    assert_eq!(f32::from_bits(detail.effects[0].load(Ordering::Relaxed)), 1.0);
    assert_eq!(f32::from_bits(detail.effects[1].load(Ordering::Relaxed)), 1.0);

    // Renderer publishes 2048 MiB discrete GPU capabilities after mod start.
    settings_link::fake_set(Some(LsCapabilities { vram_mb: 2048, ..Default::default() }), None);
    {
        let mut cx = services.cx(&main, &id, grants.clone());
        detail.frame(&mut cx);
    }
    assert_eq!(f32::from_bits(detail.effects[0].load(Ordering::Relaxed)), 0.5, "bloom scales to 0.50");
    assert_eq!(f32::from_bits(detail.effects[1].load(Ordering::Relaxed)), 0.5, "fog scales to 0.50");

    // Player explicitly chooses Original (2) for bloom; Auto (3) -> Original (2) queues a real change notification.
    {
        let mut cx = services.cx(&main, &id, grants);
        cx.settings().set("bloom_resolution", &SettingValue::Int(2)).unwrap();
    }
    let _ = services.settings.get_mut().fire(&main, services.storage.get_mut(), &[]);
    let changed = services.settings.get_mut().take_native_changes(&id);
    assert!(changed.iter().any(|k| k == "bloom_resolution"), "Auto (3) -> Original (2) must queue setting_changed");
    {
        let mut cx = services.cx(&main, &id, Grants::from_names(["hooks.unsafe"]));
        detail.setting_changed(&mut cx, "bloom_resolution");
    }
    assert_eq!(f32::from_bits(detail.effects[0].load(Ordering::Relaxed)), 1.0, "explicit bloom Original wins");
    assert_eq!(f32::from_bits(detail.effects[1].load(Ordering::Relaxed)), 0.5, "fog stays auto-scaled");

    services.mod_stopped(&main, &id);
    settings_link::fake_set(None, None);
}
