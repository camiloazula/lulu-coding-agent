//! `web-search-core` — the shared contract and HTTP plumbing for the keyed
//! `Slot("web-search")` search backends (`capability-web-search-exa`,
//! `capability-web-search-tavily`, `capability-web-search-langsearch`).
//!
//! Every web backend must expose an identical `web_search(query, max_results)`
//! tool so that switching the slot pick in `/capabilities` is a drop-in
//! replacement for the model. [`WebSearchArgs`] is that contract's single
//! source of truth: backends share the type (and therefore the JSON schema)
//! instead of coincidentally re-declaring it. The API-key handling and the
//! capped JSON POST likewise live here once so a fix cannot land in one
//! backend and silently miss its sibling.
//!
//! `DuckDuckGo` uses a different, keyless HTTP stack, but still shares this tool
//! argument contract so every selectable backend exposes the same schema.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use capabilities_core::CapabilitySetting;
use model::ToolDef;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tool_macro::ToolArgs;

/// Arguments for the `web_search` tool — the shared, load-bearing interface of
/// every `Slot("web-search")` backend. Field names and `#[field]` descriptions feed
/// the JSON schema the model sees, so they must not drift between backends.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub struct WebSearchArgs {
    #[field(description = "Search query.")]
    pub query: String,
    #[field(
        description = "Results to return, within the schema's range; a count outside it is an error."
    )]
    pub max_results: Option<u64>,
}

/// Default result count shared by every backend.
pub const DEFAULT_RESULTS: u64 = 10;
pub const CONFIG_API_KEY: &str = "api_key";
pub const CONFIG_MAX_RESULTS: &str = "max_results";

/// The tool argument the bounds below are published on.
const MAX_RESULTS_ARG: &str = "max_results";

/// The API-key setting every keyed backend shares.
pub const API_KEY_SETTING: CapabilitySetting =
    CapabilitySetting::text(CONFIG_API_KEY, "API key", "", true);

/// The `max_results` setting of a backend that returns at most `max` results:
/// the panel refuses a larger value, so the configured default is always one
/// the backend accepts.
#[must_use]
pub const fn max_results_setting(max: u64) -> CapabilitySetting {
    CapabilitySetting::optional_positive_integer(
        CONFIG_MAX_RESULTS,
        "Max results per search",
        DEFAULT_RESULTS,
    )
    .with_max(max)
}

/// Bound the whole request round-trip so a hung endpoint can't wedge the tool
/// — and the agent turn — indefinitely (M14).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Bound on the TCP/TLS connect alone, so an unreachable endpoint fails fast
/// instead of spending the whole request budget on the handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Hard ceiling on the response body we'll buffer (M14).
const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;

/// Accept a requested result count only inside a backend's `1..=max` range.
/// A count outside it is the model's mistake and is reported, not corrected:
/// a clamp would hide the limit and the model would ask for it again.
///
/// # Errors
/// The message names the accepted range and the value received.
pub fn check_results(requested: u64, max: u64) -> Result<u64, String> {
    if (1..=max).contains(&requested) {
        Ok(requested)
    } else {
        Err(format!(
            "{MAX_RESULTS_ARG} must be between 1 and {max} (got {requested})"
        ))
    }
}

/// Publish a backend's `max_results` bounds in a tool's input schema, so the
/// model reads the range and the default instead of finding them by error.
/// `default` is left out when `None`. A tool whose schema has no
/// `max_results` property is left untouched.
pub fn advertise_result_range(def: &mut ToolDef, max: u64, default: Option<u64>) {
    let Some(property) = def
        .parameters
        .pointer_mut(&format!("/properties/{MAX_RESULTS_ARG}"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    property.insert("minimum".into(), 1.into());
    property.insert("maximum".into(), max.into());
    match default {
        Some(default) => property.insert("default".into(), default.into()),
        None => property.remove("default"),
    };
}

/// A backend's API-key slot: seeded from the capability config by
/// `Capability::configure`, with an environment-variable fallback resolved per
/// call. Shared so the precedence and the actionable missing-key error are
/// identical across backends.
#[derive(Clone, Default)]
pub struct ApiKeySlot {
    key: Arc<RwLock<Option<String>>>,
}

impl ApiKeySlot {
    /// Re-seed from the merged runtime config
    /// (`capabilities.<cap>.configurations.<key>`). An empty/whitespace value
    /// clears the slot, so removing the key from config takes effect live.
    pub fn seed_from_config(&self, cfg: &config::Config, cap_name: &str, config_key: &str) {
        let key = cfg.capability_config_str(cap_name, config_key, "");
        let key = key.trim();
        *self.key.write().unwrap_or_else(PoisonError::into_inner) =
            (!key.is_empty()).then(|| key.to_string());
    }

    /// Config value first, then the `env_var` environment variable. A missing
    /// key is an actionable error naming both fixes — never an empty result
    /// set (a zero from a misconfigured tool must not read as "no results
    /// exist").
    pub fn resolve(
        &self,
        cap_name: &str,
        config_key: &str,
        env_var: &str,
    ) -> Result<String, String> {
        if let Some(key) = self
            .key
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Ok(key);
        }
        match std::env::var(env_var) {
            Ok(key) if !key.trim().is_empty() => Ok(key.trim().to_string()),
            _ => Err(format!(
                "no {cap_name} API key configured: set `capabilities.{cap_name}.configurations.{config_key}` in {} or export {env_var}",
                config::StorageDirs::lulu_home().config_file().display()
            )),
        }
    }

    /// Whether a config-seeded key is currently present (env fallback not
    /// consulted). For tests and diagnostics.
    #[must_use]
    pub fn is_seeded(&self) -> bool {
        self.key
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

/// What the `max_results` setting holds: nothing, a count, or a value that is
/// not a count. The last is kept (not read as "unset") so a search can say the
/// setting is wrong instead of quietly using the default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum ConfiguredLimit {
    #[default]
    Unset,
    Set(u64),
    /// The stored value, as text.
    Invalid(String),
}

/// A backend's `max_results` setting, seeded by `Capability::configure` and
/// shared with the tool handlers.
#[derive(Clone, Default)]
pub struct ResultLimitSlot {
    limit: Arc<RwLock<ConfiguredLimit>>,
}

impl ResultLimitSlot {
    pub fn seed_from_config(&self, cfg: &config::Config, cap_name: &str, config_key: &str) {
        let limit = parse_result_limit(
            cfg.capabilities
                .get(cap_name)
                .and_then(|entry| entry.configurations.get(config_key)),
        );
        if let ConfiguredLimit::Invalid(raw) = &limit {
            tracing::warn!(
                capability = cap_name,
                value = raw.as_str(),
                "{config_key} is not a positive whole number; searches that rely on it will fail until it is fixed"
            );
        }
        *self.limit.write().unwrap_or_else(PoisonError::into_inner) = limit;
    }

    /// The count to search for. The model's `requested` count wins and must be
    /// in `1..=max`; with none, the configured count (else
    /// [`DEFAULT_RESULTS`]) applies and must be in range too.
    ///
    /// # Errors
    /// A message for the model naming the accepted range, or the setting that
    /// is wrong when it is the setting that is out of range.
    pub fn resolve(&self, requested: Option<u64>, max: u64) -> Result<u64, String> {
        if let Some(requested) = requested {
            return check_results(requested, max);
        }
        match &*self.limit.read().unwrap_or_else(PoisonError::into_inner) {
            ConfiguredLimit::Unset => Ok(DEFAULT_RESULTS),
            ConfiguredLimit::Set(count) if *count <= max => Ok(*count),
            ConfiguredLimit::Set(count) => Err(format!(
                "the configured {CONFIG_MAX_RESULTS} ({count}) is above this backend's limit of {max}; \
                 pass {MAX_RESULTS_ARG} between 1 and {max}, or ask the user to lower the setting"
            )),
            ConfiguredLimit::Invalid(raw) => Err(format!(
                "the configured {CONFIG_MAX_RESULTS} ({raw}) is not a positive whole number; \
                 pass {MAX_RESULTS_ARG} between 1 and {max}, or ask the user to fix the setting"
            )),
        }
    }

    /// The configured count, when the setting holds a valid one.
    #[must_use]
    pub fn configured(&self) -> Option<u64> {
        match &*self.limit.read().unwrap_or_else(PoisonError::into_inner) {
            ConfiguredLimit::Set(count) => Some(*count),
            _ => None,
        }
    }

    /// Publish this backend's range on the `tools` among a request's tool
    /// schemas, with the default the next search without a count will use.
    /// The default is left out when the setting is wrong, so the schema never
    /// promises a count a search would refuse.
    pub fn advertise(&self, defs: &mut [ToolDef], tools: &[&str], max: u64) {
        let default = match &*self.limit.read().unwrap_or_else(PoisonError::into_inner) {
            ConfiguredLimit::Unset => Some(DEFAULT_RESULTS),
            ConfiguredLimit::Set(count) if *count <= max => Some(*count),
            _ => None,
        };
        for def in defs
            .iter_mut()
            .filter(|def| tools.contains(&def.name.as_str()))
        {
            advertise_result_range(def, max, default);
        }
    }
}

fn parse_result_limit(value: Option<&Value>) -> ConfiguredLimit {
    let positive = |count: Option<u64>, raw: String| {
        count
            .filter(|count| *count > 0)
            .map_or(ConfiguredLimit::Invalid(raw), ConfiguredLimit::Set)
    };
    match value {
        None | Some(Value::Null) => ConfiguredLimit::Unset,
        Some(Value::String(text)) if text.trim().is_empty() => ConfiguredLimit::Unset,
        Some(Value::Number(number)) => positive(number.as_u64(), number.to_string()),
        Some(Value::String(text)) => positive(text.trim().parse().ok(), text.trim().to_string()),
        Some(other) => ConfiguredLimit::Invalid(other.to_string()),
    }
}

/// How a backend authenticates its HTTP requests.
#[derive(Clone, Copy)]
pub enum Auth<'a> {
    /// `x-api-key: <key>` header (Exa).
    XApiKey(&'a str),
    /// `Authorization: Bearer <key>` header (Tavily, `LangSearch`).
    Bearer(&'a str),
}

/// A failed [`post_json`]: the message the model sees, and the HTTP status
/// when the server answered one, so a backend can explain a status its API
/// gives a meaning (`LangSearch`'s 429 is a daily allowance). It converts into
/// the `String` a tool error envelope takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    /// The HTTP status of a non-2xx answer; `None` for a transport, redirect,
    /// size or JSON failure.
    pub status: Option<u16>,
    pub message: String,
}

impl ApiError {
    fn other(message: impl Into<String>) -> Self {
        Self {
            status: None,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<ApiError> for String {
    fn from(error: ApiError) -> Self {
        error.message
    }
}

/// How many times a request is sent at most: the first try and two retries.
const MAX_ATTEMPTS: u32 = 3;

/// The wait before the first retry; each later retry waits twice as long.
/// Tests wait a fraction of it, so the retry tests do not sleep for seconds.
#[cfg(not(test))]
const RETRY_BASE: Duration = Duration::from_millis(250);
#[cfg(test)]
const RETRY_BASE: Duration = Duration::from_millis(10);

/// A retry is sent only if this much of the request's time budget is left
/// after its wait: an attempt with less would only time out.
const MIN_ATTEMPT_TIME: Duration = Duration::from_secs(2);

/// Whether an answer with this status is worth sending again: a server error
/// the API's next answer may not repeat. A client error (400, 401, 403, 429)
/// would come back the same, so it is never retried.
fn is_retryable(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 500 | 502 | 503 | 504)
}

/// The wait before retry `attempt` (1-based): [`RETRY_BASE`] doubled per
/// earlier retry, plus up to half of it again as jitter so clients that failed
/// together do not come back together.
fn retry_delay(attempt: u32) -> Duration {
    let base = RETRY_BASE * 2_u32.saturating_pow(attempt.saturating_sub(1));
    let half = u64::try_from(base.as_millis() / 2).unwrap_or(0).max(1);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| u64::from(elapsed.subsec_nanos()));
    base + Duration::from_millis(seed % half)
}

/// POST a JSON body to `url` and parse the JSON response, enforcing the shared
/// timeout and body-size cap. Non-2xx responses surface `service` + HTTP
/// status + a body snippet so the model (and user) can see quota/auth errors
/// verbatim. A redirect is followed only within the host asked
/// ([`keyed_http::same_host_redirects`]): the key is a header that reqwest's default
/// policy would keep across hosts, so the server must not be able to pass it on.
/// A refused redirect is an error that says so.
///
/// A server error (500, 502, 503, 504) is retried up to [`MAX_ATTEMPTS`] in
/// all, after a short backoff with jitter. Every attempt shares the one
/// [`REQUEST_TIMEOUT`] budget, so retrying never makes a search slower than a
/// single request could be: a gateway that answers 504 after 14 seconds is
/// not asked again. Nothing else is retried: not a client error, which would
/// come back the same, and not a timeout or a failed connection.
///
/// # Errors
/// An [`ApiError`] carrying the message, and the status of a non-2xx answer.
pub async fn post_json<B: Serialize, T: DeserializeOwned>(
    service: &str,
    url: &str,
    auth: Auth<'_>,
    body: &B,
) -> Result<T, ApiError> {
    post_json_within(service, url, auth, body, REQUEST_TIMEOUT).await
}

/// [`post_json`] with every attempt inside `budget`.
async fn post_json_within<B: Serialize, T: DeserializeOwned>(
    service: &str,
    url: &str,
    auth: Auth<'_>,
    body: &B,
    budget: Duration,
) -> Result<T, ApiError> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(keyed_http::same_host_redirects())
        .build()
        .map_err(|e| ApiError::other(format!("could not build HTTP client: {e}")))?;
    let deadline = Instant::now() + budget;
    let mut attempt = 1;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let request = client.post(url).timeout(left);
        let request = match auth {
            Auth::XApiKey(key) => request.header("x-api-key", key),
            Auth::Bearer(key) => request.bearer_auth(key),
        };
        let resp = request.json(body).send().await.map_err(|e| {
            ApiError::other(if e.is_redirect() {
                format!("{service}: {}", keyed_http::REDIRECT_REFUSED)
            } else {
                e.to_string()
            })
        })?;
        let status = resp.status();
        let bytes = read_body_capped(resp).await.map_err(ApiError::other)?;
        if status.is_success() {
            return serde_json::from_slice(&bytes).map_err(|e| {
                ApiError::other(format!("{service} API returned unexpected JSON: {e}"))
            });
        }
        let delay = retry_delay(attempt);
        let left = deadline.saturating_duration_since(Instant::now());
        if is_retryable(status)
            && attempt < MAX_ATTEMPTS
            && left.saturating_sub(delay) >= MIN_ATTEMPT_TIME
        {
            tracing::info!(service, %status, attempt, "retrying a server error");
            tokio::time::sleep(delay).await;
            attempt += 1;
            continue;
        }
        let snippet: String = String::from_utf8_lossy(&bytes).chars().take(400).collect();
        let tries = if attempt > 1 {
            format!(" after {attempt} attempts")
        } else {
            String::new()
        };
        return Err(ApiError {
            status: Some(status.as_u16()),
            message: format!("{service} API error (HTTP {status}){tries}: {snippet}"),
        });
    }
}

/// Read a response body with the size cap (M14): reject an over-large declared
/// `Content-Length` up front, then stream and re-check the running total so a
/// missing or dishonest length header still can't overshoot.
async fn read_body_capped(mut resp: reqwest::Response) -> Result<Vec<u8>, String> {
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_BODY_BYTES as u64)
    {
        return Err("response exceeds size cap".to_string());
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err("response exceeds size cap".to_string());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod loopback;
#[cfg(test)]
mod redirect_tests;
#[cfg(test)]
mod retry_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_outside_the_range_is_refused_not_corrected() {
        assert_eq!(check_results(1, 20), Ok(1));
        assert_eq!(check_results(20, 20), Ok(20));
        assert_eq!(
            check_results(0, 20).unwrap_err(),
            "max_results must be between 1 and 20 (got 0)"
        );
        assert_eq!(
            check_results(21, 20).unwrap_err(),
            "max_results must be between 1 and 20 (got 21)"
        );
        assert_eq!(check_results(100, 100), Ok(100));
        assert!(check_results(101, 100).is_err());
    }

    #[test]
    fn setting_metadata_owns_canonical_keys_and_defaults() {
        let setting = max_results_setting(20);
        assert_eq!(setting.key(), CONFIG_MAX_RESULTS);
        assert_eq!(
            setting.default().to_json(),
            serde_json::json!(DEFAULT_RESULTS)
        );
        assert_eq!(setting.default_config_value(), serde_json::json!(""));
        assert_eq!(setting.max(), Some(20));
        assert_eq!(
            setting.normalize_input("21").unwrap_err().to_string(),
            "must be between 1 and 20",
            "above the backend"
        );
        assert_eq!(API_KEY_SETTING.key(), CONFIG_API_KEY);
        assert!(API_KEY_SETTING.sensitive());
    }

    #[test]
    fn api_key_slot_seeds_and_clears_from_config() {
        let slot = ApiKeySlot::default();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str("web-search-test", "api_key", "k-123");
        slot.seed_from_config(&cfg, "web-search-test", "api_key");
        assert_eq!(
            slot.resolve("web-search-test", "api_key", "LULU_TEST_NO_SUCH_VAR")
                .unwrap(),
            "k-123"
        );

        // Empty key in config clears the seed (live config edit).
        slot.seed_from_config(&config::Config::default(), "web-search-test", "api_key");
        assert!(!slot.is_seeded());
    }

    #[test]
    fn missing_key_error_names_both_fixes() {
        let slot = ApiKeySlot::default();
        let err = slot
            .resolve("web-search-test", "api_key", "LULU_TEST_NO_SUCH_VAR")
            .unwrap_err();
        assert!(err.contains("capabilities.web-search-test.configurations.api_key"));
        assert!(err.contains("LULU_TEST_NO_SUCH_VAR"));
        // It names the config file that is really in force.
        let file = config::StorageDirs::lulu_home().config_file();
        assert!(err.contains(&file.display().to_string()), "{err}");
    }

    fn seeded(value: &str) -> ResultLimitSlot {
        let slot = ResultLimitSlot::default();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str("web-search-test", CONFIG_MAX_RESULTS, value);
        slot.seed_from_config(&cfg, "web-search-test", CONFIG_MAX_RESULTS);
        slot
    }

    #[test]
    fn result_limit_slot_seeds_from_config_and_validates() {
        let slot = seeded("12");
        assert_eq!(slot.configured(), Some(12));
        assert_eq!(slot.resolve(None, 100), Ok(12));
        assert_eq!(slot.resolve(Some(3), 100), Ok(3));
        assert_eq!(
            slot.resolve(Some(101), 100).unwrap_err(),
            "max_results must be between 1 and 100 (got 101)"
        );

        let cleared = seeded("");
        assert_eq!(cleared.configured(), None);
        assert_eq!(cleared.resolve(None, 100), Ok(DEFAULT_RESULTS));
        assert_eq!(
            ResultLimitSlot::default().resolve(None, 20),
            Ok(DEFAULT_RESULTS),
            "a slot nothing seeded uses the default"
        );
    }

    #[test]
    fn a_configured_count_the_backend_refuses_is_reported() {
        let above = seeded("500");
        let error = above.resolve(None, 20).unwrap_err();
        assert!(error.contains("configured max_results (500)"), "{error}");
        assert!(error.contains("limit of 20"), "{error}");
        assert_eq!(
            above.resolve(Some(5), 20),
            Ok(5),
            "a count the model passes does not depend on the setting"
        );
    }

    #[test]
    fn a_configured_value_that_is_not_a_count_is_reported_not_dropped() {
        for raw in ["0", "abc", "-3", "1.5"] {
            let slot = seeded(raw);
            assert_eq!(slot.configured(), None, "{raw}");
            let error = slot.resolve(None, 20).unwrap_err();
            assert!(
                error.contains(&format!(
                    "max_results ({raw}) is not a positive whole number"
                )),
                "{raw}: {error}"
            );
        }
    }

    fn search_def() -> ToolDef {
        ToolDef::new(
            "web_search",
            "Search",
            serde_json::to_value(schemars::schema_for!(WebSearchArgs)).unwrap(),
        )
    }

    fn max_results_property(def: &ToolDef) -> &Value {
        &def.parameters["properties"][MAX_RESULTS_ARG]
    }

    #[test]
    fn the_schema_carries_minimum_maximum_and_default() {
        let mut def = search_def();
        advertise_result_range(&mut def, 20, Some(10));
        let property = max_results_property(&def);
        assert_eq!(property["minimum"], 1);
        assert_eq!(property["maximum"], 20);
        assert_eq!(property["default"], 10);
        assert_eq!(
            property["description"],
            "Results to return, within the schema's range; a count outside it is an error."
        );

        advertise_result_range(&mut def, 100, None);
        let property = max_results_property(&def);
        assert_eq!(property["maximum"], 100);
        assert!(property.get("default").is_none(), "{property}");
    }

    #[test]
    fn a_schema_without_the_argument_is_left_alone() {
        let mut def = ToolDef::new(
            "instant_answer",
            "Look up",
            serde_json::json!({"type": "object", "properties": {"query": {"type": "string"}}}),
        );
        let before = def.parameters.clone();
        advertise_result_range(&mut def, 20, Some(10));
        assert_eq!(def.parameters, before);
    }

    #[test]
    fn the_slot_advertises_its_configured_default_on_the_named_tools_only() {
        let mut other = ToolDef::new(
            "find_similar",
            "Similar",
            serde_json::to_value(schemars::schema_for!(WebSearchArgs)).unwrap(),
        );
        other.name = "other".into();
        let untouched = other.parameters.clone();
        let mut defs = vec![search_def(), other];

        seeded("13").advertise(&mut defs, &["web_search"], 20);
        assert_eq!(max_results_property(&defs[0])["default"], 13);
        assert_eq!(max_results_property(&defs[0])["maximum"], 20);
        assert_eq!(defs[1].parameters, untouched, "a tool not named");

        seeded("").advertise(&mut defs, &["web_search"], 20);
        assert_eq!(max_results_property(&defs[0])["default"], DEFAULT_RESULTS);

        seeded("500").advertise(&mut defs, &["web_search"], 20);
        assert!(
            max_results_property(&defs[0]).get("default").is_none(),
            "no default is promised when the setting is out of range"
        );
        assert_eq!(max_results_property(&defs[0])["maximum"], 20);
    }
}
