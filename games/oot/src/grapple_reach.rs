//! Validate each owner's request before adding it to the live rule journal.

use api::bindings::{GrappleExtremeReachRule, GrappleReachRule, RulesGrappleReachApi};
use api::call::CallCx;
use api::error::{ApiError, ApiResult};
use api::services::Services;
use api::value::Handle;

use super::rules::Rules;

mod parts;

/// [`super::GameCode::longshot_chain`].
pub(super) fn chain() -> *const u64 {
    static LINKS_ONLY: [u64; 12] = [0; 12];
    match game_core::pose::grapple_chain() {
        0 => return core::ptr::null(),
        1 => return LINKS_ONLY.as_ptr(),
        _ => {}
    }
    game_core::grapple::reach::launcher_parts().map_or(LINKS_ONLY.as_ptr(), <[u64]>::as_ptr)
}

impl RulesGrappleReachApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &GrappleReachRule) -> ApiResult<Handle> {
        if !services.feature_by_name("rules.grappleReach.add") {
            return Err(ApiError::not_available("rules.grappleReach.add"));
        }
        let reach = game_core::grapple::reach::Reach::selected(rule.hookshot, rule.longshot)
            .ok_or_else(|| ApiError::argument("give hookshot or longshot a whole range percentage from 100 to 300"))?;
        let main = cx.main()?;
        let handle = self.add_reach_rule(services, cx, reach)?;
        if !host_sys::FAKE {
            game_core::grapple::reach::prepare_launcher(main, reach, parts::catalog);
        }
        Ok(handle)
    }

    fn add_extreme(
        &self,
        services: &Services,
        cx: &mut CallCx<'_>,
        rule: &GrappleExtremeReachRule,
    ) -> ApiResult<Handle> {
        if !services.feature_by_name("rules.grappleReach.addExtreme") {
            return Err(ApiError::not_available("rules.grappleReach.addExtreme"));
        }
        let hookshot = rule.hookshot.unwrap_or(false);
        let longshot = rule.longshot.unwrap_or(false);
        let reach = game_core::grapple::reach::Reach::extreme(hookshot, longshot)
            .ok_or_else(|| ApiError::argument("select hookshot or longshot for extended reach"))?;
        let main = cx.main()?;
        let handle = self.add_reach_rule(services, cx, reach)?;
        if !host_sys::FAKE {
            game_core::grapple::reach::prepare_launcher(main, reach, parts::catalog);
        }
        Ok(handle)
    }
}
