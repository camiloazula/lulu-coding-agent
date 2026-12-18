//! A renamed provider keeps the effort a running session chose for it.
//! `Config` moves the saved default with the name (`move_effort`); the
//! session's own level lives in its state under the provider's name, so the
//! `ReloadConfig` that carries the rename (`renames`) moves it too. Each test
//! runs the real bundle, `ReloadConfig` and `Chat` against the loopback server
//! of `limits_reread.rs`, which records the `reasoning_effort` of every chat.

use model::{BackendProtocol, ProviderName};
use std::time::Duration;

use super::limits_reread::FakeOllama;
use super::*;
use crate::BundleOptions;

/// The model every test's provider serves (the fake lists it).
const MODEL: &str = "qwen3-coder:30b";

type Started = (mpsc::Sender<AgentOp>, mpsc::Receiver<AgentEvent>, AgentTask);

fn name(name: &str) -> ProviderName {
    ProviderName::new(name).unwrap()
}

/// A config with the openai-compatible provider `provider` at `base_url`, its
/// model selected.
fn config_with(provider: &str, base_url: &str) -> config::Config {
    let provider = name(provider);
    let mut cfg = config::Config {
        model: Some(ModelRef::new(provider.clone(), MODEL)),
        ..config::Config::default()
    };
    cfg.providers.insert(
        provider,
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some(base_url.to_string()),
            // Levels lulu can back: it sends no effort otherwise.
            effort_levels: Some(
                ["none", "low", "medium", "high", "xhigh"]
                    .map(String::from)
                    .to_vec(),
            ),
            ..Default::default()
        },
    );
    cfg
}

/// `cfg` with its provider `from` renamed to `to`, as the providers form does.
fn renamed(cfg: &config::Config, from: &str, to: &str) -> config::Config {
    let mut cfg = cfg.clone();
    assert!(cfg.rename_provider(&name(from), &name(to)));
    cfg
}

fn start(options: BundleOptions) -> Started {
    Agent::new(build_bundle(options).expect("a bundle")).start()
}

fn start_on(cfg: config::Config) -> Started {
    start(build_main_agent_options(cfg.model.clone(), cfg, None))
}

async fn effort(op_tx: &mpsc::Sender<AgentOp>, session_id: &str, level: &str) {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetSessionSetting {
            session_id: session_id.to_string(),
            name: "effort".to_string(),
            value: level.to_string(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(
        answer.await.unwrap().map_err(|error| error.to_string()),
        Ok(level.to_string())
    );
}

/// A `ReloadConfig` of `cfg` naming `renames`, answered.
async fn reload_with(
    op_tx: &mpsc::Sender<AgentOp>,
    cfg: config::Config,
    renames: &[(&str, &str)],
) -> Result<Option<ModelRef>, String> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReloadConfig {
            session_id: "a".to_string(),
            cfg,
            renames: renames
                .iter()
                .map(|(from, to)| (name(from), name(to)))
                .collect(),
            reply,
        })
        .await
        .unwrap();
    answer.await.unwrap().map_err(|error| error.to_string())
}

/// One turn of `session_id`, until it is idle.
async fn chat(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    session_id: &str,
) {
    op_tx
        .send(AgentOp::Chat {
            session_id: session_id.to_string(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(event_rx.recv().await, Some(AgentEvent::TurnIdle) | None) {}
    })
    .await
    .expect("the turn ends");
}

async fn stop(op_tx: mpsc::Sender<AgentOp>, task: AgentTask) {
    op_tx.send(AgentOp::Shutdown).await.ok();
    task.await.unwrap();
}

/// What the fake saw when each chat carried the efforts `levels`, in order.
fn levels(levels: &[&str]) -> Vec<Option<String>> {
    levels
        .iter()
        .map(|level| Some((*level).to_string()))
        .collect()
}

/// Every session that chose an effort for the provider keeps it under the new
/// name, and the next request carries it. The level moved, it was not copied:
/// another provider that takes the old name later starts at the default.
#[tokio::test]
async fn a_renamed_provider_keeps_the_sessions_effort() {
    let fake = FakeOllama::start().await;
    let other = FakeOllama::start().await;
    let cfg = config_with("Work", &fake.base_url);
    let (op_tx, mut event_rx, task) = start_on(cfg.clone());
    effort(&op_tx, "a", "high").await;
    effort(&op_tx, "b", "xhigh").await;

    reload_with(&op_tx, renamed(&cfg, "Work", "Home"), &[("Work", "Home")])
        .await
        .expect("the reload applies");

    chat(&op_tx, &mut event_rx, "a").await;
    chat(&op_tx, &mut event_rx, "b").await;
    chat(&op_tx, &mut event_rx, "c").await;
    assert_eq!(
        fake.efforts(),
        levels(&["high", "xhigh", "low"]),
        "a and b keep theirs; c never chose one"
    );

    // `Home` goes and another provider, at another address, takes the name
    // `Work`: it inherits nothing. A copy instead of a move would have left
    // `high` under the old name for it to carry.
    reload_with(&op_tx, config_with("Work", &other.base_url), &[])
        .await
        .expect("the reload applies");
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(other.efforts(), levels(&["low"]));
    stop(op_tx, task).await;
}

/// Only a rename the reload names moves the effort: another reload leaves it
/// where it is, a replaced provider does not inherit the level of the one
/// that went, and a rename done by hand in the YAML (nothing names it) resets
/// to the default.
#[tokio::test]
async fn only_a_named_rename_moves_the_effort() {
    let fake = FakeOllama::start().await;
    let other = FakeOllama::start().await;
    let cfg = config_with("Work", &fake.base_url);
    let (op_tx, mut event_rx, task) = start_on(cfg.clone());
    effort(&op_tx, "a", "high").await;

    reload_with(&op_tx, cfg.clone(), &[]).await.unwrap();
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(fake.efforts(), levels(&["high"]));

    // `Work` is replaced by another provider at another address.
    reload_with(&op_tx, config_with("Other", &other.base_url), &[])
        .await
        .unwrap();
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(other.efforts(), levels(&["low"]));
    stop(op_tx, task).await;

    // The same section under a new name, with nothing naming the rename.
    let (op_tx, mut event_rx, task) = start_on(cfg.clone());
    effort(&op_tx, "a", "high").await;
    reload_with(&op_tx, renamed(&cfg, "Work", "Home"), &[])
        .await
        .unwrap();
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(fake.efforts().last(), Some(&Some("low".to_string())));
    stop(op_tx, task).await;
}

/// A capability whose `configure` panics: enabled in a config, it makes the
/// rebuild fail.
struct FailingConfigureCap;

impl capabilities_core::Capability for FailingConfigureCap {
    fn name(&self) -> &'static str {
        "failing-configure"
    }

    fn kind(&self) -> capabilities_core::CapabilityKind {
        capabilities_core::CapabilityKind::Open
    }

    fn configure(&self, _cfg: &config::Config) {
        panic!("this capability cannot be configured");
    }
}

/// A reload that fails to build leaves the running bundle, and so the
/// sessions' efforts, as they were: nothing moves, and the next chat on the
/// old bundle still carries the level under the old name.
#[tokio::test]
async fn a_reload_that_fails_moves_nothing() {
    let fake = FakeOllama::start().await;
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(FailingConfigureCap) as Arc<dyn capabilities_core::Capability>
    });
    let set_enabled = |cfg: &mut config::Config, enabled: bool| {
        cfg.capabilities
            .entry("failing-configure".to_string())
            .or_default()
            .enabled = enabled;
    };
    let mut cfg = config_with("Work", &fake.base_url);
    set_enabled(&mut cfg, false);
    let mut options = build_main_agent_options(cfg.model.clone(), cfg.clone(), None);
    options.registry = Some(registry);
    let (op_tx, mut event_rx, task) = start(options);
    effort(&op_tx, "a", "high").await;

    let mut home = renamed(&cfg, "Work", "Home");
    set_enabled(&mut home, true);
    reload_with(&op_tx, home, &[("Work", "Home")])
        .await
        .expect_err("the rebuild fails");

    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(fake.efforts(), levels(&["high"]), "still on the old bundle");

    // The same rename, applied, moves it: the failure was what held it back.
    reload_with(&op_tx, renamed(&cfg, "Work", "Home"), &[("Work", "Home")])
        .await
        .expect("the reload applies");
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(fake.efforts(), levels(&["high", "high"]));
    stop(op_tx, task).await;
}

/// A model the session runs that is not the config's (`-m "Work:other"`) follows
/// its provider through a rename: the reload answers the renamed selection, not
/// the config's own model (and not "no model" when the config has none).
#[tokio::test]
async fn a_runtime_model_follows_its_provider_through_a_rename() {
    let fake = FakeOllama::start().await;
    let cfg = config_with("Work", &fake.base_url);
    let runtime = ModelRef::new(name("Work"), "chosen-on-the-command-line");
    let options = build_main_agent_options(Some(runtime.clone()), cfg.clone(), None);
    let (op_tx, _event_rx, task) = start(options);

    let adopted = reload_with(&op_tx, renamed(&cfg, "Work", "Home"), &[("Work", "Home")])
        .await
        .expect("the reload applies");
    assert_eq!(
        adopted,
        Some(ModelRef::new(name("Home"), "chosen-on-the-command-line")),
        "not the config's own model, which also moved: {:?}",
        cfg.model
    );

    // Without the rename named (a hand edit of the YAML) the old provider is
    // gone from the config: the selection falls back to the config's model.
    let adopted = reload_with(&op_tx, config_with("Elsewhere", &fake.base_url), &[])
        .await
        .expect("the reload applies");
    assert_eq!(adopted, Some(ModelRef::new(name("Elsewhere"), MODEL)));
    stop(op_tx, task).await;
}

/// A provider that is deleted takes the session's effort with it: one added
/// later under the same name starts at the default instead of inheriting the
/// level chosen for the old one. A provider renamed by hand in the YAML (nothing
/// names the rename) is gone under its old name the same way, and so is one
/// dropped by the config a model switch carries.
#[tokio::test]
async fn a_deleted_provider_leaves_no_effort_behind() {
    let fake = FakeOllama::start().await;
    let other = FakeOllama::start().await;
    let cfg = config_with("Work", &fake.base_url);
    let (op_tx, mut event_rx, task) = start_on(cfg.clone());
    effort(&op_tx, "a", "high").await;

    // `Work` is deleted (the config has `Other` only) ...
    reload_with(&op_tx, config_with("Other", &fake.base_url), &[])
        .await
        .unwrap();
    // ... and a provider of that name is added again, at another address.
    reload_with(&op_tx, config_with("Work", &other.base_url), &[])
        .await
        .unwrap();
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(other.efforts(), levels(&["low"]), "nothing inherited");

    // Renamed by hand: `Work` goes, `Home` appears with nothing naming it, and
    // a provider named `Work` again starts at the default too.
    effort(&op_tx, "a", "xhigh").await;
    reload_with(&op_tx, renamed(&cfg, "Work", "Home"), &[])
        .await
        .unwrap();
    reload_with(&op_tx, config_with("Work", &other.base_url), &[])
        .await
        .unwrap();
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(other.efforts(), levels(&["low", "low"]));
    stop(op_tx, task).await;

    // A model switch whose config no longer has the provider forgets it as well.
    let (op_tx, mut event_rx, task) = start_on(cfg.clone());
    effort(&op_tx, "a", "high").await;
    let (reply, answer) = tokio::sync::oneshot::channel();
    let gone = config_with("Other", &other.base_url);
    op_tx
        .send(AgentOp::SetModel {
            model: ModelRef::new(name("Other"), MODEL),
            cfg: Some(gone),
            session_id: "a".to_string(),
            reply,
        })
        .await
        .unwrap();
    answer.await.unwrap().expect("the switch applies");
    reload_with(&op_tx, config_with("Work", &fake.base_url), &[])
        .await
        .unwrap();
    chat(&op_tx, &mut event_rx, "a").await;
    assert_eq!(fake.efforts().last(), Some(&Some("low".to_string())));
    stop(op_tx, task).await;
}

/// A rename the reload names whose new name the config no longer has (renamed,
/// then deleted before the agent heard of either) moved nothing: the level
/// chosen for the old name goes with the deletion, and neither name inherits it.
#[tokio::test]
async fn a_renamed_then_deleted_provider_leaves_no_effort_behind() {
    let fake = FakeOllama::start().await;
    let other = FakeOllama::start().await;
    let cfg = config_with("Work", &fake.base_url);
    let (op_tx, mut event_rx, task) = start_on(cfg);
    effort(&op_tx, "a", "high").await;

    reload_with(
        &op_tx,
        config_with("Other", &fake.base_url),
        &[("Work", "Home")],
    )
    .await
    .unwrap();
    for provider in ["Work", "Home"] {
        reload_with(&op_tx, config_with(provider, &other.base_url), &[])
            .await
            .unwrap();
        chat(&op_tx, &mut event_rx, "a").await;
    }
    assert_eq!(other.efforts(), levels(&["low", "low"]));
    stop(op_tx, task).await;
}
