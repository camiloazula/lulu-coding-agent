use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::HashMap;

/// A provider's config: credentials, endpoint, the strict-tools toggle, and the
/// models it knows (each model carries its own [`model::ModelSettings`]).
/// Replaces the old loose `HashMap<String, Value>` provider blob.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// The wire protocol this provider speaks: `openai-compatible` or
    /// `anthropic-compatible`. Optional only for the two legacy names
    /// (`anthropic`, `openai`), which stand for their namesake protocol; read it
    /// through [`Config::protocol_of`](super::Config::protocol_of).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<model::BackendProtocol>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_secret_string_option"
    )]
    pub api_key: Option<SecretString>,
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

#[allow(
    clippy::ref_option,
    reason = "serde serialize_with hooks receive a reference to the field value"
)]
fn serialize_secret_string_option<S>(
    value: &Option<SecretString>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    // Config files are the intended persistence boundary for provider
    // credentials and are written owner-only (0600) by `save_config_to_path`.
    // `secrecy` deliberately withholds a blanket Serialize impl, so this field
    // exposes the secret only for that explicit on-disk representation.
    value
        .as_ref()
        .map(ExposeSecret::expose_secret)
        .serialize(serializer)
}

/// Hand-written so a provider's `api_key` is never printed verbatim (Config's
/// Debug lands in tracing events / panic messages).
impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("protocol", &self.protocol)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("base_url", &self.base_url)
            .field("allow_insecure_http", &self.allow_insecure_http)
            .field("engine", &self.engine)
            .field("constrain_tools", &self.constrain_tools)
            .field("extra_body", &self.extra_body)
            .field("models", &self.models)
            .finish()
    }
}
