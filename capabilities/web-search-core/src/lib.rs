//! `web-search-core` — the shared contract and HTTP plumbing for the keyed
//! `Slot("web-search")` search backends (`capability-web-search-exa`,
//! `capability-web-search-tavily`).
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
use std::time::Duration;

use capabilities_core::CapabilitySetting;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Arguments for the `web_search` tool — the shared, load-bearing interface of
/// every `Slot("web-search")` backend. Field names and doc comments feed the JSON
/// schema the model sees, so they must not drift between backends.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WebSearchArgs {
    /// Search query.
    pub query: String,
    /// Max results (default 10, unless the selected backend has a configured result limit).
    pub max_results: Option<u64>,
}

/// Default result count shared by every backend.
pub const DEFAULT_RESULTS: u64 = 10;
pub const CONFIG_API_KEY: &str = "api_key";
pub const CONFIG_MAX_RESULTS: &str = "max_results";

const API_KEY_SETTING: CapabilitySetting =
    CapabilitySetting::text(CONFIG_API_KEY, "API key", "", true);
const MAX_RESULTS_SETTING: CapabilitySetting = CapabilitySetting::optional_positive_integer(
    CONFIG_MAX_RESULTS,
    "Max results per search",
    DEFAULT_RESULTS,
);

/// Settings shared by API-key-backed web search capabilities.
pub const KEYED_WEB_SEARCH_SETTINGS: &[CapabilitySetting] = &[API_KEY_SETTING, MAX_RESULTS_SETTING];

/// Settings shared by keyless web search capabilities.
pub const KEYLESS_WEB_SEARCH_SETTINGS: &[CapabilitySetting] = &[MAX_RESULTS_SETTING];

/// Bound the whole request round-trip so a hung endpoint can't wedge the tool
/// — and the agent turn — indefinitely (M14).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Bound on the TCP/TLS connect alone, so an unreachable endpoint fails fast
/// instead of spending the whole request budget on the handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Hard ceiling on the response body we'll buffer (M14).
const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;

/// Clamp a requested result count into a backend's accepted `1..=max` range,
/// defaulting to [`DEFAULT_RESULTS`].
#[must_use]
pub fn clamp_results(requested: Option<u64>, max: u64) -> u64 {
    requested.unwrap_or(DEFAULT_RESULTS).clamp(1, max)
}

#[must_use]
pub fn clamp_results_with_default(requested: Option<u64>, default: u64, max: u64) -> u64 {
    requested.unwrap_or(default).clamp(1, max)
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

#[derive(Clone, Default)]
pub struct ResultLimitSlot {
    limit: Arc<RwLock<Option<u64>>>,
}

impl ResultLimitSlot {
    pub fn seed_from_config(&self, cfg: &config::Config, cap_name: &str, config_key: &str) {
        let limit = cfg
            .capabilities
            .get(cap_name)
            .and_then(|entry| entry.configurations.get(config_key))
            .and_then(parse_result_limit);
        *self.limit.write().unwrap_or_else(PoisonError::into_inner) = limit;
    }

    #[must_use]
    pub fn resolve(&self, requested: Option<u64>, max: u64) -> u64 {
        let configured = *self.limit.read().unwrap_or_else(PoisonError::into_inner);
        clamp_results_with_default(requested, configured.unwrap_or(DEFAULT_RESULTS), max)
    }

    #[must_use]
    pub fn configured(&self) -> Option<u64> {
        *self.limit.read().unwrap_or_else(PoisonError::into_inner)
    }
}

fn parse_result_limit(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64().filter(|n| *n > 0),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<u64>().ok().filter(|n| *n > 0)
            }
        }
        _ => None,
    }
}

/// How a backend authenticates its HTTP requests.
pub enum Auth<'a> {
    /// `x-api-key: <key>` header (Exa).
    XApiKey(&'a str),
    /// `Authorization: Bearer <key>` header (Tavily).
    Bearer(&'a str),
}

/// POST a JSON body to `url` and parse the JSON response, enforcing the shared
/// timeout and body-size cap. Non-2xx responses surface `service` + HTTP
/// status + a body snippet so the model (and user) can see quota/auth errors
/// verbatim. A redirect is followed only within the host asked
/// ([`keyed_http::same_host_redirects`]): the key is a header that reqwest's default
/// policy would keep across hosts, so the server must not be able to pass it on.
/// A refused redirect is an error that says so.
pub async fn post_json<B: Serialize, T: DeserializeOwned>(
    service: &str,
    url: &str,
    auth: Auth<'_>,
    body: &B,
) -> Result<T, String> {
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(keyed_http::same_host_redirects())
        .build()
        .map_err(|e| format!("could not build HTTP client: {e}"))?;
    let request = client.post(url);
    let request = match auth {
        Auth::XApiKey(key) => request.header("x-api-key", key),
        Auth::Bearer(key) => request.bearer_auth(key),
    };
    let resp = request.json(body).send().await.map_err(|e| {
        if e.is_redirect() {
            format!("{service}: {}", keyed_http::REDIRECT_REFUSED)
        } else {
            e.to_string()
        }
    })?;
    let status = resp.status();
    let bytes = read_body_capped(resp).await?;
    if !status.is_success() {
        let snippet: String = String::from_utf8_lossy(&bytes).chars().take(400).collect();
        return Err(format!("{service} API error (HTTP {status}): {snippet}"));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("{service} API returned unexpected JSON: {e}"))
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
mod redirect_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_into_backend_range() {
        assert_eq!(clamp_results(None, 100), DEFAULT_RESULTS);
        assert_eq!(clamp_results(Some(0), 100), 1, "minimum is 1");
        assert_eq!(clamp_results(Some(500), 100), 100);
        assert_eq!(clamp_results(Some(500), 20), 20);
        assert_eq!(clamp_results(Some(7), 20), 7);
    }

    #[test]
    fn setting_metadata_owns_canonical_keys_and_defaults() {
        assert_eq!(KEYLESS_WEB_SEARCH_SETTINGS[0].key(), CONFIG_MAX_RESULTS);
        assert_eq!(
            KEYLESS_WEB_SEARCH_SETTINGS[0].default().to_json(),
            serde_json::json!(DEFAULT_RESULTS)
        );
        assert_eq!(
            KEYLESS_WEB_SEARCH_SETTINGS[0].default_config_value(),
            serde_json::json!("")
        );
        assert_eq!(KEYED_WEB_SEARCH_SETTINGS[0].key(), CONFIG_API_KEY);
        assert!(KEYED_WEB_SEARCH_SETTINGS[0].sensitive());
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

    #[test]
    fn result_limit_slot_seeds_from_config_and_clamps() {
        let slot = ResultLimitSlot::default();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str("web-search-test", CONFIG_MAX_RESULTS, "12");
        slot.seed_from_config(&cfg, "web-search-test", CONFIG_MAX_RESULTS);

        assert_eq!(slot.configured(), Some(12));
        assert_eq!(slot.resolve(None, 100), 12);
        assert_eq!(slot.resolve(Some(3), 100), 3);
        assert_eq!(slot.resolve(None, 5), 5);

        cfg.set_capability_config_str("web-search-test", CONFIG_MAX_RESULTS, "");
        slot.seed_from_config(&cfg, "web-search-test", CONFIG_MAX_RESULTS);
        assert_eq!(slot.configured(), None);
        assert_eq!(slot.resolve(None, 100), DEFAULT_RESULTS);
    }
}
