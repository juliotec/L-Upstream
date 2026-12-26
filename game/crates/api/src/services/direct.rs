//! `actors.direct`: which mod moves an actor for a short while (a cutscene, a hand-over), told to every mod by
//! `ActorInfo.directedBy`. A note of Longshot's: nothing of the game changes, and another mod's writes are not stopped.
//! A live effect in the journal, so it ends with the mod that made it; an actor the list removes ends it too.

use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;
use super::items::owner_of;

/// A mod's actors directed at once.
pub const DIRECTED_PER_MOD: usize = 64;

/// One actor, and the mod that directs it (a mod's tests direct as their mod: `owner_of`).
pub(crate) struct Directing {
    owner: ModId,
    actor: Handle,
    live: LiveKey,
}

impl Services {
    pub(crate) fn direct_actor(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        {
            let s = self.actors.borrow();
            if let Some(d) = s.directings.iter().find(|d| d.actor == actor) {
                return Ok(owner_of(&d.owner) == owner_of(&id));
            }
            if s.directings.iter().filter(|d| owner_of(&d.owner) == owner_of(&id)).count() >= DIRECTED_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod directs at most {DIRECTED_PER_MOD} actors at once (let one go first)"
                )));
            }
        }
        let Some(a) = game_core::actors::find(main, super::actors::game_handle(actor)) else { return Ok(false) };
        let what = if a.type_name.is_empty() { "an actor".to_owned() } else { a.type_name };
        let owner = id.clone();
        let live = self.live_add(main, &id, format!("{what} directed"), move |s, _| {
            s.directing_drop(&owner, actor);
        });
        self.actors.borrow_mut().directings.push(Directing { owner: id, actor, live });
        self.directing_told(actor);
        Ok(true)
    }

    /// The mod's own notice ended; false when it did not direct the actor.
    pub(crate) fn direct_end(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<bool> {
        cx.main()?;
        Ok(self.live_end(self.directing_drop(cx.mod_id, actor)))
    }

    /// The mod that directs the actor now.
    pub(crate) fn directed_by(&self, actor: Handle) -> Option<String> {
        self.actors.borrow().directings.iter().find(|d| d.actor == actor).map(|d| owner_of(&d.owner).to_owned())
    }

    fn directing_drop(&self, id: &ModId, actor: Handle) -> Option<LiveKey> {
        let live = {
            let mut s = self.actors.borrow_mut();
            let i = s.directings.iter().position(|d| owner_of(&d.owner) == owner_of(id) && d.actor == actor)?;
            s.directings.remove(i).live
        };
        self.directing_told(actor);
        Some(live)
    }

    /// The frame's snapshot of the actor, when it is made already, names who directs it now: `list()` says what
    /// `info()` does, whichever mod listed first this frame (the answers kept for the frame are made again).
    fn directing_told(&self, actor: Handle) {
        let by = self.directed_by(actor);
        let mut s = self.actors.borrow_mut();
        if let Some(a) = s.snapshots.iter_mut().find(|a| a.actor == actor) {
            a.directed_by = by;
            s.answers.clear();
        }
    }

    /// The list removed the actor: nobody directs it.
    pub(crate) fn directings_actor_gone(&self, actor: Handle) {
        let gone = {
            let mut s = self.actors.borrow_mut();
            let i = s.directings.iter().position(|d| d.actor == actor);
            i.map(|i| s.directings.remove(i).live)
        };
        self.live_end(gone);
    }
}
