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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use config::Config;
    use secrecy::SecretString;

    #[test]
    fn a_host_is_what_a_person_reads_of_an_address() {
        for (address, host) in [
            ("http://localhost:9090/v1", "localhost:9090"),
            ("https://api.openai.com/v1", "api.openai.com"),
            ("http://user:secret@10.0.0.2:8080/v1/", "10.0.0.2:8080"),
            ("http://[::1]:11434", "[::1]:11434"),
            ("  not an address  ", "not an address"),
            ("user:s3cret@10.0.0.2:8080", "10.0.0.2:8080"),
            ("user:s3cret@host:8080/v1", "host:8080"),
            ("localhost:1234", "localhost:1234"),
            ("localhost:1234/v1", "localhost:1234"),
            ("pa@ss:word@host", "host"),
        ] {
            assert_eq!(host_of(address), host, "{address}");
        }
        assert_eq!(
            endpoint_host(BackendProtocol::Anthropic, None),
            "api.anthropic.com"
        );
        assert_eq!(
            endpoint_host(BackendProtocol::OpenAi, Some("http://127.0.0.1:1234")),
            "127.0.0.1:1234"
        );
    }

    /// The former `unsupported_provider_returns_useful_error` test is gone.
    /// `resolve_model` takes a `ModelRef`, so a malformed selection cannot be
    /// constructed to hand it; a provider nothing configures resolves to a
    /// handle that names the problem (see the tests below).
    /// Both supported providers resolve without panicking. (There is no
    /// "bare model name" case any more — that spelling used to silently mean
    /// Anthropic and is now rejected at the parse.)
    #[test]
    fn supported_providers_resolve() {
        let cfg = Config::default();
        for id in ["anthropic:claude-x", "openai:gpt-x"] {
            let _ = resolve_model(&id.parse().unwrap(), &cfg);
        }
    }

    /// Only the official cloud needs a key: a custom `base_url` may be a
    /// keyless local server, whichever frontend asks.
    #[test]
    fn only_the_official_cloud_needs_a_key() {
        let mut cfg = Config::default();
        for provider in [ProviderName::anthropic(), ProviderName::openai()] {
            assert!(api_key_missing(&provider, &cfg), "{provider}");
            cfg.providers.entry(provider.clone()).or_default().base_url =
                Some("http://localhost:8000".to_string());
            assert!(!api_key_missing(&provider, &cfg), "{provider}");
            cfg.providers.entry(provider.clone()).or_default().base_url = None;
            cfg.set_resolved_key(&provider, Some("k".into()));
            assert!(!api_key_missing(&provider, &cfg), "{provider}");
        }
    }

    /// With the OS keyring unavailable, a missing key says so wherever it is
    /// reported: a turn, and the model listing.
    #[tokio::test]
    async fn a_missing_key_names_the_unavailable_keyring() {
        use futures::StreamExt as _;
        let mut cfg = Config::default();
        cfg.set_keyring_unavailable(true);
        for id in ["openai:gpt-x", "anthropic:claude-x"] {
            let reference: ModelRef = id.parse().unwrap();
            let request = model::CompletionRequest {
                messages: vec![model::Message::user("hi")],
                tools: Vec::new(),
                reasoning: None,
                max_tokens: None,
                tool_choice: model::ToolChoice::Auto,
            };
            let error = resolve_model(&reference, &cfg)
                .stream(request)
                .next()
                .await
                .expect("a missing-key error event")
                .expect_err("official cloud requires a key")
                .to_string();
            let expected = format!(
                "no API key configured for {} (OS keyring unavailable)",
                reference.provider
            );
            assert!(error.contains(&expected), "{error}");
            let error = list_models(&reference.provider, &cfg, Duration::from_secs(1))
                .await
                .expect_err("official cloud requires a key");
            assert!(
                error.to_string().ends_with("(OS keyring unavailable)"),
                "{error}"
            );
        }
        // With a keyring the words are unchanged.
        let plain = Config::default();
        let error = list_models(&ProviderName::openai(), &plain, Duration::from_secs(1))
            .await
            .expect_err("official cloud requires a key");
        assert_eq!(error.to_string(), "no API key configured for openai");
    }

    #[tokio::test]
    async fn keyless_custom_openai_endpoint_lists_models() {
        let (base_url, _) = crate::http::serve_status_counting(
            200,
            r#"{"data":[{"id":"local-model","context_length":32768}]}"#,
        )
        .await;
        let mut cfg = Config::default();
        cfg.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some(base_url),
                ..Default::default()
            },
        );

        assert_eq!(
            list_models(&ProviderName::openai(), &cfg, Duration::from_secs(10))
                .await
                .expect("keyless local server responds"),
            ["local-model"]
        );
    }

    #[tokio::test]
    async fn official_cloud_without_key_fails_before_sending() {
        use futures::StreamExt as _;
        use model::Model as _;

        let (openai_url, openai_hits) =
            crate::http::serve_status_counting(200, r#"{"data":[]}"#).await;
        let (anthropic_url, anthropic_hits) =
            crate::http::serve_status_counting(200, r#"{"data":[]}"#).await;
        let openai = OpenAIProvider::with_optional_api_key(&openai_url, None, true);
        let anthropic = AnthropicProvider::with_optional_api_key(&anthropic_url, None, true);
        assert!(openai
            .list_model_infos()
            .await
            .expect_err("official cloud requires a key")
            .to_string()
            .contains("no API key configured for openai"));
        assert!(anthropic
            .list_model_infos()
            .await
            .expect_err("official cloud requires a key")
            .to_string()
            .contains("no API key configured for anthropic"));

        let openai_request = model::CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };
        assert_eq!(openai.model("m").count_tokens(&openai_request).await, None);
        let anthropic_request = model::CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };
        assert_eq!(
            anthropic.model("m").count_tokens(&anthropic_request).await,
            None
        );
        let error = openai
            .model("m")
            .stream(openai_request)
            .next()
            .await
            .expect("missing-key error event")
            .expect_err("official cloud requires a key")
            .to_string();
        assert!(error.contains("no API key configured for openai"));
        let error = anthropic
            .model("m")
            .stream(anthropic_request)
            .next()
            .await
            .expect("missing-key error event")
            .expect_err("official cloud requires a key")
            .to_string();
        assert!(error.contains("no API key configured for anthropic"));
        assert_eq!(
            openai_hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "OpenAI sends no list, count, or inference request without its cloud key"
        );
        assert_eq!(
            anthropic_hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "Anthropic sends no list, count, or inference request without its cloud key"
        );
    }

    /// The per `provider:model` settings from config reach the resolved model
    /// (through the `InstrumentedModel` wrapper, which forwards `settings()`).
    #[test]
    fn resolve_model_applies_configured_settings() {
        let mut cfg = Config::default();
        cfg.set_model_settings(
            &"openai:m".parse().unwrap(),
            ModelSettings {
                temperature: Some(0.42),
                ..ModelSettings::default()
            },
        );
        // A user-set temperature is preserved (the agent default only fills an
        // unset one).
        assert_eq!(
            resolve_model(&"openai:m".parse().unwrap(), &cfg)
                .settings()
                .temperature,
            Some(0.42)
        );
        // An unconfigured model id gets ONLY lulu's agent default temperature
        // (0.2); every other field stays unset.
        let s = resolve_model(&"openai:other".parse().unwrap(), &cfg).settings();
        assert_eq!(
            s,
            ModelSettings {
                temperature: Some(config::AGENT_DEFAULT_TEMPERATURE),
                ..ModelSettings::default()
            }
        );
    }

    /// The provider's `stream_watchdog` reaches the model under the model's
    /// own, field by field: the model's set fields win, its unset ones take
    /// the provider's, and a bare `0` stays a value.
    #[test]
    fn the_providers_stream_watchdog_sits_under_the_models_own() {
        use model::StreamWatchdog;
        let dog = |silence_secs, hard_limit_secs| {
            Some(StreamWatchdog {
                silence_secs,
                hard_limit_secs,
            })
        };
        let section = |stream_watchdog, models: Vec<(&str, Option<StreamWatchdog>)>| {
            config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some("http://127.0.0.1:9/v1".into()),
                stream_watchdog,
                models: models
                    .into_iter()
                    .map(|(name, stream_watchdog)| {
                        (
                            name.to_string(),
                            ModelSettings {
                                stream_watchdog,
                                ..ModelSettings::default()
                            },
                        )
                    })
                    .collect(),
                ..Default::default()
            }
        };
        let mut cfg = Config::default();
        cfg.providers.insert(
            ProviderName::new("wire").unwrap(),
            section(
                dog(Some(90), Some(300)),
                vec![
                    ("quiet", dog(Some(0), None)),
                    ("capped", dog(None, Some(120))),
                ],
            ),
        );
        cfg.providers.insert(
            ProviderName::new("bare").unwrap(),
            section(None, vec![("m", dog(Some(30), None))]),
        );
        let watchdog = |reference: &str| {
            resolve_model(&reference.parse().unwrap(), &cfg)
                .settings()
                .stream_watchdog
        };
        assert_eq!(
            watchdog("wire:plain"),
            dog(Some(90), Some(300)),
            "a model with none takes the provider's"
        );
        assert_eq!(
            watchdog("wire:quiet"),
            Some(StreamWatchdog {
                silence_secs: Some(0),
                hard_limit_secs: Some(300)
            }),
            "a model's 0 turns the silence limit off and keeps the provider's ceiling"
        );
        assert_eq!(
            watchdog("wire:capped"),
            Some(StreamWatchdog {
                silence_secs: Some(90),
                hard_limit_secs: Some(120)
            })
        );
        assert_eq!(
            watchdog("bare:m"),
            Some(StreamWatchdog {
                silence_secs: Some(30),
                hard_limit_secs: None
            }),
            "no provider setting leaves the model's as written"
        );
        assert_eq!(watchdog("bare:other"), None, "nothing set stays unset");
    }

    /// A provider section that names its engine skips detection: the name
    /// is taken as is, with no request (nothing listens on port 9).
    #[tokio::test]
    async fn a_named_engine_in_config_skips_detection() {
        let mut cfg = Config::default();
        cfg.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some("http://127.0.0.1:9/v1".into()),
                engine: Some(model::EngineChoice::Named(Engine::Sglang)),
                ..Default::default()
            },
        );
        assert_eq!(
            detect_model_engine(&"openai:m".parse().unwrap(), &cfg).await,
            Some(Engine::Sglang)
        );
    }

    /// What a frontend shows from config alone is what the live model
    /// reports: the official cloud's facts, a custom endpoint's learned
    /// window, and a configured window over both.
    #[test]
    fn model_limits_match_the_live_models() {
        use model::Model;
        let cloud = Config::default();
        let opus: ModelRef = "anthropic:claude-opus-5-5".parse().unwrap();
        assert_eq!(
            model_limits(&opus, &cloud),
            AnthropicProvider::anthropic("k")
                .model("claude-opus-5-5")
                .limits()
        );
        let gpt: ModelRef = "openai:gpt-4o".parse().unwrap();
        assert_eq!(
            model_limits(&gpt, &cloud),
            OpenAIProvider::openai("k").model("gpt-4o").limits()
        );

        let endpoint = "http://model-limits.test/v1";
        let mut local = Config::default();
        local.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some(endpoint.into()),
                ..Default::default()
            },
        );
        let qwen: ModelRef = "openai:qwen".parse().unwrap();
        assert_eq!(model_limits(&qwen, &local), model::ModelLimits::UNKNOWN);
        crate::context_window::remember_context_window(
            BackendProtocol::OpenAi,
            endpoint,
            "qwen",
            32_768,
        );
        let live = OpenAIProvider::with_base_url(endpoint, "k").model("qwen");
        assert_eq!(model_limits(&qwen, &local), live.limits());
        assert_eq!(
            model_limits(&qwen, &local).window,
            Some(model::Limit::new(32_768, model::LimitSource::Engine))
        );
        local.set_model_settings(
            &qwen,
            ModelSettings {
                context_window: Some(16_384),
                ..ModelSettings::default()
            },
        );
        assert_eq!(
            model_limits(&qwen, &local).window,
            Some(model::Limit::new(16_384, model::LimitSource::Configured))
        );
    }

    /// No configured `max_tokens` stays unconfigured, local or cloud: the
    /// agent sizes each request (`WindowPlan`), and the provider falls back
    /// to `UNSET_MAX_TOKENS` only for a request that names none. A floor
    /// written here would read as configured and pin every reply.
    #[test]
    fn an_unconfigured_max_tokens_stays_unconfigured() {
        let mut cfg = Config::default();
        cfg.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some("http://localhost:8000".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            resolve_model(&"openai:m".parse().unwrap(), &cfg)
                .settings()
                .max_tokens,
            None
        );
        // cloud OpenAI (no base_url) leaves max_tokens unset
        assert_eq!(
            resolve_model(&"openai:m".parse().unwrap(), &Config::default())
                .settings()
                .max_tokens,
            None
        );
    }

    /// Plain `http` is fine for loopback and private-network endpoints (the
    /// documented local-server use) and for any `https` URL; a public host
    /// over cleartext is refused with the fix named, unless opted in.
    #[test]
    fn cleartext_base_url_is_allowed_locally_and_refused_publicly() {
        let ok = |url: &str| check_base_url_transport(&ProviderName::openai(), url, false).is_ok();
        for url in [
            "http://localhost:11434/v1",
            "http://LOCALHOST:11434",
            "http://ollama.localhost/v1",
            "http://127.0.0.1:8000",
            "http://127.9.9.9",
            "http://10.0.0.7:8080/v1",
            "http://172.16.4.4",
            "http://192.168.1.20:11434/v1",
            "http://[::1]:8000",
            "http://[fd12::1]:8000",
            "http://[::ffff:192.168.1.20]:8000",
            "https://proxy.example.com/v1",
            "https://8.8.8.8",
        ] {
            assert!(ok(url), "{url} should be accepted");
        }
        for url in [
            "http://proxy.example.com/v1",
            "http://8.8.8.8/v1",
            "http://172.32.0.1",
            "http://[2001:db8::1]",
            "http://ollama.lan",
        ] {
            let error = check_base_url_transport(&ProviderName::anthropic(), url, false)
                .expect_err(&format!("{url} must be refused"));
            assert!(error.contains("https://"), "{error}");
            assert!(
                error.contains("providers.anthropic.allow_insecure_http"),
                "{error}"
            );
            // It names the config file that is really in force.
            let file = config::StorageDirs::lulu_home().config_file();
            assert!(error.contains(&file.display().to_string()), "{error}");
            // The documented opt-in lifts the refusal.
            assert!(check_base_url_transport(&ProviderName::anthropic(), url, true).is_ok());
        }
        assert!(check_base_url_transport(&ProviderName::openai(), "not a url", true).is_err());
    }

    /// A refused endpoint resolves to a handle whose every request carries the
    /// configuration error — the key never goes out over cleartext.
    #[tokio::test]
    async fn resolve_model_refuses_a_public_cleartext_endpoint() {
        use futures::StreamExt as _;
        let request = || model::CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };
        let mut cfg = Config::default();
        cfg.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some("http://proxy.example.com/v1".into()),
                ..Default::default()
            },
        );
        cfg.set_resolved_key(&ProviderName::openai(), Some(SecretString::from("k")));
        let model = resolve_model(&"openai:m".parse().unwrap(), &cfg);
        let error = model.complete(request()).await.unwrap_err().to_string();
        assert!(error.contains("allow_insecure_http"), "{error}");
        let error = model
            .stream(request())
            .next()
            .await
            .expect("one event")
            .unwrap_err()
            .to_string();
        assert!(error.contains("allow_insecure_http"), "{error}");
        assert!(
            list_models(&ProviderName::openai(), &cfg, Duration::from_secs(1))
                .await
                .unwrap_err()
                .to_string()
                .contains("allow_insecure_http"),
            "the model list goes through the same gate"
        );

        // The opt-in resolves a real provider handle (named after the model).
        cfg.providers
            .get_mut(&ProviderName::openai())
            .expect("provider entry")
            .allow_insecure_http = Some(true);
        assert_eq!(
            resolve_model(&"openai:m".parse().unwrap(), &cfg).name(),
            "m"
        );
    }

    fn named_provider(
        cfg: &mut Config,
        name: &str,
        protocol: BackendProtocol,
        base_url: &str,
    ) -> ProviderName {
        let name = ProviderName::new(name).unwrap();
        cfg.providers.insert(
            name.clone(),
            config::schema::ProviderConfig {
                protocol: Some(protocol),
                base_url: Some(base_url.to_string()),
                ..Default::default()
            },
        );
        cfg.set_resolved_key(&name, Some(SecretString::from("k")));
        name
    }

    /// A provider is whatever the user named it: the live model reports the
    /// protocol its entry resolved to AND the name it was built for.
    #[test]
    fn a_named_provider_resolves_with_its_protocol_and_its_name() {
        let mut cfg = Config::default();
        let groq = named_provider(
            &mut cfg,
            "Groq",
            BackendProtocol::OpenAi,
            "https://api.groq.com/openai",
        );
        let claude = named_provider(
            &mut cfg,
            "Claude Proxy",
            BackendProtocol::Anthropic,
            "https://claude.example",
        );
        let model = resolve_model(&"Groq:llama-3.3-70b".parse().unwrap(), &cfg);
        assert_eq!(model.name(), "llama-3.3-70b");
        assert_eq!(model.protocol(), Some(BackendProtocol::OpenAi));
        assert_eq!(model.provider(), Some(&groq));
        assert_eq!(model.endpoint(), "https://api.groq.com/openai/v1");
        let model = resolve_model(&"Claude Proxy:claude-x".parse().unwrap(), &cfg);
        assert_eq!(model.protocol(), Some(BackendProtocol::Anthropic));
        assert_eq!(model.provider(), Some(&claude));
        assert_eq!(model.endpoint(), "https://claude.example");
    }

    /// Five OpenAI-compatible providers, each at its own server: listing and
    /// reading metadata through each name answers with that server's models and
    /// window, and no provider overwrites another's state.
    #[tokio::test]
    async fn five_openai_compatible_providers_coexist() {
        let mut cfg = Config::default();
        let mut servers = Vec::new();
        for index in 0..5_usize {
            let window = 32_768 + index * 1_024;
            let body =
                format!(r#"{{"data":[{{"id":"model-{index}","context_length":{window}}}]}}"#);
            let (url, hits) = crate::http::serve_status_counting(200, body).await;
            let name = named_provider(
                &mut cfg,
                &format!("Provider {index}"),
                BackendProtocol::OpenAi,
                &url,
            );
            servers.push((name, window, hits));
        }
        // Ask them in a different order than they were declared, twice.
        for round in 0..2 {
            for index in [3, 0, 4, 1, 2] {
                let (name, window, _) = &servers[index];
                let model = format!("model-{index}");
                let listed = list_models(name, &cfg, Duration::from_secs(10))
                    .await
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                assert_eq!(
                    listed,
                    std::slice::from_ref(&model),
                    "round {round}: {name}"
                );
                let reference = ModelRef::new(name.clone(), model);
                assert_eq!(
                    preload_model_metadata(&reference, &cfg).await,
                    Some(*window),
                    "round {round}: {name} reads its own server's window"
                );
                assert_eq!(
                    model_limits(&reference, &cfg)
                        .window
                        .map(|limit| limit.tokens),
                    Some(*window),
                    "round {round}: {name} keeps its own window"
                );
            }
        }
        // Each server answered only its own provider's questions.
        for (name, _, hits) in &servers {
            assert!(
                hits.load(std::sync::atomic::Ordering::SeqCst) >= 2,
                "{name}"
            );
        }
    }

    /// What lulu learns about a server belongs to the endpoint and model, not
    /// to the name a provider was given: two names at one endpoint share the
    /// engine detected there and the input limit learned from an out-of-memory
    /// refusal; a name at another endpoint shares neither.
    #[tokio::test]
    async fn names_at_one_endpoint_share_what_is_learned_about_it() {
        let body = r#"{"data":[{"id":"shared-model"}]}"#;
        let (shared, shared_hits) = crate::http::serve_status_counting(200, body).await;
        let (elsewhere, elsewhere_hits) = crate::http::serve_status_counting(200, body).await;
        let mut cfg = Config::default();
        let a = named_provider(&mut cfg, "Name A", BackendProtocol::OpenAi, &shared);
        let b = named_provider(&mut cfg, "Name B", BackendProtocol::OpenAi, &shared);
        let c = named_provider(&mut cfg, "Name C", BackendProtocol::OpenAi, &elsewhere);
        let hits = |counter: &std::sync::atomic::AtomicUsize| {
            counter.load(std::sync::atomic::Ordering::SeqCst)
        };

        // Detection through A probes the shared server; through B it does not.
        let model = |name: &ProviderName| ModelRef::new(name.clone(), "shared-model");
        assert!(detect_model_engine(&model(&a), &cfg).await.is_some());
        let probed = hits(&shared_hits);
        assert!(probed > 0, "the first name probes the server");
        assert!(detect_model_engine(&model(&b), &cfg).await.is_some());
        assert_eq!(
            hits(&shared_hits),
            probed,
            "the second name reuses the detection"
        );
        // A name at another endpoint detects for itself.
        assert_eq!(hits(&elsewhere_hits), 0);
        assert!(detect_model_engine(&model(&c), &cfg).await.is_some());
        assert!(hits(&elsewhere_hits) > 0, "another endpoint is probed");

        crate::context_window::remember_memory_limit(
            BackendProtocol::OpenAi,
            &resolved_base_url(&a, &cfg),
            "shared-model",
            Some(13_000),
        );
        let input = |name: &ProviderName| model_limits(&model(name), &cfg).input;
        let learned = Some(model::Limit::new(13_000, model::LimitSource::Memory));
        assert_eq!(input(&a), learned);
        assert_eq!(
            input(&b),
            learned,
            "the other name at the endpoint shares it"
        );
        assert_eq!(input(&c), None, "another endpoint does not");
        assert_eq!(
            model_limits(&ModelRef::new(a, "another-model"), &cfg).input,
            None,
            "nor does another model"
        );
    }

    /// A name nothing configures never guesses a protocol: the handle's every
    /// request names the providers that do exist.
    #[tokio::test]
    async fn an_unknown_provider_name_fails_naming_the_configured_ones() {
        let mut cfg = Config::default();
        named_provider(
            &mut cfg,
            "Groq",
            BackendProtocol::OpenAi,
            "https://g.example",
        );
        let error = protocol_for(&ProviderName::new("Grok").unwrap(), &cfg).unwrap_err();
        assert!(error.contains("no provider named \"Grok\""), "{error}");
        assert!(error.contains("Groq"), "{error}");
        assert!(
            !error.contains("anthropic") && !error.contains("openai"),
            "only the configured ones are named: {error}"
        );

        let model = resolve_model(&"Grok:m".parse().unwrap(), &cfg);
        assert_eq!(model.protocol(), None);
        let request = model::CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };
        assert!(model
            .complete(request)
            .await
            .unwrap_err()
            .to_string()
            .contains("no provider named"));
        assert!(list_models(
            &ProviderName::new("Grok").unwrap(),
            &cfg,
            Duration::from_secs(1)
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("Groq"));
        assert_eq!(
            preload_model_metadata(&"Grok:m".parse().unwrap(), &cfg).await,
            None
        );
    }

    /// The legacy names resolve with no entry and no `protocol`, exactly as
    /// before providers had a protocol setting.
    #[test]
    fn the_legacy_names_resolve_without_a_protocol_setting() {
        let cfg = Config::default();
        assert_eq!(
            protocol_for(&ProviderName::anthropic(), &cfg),
            Ok(BackendProtocol::Anthropic)
        );
        assert_eq!(
            protocol_for(&ProviderName::openai(), &cfg),
            Ok(BackendProtocol::OpenAi)
        );
        assert_eq!(
            resolve_model(&"openai:gpt-x".parse().unwrap(), &cfg).protocol(),
            Some(BackendProtocol::OpenAi)
        );
    }

    #[tokio::test]
    async fn metadata_preload_reuses_configured_and_cached_windows() {
        let configured_model: ModelRef = "openai:configured-window".parse().unwrap();
        let mut configured = Config::default();
        configured.set_model_settings(
            &configured_model,
            ModelSettings {
                context_window: Some(65_536),
                ..ModelSettings::default()
            },
        );
        assert_eq!(
            preload_model_metadata(&configured_model, &configured).await,
            Some(65_536)
        );

        let cached_model = "cached-window";
        let endpoint = "http://cached-context-window.test/v1";
        let mut cached = Config::default();
        cached.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some(endpoint.to_string()),
                ..config::schema::ProviderConfig::default()
            },
        );
        crate::context_window::remember_context_window(
            BackendProtocol::OpenAi,
            endpoint,
            cached_model,
            32_768,
        );
        assert_eq!(
            preload_model_metadata(
                &ModelRef::new(ProviderName::openai(), cached_model),
                &cached
            )
            .await,
            Some(32_768)
        );
    }
}
