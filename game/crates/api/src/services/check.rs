//! `longshot/check`: a check module's calls (the manifest's `check`). The builder's campaign check
//! (`mod check <campaign>`, a campaign's `mod test`) begins a run with the mods the campaign brings
//! ([`Services::check_begin`]), runs each mod's check module in the content module's context, and takes what each
//! named ([`Services::check_named`]); outside a run (a content module at the game's start, a mod in play) both calls
//! are a ContextError. Nothing of this runs in play.

use std::collections::{BTreeMap, BTreeSet};

use crate::bindings::CheckApi;
use crate::call::{CallCx, ModId};
use crate::error::{ApiError, ApiResult};
use crate::value::Json;

use super::Services;

/// The flags a run may name, all mods together.
pub const NAMED_MAX: usize = 4096;
/// A flag's id at most, in bytes.
pub const ID_BYTES: usize = 64;

/// A campaign check's run: the mods the campaign brings, and the flags each mod named.
#[derive(Default)]
pub(crate) struct CheckRun {
    brought: BTreeSet<String>,
    named: BTreeMap<ModId, BTreeSet<String>>,
}

impl CheckRun {
    fn count(&self) -> usize {
        self.named.values().map(BTreeSet::len).sum()
    }
}

/// Outside a run: what the calls answer.
fn outside() -> ApiError {
    ApiError::context(
        "longshot/check is a check module's (the manifest's `check`, run by the campaign check), not play's",
    )
}

/// A flag's id as the manifest's `saveFlags` take it: 1 to [`ID_BYTES`] of letters, digits, `.`, `_` and `-`.
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= ID_BYTES && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

impl Services {
    /// A campaign check's run begins: `brought` are the ids of the mods the campaign brings.
    pub fn check_begin(&self, brought: impl IntoIterator<Item = String>) {
        *self.check.borrow_mut() = Some(CheckRun { brought: brought.into_iter().collect(), named: BTreeMap::new() });
    }

    /// The flags `id`'s check module named in this run (sorted, none when it named none or no run is on).
    #[must_use]
    pub fn check_named(&self, id: &ModId) -> Vec<String> {
        self.check
            .borrow()
            .as_ref()
            .and_then(|r| r.named.get(id))
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// The run is over: the calls are a ContextError again.
    pub fn check_end(&self) {
        *self.check.borrow_mut() = None;
    }
}

impl CheckApi for Services {
    fn brought(&self, _cx: &mut CallCx<'_>, id: &str) -> ApiResult<bool> {
        self.check.borrow().as_ref().map(|r| r.brought.contains(id)).ok_or_else(outside)
    }

    fn named(&self, cx: &mut CallCx<'_>, ids: &Json) -> ApiResult<()> {
        let mut run = self.check.borrow_mut();
        let run = run.as_mut().ok_or_else(outside)?;
        let v = ids.to_value()?;
        let Some(list) = v.as_array() else {
            return Err(ApiError::argument("check.named takes a list of the flags' ids (texts)"));
        };
        let mut add = Vec::with_capacity(list.len());
        for x in list {
            let Some(id) = x.as_str() else {
                return Err(ApiError::argument(format!("check.named: {x} is not a flag's id (a text)")));
            };
            let id = id.strip_prefix(':').unwrap_or(id);
            if !id_ok(id) {
                return Err(ApiError::argument(format!(
                    "check.named: \"{id}\" is not a flag's id (1 to {ID_BYTES} letters, digits, . _ -)"
                )));
            }
            add.push(id.to_owned());
        }
        if run.count() + add.len() > NAMED_MAX {
            return Err(ApiError::limit(format!("a campaign check takes at most {NAMED_MAX} flags named")));
        }
        run.named.entry(cx.mod_id.clone()).or_default().extend(add);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::id_ok;

    #[test]
    fn a_flag_id_is_as_the_save_flags_take_it() {
        for ok in ["AltarKindled", "won.arena-1", "a", "Q_step2", "1st"] {
            assert!(id_ok(ok), "{ok}");
        }
        for bad in ["", "a b", "a:b", &"x".repeat(65)] {
            assert!(!id_ok(bad), "{bad}");
        }
    }
}
