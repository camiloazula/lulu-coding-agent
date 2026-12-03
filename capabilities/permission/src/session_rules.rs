//! The session's allow-rules: calls the user allowed for the rest of the
//! session (`Allow cargo test for this session`). They live in the session's
//! `SessionState`, so a session boundary drops them and another session never
//! sees them, and they are never saved.

use std::collections::HashSet;
use std::sync::{PoisonError, RwLock};

use capabilities_core::{CapabilityContext, SessionRule};
use model::RiskFinding;
use serde_json::Value;

const STATE_OWNER: &str = "permission";
const RULES_KEY: &str = "session_rules";

type Rules = RwLock<HashSet<SessionRule>>;

/// Whether one of the session's rules covers `tool_name(args)`, which the
/// gate found `risks` in (none for a call it found nothing in): a risky call
/// is covered only by the rule `SessionRule::for_asked` gives it, or for a
/// file call beyond the workspace by a rule kept for a folder above it
/// (`SessionRule::covers`). A rule is bound to what the tool belongs to
/// (`CapabilityContext::call_owner`): the tool name an MCP server gives its
/// tool can pass to another server, or to another tool of the same server,
/// when they change, and an allow for the first never covers the second.
pub(crate) fn allows(
    ctx: &CapabilityContext,
    tool_name: &str,
    args: &Value,
    risks: &[RiskFinding],
) -> bool {
    let Some(rule) = SessionRule::for_asked(tool_name, args, risks) else {
        return false;
    };
    let rule = rule.owned_by(ctx.call_owner.as_deref());
    ctx.session_state
        .get::<Rules>(STATE_OWNER, RULES_KEY)
        .is_some_and(|rules| {
            rules
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|kept| kept.covers(&rule))
        })
}

/// Keep the rule that covers `tool_name(args)`, asked about with `risks`, for
/// the rest of the session. A call no rule can cover (a free argument, a
/// compound command, a risky line) is allowed once only.
pub(crate) fn keep(ctx: &CapabilityContext, tool_name: &str, args: &Value, risks: &[RiskFinding]) {
    if let Some(rule) = SessionRule::for_asked(tool_name, args, risks) {
        let rule = rule.owned_by(ctx.call_owner.as_deref());
        ctx.session_state
            .get_or_insert_with(STATE_OWNER, RULES_KEY, Rules::default)
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(rule);
    }
}
