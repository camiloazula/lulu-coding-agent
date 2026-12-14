use crate::{AnthropicProvider, InstrumentedModel, OpenAIProvider};
use config::Config;
use model::{BackendProtocol, Engine, Model, ModelRef, ModelSettings, ProviderName};
use std::sync::Arc;
use std::time::Duration;

/// The `max_tokens` sent with a request that names none, where one must be
/// sent: Anthropic requires it, and some local `OpenAI`-compatible servers
/// default to a tiny cap (every response truncates) or to none (a generation
/// can run away). The agent's own requests always name one, sized by
/// `capabilities_core::budget::WindowPlan`; this covers the rest (a
/// capability's summary call, the side agent). Cloud `OpenAI` gets none, so
/// the account default applies.
pub const UNSET_MAX_TOKENS: u32 = 8192;

/// Whether the `OpenAI` provider sends tools in strict schema mode when the
/// user set no `constrain_tools`: on for the cloud endpoint, off for a custom
/// (local) one, which may not support strict mode. The resolver and every
/// report of the effective setting (`/status`, the `/model` panel) use this,
/// so the default has one source.
#[must_use]
pub fn strict_tools_default(is_local: bool) -> bool {
    !is_local
}

/// Apply lulu's agentic-coding defaults to a per-model settings bag: a low
/// [`temperature`](config::AGENT_DEFAULT_TEMPERATURE) when the user set no
/// override (a model's chat-tuned default is too hot for tool-calling on weak
/// local models). Every other field stays as the user left it — `None` = don't
/// send. This is the one place lulu injects a sampling value; `ModelSettings`
/// itself stays a faithful projection of config.
fn with_agent_defaults(mut settings: ModelSettings) -> ModelSettings {
    if settings.temperature.is_none() {
        settings.temperature = Some(config::AGENT_DEFAULT_TEMPERATURE);
    }
    settings
}

/// The settings a model runs with: its own, with the provider's
/// `stream_watchdog` folded in under the model's field by field (the model's
/// set fields win), and lulu's agentic defaults on top. The agent reads the
/// stream watchdog from the model's settings alone.
fn effective_settings(reference: &ModelRef, cfg: &Config) -> ModelSettings {
    let mut settings = cfg.model_settings(reference);
    settings.stream_watchdog = match (
        settings.stream_watchdog,
        cfg.provider_stream_watchdog(&reference.provider),
    ) {
        (Some(model), Some(provider)) => Some(model.or(provider)),
        (model, provider) => model.or(provider),
    };
    with_agent_defaults(settings)
}

/// The wire protocol the provider named `provider` speaks, or why it cannot be
/// resolved: the name has no entry (and is not one of the legacy names), or its
/// entry carries no `protocol`. The error names what to do, and for an unknown
/// name the providers that ARE configured.
///
/// # Errors
///
/// The provider's protocol cannot be resolved from `cfg`.
pub fn protocol_for(provider: &ProviderName, cfg: &Config) -> Result<BackendProtocol, String> {
    cfg.protocol_of(provider).ok_or_else(|| {
        if cfg.providers.contains_key(provider) {
            format!(
                "provider \"{provider}\" has no `protocol`; set `protocol: openai-compatible` \
                 or `anthropic-compatible`"
            )
        } else {
            let names: Vec<String> = cfg
                .provider_names()
                .iter()
                .map(ToString::to_string)
                .collect();
            format!(
                "no provider named \"{provider}\" is configured (configured: {})",
                names.join(", ")
            )
        }
    })
}

/// Wrap any concrete provider in [`InstrumentedModel`] so every model
/// call goes through `gen_ai.call` telemetry — the agent runtime and
/// any future caller all benefit automatically. This is the *only*
/// place models become
/// `Arc<dyn Model>`, so it's the natural choke-point for cross-cutting
/// concerns like telemetry, retries, or rate limiting.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn wrap<M: Model>(m: M) -> Arc<dyn Model> {
    Arc::new(InstrumentedModel::new(m))
}

/// Refuse a plain-`http` `base_url` to a host outside loopback and private
/// networks unless the user opted in with `allow_insecure_http: true`.
///
/// The provider key travels as a bearer/`x-api-key` header; over cleartext to
/// a public host anyone on the path reads it. Loopback (`localhost`,
/// `127.0.0.0/8`, `::1`) and RFC 1918 / unique-local addresses stay allowed
/// with no opt-in: a LAN box running Ollama or llama.cpp over `http` is the
/// documented local use. Hostnames other than `localhost` are judged by name
/// only — no DNS here — so a LAN server reached by hostname needs `https` or
/// the opt-in.
pub fn check_base_url_transport(
    provider: &ProviderName,
    base_url: &str,
    allow_insecure_http: bool,
) -> Result<(), String> {
    let parsed = url::Url::parse(base_url).map_err(|error| {
        format!("providers.{provider}.base_url `{base_url}` is invalid: {error}")
    })?;
    if parsed.scheme() != "http" || allow_insecure_http {
        return Ok(());
    }
    let local = match parsed.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(v4)) => v4.is_loopback() || v4.is_private(),
        Some(url::Host::Ipv6(v6)) => {
            v6.is_loopback()
                // unique-local fc00::/7
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_private())
        }
        None => false,
    };
    if local {
        return Ok(());
    }
    Err(format!(
        "providers.{provider}.base_url `{base_url}` sends the API key over cleartext http to a \
         non-local host. Use an `https://` URL, or set `providers.{provider}.allow_insecure_http: \
         true` in {} to accept that.",
        config::StorageDirs::lulu_home().config_file().display()
    ))
}

/// The transport check for a provider's *configured* endpoint, as the
/// resolver and the model-list paths apply it.
fn check_configured_transport(provider: &ProviderName, cfg: &Config) -> Result<(), String> {
    match cfg.provider_base_url(provider) {
        Some(base_url) => {
            check_base_url_transport(provider, &base_url, cfg.allow_insecure_http(provider))
        }
        None => Ok(()),
    }
}

/// Ensure an `OpenAI`-compatible base URL ends in `/v1` (the path segment the
/// `OpenAI` client expects). Idempotent — a URL already ending in `/v1` or
/// `/v1/` is returned unchanged. Shared so the resolver and the model picker
/// normalize identically.
pub fn normalize_openai_base_url(url: String) -> String {
    if url.ends_with("/v1") || url.ends_with("/v1/") {
        url
    } else {
        format!("{}/v1", url.trim_end_matches('/'))
    }
}

/// Best-effort async metadata probe for the selected model. This keeps network
/// I/O out of the synchronous `Model::limits()` getter while still letting
/// local/OpenAI-compatible endpoints advertise their true active window
/// (`max_model_len`, `max_input_tokens`, etc.). Callers run it as tracked
/// background work so bundle construction remains offline-first; successful
/// completion updates the dynamic cache and triggers fresh agent accounting.
/// Failure is non-fatal; official providers use their known model-family facts,
/// while an undiscovered custom endpoint remains unknown.
pub async fn preload_model_metadata(reference: &ModelRef, cfg: &Config) -> Option<usize> {
    let (provider, model_name) = (&reference.provider, reference.id.as_str());
    let Ok(protocol) = protocol_for(provider, cfg) else {
        return None;
    };
    // An explicit per-model setting is authoritative, including `0` to force
    // unknown/defer-to-provider behavior. Do not delay a model swap with a
    // metadata request whose answer cannot win.
    //
    // Same plausibility check the model impls apply, so both paths agree about
    // what a configured window means. Without it this short-circuit accepted a
    // value `Model::limits` would reject, and the two disagreed
    // about the same config key.
    if let Some(window) = cfg
        .model_settings(reference)
        .context_window
        .and_then(crate::context_window::plausible_context_window)
    {
        return Some(window);
    }
    let api_key = cfg.api_key(provider);
    let base_url = resolved_base_url(provider, cfg);
    // Opening the model panel already fetches model metadata. Reuse that
    // endpoint-scoped value during selection instead of immediately fetching
    // the same model list again.
    if let Some(window) =
        crate::context_window::cached_context_window(protocol, &base_url, model_name)
    {
        return Some(window);
    }
    if let Err(error) = check_configured_transport(provider, cfg) {
        tracing::debug!(%provider, model = model_name, %error, "model metadata probe skipped");
        return None;
    }

    let fetch = async {
        match protocol {
            BackendProtocol::Anthropic => {
                AnthropicProvider::with_optional_api_key(
                    &base_url,
                    api_key,
                    cfg.provider_base_url(provider).is_none(),
                )
                .list_model_infos()
                .await
            }
            BackendProtocol::OpenAi => {
                OpenAIProvider::with_optional_api_key(
                    &base_url,
                    api_key,
                    cfg.provider_base_url(provider).is_none(),
                )
                .list_model_infos()
                .await
            }
        }
    };

    let infos = match tokio::time::timeout(Duration::from_secs(4), fetch).await {
        Ok(Ok(infos)) => infos,
        Ok(Err(error)) => {
            tracing::debug!(%provider, model = model_name, %error, "model metadata probe failed");
            return None;
        }
        Err(_) => {
            tracing::debug!(%provider, model = model_name, "model metadata probe timed out");
            return None;
        }
    };

    infos
        .into_iter()
        .find(|info| info.id == model_name)
        .and_then(|info| info.context_window)
        .map(|window| window.tokens)
}

/// Detect the engine behind the selected model's endpoint
/// (`docs/design/engines.md`, "Detection"), or take the one its provider
/// section names. Background work like [`preload_model_metadata`]: a
/// failure leaves it `Generic`, and the only wait on it is the agent's first
/// turn after a load, bounded. `None` when the
/// provider's configured transport is refused.
pub async fn detect_model_engine(reference: &ModelRef, cfg: &Config) -> Option<Engine> {
    let provider = &reference.provider;
    let protocol = protocol_for(provider, cfg).ok()?;
    if let Err(error) = check_configured_transport(provider, cfg) {
        tracing::debug!(%provider, %error, "engine detection skipped");
        return None;
    }
    let api_key = cfg.api_key(provider);
    let base_url = resolved_base_url(provider, cfg);
    let official_cloud = cfg.provider_base_url(provider).is_none();
    Some(
        crate::engine::ensure_detected(
            protocol,
            &base_url,
            api_key.as_ref(),
            cfg.provider_engine(provider),
            official_cloud,
        )
        .await,
    )
}

/// Read the selected model's limits from its engine's own endpoint, once the
/// engine is known ([`detect_model_engine`]): where an engine keeps the
/// window it enforces (Ollama's loaded `num_ctx`, LM Studio's loaded length,
/// a llama.cpp slot's `n_ctx`). Returns the window when one was learned.
pub async fn read_model_engine_limits(reference: &ModelRef, cfg: &Config) -> Option<usize> {
    let provider = &reference.provider;
    let protocol = protocol_for(provider, cfg).ok()?;
    check_configured_transport(provider, cfg).ok()?;
    if api_key_missing(provider, cfg) {
        return None;
    }
    let api_key = cfg.api_key(provider);
    let base_url = resolved_base_url(provider, cfg);
    crate::engine::read_engine_limits(protocol, &base_url, api_key.as_ref(), &reference.id)
        .await?
        .window
        .map(|window| window.tokens)
}

/// `reference`'s limits as its model reports them ([`model::Model::limits`]),
/// from config alone: what the person configured, then what lulu has
/// learned of the endpoint (its engine's reading, an overflow), then the
/// official cloud's published facts. For a frontend that shows the limits
/// without holding the live model (`/model`, ACP's `/settings`).
#[must_use]
pub fn model_limits(reference: &ModelRef, cfg: &Config) -> model::ModelLimits {
    let provider = &reference.provider;
    let Ok(protocol) = protocol_for(provider, cfg) else {
        return model::ModelLimits::UNKNOWN;
    };
    let base_url = resolved_base_url(provider, cfg);
    let cloud = if cfg.provider_base_url(provider).is_none() {
        match protocol {
            BackendProtocol::Anthropic => crate::engine::cloud::anthropic_facts(&reference.id),
            BackendProtocol::OpenAi => crate::engine::cloud::openai_facts(&reference.id),
        }
    } else {
        model::ModelLimits::UNKNOWN
    };
    crate::context_window::resolve_limits(
        protocol,
        &base_url,
        &reference.id,
        &cfg.model_settings(reference),
        cloud,
    )
}

/// Whether `provider` cannot be asked anything yet: it points at the official
/// cloud (no `base_url`) and no key is configured. A custom `base_url` may be
/// a keyless local server, so it is never missing a key. Every caller that
/// decides whether to ask a provider a question goes through this, so no
/// frontend refuses a keyless server the resolver would have served.
#[must_use]
pub fn api_key_missing(provider: &ProviderName, cfg: &Config) -> bool {
    cfg.provider_base_url(provider).is_none() && cfg.api_key(provider).is_none()
}

/// Check the server behind `reference`'s provider (`lulu engine check`):
/// detect its engine afresh, read its limits, try its count endpoint and, on a
/// local server, send one request over its window. The provider section's
/// `base_url`, key and `engine` are used as for a turn; an insecure
/// `base_url` is refused the same way.
///
/// # Errors
///
/// The official cloud has no API key, or the configured `base_url` is not one
/// lulu may send the key to.
pub async fn check_model_engine(
    reference: &ModelRef,
    cfg: &Config,
) -> Result<crate::engine::check::EngineReport, String> {
    let provider = &reference.provider;
    let protocol = protocol_for(provider, cfg)?;
    check_configured_transport(provider, cfg)?;
    if api_key_missing(provider, cfg) {
        return Err(crate::missing_key_message(
            provider.as_str(),
            cfg.keyring_missing_note(),
        ));
    }
    let api_key = cfg.api_key(provider);
    let base_url = resolved_base_url(provider, cfg);
    Ok(crate::engine::check::check_engine(
        protocol,
        &base_url,
        api_key.as_ref(),
        &reference.id,
        cfg.provider_engine(provider),
        cfg.provider_base_url(provider).is_none(),
    )
    .await)
}

/// The effort-level sweep (`lulu engine check --efforts`) of the server behind
/// `reference`'s provider, after the engine check `report`: one fixed prompt at
/// every level, sent straight to the server with the provider section's
/// `base_url` and key, checked as for a turn.
///
/// # Errors
///
/// The same as [`check_model_engine`].
pub async fn sweep_model_efforts(
    reference: &ModelRef,
    cfg: &Config,
    report: &crate::engine::check::EngineReport,
) -> Result<crate::engine::effort_sweep::EffortSweep, String> {
    let provider = &reference.provider;
    let protocol = protocol_for(provider, cfg)?;
    check_configured_transport(provider, cfg)?;
    if api_key_missing(provider, cfg) {
        return Err(crate::missing_key_message(
            provider.as_str(),
            cfg.keyring_missing_note(),
        ));
    }
    let api_key = cfg.api_key(provider);
    let base_url = resolved_base_url(provider, cfg);
    Ok(crate::engine::effort_sweep::sweep_effort_levels(
        protocol,
        &base_url,
        api_key.as_ref(),
        &reference.id,
        cfg.provider_base_url(provider).is_none(),
        report,
    )
    .await)
}

/// The endpoint a provider's requests go to: the configured `base_url`
/// (normalised for `OpenAI`, which needs its `/v1`), else the vendor's own.
#[must_use]
pub fn resolved_base_url(provider: &ProviderName, cfg: &Config) -> String {
    // An unresolvable provider never reaches the network (callers check
    // `protocol_for` first), so the answer for it only has to be well-formed.
    endpoint_of(
        cfg.protocol_of(provider).unwrap_or(BackendProtocol::OpenAi),
        cfg.provider_base_url(provider),
    )
}

/// The endpoint requests on `protocol` go to: `custom` (normalised for
/// `OpenAI`, which needs its `/v1`), else the protocol's own cloud.
pub(crate) fn endpoint_of(protocol: BackendProtocol, custom: Option<String>) -> String {
    match protocol {
        BackendProtocol::Anthropic => {
            custom.unwrap_or_else(|| "https://api.anthropic.com".to_string())
        }
        BackendProtocol::OpenAi => custom.map_or_else(
            || "https://api.openai.com/v1".to_string(),
            normalize_openai_base_url,
        ),
    }
}

/// The host (and port, when the address names one) of `base_url`: what a person
/// reads to know which server is meant. No scheme, path or user info (an
/// address may carry a password). Text that is not an address (`host:8080/v1`,
/// `user:pass@host:8080`) is cut to what follows its last `@` and precedes its
/// first `/`, so no password is left in it.
#[must_use]
pub fn host_of(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        match (parsed.host_str(), parsed.port()) {
            (Some(host), Some(port)) => return format!("{host}:{port}"),
            (Some(host), None) => return host.to_string(),
            (None, _) => {}
        }
    }
    let after_user = trimmed.rsplit_once('@').map_or(trimmed, |(_, host)| host);
    after_user
        .split('/')
        .next()
        .unwrap_or(after_user)
        .to_string()
}

/// The host of the endpoint requests on `protocol` go to: `custom` when the
/// provider has an address of its own, else the protocol's own cloud
/// ([`host_of`]).
#[must_use]
pub fn endpoint_host(protocol: BackendProtocol, custom: Option<&str>) -> String {
    host_of(&endpoint_of(protocol, custom.map(str::to_string)))
}

/// The models a provider's endpoint offers right now, as their bare ids.
/// What the `/model` panel and the ACP model picker both list, so a local
/// server's whole catalogue shows up without being named in the config.
/// Official clouds require a key; a custom server may be keyless. `timeout` bounds the request,
/// which for a localhost endpoint also probes several native metadata paths
/// in series and can stall for minutes on a server that accepts the
/// connection and then hangs.
///
/// # Errors
///
/// Why the list could not be had, classified as a connection test's is
/// ([`crate::ProbeError`]): a provider that cannot be asked as configured is
/// [`crate::ProbeError::NotSent`] with the words that fix it. No error holds
/// the key.
pub async fn list_models(
    provider: &ProviderName,
    cfg: &Config,
    timeout: Duration,
) -> Result<Vec<String>, crate::ProbeError> {
    use crate::ProbeError;

    let api_key = cfg.api_key(provider);
    let custom = cfg.provider_base_url(provider);
    let secrets = crate::probe::secrets_of(api_key.as_ref(), custom.as_deref());
    let not_sent = |words: String| ProbeError::NotSent(crate::probe::scrubbed(&words, &secrets));
    let protocol = protocol_for(provider, cfg).map_err(not_sent)?;
    check_configured_transport(provider, cfg).map_err(not_sent)?;
    if api_key_missing(provider, cfg) {
        return Err(not_sent(crate::missing_key_message(
            provider.as_str(),
            cfg.keyring_missing_note(),
        )));
    }
    let key_sent = api_key
        .as_ref()
        .is_some_and(|key| !secrecy::ExposeSecret::expose_secret(key).is_empty());
    let base_url = resolved_base_url(provider, cfg);
    let fetch = fetch_model_ids(protocol, &base_url, api_key, custom.is_none());
    match tokio::time::timeout(timeout, fetch).await {
        Ok(Ok(ids)) => Ok(ids),
        Ok(Err(error)) => Err(crate::probe::classified(&error, key_sent, &secrets)),
        Err(_) => Err(ProbeError::TimedOut(timeout)),
    }
}

/// `GET {base_url}/models` on the server `protocol` speaks, as bare ids. The one
/// request a model list is: [`list_models`] and the connection probe both make
/// it. `official_cloud` says the address is the protocol's own cloud, which
/// refuses to be asked without a key.
pub(crate) async fn fetch_model_ids(
    protocol: BackendProtocol,
    base_url: &str,
    api_key: Option<secrecy::SecretString>,
    official_cloud: bool,
) -> Result<Vec<String>, model::ModelError> {
    match protocol {
        BackendProtocol::OpenAi => {
            OpenAIProvider::with_optional_api_key(base_url, api_key, official_cloud)
                .list_models()
                .await
        }
        BackendProtocol::Anthropic => {
            AnthropicProvider::with_optional_api_key(base_url, api_key, official_cloud)
                .list_models()
                .await
        }
    }
}

/// Build the live `Arc<dyn Model>` for a selection.
///
/// INFALLIBLE: a selection whose provider cannot be routed (no entry by that
/// name, no resolvable `protocol`, a cleartext endpoint) yields a handle that
/// fails every request with the fix, rather than an error type every caller
/// would have to thread. [`ModelRef`] validates the shape of a selection at the
/// boundary that accepts it (config deserialization, `FromStr` on the `-m` flag
/// / ACP wire); config loading guarantees every configured provider has a
/// protocol, so the unresolved case here is a name nothing configures.
///
/// Each provider honors its own `base_url`, key, `engine`, `constrain_tools` and
/// `extra_body`, so any number of local or proxied OpenAI/Anthropic-compatible
/// endpoints coexist under their own names.
///
/// It also settles in the process-wide engine cache what config already says
/// of the endpoint's engine (an engine it names, the official cloud's own;
/// a named one it no longer names is dropped), so the model reports that
/// engine's profile from its first request, as a frontend reading config
/// does. No network.
pub fn resolve_model(reference: &ModelRef, cfg: &Config) -> Arc<dyn Model> {
    let model_name = reference.id.as_str();
    let provider = &reference.provider;
    let protocol = match protocol_for(provider, cfg) {
        Ok(protocol) => protocol,
        Err(error) => return crate::unconfigured::misconfigured_model(error),
    };
    // A cleartext endpoint outside the local network is the one configuration
    // this function refuses: the handle it returns fails every request with
    // the fix, so the key never leaves the process over plain http.
    if let Err(error) = check_configured_transport(provider, cfg) {
        return crate::unconfigured::misconfigured_model(error);
    }
    // What config already says of the engine is known before any detection:
    // the model reports it from its first request (#328).
    crate::engine::settle_known_engine(
        protocol,
        &resolved_base_url(provider, cfg),
        cfg.provider_engine(provider),
        cfg.provider_base_url(provider).is_none(),
    );
    match protocol {
        BackendProtocol::Anthropic => {
            let api_key = cfg.api_key(provider);
            let custom = cfg.provider_base_url(provider);
            let official_cloud = custom.is_none();
            let base_url = custom.unwrap_or_else(|| "https://api.anthropic.com".to_string());
            let backend =
                AnthropicProvider::with_optional_api_key(base_url, api_key, official_cloud);
            wrap(
                backend
                    .model(model_name)
                    .with_provider_name(provider.clone())
                    .with_keyring_note(cfg.keyring_missing_note())
                    .with_declared_effort_levels(cfg.provider_effort_levels(provider))
                    .with_settings(effective_settings(reference, cfg)),
            )
        }
        BackendProtocol::OpenAi => {
            let api_key = cfg.api_key(provider);
            let custom = cfg.provider_base_url(provider);
            // Strict-tools default: see `strict_tools_default`. The
            // per-provider `constrain_tools` flag (provider-edit panel toggle)
            // overrides it — that's how a weak local model opts into
            // schema-constrained tool arguments.
            let is_local = custom.is_some();
            let official_cloud = custom.is_none();
            let strict = cfg
                .constrain_tools(provider)
                .unwrap_or_else(|| strict_tools_default(is_local));
            let base_url = custom.map_or_else(
                || "https://api.openai.com/v1".to_string(),
                normalize_openai_base_url,
            );
            let model = OpenAIProvider::with_optional_api_key(base_url, api_key, official_cloud)
                .model(model_name);
            let settings = effective_settings(reference, cfg);
            wrap(
                model
                    .with_provider_name(provider.clone())
                    .with_keyring_note(cfg.keyring_missing_note())
                    .with_strict_tools(strict)
                    .with_declared_effort_levels(cfg.provider_effort_levels(provider))
                    .with_extra_body(cfg.provider_extra_body(provider).unwrap_or_default())
                    .with_settings(settings),
            )
        }
    }
}

#[cfg(test)]
mod tests;
