//! `gfx.textures`: the game's own textures recoloured while the game runs (`recolour`, permission `gfx.recolour`).
//!
//! Each mod's recolours are kept here, by texture, and handed whole to the game side ([`Services::recolours_take`],
//! `longshot-game`'s runtime, which works the texture packs out again with them: [`crate::textures::start`]). Each
//! recolour goes at its own pace: a new colour is handed on [`PACE_FRAMES`] frames after its last one was, so one that
//! keeps changing (a dragged colour picker, a cycle) shows as it moves, the newest colour each time, and the texture is
//! not made again each frame. The renderer skips a colour a newer one overtakes before its turn. A recolour taken away (cleared, or its mod stopped) is handed on at once, whatever
//! the others do. The same colour asked again is no change. A recolour is a live effect in the journal: a stopped mod's
//! are taken away.
//!
//! A recolour is held by the texture its name means, so `<name>` and `<file>/<name>` of one texture are one recolour.
//! Which one a name means is the texture index's to say, and it is read (the first time ever: made) only once a pack or a
//! recolour asks, off the game's threads: until then recolours are held by the name given, and
//! [`Services::recolours_index`] joins those of one texture when it comes, the last call on it deciding.

use std::collections::BTreeMap;
use std::sync::Arc;

use content::textures::Index;
use content::textures::tint::{Look, Spec};

use crate::bindings::{GfxTexturesApi, RecolourSelect};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::textures::Recolour;
use crate::value::{FromValue, Json, Value};

use super::Services;

/// Recolours a mod has at once.
pub const RECOLOURS_PER_MOD: usize = 64;
/// Every mod's together.
pub const RECOLOURS_MAX: usize = 256;
/// Parts a recolour has.
pub const PARTS_MAX: usize = 8;
/// Clears remembered until the texture index says what they name.
const CLEARS_MAX: usize = 256;
/// Frames between two colours of a recolour handed to the game side (the first: after it was asked).
pub const PACE_FRAMES: i64 = 2;

struct Held {
    texture: String,
    parts: Vec<Spec>,
    live: LiveKey,
    /// When what is shown was asked (the order a later one of a texture wins by): it moves only as a new colour
    /// is handed on, so one that waits keeps the place of the colour shown.
    order: u64,
    /// When it was last asked.
    asked: u64,
    /// Its colour changed and is not handed on yet.
    changed: bool,
    /// The frame it was last handed on (never yet: it was asked).
    paced_at: i64,
    /// What was last handed on (`None`: nothing yet).
    shown: Option<(String, Vec<Spec>)>,
}

/// The recolours' state.
#[derive(Default)]
pub(crate) struct TexturesService {
    /// By mod, then by the texture ([`TexturesService::key`]).
    held: BTreeMap<(ModId, String), Held>,
    /// Which texture a name means, once it is read.
    index: Option<Arc<Index>>,
    /// Until then: when each name was cleared that may mean a texture held by its other name.
    clears: BTreeMap<(ModId, String), u64>,
    next: u64,
    /// A recolour handed on was taken away since the last hand-on.
    removed: bool,
}

impl TexturesService {
    /// What a mod's recolour of `texture` is held by: the texture's file and name, or (no index yet, or no such
    /// texture) the name as given; in lower case.
    fn key(&self, id: &ModId, texture: &str) -> (ModId, String) {
        let found = self.index.as_ref().and_then(|ix| ix.resolve(texture).ok().map(|k| &ix.entries()[k]));
        let name = found.map_or_else(|| texture.to_owned(), |e| format!("{}/{}", e.stem(), e.name));
        (id.clone(), name.to_ascii_lowercase())
    }

    /// The index come: the recolours held by the names given are held by their textures. Of several of one texture the
    /// last asked stays, none when it was cleared after. The live effects of those gone.
    fn join(&mut self, index: &Arc<Index>) -> Vec<LiveKey> {
        self.index = Some(Arc::clone(index));
        let mut cleared: BTreeMap<(ModId, String), u64> = BTreeMap::new();
        for ((id, name), at) in std::mem::take(&mut self.clears) {
            let last = cleared.entry(self.key(&id, &name)).or_default();
            *last = at.max(*last);
        }
        let mut held: Vec<_> = std::mem::take(&mut self.held).into_iter().collect();
        held.sort_by_key(|(_, h)| h.asked);
        let mut gone = Vec::new();
        for ((id, _), mut h) in held {
            let key = self.key(&id, &h.texture);
            if cleared.get(&key).is_some_and(|&at| at > h.asked) {
                self.removed |= h.shown.is_some();
                gone.push(h.live);
                continue;
            }
            if let Some(was) = self.held.remove(&key) {
                self.removed |= was.shown.is_some();
                gone.push(was.live);
                if was.shown.is_some() && (h.shown.is_none() || was.order > h.order) {
                    // (the colour shown stays until the new one is handed on: the last one handed on, by whichever name)
                    (h.shown, h.order) = (was.shown, was.order);
                }
            }
            self.held.insert(key, h);
        }
        gone
    }

    /// The recolour with this live effect taken away (its mod stopped).
    fn remove_live(&mut self, live: LiveKey) {
        if let Some(key) = self.held.iter().find(|(_, h)| h.live == live).map(|(k, _)| k.clone()) {
            self.remove(&key);
        }
    }

    /// `key`'s recolour taken away: handed on at the next look, unless it was never handed on.
    fn remove(&mut self, key: &(ModId, String)) -> Option<LiveKey> {
        let h = self.held.remove(key)?;
        self.removed |= h.shown.is_some();
        Some(h.live)
    }
}

/// Whether a texture's name is a colour texture's: `<name>_Alb`, or one of a numbered set of them, `<name>_Alb.0`.
fn is_colour(name: &str) -> bool {
    let base = match name.rsplit_once('.') {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    };
    base.to_ascii_lowercase().ends_with("_alb")
}

/// `#rrggbb` as bytes.
fn colour_of(s: &str) -> ApiResult<[u8; 3]> {
    let hex = s.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let Some(hex) = hex else {
        return Err(ApiError::argument(format!(
            "{:?} is not a colour: #rrggbb",
            s.chars().take(40).collect::<String>()
        )));
    };
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
    Ok([byte(0), byte(2), byte(4)])
}

/// `recolour`'s select (left out: every hue, `plain`, every lightness) made a spec with the colour.
pub fn spec_of(to: [u8; 3], select: &RecolourSelect) -> ApiResult<Spec> {
    let number = |v: Option<f64>, key: &str, lo: f64, hi: f64| -> ApiResult<Option<f32>> {
        match v {
            None => Ok(None),
            Some(n) if n.is_finite() && (lo..=hi).contains(&n) => Ok(Some(n as f32)),
            Some(_) => Err(ApiError::argument(format!("select.{key} is a number, {lo} to {hi}"))),
        }
    };
    let band = match (number(select.hue, "hue", -360.0, 720.0)?, number(select.width, "width", 1.0, 180.0)?) {
        (Some(hue), Some(width)) => Some((hue.rem_euclid(360.0), width)),
        (None, None) => None,
        _ => return Err(ApiError::argument("select.hue and select.width go together (a hue band)")),
    };
    let look = match select.look.as_deref() {
        None => Look::Plain,
        Some(name) => Look::by_name(name).ok_or_else(|| {
            ApiError::argument("select.look is one of \"plain\", \"cloth\", \"whole\", \"metal\", \"sheen\", \"vivid\"")
        })?,
    };
    let lo = number(select.light_low, "lightLow", 0.0, 1.0)?.unwrap_or(0.0);
    let hi = number(select.light_high, "lightHigh", 0.0, 1.0)?.unwrap_or(1.0);
    if hi <= lo {
        return Err(ApiError::argument("select.lightHigh is above select.lightLow"));
    }
    let strength = number(select.strength, "strength", 0.0, 1.0)?.unwrap_or(1.0);
    Ok(Spec { to, band, look, light: (lo, hi), strength })
}

/// `recolour`'s colour and select made its parts: one of a `#rrggbb` with the select, or those of a list, each an object
/// of a colour and a select's fields. `None` (no part): cleared.
pub fn parts_of(colour: &serde_json::Value, select: &RecolourSelect) -> ApiResult<Option<Vec<Spec>>> {
    let list = match colour {
        serde_json::Value::Null => return Ok(None),
        serde_json::Value::String(s) => return Ok(Some(vec![spec_of(colour_of(s)?, select)?])),
        serde_json::Value::Array(list) => list,
        _ => return Err(ApiError::argument("colour is \"#rrggbb\", a list of parts or null")),
    };
    if *select != RecolourSelect::default() {
        return Err(ApiError::argument("a list of parts takes no select: each part has its own fields"));
    }
    if list.is_empty() || list.len() > PARTS_MAX {
        return Err(ApiError::argument(format!("a recolour has 1 to {PARTS_MAX} parts (null clears it)")));
    }
    let part = |(i, part): (usize, &serde_json::Value)| {
        let what = format!("part {}", i + 1);
        let named = |e: ApiError| ApiError { message: format!("{what}: {}", e.message), ..e };
        let to = part.get("colour").and_then(serde_json::Value::as_str);
        let (Some(fields), Some(to)) = (part.as_object(), to) else {
            return Err(ApiError::argument(format!("{what} is not an object with a colour, \"#rrggbb\"")));
        };
        let fields = fields.iter().filter(|(name, _)| *name != "colour").map(|(name, v)| {
            let v = match v {
                serde_json::Value::Number(n) => n.as_f64().map_or(Value::Null, Value::Number),
                serde_json::Value::String(s) => Value::String(s.clone()),
                _ => Value::Null,
            };
            (name.clone(), v)
        });
        let select = RecolourSelect::from_value(&Value::Record(fields.collect()), &what)?;
        spec_of(colour_of(to).map_err(named)?, &select).map_err(named)
    };
    list.iter().enumerate().map(part).collect::<ApiResult<Vec<Spec>>>().map(Some)
}

impl Services {
    /// `gfx.textures.recolour`.
    pub fn texture_recolour(
        &self,
        main: &game_sites::MainThread,
        id: &ModId,
        texture: &str,
        parts: Option<Vec<Spec>>,
    ) -> ApiResult<()> {
        let name = texture.rsplit('/').next().unwrap_or(texture);
        if texture.is_empty() || texture.len() > 512 || !is_colour(name) {
            return Err(ApiError::argument(format!(
                "{:?} is not a colour texture's name: it ends in _Alb, or _Alb.<number> (a texture pack's image's \
                 name, <name> or <file>/<name>)",
                texture.chars().take(80).collect::<String>()
            )));
        }
        let key = self.textures.borrow().key(id, texture);
        let Some(parts) = parts else {
            let gone = {
                let mut g = self.textures.borrow_mut();
                // (no index yet: one held by the texture's other name is cleared when it comes)
                let last = |s: &str| s.rsplit('/').next().map(str::to_owned);
                let other =
                    g.index.is_none() && g.held.keys().any(|k| *k != key && k.0 == *id && last(&k.1) == last(&key.1));
                if other && g.clears.len() >= CLEARS_MAX && !g.clears.contains_key(&key) {
                    return Err(ApiError::limit(
                        "too many recolours cleared before the game's textures are listed: clear it again in a moment",
                    ));
                }
                let gone = g.remove(&key);
                if other {
                    g.next += 1;
                    let at = g.next;
                    g.clears.insert(key, at);
                }
                gone
            };
            self.live_end(gone);
            return Ok(());
        };
        {
            let mut g = self.textures.borrow_mut();
            let joined = g.index.is_some();
            g.next += 1;
            let asked = g.next;
            if let Some(h) = g.held.get_mut(&key)
                && h.parts == parts
            {
                if !joined {
                    h.asked = asked; // (the last call on the texture, should it be held by another name too)
                }
                return Ok(()); // (the same again: no change)
            }
            if let Some(h) = g.held.get_mut(&key) {
                h.parts = parts;
                h.texture = texture.to_owned();
                h.asked = asked;
                h.changed = true;
                return Ok(());
            }
            let mine = g.held.keys().filter(|(m, _)| m == id).count();
            if mine >= RECOLOURS_PER_MOD {
                return Err(ApiError::limit(format!("the mod has {mine} recolours already: clear one first")));
            }
            if g.held.len() >= RECOLOURS_MAX {
                return Err(ApiError::limit("the mods' recolours are full"));
            }
        }
        let live = self.live_key();
        {
            let mut g = self.textures.borrow_mut();
            let order = g.next;
            let paced_at = self.frame_no();
            let texture = texture.to_owned();
            g.held
                .insert(key, Held { texture, parts, live, order, asked: order, changed: true, paced_at, shown: None });
        }
        self.live_hold(main, id, live, format!("a recolour of {texture}"), move |s, _| {
            s.textures.borrow_mut().remove_live(live);
        });
        Ok(())
    }

    /// The texture index, once it is read: the recolours are held by their textures from then on. Only the first call
    /// does anything.
    pub fn recolours_index(&self, index: &Arc<Index>) {
        if self.textures.borrow().index.is_some() {
            return;
        }
        let gone = self.textures.borrow_mut().join(index);
        for live in gone {
            self.live_end(live);
        }
    }

    /// The mods' recolours, oldest asked first, when one was taken away or a new colour's turn has come
    /// ([`PACE_FRAMES`]; one that waits goes as it was last handed on, or not at all); `None` while there is nothing new
    /// to hand on.
    pub fn recolours_take(&self) -> Option<Vec<Recolour>> {
        let mut g = self.textures.borrow_mut();
        let frame = self.frame_no();
        let due = |h: &Held| h.changed && frame >= h.paced_at + PACE_FRAMES;
        if !g.removed && !g.held.values().any(due) {
            return None;
        }
        g.removed = false;
        for h in g.held.values_mut() {
            if due(h) {
                (h.changed, h.paced_at) = (false, frame);
                h.order = h.asked;
                h.shown = Some((h.texture.clone(), h.parts.clone()));
            }
        }
        let mut list: Vec<(u64, Recolour)> = g
            .held
            .iter()
            .filter_map(|((m, _), h)| {
                let (texture, parts) = h.shown.clone()?;
                Some((h.order, Recolour { texture, mod_id: m.to_string(), parts }))
            })
            .collect();
        list.sort_by_key(|(o, _)| *o);
        Some(list.into_iter().map(|(_, r)| r).collect())
    }
}

impl GfxTexturesApi for Services {
    fn recolour(&self, cx: &mut CallCx<'_>, texture: &str, colour: &Json, select: &RecolourSelect) -> ApiResult<()> {
        let main = cx.main()?;
        let colour = colour.to_value()?;
        self.texture_recolour(main, cx.mod_id, texture, parts_of(&colour, select)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_select_is_checked_and_made_a_spec() {
        let none = RecolourSelect::default();
        let s = spec_of([1, 2, 3], &none).unwrap();
        assert_eq!((s.band, s.look, s.light), (None, Look::Plain, (0.0, 1.0)));
        let metal = RecolourSelect { look: Some("metal".into()), light_low: Some(0.55), ..none.clone() };
        let s = spec_of([1, 2, 3], &metal).unwrap();
        assert_eq!((s.look, s.light), (Look::Metal, (0.55, 1.0)));
        let s = spec_of([1, 2, 3], &RecolourSelect { hue: Some(-165.0), width: Some(20.0), ..none.clone() }).unwrap();
        assert_eq!(s.band, Some((195.0, 20.0)));
        for bad in [
            RecolourSelect { hue: Some(10.0), ..none.clone() },
            RecolourSelect { hue: Some(10.0), width: Some(400.0), ..none.clone() },
            RecolourSelect { look: Some("steel".into()), ..none.clone() },
            RecolourSelect { light_low: Some(0.6), light_high: Some(0.5), ..none.clone() },
            RecolourSelect { light_low: Some(f64::NAN), ..none.clone() },
            RecolourSelect { strength: Some(1.5), ..none.clone() },
        ] {
            assert!(spec_of([0; 3], &bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_list_is_its_parts_in_order_and_a_wrong_one_is_named() {
        let none = RecolourSelect::default();
        let parts = parts_of(
            &serde_json::json!([
                { "colour": "#d02030", "look": "metal", "lightLow": 0.55 },
                { "colour": "#20a040", "hue": 260, "width": 30, "strength": 0.8 },
            ]),
            &none,
        );
        let parts = parts.unwrap().unwrap();
        assert_eq!((parts[0].to, parts[0].look, parts[0].strength), ([0xd0, 0x20, 0x30], Look::Metal, 1.0));
        assert_eq!((parts[1].to, parts[1].band, parts[1].strength), ([0x20, 0xa0, 0x40], Some((260.0, 30.0)), 0.8));
        assert_eq!(parts.len(), 2);
        let metal = RecolourSelect { look: Some("metal".into()), ..none.clone() };
        let one = parts_of(&serde_json::json!("#010203"), &metal).unwrap().unwrap();
        assert_eq!(
            one,
            parts_of(&serde_json::json!([{ "colour": "#010203", "look": "metal" }]), &none).unwrap().unwrap()
        );
        assert_eq!(parts_of(&serde_json::Value::Null, &none).unwrap(), None);
        let ok = serde_json::json!({ "colour": "#010203" });
        for (bad, why) in [
            (serde_json::json!([]), "1 to 8 parts"),
            (serde_json::json!(vec![ok.clone(); 9]), "1 to 8 parts"),
            (serde_json::json!([ok, { "look": "metal" }]), "part 2 is not an object with a colour"),
            (serde_json::json!([ok, { "colour": "red" }]), "part 2: "),
            (serde_json::json!([{ "colour": "#010203", "strength": 2 }]), "part 1: select.strength"),
            (serde_json::json!([{ "colour": "#010203", "strength": true }]), "strength"),
            (serde_json::json!([{ "colour": "#010203", "blend": "screen" }]), "blend"),
            (serde_json::json!(["#010203"]), "part 1 is not an object"),
            (serde_json::json!(5), "a list of parts or null"),
        ] {
            let e = parts_of(&bad, &none).unwrap_err();
            assert!(e.message.contains(why), "{bad}: {}", e.message);
        }
        assert!(parts_of(&serde_json::json!([{ "colour": "#010203" }]), &metal).is_err(), "a list and a select");
    }

    #[test]
    fn a_numbered_colour_texture_is_one_too() {
        for name in ["X_Alb", "x_alb", "X_Alb.0", "X_Alb.00", "X_Alb.12"] {
            assert!(is_colour(name), "{name}");
        }
        for name in ["X_Nrm", "X_Nrm.0", "X_Alb.", "X_Alb.a", "X_Alb.0.1", "Alb.0", ""] {
            assert!(!is_colour(name), "{name}");
        }
    }

    /// The index of a texture two names name, and of one two files have.
    fn index() -> Arc<Index> {
        let e = |file: &str, name: &str| content::textures::Entry {
            file: file.into(),
            name: name.into(),
            format: 0x0B06,
            width: 4,
            height: 4,
            levels: 1,
            kind: content::textures::Kind::Plain2d,
        };
        Arc::new(Index::new(vec![e("Tex/X.bntx.zs", "X_Alb"), e("A.bntx.zs", "Two_Alb"), e("B.bntx.zs", "Two_Alb")]))
    }

    #[test]
    fn a_texture_s_two_names_are_one_recolour() {
        let s = Services::for_tests(Arc::new(crate::disk::MemDisk::new()));
        let main = game_sites::MainThread::for_tests();
        let id = ModId::new("a/paint");
        s.recolours_index(&index());
        let ask = |tex: &str, c: Option<[u8; 3]>| {
            s.texture_recolour(&main, &id, tex, c.map(|to| vec![Spec { to, ..Spec::default() }])).unwrap();
        };
        let held = || s.textures.borrow().held.len();
        let settle = || s.frame_no.set(s.frame_no.get() + PACE_FRAMES as u64);
        ask("X_Alb", Some([1, 0, 0]));
        ask("tex/x/X_Alb", Some([2, 0, 0]));
        assert_eq!(held(), 1, "the second call takes the first's place");
        settle();
        let shown = s.recolours_take().unwrap();
        assert_eq!((shown.len(), shown[0].parts[0].to), (1, [2, 0, 0]));
        ask("X_Alb", None);
        assert_eq!((held(), s.recolours_take().map(|l| l.len())), (0, Some(0)), "cleared by its other name");
        ask("A/Two_Alb", Some([1, 0, 0]));
        ask("B/Two_Alb", Some([1, 0, 0]));
        ask("Two_Alb", None);
        assert_eq!(held(), 2, "two files' textures are two, and their shared name names neither");
        // (the mod's stop takes them away, whatever they are held by)
        for l in s.journal.borrow_mut().take_live(&id) {
            (l.undo)(&s, &main);
        }
        assert_eq!(held(), 0);
    }

    #[test]
    fn names_given_before_the_index_are_joined_when_it_comes() {
        let run = |calls: &[(&str, Option<u8>)], settled: usize| {
            let s = Services::for_tests(Arc::new(crate::disk::MemDisk::new()));
            let main = game_sites::MainThread::for_tests();
            let id = ModId::new("a/paint");
            for (i, (tex, c)) in calls.iter().enumerate() {
                if i == settled {
                    s.frame_no.set(s.frame_no.get() + PACE_FRAMES as u64);
                    s.recolours_take().expect("handed on by the names given");
                }
                let parts = c.map(|r| vec![Spec { to: [r, 0, 0], ..Spec::default() }]);
                s.texture_recolour(&main, &id, tex, parts).unwrap();
            }
            s.recolours_index(&index());
            let now = s.recolours_take().map(|l| l.iter().map(|r| r.parts[0].to[0]).collect::<Vec<_>>());
            s.frame_no.set(s.frame_no.get() + PACE_FRAMES as u64);
            let then = s.recolours_take().map(|l| l.iter().map(|r| r.parts[0].to[0]).collect::<Vec<_>>());
            assert_eq!(s.journal.borrow_mut().take_live(&id).len(), s.textures.borrow().held.len(), "no effect left");
            (now, then)
        };
        let (short, long) = ("X_Alb", "Tex/X/X_Alb");
        assert_eq!(run(&[(short, Some(1)), (long, Some(2))], 9), (None, Some(vec![2])), "the last asked");
        assert_eq!(
            run(&[(short, Some(1)), (long, Some(2)), (short, Some(1))], 9),
            (None, Some(vec![1])),
            "asked again"
        );
        assert_eq!(run(&[(short, Some(1)), (long, None)], 1), (Some(vec![]), None), "cleared by its other name");
        assert_eq!(run(&[(short, Some(1)), (long, None), (short, Some(3))], 9), (None, Some(vec![3])), "asked after");
        assert_eq!(
            run(&[(short, Some(1)), (long, Some(2))], 1),
            (Some(vec![1]), Some(vec![2])),
            "the colour shown stays until the new one is handed on"
        );
        assert_eq!(run(&[("A/Two_Alb", Some(1)), ("B/Two_Alb", Some(2))], 9), (None, Some(vec![1, 2])), "two textures");
    }

    #[test]
    fn of_two_names_colours_the_last_handed_on_shows_while_a_newer_one_waits() {
        let s = Services::for_tests(Arc::new(crate::disk::MemDisk::new()));
        let main = game_sites::MainThread::for_tests();
        let id = ModId::new("a/paint");
        let ask = |tex: &str, r: u8| {
            s.texture_recolour(&main, &id, tex, Some(vec![Spec { to: [r, 0, 0], ..Spec::default() }])).unwrap();
        };
        let settled = || {
            s.frame_no.set(s.frame_no.get() + PACE_FRAMES as u64);
            s.recolours_take().unwrap().iter().map(|r| r.parts[0].to[0]).collect::<Vec<_>>()
        };
        ask("X_Alb", 1);
        ask("Tex/X/X_Alb", 2);
        assert_eq!(settled(), [1, 2]);
        ask("X_Alb", 3);
        s.recolours_index(&index());
        let now = s.recolours_take().unwrap();
        assert_eq!(now.iter().map(|r| r.parts[0].to[0]).collect::<Vec<_>>(), [2], "not the first name's older colour");
        assert_eq!(settled(), [3]);
    }

    #[test]
    fn a_clear_that_cannot_be_remembered_is_refused_and_changes_nothing() {
        let s = Services::for_tests(Arc::new(crate::disk::MemDisk::new()));
        let main = game_sites::MainThread::for_tests();
        let id = ModId::new("a/paint");
        let ask = |tex: &str, c: Option<Vec<Spec>>| s.texture_recolour(&main, &id, tex, c);
        ask("X_Alb", Some(vec![Spec::default()])).unwrap();
        for i in 0..CLEARS_MAX {
            ask(&format!("f{i}/X_Alb"), None).unwrap();
        }
        ask("Tex/X/X_Alb", Some(vec![Spec::default()])).unwrap();
        let e = ask("Tex/X/X_Alb", None).unwrap_err();
        assert_eq!(e.class, crate::error::ErrorClass::Limit);
        assert_eq!(s.textures.borrow().held.len(), 2, "both still held");
        ask("f0/X_Alb", None).expect("one remembered already is moved up");
    }

    #[test]
    fn a_colour_that_keeps_changing_shows_as_it_moves_and_a_clear_goes_at_once() {
        let s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let main = game_sites::MainThread::for_tests();
        let (a, b) = (ModId::new("a/busy"), ModId::new("b/calm"));
        let none = RecolourSelect::default();
        let ask = |id: &ModId, tex: &str, c: Option<&str>| {
            s.texture_recolour(&main, id, tex, parts_of(&c.into(), &none).unwrap()).unwrap()
        };
        let step = |n: u64| s.frame_no.set(s.frame_no.get() + n);
        let shown = |l: Vec<Recolour>| l.into_iter().map(|r| (r.mod_id, r.parts[0].to)).collect::<Vec<_>>();
        ask(&b, "Calm_Alb", Some("#0000ff"));
        // (a: a new colour every frame, as a dragged picker or a cycle)
        let busy = |i: u8| ask(&a, "Busy_Alb", Some(&format!("#{i:02x}0000")));
        let mut went = Vec::new();
        for i in 1..=(PACE_FRAMES as u8 * 3) {
            busy(i);
            step(1);
            went.extend(s.recolours_take().map(shown));
        }
        let now = |red: u8| vec![("b/calm".to_owned(), [0, 0, 255]), ("a/busy".to_owned(), [red, 0, 0])];
        let pace = PACE_FRAMES as u8;
        assert_eq!(went, [now(pace), now(pace * 2), now(pace * 3)], "a's newest at its pace, never each frame");
        busy(100);
        step(1);
        ask(&b, "Calm_Alb", None);
        assert_eq!(
            shown(s.recolours_take().expect("a clear goes at once")),
            [("a/busy".to_owned(), [pace * 3, 0, 0])],
            "b cleared at once, a as last handed on"
        );
        assert!(s.recolours_take().is_none(), "nothing new");
        step(PACE_FRAMES as u64);
        assert_eq!(shown(s.recolours_take().unwrap()), [("a/busy".to_owned(), [100, 0, 0])], "a's last");
        ask(&a, "Busy_Alb", Some("#640000"));
        step(PACE_FRAMES as u64);
        assert!(s.recolours_take().is_none(), "the same colour again is no change");
        ask(&b, "Calm_Alb", Some("#00ff00"));
        ask(&b, "Calm_Alb", None);
        assert!(s.recolours_take().is_none(), "one cleared before it was ever handed on: nothing to take away");
    }

    #[test]
    fn a_colour_that_waits_keeps_its_place_until_it_is_handed_on() {
        let s = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let main = game_sites::MainThread::for_tests();
        let (a, b) = (ModId::new("a/first"), ModId::new("b/second"));
        let none = RecolourSelect::default();
        let ask = |id: &ModId, c: &str| {
            s.texture_recolour(&main, id, "Same_Alb", parts_of(&c.into(), &none).unwrap()).unwrap()
        };
        let step = |n: u64| s.frame_no.set(s.frame_no.get() + n);
        let mods = |l: Vec<Recolour>| l.into_iter().map(|r| r.mod_id).collect::<Vec<_>>();
        ask(&a, "#010000");
        ask(&b, "#000001");
        step(PACE_FRAMES as u64);
        assert_eq!(mods(s.recolours_take().unwrap()), ["a/first", "b/second"]);
        step(1);
        ask(&b, "#000002");
        step(PACE_FRAMES as u64 - 1);
        assert_eq!(mods(s.recolours_take().unwrap()), ["a/first", "b/second"]);
        // (a's turn has come, b's has not: b, asked last, still holds its place of the colour shown)
        ask(&a, "#020000");
        ask(&b, "#000003");
        assert_eq!(mods(s.recolours_take().unwrap()), ["b/second", "a/first"], "a last of the shown ones");
        step(PACE_FRAMES as u64);
        assert_eq!(mods(s.recolours_take().unwrap()), ["a/first", "b/second"], "then b, asked last");
    }

    #[test]
    fn a_colour_is_rrggbb() {
        assert_eq!(colour_of("#ff8000").unwrap(), [255, 128, 0]);
        for bad in ["ff8000", "#ff80", "#gg8000", "#ff80001", "red"] {
            assert!(colour_of(bad).is_err(), "{bad}");
        }
    }
}
