//! Each agent discovers from its own capability registry. There is no
//! process-global one: two agents in one process never see each other's
//! capabilities, not at build time and not after a rebuild, and an agent
//! given no registry loads none.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use capabilities_core::{Capability, Instruction, Registry, WorkflowStep};

use super::*;

/// A capability that names itself in the system prompt, so the test can see
/// what reached the model as well as what was loaded.
struct MarkedCap(&'static str);

impl Capability for MarkedCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn instructions(&self) -> Vec<Instruction> {
        vec![Instruction::new(
            WorkflowStep::Inspect,
            format!("capability marker: {}", self.0),
        )]
    }
}

fn registry_of(names: &[&'static str]) -> Arc<Registry> {
    let registry = Arc::new(Registry::new());
    for &name in names {
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(MarkedCap(name)) as Arc<dyn Capability>
        });
    }
    registry
}

fn agent_from(registry: Option<Arc<Registry>>) -> Agent {
    let mut options = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    );
    options.registry = registry;
    Agent::new(build_bundle(options).expect("test agent builds"))
}

fn loaded(agent: &Agent) -> Vec<String> {
    agent
        .bundle
        .runner
        .capability_set()
        .as_slice()
        .iter()
        .map(|capability| capability.name().to_string())
        .collect()
}

fn prompt_markers(agent: &Agent) -> Vec<String> {
    agent
        .bundle
        .runner
        .system_prompt()
        .split("capability marker: ")
        .skip(1)
        .map(|rest| {
            rest.split(|c: char| c.is_whitespace())
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn two_agents_in_one_process_see_only_their_own_capabilities() {
    let mut left = agent_from(Some(registry_of(&["left-io", "left-search"])));
    let right = agent_from(Some(registry_of(&["right-memory"])));

    assert_eq!(loaded(&left), ["left-io", "left-search"]);
    assert_eq!(prompt_markers(&left), ["left-io", "left-search"]);
    assert_eq!(loaded(&right), ["right-memory"]);
    assert_eq!(prompt_markers(&right), ["right-memory"]);

    // A rebuild whose config changes discovery walks the registry again: the
    // agent's own, never the other agent's.
    let mut cfg = config::Config::default();
    cfg.capabilities
        .entry("left-search".to_string())
        .or_default()
        .enabled = false;
    let rebuild = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        cfg,
        Some(&left.bundle),
    );
    left.rebuild_and_adopt(rebuild, "test rebuild", "")
        .await
        .expect("the rebuild succeeds");
    assert_eq!(loaded(&left), ["left-io"]);
    assert_eq!(prompt_markers(&left), ["left-io"]);
    assert_eq!(loaded(&right), ["right-memory"]);
}

#[test]
fn an_agent_given_no_registry_loads_no_capabilities() {
    // Another agent's full registry exists in the same process.
    let _other = agent_from(Some(registry_of(&["other-cap"])));

    let agent = agent_from(None);

    assert!(loaded(&agent).is_empty(), "{:?}", loaded(&agent));
    assert!(prompt_markers(&agent).is_empty());
}
