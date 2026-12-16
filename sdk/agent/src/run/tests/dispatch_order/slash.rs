//! Dispatch tests of slash commands: which capability a command resolves to.

use super::*;
use capabilities_core::{Hooks, SlashCommands};

struct SlashCap {
    tag: &'static str,
    statics: &'static [SlashCmd],
    dynamic: &'static [&'static str],
}

impl Capability for SlashCap {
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

impl SlashCommands for SlashCap {
    fn slash_commands(&self) -> &[SlashCmd] {
        self.statics
    }
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        self.dynamic
            .iter()
            .map(|verb| SlashCommandSpec::new(*verb, self.tag))
            .collect()
    }
}

fn slash_set() -> CapabilitySet {
    CapabilitySet::from(vec![
        Arc::new(SlashCap {
            tag: "dyn-first",
            statics: &[],
            dynamic: &["x", "y"],
        }) as Arc<dyn Capability>,
        Arc::new(SlashCap {
            tag: "static",
            statics: X_COMMANDS,
            dynamic: &[],
        }),
        Arc::new(SlashCap {
            tag: "dyn-second",
            statics: &[],
            dynamic: &["y"],
        }),
    ])
}

#[test]
fn slash_static_beats_dynamic_then_first_registered_wins() {
    let set = slash_set();
    let owner = |verb: &str| {
        set.resolve_slash(verb, &CapabilityContext::detached())
            .map(|target| (target.capability.name().to_string(), target.name))
    };
    assert_eq!(owner("x"), Some(("static".into(), "x".into())));
    assert_eq!(owner("EX"), Some(("static".into(), "x".into())));
    assert_eq!(owner("y"), Some(("dyn-first".into(), "y".into())));
    assert_eq!(owner("nope"), None);

    let listed: Vec<_> = set
        .slash_commands(&CapabilityContext::detached())
        .into_iter()
        .map(|spec| format!("{}:{}", spec.name, spec.description))
        .collect();
    assert_eq!(
        listed,
        vec!["x:static x", "x:dyn-first", "y:dyn-first", "y:dyn-second"]
    );
}

/// Answers every slash verb it owns with `"{tag}:{verb}:{arg}"`, except a
/// verb named `decline`, which it leaves `Unhandled`.
struct AnsweringCap {
    tag: &'static str,
    statics: &'static [SlashCmd],
}

impl Capability for AnsweringCap {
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
impl SlashCommands for AnsweringCap {
    fn slash_commands(&self) -> &[SlashCmd] {
        self.statics
    }
    async fn run_slash(&self, verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        if verb == "decline" {
            SlashOutcome::Unhandled
        } else {
            SlashOutcome::SysMsg(format!("{}:{verb}:{arg}", self.tag))
        }
    }
}

static ANSWER_COMMANDS: &[SlashCmd] = &[
    SlashCmd {
        name: "x",
        description: "answered x",
        aliases: &["ex"],
        input_hint: None,
        starts_model_turn: false,
    },
    SlashCmd {
        name: "decline",
        description: "never handled",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
];

#[tokio::test]
async fn run_slash_routes_to_the_resolved_target_and_reports_unknown_and_unhandled() {
    let set = CapabilitySet::from(vec![
        Arc::new(AnsweringCap {
            tag: "first",
            statics: ANSWER_COMMANDS,
        }) as Arc<dyn Capability>,
        Arc::new(AnsweringCap {
            tag: "second",
            statics: ANSWER_COMMANDS,
        }),
    ]);
    let ctx = CapabilityContext::detached();

    // The alias resolves to the canonical verb on the first registered owner.
    match set.run_slash("EX", "arg", &ctx).await {
        Ok(SlashOutcome::SysMsg(text)) => assert_eq!(text, "first:x:arg"),
        other => panic!("expected the first owner to answer, got {other:?}"),
    }
    assert_eq!(
        set.run_slash("nope", "", &ctx)
            .await
            .unwrap_err()
            .to_string(),
        "Unknown command: /nope"
    );
    assert_eq!(
        set.run_slash("decline", "", &ctx)
            .await
            .unwrap_err()
            .to_string(),
        "Capability 'first' did not handle /decline"
    );
}
