//! `gfx.setPost`: the game's own screen effects (its vignette, its depth and edge blurs, the dark that closes in on defeat)
//! softened or turned off. A mod holds a factor an effect, from 1, the game's own, to 0, none, in a handle; the factors
//! of every handle of every mod multiply, so no order of the mods matters, none turns up what another turned down, and
//! what a stopped mod asked for goes with it. The product is handed to `game_core::postfx`, which changes what the game
//! draws with; no mod's code runs there.

use game_core::postfx::{self as core, Factors};

use crate::bindings::{HandleType, PostEffectsApi, PostOptions};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;
use super::slots::Slots;

/// The handles a mod may hold at once.
const PER_MOD: usize = 8;
/// Every mod's together.
const MOST: usize = 256;

/// The mods' factors, each handle's.
pub(crate) struct PostService {
    held: Slots<Held>,
}

struct Held {
    factors: Factors,
    live: LiveKey,
}

impl Default for PostService {
    fn default() -> Self {
        Self { held: Slots::new(HandleType::PostEffects, MOST) }
    }
}

impl PostService {
    /// Every handle's together: what the game draws with.
    pub(crate) fn factors(&self) -> Factors {
        self.held.iter().fold(Factors::OWN, |all, (_, _, h)| all.times(h.factors))
    }
}

/// `was` with the effects the options name; the whole refused for one that is out of range.
fn asked(was: Factors, o: &PostOptions) -> ApiResult<Factors> {
    let one = |name: &str, given: Option<f64>, was: f32| match given {
        None => Ok(was),
        Some(k) if (0.0..=1.0).contains(&k) => Ok(k as f32),
        Some(k) => Err(ApiError::argument(format!(
            "setPost's {name} is from 0 (the effect off) to 1 (the game's own), given {k}"
        ))),
    };
    Ok(Factors {
        vignette: one("vignette", o.vignette, was.vignette)?,
        depth_blur: one("depthBlur", o.depth_blur, was.depth_blur)?,
        edge_blur: one("edgeBlur", o.edge_blur, was.edge_blur)?,
        defeat_filter: one("defeatFilter", o.defeat_filter, was.defeat_filter)?,
    })
}

impl Services {
    /// `gfx.setPost`: a handle with these factors, until it is released or the mod stops.
    pub(crate) fn post_add(&self, cx: &CallCx<'_>, options: &PostOptions) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        if !core::available() {
            return Err(ApiError::not_available("gfx.setPost (this game build has no place for it)"));
        }
        let factors = asked(Factors::OWN, options)?;
        let live = self.live_key();
        let h = {
            let mut s = self.post.borrow_mut();
            if s.held.count_of(&id) >= PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod holds at most {PER_MOD} of gfx.setPost's handles at once: change one with its set(), or release one"
                )));
            }
            s.held.insert(&id, Held { factors, live }).ok_or_else(|| {
                ApiError::limit("the mods hold all of gfx.setPost's handles: one must be released first")
            })?
        };
        self.post_publish();
        let owner = id.clone();
        self.live_hold(main, &id, live, "the game's own screen effects softened (gfx.setPost)".into(), move |s, _| {
            s.post_drop(&owner, h);
        });
        Ok(h)
    }

    /// This mod's handle `h` given back: its live effect's key, if it was one of the mod's.
    fn post_drop(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let held = self.post.borrow_mut().held.remove(id, h)?;
        self.post_publish();
        Some(held.live)
    }

    fn post_publish(&self) {
        core::set(self.post.borrow().factors());
    }
}

impl PostEffectsApi for Services {
    fn set(&self, cx: &mut CallCx<'_>, this: Handle, options: &PostOptions) -> ApiResult<()> {
        {
            let mut s = self.post.borrow_mut();
            let held = s.held.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("post effects"))?;
            held.factors = asked(held.factors, options)?;
        }
        self.post_publish();
        Ok(())
    }

    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        if let Some(k) = self.post_drop(cx.mod_id, this) {
            self.live_end(k);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use game_sites::MainThread;

    use super::*;
    use crate::bindings::GfxApi;
    use crate::call::TestHost;
    use crate::disk::MemDisk;
    use crate::error::ErrorClass;
    use crate::manifest::{Reader, parse};
    use crate::perms::Grants;

    const NONE: PostOptions = PostOptions { vignette: None, depth_blur: None, edge_blur: None, defeat_filter: None };

    #[test]
    fn the_mods_factors_multiply_and_each_stop_takes_its_own_away() {
        // (asserted on what the game draws with, `core::now()`: the process's, and no other test here changes it)
        host_sys::fake::reset();
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        game_core::locations::fake::set_for_build(game_core::layout::queries::BUILD);
        let main = MainThread::for_tests();
        let mut s = Services::for_tests(Arc::new(MemDisk::new()));
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        for id in [&a, &b] {
            let json =
                format!("{{\"id\":\"{id}\",\"name\":\"X\",\"version\":\"1.0.0\",\"permissions\":[\"gfx.post\"]}}");
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            s.mod_starting(&main, id, &m, &Grants::from_names(["gfx.post"]), true);
        }
        let mut host = TestHost::default();
        let mut add = |s: &Services, id: &ModId, o: PostOptions| {
            GfxApi::set_post(s, &mut CallCx::on_main(&main, id, &mut host), &o)
        };
        let mut host = TestHost::default();
        let mut set = |s: &Services, id: &ModId, h: Handle, o: PostOptions| {
            PostEffectsApi::set(s, &mut CallCx::on_main(&main, id, &mut host), h, &o)
        };

        let first = add(&s, &a, PostOptions { vignette: Some(0.5), depth_blur: Some(0.5), ..NONE }).unwrap();
        assert_eq!(core::now(), Factors { vignette: 0.5, depth_blur: 0.5, ..Factors::OWN }, "left out: the game's");
        add(&s, &b, PostOptions { vignette: Some(0.5), defeat_filter: Some(0.0), ..NONE }).unwrap();
        let both = Factors { vignette: 0.25, depth_blur: 0.5, edge_blur: 1.0, defeat_filter: 0.0 };
        assert_eq!(core::now(), both, "the mods' multiply, and a 0 wins");

        // (a change is merged; one with a number out of range changes nothing, its other fields neither)
        set(&s, &a, first, PostOptions { depth_blur: Some(1.0), ..NONE }).unwrap();
        assert_eq!(core::now(), Factors { depth_blur: 1.0, ..both });
        for bad in [-0.1, 1.5, f64::NAN, f64::INFINITY] {
            let o = || PostOptions { vignette: Some(1.0), edge_blur: Some(bad), ..NONE };
            let e = set(&s, &a, first, o()).expect_err("out of range");
            assert!(e.class == ErrorClass::Argument && e.message.contains("edgeBlur"), "{bad}: {}", e.message);
            assert_eq!(add(&s, &a, o()).expect_err("out of range").class, ErrorClass::Argument, "{bad}");
        }
        assert_eq!(core::now(), Factors { depth_blur: 1.0, ..both });
        assert!(set(&s, &b, first, NONE).is_err(), "another mod's handle");

        for _ in 1..PER_MOD {
            add(&s, &a, NONE).unwrap();
        }
        let e = add(&s, &a, NONE).expect_err("the mod's most");
        assert!(e.class == ErrorClass::Limit && e.message.contains("set()"), "{}", e.message);

        s.mod_stopped(&main, &a);
        assert_eq!(core::now(), Factors { vignette: 0.5, defeat_filter: 0.0, ..Factors::OWN }, "b's alone");
        assert!(set(&s, &a, first, NONE).is_err(), "a stopped mod's handle");
        s.mod_stopped(&main, &b);
        assert_eq!(core::now(), Factors::OWN, "the game's own again");
        host_sys::fake::set_build("", "");
    }
}
