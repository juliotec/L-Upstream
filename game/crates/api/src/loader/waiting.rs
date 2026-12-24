//! Mods held whole for the player's permission: a player's script mod that requires one the player has not granted has
//! no part of it in the run (its files, patches, textures, themes, languages, content module, code patches' switches
//! and save profile, as its script), and neither has a mod that needs it. [`Loader::keep_out`] takes them out as the
//! mods are resolved, before anything of them is read; [`Loader::held_now`] says what one waits for, asks, and after
//! Allow has it join the running game when it can ([`Row::hot`]), else load at the next start, which is offered.
//!
//! The check before every script's start ([`Loader::can_start`]) and content module's run stays: this one only comes
//! before it.

use super::resolve::{ListEntry, OffReason, Resolution};
use super::{KeptOut, Loader, NoStart, State, log, off_why, start_grants, trust, warn};
use crate::manifest::{ManifestPermission, ModManifest};
use crate::perms::{Grants, Perms};
use crate::profiles::ProfileMod;
use crate::services::Services;

/// What an allowed mod that cannot join the running game says.
const NEXT_START: &str = "you allowed it: it loads at the next start";

/// What one says that waited for nothing of its own, or can join only with one that cannot.
const LATER: &str = "it loads at the next start";

/// What a mod says whose permission this game cannot keep ([`Loader::asked_elsewhere`]).
pub(super) const ELSEWHERE: &str =
    "it waits for the player to grant an unsafe permission, which this game cannot keep: allow it in the launcher";

/// What a held mod with its own saves says beside: whose saves this run plays.
pub(super) const OWN_SAVES: &str = "This run uses your own saves; the mod's saves are kept as they are.";

impl Loader {
    /// The mods of the resolved start (`idx`, `out`: [`Loader::resolve_with`]'s of the rows `list`) that lack a grant
    /// marked as kept out, and what is left of it without them: the mods that needed one marked too, and one that a
    /// marked mod keeps out still out, so the answers bring what the next start would. With nothing to ask for, `out`
    /// as it came.
    pub(super) fn keep_out(&mut self, list: &[usize], idx: Vec<usize>, out: Resolution) -> (Vec<usize>, Resolution) {
        // (a tool reads what the start loads once its questions are answered; the test mode's mods are granted)
        if self.offline || self.tests_on() {
            return (idx, out);
        }
        let mut lacking = false;
        for (k, &o) in out.order.iter().enumerate() {
            let f = idx[o];
            if let Some(i) = self.row(&self.found[f].id)
                && self.lacks(i, f)
            {
                let r = &mut self.rows[i];
                r.kept_out = Some(KeptOut::Grants);
                r.chosen = Some(f);
                r.load_order = k;
                lacking = true;
            }
        }
        if !lacking {
            return (idx, out);
        }
        let entries: Vec<ListEntry<'_>> = (list.iter().map(|&i| &self.rows[i]))
            .filter(|r| r.kept_out.is_none() && out.off_of(&r.id).is_none())
            .map(|r| ListEntry { id: &r.id, enabled: true, version: r.version.as_deref() })
            .collect();
        let (idx, mut left) = self.resolve_with(&entries, false);
        for o in &left.off {
            if self.kept_root(&left, &o.id).is_some()
                && let Some(i) = self.row(&o.id)
            {
                self.rows[i].kept_out = Some(KeptOut::Follows);
            }
        }
        left.off.extend(out.off);
        (idx, left)
    }

    /// The mods a switch's pass resolves beside those it keeps (`keep`) while any is held: each held one that is on,
    /// which has its place as the next start gives it, whether the player answered or not (`None`: none is held).
    pub(super) fn with_held(&self, keep: &[bool]) -> Option<Vec<bool>> {
        let held = |r: &super::Row| r.enabled && r.kept_out.is_some();
        let any = self.rows.iter().zip(keep).any(|(r, k)| !k && held(r));
        any.then(|| self.rows.iter().zip(keep).map(|(r, k)| *k || held(r)).collect())
    }

    /// Whether a mod was held in this run: what the next start loads is looked up then.
    fn held_one(&self) -> bool {
        self.next.is_some() || self.rows.iter().any(|r| r.kept_out.is_some())
    }

    /// What the next start resolves of the mods that are on now (as the scan does, without those held for their code).
    pub(super) fn look_next(&mut self) {
        if self.held_one() {
            let on: Vec<bool> = self.rows.iter().map(|r| r.enabled && r.held.is_none()).collect();
            self.next = Some(self.resolve_rows(&on));
        }
    }

    /// Whether the row's mod, left out by the resolver at the start (for a held one, say), has its place at the next: it
    /// loads there unless it waits for the player ([`Loader::left_out_again`]). (One that can join the running game
    /// does: [`Loader::switch_frame`].)
    pub(super) fn has_its_place(&self, r: &super::Row) -> bool {
        r.enabled
            && !r.live
            && r.state == State::NotLoaded
            && r.kept_out.is_none()
            && self.next.as_ref().is_some_and(|(idx, next)| self.order_has(idx, next, &r.id))
            && self.resolved.result.off_of(&r.id).is_some()
    }

    /// Whether the player's mod of row `i`, its copy `f`, lacks what its start needs. Never a development mod: its
    /// author's folder loads, and its script asks as it starts.
    fn lacks(&self, i: usize, f: usize) -> bool {
        let (r, found) = (&self.rows[i], &self.found[f]);
        !r.system
            && !r.dev
            && found.native.is_none()
            && found
                .manifest
                .as_deref()
                .is_some_and(|m| m.runtime.is_some() && start_grants(m, false, &self.listed_grants(i, m)).is_err())
    }

    /// What the row's mod would start with, from the profile's lists as the start read them (the services' own are
    /// not made yet).
    fn listed_grants(&self, i: usize, m: &ModManifest) -> Grants {
        let r = &self.rows[i];
        let mut perms = Perms::new();
        perms.listed(&r.id, r.listed_granted.as_deref(), false);
        perms.listed_extras(&r.id, r.listed_extras.unasked.as_deref(), r.listed_extras.taken_back.as_deref());
        perms.starts_with(m)
    }

    /// The kept out mod at the root of why `id` does not load, following what each needs.
    pub(super) fn kept_root(&self, out: &Resolution, id: &str) -> Option<String> {
        let mut at = id;
        for _ in 0..=out.off.len() {
            let other = out.off_of(at)?.other.as_deref()?;
            if self.row(other).is_some_and(|i| self.rows[i].kept_out == Some(KeptOut::Grants)) {
                return Some(other.to_owned());
            }
            at = other;
        }
        None
    }

    /// The mods the start kept out asked for, in load order, once the services are there.
    pub(super) fn ask_held(&mut self, services: &mut Services) {
        let mut held: Vec<usize> =
            (0..self.rows.len()).filter(|&i| self.rows[i].kept_out == Some(KeptOut::Grants)).collect();
        held.sort_by_key(|&i| self.rows[i].load_order);
        for i in held {
            self.held_now(services, i);
            let r = &self.rows[i];
            warn(&format!("mods: {} {}: nothing of it is loaded: {}", r.id, self.manifest_of(i).version, r.why));
        }
        self.look_next();
        self.needs_follow();
    }

    /// The kept out row `i`, on, as its grants are now: with one missing it waits and the prompt asks; with all of
    /// them it joins the running game at the switches' pass when it can, else loads at the next start.
    pub(super) fn held_now(&mut self, services: &mut Services, i: usize) {
        let m = self.manifest_of(i);
        self.give_quiet(services, &m);
        let have = services.perms.borrow().granted_for(&m);
        let elsewhere = self.asked_elsewhere(&self.rows[i], &m);
        match start_grants(&m, false, &have) {
            Ok(_) if self.rows[i].hot => {
                self.rows[i].kept_out = Some(KeptOut::Follows);
                self.rows[i].set(State::NotLoaded, "");
            }
            Ok(_) if !elsewhere => {
                log(&format!("mods: {}: allowed: nothing of it joins this run", self.rows[i].id));
                self.rows[i].set(State::NotLoaded, NEXT_START);
            }
            Err(no @ NoStart::Waits(_)) if !elsewhere => {
                self.refuse(services, i, no);
                let missing: Vec<ManifestPermission> = m.permissions.iter().filter(|p| !have.has(p)).cloned().collect();
                services.perms.get_mut().prompt_start(&m, missing, self.rows[i].had_granted);
            }
            Err(no @ NoStart::SystemOnly(_)) => self.refuse(services, i, no),
            _ => self.rows[i].set(State::Waits, ELSEWHERE),
        }
    }

    /// Whether a yes to the row's mod cannot be given here: a confined game writes no trust file, so its yes to one of
    /// the unsafe tier ends with the run, and a mod that only a start loads would only be asked for again.
    pub(super) fn asked_elsewhere(&self, r: &super::Row, m: &ModManifest) -> bool {
        !r.system
            && m.runtime.is_some()
            && (self.cfg.sandboxed)()
            && lacks_unsafe(m, r.listed_granted.as_deref())
            && self.only_at_a_start(r)
    }

    /// Why the next start would leave out the row's mod, which is on and not in this run: it, or a mod it needs, still
    /// waits for the player (`None`: nothing it needs does).
    pub(super) fn left_out_again(&self, r: &super::Row) -> Option<String> {
        if !r.enabled || r.live || r.kept_out.is_some() || r.active() {
            return None;
        }
        // (one given in the launcher since is in the trust file: read again at each switch)
        let elsewhere = |r: &super::Row| {
            self.row_manifest(r)
                .is_some_and(|m| self.asked_elsewhere(r, &m) && lacks_unsafe(&m, self.saved_unsafe(&r.id).as_deref()))
        };
        if elsewhere(r) {
            return Some(ELSEWHERE.to_owned());
        }
        for o in self.needed(r).into_iter().map(|i| &self.rows[i]).filter(|o| o.enabled) {
            match (&o.kept_out, o.state) {
                (Some(KeptOut::Grants), State::Cannot) => {
                    return Some(off_why(OffReason::DependencyFailed, Some(&o.id)));
                }
                (Some(KeptOut::Grants), State::Waits) => return Some(needs_answer(&o.id)),
                _ if elsewhere(o) => return Some(needs_answer(&o.id)),
                _ => {}
            }
        }
        None
    }

    /// The rows of the mods the row's needs, itself or through them, each once.
    fn needed(&self, r: &super::Row) -> Vec<usize> {
        let mut all: Vec<usize> = Vec::new();
        let mut look: Vec<_> = self.row_manifest(r).into_iter().collect();
        while let Some(m) = look.pop() {
            for d in m.dependencies.iter().filter(|d| d.kind.needs()) {
                if let Some(i) = self.row(&d.id).filter(|i| !all.contains(i)) {
                    all.push(i);
                    look.extend(self.row_manifest(&self.rows[i]));
                }
            }
        }
        all
    }

    /// Row `i` switched, by the Mods tab or the launcher. One kept out: off, its question goes; on, it is as at the
    /// start. While any is, the switches' pass looks again at what the switch lets in, and what each held one says.
    pub(super) fn held_switched(&mut self, services: &mut Services, i: usize) {
        let on = self.rows[i].enabled;
        // (a confined game writes no trust file: what the launcher granted while it ran is only there)
        if on && (self.cfg.sandboxed)() {
            self.reread_trust();
        }
        match self.rows[i].kept_out {
            Some(_) if !on => {
                services.perms.get_mut().withdraw(&self.rows[i].id);
                self.rows[i].set(State::Off, "");
            }
            Some(KeptOut::Grants) => self.held_now(services, i),
            Some(KeptOut::Follows) => self.rows[i].set(State::NotLoaded, ""),
            None => {}
        }
        self.look_again();
    }

    /// The switches' pass next: a switch, a mod that came or one that went may let a mod in, or change what one says.
    pub(super) fn look_again(&mut self) {
        self.switch_dirty |= self.held_one();
    }

    /// Each held mod with nothing of its own to wait for says what the mods it needs wait for now.
    pub(super) fn needs_follow(&mut self) {
        for i in 0..self.rows.len() {
            let r = &self.rows[i];
            if r.kept_out.is_none() || !r.enabled || r.state != State::NotLoaded {
                continue;
            }
            let why = match self.comes(r) {
                Comes::Now => continue,
                Comes::Later if r.kept_out == Some(KeptOut::Grants) => NEXT_START.to_owned(),
                Comes::Later => LATER.to_owned(),
                Comes::After(id) => needs_answer(&id),
                Comes::Not(why) => why,
            };
            if why != r.why {
                self.rows[i].set(State::NotLoaded, why);
            }
        }
    }

    /// When the held row's mod, its own question answered, loads.
    fn comes(&self, r: &super::Row) -> Comes {
        if let Some(off) = self.next.as_ref().and_then(|(_, next)| next.off_of(&r.id)) {
            return Comes::Not(off_why(off.reason, off.other.as_deref()));
        }
        let mut now = r.hot;
        // (each is on)
        for i in self.needed(r) {
            let o = &self.rows[i];
            match (&o.kept_out, o.state) {
                (None, state) => now &= o.active() && state != State::Held,
                (_, State::NotLoaded) => now &= o.hot,
                (_, State::Cannot) => return Comes::Not(off_why(OffReason::DependencyFailed, Some(&o.id))),
                _ => return Comes::After(o.id.clone()),
            }
        }
        if now { Comes::Now } else { Comes::Later }
    }

    /// Why the held row's mod does not join the running game for one it needs (`None`: they all do).
    pub(super) fn needs_one(&self, r: &super::Row) -> Option<String> {
        r.kept_out.as_ref()?;
        match self.comes(r) {
            Comes::Now => None,
            Comes::Later => Some(LATER.to_owned()),
            Comes::After(id) => Some(needs_answer(&id)),
            Comes::Not(why) => Some(why),
        }
    }

    /// Whether a row turned on may join the running game: any not kept out, and of those only one that waits for
    /// nothing of its own, when it is one a run takes in.
    pub(super) fn joins(&self, r: &super::Row) -> bool {
        match &r.kept_out {
            None => true,
            Some(KeptOut::Grants) => false,
            Some(KeptOut::Follows) => r.hot,
        }
    }

    /// Whether the kept out row has nothing left to wait for but the next start: the restart is offered.
    pub(super) fn loads_later(&self, r: &super::Row) -> bool {
        r.kept_out.is_some() && r.enabled && r.state == State::NotLoaded && matches!(self.comes(r), Comes::Later)
    }

    /// Whether the row waits for the player's answer, itself or through a mod it needs.
    pub(super) fn waits_for_player(&self, r: &super::Row) -> bool {
        r.kept_out == Some(KeptOut::Grants) && r.state == State::Waits
            || r.kept_out.is_some() && matches!(self.comes(r), Comes::After(_))
    }

    /// Whether the kept out row's mod plays in a save folder of its own, which a run without it does not.
    pub(super) fn own_saves_kept(&self, r: &super::Row) -> bool {
        r.kept_out.is_some() && r.enabled && self.row_manifest(r).is_some_and(|m| ProfileMod::of(&m).own_profile())
    }

    /// Whether only a start loads the row's mod, which is not in this run, for itself or for a mod it needs: one kept
    /// out that no run takes in, or one off at the start whose switch waits for the next.
    pub(super) fn only_at_a_start(&self, r: &super::Row) -> bool {
        let alone = |r: &super::Row| match &r.kept_out {
            Some(_) => !r.hot,
            None => !r.live && !r.active(),
        };
        alone(r) || self.needed(r).into_iter().any(|i| alone(&self.rows[i]))
    }
}

/// Whether the mod requires a permission of the unsafe tier that `granted` (JSON text) does not list.
fn lacks_unsafe(m: &ModManifest, granted: Option<&str>) -> bool {
    let has = trust::names(granted.unwrap_or_default());
    m.permissions.iter().map(ToString::to_string).any(|p| trust::is_unsafe(&p) && !has.contains(&p))
}

/// What a mod says that needs the mod `id`, which waits for the player.
pub(super) fn needs_answer(id: &str) -> String {
    format!("it needs {id}, which waits for your permission")
}

/// When a held mod loads, as [`Loader::comes`] finds it.
enum Comes {
    /// In this run.
    Now,
    /// At the next start.
    Later,
    /// Once the mod of this id, one it needs, is allowed.
    After(String),
    /// Not as the mods are on now, and why.
    Not(String),
}
