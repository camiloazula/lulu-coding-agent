//! Engine adapters: what lulu knows about a server beyond the generic
//! reading (`docs/design/engines.md`, "`model::Engine` and the adapters").
//!
//! An adapter reads a model's limits from the engine's own endpoint, where
//! the enforced window lives, and names the endpoint that counts a whole
//! request. Each answer is judged by its shape; a missing or unreadable one
//! leaves the generic reading in place. The official clouds and the gateways
//! keep their knowledge in [`super::cloud`] and [`super::gateway`].

use std::sync::Mutex;
use std::time::Duration;

use model::{BackendProtocol, Engine, LimitSource, ModelLimits};
use reqwest::header::HeaderMap;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{json, Value};

use super::{cloud, gateway, listed_thinking};

/// How long one adapter or detection request may take: both run in the
/// background, and the first turn after a load waits for them no longer than
/// this (the agent's `FIRST_READING_WAIT` is the same two seconds).
const ADAPTER_TIMEOUT: Duration = Duration::from_secs(2);

/// The most pages of an Anthropic-shaped model list read to find one model.
const MAX_LIST_PAGES: usize = 5;

/// One request lulu sent to a server and what came back, kept when the
/// server records (`lulu engine check --record`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub method: &'static str,
    /// The path under the server's root, with its query.
    pub path: String,
    pub status: u16,
    pub body: String,
}

/// A server's root (its `base_url` without `/v1`), the protocol lulu speaks
/// to it, and the key to reach it.
pub(crate) struct Server<'a> {
    root: String,
    provider: BackendProtocol,
    api_key: Option<&'a SecretString>,
    client: reqwest::Client,
    log: Option<Mutex<Vec<Exchange>>>,
    /// The endpoint to keep the thinking control a cloud model list publishes
    /// under, when the caller wants it kept ([`Server::remembering_thinking`]).
    thinking_at: Option<String>,
}

impl<'a> Server<'a> {
    pub(crate) fn new(
        provider: BackendProtocol,
        base_url: &str,
        api_key: Option<&'a SecretString>,
    ) -> Self {
        let root = base_url
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            .trim_end_matches('/')
            .to_string();
        Self {
            root,
            provider,
            api_key,
            client: crate::http::build_client(),
            log: None,
            thinking_at: None,
        }
    }

    /// The same server, keeping under `endpoint` (its `base_url`, the key the
    /// models look it up by) what a cloud's model list publishes about each
    /// model's thinking (`listed_thinking`) whenever a limits reading fetches it.
    pub(crate) fn remembering_thinking(mut self, endpoint: &str) -> Self {
        self.thinking_at = Some(endpoint.to_string());
        self
    }

    /// Keep what `list` publishes about each model's thinking, read with
    /// `read`, when this server was asked to ([`Server::remembering_thinking`]).
    fn keep_thinking(&self, list: &Value, read: fn(&Value) -> Option<model::ThinkingControl>) {
        if let Some(endpoint) = &self.thinking_at {
            listed_thinking::remember_list(self.provider, endpoint, list, read);
        }
    }

    /// Keep the effort levels `list` publishes for each model, read with
    /// `read`, when this server was asked to ([`Server::remembering_thinking`]).
    fn keep_effort_levels(&self, list: &Value, read: fn(&Value) -> Option<Vec<&'static str>>) {
        if let Some(endpoint) = &self.thinking_at {
            super::effort_levels::remember_list(self.provider, endpoint, list, read);
        }
    }

    /// Read `OpenRouter`'s catalog for the reasoning object of each model,
    /// once per endpoint (it is large, and a model it does not name would
    /// otherwise fetch it again on every load). Nothing when this server was
    /// not asked to keep it, or the catalog does not answer in time (it is
    /// tried again at the next load).
    async fn keep_openrouter_thinking(&self) {
        let Some(endpoint) = &self.thinking_at else {
            return;
        };
        if listed_thinking::catalog_read(self.provider, endpoint) {
            return;
        }
        if let Some(catalog) = self.get_json("v1/models", &[]).await {
            listed_thinking::remember_list(
                self.provider,
                endpoint,
                &catalog,
                listed_thinking::openrouter_thinking,
            );
            super::effort_levels::remember_list(
                self.provider,
                endpoint,
                &catalog,
                super::effort_levels::openrouter_effort_levels,
            );
            listed_thinking::mark_catalog_read(self.provider, endpoint);
        }
    }

    /// Keep the effort levels LM Studio's `list` publishes for each model,
    /// when this server was asked to ([`Server::remembering_thinking`]).
    fn keep_lm_studio_effort_levels(&self, list: &Value) {
        if let Some(endpoint) = &self.thinking_at {
            super::effort_levels::remember_lm_studio_list(self.provider, endpoint, list);
        }
    }

    /// Keep the effort levels llama.cpp's `/props` publishes for its loaded
    /// model under `model`, the name the requests use, when this server was
    /// asked to ([`Server::remembering_thinking`]), replacing or forgetting
    /// what an earlier answer kept. Over Chat Completions
    /// only: the Messages converter drops the level (the engine's effort fact
    /// is per API, `thinking::seen_on`), and the list is read in the
    /// `OpenAI` protocol's names.
    fn keep_llama_cpp_effort_levels(&self, props: &Value, model: &str) {
        let Some(endpoint) = &self.thinking_at else {
            return;
        };
        if self.provider != BackendProtocol::OpenAi {
            return;
        }
        super::effort_levels::remember_llama_cpp(self.provider, endpoint, model, props);
    }

    /// Keep the thinking control and the effort levels Ollama's `/api/show`
    /// publishes for `model`, the name the requests use, when this server was
    /// asked to ([`Server::remembering_thinking`]), replacing or forgetting
    /// what an earlier answer kept. Over Chat Completions only: the control
    /// is written as `reasoning_effort`, and the levels are read in the
    /// `OpenAI` protocol's names. `version` is the server's `/api/version`,
    /// which says whether a missing `thinking` object is a signal
    /// ([`listed_thinking::ollama_thinking`]). The caller passes an answer that
    /// was read: a failed read changes nothing.
    fn keep_ollama_thinking(&self, show: &Value, version: Option<&str>, model: &str) {
        let Some(endpoint) = &self.thinking_at else {
            return;
        };
        if self.provider != BackendProtocol::OpenAi {
            return;
        }
        // An unread version with no object cannot decide: the levels are kept
        // as well as the control.
        if !listed_thinking::ollama_answer_decides(show, version) {
            return;
        }
        listed_thinking::remember_ollama(self.provider, endpoint, model, show, version);
        super::effort_levels::remember_ollama(self.provider, endpoint, model, show);
    }

    /// The same server, keeping every exchange ([`Server::exchanges`]).
    pub(crate) fn recording(mut self) -> Self {
        self.log = Some(Mutex::default());
        self
    }

    /// Every exchange so far, in order, when recording.
    pub(crate) fn exchanges(&self) -> Vec<Exchange> {
        self.log
            .as_ref()
            .map(|log| {
                log.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone()
            })
            .unwrap_or_default()
    }

    /// The key the way the provider's protocol sends it.
    fn authorized(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        authorize(self.provider, request, self.api_key)
    }

    /// Send `request` (to `path` under the root) and read the whole answer:
    /// its status, headers and body. `None` when nothing answered.
    async fn exchange(
        &self,
        method: &'static str,
        path: String,
        request: reqwest::RequestBuilder,
    ) -> Option<(u16, HeaderMap, String)> {
        let response = self.authorized(request).send().await.ok()?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response.text().await.ok()?;
        if let Some(log) = &self.log {
            log.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Exchange {
                    method,
                    path,
                    status,
                    body: body.clone(),
                });
        }
        Some((status, headers, body))
    }

    /// `GET {root}/{path}?{query}`: its status, headers and body.
    pub(crate) async fn get(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Option<(u16, HeaderMap, String)> {
        let mut url = reqwest::Url::parse(&format!("{}/{path}", self.root)).ok()?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let logged = match url.query() {
            Some(query) => format!("{path}?{query}"),
            None => path.to_string(),
        };
        let request = self.client.get(url).timeout(ADAPTER_TIMEOUT);
        self.exchange("GET", logged, request).await
    }

    /// `GET {root}/{path}?{query}` as JSON, when it answers 200 with JSON.
    pub(crate) async fn get_json(&self, path: &str, query: &[(&str, &str)]) -> Option<Value> {
        let (status, _, body) = self.get(path, query).await?;
        if status != 200 {
            return None;
        }
        serde_json::from_str(&body).ok()
    }

    /// `POST {root}/{path}` with `body`, waiting up to `timeout`: its status,
    /// headers and body.
    pub(crate) async fn post(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Option<(u16, HeaderMap, String)> {
        let request = self
            .client
            .post(format!("{}/{path}", self.root))
            .json(body)
            .timeout(timeout);
        self.exchange("POST", path.to_string(), request).await
    }

    /// `POST {root}/{path}` with `body` as JSON, when it answers 200 with JSON.
    pub(crate) async fn post_json(&self, path: &str, body: &Value) -> Option<Value> {
        let (status, _, answer) = self.post(path, body, ADAPTER_TIMEOUT).await?;
        if status != 200 {
            return None;
        }
        serde_json::from_str(&answer).ok()
    }

    /// `POST {root}/{path}` with `body`; the count the answer names.
    pub(crate) async fn count(&self, endpoint: CountEndpoint, body: &Value) -> Option<usize> {
        let (status, _, answer) = self.post(endpoint.path, body, ADAPTER_TIMEOUT).await?;
        if status != 200 {
            return None;
        }
        counted(&serde_json::from_str(&answer).ok()?, endpoint.field)
    }
}

/// Apply protocol authentication consistently. An absent or empty key sends
/// no credential; Anthropic's version header is protocol metadata, not auth.
pub(crate) fn authorize(
    provider: BackendProtocol,
    request: reqwest::RequestBuilder,
    api_key: Option<&SecretString>,
) -> reqwest::RequestBuilder {
    let request = match (
        provider,
        api_key.filter(|key| !key.expose_secret().is_empty()),
    ) {
        (BackendProtocol::Anthropic, Some(key)) => request.header("x-api-key", key.expose_secret()),
        (BackendProtocol::OpenAi, Some(key)) => request.bearer_auth(key.expose_secret()),
        (_, None) => request,
    };
    match provider {
        BackendProtocol::Anthropic => request.header("anthropic-version", "2023-06-01"),
        BackendProtocol::OpenAi => request,
    }
}

/// The count a count endpoint answers with, under `field`.
pub(crate) fn counted(answer: &Value, field: &str) -> Option<usize> {
    answer
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|tokens| usize::try_from(tokens).ok())
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[test]
    fn auth_headers_follow_the_protocol_and_only_include_a_nonempty_key() {
        let client = reqwest::Client::new();
        let empty = SecretString::from("");
        let key = SecretString::from("secret");
        let cases = [
            (BackendProtocol::OpenAi, None, None, None),
            (BackendProtocol::OpenAi, Some(&empty), None, None),
            (
                BackendProtocol::OpenAi,
                Some(&key),
                Some("Bearer secret"),
                None,
            ),
            (BackendProtocol::Anthropic, None, None, Some("2023-06-01")),
            (
                BackendProtocol::Anthropic,
                Some(&empty),
                None,
                Some("2023-06-01"),
            ),
            (
                BackendProtocol::Anthropic,
                Some(&key),
                None,
                Some("2023-06-01"),
            ),
        ];

        for (provider, api_key, authorization, version) in cases {
            let request = authorize(provider, client.get("https://example.com"), api_key)
                .build()
                .expect("build request");
            assert_eq!(
                request
                    .headers()
                    .get(reqwest::header::AUTHORIZATION)
                    .and_then(|value| value.to_str().ok()),
                authorization
            );
            assert_eq!(
                request
                    .headers()
                    .get("x-api-key")
                    .and_then(|value| value.to_str().ok()),
                (provider == BackendProtocol::Anthropic
                    && api_key.is_some_and(|key| !key.expose_secret().is_empty()))
                .then_some("secret")
            );
            assert_eq!(
                request
                    .headers()
                    .get("anthropic-version")
                    .and_then(|value| value.to_str().ok()),
                version
            );
        }
    }

    #[test]
    fn provider_sources_do_not_apply_auth_outside_the_shared_helper() {
        fn visit(
            directory: &std::path::Path,
            root: &std::path::Path,
            files: &mut Vec<std::path::PathBuf>,
        ) {
            for entry in std::fs::read_dir(directory).expect("read providers source directory") {
                let entry = entry.expect("read providers source entry");
                let kind = entry.file_type().expect("read providers source entry type");
                if kind.is_dir() {
                    visit(&entry.path(), root, files);
                } else if kind.is_file()
                    && entry
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "rs")
                {
                    let path = entry.path();
                    let relative = path.strip_prefix(root).expect("source under root");
                    if relative != std::path::Path::new("engine/adapter.rs") {
                        files.push(path);
                    }
                }
            }
        }

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        visit(&root, &root, &mut files);
        assert!(
            !files.is_empty(),
            "providers source tree contains Rust files"
        );
        for file in files {
            let source = std::fs::read_to_string(&file)
                .unwrap_or_else(|error| panic!("read {}: {error}", file.display()));
            assert!(
                !has_auth_header_write(&source),
                "{} writes provider auth outside engine/adapter.rs",
                file.display()
            );
        }
    }

    fn has_auth_header_write(source: &str) -> bool {
        let source = source.to_ascii_lowercase();
        if source.contains(concat!(".", "bearer_auth", "(")) {
            return true;
        }
        let call = concat!(".", "header", "(");
        source.match_indices(call).any(|(start, _)| {
            let args = &source[start + call.len()..];
            let first_arg = args.split_once(',').map_or(args, |(first, _)| first);
            let compact_name = first_arg
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>();
            compact_name.contains("authorization") || compact_name.contains("xapikey")
        })
    }

    #[test]
    fn auth_header_source_scan_matches_case_and_header_name_expressions() {
        assert!(has_auth_header_write(
            r#"client.header("Authorization", "Bearer key")"#
        ));
        assert!(has_auth_header_write(
            r#"client.header("X-API-Key", "key")"#
        ));
        assert!(has_auth_header_write(
            r#"client.header(HeaderName::from_static("x_api_key"), "key")"#
        ));
        assert!(!has_auth_header_write(
            r#"client.header("content-type", "application/json")"#
        ));
    }
}

/// A token count, none for a missing, zero or unreadable one.
fn token_count(value: Option<&Value>) -> Option<usize> {
    usize::try_from(value?.as_u64()?)
        .ok()
        .filter(|tokens| *tokens > 0)
}

/// `limits` with the model's training maximum beside its window.
fn with_training_max(limits: ModelLimits, training_max: Option<usize>) -> ModelLimits {
    ModelLimits {
        training_max,
        ..limits
    }
}

/// A window of `tokens` from `source`; none for a missing or zero count.
fn window(tokens: Option<&Value>, source: LimitSource) -> Option<ModelLimits> {
    token_count(tokens).map(|tokens| ModelLimits::with_window(tokens, source))
}

/// The limits `engine` reports for `model`, read from its own endpoint, if
/// it has an adapter and the endpoint answers. `local` says whether the
/// server is on a loopback or private network: a public one is asked for
/// nothing beyond its model list (`docs/design/engines.md`, "Detection"),
/// except by the clouds and gateways whose limits live in their public API.
pub(crate) async fn limits(
    engine: Engine,
    server: &Server<'_>,
    model: &str,
    local: bool,
) -> Option<ModelLimits> {
    match engine {
        // oMLX: its model list's `max_model_len` is the enforced window
        // (`get_max_context_window`), per model. (`/v1/models/status` names
        // it too, but needs the admin key.)
        Engine::Omlx => {
            let models = server.get_json("v1/models", &[]).await?;
            omlx_limits(&models, model)
        }
        // vLLM: `max_model_len`, the window it enforces (prompt and reply),
        // already shrunk to what fits in its KV memory.
        Engine::Vllm => {
            let models = server.get_json("v1/models", &[]).await?;
            served_limits(&models, model)
        }
        // SGLang: `max_model_len`, tightened on a local server by the
        // scheduler's `max_req_input_len` when its KV pool is smaller.
        Engine::Sglang => {
            let models = server.get_json("v1/models", &[]).await?;
            let limits = served_limits(&models, model)?;
            if !local {
                return Some(limits);
            }
            let info = server.get_json("server_info", &[]).await;
            Some(sglang_limits(limits, info.as_ref()))
        }
        // Splash: like oMLX, its model list's `max_model_len` is the window it
        // enforces, per model and per alias; the same list's `reasoning.efforts`
        // is the levels the model's template tells apart, kept for the
        // protocol the provider speaks.
        Engine::Splash => {
            let models = server.get_json("v1/models", &[]).await?;
            let read = match server.provider {
                BackendProtocol::OpenAi => super::effort_levels::splash_chat_effort_levels,
                BackendProtocol::Anthropic => super::effort_levels::splash_messages_effort_levels,
            };
            server.keep_effort_levels(&models, read);
            omlx_limits(&models, model)
        }
        // Anthropic: the model list names the window and the output cap, and
        // each model's thinking types and effort.
        Engine::Anthropic => {
            let models = match anthropic_list(server, model).await {
                Some(models) => models,
                // An alias is not in the list: ask for that one model.
                None => anthropic_one(server, model).await?,
            };
            server.keep_thinking(&models, listed_thinking::anthropic_thinking);
            server.keep_effort_levels(&models, super::effort_levels::anthropic_effort_levels);
            cloud::anthropic_list_limits(&models, model)
        }
        // OpenRouter: the routed endpoints' own limits, then (so the window
        // is not held up by it) the catalog's reasoning object per model.
        Engine::OpenRouter => {
            let limits = match gateway::openrouter_endpoints_path(model) {
                Some(path) => server
                    .get_json(&path, &[])
                    .await
                    .and_then(|endpoints| gateway::openrouter_limits(&endpoints)),
                None => None,
            };
            server.keep_openrouter_thinking().await;
            limits
        }
        _ if !local => None,
        // Ollama: the runtime `context_length` of a loaded model (`/api/ps`;
        // nothing before it is loaded, the training maximum is not the
        // window), and `/api/show`, which does not load the model: its
        // thinking control and effort levels are kept whether or not the
        // model is loaded, and its training maximum goes beside the window.
        // The two are asked together, so a model that is not loaded costs no
        // second round trip, and so is `/api/version`: only a server that
        // has the `thinking` field (v0.34.3) makes a missing object mean
        // something. Each has its own 2 second budget and fails soft.
        Engine::Ollama => {
            let ask = serde_json::json!({ "model": model });
            let (ps, shown, version) = tokio::join!(
                server.get_json("api/ps", &[]),
                server.post_json("api/show", &ask),
                server.get_json("api/version", &[]),
            );
            if let Some(shown) = &shown {
                let version = version
                    .as_ref()
                    .and_then(|answer| answer.get("version"))
                    .and_then(Value::as_str);
                server.keep_ollama_thinking(shown, version, model);
            }
            let limits = ollama_limits(&ps?, model)?;
            Some(with_training_max(
                limits,
                shown.as_ref().and_then(ollama_training_max),
            ))
        }
        // LM Studio: a loaded instance's `context_length`; only the
        // training maximum while nothing is loaded, labelled as such.
        Engine::LmStudio => {
            let models = server.get_json("api/v1/models", &[]).await?;
            server.keep_lm_studio_effort_levels(&models);
            lm_studio_limits(&models, model)
        }
        // llama.cpp: a slot's `n_ctx` from `/props`; in router mode only
        // `/props?model=` names it (a bare `/props` reads 0). The same
        // answer publishes the model's effort levels.
        // The training maximum is `n_ctx_train` in its model list.
        Engine::LlamaCpp => {
            let routed = server.get_json("props", &[("model", model)]).await;
            let props = match routed.filter(|props| llama_cpp_limits(props).is_some()) {
                Some(props) => props,
                None => server.get_json("props", &[]).await?,
            };
            // Only an answer that names the model's window describes it: a
            // router's bare `/props` (no model behind it) reads 0.
            let limits = llama_cpp_limits(&props)?;
            server.keep_llama_cpp_effort_levels(&props, model);
            let models = server.get_json("v1/models", &[]).await;
            Some(with_training_max(
                limits,
                models
                    .as_ref()
                    .and_then(|models| llama_cpp_training_max(models, model)),
            ))
        }
        // mlx_lm.server enforces no window and reports none; the OpenAI
        // cloud names none in its API (its facts table is the providers'
        // fallback); the rest are read generically.
        _ => None,
    }
}

/// The page of an Anthropic-shaped model list that names `model`, following
/// the list's cursor for a few pages.
async fn anthropic_list(server: &Server<'_>, model: &str) -> Option<Value> {
    let mut after: Option<String> = None;
    for _ in 0..MAX_LIST_PAGES {
        let mut query = vec![("limit", "1000")];
        if let Some(cursor) = after.as_deref() {
            query.push(("after_id", cursor));
        }
        let page = server.get_json("v1/models", &query).await?;
        let names = page
            .get("data")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(model))
            });
        if names {
            return Some(page);
        }
        after = Some(cloud::next_page(&page)?.to_string());
    }
    None
}

/// The model list an alias resolves to: `GET /v1/models/{model}` names one
/// model, and Anthropic answers an alias (`claude-sonnet-4-5`) there with the
/// dated model it stands for, while the list holds only the dated ids. The
/// answer is wrapped as a one-entry list under the id that was asked for, so the
/// readers that match by id find it. `None` when the id is not a plain model id
/// (it goes into a URL path), the request fails, or the answer is not a model.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn anthropic_one(server: &Server<'_>, model: &str) -> Option<Value> {
    let plain = !model.is_empty()
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !plain {
        return None;
    }
    let mut item = server.get_json(&format!("v1/models/{model}"), &[]).await?;
    item.get("capabilities")?;
    item["id"] = Value::String(model.to_string());
    Some(json!({ "data": [item] }))
}

/// `vLLM`'s and `SGLang`'s model list: the model's `max_model_len`, or for a
/// `LoRA` adapter (whose own is null) its `parent` base model's.
pub(crate) fn served_limits(models: &Value, model: &str) -> Option<ModelLimits> {
    let items = models.get("data")?.as_array()?;
    let by_id = |id: &str| {
        items
            .iter()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
    };
    let item = by_id(model)?;
    window(item.get("max_model_len"), LimitSource::Engine).or_else(|| {
        let parent = item.get("parent").and_then(Value::as_str)?;
        window(by_id(parent)?.get("max_model_len"), LimitSource::Engine)
    })
}

/// `SGLang`'s scheduler rejects a prompt over `max_req_input_len` (from
/// `/server_info`), below the window when the KV pool is smaller: that is
/// the prompt limit then.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn sglang_limits(limits: ModelLimits, server_info: Option<&Value>) -> ModelLimits {
    let input = server_info
        .and_then(|info| info.get("max_req_input_len"))
        .and_then(Value::as_u64)
        .and_then(|tokens| usize::try_from(tokens).ok())
        .filter(|tokens| *tokens > 0 && limits.window.is_some_and(|w| *tokens < w.tokens))
        .map(|tokens| model::Limit::new(tokens, LimitSource::Engine));
    ModelLimits {
        input: input.or(limits.input),
        ..limits
    }
}

pub(crate) fn omlx_limits(models: &Value, model: &str) -> Option<ModelLimits> {
    let item = models
        .get("data")?
        .as_array()?
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model))?;
    window(item.get("max_model_len"), LimitSource::Engine)
}

/// Ollama names a model with its tag (`qwen3-coder:latest`); a model asked
/// for without one is its `:latest`.
pub(crate) fn ollama_limits(ps: &Value, model: &str) -> Option<ModelLimits> {
    let untagged = !model.rsplit('/').next().unwrap_or(model).contains(':');
    let latest = format!("{model}:latest");
    let names = |name: &str| name == model || (untagged && name == latest);
    let loaded = ps.get("models")?.as_array()?.iter().find(|item| {
        ["name", "model"]
            .iter()
            .any(|key| item.get(key).and_then(Value::as_str).is_some_and(names))
    })?;
    window(loaded.get("context_length"), LimitSource::Engine)
}

/// The instance the model id names (an `id` of any model's loaded instances),
/// else the model whose `key` it is and its first loaded instance. The
/// model's `max_context_length` rides beside a loaded window as its training
/// maximum.
pub(crate) fn lm_studio_limits(models: &Value, model: &str) -> Option<ModelLimits> {
    let models = models.get("models")?.as_array()?;
    let instances = |item: &Value| {
        item.get("loaded_instances")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let named = models.iter().find_map(|item| {
        instances(item)
            .into_iter()
            .find(|instance| instance.get("id").and_then(Value::as_str) == Some(model))
            .map(|instance| (item, instance))
    });
    let keyed = models
        .iter()
        .find(|item| item.get("key").and_then(Value::as_str) == Some(model));
    let (owner, instance) = match named {
        Some((item, instance)) => (Some(item), Some(instance)),
        None => (
            keyed,
            keyed.and_then(|item| instances(item).into_iter().next()),
        ),
    };
    if let Some(limits) = instance.and_then(|instance| {
        window(
            instance
                .get("config")
                .and_then(|config| config.get("context_length")),
            LimitSource::Engine,
        )
    }) {
        return Some(with_training_max(
            limits,
            owner.and_then(|item| token_count(item.get("max_context_length"))),
        ));
    }
    window(keyed?.get("max_context_length"), LimitSource::TrainingMax)
}

/// llama.cpp's `n_ctx_train` in the model list's item for `model` (by id or
/// alias), or in its only item when it lists one.
pub(crate) fn llama_cpp_training_max(models: &Value, model: &str) -> Option<usize> {
    let items = models.get("data")?.as_array()?;
    let names = |item: &Value| {
        item.get("id").and_then(Value::as_str) == Some(model)
            || item
                .get("aliases")
                .and_then(Value::as_array)
                .is_some_and(|aliases| aliases.iter().any(|alias| alias.as_str() == Some(model)))
    };
    let item = items
        .iter()
        .find(|item| names(item))
        .or_else(|| (items.len() == 1).then(|| &items[0]))?;
    token_count(item.get("meta")?.get("n_ctx_train"))
}

/// Ollama's training maximum from `/api/show`: the `context_length` the
/// model's GGUF names under its architecture (`qwen3moe.context_length`).
pub(crate) fn ollama_training_max(show: &Value) -> Option<usize> {
    let info = show.get("model_info")?;
    let architecture = info.get("general.architecture")?.as_str()?;
    token_count(info.get(format!("{architecture}.context_length")))
}

pub(crate) fn llama_cpp_limits(props: &Value) -> Option<ModelLimits> {
    window(
        props
            .get("default_generation_settings")
            .and_then(|settings| settings.get("n_ctx")),
        LimitSource::Engine,
    )
}

/// An endpoint that counts a whole request with the engine's chat template
/// applied, and the field its answer names the count under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CountEndpoint {
    pub(crate) path: &'static str,
    pub(crate) field: &'static str,
}

const MESSAGES_COUNT: CountEndpoint = CountEndpoint {
    path: "v1/messages/count_tokens",
    field: "input_tokens",
};

/// The endpoint, under the server's root, that counts a whole request in
/// `provider`'s protocol, if `engine` has one. `OpenRouter` has none that is
/// exact; the `OpenAI` cloud's counts the Responses shape only.
pub(crate) fn count_endpoint(engine: Engine, provider: BackendProtocol) -> Option<CountEndpoint> {
    match (engine, provider) {
        (
            Engine::Omlx
            | Engine::LlamaCpp
            | Engine::Vllm
            | Engine::Sglang
            | Engine::Splash
            | Engine::Anthropic,
            BackendProtocol::Anthropic,
        ) => Some(MESSAGES_COUNT),
        // Splash's counts a whole Chat Completions body the way it would serve it.
        (Engine::Splash, BackendProtocol::OpenAi) => Some(CountEndpoint {
            path: "v1/chat/completions/count_tokens",
            field: "input_tokens",
        }),
        (Engine::LlamaCpp, BackendProtocol::OpenAi) => Some(CountEndpoint {
            path: "v1/chat/completions/input_tokens",
            field: "input_tokens",
        }),
        // vLLM's and SGLang's chat form of `/tokenize` renders the messages
        // and tools through the template.
        (Engine::Vllm | Engine::Sglang, BackendProtocol::OpenAi) => Some(CountEndpoint {
            path: "tokenize",
            field: "count",
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(path: &str) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/engines")
                    .join(path),
            )
            .unwrap_or_else(|error| panic!("{path}: {error}")),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn engine(tokens: usize) -> ModelLimits {
        ModelLimits::with_window(tokens, LimitSource::Engine)
    }

    /// Each Tier 1 engine's recorded limits endpoint gives its enforced
    /// window, never the training maximum beside it.
    #[test]
    fn each_engine_reports_its_enforced_window() {
        assert_eq!(
            omlx_limits(
                &json("omlx/models.json"),
                "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit"
            ),
            Some(engine(262_144))
        );
        // Splash: the served id and its alias, each its own item.
        for id in ["unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M", "qwen"] {
            assert_eq!(
                omlx_limits(&json("splash/models.json"), id),
                Some(engine(1_048_576)),
                "{id}"
            );
        }
        assert_eq!(
            ollama_limits(&json("ollama/api-ps.json"), "qwen3-coder:30b"),
            Some(engine(32_768)),
            "the runtime num_ctx, not the GGUF training maximum"
        );
        // Live (#220): `ornith-1.5:35b` loaded at the 32,768-token window.
        assert_eq!(
            ollama_limits(&json("ollama/api-ps-live.json"), "ornith-1.5:35b"),
            Some(engine(32_768))
        );
        assert_eq!(
            lm_studio_limits(
                &json("lmstudio/api-v1-models.json"),
                "google/gemma-4-26b-a4b"
            )
            .and_then(|limits| limits.window),
            engine(4_096).window,
            "the loaded length, not max_context_length"
        );
        assert_eq!(
            llama_cpp_limits(&json("llamacpp/props.json")),
            Some(engine(262_144))
        );
        assert_eq!(
            llama_cpp_limits(&json("llamacpp/props-gpt-oss.json")),
            Some(engine(131_072))
        );
    }

    /// Nothing enforced to read: an unloaded Ollama model is unknown, and an
    /// unloaded LM Studio model has only its training maximum, labelled so.
    #[test]
    fn an_unloaded_model_is_unknown_or_its_training_maximum() {
        assert_eq!(
            ollama_limits(&json("ollama/api-ps.json"), "not-loaded"),
            None
        );
        assert_eq!(
            lm_studio_limits(&json("lmstudio/api-v1-models.json"), "deepseek-r1"),
            Some(ModelLimits::with_window(131_072, LimitSource::TrainingMax))
        );
        assert_eq!(
            llama_cpp_limits(&serde_json::json!({ "default_generation_settings": { "n_ctx": 0 } })),
            None,
            "router mode's bare /props reads 0"
        );
    }

    /// Ollama names models with their tag; one asked for without a tag is
    /// its `:latest`, and a namespaced name is tagged after its last `/`.
    #[test]
    fn ollama_matches_an_untagged_model_to_latest() {
        let ps = serde_json::json!({ "models": [
            { "name": "qwen3-coder:latest", "model": "qwen3-coder:latest", "context_length": 8_192 },
            { "name": "hf.co/org/m:Q4", "model": "hf.co/org/m:Q4", "context_length": 4_096 }
        ]});
        assert_eq!(ollama_limits(&ps, "qwen3-coder"), Some(engine(8_192)));
        assert_eq!(
            ollama_limits(&ps, "qwen3-coder:latest"),
            Some(engine(8_192))
        );
        assert_eq!(ollama_limits(&ps, "hf.co/org/m:Q4"), Some(engine(4_096)));
        assert_eq!(ollama_limits(&ps, "hf.co/org/m"), None, "a different tag");
    }

    /// LM Studio: the instance the model id names, whichever model it
    /// belongs to, wins over the first instance of a model by key.
    #[test]
    fn lm_studio_reads_the_instance_the_id_names() {
        let models = serde_json::json!({ "models": [{
            "key": "qwen", "max_context_length": 262_144,
            "loaded_instances": [
                { "id": "qwen", "config": { "context_length": 4_096 } },
                { "id": "qwen:2", "config": { "context_length": 32_768 } }
            ]
        }]});
        let window = |model| lm_studio_limits(&models, model).and_then(|limits| limits.window);
        assert_eq!(window("qwen:2"), engine(32_768).window);
        assert_eq!(window("qwen"), engine(4_096).window);
    }

    /// The training maximum rides beside a loaded window where the engine's
    /// answer names it: LM Studio's `max_context_length`, llama.cpp's
    /// `meta.n_ctx_train` for the model asked for (by id or alias, or the only
    /// one listed), Ollama's `<architecture>.context_length`. Never a made-up
    /// number: a model the list does not name, or an answer without one, has none.
    #[test]
    fn the_training_maximum_is_carried_where_the_engine_names_it() {
        let loaded = lm_studio_limits(
            &json("lmstudio/api-v1-models.json"),
            "google/gemma-4-26b-a4b",
        )
        .expect("a loaded instance");
        assert_eq!(loaded.window, engine(4_096).window);
        assert_eq!(loaded.training_max, Some(262_144));

        let models = json("llamacpp/models.json");
        let gguf = "Qwen3-Coder-30B-A3B-Instruct-Q4_K_M.gguf";
        assert_eq!(llama_cpp_training_max(&models, gguf), Some(262_144));
        assert_eq!(
            llama_cpp_training_max(&models, "unlisted"),
            Some(262_144),
            "the only model listed is the one served"
        );
        let router = serde_json::json!({ "data": [
            { "id": "a", "aliases": ["alpha"], "meta": { "n_ctx_train": 8_192 } },
            { "id": "b", "meta": { "n_ctx_train": 32_768 } }
        ]});
        assert_eq!(llama_cpp_training_max(&router, "alpha"), Some(8_192));
        assert_eq!(llama_cpp_training_max(&router, "b"), Some(32_768));
        assert_eq!(
            llama_cpp_training_max(&router, "c"),
            None,
            "several models, none the one asked for"
        );

        let show = json("ollama/api-show.json");
        assert_eq!(ollama_training_max(&show), Some(262_144));
        let no_architecture = serde_json::json!({ "model_info": { "qwen3moe.context_length": 1 } });
        assert_eq!(ollama_training_max(&no_architecture), None);
    }

    #[test]
    fn count_endpoints_answer_with_their_field() {
        let field = |engine, provider| count_endpoint(engine, provider).map(|end| end.field);
        assert_eq!(counted(&json("omlx/count.json"), "input_tokens"), Some(288));
        assert_eq!(
            counted(&json("llamacpp/count.json"), "input_tokens"),
            Some(13)
        );
        assert_eq!(
            counted(&json("llamacpp/count-anthropic.json"), "input_tokens"),
            Some(13)
        );
        assert_eq!(
            counted(&json("splash/count.json"), "input_tokens"),
            Some(24)
        );
        assert_eq!(
            counted(&json("splash/count-anthropic.json"), "input_tokens"),
            Some(25)
        );
        assert_eq!(
            count_endpoint(Engine::Splash, BackendProtocol::OpenAi).map(|end| end.path),
            Some("v1/chat/completions/count_tokens")
        );
        assert_eq!(
            field(Engine::Splash, BackendProtocol::OpenAi),
            Some("input_tokens")
        );
        assert_eq!(
            count_endpoint(Engine::Splash, BackendProtocol::Anthropic),
            Some(MESSAGES_COUNT)
        );
        assert_eq!(counted(&json("vllm/tokenize.json"), "count"), Some(55));
        assert_eq!(counted(&json("sglang/tokenize.json"), "count"), Some(13));
        assert_eq!(
            counted(&json("anthropic/count.json"), "input_tokens"),
            Some(2_095)
        );
        assert_eq!(
            count_endpoint(Engine::Omlx, BackendProtocol::Anthropic),
            Some(MESSAGES_COUNT)
        );
        assert_eq!(count_endpoint(Engine::Omlx, BackendProtocol::OpenAi), None);
        assert_eq!(
            count_endpoint(Engine::LlamaCpp, BackendProtocol::OpenAi).map(|end| end.path),
            Some("v1/chat/completions/input_tokens")
        );
        for engine in [Engine::Vllm, Engine::Sglang] {
            assert_eq!(field(engine, BackendProtocol::OpenAi), Some("count"));
            assert_eq!(
                field(engine, BackendProtocol::Anthropic),
                Some("input_tokens")
            );
        }
        assert_eq!(
            count_endpoint(Engine::Anthropic, BackendProtocol::Anthropic),
            Some(MESSAGES_COUNT)
        );
        for engine in [
            Engine::Ollama,
            Engine::OpenAi,
            Engine::OpenRouter,
            Engine::Generic,
        ] {
            assert_eq!(
                count_endpoint(engine, BackendProtocol::OpenAi),
                None,
                "{engine:?}"
            );
        }
    }

    /// `vLLM` and `SGLang` list the window they enforce; a `LoRA` adapter names
    /// none of its own and serves its base model's.
    #[test]
    fn served_engines_report_max_model_len() {
        assert_eq!(
            served_limits(&json("vllm/models.json"), "RedHatAI/Qwen3.8-27B-INT4"),
            Some(engine(32_768))
        );
        // Live (#224): SGLang serves the model under the path it was launched
        // with, at the `--context-length` it was given.
        assert_eq!(
            served_limits(
                &json("sglang/models.json"),
                "/Users/camilo/Development/sglang/overlays/ornith35-text"
            ),
            Some(engine(32_768))
        );
        let lora = serde_json::json!({ "data": [
            { "id": "base", "max_model_len": 32_768, "parent": null },
            { "id": "sql-lora", "max_model_len": null, "parent": "base" }
        ]});
        assert_eq!(served_limits(&lora, "sql-lora"), Some(engine(32_768)));
        assert_eq!(served_limits(&lora, "absent"), None);
    }

    /// `SGLang`'s scheduler limit is the prompt limit only when it is below
    /// the window.
    #[test]
    fn sglang_scheduler_limit_tightens_the_prompt() {
        // Live (#224): a 32,768 window and `max_req_input_len` 32,762, the
        // spec's `context_len - 6`.
        let base = engine(32_768);
        let info = json("sglang/server-info.json");
        let tightened = sglang_limits(base, Some(&info));
        assert_eq!(tightened.window, base.window);
        assert_eq!(
            tightened.input,
            Some(model::Limit::new(32_762, LimitSource::Engine))
        );
        let roomy = serde_json::json!({ "max_req_input_len": 32_766 });
        assert_eq!(
            sglang_limits(base, Some(&roomy)).input,
            Some(model::Limit::new(32_766, LimitSource::Engine))
        );
        let none = serde_json::json!({ "max_req_input_len": 50_000 });
        assert_eq!(sglang_limits(base, Some(&none)).input, None);
        assert_eq!(sglang_limits(base, None), base);
    }
}
