/// Compiled once per process, not once per call — `strip_tags` runs on every
/// result's title AND snippet, so a search with many results otherwise pays
/// for recompiling this on every one of them.
fn tag_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
        regex::Regex::new(r"<[^>]+>").unwrap()
    })
}

/// Compiled once per process; see [`tag_re`].
fn numeric_entity_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
        regex::Regex::new(r"&#(x[0-9A-Fa-f]+|[0-9]+);").unwrap()
    })
}

pub(super) fn strip_tags(s: &str) -> String {
    let stripped = tag_re().replace_all(s, "");
    let decoded = decode_numeric_entities(&stripped);
    // Decode the named entities DDG actually emits. Run `&amp;` last so we
    // don't double-decode something like `&amp;lt;`.
    decoded
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// Decode decimal (`&#39;`) and hex (`&#x27;`) numeric character references.
/// The named-entity passes in `strip_tags` miss these entirely.
fn decode_numeric_entities(s: &str) -> String {
    numeric_entity_re()
        .replace_all(s, |caps: &regex::Captures| {
            let body = &caps[1];
            let code = if let Some(hex) = body.strip_prefix('x').or_else(|| body.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()
            } else {
                body.parse::<u32>().ok()
            };
            code.and_then(char::from_u32)
                .map_or_else(|| caps[0].to_string(), String::from)
        })
        .into_owned()
}

/// Parse the no-JS HTML page served by `html.duckduckgo.com/html/`.
///
/// Result block shape (single quotes or double quotes — accept either):
///   <a class="result__a"       href="<target>">Title text</a>
///   <a class="result__snippet" href="<target>">Snippet text</a>
///
/// Sponsored entries route through `duckduckgo.com/y.js?ad_provider=…`,
/// so we filter those by inspecting the captured `href`. Pure-`y.js`
/// hrefs are also internal redirects we want to skip.
///
/// Returns `(title, snippet, url)` — the `url` is the result's `href`, which we
/// now surface in the typed envelope (it was previously discarded).
/// Compiled once per process; see [`tag_re`].
fn title_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
        regex::Regex::new(
            r#"<a[^>]+class=['"]result__a['"][^>]*href=['"]([^'"]+)['"][^>]*>([\s\S]*?)</a>"#,
        )
        .unwrap()
    })
}

/// Compiled once per process; see [`tag_re`].
fn snippet_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
        regex::Regex::new(
            r#"<a[^>]+class=['"]result__snippet['"][^>]*href=['"]([^'"]+)['"][^>]*>([\s\S]*?)</a>"#,
        )
        .unwrap()
    })
}

pub(super) fn parse_ddg_html(html: &str, max_results: usize) -> Vec<(String, String, String)> {
    let title_re = title_re();
    let snippet_re = snippet_re();

    fn is_ad(href: &str) -> bool {
        href.contains("ad_provider=") || href.contains("ad_domain=")
    }

    // Index snippets by their target href. A positional `zip` of titles and
    // snippets silently misaligns every later result the moment one result
    // is missing a snippet (or carries an extra one); the href is the stable
    // key that ties a title block to its snippet block.
    let mut snippets: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for cap in snippet_re.captures_iter(html) {
        if is_ad(&cap[1]) {
            continue;
        }
        snippets
            .entry(cap[1].to_string())
            .or_insert_with(|| strip_tags(&cap[2]));
    }

    title_re
        .captures_iter(html)
        .filter(|cap| !is_ad(&cap[1]))
        .map(|cap| {
            let href = cap[1].to_string();
            let title = strip_tags(&cap[2]);
            let snippet = snippets.get(&href).cloned().unwrap_or_default();
            (title, snippet, href)
        })
        .take(max_results)
        .collect()
}
