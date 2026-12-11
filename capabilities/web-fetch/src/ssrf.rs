use std::net::IpAddr;
use std::time::Duration;

use super::fetch::FetchError;

/// DNS resolution has no bound of its own otherwise — `lookup_host` runs once
/// per redirect hop, so an unbounded resolver lookup can chew through the
/// overall fetch timeout budget on its own.
const DNS_TIMEOUT_SECS: u64 = 10;

/// Resolve a URL's host to concrete socket addresses and reject the fetch
/// if any resolved address points at a private/loopback target. Returns the
/// validated addresses so the caller can pin the connection to them (so a
/// second, racing DNS answer can't redirect the socket). Works uniformly
/// for domain and IP-literal hosts.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) async fn resolve_and_validate(
    u: &url::Url,
) -> Result<Vec<std::net::SocketAddr>, FetchError> {
    let host = u.host_str().ok_or(FetchError::Blocked("no host"))?;
    let port = u
        .port_or_known_default()
        .ok_or(FetchError::Blocked("no port"))?;

    let addrs: Vec<std::net::SocketAddr> = match tokio::time::timeout(
        Duration::from_secs(DNS_TIMEOUT_SECS),
        tokio::net::lookup_host((host, port)),
    )
    .await
    {
        Ok(Ok(addrs)) => addrs.collect(),
        Ok(Err(e)) => return Err(FetchError::Transport(format!("dns: {e}"))),
        Err(_) => return Err(FetchError::Timeout(DNS_TIMEOUT_SECS)),
    };

    if addrs.is_empty() {
        return Err(FetchError::Blocked("dns returned no addresses"));
    }
    for addr in &addrs {
        if is_private_or_loopback(&addr.ip()) {
            return Err(FetchError::Blocked("resolves to private/loopback ip"));
        }
    }
    Ok(addrs)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn validate_url(u: &url::Url) -> Result<(), FetchError> {
    let scheme = u.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(FetchError::BadScheme(scheme.to_string()));
    }

    match u.host() {
        None => Err(FetchError::Blocked("no host")),
        Some(url::Host::Domain(d)) => {
            // Block obvious local hostnames. No DNS resolution — DNS
            // hijacking that routes a public name to a private IP is
            // possible but defending against it costs more than it's
            // worth here.
            let h = d.to_ascii_lowercase();
            #[expect(
                clippy::case_sensitive_file_extension_comparisons,
                reason = "the value is already lowercased, and these are hostname suffixes, not file extensions"
            )]
            if h == "localhost"
                || h.ends_with(".local")
                || h.ends_with(".internal")
                || h.ends_with(".localhost")
            {
                Err(FetchError::Blocked("local hostname"))
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv4(v4)) => {
            if is_private_or_loopback(&IpAddr::V4(v4)) {
                Err(FetchError::Blocked("private/loopback ip"))
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv6(v6)) => {
            if is_private_or_loopback(&IpAddr::V6(v6)) {
                Err(FetchError::Blocked("private/loopback ip"))
            } else {
                Ok(())
            }
        }
    }
}

// Tests fetch from a server on the loopback interface, which the gate
// exists to refuse. The allowance exists only in test builds, lifts only
// the loopback rule, and is per thread: a `#[tokio::test]` runs its whole
// body on one thread, so a test that sets it cannot loosen the gate for
// the tests running beside it, which assert that loopback is refused.
#[cfg(test)]
thread_local! {
    pub(super) static ALLOW_LOOPBACK_FOR_TESTS: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

fn is_private_or_loopback(ip: &IpAddr) -> bool {
    #[cfg(test)]
    if ip.is_loopback() && ALLOW_LOOPBACK_FOR_TESTS.with(std::cell::Cell::get) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                // "this network" 0.0.0.0/8 — on Linux a connect to any of
                // these lands on the local host, same as 0.0.0.0.
                || v4.octets()[0] == 0
                // multicast 224.0.0.0/4 and reserved 240.0.0.0/4: never a web
                // origin, and a multicast connect can reach local listeners.
                || v4.octets()[0] >= 224
                // CGNAT 100.64.0.0/10
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => {
            // An IPv4-mapped (`::ffff:a.b.c.d`) or IPv4-compatible
            // (`::a.b.c.d`) v6 address embeds a v4 address. Without
            // decoding it, `::ffff:169.254.169.254` / `::ffff:10.0.0.1`
            // sail past the v6-only ranges below and reach the metadata
            // endpoint or an internal host (SSRF). Re-check the embedded v4
            // against the v4 rules. (`to_ipv4()` also maps `::1`→`0.0.0.1`,
            // which the v4 rules don't flag — harmless, since `is_loopback`
            // below still catches `::1`.)
            v6.to_ipv4_mapped()
                .or_else(|| v6.to_ipv4())
                .is_some_and(|v4| is_private_or_loopback(&IpAddr::V4(v4)))
                || v6.is_loopback()
                || v6.is_unspecified()
                // unique-local fc00::/7
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                // link-local fe80::/10
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                // multicast ff00::/8
                || (v6.segments()[0] & 0xff00) == 0xff00
                // NAT64 well-known prefix 64:ff9b::/96 — a v4 address a
                // translator would carry to the private network behind it.
                || (v6.segments()[..6] == [0x64, 0xff9b, 0, 0, 0, 0])
        }
    }
}
