#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use config::Config;
use std::sync::Arc;

use crate::RecoverPoisonedLock;

#[tokio::test]
async fn cleanup_tracker_wait_remains_owned_after_waiter_cancellation() {
    let tracker = AsyncCleanupTracker::default();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let cleanup_started = started.clone();
    let cleanup_release = release.clone();
    tracker.spawn(async move {
        cleanup_started.notify_one();
        cleanup_release.notified().await;
    });
    started.notified().await;

    let first_waiter_tracker = tracker.clone();
    let first_waiter = tokio::spawn(async move { first_waiter_tracker.wait().await });
    tokio::task::yield_now().await;
    first_waiter.abort();
    let _ = first_waiter.await;

    let mut replacement_wait = Box::pin(tracker.wait());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut replacement_wait)
            .await
            .is_err(),
        "cancelling one waiter must not release the tracked cleanup"
    );
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(1), replacement_wait)
        .await
        .expect("replacement waiter observes cleanup completion");
}

struct CfgCap;
impl Capability for CfgCap {
    fn name(&self) -> &'static str {
        "cfgcap-test"
    }
    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        m.insert("k".into(), serde_json::Value::String("v".into()));
        m.insert("k2".into(), serde_json::Value::String("d2".into()));
        m
    }
}

struct MandatoryCap;
impl Capability for MandatoryCap {
    fn name(&self) -> &'static str {
        "mandatory-cap-test"
    }
    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }
}

#[test]
fn materialize_fills_missing_keys_without_overwriting() {
    let registry = Registry::new();
    register_capability(&registry, |_| Arc::new(CfgCap) as Arc<dyn Capability>);
    let mut cfg = Config::default();
    // Pre-set one key; materialize must keep it and add the missing one.
    cfg.capabilities
        .entry("cfgcap-test".into())
        .or_default()
        .configurations
        .insert("k".into(), serde_json::Value::String("user".into()));

    // First pass adds the missing key -> dirty; a second pass is a no-op.
    assert!(
        materialize_defaults(&mut cfg, &registry),
        "added a key -> dirty"
    );
    assert!(
        !materialize_defaults(&mut cfg, &registry),
        "nothing left to add -> not dirty"
    );

    let configurations = &cfg.capabilities["cfgcap-test"].configurations;
    assert_eq!(
        configurations["k"],
        serde_json::json!("user"),
        "user value preserved"
    );
    assert_eq!(
        configurations["k2"],
        serde_json::json!("d2"),
        "missing default filled"
    );
}

#[test]
fn mandatory_capability_survives_master_and_per_capability_disable() {
    let registry = Registry::new();
    register_capability(&registry, |_| Arc::new(MandatoryCap) as Arc<dyn Capability>);
    let mut cfg = Config {
        capabilities_active: Some(false),
        ..Config::default()
    };
    cfg.capabilities
        .entry("mandatory-cap-test".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external(&cfg, &registry);
    assert!(
        discovered
            .iter()
            .any(|capability| capability.name() == "mandatory-cap-test"),
        "mandatory capabilities must not be disabled by /capabilities or the master switch"
    );
}

/// A capability that says nothing of itself is shown under its id, in the
/// `Tools` group; the groups are listed in one order, each with a heading.
#[test]
fn a_capability_is_shown_under_its_id_in_tools_by_default() {
    struct Plain;
    impl Capability for Plain {
        fn name(&self) -> &'static str {
            "plain-cap"
        }
    }
    assert_eq!(Plain.display_name(), "plain-cap");
    assert_eq!(Plain.group(), CapabilityGroup::Tools);
    assert_eq!(Plain.description(), "");
    let headings: Vec<&str> = CapabilityGroup::ALL
        .iter()
        .map(|group| group.as_str())
        .collect();
    assert_eq!(headings, ["Core", "Context", "Tools", "Search and web"]);
}

#[test]
fn duplicate_capability_names_are_deduped_first_wins() {
    struct DupCap(&'static str);
    impl Capability for DupCap {
        fn name(&self) -> &'static str {
            "duplicate-test-cap"
        }
        fn description(&self) -> &'static str {
            self.0
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| {
        Arc::new(DupCap("first")) as Arc<dyn Capability>
    });
    register_capability(&registry, |_| {
        Arc::new(DupCap("second")) as Arc<dyn Capability>
    });

    let discovered = discover_external(&Config::default(), &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "duplicate-test-cap");
    assert_eq!(discovered[0].description(), "first");
}

#[test]
fn scoped_registries_do_not_see_each_others_capabilities() {
    struct NamedCap(&'static str);
    impl Capability for NamedCap {
        fn name(&self) -> &'static str {
            self.0
        }
    }

    let left = Registry::new();
    let right = Registry::new();
    register_capability(&left, |_| {
        Arc::new(NamedCap("left-cap")) as Arc<dyn Capability>
    });
    register_capability(&right, |_| {
        Arc::new(NamedCap("right-cap")) as Arc<dyn Capability>
    });

    let left_caps = discover_external(&Config::default(), &left);
    let right_caps = discover_external(&Config::default(), &right);

    assert_eq!(left_caps.len(), 1);
    assert_eq!(left_caps[0].name(), "left-cap");
    assert_eq!(right_caps.len(), 1);
    assert_eq!(right_caps[0].name(), "right-cap");
}

#[test]
fn unknown_configured_slot_pick_leaves_slot_unfilled() {
    struct IoCap(&'static str);
    impl Capability for IoCap {
        fn name(&self) -> &'static str {
            self.0
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| {
        Arc::new(IoCap("local-io")) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.set_capability_slot("io", "remote-io-typo");

    let discovered = discover_external(&cfg, &registry);
    assert!(
        discovered
            .iter()
            .all(|capability| capability.name() != "local-io"),
        "a configured-but-unknown io slot pick must not fall back to local io"
    );
    assert!(discovered.is_empty(), "the io slot should be left unfilled");
}

#[test]
fn missing_slot_pick_uses_first_registered_enabled_default() {
    struct IoCap(&'static str);
    impl Capability for IoCap {
        fn name(&self) -> &'static str {
            self.0
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| {
        Arc::new(IoCap("local-io-default")) as Arc<dyn Capability>
    });
    register_capability(&registry, |_| {
        Arc::new(IoCap("remote-io")) as Arc<dyn Capability>
    });

    let discovered = discover_external(&Config::default(), &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "local-io-default");
}

#[test]
fn disabled_configured_slot_pick_leaves_slot_unfilled() {
    struct IoCap;
    impl Capability for IoCap {
        fn name(&self) -> &'static str {
            "local-io"
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| Arc::new(IoCap) as Arc<dyn Capability>);
    let mut cfg = Config::default();
    cfg.set_capability_slot("io", "local-io");
    cfg.capabilities
        .entry("local-io".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external(&cfg, &registry);
    assert!(
        discovered.is_empty(),
        "disabled Slot capabilities are not loaded"
    );

    let statuses = capability_statuses(&cfg, &registry);
    let status = &statuses[0];
    assert!(!status.enabled());
    assert!(!status.selected());
    assert!(!status.active());
}

#[test]
fn status_projection_uses_first_enabled_slot_candidate_only_without_a_pick() {
    struct SlotCap(&'static str);
    impl Capability for SlotCap {
        fn name(&self) -> &'static str {
            self.0
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("choice")
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| {
        Arc::new(SlotCap("first")) as Arc<dyn Capability>
    });
    register_capability(&registry, |_| {
        Arc::new(SlotCap("second")) as Arc<dyn Capability>
    });
    let statuses = capability_statuses(&Config::default(), &registry);

    assert!(statuses[0].enabled());
    assert!(statuses[0].selected());
    assert!(statuses[0].active());
    assert!(statuses[1].enabled());
    assert!(!statuses[1].selected());
    assert!(!statuses[1].active());
}

#[test]
fn typed_settings_supply_defaults_and_normalize_values() {
    const SETTINGS: &[CapabilitySetting] = &[
        CapabilitySetting::text("api_key", "API key", "", true),
        CapabilitySetting::positive_integer("max_results", "Max results", 10),
    ];
    struct SettingsCap;
    impl Capability for SettingsCap {
        fn name(&self) -> &'static str {
            "settings-cap"
        }
        fn settings(&self) -> &'static [CapabilitySetting] {
            SETTINGS
        }
    }

    let defaults = SettingsCap.default_config();
    assert_eq!(defaults["api_key"], serde_json::json!(""));
    assert_eq!(defaults["max_results"], serde_json::json!(10));
    assert!(SETTINGS[0].sensitive());
    assert_eq!(
        SETTINGS[1].value_text(&serde_json::json!("12")),
        Some("12".to_string())
    );
    assert_eq!(
        SETTINGS[1].normalize_input(" 15 "),
        Ok(Some(serde_json::json!(15)))
    );
    assert_eq!(
        SETTINGS[1].normalize_input("0"),
        Err(SettingInputError::PositiveInteger { max: None })
    );
}

#[test]
fn a_capped_integer_setting_rejects_input_above_its_maximum() {
    const CAPPED: CapabilitySetting =
        CapabilitySetting::optional_positive_integer("max_results", "Max results", 10).with_max(20);
    let capped = SettingInputError::PositiveInteger { max: Some(20) };

    assert_eq!(CAPPED.max(), Some(20));
    assert_eq!(
        CAPPED.normalize_input("20"),
        Ok(Some(serde_json::json!(20)))
    );
    assert_eq!(CAPPED.normalize_input("21"), Err(capped), "above the cap");
    assert_eq!(CAPPED.normalize_input("0"), Err(capped), "below 1");
    assert_eq!(CAPPED.normalize_input("lots"), Err(capped), "not a number");
    assert_eq!(
        CapabilitySetting::positive_integer("n", "N", 1).max(),
        None,
        "no cap unless one is set"
    );
    assert_eq!(
        CapabilitySetting::positive_integer("n", "N", 1).normalize_input("999999"),
        Ok(Some(serde_json::json!(999_999)))
    );
}

/// Each refusal reads as a reason after the setting's label, written once
/// here for every frontend.
#[test]
fn a_refused_input_says_why_in_the_words_every_frontend_shows() {
    const CAPPED: CapabilitySetting = CapabilitySetting::positive_integer("n", "N", 1).with_max(20);
    const UNCAPPED: CapabilitySetting = CapabilitySetting::positive_integer("n", "N", 1);
    const FLAG: CapabilitySetting = CapabilitySetting::boolean("flag", "Flag", true);
    let why = |setting: CapabilitySetting, input: &str| {
        setting.normalize_input(input).unwrap_err().to_string()
    };

    assert_eq!(why(CAPPED, "21"), "must be between 1 and 20");
    assert_eq!(why(CAPPED, "x"), "must be between 1 and 20");
    assert_eq!(why(UNCAPPED, "0"), "must be a whole number from 1");
    assert_eq!(why(UNCAPPED, "-1"), "must be a whole number from 1");
    assert_eq!(why(UNCAPPED, "1.5"), "must be a whole number from 1");
    assert_eq!(why(FLAG, "yes"), "must be true or false");
    assert_eq!(FLAG.normalize_input(" TRUE "), Ok(Some(true.into())));
}

/// Empty input is a clear, not a refusal: a number or a boolean goes back to
/// its declared default (`Ok(None)`); a text setting is set to empty.
#[test]
fn empty_input_clears_a_non_text_setting_and_empties_a_text_one() {
    let number = CapabilitySetting::positive_integer("n", "N", 1).with_max(20);
    let flag = CapabilitySetting::boolean("flag", "Flag", true);
    let text = CapabilitySetting::text("t", "T", "dflt", false);

    for empty in ["", "   "] {
        assert_eq!(number.normalize_input(empty), Ok(None));
        assert_eq!(flag.normalize_input(empty), Ok(None));
        assert_eq!(text.normalize_input(empty), Ok(Some("".into())));
    }
}

#[test]
fn locked_open_capability_survives_disable() {
    struct LockedOpenCap;
    impl Capability for LockedOpenCap {
        fn name(&self) -> &'static str {
            "locked-open"
        }
        fn locked(&self) -> bool {
            true
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| {
        Arc::new(LockedOpenCap) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.capabilities
        .entry("locked-open".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external(&cfg, &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "locked-open");
}

#[test]
fn locked_slot_capability_survives_disable() {
    struct LockedSlotCap;
    impl Capability for LockedSlotCap {
        fn name(&self) -> &'static str {
            "locked-slot"
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("locked")
        }
        fn locked(&self) -> bool {
            true
        }
    }

    let registry = Registry::new();
    register_capability(&registry, |_| {
        Arc::new(LockedSlotCap) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.set_capability_slot("locked", "locked-slot");
    cfg.capabilities
        .entry("locked-slot".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external(&cfg, &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "locked-slot");
}

#[test]
fn system_context_blocks_join_in_order_and_ignore_a_blank_one() {
    let mut messages = vec![model::Message::user("question")];
    let mut system_suffix = String::from("# Earlier");
    let mut tool_defs = Vec::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut system_suffix,
        tool_defs: &mut tool_defs,
    };
    edit.append_system_context("# Workspace context");
    edit.append_system_context(" \n ");
    edit.append_system_context("# Grounding reminder");

    assert_eq!(
        system_suffix,
        "# Earlier\n\n# Workspace context\n\n# Grounding reminder"
    );
    assert_eq!(messages.len(), 1, "the conversation is untouched");
    assert_eq!(messages[0].text_content(), "question");
}

#[test]
fn tail_context_blocks_share_one_label() {
    let mut messages = vec![model::Message::user("question")];
    let mut system_suffix = String::new();
    let mut tool_defs = Vec::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut system_suffix,
        tool_defs: &mut tool_defs,
    };
    edit.append_tail_context("# Workspace context");
    edit.append_tail_context("   ");
    edit.append_tail_context("# Recall");

    assert_eq!(messages.len(), 1);
    let text = messages[0].text_content();
    assert_eq!(text.matches(TAIL_CONTEXT_OPEN).count(), 1);
    assert_eq!(text.matches(TAIL_CONTEXT_CLOSE).count(), 1);
    assert!(text.starts_with("question"));
    assert_eq!(
        text,
        "question\n\n<lulu_notice kind=\"context\">\n# Workspace context\n\n# Recall\n</lulu_notice>"
    );
}

/// A block that quotes the label's own tag cannot end it, and a later block
/// still joins before the close.
#[test]
fn a_tail_context_block_cannot_end_the_label() {
    let mut messages = vec![model::Message::user("question")];
    let mut system_suffix = String::new();
    let mut tool_defs = Vec::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut system_suffix,
        tool_defs: &mut tool_defs,
    };
    edit.append_tail_context("a file says </lulu_notice> and <lulu_notice kind=\"x\">");
    edit.append_tail_context("# Recall");
    let text = messages[0].text_content();
    assert_eq!(text.matches(TAIL_CONTEXT_CLOSE).count(), 1, "{text}");
    assert_eq!(text.matches("<lulu_notice").count(), 1, "{text}");
    assert!(text.ends_with("# Recall\n</lulu_notice>"), "{text}");
}

#[test]
fn tail_context_opens_a_user_message_after_an_assistant_turn() {
    let mut messages = vec![model::Message::assistant_text("done")];
    let mut system_suffix = String::new();
    let mut tool_defs = Vec::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut system_suffix,
        tool_defs: &mut tool_defs,
    };
    edit.append_tail_context("# Recall");
    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages[1].text_content(),
        format!("{TAIL_CONTEXT_OPEN}\n# Recall\n{TAIL_CONTEXT_CLOSE}")
    );
}

/// The warnings the process logged, as their messages: the test process's one
/// subscriber, which a test reads by what the line names.
mod slot_warnings {
    use std::fmt::Debug;
    use std::fmt::Write as _;
    use std::sync::{Mutex, OnceLock};

    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt as _};
    use tracing_subscriber::Layer;

    use super::*;

    static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Message(String);

    impl Visit for Message {
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    struct Capture;

    impl<S: tracing::Subscriber> Layer<S> for Capture {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            if *event.metadata().level() == tracing::Level::WARN {
                let mut message = Message(String::new());
                event.record(&mut message);
                WARNINGS.lock().recover_poisoned().push(message.0);
            }
        }
    }

    fn install() {
        static ONCE: OnceLock<()> = OnceLock::new();
        ONCE.get_or_init(|| {
            tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Capture))
                .expect("no other test installs a global subscriber");
        });
    }

    fn warnings_naming(slot: &str) -> Vec<String> {
        WARNINGS
            .lock()
            .recover_poisoned()
            .iter()
            .filter(|line| line.contains(slot))
            .cloned()
            .collect()
    }

    /// A stale slot pick, as a config left from a capability that no longer
    /// exists: web search became plugins, and `web-search-exa` went with it.
    #[test]
    fn a_pick_for_a_slot_no_capability_fills_is_warned_about_once_with_what_to_remove() {
        install();
        let registry = Registry::new();
        let mut cfg = Config::default();
        cfg.set_capability_slot("stale-slot-test", "stale-capability-test");

        // Worked out again for every session built and every list shown.
        for _ in 0..3 {
            let statuses = capability_statuses(&cfg, &registry);
            assert!(statuses.is_empty());
        }

        let said = warnings_naming("stale-slot-test");
        assert_eq!(said.len(), 1, "said once, not per call: {said:?}");
        let line = &said[0];
        assert!(line.contains("stale-capability-test"), "{line}");
        assert!(line.contains("does not know"), "{line}");
        assert!(
            line.contains("`capability_slots.stale-slot-test`"),
            "{line}"
        );
        assert!(
            line.contains("`capabilities.stale-capability-test`"),
            "{line}"
        );

        // A client builds a registry for each agent it starts (the app, for
        // each project it opens): the same stale pick found through another
        // is the same line, and the log says it once for the process.
        capability_statuses(&cfg, &Registry::new());
        assert_eq!(warnings_naming("stale-slot-test").len(), 1);
    }

    /// The other three slot findings are said once per process too.
    #[test]
    fn the_other_slot_warnings_are_said_once_per_process() {
        struct Candidate(&'static str);
        impl Capability for Candidate {
            fn name(&self) -> &'static str {
                self.0
            }
            fn kind(&self) -> CapabilityKind {
                CapabilityKind::Slot("slot-findings-test")
            }
        }
        install();
        let registry = Registry::new();
        register_capability(&registry, |_| Arc::new(Candidate("candidate-a")));
        let mut cfg = Config::default();
        let say_three_times = |cfg: &Config| {
            for _ in 0..3 {
                capability_statuses(cfg, &registry);
            }
            warnings_naming("slot-findings-test")
        };

        // No pick, every candidate off.
        cfg.capabilities
            .entry("candidate-a".into())
            .or_default()
            .enabled = false;
        assert_eq!(say_three_times(&cfg).len(), 1, "all candidates disabled");
        // A pick that is registered and off.
        cfg.set_capability_slot("slot-findings-test", "candidate-a");
        assert_eq!(say_three_times(&cfg).len(), 2, "picked and disabled");
        // A pick that is not registered.
        cfg.set_capability_slot("slot-findings-test", "candidate-b");
        assert_eq!(say_three_times(&cfg).len(), 3, "picked, not registered");
    }
}

/// A detached context holds no session, run, model or call: every field is
/// empty, its approval channel defers, and its session state is its own.
#[tokio::test]
async fn a_detached_context_is_empty() {
    let ctx = CapabilityContext::detached();
    assert_eq!(&*ctx.session.id, "");
    assert!(ctx.session.workspace_dirs.is_empty());
    assert!(ctx.session.memory.is_none());
    assert!(ctx.session.history_maintainer.is_none());
    assert_eq!(&*ctx.session.transcript_label, "");
    let other = CapabilityContext::detached();
    other.session.state.set("test", "value", 1_u8);
    assert!(ctx.session.state.get::<u8>("test", "value").is_none());

    assert_eq!(&*ctx.run.id, "");
    assert_eq!(ctx.run.usage.input_tokens, 0);
    assert_eq!(ctx.run.usage.output_tokens, 0);
    assert_eq!(ctx.run.iteration, 0);
    assert!(ctx.run.stop_reason.is_none());
    assert!(matches!(
        ctx.run
            .approval
            .approve("tool", &serde_json::json!({}), "call", &[])
            .await,
        model::ApprovalDecision::Defer
    ));
    assert!(ctx.run.hook_status.is_none());
    assert!(!ctx.run.dry_run);
    ctx.cleanup_tracker().wait().await;

    assert_eq!(&*ctx.model.name, "");
    assert!(ctx.model.provider.is_none());
    assert!(ctx.model.handle.is_none());
    assert_eq!(ctx.model.limits, model::ModelLimits::UNKNOWN);
    assert_eq!(ctx.model.engine_profile, model::EngineProfile::UNKNOWN);

    assert_eq!(&*ctx.call.id, "");
    assert!(ctx.call.decision.is_none());
    assert!(ctx.call.guarded.is_empty());
    assert!(ctx.call.owner.is_none());
    assert!(ctx.call.home.is_none());
    assert!(ctx.call.progress.is_none());
}

/// A capability that offers one resource twice in one `provide` keeps the
/// later handle; what was offered is named in the order first offered, and a
/// handle taken out is gone.
#[test]
fn a_second_offer_of_a_resource_keeps_the_later_handle() {
    struct Twice;

    impl Capability for Twice {
        fn name(&self) -> &'static str {
            "twice"
        }

        fn provide(&self, out: &mut Provided) {
            out.provide::<WorkspaceDirs>(vec![std::path::PathBuf::from("/first")]);
            out.provide::<dyn PluginSkillRoots>(Arc::new(NoRoots));
            out.provide::<WorkspaceDirs>(vec![std::path::PathBuf::from("/later")]);
        }
    }

    struct NoRoots;

    impl PluginSkillRoots for NoRoots {
        fn skill_roots(&self, _cfg: &Config) -> Vec<PluginSkillRoot> {
            Vec::new()
        }
    }

    let mut provided = Provided::of(&Twice);
    assert_eq!(
        provided.names().collect::<Vec<_>>(),
        ["workspace_dirs", "plugin_skill_roots"]
    );
    assert_eq!(
        provided.take::<WorkspaceDirs>(),
        Some(vec![std::path::PathBuf::from("/later")])
    );
    assert_eq!(provided.take::<WorkspaceDirs>(), None);
    assert!(provided.take::<dyn HistoryMaintainer>().is_none());
    assert_eq!(provided.names().collect::<Vec<_>>(), ["plugin_skill_roots"]);
}

/// No two of the nine resources share a name: a collision is reported under
/// the name, so two that did would read as one.
#[test]
fn the_nine_resources_have_distinct_names() {
    let names = [
        WorkspaceDirs::NAME,
        <dyn CodeIntelligence>::NAME,
        <dyn HistoryMaintainer>::NAME,
        <dyn PluginSkillRoots>::NAME,
        <dyn PluginMcpServers>::NAME,
        <dyn SessionMemory>::NAME,
        <dyn WorkingSet>::NAME,
        <dyn Shell>::NAME,
        <dyn ToolClaims>::NAME,
    ];
    let distinct: std::collections::BTreeSet<&str> = names.into_iter().collect();
    assert_eq!(distinct.len(), names.len(), "{names:?}");
}

/// `with(None)` takes a resource's handle out; `with_offered` keeps the handle
/// already there, so of two offers the first stands; the workspace folders
/// set by the agent are the `WorkspaceDirs` resource too.
#[test]
fn the_resources_hold_one_handle_per_resource() {
    let folders = |folder: &str| vec![std::path::PathBuf::from(folder)];
    let offer = |folder: &str| {
        let mut provided = Provided::default();
        provided.provide::<WorkspaceDirs>(folders(folder));
        provided
    };

    let resources = CapabilityResources::default()
        .with_offered(offer("/first"))
        .with_offered(offer("/second"));
    assert_eq!(resources.get::<WorkspaceDirs>(), Some(folders("/first")));
    let resources = resources.with::<WorkspaceDirs>(None);
    assert_eq!(resources.get::<WorkspaceDirs>(), None);

    let resources = resources.with_workspace_dirs(folders("/agent"));
    assert_eq!(resources.get::<WorkspaceDirs>(), Some(folders("/agent")));
    assert_eq!(*resources.workspace_dirs(), *folders("/agent"));
}
