//! Validate each owner's request before adding it to the live rule journal.

use crate::bindings::{GrappleExtremeReachRule, GrappleReachRule, RulesGrappleReachApi};
use crate::call::CallCx;
use crate::error::{ApiError, ApiResult};
use crate::value::Handle;

use super::Services;

mod parts;

impl RulesGrappleReachApi for Services {
    fn add(&self, cx: &mut CallCx<'_>, rule: &GrappleReachRule) -> ApiResult<Handle> {
        if !self.feature_by_name("rules.grappleReach.add") {
            return Err(ApiError::not_available("rules.grappleReach.add"));
        }
        let reach = game_core::grapple::reach::Reach::selected(rule.hookshot, rule.longshot)
            .ok_or_else(|| ApiError::argument("give hookshot or longshot a whole range percentage from 100 to 300"))?;
        let main = cx.main()?;
        let handle = self.add_reach_rule(cx, reach)?;
        if !host_sys::FAKE {
            game_core::grapple::reach::prepare_launcher(main, reach, parts::catalog);
        }
        Ok(handle)
    }

    fn add_extreme(&self, cx: &mut CallCx<'_>, rule: &GrappleExtremeReachRule) -> ApiResult<Handle> {
        if !self.feature_by_name("rules.grappleReach.addExtreme") {
            return Err(ApiError::not_available("rules.grappleReach.addExtreme"));
        }
        let hookshot = rule.hookshot.unwrap_or(false);
        let longshot = rule.longshot.unwrap_or(false);
        let reach = game_core::grapple::reach::Reach::extreme(hookshot, longshot)
            .ok_or_else(|| ApiError::argument("select hookshot or longshot for extended reach"))?;
        let main = cx.main()?;
        let handle = self.add_reach_rule(cx, reach)?;
        if !host_sys::FAKE {
            game_core::grapple::reach::prepare_launcher(main, reach, parts::catalog);
        }
        Ok(handle)
    }
}
