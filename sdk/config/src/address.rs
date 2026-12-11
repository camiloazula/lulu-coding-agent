//! An address as the log may show it.

/// `url` as `scheme://host:port/path`, for a log line: the user info
/// (`user:password@`), the query and the fragment are left out, because a
/// collector's or a server's address is configured with a token in one of them
/// as often as not. Text that is not an absolute URL is `(not a URL)`, since it
/// cannot be told apart from a secret.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn plain_address(url: &str) -> String {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return "(not a URL)".to_string();
    };
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return "(not a URL)".to_string();
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
    format!("{scheme}://{host}{}", &tail[..path_end])
}

#[cfg(test)]
mod tests {
    use super::plain_address;

    #[test]
    fn user_info_query_and_fragment_are_left_out() {
        for (given, shown) in [
            ("http://127.0.0.1:7341/", "http://127.0.0.1:7341/"),
            (
                "http://127.0.0.1:5000/v1/traces",
                "http://127.0.0.1:5000/v1/traces",
            ),
            (
                "https://u:p@example.com:8443/mcp?token=abc#frag",
                "https://example.com:8443/mcp",
            ),
            ("https://tok@example.com", "https://example.com"),
            ("https://example.com?key=abc", "https://example.com"),
            ("https://example.com#x", "https://example.com"),
            ("  http://[::1]:9/p  ", "http://[::1]:9/p"),
            // `@` after the path is part of the path, not user info.
            ("http://h/a@b?q", "http://h/a@b"),
        ] {
            assert_eq!(plain_address(given), shown, "{given}");
        }
    }

    #[test]
    fn what_is_not_a_url_is_not_shown() {
        for given in ["", "secret-token", "user:pass@host", "://x", "a b://x"] {
            assert_eq!(plain_address(given), "(not a URL)", "{given}");
        }
    }
}
