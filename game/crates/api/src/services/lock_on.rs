//! Link's lock-on kept from him (`player.blockLockOn`): the mods' blocks, each a handle, and the frame's step that has
//! the core hold his lock-on invalid while any stands (`game_core::player::hold_lock_on_block`, published by the main
//! thread after the update listeners, made by his own update). The blocks stand together: lock-on is the game's again
//! once the last is released.
//!
//! And the target each mod prefers (`player.preferTarget`): one actor a mod, published by the same step in the mods'
//! load order for the site where the game picks what Link locks on to (`game_core::player::prefer_target`).
//!
//! And his guard at a lock-on held down (`player.blockLockOnGuard`): the mods' blocks, each a handle whose mod may give
//! the game's guard back and take it again (`setGuard`); while any holds it down, the same step has the core keep it so
//! (`game_api::LockOnGame::hold_guard`).

use game_sites::MainThread;

use crate::bindings::{HandleType, LockOnBlockApi, LockOnGuardBlockApi, Permission};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;
use super::slots::Slots;

/// The blocks a mod may hold at once, of each kind.
pub(crate) const BLOCKS_PER_MOD: usize = 16;
/// The blocks held at once, every mod's together, of each kind.
const BLOCKS: usize = 256;

/// The mods' blocks and their preferred targets.
pub(crate) struct LockOn {
    blocks: Slots<LiveKey>,
    guards: Slots<GuardBlock>,
    prefers: Vec<Prefer>,
}

/// A mod's block of Link's guard at a lock-on: whether it gives the game's guard back for now (`setGuard(true)`), and
/// its live effect's key.
#[derive(Default)]
struct GuardBlock {
    up: bool,
    live: LiveKey,
}

/// A mod's preferred target: the actor's handle, the game's serial for it when the mod named it (0 unread then), and
/// its live effect's key.
struct Prefer {
    owner: ModId,
    actor: Handle,
    serial: u32,
    live: LiveKey,
}

impl Default for LockOn {
    fn default() -> Self {
        Self {
            blocks: Slots::new(HandleType::LockOnBlock, BLOCKS),
            guards: Slots::new(HandleType::LockOnGuardBlock, BLOCKS),
            prefers: Vec::new(),
        }
    }
}

impl Services {
    /// `player.blockLockOn`: a block of this mod's, standing until it is released or the mod stops.
    pub(crate) fn player_block_lock_on(&self, cx: &CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let (h, first) = {
            let mut s = self.actors.borrow_mut();
            let l = &mut s.lock_on;
            let held = l.blocks.count_of(&id);
            if held >= BLOCKS_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod holds at most {BLOCKS_PER_MOD} lock-on blocks at once: release one first"
                )));
            }
            let first = held == 0;
            let h = l.blocks.insert(&id, LiveKey::default()).ok_or_else(|| {
                ApiError::limit(format!("{BLOCKS} lock-on blocks stand already (every mod's): release one first"))
            })?;
            (h, first)
        };
        let owner = id.clone();
        let live = self.live_add(main, &id, "a block of Link's lock-on (player.blockLockOn)".into(), move |s, _| {
            s.lock_on_drop(&owner, h);
        });
        if let Some(k) = self.actors.borrow_mut().lock_on.blocks.get_mut(&id, h) {
            *k = live;
        }
        if first {
            host_sys::log::info(&format!("mods: {id}: blocks Link's lock-on"));
        }
        Ok(h)
    }

    /// This mod's block `h` taken out: its live effect's key, if it was one of the mod's.
    fn lock_on_drop(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let key = s.lock_on.blocks.remove(id, h)?;
        if s.lock_on.blocks.count_of(id) == 0 {
            host_sys::log::info(&format!("mods: {id}: lets go of Link's lock-on"));
        }
        Some(key)
    }

    /// Whether a block of `owner`'s counts now: it holds `state.write`, and is a running mod or its tests (`tests:<id>`,
    /// which block as their mod while it runs; their blocks go when they end, as a mod's go when it stops).
    fn lock_on_counts(&self, owner: &ModId) -> bool {
        self.runs_id(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()))
            && self.holds_p(owner, Permission::StateWrite)
    }

    /// Whether a block of Link's lock-on stands now.
    fn lock_on_blocked(&self) -> bool {
        self.actors.borrow().lock_on.blocks.iter().any(|(_, owner, _)| self.lock_on_counts(owner))
    }

    /// Whether a block holds Link's guard down now: any one does, whatever the others give back.
    fn lock_on_guard_blocked(&self) -> bool {
        self.actors.borrow().lock_on.guards.iter().any(|(_, owner, g)| !g.up && self.lock_on_counts(owner))
    }

    /// `player.blockLockOnGuard`: a block of this mod's, holding the guard down until it is released or the mod stops.
    pub(crate) fn player_block_lock_on_guard(&self, cx: &CallCx<'_>) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let (h, first) = {
            let mut s = self.actors.borrow_mut();
            let l = &mut s.lock_on;
            let held = l.guards.count_of(&id);
            if held >= BLOCKS_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod holds at most {BLOCKS_PER_MOD} lock-on guard blocks at once: release one first"
                )));
            }
            let h = l.guards.insert(&id, GuardBlock::default()).ok_or_else(|| {
                ApiError::limit(format!("{BLOCKS} lock-on guard blocks stand already (every mod's): release one first"))
            })?;
            (h, held == 0)
        };
        let owner = id.clone();
        let what = "a block of Link's guard at a lock-on (player.blockLockOnGuard)";
        let live = self.live_add(main, &id, what.into(), move |s, _| {
            s.lock_on_guard_drop(&owner, h);
        });
        if let Some(g) = self.actors.borrow_mut().lock_on.guards.get_mut(&id, h) {
            g.live = live;
        }
        if first {
            host_sys::log::info(&format!("mods: {id}: blocks Link's guard at a lock-on"));
        }
        Ok(h)
    }

    /// This mod's block `h` of the guard taken out: its live effect's key, if it was one of the mod's.
    fn lock_on_guard_drop(&self, id: &ModId, h: Handle) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let g = s.lock_on.guards.remove(id, h)?;
        if s.lock_on.guards.count_of(id) == 0 {
            host_sys::log::info(&format!("mods: {id}: lets go of Link's guard at a lock-on"));
        }
        Some(g.live)
    }

    /// `player.preferTarget` (`None`: `player.clearPreferredTarget`): this mod's preferred target from now, `None`
    /// none. It stands until the mod names another or clears it, or stops. False, and nothing changed, for an actor
    /// not in the list now or whose serial cannot be read (0): which actor it is could not be told at the pick.
    pub(crate) fn player_prefer_target(&self, cx: &CallCx<'_>, actor: Option<Handle>) -> ApiResult<bool> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        // (the actor's identity as the mod names it now: the list keeps an entry's handle when another actor comes to
        // be in its memory, and reads the new one's serial into it)
        let serial = match actor {
            None => 0,
            Some(a) => match self.actor(main, a) {
                Some(found) if found.serial != 0 => found.serial,
                _ => return Ok(false),
            },
        };
        let had = {
            let mut s = self.actors.borrow_mut();
            let p = &mut s.lock_on.prefers;
            match (p.iter_mut().find(|x| x.owner == id), actor) {
                (Some(x), Some(a)) => {
                    (x.actor, x.serial) = (a, serial);
                    return Ok(true);
                }
                (Some(_), None) => p.iter().position(|x| x.owner == id).map(|i| p.remove(i)),
                (None, None) => return Ok(true),
                (None, Some(_)) => None,
            }
        };
        if let Some(x) = had {
            self.live_end(x.live);
            host_sys::log::info(&format!("mods: {id}: prefers no lock-on target"));
            return Ok(true);
        }
        let Some(a) = actor else { return Ok(true) };
        if self.actors.borrow().lock_on.prefers.len() >= game_core::player::PREFER_MAX {
            return Err(ApiError::limit(format!(
                "{} mods prefer a lock-on target already (every mod's): one must clear its own first",
                game_core::player::PREFER_MAX
            )));
        }
        let owner = id.clone();
        let live = self.live_add(main, &id, "a preferred lock-on target (player.preferTarget)".into(), move |s, _| {
            let mut a = s.actors.borrow_mut();
            a.lock_on.prefers.retain(|x| x.owner != owner);
        });
        self.actors.borrow_mut().lock_on.prefers.push(Prefer { owner: id.clone(), actor: a, serial, live });
        host_sys::log::info(&format!("mods: {id}: prefers a lock-on target"));
        Ok(true)
    }

    /// The actors the mods prefer now, in the mods' load order (a mod the load order does not name yet, after the
    /// rest): each one's still in the list, of a running mod that holds `state.write` (or of its tests); each by its
    /// address and the serial it had when the mod named it. One whose list entry holds another serial now is another
    /// actor in its memory (the list keeps the entry's handle), and is left out; so is one whose serial was not read
    /// when it was named (0): which actor it was cannot be told.
    fn lock_on_preferred(&self, main: &MainThread) -> Vec<game_api::actors::ActorRef> {
        let order = std::rc::Rc::clone(&self.load_order.borrow());
        let s = self.actors.borrow();
        let runner = |owner: &ModId| ModId::new(owner.as_str().strip_prefix("tests:").unwrap_or(owner.as_str()));
        let rank = |x: &Prefer| order.iter().position(|id| *id == runner(&x.owner)).unwrap_or(usize::MAX);
        let mut all: Vec<&Prefer> = s
            .lock_on
            .prefers
            .iter()
            .filter(|x| self.runs(&runner(&x.owner)) && self.holds_p(&x.owner, Permission::StateWrite))
            .collect();
        all.sort_by_key(|x| rank(x));
        all.iter()
            .filter_map(|x| {
                let a = self.actor(main, x.actor)?;
                (x.serial != 0 && (a.serial == 0 || a.serial == x.serial))
                    .then_some(game_api::actors::ActorRef { address: a.address, serial: x.serial })
            })
            .collect()
    }

    /// The frame's step, after every update listener and the journal's undos: whether a block stands published for
    /// Link's update, which holds his lock-on invalid from his next one and gives it back once the last ends; whether his
    /// guard at a lock-on is held down, from his next one too; and the mods' preferred targets published.
    pub(crate) fn lock_on_step(&mut self, main: &MainThread) {
        let held = self.lock_on_blocked();
        let no_guard = self.lock_on_guard_blocked();
        let preferred = self.lock_on_preferred(main);
        game_core::player::hold_lock_on_block(main, held);
        self.game.lock_on.hold_guard(main, no_guard);
        game_core::player::prefer_target(main, &preferred);
    }
}

impl LockOnGuardBlockApi for Services {
    fn set_guard(&self, cx: &mut CallCx<'_>, this: Handle, up: bool) -> ApiResult<()> {
        let mut s = self.actors.borrow_mut();
        let g = s.lock_on.guards.get_mut(cx.mod_id, this).ok_or_else(|| ApiError::stale("lock-on guard block"))?;
        g.up = up;
        Ok(())
    }

    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        if let Some(k) = self.lock_on_guard_drop(cx.mod_id, this) {
            self.live_end(k);
        }
        Ok(())
    }
}

impl LockOnBlockApi for Services {
    fn release(&self, cx: &mut CallCx<'_>, this: Handle) -> ApiResult<()> {
        if let Some(k) = self.lock_on_drop(cx.mod_id, this) {
            self.live_end(k);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::disk::MemDisk;

    #[test]
    fn a_lock_on_block_ends_given_back_or_with_its_mod() {
        Services::for_tests(Arc::new(MemDisk::new())).live_handle_ends(
            |s, cx| s.player_block_lock_on(cx).unwrap(),
            |s, cx, h| LockOnBlockApi::release(s, cx, h).unwrap(),
            |s, id| s.actors.borrow().lock_on.blocks.count_of(id),
        );
    }

    #[test]
    fn a_lock_on_guard_block_ends_given_back_or_with_its_mod() {
        Services::for_tests(Arc::new(MemDisk::new())).live_handle_ends(
            |s, cx| s.player_block_lock_on_guard(cx).unwrap(),
            |s, cx, h| LockOnGuardBlockApi::release(s, cx, h).unwrap(),
            |s, id| s.actors.borrow().lock_on.guards.count_of(id),
        );
    }
}
