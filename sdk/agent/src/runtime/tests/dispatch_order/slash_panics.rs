//! Dispatch tests of a slash handler or listing that panics.

use super::*;
use capabilities_core::{Hooks, SlashCommands};

/// Owns the static verb `x`, and panics in whichever slash hook `panics_in`
/// names: `"handle"`, `"static"`, or `"dynamic"`.
struct PanickingSlashCap {
    tag: &'static str,
    panics_in: &'static str,
}

#[async_trait::async_trait]
impl Capability for PanickingSlashCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            slash: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl SlashCommands for PanickingSlashCap {
    fn slash_commands(&self) -> &[SlashCmd] {
        assert_ne!(self.panics_in, "static", "slash_commands panic");
        X_COMMANDS
    }
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        assert_ne!(self.panics_in, "dynamic", "dynamic_slash_commands panic");
        vec![SlashCommandSpec::new("dyn", self.tag)]
    }
    async fn handle_slash(&self, verb: &str, _arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        assert_ne!(self.panics_in, "handle", "handle_slash panic");
        SlashOutcome::SysMsg(format!("{}:{verb}", self.tag))
    }
}

#[tokio::test]
async fn a_panicking_slash_handler_is_reported_as_a_failure() {
    let set = CapabilitySet::from(vec![Arc::new(PanickingSlashCap {
        tag: "boom",
        panics_in: "handle",
    }) as Arc<dyn Capability>]);
    assert_eq!(
        set.handle_slash("ex", "", &CapabilityContext::detached())
            .await
            .unwrap_err(),
        "Capability 'boom' failed handling /x"
    );
}

#[tokio::test]
async fn a_panicking_slash_listing_drops_only_that_capabilitys_commands() {
    for panics_in in ["static", "dynamic"] {
        let set = CapabilitySet::from(vec![
            Arc::new(PanickingSlashCap {
                tag: "boom",
                panics_in,
            }) as Arc<dyn Capability>,
            Arc::new(PanickingSlashCap {
                tag: "fine",
                panics_in: "",
            }),
        ]);
        let listed: Vec<_> = set
            .slash_commands(&CapabilityContext::detached())
            .into_iter()
            .map(|spec| format!("{}:{}", spec.name, spec.description))
            .collect();
        // Each capability lists `x` statically and `dyn` dynamically.
        let (expected, x_owner, dyn_owner) = if panics_in == "static" {
            (vec!["x:static x", "dyn:boom", "dyn:fine"], "fine", "boom")
        } else {
            (vec!["x:static x", "x:static x", "dyn:fine"], "boom", "fine")
        };
        assert_eq!(listed, expected, "{panics_in}");

        // Routing skips the panicking listing and still reaches an owner.
        let ctx = CapabilityContext::detached();
        let owner = |verb: &'static str| {
            let set = set.clone();
            let ctx = ctx.clone();
            async move {
                match set.handle_slash(verb, "", &ctx).await {
                    Ok(SlashOutcome::SysMsg(text)) => text,
                    other => panic!("expected an answer to /{verb}, got {other:?}"),
                }
            }
        };
        assert_eq!(owner("x").await, format!("{x_owner}:x"), "{panics_in}");
        assert_eq!(
            owner("dyn").await,
            format!("{dyn_owner}:dyn"),
            "{panics_in}"
        );
    }
}
