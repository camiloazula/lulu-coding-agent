use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

// ── Kinds (single source of truth for the `[redacted:<kind>]` label) ───────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    PrivateKey,
    AwsAccessKey,
    GithubToken,
    GitlabToken,
    SlackToken,
    StripeKey,
    SendgridKey,
    TwilioSid,
    GoogleApiKey,
    GoogleOauth,
    AnthropicKey,
    OpenAiKey,
    NpmToken,
    PypiToken,
    HuggingFace,
    DigitalOcean,
    Shopify,
    CratesIo,
    Jwt,
    BearerToken,
    BasicAuth,
    ConnectionString,
    UrlCredentials,
    GenericSecret,
    Email,
    Ssn,
    CreditCard,
    Phone,
    IpAddress,
    HighEntropy,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::PrivateKey => "private-key",
            Kind::AwsAccessKey => "aws-access-key",
            Kind::GithubToken => "github-token",
            Kind::GitlabToken => "gitlab-token",
            Kind::SlackToken => "slack-token",
            Kind::StripeKey => "stripe-key",
            Kind::SendgridKey => "sendgrid-key",
            Kind::TwilioSid => "twilio-sid",
            Kind::GoogleApiKey => "google-api-key",
            Kind::GoogleOauth => "google-oauth",
            Kind::AnthropicKey => "anthropic-key",
            Kind::OpenAiKey => "api-key",
            Kind::NpmToken => "npm-token",
            Kind::PypiToken => "pypi-token",
            Kind::HuggingFace => "huggingface-token",
            Kind::DigitalOcean => "digitalocean-token",
            Kind::Shopify => "shopify-token",
            Kind::CratesIo => "crates-io-token",
            Kind::Jwt => "jwt",
            Kind::BearerToken => "bearer-token",
            Kind::BasicAuth => "basic-auth",
            Kind::ConnectionString => "connection-string",
            Kind::UrlCredentials => "url-credentials",
            Kind::GenericSecret => "secret",
            Kind::Email => "email",
            Kind::Ssn => "ssn",
            Kind::CreditCard => "credit-card",
            Kind::Phone => "phone",
            Kind::IpAddress => "ip",
            Kind::HighEntropy => "high-entropy",
        }
    }

    fn placeholder(self) -> String {
        format!("[redacted:{}]", self.as_str())
    }
}

/// `NoExpand` needs a `&str`; intern each kind's placeholder once so we hand it a
/// `'static` reference without per-call allocation.
pub(super) fn leak_placeholder(kind: Kind) -> &'static str {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(s) = g.get(kind.as_str()) {
        return s;
    }
    let leaked: &'static str = Box::leak(kind.placeholder().into_boxed_str());
    g.insert(kind.as_str(), leaked);
    leaked
}
