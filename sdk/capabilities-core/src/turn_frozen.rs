//! Text a capability fixes for the rest of a turn.
//!
//! A local engine reuses the evaluated start of the last request, and a system
//! prompt that changes drops all of it. A capability whose system text can
//! change while a turn runs (the skills index, when a skill is discovered)
//! freezes it at the turn's first request instead: the text the model sees
//! then moves between turns, never inside one. The capability thaws it in
//! [`crate::Capability::after_turn`], which runs on every way a turn ends.

use std::sync::{Arc, Mutex};

use crate::CapabilityContext;
use crate::RecoverPoisonedLock;

/// The text frozen for the turn in progress, in a session's state.
#[derive(Default)]
pub struct TurnFrozen {
    /// The run the text was frozen in, and the text: a text frozen in another
    /// run is stale (a thaw that never came), whatever turn it was.
    text: Mutex<Option<(Arc<str>, String)>>,
}

impl TurnFrozen {
    /// The text `owner` froze for `name` this turn, or what `make` builds,
    /// frozen for the requests that follow. A preview of the next request
    /// (`ctx.run.dry_run`) neither reads nor sets it: it shows the live text.
    pub fn text(
        ctx: &CapabilityContext,
        owner: &'static str,
        name: &'static str,
        make: impl FnOnce() -> String,
    ) -> String {
        if ctx.run.dry_run {
            return make();
        }
        let frozen = ctx
            .session
            .state
            .get_or_insert_with(owner, name, TurnFrozen::default);
        let mut text = frozen.text.lock().recover_poisoned();
        if let Some((run, text)) = text.as_ref() {
            if *run == ctx.run.id {
                return text.clone();
            }
        }
        let made = make();
        *text = Some((ctx.run.id.clone(), made.clone()));
        made
    }

    /// The text `owner` froze for `name` in this run, if it has: for a caller
    /// whose text takes an `await` to build, which [`Self::text`] cannot wait
    /// for. It builds the text only when this is `None`, then freezes it with
    /// [`Self::text`]. A preview (`ctx.run.dry_run`) has none.
    #[must_use]
    pub fn frozen(
        ctx: &CapabilityContext,
        owner: &'static str,
        name: &'static str,
    ) -> Option<String> {
        if ctx.run.dry_run {
            return None;
        }
        let frozen = ctx.session.state.get::<TurnFrozen>(owner, name)?;
        let text = frozen.text.lock().recover_poisoned();
        text.as_ref()
            .filter(|(run, _)| *run == ctx.run.id)
            .map(|(_, text)| text.clone())
    }

    /// The turn is over: the next request builds the text afresh.
    pub fn thaw(ctx: &CapabilityContext, owner: &'static str, name: &'static str) {
        if let Some(frozen) = ctx.session.state.get::<TurnFrozen>(owner, name) {
            *frozen.text.lock().recover_poisoned() = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(ctx: &CapabilityContext, make: &str) -> String {
        TurnFrozen::text(ctx, "owner", "note", || make.to_string())
    }

    #[test]
    fn the_first_request_of_a_turn_fixes_the_text_until_it_is_thawed() {
        let ctx = CapabilityContext::detached();
        assert_eq!(text(&ctx, "first"), "first");
        assert_eq!(text(&ctx, "changed"), "first");
        TurnFrozen::thaw(&ctx, "owner", "note");
        assert_eq!(text(&ctx, "changed"), "changed");
    }

    #[test]
    fn the_frozen_text_is_there_to_read_once_set_and_not_after_a_thaw() {
        let ctx = CapabilityContext::detached();
        assert_eq!(TurnFrozen::frozen(&ctx, "owner", "note"), None);
        text(&ctx, "first");
        assert_eq!(
            TurnFrozen::frozen(&ctx, "owner", "note").as_deref(),
            Some("first")
        );
        TurnFrozen::thaw(&ctx, "owner", "note");
        assert_eq!(TurnFrozen::frozen(&ctx, "owner", "note"), None);
    }

    #[test]
    fn a_preview_neither_reads_nor_sets_the_frozen_text() {
        let mut ctx = CapabilityContext::detached();
        ctx.run.dry_run = true;
        assert_eq!(text(&ctx, "preview"), "preview");
        assert_eq!(text(&ctx, "again"), "again");
        ctx.run.dry_run = false;
        assert_eq!(text(&ctx, "live"), "live");
        ctx.run.dry_run = true;
        assert_eq!(text(&ctx, "preview"), "preview", "not the turn's text");
        ctx.run.dry_run = false;
        assert_eq!(text(&ctx, "later"), "live");
    }

    #[test]
    fn a_text_frozen_in_another_run_is_stale_even_if_never_thawed() {
        let mut ctx = CapabilityContext::detached();
        ctx.run.id = Arc::from("run-1");
        assert_eq!(text(&ctx, "first"), "first");
        assert_eq!(text(&ctx, "changed"), "first");
        ctx.run.id = Arc::from("run-2");
        assert_eq!(text(&ctx, "second"), "second");
    }

    #[test]
    fn the_names_are_kept_apart() {
        let ctx = CapabilityContext::detached();
        assert_eq!(TurnFrozen::text(&ctx, "a", "x", || "one".into()), "one");
        assert_eq!(TurnFrozen::text(&ctx, "a", "y", || "two".into()), "two");
        assert_eq!(TurnFrozen::text(&ctx, "b", "x", || "three".into()), "three");
        TurnFrozen::thaw(&ctx, "a", "x");
        assert_eq!(TurnFrozen::text(&ctx, "a", "y", || "new".into()), "two");
    }
}
