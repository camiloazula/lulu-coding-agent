//! Where a request that carries a credential may be sent on. A key travels in a
//! header (`x-api-key`, `authorization`) and reqwest's default redirect policy
//! keeps `x-api-key` across hosts, so a server could pass a key on to any address
//! it names. [`same_host_redirects`] is the one policy every keyed client uses
//! (the provider client, the Exa, Tavily and `LangSearch` search clients): the
//! other half of `config`'s `key_route`, which decides where a key is sent in
//! the first place.

/// How many redirects a request follows before it is given up.
const MAX_REDIRECTS: usize = 10;

/// What a request reports when a redirect is not followed (the error reqwest gives
/// for it names only the address).
pub const REDIRECT_REFUSED: &str =
    "the server redirected the request to another host or port, down to http or in a loop; not followed";

/// Whether a redirect from `from` to `to` stays with the server that was
/// asked: the same host AND port, and never from `https` down to plain `http`.
/// The one move to another port is the upgrade of the same host from `http` on
/// 80 to `https` on 443. A local server that redirects `localhost:8080` to
/// `localhost:9090` is therefore not followed: another port is another
/// service, and a key in a header (`x-api-key`) would go to it.
fn stays_with_the_host(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    if from.host() != to.host() {
        return false;
    }
    let (from_port, to_port) = (from.port_or_known_default(), to.port_or_known_default());
    let upgrade = from.scheme() == "http"
        && to.scheme() == "https"
        && from_port == Some(80)
        && to_port == Some(443);
    upgrade || (from.scheme() == to.scheme() && from_port == to_port)
}

/// A redirect is followed only while it stays with the host that was asked
/// ([`stays_with_the_host`]), up to ten times. A refused redirect is an error
/// ([`REDIRECT_REFUSED`]; `reqwest::Error::is_redirect` tells it).
#[must_use]
pub fn same_host_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let first = attempt.previous().first().cloned();
        if attempt.previous().len() >= MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if first
            .as_ref()
            .is_some_and(|first| !stays_with_the_host(first, attempt.url()))
        {
            attempt.error(REDIRECT_REFUSED)
        } else {
            attempt.follow()
        }
    })
}

#[cfg(test)]
mod tests;
