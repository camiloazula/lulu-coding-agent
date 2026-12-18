//! Tests of the SDK's effort and profile and of the state each session keeps.

use super::*;
use capabilities_core::plugin_wire::SessionSource;
use capabilities_core::{Hooks, SlashCommands};

/// The SDK declares `effort` itself, for the model's provider and at the
/// configured default; no capability can take the name, and `/status`
/// shows the session's level. With no model there is no effort.
#[test]
fn the_sdk_declares_effort_for_the_models_provider() {
    struct EffortCap;
    impl Capability for EffortCap {
        fn name(&self) -> &'static str {
            "effort-cap"
        }
        fn live_settings(&self) -> Vec<LiveSetting> {
            vec![LiveSetting::new(crate::EFFORT_SETTING, vec!["x"], "x")]
        }
    }
    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(EffortCap) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.set_effort(&model::ProviderName::anthropic(), "max");
    let build = |model: Option<ModelRef>| {
        build_bundle(BundleOptions {
            model,
            config: Some(cfg.clone()),
            registry: Some(registry.clone()),
            existing_capabilities: None,
            ..BundleOptions::default()
        })
        .expect("valid bundle")
    };

    let bundle = build(Some("anthropic:test-model".parse().unwrap()));
    let settings = bundle.live_settings();
    assert_eq!(settings.len(), 3, "the capability's `effort` is ignored");
    assert_eq!(settings[1].name, crate::THINKING_SETTING);
    assert_eq!(settings[1].default, "on");
    assert_eq!(
        settings[1].key,
        crate::thinking_key(&model::ProviderName::anthropic())
    );
    assert_eq!(settings[2].name, capabilities_core::PROFILE_SETTING);
    assert_eq!(settings[0].default, "max");
    assert_eq!(
        settings[0].key,
        crate::effort_key(&model::ProviderName::anthropic())
    );
    assert_eq!(
        bundle.set_session_setting("s", "effort", "HIGH").unwrap(),
        "high"
    );
    assert_eq!(bundle.session_setting("s", "effort"), Some("high"));
    assert_eq!(bundle.session_setting("other", "effort"), Some("max"));
    // `off` is not a level, and an engine with no recorded off switch
    // cannot be told thinking is off: the setting says so.
    assert!(bundle.set_session_setting("s", "effort", "off").is_err());
    let refused = bundle
        .set_session_setting("s", "thinking", "off")
        .expect_err("no off switch is recorded for this engine")
        .to_string();
    assert!(refused.contains("off switch"), "{refused}");
    assert_eq!(bundle.session_setting("s", "thinking"), Some("on"));
    assert_eq!(
        bundle.set_session_setting("s", "thinking", "on").unwrap(),
        "on"
    );
    assert_eq!(
        bundle.status_rows(&bundle.session_context("s")),
        vec![
            StatusRow::new("reasoning", "Effort: high"),
            StatusRow::new("profile", "agents")
        ]
    );

    let unset = build(None);
    let effort = unset.live_settings();
    let effort = effort
        .iter()
        .find(|setting| setting.name == crate::EFFORT_SETTING);
    assert_eq!(
        effort.map(|setting| setting.default),
        Some("x"),
        "the capability's"
    );
    assert!(unset.set_session_setting("s", "effort", "high").is_err());
}

/// The SDK declares `profile` itself, at the configured default, for
/// every bundle; no capability can take the name. Each session keeps its
/// own, which its `/status` rows and its slash commands follow.
#[test]
fn the_sdk_declares_the_profile_and_each_session_keeps_its_own() {
    struct ProfileCap;
    impl Capability for ProfileCap {
        fn name(&self) -> &'static str {
            "profile-cap"
        }
        fn live_settings(&self) -> Vec<LiveSetting> {
            vec![LiveSetting::new(
                capabilities_core::PROFILE_SETTING,
                vec!["x"],
                "x",
            )]
        }
        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                slash: Some(self),
                ..Hooks::none()
            }
        }
    }

    impl SlashCommands for ProfileCap {
        fn dynamic_slash_commands(&self, ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
            // A real capability keeps the configured default from `configure`.
            let profile = ctx.session.state.profile(config::Profile::Claude);
            vec![SlashCommandSpec::new(
                format!("{}-skill", profile.as_str()),
                "a skill",
            )]
        }
    }
    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(ProfileCap) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.set_profile(config::Profile::Claude);
    let bundle = build_bundle(BundleOptions {
        model: None,
        config: Some(cfg),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("valid bundle");

    let settings = bundle.live_settings();
    assert_eq!(settings.len(), 1, "the capability's `profile` is ignored");
    assert_eq!(settings[0].default, "claude");
    assert_eq!(
        bundle
            .set_session_setting("a", "profile", "AGENTS")
            .unwrap(),
        "agents"
    );
    assert!(bundle.set_session_setting("a", "profile", "x").is_err());
    assert_eq!(bundle.session_setting("a", "profile"), Some("agents"));
    assert_eq!(bundle.session_setting("b", "profile"), Some("claude"));
    assert_eq!(
        bundle.status_rows(&bundle.session_context("a")),
        vec![StatusRow::new("profile", "agents")]
    );
    let skills = |session_id: &str| -> Vec<String> {
        bundle
            .slash_commands(session_id)
            .into_iter()
            .map(|command| command.name)
            .collect()
    };
    assert_eq!(skills("a"), ["agents-skill"]);
    assert_eq!(skills("b"), ["claude-skill"]);
    assert_eq!(skills(""), ["claude-skill"], "no session: the default");
}

fn plain_bundle(registry: Arc<Registry>) -> AgentBundle {
    build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("valid bundle")
}

#[tokio::test]
async fn session_context_derives_state_from_the_id_and_reset_drops_it() {
    let bundle = plain_bundle(Arc::new(Registry::new()));
    let first = bundle.session_context("session-a");
    assert_eq!(first.session.id.as_ref(), "session-a");
    first.session.state.set("cap", "key", 1_u32);

    let again = bundle.session_context("session-a");
    assert_eq!(*again.session.state.get::<u32>("cap", "key").unwrap(), 1);
    assert!(bundle
        .session_context("session-b")
        .session
        .state
        .get::<u32>("cap", "key")
        .is_none());
    assert_eq!(again.session.workspace_dirs, bundle.workspace_dirs());

    // A boundary for another session leaves this one's state alone.
    bundle
        .reset_session_of("session-b", SessionSource::New)
        .await;
    assert_eq!(
        *bundle
            .session_context("session-a")
            .session
            .state
            .get::<u32>("cap", "key")
            .unwrap(),
        1
    );
    bundle
        .reset_session_of("session-a", SessionSource::New)
        .await;
    assert!(bundle
        .session_context("session-a")
        .session
        .state
        .get::<u32>("cap", "key")
        .is_none());

    bundle
        .session_context("session-a")
        .session
        .state
        .set("cap", "key", 1_u32);
    bundle.reset_session().await;
    assert!(bundle
        .session_context("session-a")
        .session
        .state
        .get::<u32>("cap", "key")
        .is_none());
}

#[test]
fn a_stateless_context_keeps_nothing_between_runs() {
    let bundle = plain_bundle(Arc::new(Registry::new()));
    let first = bundle.stateless_context();
    first.session.state.set("cap", "key", 1_u32);

    let second = bundle.stateless_context();
    assert!(second.session.state.get::<u32>("cap", "key").is_none());
    assert!(bundle
        .session_context("")
        .session
        .state
        .get::<u32>("cap", "key")
        .is_none());
    assert!(second.session.id.is_empty());
    assert_eq!(second.session.workspace_dirs, bundle.workspace_dirs());
}

#[tokio::test]
async fn a_status_report_registers_no_session_state() {
    let bundle = plain_bundle(Arc::new(Registry::new()));
    let _ = bundle.status_report("").await;
    assert!(!bundle.session_states.contains(""));
}

#[test]
fn a_rebuild_keeps_every_sessions_state() {
    let registry = Arc::new(Registry::new());
    let bundle = plain_bundle(registry.clone());
    bundle
        .session_context("session-a")
        .session
        .state
        .set("cap", "key", 7_u32);
    let rebuilt = build_bundle(BundleOptions {
        model: Some("openai:other-model".parse().unwrap()),
        config: Some((*bundle.config).clone()),
        registry: Some(registry),
        existing_capabilities: Some((
            bundle.config.clone(),
            bundle.capability_set(),
            bundle.session_states(),
        )),
        ..BundleOptions::default()
    })
    .expect("valid rebuild");
    assert_eq!(
        *rebuilt
            .session_context("session-a")
            .session
            .state
            .get::<u32>("cap", "key")
            .unwrap(),
        7
    );
}
