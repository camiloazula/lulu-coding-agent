//! Where the install gate asks whether a package exists.

use std::sync::OnceLock;
use std::time::Duration;

use async_trait::async_trait;

use crate::install::Ecosystem;

/// Timeout for a single package-registry lookup (the install gate). Kept short:
/// a slow or unreachable registry must not stall a tool dispatch — it fails to
/// "can't verify" and abstains.
const REGISTRY_TIMEOUT: Duration = Duration::from_secs(4);
/// Bound on the connect alone; it can never exceed the request budget, so it
/// only matters as an explicit guard if `REGISTRY_TIMEOUT` is ever raised.
const REGISTRY_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Answers whether a package is on a registry. The capability asks the real
/// registries over HTTP ([`HttpRegistry`]); a test that must not reach the
/// network gives it an answer of its own ([`crate::register_with_registry`]).
#[async_trait]
pub trait PackageRegistry: Send + Sync {
    /// `Some(true)`/`Some(false)` when the registry definitively reports the
    /// package present/absent; `None` when that cannot be determined.
    async fn exists(&self, ecosystem: Ecosystem, name: &str) -> Option<bool>;
}

/// The registries over HTTP (`PyPI`, npm, crates.io). The client is built on
/// first actual use rather than eagerly: most turns never run a `bash`
/// install command, so most capability instances (one per capability
/// rediscovery: a `/model` switch, a config reload) would otherwise pay a
/// TLS/connection-pool init for a client that's never used. `None` once built
/// means the client failed to build: the lookup then abstains (fail toward
/// not-blocking, since the permission gate still authorizes the install
/// downstream).
#[derive(Default)]
pub(crate) struct HttpRegistry {
    http: OnceLock<Option<reqwest::Client>>,
}

impl HttpRegistry {
    fn client(&self) -> Option<&reqwest::Client> {
        self.http
            .get_or_init(|| {
                reqwest::Client::builder()
                    .user_agent(concat!("lulu-grounding/", env!("CARGO_PKG_VERSION")))
                    .connect_timeout(REGISTRY_CONNECT_TIMEOUT)
                    .timeout(REGISTRY_TIMEOUT)
                    .build()
                    .ok()
            })
            .as_ref()
    }
}

#[async_trait]
impl PackageRegistry for HttpRegistry {
    /// `None` on no client, a timeout, a network error, or a status that is
    /// neither a success nor a 404.
    async fn exists(&self, ecosystem: Ecosystem, name: &str) -> Option<bool> {
        let client = self.client()?;
        match client.get(ecosystem.url(name)).send().await {
            Ok(response) => {
                let status = response.status();
                if status.as_u16() == 404 {
                    Some(false)
                } else if status.is_success() {
                    Some(true)
                } else {
                    None
                }
            }
            Err(_) => None,
        }
    }
}
