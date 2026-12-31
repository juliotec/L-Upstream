//! `gfx.programs`: a mod's hooks on the game's own graphics programs, each by the program's key (16
//! hex digits, the renderer's log's), each its own permission: a watch (`watch`, `seen`: `gfx.seen`), an effect after
//! a program's draws (`afterDraw`: `gfx.afterdraw` and `gfx.shader`; an [`Effect`](super::gfx) of the gfx service's,
//! at [`EffectPoint::AfterDraw`]), a depth bias (`overridePipeline`: `gfx.pipeline`), a curve in place of a tone map
//! fit's in the programs of its shape (`patchCurve`: `gfx.curve`; matched by content, not by key) and a uniform-buffer
//! word scaled (`scaleConstant`: `gfx.constants`). Native system mods can also skip a program's graphics draws.
//!
//! The hooks are kept here and published whole to the renderer through [`ProgramSink`] (`longshot-game::programs`)
//! at the frame's end when any changed; the renderer reports the watched programs back once a present. The renderer
//! knows a program by its key alone: what a key draws is the mod's to know (a system mod's feature). Each hook is a
//! live effect in the journal: a stopped mod's are taken off.

use std::sync::Arc;

use game_sites::MainThread;

use crate::bindings::{BaseColourBand, EffectPoint, GfxProgramsApi, HandleType, Permission, ProgramHookApi};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::{Handle, Json};

use super::Services;
use super::curve::{self, CurveOp};
use super::gfx::{GLSL_MAX, ShaderFiles};
use super::host::{Material, PipelineMatch, ProgramHook, ProgramHookKind, TargetShape};
use super::slots::Slots;

/// Hooks a mod has at once.
pub const HOOKS_PER_MOD: usize = 256;
/// Every mod's together.
pub const HOOKS_MAX: usize = 1024;
const MATERIALS_PER_MOD: usize = 16;
const MATERIALS_MAX: usize = 64;
/// A constant hook's factor, at most this far from 1 either way (`gpu/vk/program_hooks.h`'s `kFactorMax`).
pub const FACTOR_MAX: f64 = 1024.0;
/// `seen`'s presents, at most.
pub const SEEN_MAX: i64 = 600;
/// A history blend's weight, at most (`gpu/vk/program_hooks.h`'s `kHistoryWeightMax`).
pub const HISTORY_WEIGHT_MAX: f64 = 0.95;
/// A history blend's radius, at most.
pub const HISTORY_RADIUS_MAX: u32 = 4;
/// A depth bias's numbers, at most this large either way.
const BIAS_MAX: f64 = 1.0e7;

struct Hook {
    kind: ProgramHookKind,
    live: LiveKey,
}

// One validated module can serve several selectors, including on a live settings change.
struct CachedMaterial {
    owner: ModId,
    path: String,
    source: String,
    words: Arc<[u32]>,
}

/// The program hooks' state.
pub(crate) struct ProgramsService {
    hooks: Slots<Hook>,
    dirty: bool,
    published: bool,
    material_cache: Vec<CachedMaterial>,
}

impl Default for ProgramsService {
    fn default() -> Self {
        Self {
            hooks: Slots::new(HandleType::ProgramHook, HOOKS_MAX),
            dirty: false,
            published: false,
            material_cache: Vec::new(),
        }
    }
}

/// A program's key from its 16 hex digits.
pub fn program_key(s: &str) -> ApiResult<u64> {
    if s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::argument(format!(
            "{:?} is not a program key: 16 hex digits, as the renderer's log gives them",
            s.chars().take(40).collect::<String>()
        )));
    }
    u64::from_str_radix(s, 16).map_err(|_| ApiError::argument("not a program key"))
}

pub(super) fn object<'v>(
    v: &'v serde_json::Value,
    what: &str,
    fields: &[&str],
) -> ApiResult<&'v serde_json::Map<String, serde_json::Value>> {
    let Some(o) = v.as_object() else {
        return Err(ApiError::argument(format!("{what} is an object {{ {} }}", fields.join(", "))));
    };
    if let Some(k) = o.keys().find(|k| !fields.contains(&k.as_str())) {
        return Err(ApiError::argument(format!(
            "{what} has no field {:?} ({})",
            k.chars().take(64).collect::<String>(),
            fields.join(", ")
        )));
    }
    Ok(o)
}

pub(super) fn number(o: &serde_json::Map<String, serde_json::Value>, what: &str, key: &str) -> ApiResult<Option<f64>> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| ApiError::argument(format!("{what}.{key} is a finite number"))),
    }
}

fn flag(o: &serde_json::Map<String, serde_json::Value>, what: &str, key: &str) -> ApiResult<Option<bool>> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| ApiError::argument(format!("{what}.{key} is true or false"))),
    }
}

fn count(o: &serde_json::Map<String, serde_json::Value>, what: &str, key: &str, max: u32) -> ApiResult<Option<u32>> {
    match number(o, what, key)? {
        None => Ok(None),
        Some(n) if n.fract() == 0.0 && (0.0..=f64::from(max)).contains(&n) => Ok(Some(n as u32)),
        Some(_) => Err(ApiError::argument(format!("{what}.{key} is a whole number, 0 to {max}"))),
    }
}

/// A factor checked: 1/1024 to 1024.
fn factor_ok(f: f64) -> ApiResult<f32> {
    if f.is_finite() && (1.0 / FACTOR_MAX..=FACTOR_MAX).contains(&f) {
        Ok(f as f32)
    } else {
        Err(ApiError::argument(format!("a factor is 1/{FACTOR_MAX} to {FACTOR_MAX}")))
    }
}

/// `overridePipeline`'s options as a hook.
pub fn pipeline_of(v: &serde_json::Value) -> ApiResult<ProgramHookKind> {
    let o = object(v, "options", &["program", "target", "depthBias", "replace"])?;
    let draws = match (o.get("program"), o.get("target")) {
        (Some(p), None) => PipelineMatch::Program(program_key(
            p.as_str().ok_or_else(|| ApiError::argument("options.program is a program key"))?,
        )?),
        (None, Some(t)) => {
            let t = object(t, "options.target", &["colors", "depth", "square", "minSide", "maxSide"])?;
            let w = "options.target";
            let shape = TargetShape {
                colors: count(t, w, "colors", 8)?,
                depth: flag(t, w, "depth")?,
                square: flag(t, w, "square")?,
                min_side: count(t, w, "minSide", 32768)?.unwrap_or(0),
                max_side: count(t, w, "maxSide", 32768)?.unwrap_or(0),
            };
            if shape.max_side != 0 && shape.min_side > shape.max_side {
                return Err(ApiError::argument("options.target.minSide is not more than its maxSide"));
            }
            PipelineMatch::Shape(shape)
        }
        _ => return Err(ApiError::argument("options names the draws: a program, or a target shape (one of them)")),
    };
    let b =
        o.get("depthBias").ok_or_else(|| ApiError::argument("options.depthBias is { constant?, slope?, clamp? }"))?;
    let b = object(b, "options.depthBias", &["constant", "slope", "clamp"])?;
    let one = |k: &str| -> ApiResult<f32> {
        let n = number(b, "options.depthBias", k)?.unwrap_or(0.0);
        if n.abs() > BIAS_MAX {
            return Err(ApiError::argument(format!("options.depthBias.{k} is at most {BIAS_MAX} either way")));
        }
        Ok(n as f32)
    };
    Ok(ProgramHookKind::Pipeline {
        draws,
        constant: one("constant")?,
        slope: one("slope")?,
        clamp: one("clamp")?,
        replace: flag(o, "options", "replace")?.unwrap_or(false),
    })
}

/// A curve patch (`patchCurve`'s options, or a system mod's): what programs it takes and the curve.
#[derive(Debug, Clone, PartialEq)]
pub struct CurvePatch {
    /// The constants each program it takes holds in its code, 2 to 16; the first two each channel's fit's multiply-add
    /// (`x * find[0] + find[1]`).
    pub find: Vec<f32>,
    /// The luminance weights each channel's fit meets first after it: red, green, blue (three different numbers).
    pub weights: [f32; 3],
    /// The curve ([`curve::CurveBuilder`]).
    pub ops: Vec<CurveOp>,
}

/// A patch checked, as a hook.
pub fn curve_hook(p: &CurvePatch) -> ApiResult<ProgramHookKind> {
    if !(curve::FIND_MIN..=curve::FIND_MAX).contains(&p.find.len()) || p.find.iter().any(|f| !f.is_finite()) {
        return Err(ApiError::argument(format!(
            "options.find is {} to {} finite numbers",
            curve::FIND_MIN,
            curve::FIND_MAX
        )));
    }
    let [r, g, b] = p.weights;
    if !(r.is_finite() && g.is_finite() && b.is_finite()) || r == g || g == b || r == b {
        return Err(ApiError::argument("options.weights is three different finite numbers: red, green, blue"));
    }
    curve::check(&p.ops).map_err(|e| ApiError::argument(format!("options.curve: {e}")))?;
    Ok(ProgramHookKind::Curve { find: p.find.as_slice().into(), weights: p.weights, ops: curve::encode(&p.ops).into() })
}

/// `patchCurve`'s options as a patch.
pub fn curve_of(v: &serde_json::Value) -> ApiResult<CurvePatch> {
    let o = object(v, "options", &["find", "weights", "curve"])?;
    let floats = |key: &str, max: usize| -> ApiResult<Vec<f32>> {
        let list = o.get(key).and_then(serde_json::Value::as_array);
        let list = list
            .filter(|l| l.len() <= max)
            .ok_or_else(|| ApiError::argument(format!("options.{key} is a list of numbers")))?;
        list.iter()
            .map(|n| {
                n.as_f64()
                    .filter(|n| n.is_finite())
                    .map(|n| n as f32)
                    .ok_or_else(|| ApiError::argument(format!("options.{key} is a list of finite numbers")))
            })
            .collect()
    };
    let find = floats("find", curve::FIND_MAX)?;
    let w = floats("weights", 3)?;
    let weights: [f32; 3] =
        w.try_into().map_err(|_| ApiError::argument("options.weights is three numbers: red, green, blue"))?;
    let ops = curve::of_json(o.get("curve").unwrap_or(&serde_json::Value::Null))?;
    Ok(CurvePatch { find, weights, ops })
}

/// A base colour layer's red while it is off (`clearTint`): the renderer leaves its part as the game draws it
/// (gpu/vk/base_colour_push.h).
pub const BASE_COLOUR_OFF: f32 = -1.0;

/// `baseColour`'s colour and band as the renderer's twelve numbers (gpu/vk/base_colour_spirv.h): the colour in linear
/// light, the part's brightness, the band's hue direction and the cosines of its full and zero-weight half-widths, the
/// chroma ramp in 0..1 sRGB units and the lightness window (open ends past 0 and 1, so no pixel fades there).
pub fn base_colour_tint(colour: &str, band: &BaseColourBand) -> ApiResult<[f32; 12]> {
    let hex = colour.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let hex = hex.ok_or_else(|| ApiError::argument("colour is #rrggbb"))?;
    let linear = |i: usize| {
        let s = f32::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
        if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    let number = |v: Option<f64>, name: &str, default: f64, ok: &dyn Fn(f64) -> bool| -> ApiResult<f32> {
        let v = v.unwrap_or(default);
        if v.is_finite() && ok(v) {
            Ok(v as f32)
        } else {
            Err(ApiError::argument(format!("band.{name} is out of range")))
        }
    };
    let brightness = number(band.brightness, "brightness", 0.1, &|v| v > 0.0 && v <= 1.0)?;
    let floor = number(band.chroma_floor, "chromaFloor", 3.0, &|v| (-255.0..=255.0).contains(&v))?;
    let full = number(band.chroma_full, "chromaFull", 12.0, &|v| (-255.0..=255.0).contains(&v))?;
    if full <= floor {
        return Err(ApiError::argument("band.chromaFull is above band.chromaFloor"));
    }
    let low = number(band.light_low, "lightLow", -1.0, &|v| v <= 1.0)?;
    let high = number(band.light_high, "lightHigh", 2.0, &|v| v >= 0.0)?;
    if high <= low {
        return Err(ApiError::argument("band.lightHigh is above band.lightLow"));
    }
    let (low, high) = (if low <= 0.0 { -1.0 } else { low }, if high >= 1.0 { 2.0 } else { high });
    let ([dx, dy], full_cos, zero_cos) = match band.hue {
        None => ([1.0, 0.0], -1.5, -2.0), // (every hue fully in)
        Some(hue) => {
            let hue = number(Some(hue), "hue", 0.0, &|v| (-360.0..=720.0).contains(&v))?.to_radians();
            let width = number(band.width, "width", 45.0, &|v| (1.0..=180.0).contains(&v))?;
            let zero = (width * 1.5).min(180.0);
            (
                [hue.cos(), hue.sin()],
                width.to_radians().cos(),
                zero.to_radians().cos().min(width.to_radians().cos() - 1e-3),
            )
        }
    };
    Ok([
        linear(0),
        linear(2),
        linear(4),
        brightness,
        dx,
        dy,
        full_cos,
        zero_cos,
        floor / 255.0,
        full / 255.0,
        low,
        high,
    ])
}

/// `band.draw`, the draw count a base colour hook is for: 0 when it is left out (every other draw of the program).
pub fn base_colour_draw(band: &BaseColourBand) -> ApiResult<u32> {
    match band.draw {
        None => Ok(0),
        Some(n) if n.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(&n) => Ok(n as u32),
        Some(_) => Err(ApiError::argument("band.draw is a whole number of indices, from 1")),
    }
}

fn shader_path(o: &serde_json::Map<String, serde_json::Value>) -> ApiResult<&str> {
    o.get("shader")
        .and_then(serde_json::Value::as_str)
        .filter(|s| s.ends_with(".material.glsl"))
        .ok_or_else(|| ApiError::argument("options.shader is a .material.glsl file in the mod's folder"))
}

fn material_preload_of<'a>(key: &str, v: &'a serde_json::Value) -> ApiResult<(u64, &'a str)> {
    let program = program_key(key)?;
    if program == 0 {
        return Err(ApiError::argument("a material preload needs a nonzero program key"));
    }
    Ok((program, shader_path(object(v, "options", &["shader"])?)?))
}

/// Validate the selector and parameters before opening any file or compiling GLSL.
fn material_of<'a>(key: &str, v: &'a serde_json::Value) -> ApiResult<(u64, &'a str, Material)> {
    let o = object(
        v,
        "options",
        &["shader", "params", "indices", "stride", "indexHash", "blend", "rigidView", "buffer", "word"],
    )?;
    let shader = shader_path(o)?;
    let program = if key == "*" {
        0
    } else {
        let p = program_key(key)?;
        if p == 0 {
            return Err(ApiError::argument("a material needs a nonzero program key or * with a geometry selector"));
        }
        p
    };
    let indices = count(o, "options", "indices", 65535)?
        .filter(|&n| n >= 3)
        .ok_or_else(|| ApiError::argument("options.indices is 3 to 65535"))?;
    let stride = match count(o, "options", "stride", 2048)? {
        Some(0) => return Err(ApiError::argument("options.stride is 1 to 2048")),
        value => value.unwrap_or(0),
    };
    let index_hash = match o.get("indexHash") {
        Some(h) => h
            .as_str()
            .and_then(|v| program_key(v).ok())
            .filter(|&n| n != 0)
            .ok_or_else(|| ApiError::argument("options.indexHash is a nonzero FNV-1a hash of 16 hex digits"))?,
        None => 0,
    };
    if (program == 0 && index_hash == 0) || (index_hash != 0 && stride == 0) {
        return Err(ApiError::argument("indexHash needs stride, and * requires both indexHash and stride"));
    }
    let (buffer, word) = match (count(o, "options", "buffer", 18)?, count(o, "options", "word", 16381)?) {
        (None, None) => (0, 0),
        (Some(b @ 3..=18), Some(w)) => (b, w),
        _ => return Err(ApiError::argument("provide buffer (3 to 18) and word (0 to 16381) together")),
    };
    let flags = u32::from(flag(o, "options", "blend")?.unwrap_or(false))
        | (u32::from(flag(o, "options", "rigidView")?.unwrap_or(false)) << 1);
    let mut params = [0.0; 32];
    if let Some(v) = o.get("params") {
        let bad = || ApiError::argument("options.params is a list of up to 32 finite floats");
        let list = v.as_array().filter(|a| a.len() <= params.len()).ok_or_else(bad)?;
        for (dst, n) in params.iter_mut().zip(list) {
            *dst = n.as_f64().map(|f| f as f32).filter(|f| f.is_finite()).ok_or_else(bad)?;
        }
    }
    Ok((program, shader, Material { spirv: Arc::from([]), indices, stride, index_hash, flags, buffer, word, params }))
}

/// `scaleConstant`'s options as a hook.
pub fn constant_of(program: u64, v: &serde_json::Value) -> ApiResult<ProgramHookKind> {
    let o = object(v, "options", &["buffer", "word", "factor", "reciprocal"])?;
    let buffer = count(o, "options", "buffer", 18)?.ok_or_else(|| ApiError::argument("options.buffer is 3 to 18"))?;
    if buffer < 3 {
        return Err(ApiError::argument("options.buffer is one of the program's uniform buffers, 3 to 18 (c3...)"));
    }
    let word = count(o, "options", "word", 16383)?
        .ok_or_else(|| ApiError::argument("options.word is the word in the buffer, 0 to 16383"))?;
    let factor =
        factor_ok(number(o, "options", "factor")?.ok_or_else(|| ApiError::argument("options.factor is a number"))?)?;
    let power = if flag(o, "options", "reciprocal")?.unwrap_or(false) { -1 } else { 1 };
    Ok(ProgramHookKind::Constant { program, buffer, word, factor, power })
}

/// `blendHistory`'s options as a hook.
pub fn history_of(program: u64, v: &serde_json::Value) -> ApiResult<ProgramHookKind> {
    let o = object(v, "options", &["weight", "radius", "channels"])?;
    let weight = number(o, "options", "weight")?
        .filter(|w| *w > 0.0 && *w <= HISTORY_WEIGHT_MAX)
        .ok_or_else(|| ApiError::argument(format!("options.weight is above 0 and at most {HISTORY_WEIGHT_MAX}")))?;
    let radius = count(o, "options", "radius", HISTORY_RADIUS_MAX)?.unwrap_or(0);
    let channels = match o.get("channels") {
        None => 0xF,
        Some(c) => {
            let text = c.as_str().unwrap_or("");
            let mut bits = 0u32;
            for ch in text.chars() {
                let bit = match ch {
                    'r' => 1,
                    'g' => 2,
                    'b' => 4,
                    'a' => 8,
                    _ => 0,
                };
                if bit == 0 || bits & bit != 0 {
                    bits = 0;
                    break;
                }
                bits |= bit;
            }
            if bits == 0 {
                return Err(ApiError::argument("options.channels is some of \"rgba\", each once"));
            }
            bits
        }
    };
    Ok(ProgramHookKind::History { program, weight: weight as f32, radius, channels })
}

impl ProgramsService {
    /// The hooks to publish, in the order they were made, not their slots': a slot freed and used again is no earlier
    /// layer (base colour layers stack in the list's order). A handle's generation counts up with each hook made.
    fn listed(&self) -> Vec<ProgramHook> {
        let mut made: Vec<_> = self.hooks.iter().collect();
        made.sort_by_key(|(h, _, _)| h.generation);
        made.into_iter()
            .map(|(h, owner, k)| ProgramHook {
                id: u64::from(h.id) << 32 | u64::from(h.generation),
                owner: owner.to_string(),
                kind: k.kind.clone(),
            })
            .collect()
    }

    // A preload and a replacement have independent budgets. Every handle counts, even when
    // several requests share one shader. Only a replacement reserves a draw selector.
    fn material_available(&self, id: &ModId, selector: Option<(u64, u32)>) -> ApiResult<()> {
        let (mut mine, mut total) = (0, 0);
        for (_, owner, hook) in self.hooks.iter() {
            match (&hook.kind, selector) {
                (ProgramHookKind::Material { program, material }, Some((key, indices))) => {
                    if *program == key && material.indices == indices {
                        return Err(ApiError::argument(format!(
                            "a material already owns program {key:016x} with {indices} indices"
                        )));
                    }
                }
                (ProgramHookKind::MaterialPreload { .. }, None) => {}
                _ => continue,
            }
            total += 1;
            if owner == id {
                mine += 1;
            }
        }
        if mine >= MATERIALS_PER_MOD || total >= MATERIALS_MAX {
            let what = if selector.is_some() { "materials" } else { "material preloads" };
            return Err(ApiError::limit(format!("at most 16 {what} per mod and 64 across all mods")));
        }
        Ok(())
    }

    fn prune_material_cache(&mut self) {
        self.material_cache.retain(|cached| {
            self.hooks.iter().any(|(_, id, h)| {
                let words = match &h.kind {
                    ProgramHookKind::Material { material, .. } => &material.spirv,
                    ProgramHookKind::MaterialPreload { spirv, .. } => spirv,
                    _ => return false,
                };
                id == &cached.owner && Arc::ptr_eq(words, &cached.words)
            })
        });
    }
}

impl Services {
    fn material_shader(&self, id: &ModId, rel: &str) -> ApiResult<Arc<[u32]>> {
        if let Some(cached) = self.programs.borrow().material_cache.iter().find(|c| &c.owner == id && c.path == rel)
            && self.mod_file(id, rel, GLSL_MAX).is_ok_and(|bytes| bytes == cached.source.as_bytes())
        {
            return Ok(Arc::clone(&cached.words));
        }
        let (words, source) = self.shader_compiled(id, rel, ShaderFiles::Folder)?;
        let info =
            crate::spirv::check_material(&words).map_err(|why| ApiError::argument(format!("{rel:.200}: {why}")))?;
        if info.source.is_none_or(|kept| kept.replace("\r\n", "\n") != source.replace("\r\n", "\n")) {
            return Err(ApiError::argument(format!("{rel:.200}: the compiled material does not match its GLSL")));
        }
        let mut g = self.programs.borrow_mut();
        // Bound the cache even when a mod releases and replaces many shaders in a single frame.
        if g.material_cache.len() >= 2 * MATERIALS_MAX {
            g.prune_material_cache();
        }
        g.material_cache.retain(|c| &c.owner != id || c.path != rel);
        g.material_cache.push(CachedMaterial {
            owner: id.clone(),
            path: rel.to_owned(),
            source,
            words: Arc::clone(&words),
        });
        Ok(words)
    }

    fn program_hook_add(
        &self,
        main: &MainThread,
        id: &ModId,
        kind: ProgramHookKind,
        what: String,
    ) -> ApiResult<Handle> {
        let live = self.live_key();
        let h = {
            let mut g = self.programs.borrow_mut();
            let mine = g.hooks.count_of(id);
            if mine >= HOOKS_PER_MOD {
                return Err(ApiError::limit(format!("the mod has {mine} program hooks already: release one first")));
            }
            let h = g
                .hooks
                .insert(id, Hook { kind, live })
                .ok_or_else(|| ApiError::limit("the mods' program hooks are full"))?;
            g.dirty = true;
            h
        };
        let owner = id.clone();
        self.live_hold(main, id, live, what, move |s, _| {
            s.program_hook_drop(&owner, h);
        });
        Ok(h)
    }

    fn program_hook_drop(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut g = self.programs.borrow_mut();
        let k = g.hooks.remove(id, h)?;
        g.dirty = true;
        Some(k.live)
    }

    /// `ProgramHook.release()`.
    pub fn program_hook_release(&self, id: &ModId, h: Handle) {
        self.live_end(self.program_hook_drop(id, h));
    }

    fn sink_ok(&self) -> ApiResult<()> {
        if self.hosts().programs.is_none() {
            return Err(ApiError::not_available("gfx.programs (no renderer takes program hooks)"));
        }
        Ok(())
    }

    /// `gfx.programs.watch`.
    pub fn program_watch(&self, main: &MainThread, id: &ModId, program: &str) -> ApiResult<Handle> {
        self.sink_ok()?;
        let program = program_key(program)?;
        self.program_hook_add(
            main,
            id,
            ProgramHookKind::Watch { program },
            format!("a watch on program {program:016x}"),
        )
    }

    /// Omit the programs' graphics draws as a batch for as long as a native system mod holds the hooks.
    pub(crate) fn program_skip_draws(&self, main: &MainThread, id: &ModId, programs: &[u64]) -> ApiResult<Vec<Handle>> {
        self.sink_ok()?;
        if programs.contains(&0) {
            return Err(ApiError::argument("a draw skip needs a nonzero program key"));
        }
        {
            // Check the whole batch before registering anything. A retry while the table is full does no journal work.
            let g = self.programs.borrow();
            if programs.len() > HOOKS_MAX - g.hooks.len() {
                return Err(ApiError::limit("the mods' program hooks have too few free slots"));
            }
            if programs.len() > HOOKS_PER_MOD - g.hooks.count_of(id) {
                return Err(ApiError::limit("the mod has too few free program hooks"));
            }
        }
        let mut hooks = Vec::with_capacity(programs.len());
        for &program in programs {
            let hook = self.program_hook_add(
                main,
                id,
                ProgramHookKind::SkipDraws { program },
                format!("draws of program {program:016x} skipped"),
            );
            match hook {
                Ok(hook) => hooks.push(hook),
                Err(e) => {
                    for hook in hooks {
                        self.program_hook_release(id, hook);
                    }
                    return Err(e);
                }
            }
        }
        Ok(hooks)
    }

    /// `gfx.programs.seen`.
    pub fn program_seen(&self, id: &ModId, program: &str, presents: i64) -> ApiResult<bool> {
        let program = program_key(program)?;
        if !(1..=SEEN_MAX).contains(&presents) {
            return Err(ApiError::argument(format!("presents is 1 to {SEEN_MAX}")));
        }
        let watched = self
            .programs
            .borrow()
            .hooks
            .iter()
            .any(|(_, o, k)| o == id && matches!(k.kind, ProgramHookKind::Watch { program: p } if p == program));
        if !watched {
            return Err(ApiError::argument(format!("the mod does not watch program {program:016x}: watch it first")));
        }
        let ago = self.hosts().programs.as_ref().and_then(|p| p.seen(program));
        Ok(ago.is_some_and(|a| a < presents.unsigned_abs()))
    }

    /// `gfx.programs.afterDraw`, over the mod's folder's shaders or the ones a built-in mod carries.
    pub fn program_after_draw(
        &self,
        main: &MainThread,
        id: &ModId,
        program: &str,
        options: &serde_json::Value,
        files: ShaderFiles<'_>,
    ) -> ApiResult<Handle> {
        self.sink_ok()?;
        let program = program_key(program)?;
        let o = object(options, "options", &["shader", "params"])?;
        let Some(rel) = o.get("shader").and_then(serde_json::Value::as_str) else {
            return Err(ApiError::argument("options.shader is the path of a .glsl file in the mod's folder"));
        };
        let h = self.screen_effect_make(main, id, rel, o.get("params"), EffectPoint::AfterDraw, files)?;
        self.effect_program_set(id, h, program);
        Ok(h)
    }

    /// `gfx.programs.overridePipeline`.
    pub fn program_pipeline(&self, main: &MainThread, id: &ModId, options: &serde_json::Value) -> ApiResult<Handle> {
        self.sink_ok()?;
        let kind = pipeline_of(options)?;
        self.program_hook_add(main, id, kind, "a pipeline hook".into())
    }

    /// `gfx.programs.patchCurve`.
    pub fn program_curve(&self, main: &MainThread, id: &ModId, patch: &CurvePatch) -> ApiResult<Handle> {
        self.sink_ok()?;
        let kind = curve_hook(patch)?;
        self.program_hook_add(main, id, kind, format!("a curve patch of {} operations", patch.ops.len()))
    }

    /// `gfx.programs.scaleConstant`.
    pub fn program_constant(
        &self,
        main: &MainThread,
        id: &ModId,
        program: &str,
        options: &serde_json::Value,
    ) -> ApiResult<Handle> {
        self.sink_ok()?;
        let program = program_key(program)?;
        let kind = constant_of(program, options)?;
        self.program_hook_add(main, id, kind, format!("a constant of program {program:016x} scaled"))
    }

    /// Apply a minimum to the word the renderer receives, even when the frame step changes between draws.
    pub(crate) fn program_constant_minimum(
        &self,
        main: &MainThread,
        id: &ModId,
        program: u64,
        buffer: u32,
        word: u32,
        minimum: f32,
    ) -> ApiResult<Handle> {
        self.sink_ok()?;
        if program == 0 || !(3..=18).contains(&buffer) || word >= 16384 {
            return Err(ApiError::argument("invalid program or uniform buffer word"));
        }
        let factor = factor_ok(f64::from(minimum))?;
        let kind = ProgramHookKind::Constant { program, buffer, word, factor, power: 0 };
        self.program_hook_add(main, id, kind, format!("minimum for program {program:016x} c{buffer} word {word}"))
    }

    /// `gfx.programs.blendHistory`: one a program.
    pub fn program_history(
        &self,
        main: &MainThread,
        id: &ModId,
        program: &str,
        options: &serde_json::Value,
    ) -> ApiResult<Handle> {
        self.sink_ok()?;
        let program = program_key(program)?;
        let kind = history_of(program, options)?;
        let taken = self
            .programs
            .borrow()
            .hooks
            .iter()
            .any(|(_, _, k)| matches!(k.kind, ProgramHookKind::History { program: p, .. } if p == program));
        if taken {
            return Err(ApiError::argument(format!(
                "program {program:016x}'s target is blended with its history already"
            )));
        }
        self.program_hook_add(main, id, kind, format!("program {program:016x}'s target blended with its history"))
    }

    /// `ProgramHook.setFactor`.
    pub fn program_factor_set(&self, id: &ModId, h: Handle, factor: f64) -> ApiResult<()> {
        let mut g = self.programs.borrow_mut();
        let k = g.hooks.get_mut(id, h).ok_or_else(|| ApiError::stale("program hook"))?;
        let ProgramHookKind::Constant { factor: f, .. } = &mut k.kind else {
            return Err(ApiError::argument("setFactor is a scaleConstant hook's"));
        };
        let n = factor_ok(factor)?;
        if *f != n {
            *f = n;
            g.dirty = true;
        }
        Ok(())
    }

    /// At the frame's end: the hooks published when any changed.
    pub(crate) fn programs_step(&mut self) {
        let hosts = self.hosts();
        let g = self.programs.get_mut();
        if !g.dirty {
            return;
        }
        g.dirty = false;
        g.prune_material_cache();
        let out = g.listed();
        if out.is_empty() && !g.published {
            return;
        }
        g.published = !out.is_empty();
        if let Some(p) = &hosts.programs {
            p.publish(&out);
        }
    }
}

impl GfxProgramsApi for Services {
    fn watch(&self, cx: &mut CallCx<'_>, program: &str) -> ApiResult<Handle> {
        let main = cx.main()?;
        self.program_watch(main, cx.mod_id, program)
    }

    fn seen(&self, cx: &mut CallCx<'_>, program: &str, presents: i64) -> ApiResult<bool> {
        self.program_seen(cx.mod_id, program, presents)
    }

    fn after_draw(&self, cx: &mut CallCx<'_>, program: &str, options: &Json) -> ApiResult<Handle> {
        if !self.holds_p(cx.mod_id, Permission::GfxShader) {
            return Err(ApiError::permission("gfx.shader"));
        }
        let main = cx.main()?;
        let o = options.to_value()?;
        let id = cx.mod_id.clone();
        self.compiles_uncounted(cx, || self.program_after_draw(main, &id, program, &o, ShaderFiles::Folder))
    }

    fn blend_history(&self, cx: &mut CallCx<'_>, program: &str, options: &Json) -> ApiResult<Handle> {
        let main = cx.main()?;
        let o = options.to_value()?;
        self.program_history(main, cx.mod_id, program, &o)
    }

    fn override_pipeline(&self, cx: &mut CallCx<'_>, options: &Json) -> ApiResult<Handle> {
        let main = cx.main()?;
        let o = options.to_value()?;
        self.program_pipeline(main, cx.mod_id, &o)
    }

    fn patch_curve(&self, cx: &mut CallCx<'_>, options: &Json) -> ApiResult<Handle> {
        let main = cx.main()?;
        let patch = curve_of(&options.to_value()?)?;
        self.program_curve(main, cx.mod_id, &patch)
    }

    fn base_colour(
        &self,
        cx: &mut CallCx<'_>,
        program: &str,
        colour: &str,
        band: &BaseColourBand,
    ) -> ApiResult<Handle> {
        // A player's mod names a part of Link, not a program (system/tunic-colours' setColour): how a part is coloured can
        // then change under it (#4217's texture recolour).
        if !self.is_system(cx.mod_id) {
            return Err(ApiError::permission(
                "baseColour (a system mod's only: setColour of system/tunic-colours colours a part of Link)",
            ));
        }
        let main = cx.main()?;
        self.sink_ok()?;
        let program = program_key(program)?;
        if program == 0 {
            return Err(ApiError::argument("baseColour needs a nonzero program key"));
        }
        let kind = ProgramHookKind::BaseColour {
            program,
            tint: base_colour_tint(colour, band)?,
            draw: base_colour_draw(band)?,
        };
        self.program_hook_add(main, cx.mod_id, kind, format!("program {program:016x} recoloured"))
    }

    fn preload_material(&self, cx: &mut CallCx<'_>, program: &str, options: &Json) -> ApiResult<Handle> {
        if !self.holds_p(cx.mod_id, Permission::GfxShader) {
            return Err(ApiError::permission("gfx.shader"));
        }
        let main = cx.main()?;
        self.sink_ok()?;
        let o = options.to_value()?;
        let (program, path) = material_preload_of(program, &o)?;
        self.programs.borrow().material_available(cx.mod_id, None)?;
        let id = cx.mod_id.clone();
        let spirv = self.compiles_uncounted(cx, || self.material_shader(&id, path))?;
        let kind = ProgramHookKind::MaterialPreload { program, spirv };
        self.program_hook_add(main, &id, kind, format!("material preload for program {program:016x}"))
    }

    fn replace_material(&self, cx: &mut CallCx<'_>, program: &str, options: &Json) -> ApiResult<Handle> {
        if !self.holds_p(cx.mod_id, Permission::GfxShader) {
            return Err(ApiError::permission("gfx.shader"));
        }
        let main = cx.main()?;
        self.sink_ok()?;
        let o = options.to_value()?;
        let (program, path, mut material) = material_of(program, &o)?;
        self.programs.borrow().material_available(cx.mod_id, Some((program, material.indices)))?;
        let id = cx.mod_id.clone();
        material.spirv = self.compiles_uncounted(cx, || self.material_shader(&id, path))?;
        let kind = ProgramHookKind::Material { program, material: Arc::new(material) };
        self.program_hook_add(main, &id, kind, format!("material on program {program:016x}"))
    }

    fn scale_constant(&self, cx: &mut CallCx<'_>, program: &str, options: &Json) -> ApiResult<Handle> {
        let main = cx.main()?;
        let o = options.to_value()?;
        self.program_constant(main, cx.mod_id, program, &o)
    }
}

impl ProgramHookApi for Services {
    fn set_tint(&self, cx: &mut CallCx<'_>, this: Handle, colour: &str, band: &BaseColourBand) -> ApiResult<()> {
        let mut g = self.programs.borrow_mut();
        let k = g.hooks.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("program hook"))?;
        let ProgramHookKind::BaseColour { tint: old, draw: old_draw, .. } = &mut k.kind else {
            return Err(ApiError::argument("setTint needs a baseColour hook"));
        };
        let (new, draw) = (base_colour_tint(colour, band)?, base_colour_draw(band)?);
        if *old != new || *old_draw != draw {
            (*old, *old_draw) = (new, draw);
            g.dirty = true;
        }
        Ok(())
    }

    fn clear_tint(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        let mut g = self.programs.borrow_mut();
        let k = g.hooks.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("program hook"))?;
        let ProgramHookKind::BaseColour { tint, .. } = &mut k.kind else {
            return Err(ApiError::argument("clearTint needs a baseColour hook"));
        };
        if tint[0] >= 0.0 {
            tint[..3].fill(BASE_COLOUR_OFF);
            g.dirty = true;
        }
        Ok(())
    }

    fn set_factor(&self, cx: &mut CallCx<'_>, this: Handle, factor: f64) -> ApiResult<()> {
        self.program_factor_set(cx.mod_id, this, factor)
    }

    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        self.program_hook_release(cx.mod_id, this);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_colour_and_band_are_the_renderers_twelve_numbers() {
        let all = base_colour_tint("#ff0000", &BaseColourBand::default()).unwrap();
        assert_eq!(all[..4], [1.0, 0.0, 0.0, 0.1], "linear red, brightness 0.1");
        assert_eq!(all[6..8], [-1.5, -2.0], "no hue: every hue fully in");
        assert_eq!(all[10..], [-1.0, 2.0], "no window: no fade at black or white");
        let green = BaseColourBand { hue: Some(120.0), width: Some(40.0), ..Default::default() };
        let t = base_colour_tint("#808080", &green).unwrap();
        assert!((t[0] - 0.2158605).abs() < 1e-5, "sRGB 128 in linear light");
        assert!((t[4] + 0.5).abs() < 1e-5 && (t[5] - 0.8660254).abs() < 1e-5, "120 degrees");
        assert!((t[6] - 40f32.to_radians().cos()).abs() < 1e-5 && (t[7] - 60f32.to_radians().cos()).abs() < 1e-5);
        assert!((t[8] - 3.0 / 255.0).abs() < 1e-7 && (t[9] - 12.0 / 255.0).abs() < 1e-7);
        for bad in ["red", "#12345", "#1234567", "#gg0000", "ff0000"] {
            assert!(base_colour_tint(bad, &BaseColourBand::default()).is_err(), "{bad}");
        }
        for band in [
            BaseColourBand { brightness: Some(0.0), ..Default::default() },
            BaseColourBand { brightness: Some(f64::NAN), ..Default::default() },
            BaseColourBand { hue: Some(10.0), width: Some(0.0), ..Default::default() },
            BaseColourBand { chroma_floor: Some(12.0), chroma_full: Some(3.0), ..Default::default() },
            BaseColourBand { light_low: Some(0.6), light_high: Some(0.4), ..Default::default() },
        ] {
            assert!(base_colour_tint("#ff0000", &band).is_err(), "{band:?}");
        }
    }

    #[test]
    fn a_material_preload_only_takes_an_exact_key_and_shader_path() {
        let options = json!({"shader":"effects/sample.material.glsl"});
        let key = "1234567890abcdef";
        assert_eq!(
            material_preload_of(key, &options).unwrap(),
            (0x1234_5678_90ab_cdef, "effects/sample.material.glsl")
        );
        for bad in ["*", "", "0000000000000000", "0123456789abcdeg"] {
            assert!(material_preload_of(bad, &options).is_err());
        }
        for bad in [
            json!({}),
            json!({"shader":false}),
            json!({"shader":"screen.glsl"}),
            json!({"shader":"sample.material.glsl","params":[]}),
            json!({"shader":"sample.material.glsl","indices":36}),
        ] {
            assert!(material_preload_of(key, &bad).is_err());
        }
    }

    #[test]
    fn duplicate_preloads_consume_their_own_budget_and_reserve_no_draws() {
        let mut g = ProgramsService::default();
        let mut journal = crate::journal::Journal::new();
        let words: Arc<[u32]> = Arc::from([1, 2]);
        let preload = ProgramHookKind::MaterialPreload { program: 7, spirv: Arc::clone(&words) };
        let owner = ModId::new("test/0");
        let other = ModId::new("test/other");
        g.material_cache.push(CachedMaterial {
            owner: owner.clone(),
            path: "x.material.glsl".into(),
            source: String::new(),
            words: Arc::clone(&words),
        });
        for i in 0..4 {
            let id = ModId::new(format!("test/{i}"));
            for _ in 0..16 {
                g.material_available(&id, None).unwrap();
                g.hooks.insert(&id, Hook { kind: preload.clone(), live: journal.live_key() }).unwrap();
            }
            assert!(g.material_available(&id, None).is_err());
            g.material_available(&id, Some((7, 36))).unwrap();
        }
        assert!(g.material_available(&other, None).is_err());
        g.prune_material_cache();
        assert_eq!(g.material_cache.len(), 1);
        let options = json!({"shader":"x.material.glsl","indices":36});
        let (_, _, mut material) = material_of("0000000000000007", &options).unwrap();
        material.spirv = Arc::clone(&words);
        let kind = ProgramHookKind::Material { program: 7, material: Arc::new(material) };
        let handle = g.hooks.insert(&owner, Hook { kind, live: journal.live_key() }).unwrap();
        assert!(g.material_available(&other, Some((7, 36))).is_err());
        assert_eq!(g.hooks.remove_owner(&ModId::new("test/1")).len(), 16);
        g.material_available(&other, None).unwrap();
        g.hooks.remove(&owner, handle).unwrap();
        g.prune_material_cache();
        assert_eq!(g.material_cache.len(), 1);
        assert_eq!(g.hooks.remove_owner(&owner).len(), 16);
        g.prune_material_cache();
        assert!(g.material_cache.is_empty());
    }

    #[test]
    fn hooks_are_listed_in_the_order_they_were_made_though_a_slot_is_used_again() {
        let mut g = ProgramsService::default();
        let mut journal = crate::journal::Journal::new();
        let owner = ModId::new("test/layers");
        let mut add = |g: &mut ProgramsService, program| {
            g.hooks.insert(&owner, Hook { kind: ProgramHookKind::Watch { program }, live: journal.live_key() }).unwrap()
        };
        let a = add(&mut g, 1);
        add(&mut g, 2);
        g.hooks.remove(&owner, a).unwrap();
        let c = add(&mut g, 3);
        assert_eq!(c.id, a.id, "the slot let go is the one used again, or this checks nothing");
        let programs: Vec<u64> = g
            .listed()
            .iter()
            .map(|h| match h.kind {
                ProgramHookKind::Watch { program } => program,
                _ => unreachable!("only watches were made"),
            })
            .collect();
        assert_eq!(programs, [2, 3]);
    }

    #[test]
    fn material_selectors_require_a_program_or_exact_geometry() {
        let options = json!({"indices": 12, "shader":"surface.material.glsl", "buffer":5, "word":16381,
            "params":[-3, 0.125], "blend":true, "rigidView":true});
        let key = "1234567890abcdef";
        let (program, _, m) = material_of(key, &options).unwrap();
        assert_eq!(program, 0x1234_5678_90ab_cdef);
        assert_eq!((m.indices, m.buffer, m.word, m.flags), (12, 5, 16381, 3));
        assert_eq!(&m.params[..3], &[-3.0, 0.125, 0.0]);
        assert!(material_of("*", &options).is_err());
        assert!(material_of("0000000000000000", &options).is_err());
        for (k, v) in [
            ("indices", json!(0)),
            ("indices", json!(65536)),
            ("stride", json!(0)),
            ("stride", json!(2049)),
            ("word", json!(16382)),
            ("buffer", json!(2)),
            ("params", json!([1.0e100])),
            ("params", json!(vec![0; 33])),
            ("blend", json!(1)),
            ("rigidView", json!("yes")),
            ("indexHash", json!(key)),
            ("shader", json!("effect.glsl")),
            ("unknown", json!(true)),
        ] {
            let mut bad = options.clone();
            bad[k] = v;
            assert!(material_of(key, &bad).is_err(), "{k}");
        }
        let mut mesh = json!({"shader":"mesh.material.glsl","indices":36,"stride":24,"indexHash":key});
        let (program, _, m) = material_of("*", &mesh).unwrap();
        assert_eq!((program, m.index_hash, m.stride), (0, 0x1234_5678_90ab_cdef, 24));
        assert_eq!((m.buffer, m.word, m.flags), (0, 0, 0));
        mesh["buffer"] = json!(5);
        assert!(material_of("*", &mesh).is_err());
    }

    #[test]
    fn a_program_key_is_16_hex_digits() {
        assert_eq!(program_key("1a7482c0ec9991ea").unwrap(), 0x1a74_82c0_ec99_91ea);
        assert_eq!(program_key("1A7482C0EC9991EA").unwrap(), 0x1a74_82c0_ec99_91ea);
        for bad in
            ["", "1a7482c0ec9991e", "1a7482c0ec9991ea0", "0x7482c0ec9991ea", "1a7482c0ec9991eg", "+a7482c0ec9991ea"]
        {
            assert!(program_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_curve_patch_is_read_and_checked() {
        let o = json!({ "find": [2.51, 0.03, 2.43], "weights": [0.3, 0.59, 0.11],
                        "curve": [["imm", 2], ["mul", 0, 5], ["mul", 1, 5], ["mul", 2, 5]] });
        let p = curve_of(&o).unwrap();
        assert_eq!(p.find, vec![2.51, 0.03, 2.43]);
        let ProgramHookKind::Curve { find, weights, ops } = curve_hook(&p).unwrap() else { panic!("not a curve") };
        assert_eq!((find.len(), weights, ops.len()), (3, [0.3, 0.59, 0.11], 16));
        for bad in [
            json!({ "find": [2.51], "weights": [0.3, 0.59, 0.11], "curve": [["imm", 1], ["imm", 1], ["imm", 1]] }),
            json!({ "find": [2.51, 0.03], "weights": [0.3, 0.3, 0.11], "curve": [["imm", 1], ["imm", 1], ["imm", 1]] }),
            json!({ "find": [2.51, 0.03], "weights": [0.3, 0.59], "curve": [["imm", 1], ["imm", 1], ["imm", 1]] }),
            json!({ "find": [2.51, 0.03], "weights": [0.3, 0.59, 0.11], "curve": [["imm", 1]] }),
            json!({ "find": [2.51, 0.03], "weights": [0.3, 0.59, 0.11], "curve": [], "extra": 1 }),
        ] {
            assert!(curve_of(&bad).and_then(|p| curve_hook(&p)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_constant_hook_is_checked() {
        let k = constant_of(5, &json!({ "buffer": 3, "word": 46, "factor": 4, "reciprocal": true })).unwrap();
        assert_eq!(k, ProgramHookKind::Constant { program: 5, buffer: 3, word: 46, factor: 4.0, power: -1 });
        let k = constant_of(5, &json!({ "buffer": 18, "word": 0, "factor": 0.5 })).unwrap();
        assert!(matches!(k, ProgramHookKind::Constant { power: 1, .. }));
        for bad in [
            json!({ "buffer": 2, "word": 0, "factor": 2 }),
            json!({ "buffer": 19, "word": 0, "factor": 2 }),
            json!({ "buffer": 3.5, "word": 0, "factor": 2 }),
            json!({ "buffer": 3, "word": 16384, "factor": 2 }),
            json!({ "buffer": 3, "word": -1, "factor": 2 }),
            json!({ "buffer": 3, "word": 0, "factor": 0 }),
            json!({ "buffer": 3, "word": 0, "factor": 2000 }),
            json!({ "buffer": 3, "word": 0 }),
            json!({ "buffer": 3, "word": 0, "factor": 2, "power": 2 }),
            json!({ "buffer": 3, "word": 0, "factor": 2, "reciprocal": 1 }),
            json!(7),
        ] {
            assert!(constant_of(5, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_history_hook_is_checked() {
        let k = history_of(7, &json!({ "weight": 0.85, "channels": "gb" })).unwrap();
        assert_eq!(k, ProgramHookKind::History { program: 7, weight: 0.85, radius: 0, channels: 0b0110 });
        let k = history_of(7, &json!({ "weight": 0.5, "radius": 4 })).unwrap();
        assert_eq!(k, ProgramHookKind::History { program: 7, weight: 0.5, radius: 4, channels: 0xF });
        for bad in [
            json!({}),
            json!({ "weight": 0 }),
            json!({ "weight": 0.96 }),
            json!({ "weight": 0.5, "radius": 5 }),
            json!({ "weight": 0.5, "radius": 1.5 }),
            json!({ "weight": 0.5, "channels": "" }),
            json!({ "weight": 0.5, "channels": "gg" }),
            json!({ "weight": 0.5, "channels": "x" }),
            json!({ "weight": 0.5, "channels": 6 }),
            json!({ "weight": 0.5, "blend": 1 }),
        ] {
            assert!(history_of(7, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pipeline_hook_names_a_program_or_a_shape() {
        let k =
            pipeline_of(&json!({ "program": "0000000000000abc", "depthBias": { "constant": 3, "slope": 4 } })).unwrap();
        assert_eq!(
            k,
            ProgramHookKind::Pipeline {
                draws: PipelineMatch::Program(0xabc),
                constant: 3.0,
                slope: 4.0,
                clamp: 0.0,
                replace: false
            }
        );
        let k = pipeline_of(&json!({
            "target": { "colors": 0, "depth": true, "square": true, "maxSide": 768 },
            "depthBias": { "constant": 250000 },
            "replace": true,
        }))
        .unwrap();
        let ProgramHookKind::Pipeline { draws: PipelineMatch::Shape(s), replace: true, .. } = k else {
            panic!("{k:?}")
        };
        assert_eq!(
            s,
            TargetShape { colors: Some(0), depth: Some(true), square: Some(true), min_side: 0, max_side: 768 }
        );
        for bad in [
            json!({ "depthBias": {} }),
            json!({ "program": "0000000000000abc", "target": {}, "depthBias": {} }),
            json!({ "program": "0000000000000abc" }),
            json!({ "program": "abc", "depthBias": {} }),
            json!({ "program": "0000000000000abc", "depthBias": { "units": 1 } }),
            json!({ "program": "0000000000000abc", "depthBias": { "constant": 1e9 } }),
            json!({ "target": { "minSide": 800, "maxSide": 768 }, "depthBias": {} }),
            json!({ "target": { "colors": 9 }, "depthBias": {} }),
            json!({ "target": { "wide": true }, "depthBias": {} }),
        ] {
            assert!(pipeline_of(&bad).is_err(), "{bad}");
        }
    }
}
