//! `longshot/actors`' materials: an actor's model's materials read (`materials`) and hidden (`setMaterialVisible`),
//! over `game_core::materials`, and hidden on every actor of a file before it is there (`hideByFile`), over the
//! game's `hide_by_file`. Each hide is a live effect in the journal: a mod that stops takes its hides with it. Several
//! mods may hide the same material of an actor: it is shown again when none hides it. An actor the list removes ends
//! every hide asked of it: each is given back at the actor's next update, should it still be there. What the mods ask is
//! published once a frame, after the last of the mods' code ([`Services::materials_frame_step`]).

use game_api::actors::FileRule;
use game_sites::MainThread;

use crate::bindings::{GameMode, MaterialState};
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::journal::LiveKey;
use crate::value::Handle;

use super::Services;

/// A mod's materials hidden at once.
pub const HIDDEN_PER_MOD: usize = 64;
/// A mod's hides by file at once.
pub const FILE_HIDES_PER_MOD: usize = 64;

/// One mod's hide of one material of one actor.
pub(crate) struct Hiding {
    owner: ModId,
    actor: Handle,
    address: u64,
    material: String,
    live: LiveKey,
}

/// One mod's hide by file.
pub(crate) struct FileHiding {
    owner: ModId,
    rule: FileRule,
    live: LiveKey,
}

fn check_material(material: &str) -> ApiResult<()> {
    if !game_core::materials::name_ok(material) {
        return Err(ApiError::argument(format!(
            "a material's name is 1 to {} bytes of printable ASCII, no space",
            game_core::materials::NAME_MAX - 1
        )));
    }
    Ok(())
}

impl Services {
    pub(crate) fn materials_read(&self, cx: &mut CallCx<'_>, actor: Handle) -> ApiResult<Option<Vec<MaterialState>>> {
        let main = cx.main()?;
        let Some(a) = self.actor(main, actor) else { return Ok(None) };
        Ok(game_core::materials::materials(main, a.address)
            .map(|all| all.into_iter().map(|m| MaterialState { name: m.name, visible: m.shown }).collect()))
    }

    pub(crate) fn material_set_visible(
        &self,
        cx: &mut CallCx<'_>,
        actor: Handle,
        material: &str,
        visible: bool,
    ) -> ApiResult<bool> {
        check_material(material)?;
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        if visible {
            return Ok(self.live_end(self.hiding_drop(main, &id, actor, material)));
        }
        {
            let s = self.actors.borrow();
            if s.hidings.iter().any(|h| h.owner == id && h.actor == actor && h.material == material) {
                return Ok(true);
            }
            if s.hidings.iter().filter(|h| h.owner == id).count() >= HIDDEN_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod hides at most {HIDDEN_PER_MOD} materials at once (show one again first)"
                )));
            }
        }
        let Some(a) = self.actor(main, actor) else { return Ok(false) };
        // (with a map loaded: the pause menu shows actors of its own, made while it is up, and a cutscene's update too;
        //  the hide itself waits for the actor's own update, in any mode)
        let loaded = !matches!(self.game_mode(), GameMode::Title | GameMode::Loading);
        if !loaded || !game_core::materials::set_visible(main, a.address, material, false) {
            return Ok(false);
        }
        let what = format!("{} of {} hidden", material, if a.type_name.is_empty() { "an actor" } else { &a.type_name });
        let (owner, name) = (id.clone(), material.to_owned());
        let live = self.live_add(main, &id, what, move |s, main| {
            s.hiding_drop(main, &owner, actor, &name);
        });
        self.actors.borrow_mut().hidings.push(Hiding {
            owner: id,
            actor,
            address: a.address,
            material: material.to_owned(),
            live,
        });
        Ok(true)
    }

    pub(crate) fn materials_hide_by_file(
        &self,
        cx: &mut CallCx<'_>,
        file: &str,
        material: &str,
        hidden: bool,
    ) -> ApiResult<bool> {
        if !(1..64).contains(&file.len()) || !file.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(ApiError::argument("an actor's file name is 1 to 63 letters, digits and _"));
        }
        check_material(material)?;
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let rule = FileRule { file: file.to_owned(), material: (material != "*").then(|| material.to_owned()) };
        if !hidden {
            return Ok(self.live_end(self.file_hiding_drop(main, &id, &rule)));
        }
        {
            let s = self.actors.borrow();
            if s.file_hidings.iter().any(|h| h.owner == id && h.rule == rule) {
                return Ok(true);
            }
            if s.file_hidings.iter().filter(|h| h.owner == id).count() >= FILE_HIDES_PER_MOD {
                return Err(ApiError::limit(format!(
                    "a mod hides by file at most {FILE_HIDES_PER_MOD} times at once (take one away first)"
                )));
            }
        }
        if !self.game.actors.hide_by_file(main, rule.clone(), true) {
            return Ok(false);
        }
        let what = format!("{} of every {file} hidden", if material == "*" { "all" } else { material });
        let (owner, dropped) = (id.clone(), rule.clone());
        let live = self.live_add(main, &id, what, move |s, main| {
            s.file_hiding_drop(main, &owner, &dropped);
        });
        self.actors.borrow_mut().file_hidings.push(FileHiding { owner: id, rule, live });
        Ok(true)
    }

    /// This mod's hide by file ended (given back when no other mod has the same).
    fn file_hiding_drop(&self, main: &MainThread, id: &ModId, rule: &FileRule) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let i = s.file_hidings.iter().position(|h| &h.owner == id && h.rule == *rule)?;
        let h = s.file_hidings.remove(i);
        if !s.file_hidings.iter().any(|o| o.rule == *rule) {
            self.game.actors.hide_by_file(main, h.rule, false);
        }
        Some(h.live)
    }

    /// The frame's hides and releases published for the actors' next updates: after the frame's last script callbacks
    /// (the together step, the flushes) and the journal's undos (a stop's releases), so all of them reach the next update.
    pub(crate) fn materials_frame_step(&self, main: &MainThread) {
        game_core::materials::frame(main);
    }

    /// This mod's hide of the actor's material ended (shown again when no other mod hides it).
    fn hiding_drop(&self, main: &MainThread, id: &ModId, actor: Handle, material: &str) -> Option<LiveKey> {
        let mut s = self.actors.borrow_mut();
        let i = s.hidings.iter().position(|h| &h.owner == id && h.actor == actor && h.material == material)?;
        let h = s.hidings.remove(i);
        if !s.hidings.iter().any(|o| o.actor == actor && o.material == material) {
            game_core::materials::set_visible(main, h.address, material, true);
        }
        Some(h.live)
    }

    /// The list removed the actor: every hide of it ends, given back should it update again.
    pub(crate) fn materials_actor_gone(&self, main: &MainThread, actor: Handle) {
        let gone: Vec<(LiveKey, u64)> = {
            let mut s = self.actors.borrow_mut();
            let mut gone = Vec::new();
            s.hidings.retain(|h| {
                let keep = h.actor != actor;
                if !keep {
                    gone.push((h.live, h.address));
                }
                keep
            });
            gone
        };
        for (k, address) in gone {
            game_core::materials::let_go(main, address);
            self.live_end(k);
        }
    }
}
