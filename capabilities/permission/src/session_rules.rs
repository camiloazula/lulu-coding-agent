//! The session's allow-rules: calls the user allowed for the rest of the
//! session (`Allow cargo test for this session`). They live in the session's
//! `SessionState`, so a session boundary drops them and another session never
//! sees them, and they are never saved.

use std::collections::HashSet;
use std::sync::{PoisonError, RwLock};

use capabilities_core::{CapabilityContext, SessionRule};
use serde_json::Value;

const STATE_OWNER: &str = "permission";
const RULES_KEY: &str = "session_rules";

type Rules = RwLock<HashSet<SessionRule>>;

/// Whether one of the session's rules covers `tool_name(args)`.
pub(crate) fn allows(ctx: &CapabilityContext, tool_name: &str, args: &Value) -> bool {
    let Some(rule) = SessionRule::for_call(tool_name, args) else {
        return false;
    };
    ctx.session_state
        .get::<Rules>(STATE_OWNER, RULES_KEY)
        .is_some_and(|rules| {
            rules
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&rule)
        })
}

/// Keep the rule that covers `tool_name(args)` for the rest of the session.
/// A call no rule can cover (a free argument, a compound command) is allowed
/// once only.
pub(crate) fn keep(ctx: &CapabilityContext, tool_name: &str, args: &Value) {
    if let Some(rule) = SessionRule::for_call(tool_name, args) {
        ctx.session_state
            .get_or_insert_with(STATE_OWNER, RULES_KEY, Rules::default)
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(rule);
    }
}
