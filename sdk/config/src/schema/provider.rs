use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A provider's config: endpoint, the strict-tools toggle, whether a key is kept
/// in the OS keyring, and the models it knows (each model carries its own [`model::ModelSettings`]).
/// Replaces the old loose `HashMap<String, Value>` provider blob. A key is never
/// a field of this file's schema: see `has_keyring_secret`.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// The wire protocol this provider speaks: `openai-compatible` or
    /// `anthropic-compatible`. Optional only for the two legacy names
    /// (`anthropic`, `openai`), which stand for their namesake protocol; read it
    /// through [`Config::protocol_of`](super::Config::protocol_of).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<model::BackendProtocol>,
    /// A key for this provider is kept in the OS keyring (account
    /// `provider:<name>`). Not the truth (the keyring is): it lets boot skip the
    /// keyring entirely for a provider that never had a key (a local engine),
    /// so a keyless setup never meets a Keychain prompt or waits offline.
    /// Only the user-global file's value counts: a project file cannot choose
    /// which keyring entry is read, so the merge ignores it there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_keyring_secret: bool,
    /// An `api_key` an older config file held in plaintext. Read so the file
    /// still loads (the key serves the session and the boot migration moves it
    /// to the keyring). Not serialized: the writer puts back only a key the
    /// target file already held and the keyring has not verified. Take it with
    /// [`ProviderConfig::take_legacy_api_key`]. Only a file fills it: setting it in code does nothing at runtime (the loader is what
    /// turns it into a key the session holds; use `Config::set_resolved_key`).
    /// Public only because a struct with a private field cannot be built with
    /// `..Default::default()` by another crate.
    #[serde(default, rename = "api_key", skip_serializing)]
    pub legacy_api_key: Option<SecretString>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Allow a plain-`http` `base_url` to a host that is not loopback or on a
    /// private (RFC 1918 / unique-local) network. Off by default: the API key
    /// travels as a bearer header, and over cleartext to a public host anyone
    /// on the path can read it. Local servers (`localhost`, `127.0.0.1`,
    /// `192.168.x.x`, …) never need this; set it to `true` only for a
    /// deliberately cleartext proxy you control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_insecure_http: Option<bool>,
    /// The server behind `base_url` (`auto | <engine>`, see
    /// `docs/design/engines.md`): `auto` (also when unset) detects it from
    /// its answers; a named engine skips detection. Shapes how lulu reads the
    /// server's limits, counts its tokens and words its errors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<model::EngineChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constrain_tools: Option<bool>,
    /// Extra JSON fields merged verbatim into each chat-completions request body
    /// (`OpenAI` provider only). The escape hatch for endpoint-specific knobs lulu
    /// doesn't model - most importantly **grammar/JSON-schema-constrained
    /// decoding** on a local server (e.g. `vLLM` `{"guided_decoding_backend": ...}`
    /// or a `llama.cpp` `{"response_format": {...}}`/`grammar`), the strongest
    /// lever for stopping malformed tool calls on weak local models. Opt-in:
    /// absent = nothing added, so cloud endpoints never see an unknown field that
    /// 400s. User-supplied keys override lulu's computed body fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    /// Per-model settings, keyed by bare model name (no `provider:` prefix).
    #[serde(default)]
    pub models: HashMap<String, model::ModelSettings>,
}

impl ProviderConfig {
    /// Take the plaintext `api_key` an older config file held, leaving none
    /// behind: the migration moves it to the keyring and nothing else keeps it.
    pub fn take_legacy_api_key(&mut self) -> Option<SecretString> {
        self.legacy_api_key.take()
    }

    /// A copy of the plaintext `api_key` an older config file held, left in
    /// place (the session uses it until the migration moves it).
    pub(crate) fn legacy_key(&self) -> Option<SecretString> {
        use secrecy::ExposeSecret;
        self.legacy_api_key
            .as_ref()
            .filter(|key| !key.expose_secret().is_empty())
            .map(|key| SecretString::from(key.expose_secret().to_string()))
    }

    /// Whether an older config file still holds a plaintext `api_key` here.
    #[must_use]
    pub fn has_legacy_api_key(&self) -> bool {
        self.legacy_key().is_some()
    }
}

/// Hand-written so a provider's `api_key` is never printed verbatim (Config's
/// Debug lands in tracing events / panic messages).
impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("protocol", &self.protocol)
            .field("has_keyring_secret", &self.has_keyring_secret)
            .field(
                "legacy_api_key",
                &self.legacy_api_key.as_ref().map(|_| "***"),
            )
            .field("base_url", &self.base_url)
            .field("allow_insecure_http", &self.allow_insecure_http)
            .field("engine", &self.engine)
            .field("constrain_tools", &self.constrain_tools)
            .field("extra_body", &self.extra_body)
            .field("models", &self.models)
            .finish()
    }
}
