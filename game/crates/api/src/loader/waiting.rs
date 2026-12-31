//! Mods held whole for the player's permission: a player's script mod that requires one the player has not granted has
//! no part of it in the run (its files, patches, textures, themes, languages, content module, code patches' switches
//! and save profile, as its script), and neither has a mod that needs it. [`Loader::keep_out`] takes them out as the
//! mods are resolved, before anything of them is read; [`Loader::held_now`] says what one waits for, asks, and after
//! Allow has it join the running game when it can ([`Row::hot`]), else load at the next start, which is offered.
//!
//! A campaign is all on or all off (docs/modding/campaigns.md): while it, one of its inline mods or a mod it needs waits,
//! all of the story does ([`Loader::of_held_story`]). It joins no running game: it loads at the next start.
//!
//! The check before every script's start ([`Loader::can_start`]) and content module's run stays: this one only comes
//! before it.

use super::resolve::{Off, OffReason, Resolution};
use super::{CampaignWaits, KeptOut, Loader, NoStart, State, log, off_why, start_grants, trust, warn};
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

/// What an inline mod needs that no yes can give it here: its campaign carries it, so the launcher has no entry of it to
/// allow ([`Loader::never_allowed`]).
const NOT_INLINE: &str = "an unsafe permission, which this game cannot keep with its sandbox on, and which the launcher \
    cannot allow for a mod inside a campaign";

/// What a held mod with its own saves says beside: whose saves this run plays.
pub(super) const OWN_SAVES: &str = "This run uses your own saves; the mod's saves are kept as they are.";

impl Loader {
    /// The mods of the resolved start (`idx`, `out`: [`Loader::resolve_with`]'s of the rows `list`) that lack a grant
    /// marked as kept out, and what is left of it without them: the mods that needed one marked too, and one that a
    /// marked mod keeps out still out, so the answers bring what the next start would. With nothing to ask for, `out`
    /// as it came. `playing`: the campaign played, held with all its inline mods or not at all.
    pub(super) fn keep_out(
        &mut self,
        list: &[usize],
        idx: Vec<usize>,
        out: Resolution,
        playing: Option<&str>,
    ) -> (Vec<usize>, Resolution) {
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
        let (mut idx, mut left) = self.resolve_left(list, &out, &[], playing);
        if let Some(c) = playing
            && let Some(gone) = self.story_waits(c, &out, &left)
        {
            (idx, left) = self.resolve_left(list, &out, &gone, playing);
            left.off.extend(gone);
            self.story_held = Some(c.to_owned());
        }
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

    /// The start's list (`list`, resolved as `out`) resolved again without the kept out mods and those of `gone`.
    fn resolve_left(
        &self,
        list: &[usize],
        out: &Resolution,
        gone: &[Off],
        playing: Option<&str>,
    ) -> (Vec<usize>, Resolution) {
        let stays =
            |r: &super::Row| r.kept_out.is_none() && out.off_of(&r.id).is_none() && !gone.iter().any(|o| o.id == r.id);
        let on: Vec<usize> = list.iter().copied().filter(|&i| stays(&self.rows[i])).collect();
        self.resolve_with(&self.entries_for(&on, playing), false, playing)
    }

    /// What goes with the campaign `c` when it can't load for a mod kept out (`left`: the mods resolved without those),
    /// or one of its inline mods is: the campaign and its inline mods that were to load (`out`), each with what it waits
    /// for. `None`: nothing of the story waits.
    fn story_waits(&self, c: &str, out: &Resolution, left: &Resolution) -> Option<Vec<Off>> {
        let by = |id: &str, other: &str| Off {
            id: id.to_owned(),
            reason: OffReason::DependencyFailed,
            other: Some(other.to_owned()),
        };
        let inline = |r: &&super::Row| r.inline_of.as_deref() == Some(c);
        let own = self.rows[self.row(c)?].kept_out.is_some();
        let root = left.off_of(c).cloned().or_else(|| {
            let waits = self.rows.iter().filter(inline).find(|r| r.kept_out.is_some())?;
            Some(by(c, &waits.id))
        });
        if !own && root.is_none() {
            return None;
        }
        let with = self.rows.iter().filter(inline).filter(|r| r.kept_out.is_none() && out.off_of(&r.id).is_none());
        Some(with.map(|r| by(&r.id, c)).chain(root.filter(|_| !own)).collect())
    }

    /// The campaign played, or the one the start holds for a permission.
    pub(super) fn story(&self) -> Option<&str> {
        self.campaign.as_deref().or(self.story_held.as_deref())
    }

    /// Whether the row is the campaign the start holds for a permission, or one of its inline mods.
    pub(super) fn of_held_story(&self, r: &super::Row) -> bool {
        self.story_held.as_ref().is_some_and(|c| r.id == *c || r.inline_of.as_ref() == Some(c))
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
            _ => {
                let why = elsewhere_why(&self.rows[i]);
                self.rows[i].set(State::Waits, why);
            }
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
            return Some(elsewhere_why(r));
        }
        for o in self.needed(r).into_iter().map(|i| &self.rows[i]).filter(|o| o.enabled) {
            match (&o.kept_out, o.state) {
                (Some(KeptOut::Grants), State::Cannot) => {
                    return Some(off_why(OffReason::DependencyFailed, Some(&o.id)));
                }
                (Some(KeptOut::Grants), State::Waits) => return Some(self.needs_answer(&o.id)),
                _ if elsewhere(o) => return Some(self.needs_answer(&o.id)),
                _ => {}
            }
        }
        None
    }

    /// The rows of the mods the row's needs, itself or through them, each once: a held campaign and its inline mods
    /// need each other.
    fn needed(&self, r: &super::Row) -> Vec<usize> {
        let mut all: Vec<usize> = Vec::new();
        let mut look = vec![r];
        while let Some(at) = look.pop() {
            let m = self.row_manifest(at);
            let named = m.iter().flat_map(|m| &m.dependencies).filter(|d| d.kind.needs());
            let story = self.of_held_story(at);
            let with = |i: &usize| story && self.rows[*i].enabled && self.of_held_story(&self.rows[*i]);
            for i in named.filter_map(|d| self.row(&d.id)).chain((0..self.rows.len()).filter(with)) {
                if self.rows[i].id != r.id && !all.contains(&i) {
                    all.push(i);
                    look.push(&self.rows[i]);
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
                Comes::After(id) => self.needs_answer(&id),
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
        // (an inline mod without its campaign: turned off since, or not to load at the next start)
        if let Some(c) = self.story_held.as_deref().filter(|_| self.of_held_story(r)) {
            if self.row(c).is_some_and(|i| !self.rows[i].enabled) {
                return Comes::Not(off_why(OffReason::DependencyDisabled, Some(c)));
            }
            if self.next.as_ref().is_some_and(|(_, next)| next.off_of(c).is_some()) {
                return Comes::Not(off_why(OffReason::DependencyFailed, Some(c)));
            }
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
            Comes::After(id) => Some(self.needs_answer(&id)),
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

    /// Whether the kept out row's mod plays in a save folder of its own, or in its campaign's, which a run without it
    /// does not.
    pub(super) fn own_saves_kept(&self, r: &super::Row) -> bool {
        let own = |r: &super::Row| self.row_manifest(r).is_some_and(|m| ProfileMod::of(&m).own_profile());
        r.kept_out.is_some()
            && r.enabled
            && (own(r) || self.of_held_story(r) && self.rows.iter().any(|o| self.of_held_story(o) && own(o)))
    }

    /// What a mod says that needs the mod `id`, which waits for the player.
    pub(super) fn needs_answer(&self, id: &str) -> String {
        if self.row(id).is_some_and(|i| self.never_allowed(&self.rows[i])) {
            return format!("{id} needs {NOT_INLINE}");
        }
        format!("it needs {id}, which waits for your permission")
    }

    /// Whether the row is an inline mod whose yes neither this game nor the launcher can keep.
    fn never_allowed(&self, r: &super::Row) -> bool {
        r.inline_of.is_some() && self.row_manifest(r).is_some_and(|m| self.asked_elsewhere(r, &m))
    }

    /// The campaign the start holds for an inline mod of its that waits for the player: of several, one no yes can be
    /// given to, else the first asked about.
    pub(super) fn campaign_waits(&self) -> Option<CampaignWaits> {
        let c = &self.rows[self.row(self.story_held.as_deref()?)?];
        let waits = |r: &&super::Row| {
            r.inline_of.as_ref() == Some(&c.id) && r.kept_out == Some(KeptOut::Grants) && r.state == State::Waits
        };
        let never = |r: &super::Row| self.never_allowed(r);
        let r = self.rows.iter().filter(waits).min_by_key(|r| (!never(r), r.load_order)).filter(|_| c.enabled)?;
        Some(CampaignWaits {
            campaign: self.shown_name(c),
            mod_name: self.shown_name(r),
            can_allow: !never(r),
            own_saves: self.own_saves_kept(c),
        })
    }

    /// The name of the held campaign the row is an inline mod of (empty: it is none).
    pub(super) fn held_campaign_of(&self, r: &super::Row) -> String {
        let c = self.story_held.as_deref().filter(|c| r.inline_of.as_deref() == Some(*c));
        c.and_then(|c| self.row(c)).map_or_else(String::new, |i| self.shown_name(&self.rows[i]))
    }

    /// The row's mod as the player knows it: a campaign's title, else its manifest's name, else its id.
    fn shown_name(&self, r: &super::Row) -> String {
        let Some(m) = self.row_manifest(r) else { return r.id.clone() };
        m.campaign.as_ref().map(|c| &c.title).filter(|t| !t.is_empty()).unwrap_or(&m.name).clone()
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

/// Why the held row waits when its yes is not given here ([`Loader::asked_elsewhere`]).
fn elsewhere_why(r: &super::Row) -> String {
    if r.inline_of.is_some() { format!("it needs {NOT_INLINE}") } else { ELSEWHERE.to_owned() }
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
