//! The clouds' per-model thinking control: Anthropic's and
//! `OpenRouter`'s recorded model lists, read through a loopback server the
//! way a model switch reads them, decide which model is written the
//! thinking field. A model that lists the capability gets it; one that does
//! not, one not listed, and one whose list was never read send today's
//! request. The lists are fixtures built from the providers' published
//! shapes (`tests/fixtures/engines/`), so no test goes to the network.

use futures::StreamExt;
use model::{
    BackendProtocol, CompletionRequest, Engine, EngineChoice, Message, Model, Reasoning, ToolChoice,
};
use secrecy::SecretString;
use serde_json::{json, Value};

use super::tier1_tests::fixture;
use super::tier2_tests::{serve, Requests};
use crate::anthropic::AnthropicModel;
use crate::engine::{ensure_detected, read_engine_limits, remember_engine};
use crate::{AnthropicProvider, OpenAIProvider};

const HAIKU: &str = "claude-haiku-4-5-20251001";
const OPUS: &str = "claude-opus-5-5";

const OPENAI_SSE: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

const ANTHROPIC_SSE: &str = concat!(
    "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

fn request(reasoning: Option<Reasoning>) -> CompletionRequest {
    CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        reasoning,
        max_tokens: Some(8_192),
        tool_choice: ToolChoice::Auto,
    }
}

/// The JSON bodies the server received at `path`, in order.
fn bodies_at(requests: &Requests, path: &str) -> Vec<Value> {
    requests
        .lock()
        .expect("requests")
        .iter()
        .filter(|request| request.split_whitespace().nth(1) == Some(path))
        .map(|request| {
            let body = request.split_once("\r\n\r\n").map_or("", |(_, body)| body);
            serde_json::from_str(body).unwrap_or_else(|error| panic!("{path}: {error}"))
        })
        .collect()
}

/// The one body `model` sends for `reasoning` to `path`.
async fn sent(
    model: &dyn Model,
    requests: &Requests,
    path: &str,
    reasoning: Option<Reasoning>,
) -> Value {
    let before = bodies_at(requests, path).len();
    let events: Vec<_> = model.stream(request(reasoning)).collect().await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let mut bodies = bodies_at(requests, path);
    assert_eq!(bodies.len(), before + 1, "one request, no retry");
    bodies.remove(before)
}

fn without_thinking(body: &Value) -> Value {
    let mut plain = body.clone();
    if let Some(object) = plain.as_object_mut() {
        object.remove("thinking");
        object.remove("reasoning");
    }
    plain
}

/// Anthropic: its model list says Haiku 4.5 takes the `enabled` thinking
/// type and Opus 5.5 does not (it thinks always, and answers 400 to a
/// `disabled` or `enabled` field). Once the list is read, Haiku is told to
/// stop thinking and how much it may use; Opus gets today's request.
#[tokio::test]
async fn anthropic_writes_the_field_only_for_a_model_that_lists_the_capability() {
    let cloud = AnthropicCloud::serve().await;
    unknown_before_the_list_is_read(&cloud).await;

    for id in [HAIKU, OPUS] {
        read_engine_limits(BackendProtocol::Anthropic, &cloud.base, &cloud.key, id)
            .await
            .expect("listed on the first page");
    }

    let haiku = cloud.model(HAIKU);
    haiku_is_told_to_stop_and_how_much_it_may_use(&cloud, &haiku).await;
    sonnet_keeps_its_effort_control(&cloud).await;
    opus_and_an_unlisted_model_get_todays_request(&cloud).await;
    the_published_effort_levels(&cloud, &haiku).await;
}

/// The loopback Anthropic cloud the test reads its model list from and
/// sends its requests to, detected as the official cloud.
struct AnthropicCloud {
    base: String,
    key: SecretString,
    requests: Requests,
}

impl AnthropicCloud {
    async fn serve() -> Self {
        let key = SecretString::from("k");
        let (base, requests) = serve(
            vec![
                ("/v1/models", fixture("anthropic/models.json")),
                ("/v1/messages", ANTHROPIC_SSE.to_string()),
            ],
            "",
        )
        .await;
        ensure_detected(
            BackendProtocol::Anthropic,
            &base,
            &key,
            EngineChoice::Auto,
            true,
        )
        .await;
        Self {
            base,
            key,
            requests,
        }
    }

    fn model(&self, id: &str) -> AnthropicModel {
        AnthropicProvider::with_base_url_and_official_cloud(&self.base, "k", true).model(id)
    }

    /// The one body `model` sends for `reasoning` (see [`sent`]).
    async fn sent(&self, model: &AnthropicModel, reasoning: Option<Reasoning>) -> Value {
        sent(model, &self.requests, "/v1/messages", reasoning).await
    }
}

/// The list has not been read: both models are unknown, today's request.
async fn unknown_before_the_list_is_read(cloud: &AnthropicCloud) {
    for id in [HAIKU, OPUS] {
        assert!(
            !cloud.model(id).engine_profile().thinking.has_off_switch(),
            "{id}"
        );
        for reasoning in [Reasoning::Off, Reasoning::capped(4_096)] {
            let body = cloud.sent(&cloud.model(id), Some(reasoning)).await;
            assert!(
                body.get("thinking").is_none(),
                "{id} before the read: {body}"
            );
        }
    }
}

/// Haiku lists the `enabled` type: it can be told to stop, and how much it
/// may think.
async fn haiku_is_told_to_stop_and_how_much_it_may_use(
    cloud: &AnthropicCloud,
    haiku: &AnthropicModel,
) {
    let profile = haiku.engine_profile();
    assert!(profile.thinking.has_off_switch());
    assert_eq!(profile.thinking.token_limit.value(), Some(true));
    assert_eq!(
        profile.thinking.off.source(),
        model::FactSource::Documented,
        "the API's published answer, not a live run"
    );
    let off = cloud.sent(haiku, Some(Reasoning::Off)).await;
    assert_eq!(off["thinking"], json!({"type": "disabled"}));
    assert!(off.get("output_config").is_none(), "no effort with it");
    let capped = cloud.sent(haiku, Some(Reasoning::capped(4_096))).await;
    assert_eq!(
        capped["thinking"],
        json!({"type": "enabled", "budget_tokens": 4_096})
    );
    // Never under the API's minimum or at `max_tokens`: today's request.
    for tokens in [10, 9_000] {
        let body = cloud.sent(haiku, Some(Reasoning::capped(tokens))).await;
        assert!(body.get("thinking").is_none(), "{tokens}: {body}");
    }
    // An effort level is today's `output_config.effort`, and no thinking.
    let effort = cloud
        .sent(haiku, Some(Reasoning::Effort("low".into())))
        .await;
    assert!(effort.get("thinking").is_none());
}

/// Sonnet lists an effort control.
async fn sonnet_keeps_its_effort_control(cloud: &AnthropicCloud) {
    // A model that lists an effort control keeps it as its knob: it can be
    // told to stop thinking, but takes no cap, so a `Capped` request is
    // today's and its effort level is sent as before.
    let sonnet = cloud.model("claude-sonnet-4-6");
    read_engine_limits(
        BackendProtocol::Anthropic,
        &cloud.base,
        &cloud.key,
        "claude-sonnet-4-6",
    )
    .await
    .expect("listed");
    let profile = sonnet.engine_profile();
    assert!(profile.thinking.has_off_switch());
    assert_eq!(profile.thinking.token_limit.value(), Some(false));
    let off = cloud.sent(&sonnet, Some(Reasoning::Off)).await;
    assert_eq!(off["thinking"], json!({"type": "disabled"}));
    let baseline = cloud.sent(&sonnet, None).await;
    let capped = cloud.sent(&sonnet, Some(Reasoning::capped(4_096))).await;
    assert_eq!(capped, baseline);
    let effort = cloud
        .sent(&sonnet, Some(Reasoning::Effort("high".into())))
        .await;
    assert_eq!(effort["output_config"], json!({"effort": "high"}));
    assert!(effort.get("thinking").is_none());
}

/// Opus lists neither, and another model is not listed.
async fn opus_and_an_unlisted_model_get_todays_request(cloud: &AnthropicCloud) {
    let opus = cloud.model(OPUS);
    let profile = opus.engine_profile();
    assert!(!profile.thinking.has_off_switch());
    assert_eq!(profile.thinking.token_limit.value(), Some(false));
    let baseline = cloud.sent(&opus, None).await;
    for reasoning in [Reasoning::Off, Reasoning::capped(4_096)] {
        let body = cloud.sent(&opus, Some(reasoning.clone())).await;
        assert_eq!(body, baseline, "{reasoning:?}: today's request");
    }
    // A model the list does not name, and one on another endpoint, stay as
    // they were.
    let unlisted = cloud.model("claude-unlisted");
    assert!(!unlisted.engine_profile().thinking.has_off_switch());
    let body = cloud.sent(&unlisted, Some(Reasoning::Off)).await;
    assert!(body.get("thinking").is_none());
}

/// What the list says of effort levels.
async fn the_published_effort_levels(cloud: &AnthropicCloud, haiku: &AnthropicModel) {
    // The effort levels the list published, per model: all five for
    // the models that list them, none for Haiku (which lists effort as
    // unsupported, so it is sent no level), and nothing known for a model
    // the list does not name.
    let levels =
        |id: &str| crate::engine::listed_effort_levels(BackendProtocol::Anthropic, &cloud.base, id);
    let all = vec!["low", "medium", "high", "xhigh", "max"];
    assert_eq!(levels("claude-sonnet-4-6"), Some(all.clone()));
    assert_eq!(levels(OPUS), Some(all));
    assert_eq!(levels(HAIKU), Some(Vec::new()));
    assert_eq!(levels("claude-unlisted"), None);
    let haiku_effort = cloud
        .sent(haiku, Some(Reasoning::Effort("low".into())))
        .await;
    assert!(
        haiku_effort.get("output_config").is_none(),
        "a model that takes no effort is sent none: {haiku_effort}"
    );
}

/// A rejection of the field naming it is retried once without it, so
/// a model list that was wrong costs one extra request, not the turn.
#[tokio::test]
async fn a_rejected_cloud_thinking_field_is_retried_once_without_it() {
    let (root, mut seen) = crate::http::serve_scripted(vec![
        (
            400,
            "application/json",
            json!({"error": {"message": "thinking: disabled is not supported for this model"}})
                .to_string(),
        ),
        (200, "text/event-stream", ANTHROPIC_SSE.to_string()),
    ])
    .await;
    let base = format!("{root}/cloud-thinking-retry");
    remember_engine(BackendProtocol::Anthropic, &base, Engine::Anthropic);
    super::listed_thinking::remember_list(
        BackendProtocol::Anthropic,
        &base,
        &serde_json::from_str(&fixture("anthropic/models.json")).expect("the recorded list"),
        super::listed_thinking::anthropic_thinking,
    );
    let model = AnthropicProvider::with_base_url(&base, "k").model(HAIKU);
    let events: Vec<_> = model
        .stream(request(Some(Reasoning::Off)))
        .collect::<Vec<_>>()
        .await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(serde_json::from_str::<Value>(&body).expect("a JSON body"));
    }
    assert_eq!(bodies.len(), 2, "one retry");
    assert_eq!(bodies[0]["thinking"], json!({"type": "disabled"}));
    assert!(bodies[1].get("thinking").is_none());
}

/// `OpenRouter`: its catalog lists a `reasoning` object per model. A model
/// whose reasoning is optional is told `reasoning: {enabled: false}`; one
/// whose reasoning is mandatory, and one with no `reasoning` object, get
/// today's request. No cap is ever written, the object lists none.
#[tokio::test]
async fn openrouter_writes_the_field_only_for_a_model_that_lists_the_capability() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            (
                "/api/v1/models",
                fixture("openrouter/models-reasoning.json"),
            ),
            ("/api/v1/chat/completions", OPENAI_SSE.to_string()),
        ],
        "",
    )
    .await;
    let base = format!("{root}/api/v1");
    remember_engine(BackendProtocol::OpenAi, &base, Engine::OpenRouter);
    let model = |id: &str| OpenAIProvider::with_base_url(&base, "k").model(id);
    let path = "/api/v1/chat/completions";

    // Before the catalog is read: today's request.
    let optional = "anthropic/claude-haiku-4.5";
    assert!(!model(optional).engine_profile().thinking.has_off_switch());
    let before = sent(&model(optional), &requests, path, Some(Reasoning::Off)).await;
    assert!(before.get("reasoning").is_none(), "{before}");

    // Reading one model's limits reads the catalog, whether or not the
    // endpoints answer (they do not here).
    read_engine_limits(BackendProtocol::OpenAi, &base, &key, optional).await;
    assert_eq!(
        requests
            .lock()
            .expect("requests")
            .iter()
            .filter(|request| request.split_whitespace().nth(1) == Some("/api/v1/models"))
            .count(),
        1
    );
    assert!(model(optional).engine_profile().thinking.has_off_switch());
    let off = sent(&model(optional), &requests, path, Some(Reasoning::Off)).await;
    assert_eq!(off["reasoning"], json!({"enabled": false}));
    assert!(off.get("reasoning_effort").is_none());
    for reasoning in [Reasoning::capped(2_048), Reasoning::Effort("high".into())] {
        let body = sent(&model(optional), &requests, path, Some(reasoning.clone())).await;
        assert!(body.get("reasoning").is_none(), "{reasoning:?}: {body}");
    }

    // The catalog was read for every model in it: the others need no second
    // read, and none of them takes the field.
    for id in ["deepseek/deepseek-r1", "openai/gpt-4"] {
        read_engine_limits(BackendProtocol::OpenAi, &base, &key, id).await;
        assert!(
            !model(id).engine_profile().thinking.has_off_switch(),
            "{id}"
        );
        let baseline = sent(&model(id), &requests, path, None).await;
        let body = sent(&model(id), &requests, path, Some(Reasoning::Off)).await;
        assert_eq!(body, baseline, "{id}: today's request");
        assert!(body.get("reasoning").is_none(), "{id}");
    }
    assert_eq!(
        super::listed_thinking::listed(BackendProtocol::OpenAi, &base, "deepseek/deepseek-r1")
            .map(|control| control.off),
        Some(model::Fact::Documented(false)),
        "mandatory reasoning is a documented no"
    );
    // The effort levels it published: the three Haiku lists, none for
    // the model whose list is empty, nothing known for one with no reasoning
    // object. Haiku is moved from `xhigh` to its `high`, `deepseek-r1` is sent
    // no level.
    let levels = |id: &str| crate::engine::listed_effort_levels(BackendProtocol::OpenAi, &base, id);
    assert_eq!(levels(optional), Some(vec!["low", "medium", "high"]));
    assert_eq!(levels("deepseek/deepseek-r1"), Some(Vec::new()));
    assert_eq!(levels("openai/gpt-4"), None);
    let moved = sent(
        &model(optional),
        &requests,
        path,
        Some(Reasoning::Effort("xhigh".into())),
    )
    .await;
    assert_eq!(moved["reasoning_effort"], "high");
    let none = sent(
        &model("deepseek/deepseek-r1"),
        &requests,
        path,
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert!(none.get("reasoning_effort").is_none(), "{none}");

    // A model the catalog does not name does not read it again.
    read_engine_limits(BackendProtocol::OpenAi, &base, &key, "nobody/unlisted").await;
    assert_eq!(
        requests
            .lock()
            .expect("requests")
            .iter()
            .filter(|request| request.split_whitespace().nth(1) == Some("/api/v1/models"))
            .count(),
        1,
        "the catalog is read once per endpoint"
    );
    assert_eq!(without_thinking(&off), without_thinking(&before));
}

/// LM Studio: its list publishes `capabilities.reasoning.allowed_options`
/// per model. A model that lists levels takes those; `off` and `on` are another
/// field's values (the native API's `reasoning`), so a model whose options are
/// only those is unknown (what the OpenAI-compatible endpoint does with
/// `reasoning_effort` for it is not recorded), so it is offered and sent no
/// effort until the person declares levels; a model with no reasoning options (an embedding) is unknown. The
/// key is the model's `key`, and each loaded instance's id too.
#[tokio::test]
async fn lm_studio_publishes_the_effort_levels_per_model() {
    let key = SecretString::from("k");
    let list = json!({
        "models": [
            {
                "key": "openai/gpt-oss-20b",
                "type": "llm",
                "loaded_instances": [{"id": "gpt-oss-instance", "config": {"context_length": 8192}}],
                "max_context_length": 131_072,
                "capabilities": {"reasoning": {"allowed_options": ["low", "medium", "high"], "default": "medium"}}
            },
            {
                "key": "google/gemma-4-26b-a4b",
                "type": "llm",
                "loaded_instances": [],
                "max_context_length": 262_144,
                "capabilities": {"reasoning": {"allowed_options": ["off", "on"], "default": "on"}}
            },
            {"key": "embed", "type": "embedding", "loaded_instances": [], "capabilities": null}
        ]
    })
    .to_string();
    let (root, requests) = serve(
        vec![
            ("/api/v1/models", list),
            ("/v1/chat/completions", OPENAI_SSE.to_string()),
        ],
        "",
    )
    .await;
    let base = format!("{root}/v1");
    remember_engine(BackendProtocol::OpenAi, &base, Engine::LmStudio);
    read_engine_limits(BackendProtocol::OpenAi, &base, &key, "openai/gpt-oss-20b").await;
    let levels = |id: &str| crate::engine::listed_effort_levels(BackendProtocol::OpenAi, &base, id);
    assert_eq!(
        levels("openai/gpt-oss-20b"),
        Some(vec!["low", "medium", "high"])
    );
    assert_eq!(levels("gpt-oss-instance"), levels("openai/gpt-oss-20b"));
    assert_eq!(levels("google/gemma-4-26b-a4b"), None);
    assert_eq!(levels("embed"), None);
    assert_eq!(levels("not-listed"), None);

    // What is sent: a listed model is moved to a level it takes; the off/on
    // model is unknown, so it is sent no effort at all (nothing backs one).
    let model = |id: &str| OpenAIProvider::with_base_url(&base, "k").model(id);
    let path = "/v1/chat/completions";
    let moved = sent(
        &model("openai/gpt-oss-20b"),
        &requests,
        path,
        Some(Reasoning::Effort("xhigh".into())),
    )
    .await;
    assert_eq!(moved["reasoning_effort"], "high");
    let untouched = sent(
        &model("google/gemma-4-26b-a4b"),
        &requests,
        path,
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert!(untouched.get("reasoning_effort").is_none(), "{untouched}");
}

/// The list as LM Studio's docs print it (`api-v1-models.json`, verbatim): the
/// `off`/`on` and `on` models are unknown, the embedding has no options.
#[test]
fn the_recorded_lm_studio_list_gives_no_effort_levels() {
    let list: Value = serde_json::from_str(&fixture("lmstudio/api-v1-models.json")).expect("list");
    let base = "http://127.0.0.1:9/lmstudio-recorded";
    super::effort_levels::remember_lm_studio_list(BackendProtocol::OpenAi, base, &list);
    for id in [
        "google/gemma-4-26b-a4b",
        "deepseek-r1",
        "text-embedding-nomic-embed-text-v1.5-embedding",
    ] {
        assert_eq!(
            crate::engine::listed_effort_levels(BackendProtocol::OpenAi, base, id),
            None,
            "{id}"
        );
    }
}

/// `OpenAI`'s model list publishes no capability, so its models stay unknown
/// whatever is read: today's request for every instruction.
#[tokio::test]
async fn openai_publishes_no_capability_so_its_models_keep_todays_request() {
    let key = SecretString::from("k");
    let (base, requests) = serve(
        vec![
            ("/v1/models", fixture("openai/models.json")),
            ("/v1/chat/completions", OPENAI_SSE.to_string()),
        ],
        "",
    )
    .await;
    let base = format!("{base}/v1");
    remember_engine(BackendProtocol::OpenAi, &base, Engine::OpenAi);
    read_engine_limits(BackendProtocol::OpenAi, &base, &key, "gpt-6-astra").await;
    let model = OpenAIProvider::with_base_url(&base, "k").model("gpt-6-astra");
    assert!(!model.engine_profile().thinking.has_off_switch());
    let path = "/v1/chat/completions";
    let baseline = sent(&model, &requests, path, None).await;
    for reasoning in [Reasoning::Off, Reasoning::capped(2_048)] {
        let body = sent(&model, &requests, path, Some(reasoning.clone())).await;
        assert_eq!(body, baseline, "{reasoning:?}");
    }
}

/// Anthropic's list holds dated ids only, so a model typed by its alias
/// (`claude-sonnet-4-5`) is not in it. The adapter then asks for that one model
/// (`GET /v1/models/{id}`, which answers an alias with the dated model it
/// stands for) and keeps the answer under the id that was typed, so the alias
/// gets its levels and thinking control like a dated id, not none for good.
#[tokio::test]
async fn an_anthropic_alias_is_read_from_its_own_model_entry() {
    let key = SecretString::from("k");
    let list: Value = serde_json::from_str(&fixture("anthropic/models.json")).expect("list");
    let mut entry = list["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == "claude-sonnet-4-6"))
        .cloned()
        .expect("the Sonnet entry");
    entry["id"] = json!("claude-sonnet-4-5-20260101");
    let (base, requests) = serve(
        vec![
            ("/v1/models", fixture("anthropic/models.json")),
            ("/v1/models/claude-sonnet-4-5", entry.to_string()),
            ("/v1/messages", ANTHROPIC_SSE.to_string()),
        ],
        "",
    )
    .await;
    ensure_detected(
        BackendProtocol::Anthropic,
        &base,
        &key,
        EngineChoice::Auto,
        true,
    )
    .await;
    let alias = "claude-sonnet-4-5";
    assert_eq!(
        crate::engine::listed_effort_levels(BackendProtocol::Anthropic, &base, alias),
        None,
        "not read yet"
    );
    read_engine_limits(BackendProtocol::Anthropic, &base, &key, alias)
        .await
        .expect("the alias resolves to a model with limits");
    assert_eq!(
        crate::engine::listed_effort_levels(BackendProtocol::Anthropic, &base, alias),
        Some(vec!["low", "medium", "high", "xhigh", "max"])
    );
    let model = AnthropicProvider::with_base_url_and_official_cloud(&base, "k", true).model(alias);
    assert!(model.engine_profile().thinking.has_off_switch());
    assert!(requests
        .lock()
        .expect("requests")
        .iter()
        .any(|request| request.split_whitespace().nth(1) == Some("/v1/models/claude-sonnet-4-5")));

    // An id that is not a plain model id never goes into a URL path.
    read_engine_limits(BackendProtocol::Anthropic, &base, &key, "a/b?c").await;
    assert!(!requests
        .lock()
        .expect("requests")
        .iter()
        .any(|request| request.contains("a/b")));
}

/// llama.cpp: `/props` publishes the loaded model's levels in
/// `chat_template_caps`, read with the window and kept under the model the
/// requests name. The recorded answers: ornith's Qwen-style template reads no
/// level (`[]`, not supported), so it takes none, whatever the person
/// declared; gpt-oss's harmony template lists every level llama.cpp probes,
/// which says it reads a level and not which (it was trained on three), so
/// the person's declaration applies. Over Messages the converter drops the
/// level, so no level is offered or sent there.
#[tokio::test]
async fn llama_cpp_publishes_the_effort_levels_in_props() {
    use crate::engine::{effort_levels_of, listed_effort_levels, EffortLevels};
    let key = SecretString::from("k");
    let declared = ["low", "medium", "high"].map(String::from).to_vec();
    let served = |props: String| async move {
        let (root, requests) = serve(
            vec![
                ("/props", props),
                ("/v1/models", fixture("llamacpp/models.json")),
                ("/v1/chat/completions", OPENAI_SSE.to_string()),
            ],
            "",
        )
        .await;
        let base = format!("{root}/v1");
        remember_engine(BackendProtocol::OpenAi, &base, Engine::LlamaCpp);
        (base, requests)
    };
    let levels_of = |base: &str, model: &str, declared: &[String]| {
        effort_levels_of(
            BackendProtocol::OpenAi,
            base,
            model,
            Some(Engine::LlamaCpp),
            declared,
        )
    };

    let (ornith, requests) = served(fixture("llamacpp/props.json")).await;
    read_engine_limits(BackendProtocol::OpenAi, &ornith, &key, "ornith-1.5-35b").await;
    assert_eq!(
        listed_effort_levels(BackendProtocol::OpenAi, &ornith, "ornith-1.5-35b"),
        Some(Vec::new())
    );
    assert_eq!(
        levels_of(&ornith, "ornith-1.5-35b", &declared),
        EffortLevels::Unsupported
    );
    let model = OpenAIProvider::with_base_url(&ornith, "k")
        .model("ornith-1.5-35b")
        .with_declared_effort_levels(declared.clone());
    let body = sent(
        &model,
        &requests,
        "/v1/chat/completions",
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert!(body.get("reasoning_effort").is_none(), "{body}");

    let (gpt_oss, requests) = served(fixture("llamacpp/props-gpt-oss.json")).await;
    read_engine_limits(BackendProtocol::OpenAi, &gpt_oss, &key, "gpt-oss-20b").await;
    assert_eq!(
        listed_effort_levels(BackendProtocol::OpenAi, &gpt_oss, "gpt-oss-20b"),
        None,
        "a list of every level probed is no answer"
    );
    assert_eq!(
        levels_of(&gpt_oss, "gpt-oss-20b", &[]),
        EffortLevels::Unknown
    );
    assert_eq!(
        levels_of(&gpt_oss, "gpt-oss-20b", &declared),
        EffortLevels::Levels(vec!["low", "medium", "high"])
    );
    let model = OpenAIProvider::with_base_url(&gpt_oss, "k")
        .model("gpt-oss-20b")
        .with_declared_effort_levels(declared.clone());
    let body = sent(
        &model,
        &requests,
        "/v1/chat/completions",
        Some(Reasoning::Effort("xhigh".into())),
    )
    .await;
    assert_eq!(body["reasoning_effort"], "high", "{body}");

    // A template that tells its levels apart publishes them, and they win
    // over the declaration, as every engine's list does.
    let mut props: Value = serde_json::from_str(&fixture("llamacpp/props-gpt-oss.json")).unwrap();
    props["chat_template_caps"]["reasoning_effort_levels"] = json!(["low", "medium", "high"]);
    let (telling, _) = served(props.to_string()).await;
    read_engine_limits(BackendProtocol::OpenAi, &telling, &key, "gpt-oss-20b").await;
    assert_eq!(
        levels_of(&telling, "gpt-oss-20b", &["high".to_string()]),
        EffortLevels::Levels(vec!["low", "medium", "high"])
    );

    // Over Messages the level is dropped: none is offered, declared or not,
    // and the list is not kept for that protocol.
    let (messages, _) = serve(vec![("/props", fixture("llamacpp/props-gpt-oss.json"))], "").await;
    remember_engine(BackendProtocol::Anthropic, &messages, Engine::LlamaCpp);
    read_engine_limits(BackendProtocol::Anthropic, &messages, &key, "gpt-oss-20b").await;
    assert_eq!(
        listed_effort_levels(BackendProtocol::Anthropic, &messages, "gpt-oss-20b"),
        None
    );
    assert_eq!(
        effort_levels_of(
            BackendProtocol::Anthropic,
            &messages,
            "gpt-oss-20b",
            Some(Engine::LlamaCpp),
            &declared,
        ),
        EffortLevels::Unsupported
    );
}

/// llama.cpp in router mode: the levels come from the answer that names the
/// model's window (`/props?model=`), never from the router's own bare
/// `/props`, which has no model behind it and reads 0. A model the router
/// does not answer for keeps nothing.
#[tokio::test]
async fn llama_cpps_router_props_are_not_kept_as_a_models_levels() {
    use crate::engine::listed_effort_levels;
    let key = SecretString::from("k");
    let router = json!({
        "default_generation_settings": {"n_ctx": 0},
        "chat_template_caps": {
            "supports_reasoning_effort": true,
            "reasoning_effort_levels": ["low", "high"],
        },
    })
    .to_string();
    let (root, _) = serve(
        vec![
            (
                "/props?model=ornith-1.5-35b",
                fixture("llamacpp/props.json"),
            ),
            ("/props", router),
            ("/v1/models", fixture("llamacpp/models.json")),
        ],
        "",
    )
    .await;
    let base = format!("{root}/v1");
    remember_engine(BackendProtocol::OpenAi, &base, Engine::LlamaCpp);
    read_engine_limits(BackendProtocol::OpenAi, &base, &key, "ornith-1.5-35b").await;
    assert_eq!(
        listed_effort_levels(BackendProtocol::OpenAi, &base, "ornith-1.5-35b"),
        Some(Vec::new())
    );
    read_engine_limits(BackendProtocol::OpenAi, &base, &key, "not-loaded").await;
    assert_eq!(
        listed_effort_levels(BackendProtocol::OpenAi, &base, "not-loaded"),
        None
    );
}
