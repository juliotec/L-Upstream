//! Each mod publishes its choice of tools. The game resolves the shot.

use crate::bindings::{GrappleBouncesRule, RulesGrappleBouncesApi};
use crate::call::CallCx;
use crate::error::{ApiError, ApiResult};
use crate::value::Handle;

use super::Services;

impl RulesGrappleBouncesApi for Services {
    fn add(&self, cx: &mut CallCx<'_>, rule: &GrappleBouncesRule) -> ApiResult<Handle> {
        if !self.feature_by_name("rules.grappleBounces.add") {
            return Err(ApiError::not_available("rules.grappleBounces.add"));
        }
        let tools = game_core::grapple::Tools::selected(rule.hookshot.unwrap_or(false), rule.longshot.unwrap_or(false))
            .ok_or_else(|| ApiError::argument("select at least one grapple tool (hookshot or longshot)"))?;
        self.add_grapple_rule(cx, tools)
    }
}
