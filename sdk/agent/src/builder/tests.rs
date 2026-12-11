//! The builder assembles an agent from code alone: no config file, storage
//! only where the caller names it, and the caller's own model and tools,
//! all kept across a rebuild.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::{Capability, CapabilityContext, CapabilityResources};
use config::StorageDirs;
use model::{
    BoxStream, CompletionRequest, CompletionResponse, Model, ModelError, StopReason,
    StreamErrorKind, StreamEvent, Tool, ToolDef, Usage,
};
use serde_json::json;

use crate::session::support::build_main_agent_options;
use crate::{build_agent, Agent, BuildAgentError, RunEnd};

/// Replays one scripted assistant turn per request and records the tool
/// names each request offered.
#[derive(Default)]
struct ScriptedModel {
    turns: Mutex<VecDeque<Vec<StreamEvent>>>,
    offered: Mutex<Vec<Vec<String>>>,
}

impl ScriptedModel {
    fn new(turns: Vec<Vec<StreamEvent>>) -> Arc<Self> {
        Arc::new(Self {
            turns: Mutex::new(turns.into()),
            offered: Mutex::default(),
        })
    }

    fn offered(&self) -> Vec<Vec<String>> {
        self.offered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted"
    }

    async fn complete(&self, _req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        Err(ModelError::stream(
            StreamErrorKind::Provider,
            "the test streams",
            false,
        ))
    }

    fn stream(&self, req: CompletionRequest) -> BoxStream {
        self.offered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(req.tools.iter().map(|tool| tool.name.clone()).collect());
        let frames = self
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .expect("the test scripted enough turns");
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

fn done(stop: StopReason) -> StreamEvent {
    StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(stop),
    }
}

fn call_turn(id: &str, name: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: "{}".into(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        done(StopReason::ToolUse),
    ]
}

fn text_turn(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        done(StopReason::EndTurn),
    ]
}

/// A read-only tool named `name` that records that it ran.
fn own_tool(name: &str, ran: Arc<AtomicBool>) -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(name, "Answer pong.", json!({"type": "object"})),
        move |_ctx, _args| {
            let ran = ran.clone();
            async move {
                ran.store(true, Ordering::SeqCst);
                Ok("pong".to_string())
            }
        },
    )
    .read_only()
}

/// A capability with one tool, which records the storage of every binding.
struct ToolCap {
    name: &'static str,
    tool: &'static str,
    bound_storage: Mutex<Vec<Option<StorageDirs>>>,
}

impl ToolCap {
    fn new(name: &'static str, tool: &'static str) -> Arc<Self> {
        Arc::new(Self {
            name,
            tool,
            bound_storage: Mutex::default(),
        })
    }

    fn bound_storage(&self) -> Vec<Option<StorageDirs>> {
        self.bound_storage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Capability for ToolCap {
    fn name(&self) -> &'static str {
        self.name
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![own_tool(self.tool, Arc::new(AtomicBool::new(false)))]
    }

    fn bind_resources(&self, resources: &CapabilityResources) {
        self.bound_storage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(resources.storage().cloned());
    }
}

#[test]
fn an_empty_builder_reads_no_config_and_keeps_no_storage() {
    let bundle = Agent::builder().build().expect("an empty agent builds");
    // `~/.lulu/config.yaml` may select a model and providers; the builder
    // never reads it.
    assert!(bundle.config.model.is_none());
    assert!(bundle.config.providers.is_empty());
    assert!(bundle.model.is_none());
    assert!(bundle.storage().is_none());
    assert_eq!(bundle.capability_count(), 0);

    // Nor does `build_agent` given no config.
    let options = build_agent(crate::BuildAgentOptions::default()).expect("the agent builds");
    assert!(options.config.model.is_none());
    assert!(options.config.providers.is_empty());
}

/// The step limit of a turn comes from the config (`agent.max_iterations`)
/// the clients pass in, and is the runner's default where it is unset.
#[test]
fn the_configs_step_limit_reaches_the_runner() {
    let default = Agent::builder().build().expect("the agent builds");
    assert_eq!(
        default.runner.max_iterations(),
        crate::runtime::DEFAULT_MAX_ITERATIONS
    );

    let mut config = config::Config::default();
    config.agent.max_iterations = Some(37);
    let set = build_agent(crate::BuildAgentOptions {
        config: Some(config),
        ..crate::BuildAgentOptions::default()
    })
    .expect("the agent builds");
    assert_eq!(set.runner.max_iterations(), 37);
}

#[test]
fn storage_reaches_every_capability_and_the_bundle() {
    let root = tempfile::tempdir().expect("a storage root");
    let cap = ToolCap::new("tools", "look");
    let bundle = Agent::builder()
        .capability_arc(cap.clone())
        .storage_dir(root.path())
        .build()
        .expect("the agent builds");
    let storage = StorageDirs::at(root.path());
    assert_eq!(bundle.storage(), Some(&storage));
    assert_eq!(cap.bound_storage(), [Some(storage)]);

    let unplaced = ToolCap::new("tools", "look");
    Agent::builder()
        .capability_arc(unplaced.clone())
        .build()
        .expect("the agent builds");
    assert_eq!(unplaced.bound_storage(), [None]);
}

#[test]
fn provider_settings_and_the_model_land_in_the_config_the_agent_runs() {
    let settings = crate::ProviderConfig {
        base_url: Some("http://127.0.0.1:9/v1".into()),
        ..crate::ProviderConfig::default()
    };
    let bundle = Agent::builder()
        .provider(model::ProviderName::openai(), settings)
        .model("openai:local-model".parse().expect("a model reference"))
        .build()
        .expect("the agent builds");
    assert_eq!(
        bundle.model.as_ref().map(ToString::to_string).as_deref(),
        Some("openai:local-model")
    );
    assert_eq!(
        bundle.config.providers[&model::ProviderName::openai()]
            .base_url
            .as_deref(),
        Some("http://127.0.0.1:9/v1")
    );
    // A later `config` replaces the whole configuration.
    let replaced = Agent::builder()
        .provider(
            model::ProviderName::openai(),
            crate::ProviderConfig::default(),
        )
        .config(config::Config::default())
        .build()
        .expect("the agent builds");
    assert!(replaced.config.providers.is_empty());
}

#[tokio::test]
async fn a_turn_runs_the_callers_model_capabilities_and_own_tool() {
    let ran = Arc::new(AtomicBool::new(false));
    let model = ScriptedModel::new(vec![call_turn("c1", "ping"), text_turn("pong it is")]);
    let bundle = Agent::builder()
        .model_impl(model.clone())
        .capability_arc(ToolCap::new("first", "look"))
        .capability_arc(ToolCap::new("second", "peek"))
        .tool(own_tool("ping", ran.clone()))
        .build()
        .expect("the agent builds");

    let run = bundle
        .runner
        .run(bundle.stateless_context(), "ping please", &[])
        .await
        .expect("the run finishes");

    assert!(matches!(&run.end, RunEnd::Output(text) if text == "pong it is"));
    assert!(ran.load(Ordering::SeqCst), "the own tool ran");
    // Capability tools in the order the capabilities were added, then the
    // caller's own.
    assert_eq!(model.offered()[0], ["look", "peek", "ping"]);
}

#[test]
fn an_own_tool_may_not_take_a_capabilitys_tool_name() {
    let error = Agent::builder()
        .capability_arc(ToolCap::new("tools", "look"))
        .tool(own_tool("look", Arc::new(AtomicBool::new(false))))
        .build()
        .err()
        .expect("a clashing name fails the build");
    assert!(matches!(
        error,
        BuildAgentError::ToolNameCollision { tool_name, first_capability, second_capability }
            if tool_name == "look" && first_capability == "tools" && second_capability == "agent"
    ));
}

#[test]
fn a_rebuild_keeps_storage_own_tools_and_the_callers_model() {
    let root = tempfile::tempdir().expect("a storage root");
    let model: Arc<dyn Model> = ScriptedModel::new(Vec::new());
    let bundle = Agent::builder()
        .model_impl(model.clone())
        .tool(own_tool("ping", Arc::new(AtomicBool::new(false))))
        .storage_dir(root.path())
        .build()
        .expect("the agent builds");

    let rebuilt = build_agent(build_main_agent_options(
        None,
        (*bundle.config).clone(),
        Some(&bundle),
    ))
    .expect("the rebuild builds");
    assert_eq!(rebuilt.storage(), bundle.storage());
    assert_eq!(rebuilt.own_tools()[0].def.name, "ping");
    assert!(Arc::ptr_eq(rebuilt.runner.model(), &model));

    // Selecting a model replaces the caller's.
    let selected = build_agent(build_main_agent_options(
        Some("openai:local-model".parse().expect("a model reference")),
        (*bundle.config).clone(),
        Some(&bundle),
    ))
    .expect("the rebuild builds");
    assert!(!Arc::ptr_eq(selected.runner.model(), &model));
    assert!(selected.model.is_some());
    assert_eq!(selected.own_tools().len(), 1);
}

/// A provider declared in code has no load-time check, so the builder is the
/// one that refuses a name whose protocol cannot be resolved; the legacy names
/// and any name that states its protocol build.
#[test]
fn a_provider_without_a_protocol_is_refused_at_build() {
    let groq = model::ProviderName::new("Groq").expect("a name");
    let Err(error) = Agent::builder()
        .provider(groq.clone(), crate::ProviderConfig::default())
        .build()
    else {
        panic!("`Groq` names no protocol");
    };
    assert!(matches!(
        &error,
        BuildAgentError::UnresolvedProvider { name } if name == "Groq"
    ));
    assert!(error.to_string().contains("openai-compatible"), "{error}");

    let stated = crate::ProviderConfig {
        protocol: Some(model::BackendProtocol::OpenAi),
        ..crate::ProviderConfig::default()
    };
    Agent::builder()
        .provider(groq, stated)
        .build()
        .expect("a stated protocol builds");
    Agent::builder()
        .provider(
            model::ProviderName::openai(),
            crate::ProviderConfig::default(),
        )
        .build()
        .expect("a legacy name needs none");
}

/// A key a host hands over directly lands in the config the agent runs on,
/// with no store involved.
#[test]
fn a_key_handed_over_by_the_host_is_the_providers_key() {
    use config::credentials::ExposeSecret;
    use config::credentials::SecretString;
    let groq = model::ProviderName::new("Groq").expect("a name");
    let bundle = Agent::builder()
        .provider(
            groq.clone(),
            crate::ProviderConfig {
                protocol: Some(model::BackendProtocol::OpenAi),
                ..crate::ProviderConfig::default()
            },
        )
        .provider_key(groq.clone(), SecretString::from("sk-host".to_string()))
        .build()
        .expect("the agent builds");
    assert_eq!(
        bundle.config.api_key(&groq).expect("a key").expose_secret(),
        "sk-host"
    );
}

/// Keys come from the store the client chose, for the providers the config
/// marks and no others; every rebuild fetches again from the same store.
#[test]
fn credentials_are_fetched_at_build_and_again_on_a_rebuild() {
    use config::credentials::ExposeSecret;
    use config::credentials::{CredentialStore, MemoryStore, SecretString};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Counting {
        inner: MemoryStore,
        gets: AtomicUsize,
    }
    impl CredentialStore for Counting {
        fn get(
            &self,
            account: &str,
        ) -> Result<Option<SecretString>, config::credentials::CredentialError> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            self.inner.get(account)
        }
        fn set(
            &self,
            account: &str,
            secret: &SecretString,
        ) -> Result<(), config::credentials::CredentialError> {
            self.inner.set(account, secret)
        }
        fn delete(&self, account: &str) -> Result<(), config::credentials::CredentialError> {
            self.inner.delete(account)
        }
        fn is_available(&self) -> bool {
            true
        }
    }

    let store = Arc::new(Counting {
        inner: MemoryStore::new(),
        gets: AtomicUsize::new(0),
    });
    let (groq, local) = (
        model::ProviderName::new("Groq").expect("a name"),
        model::ProviderName::new("Local").expect("a name"),
    );
    let mut cfg = config::Config::default();
    for (name, marked) in [(&groq, true), (&local, false)] {
        cfg.providers.insert(
            name.clone(),
            crate::ProviderConfig {
                protocol: Some(model::BackendProtocol::OpenAi),
                has_keyring_secret: marked,
                ..crate::ProviderConfig::default()
            },
        );
    }

    // Entered for the address the config gives the provider.
    config::credentials::store_provider_key(
        &store.inner,
        &cfg,
        &groq,
        SecretString::from("sk-keyring".to_string()),
    )
    .expect("seed the store");
    let bundle = Agent::builder()
        .config(cfg.clone())
        .credentials(store.clone())
        .build()
        .expect("the agent builds");
    assert_eq!(
        bundle
            .config
            .api_key(&groq)
            .expect("fetched")
            .expose_secret(),
        "sk-keyring"
    );
    assert!(bundle.config.api_key(&local).is_none());
    assert_eq!(
        store.gets.load(Ordering::SeqCst),
        1,
        "only the marked provider"
    );

    // A rebuild from a config that holds no keys fetches again.
    let rebuilt = build_agent(build_main_agent_options(None, cfg, Some(&bundle)))
        .expect("the rebuild builds");
    assert_eq!(
        rebuilt
            .config
            .api_key(&groq)
            .expect("fetched again")
            .expose_secret(),
        "sk-keyring"
    );
    assert_eq!(store.gets.load(Ordering::SeqCst), 2);

    // Without a store nothing is fetched and the keys the config holds stay.
    let plain = Agent::builder()
        .config(bundle.config.as_ref().clone())
        .build()
        .expect("the agent builds");
    assert_eq!(
        plain.config.api_key(&groq).expect("kept").expose_secret(),
        "sk-keyring"
    );
    assert_eq!(store.gets.load(Ordering::SeqCst), 2);
}

/// An explicit key from the host beats the keyring's for a provider the config
/// marks: held key, then keyring, then environment.
#[test]
fn an_explicit_key_beats_the_keyrings() {
    use config::credentials::{ExposeSecret, MemoryStore, SecretString};
    let store = Arc::new(MemoryStore::new());
    let groq = model::ProviderName::new("Groq").expect("a name");
    let section = crate::ProviderConfig {
        protocol: Some(model::BackendProtocol::OpenAi),
        has_keyring_secret: true,
        ..crate::ProviderConfig::default()
    };
    let mut cfg = config::Config::default();
    cfg.providers.insert(groq.clone(), section.clone());
    config::credentials::store_provider_key(
        store.as_ref(),
        &cfg,
        &groq,
        SecretString::from("sk-keyring".to_string()),
    )
    .expect("seed the store");
    let bundle = Agent::builder()
        .provider(groq.clone(), section)
        .credentials(store)
        .provider_key(groq.clone(), SecretString::from("sk-explicit".to_string()))
        .build()
        .expect("the agent builds");
    assert_eq!(
        bundle.config.api_key(&groq).expect("a key").expose_secret(),
        "sk-explicit"
    );
}

/// A key the keyring holds for another address, or in no format lulu writes, is
/// not handed to the agent: the host builds with no key for that provider.
#[test]
fn a_key_entered_for_another_address_is_not_fetched_at_build() {
    use config::credentials::{CredentialStore, MemoryStore, SecretString};
    let groq = model::ProviderName::new("Groq").expect("a name");
    let section = |base_url: &str| crate::ProviderConfig {
        protocol: Some(model::BackendProtocol::OpenAi),
        base_url: Some(base_url.to_string()),
        has_keyring_secret: true,
        ..crate::ProviderConfig::default()
    };
    let mut entered = config::Config::default();
    entered
        .providers
        .insert(groq.clone(), section("https://a.example/v1"));
    let build = |store: Arc<MemoryStore>| {
        Agent::builder()
            .provider(groq.clone(), section("https://b.example/v1"))
            .credentials(store)
            .build()
            .expect("the agent builds")
    };

    let elsewhere = Arc::new(MemoryStore::new());
    config::credentials::store_provider_key(
        elsewhere.as_ref(),
        &entered,
        &groq,
        SecretString::from("sk-a".to_string()),
    )
    .expect("seed the store");
    assert!(build(elsewhere).config.api_key(&groq).is_none());

    let bare = Arc::new(MemoryStore::new());
    bare.set("provider:Groq", &SecretString::from("sk-bare".to_string()))
        .expect("seed the store");
    assert!(build(bare).config.api_key(&groq).is_none());
}
