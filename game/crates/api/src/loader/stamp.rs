//! The mods as a build would take them now, as the game sees them (`mods-stamp`: the builder makes the same stamp from
//! its own read of the mods folder, writes it into the build record and compares it before it starts the game; the
//! tests hold the two the same).
//!
//! The facts are the scan's: each manifest mod's code files and hash ([`Loader::code_status`]'s), the trust file's
//! acceptances, `profile.json`'s order and switches, and the build's switch table (`exefs_switch.txt`). `mods-stamp` makes
//! the list from them as the builder's `game_files::code_mods::stamp` does from its own. A mod of the emulators' layout
//! with code counts as a manifest mod does (its code under the player's acceptance).

use mods_stamp::{Choices, Found, Stamp};

use super::{Loader, RowKind, code_hash, switch};

impl Loader {
    /// The stamp of the mods now, after [`Loader::scan`]: what the builder would write into the record if it built the
    /// game now, for mods none of whose settings chooses its patches.
    #[must_use]
    pub fn mods_stamp(&self) -> Stamp {
        self.mods_stamp_with(&|_, _| None)
    }

    /// [`Loader::mods_stamp`] with the settings' values now (`value`: a mod's setting, as JSON text), which say the
    /// option of each mod that has an `[exefs.choice]`.
    #[must_use]
    pub fn mods_stamp_with(&self, value: &dyn Fn(&crate::manifest::ModManifest, &str) -> Option<String>) -> Stamp {
        let found: Vec<Found> = (0..self.rows.len()).filter_map(|i| self.stamp_found(i, value)).collect();
        let list: Vec<(String, bool)> = self.list.mods.iter().map(|m| (m.id.clone(), m.enabled)).collect();
        let table = self
            .cfg
            .disk
            .read(&self.cfg.game_dir.join(switch::FILE), switch::FILE_MAX)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let switches = mods_stamp::switch_mods(&table);
        mods_stamp::stamp(&found, Choices { list: &list, switches: &switches, broken: self.list_bad })
    }

    /// Row `i` as the stamp takes it: a manifest mod (not a system mod), or a mod of the emulators' layout with code.
    fn stamp_found(
        &self,
        i: usize,
        value: &dyn Fn(&crate::manifest::ModManifest, &str) -> Option<String>,
    ) -> Option<Found> {
        let r = &self.rows[i];
        let plain = !r.is_manifest() && r.code_hash.is_some();
        if r.system || !(plain || matches!(r.kind, RowKind::Manifest { .. })) {
            return None;
        }
        let files = self.code_files(i);
        let accepted = self.trusted(&r.id).and_then(|e| e.string("accepted")).flatten();
        let names: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
        let in_pack = self.profile_is_pack();
        Some(Found {
            scope: mods_stamp::scope(in_pack, r.inline_of.as_deref()),
            id: r.id.clone(),
            manifest: true,
            code_hash: (!files.is_empty()).then(|| code_hash(&files)),
            accepted,
            observe_only: self.observe_only(i, &names),
            option: self.manifest(&r.id).and_then(|m| {
                m.exefs_choice.as_ref()?;
                Some(m.exefs_option(|key| value(&m, key)).unwrap_or_default().to_owned())
            }),
            files: names,
            // (`Choices::story_switch`, the builder's: a campaign's own copy has the switch of its own entry)
            switch: if self.unplayed(r) {
                Some(false)
            } else {
                let own = || self.on_with_story(r) || Self::entry_of(&self.list, r).is_none_or(|e| e.enabled);
                r.inline_of.is_some().then(own)
            },
        })
    }
}
