//! How a query's words match and score tools, and the summary of a load.

use super::*;

/// A browser server's tools as the MCP capability names and describes them
/// (`mcp__<server>__<tool>`, "MCP `<server>` tool `<tool>`: <what it does>"):
/// thirty of them.
fn browser_server(server: &str) -> Vec<CatalogEntry> {
    [
        ("click", "Clicks on the provided element"),
        ("close_page", "Closes the page by its index. The last open page cannot be closed."),
        ("drag", "Drag an element onto another element"),
        ("emulate", "Emulates various features on the selected page"),
        ("evaluate_script", "Evaluate a JavaScript function inside the currently selected page. Returns the response as JSON so returned values have to JSON-serializable."),
        ("fill", "Type text into a input, text area or select an option from a <select> element."),
        ("fill_form", "Fill out multiple form elements at once"),
        ("get_console_message", "Gets a console message by its ID. You can get all messages by calling list_console_messages."),
        ("get_network_request", "Gets a network request by an optional reqid, if omitted returns the currently selected request in the DevTools Network panel."),
        ("handle_dialog", "If a browser dialog was opened, use this command to handle it"),
        ("hover", "Hover over the provided element"),
        ("lighthouse_audit", "Run a Lighthouse audit of the selected page"),
        ("list_console_messages", "List all console messages for the currently selected page since the last navigation."),
        ("list_network_requests", "List all requests for the currently selected page since the last navigation."),
        ("list_pages", "Get a list of pages open in the browser."),
        ("navigate_page", "Navigates the currently selected page to a URL."),
        ("new_page", "Creates a new page"),
        ("performance_analyze_insight", "Provides more detailed information on a specific Performance Insight of an insight set that was highlighted in the results of a trace recording."),
        ("performance_start_trace", "Starts a performance trace recording on the selected page. This can be used to look for performance problems and insights to improve the performance of the page."),
        ("performance_stop_trace", "Stops the active performance trace recording on the selected page."),
        ("press_key", "Press a key or key combination. Use this when other input methods like fill() cannot be used"),
        ("reload_page", "Reloads the selected page"),
        ("resize_page", "Resizes the selected page's window so that the page has specified dimension"),
        ("scroll", "Scroll the page or an element into view"),
        ("select_page", "Select a page as a context for future tool calls."),
        ("take_memory_snapshot", "Capture a heap snapshot of the selected page"),
        ("take_screenshot", "Take a screenshot of the page or element."),
        ("take_snapshot", "Take a text snapshot of the currently selected page based on the a11y tree. Always use the latest snapshot. Prefer taking a snapshot over taking a screenshot."),
        ("upload_file", "Upload a file through a provided element."),
        ("wait_for", "Wait for the specified text to appear on the selected page."),
    ]
    .iter()
    .map(|(tool, says)| {
        entry(
            &format!("mcp__{server}__{tool}"),
            &format!("MCP `{server}` tool `{tool}`: {says}"),
        )
    })
    .collect()
}

/// The hidden tools of a real request, with their real descriptions: the
/// built-in deferred tools, and the MCP management tools that are deferred but
/// listed when a server is configured.
fn builtin_catalog() -> Vec<CatalogEntry> {
    vec![
        entry(
            "ast_search",
            "Structural code search with an ast-grep pattern. The pattern is written as code of `language`, with `$NAME` for one node and `$$$` for any number of them. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TypeScript exports). For a plain name or string use `text_search`.",
        ),
        entry(
            "detect_languages",
            "Identify the programming languages and package or build ecosystems across the workspace. Use this to understand the project's tech stack and build tools.",
        ),
        entry(
            "history_lookup",
            "Look up what already happened in this session. It finds the last failed command, the last passing test run, the events that touched a file, or the events that hold a text. Use it to recover a fact after earlier output was dropped, not to search the code.",
        ),
        entry(
            "web_fetch",
            "Fetch a web page by URL and return its text. HTML comes back as markdown, JSON in a code block, plain text as it is; any other kind of file (a PDF, an image) is an error. Use it to read documentation or a page the user names. A page over 50000 characters is cut.",
        ),
        entry(
            "web_search",
            "Search the web for information. Use it for what the workspace cannot tell you.",
        ),
        entry(
            "use_skill",
            "Load a skill — a reusable procedural guide. Pass the skill name from the Skills list; optionally pass `file` to fetch a support file the skill references.",
        ),
        entry(
            "describe_image",
            "Look at an image file (png, jpg, jpeg, gif, webp) and answer a question about it, or describe it. Sends the image to the current model, so it works only when that model accepts image input. Use it to read a screenshot, a diagram, or a pasted error screenshot.",
        ),
        entry(
            "mcp_list_servers",
            "List the configured MCP servers and whether each is connected. Use it when an MCP tool fails or is missing.",
        ),
        entry(
            "mcp_list_resources",
            "List the resources (files, records) MCP servers offer to read. Read one with `mcp_read_resource`.",
        ),
        entry(
            "mcp_read_resource",
            "Read one MCP resource by its URI, taken from `mcp_list_resources`.",
        ),
        entry(
            "mcp_list_prompts",
            "List the prompt templates MCP servers offer. Render one with `mcp_get_prompt`.",
        ),
        entry(
            "mcp_get_prompt",
            "Render one MCP prompt template by name, taken from `mcp_list_prompts`, with its arguments.",
        ),
    ]
}

/// The built-in tools and a thirty-tool browser server named `chrome`.
fn full_catalog() -> Vec<CatalogEntry> {
    let mut cat = builtin_catalog();
    cat.extend(browser_server("chrome"));
    cat
}

/// The tokens of a name and a description, and what a word matches.
#[test]
fn words_match_tokens_by_plural_and_prefix_and_nothing_else() {
    assert_eq!(
        tokens("mcp__chrome__list_pages", true),
        ["mcp", "chrome", "list", "pages"]
    );
    assert_eq!(tokens("takeScreenshot", true), ["take", "screenshot"]);
    assert_eq!(tokens("takeScreenshot", false), ["takescreenshot"]);
    assert_eq!(
        tokens("Look at an image (png, jpg) — now.", false),
        ["look", "at", "an", "image", "png", "jpg", "now"]
    );
    assert_eq!(query_words("The web, THE page db"), ["the", "web", "page"]);

    // A trailing `s` on either side; a prefix only from 4 characters.
    assert!(word_matches("page", "pages"));
    assert!(word_matches("pages", "page"));
    assert!(word_matches("screen", "screenshot"));
    assert!(word_matches("data", "database"));
    assert!(!word_matches("web", "webp"));
    assert!(!word_matches("use", "user"));
    assert!(!word_matches("read", "already"));
    assert!(!word_matches("shot", "screenshot"));
    assert!(!word_matches("use", "skill"));
}

/// The rules of `find`, on small catalogs.
#[test]
fn find_scores_names_above_descriptions_and_loads_more_than_half_of_the_best() {
    let cat = vec![
        entry("history_lookup", "Find an earlier turn and its screenshot"),
        entry("take_screenshot", "Take a picture of the page"),
        entry("web_fetch", "Fetch a page"),
        entry("ast_search", "Search code by its syntax tree"),
    ];
    // take_screenshot: 2 (name) + 1 (page); the others: 1, not more than half
    // of 3, so they are named, best first, in the catalog's order.
    let (loaded, named) = found(&cat, "screenshot page");
    assert_eq!(loaded, ["take_screenshot"]);
    assert_eq!(named, ["history_lookup", "web_fetch"]);

    // Equal scores all load.
    let (loaded, named) = found(&cat, "page");
    assert_eq!(loaded, ["take_screenshot", "web_fetch"]);
    assert!(named.is_empty());

    // Exactly half of the best does not load; more than half does.
    let cat = vec![
        entry("alpha_one_two", "x"),
        entry("alpha_one", "y"),
        entry("alpha", "z"),
        entry("beta", "w"),
        entry("gamma", "v"),
        entry("delta", "u"),
    ];
    // 4, 4 and 2 (a half of the best): the last is named.
    let (loaded, named) = found(&cat, "alpha one");
    assert_eq!(loaded, ["alpha_one_two", "alpha_one"]);
    assert_eq!(named, ["alpha"]);
    // 6 and 4 (more than half): both load, and 2 is named.
    let (loaded, named) = found(&cat, "alpha one two");
    assert_eq!(loaded, ["alpha_one_two", "alpha_one"]);
    assert_eq!(named, ["alpha"]);
}

/// A word that matches more than half of the catalog is common and ignored;
/// with fewer than two tools none is.
#[test]
fn a_common_word_is_ignored_unless_nothing_else_scores() {
    let cat = vec![
        entry("page_open", "Open a page in the browser"),
        entry("page_click", "Click on a page in the browser"),
        entry("page_close", "Close a page in the browser"),
        entry("web_fetch", "Fetch a page"),
    ];
    // "browser" is in three of four descriptions and no name: common. It is
    // ignored, and with nothing else to score by, a name token is all that
    // is left, so nothing loads.
    assert!(loaded(&cat, "browser").is_empty());
    // "page" is common (all four) but in three names: with nothing else, it
    // finds them by name, and by name only.
    assert_eq!(
        loaded(&cat, "page"),
        ["page_open", "page_click", "page_close"]
    );
    // A common word beside a scoring one is ignored.
    assert_eq!(loaded(&cat, "browser fetch"), ["web_fetch"]);
    // Exactly half is not common: two of four descriptions still count.
    let cat = vec![
        entry("alpha", "Does one thing in the browser"),
        entry("beta", "Does another in the browser"),
        entry("gamma", "Does a third"),
        entry("delta", "Does a fourth"),
    ];
    assert_eq!(loaded(&cat, "browser"), ["alpha", "beta"]);

    // One tool hidden: nothing is common.
    let cat = vec![entry("web_fetch", "Fetch a page the user names")];
    assert_eq!(loaded(&cat, "the user"), ["web_fetch"]);
    assert!(loaded(&cat, "kubernetes").is_empty());
    assert!(loaded(&[], "the user").is_empty());
}

/// A query that is exactly a hidden tool's name loads that tool and nothing
/// else, however its words would have matched.
#[test]
fn an_exact_name_wins() {
    let cat = full_catalog();
    for query in [
        "use_skill",
        "`use_skill`",
        "  use_skill ",
        "mcp__chrome__take_screenshot",
        "mcp_read_resource",
    ] {
        let (loaded, named) = found(&cat, query);
        assert_eq!(loaded.len(), 1, "{query}: {loaded:?}");
        assert!(named.is_empty(), "{query}: {named:?}");
        assert_eq!(loaded[0], query.trim().trim_matches('`'));
    }
}

/// The queries a model sends, on the catalog of a real request: the built-in
/// deferred tools, the MCP management tools of a configured server, and a
/// browser server of thirty tools.
#[test]
fn the_acceptance_queries_on_a_real_catalog() {
    let cat = full_catalog();
    let loads = |query: &str| loaded(&cat, query);

    // The web, and the tool that fetches a page.
    assert_eq!(loads("read the web page"), ["web_fetch"]);
    assert_eq!(loads("search the web"), ["web_search"]);
    assert_eq!(loads("fetch the web page"), ["web_fetch"]);
    // The tools that scored, but not more than half of the best, are named.
    let (_, named) = found(&cat, "read the web page");
    assert_eq!(named[0], "web_search");
    // An image: `web_fetch` mentions one, `describe_image` is about them.
    assert_eq!(loads("image"), ["describe_image"]);
    assert_eq!(found(&cat, "image").1, ["web_fetch"]);
    // A screenshot: the browser tool whose name has the word scores 2, and
    // `describe_image`, which has it in its description, 1: not more than half.
    assert_eq!(loads("screenshot"), ["mcp__chrome__take_screenshot"]);
    assert_eq!(found(&cat, "screenshot").1[0], "describe_image");
    // Without a browser server the tool is `describe_image`.
    assert_eq!(loaded(&builtin_catalog(), "screenshot"), ["describe_image"]);
    // With a browser server "page" is a browser word: its page tools load.
    let page = loads("the page");
    assert!(
        page.contains(&"mcp__chrome__list_pages".to_string()),
        "{page:?}"
    );
    assert!(!page.contains(&"web_fetch".to_string()), "{page:?}");
    assert_eq!(loaded(&builtin_catalog(), "the page"), ["web_fetch"]);
    // "the" is in more than half of the descriptions, and finds nothing.
    assert!(loads("the").is_empty());
    assert_eq!(found(&cat, "the").1, Vec::<String>::new());
    // "use" is in `use_skill`'s name and in the descriptions of fewer than half
    // of the 42 tools, so with the browser server it is not common: it scores
    // for `use_skill`. Without the browser server more than half of the 12
    // descriptions hold it and it is ignored.
    let builtin = builtin_catalog();
    assert_eq!(
        loaded(&builtin, "use a screenshot"),
        loaded(&builtin, "screenshot")
    );
    assert_eq!(loaded(&builtin, "use the"), ["use_skill"]);
    assert!(loads("use a screenshot").contains(&"use_skill".to_string()));
    // A plural reaches a singular, in a description and in a name.
    let pages = loads("pages");
    assert!(
        pages.contains(&"mcp__chrome__list_pages".to_string()),
        "{pages:?}"
    );
    assert!(pages.len() <= MAX_LOADED_PER_SEARCH, "{pages:?}");
    // A word of the description reaches the tool by its meaning.
    assert_eq!(loads("fetch documentation"), ["web_fetch"]);
    assert!(loads("find where a function is defined").len() <= MAX_LOADED_PER_SEARCH);
    // A server's name alone finds its tools: the best eight, the rest named.
    let (chrome, named) = found(&cat, "chrome");
    assert_eq!(chrome.len(), MAX_LOADED_PER_SEARCH, "{chrome:?}");
    assert_eq!(named.len(), 30 - MAX_LOADED_PER_SEARCH, "{named:?}");
    assert!(chrome
        .iter()
        .chain(&named)
        .all(|n| n.starts_with("mcp__chrome__")));
    // With a word that names one of them, that one.
    assert_eq!(loads("chrome navigate"), ["mcp__chrome__navigate_page"]);
    // Too short a word is no word.
    assert!(loads("db").is_empty());
}

/// A query word of fewer than 3 characters is dropped, and a query made only
/// of them says so.
#[tokio::test]
async fn a_query_of_short_words_says_a_word_needs_three_letters() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let mut defs = vec![def("read", false)];
    defs.extend(builtin_catalog().into_iter().map(|entry| {
        ToolDef::new(entry.name, entry.description, serde_json::json!({})).deferred()
    }));
    let _ = request(&capability, &ctx, &defs).await;
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("db".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        response.summary,
        "Nothing loaded: a word needs 3 or more letters. Call one of the tools in `not_loaded` \
         by its name, or search with longer words."
    );
    assert!(response.summary.len() <= capabilities_core::MAX_SUMMARY_BYTES);
    let data = response.data.unwrap();
    assert!(data.loaded.is_empty());
    assert_eq!(data.not_loaded.len(), builtin_catalog().len());
}

/// A query is not split at camelCase (only names are): `GitHub` is `github`,
/// and finds a server named `github`.
#[test]
fn a_query_in_camel_case_finds_a_server_by_its_name() {
    let mut cat = builtin_catalog();
    cat.extend(
        ["create_issue", "list_pull_requests", "get_file"]
            .iter()
            .map(|tool| {
                entry(
                    &format!("mcp__github__{tool}"),
                    &format!("MCP `github` tool `{tool}`: Works on a repository"),
                )
            }),
    );
    let github = loaded(&cat, "GitHub");
    assert_eq!(github.len(), 3, "{github:?}");
    assert!(github.iter().all(|name| name.starts_with("mcp__github__")));
    assert_eq!(loaded(&cat, "github"), github);
    // A tool name is still split: `takeScreenshot` is `take` and `screenshot`.
    assert_eq!(
        query_words("GitHub takeScreenshot"),
        ["github", "takescreenshot"]
    );
}

/// Only the first 16 distinct words of a query are used, so a pasted file as
/// the `query` costs no more than a sentence.
#[test]
fn only_the_first_sixteen_words_of_a_query_are_used() {
    let pasted = (0..5_000)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let words = query_words(&pasted);
    assert_eq!(words.len(), MAX_QUERY_WORDS);
    assert_eq!(words[0], "word0");
    assert_eq!(words[15], "word15");
    // Repeated words are one word.
    assert_eq!(query_words(&"alpha ".repeat(5_000)), ["alpha"]);

    let mut cat = builtin_catalog();
    cat.push(entry("zebra_tool", "Stripes"));
    let early = format!("zebra {pasted}");
    assert_eq!(loaded(&cat, &early), ["zebra_tool"]);
    // The 17th word is not used.
    let late = (0..MAX_QUERY_WORDS)
        .map(|i| format!("word{i}"))
        .chain(["zebra".to_string()])
        .collect::<Vec<_>>()
        .join(" ");
    assert!(loaded(&cat, &late).is_empty());
}

/// An unlisted tool takes no part in a worded search: not by a word of its
/// name, not of its description, and it is not counted in the catalog's size.
/// Its exact name loads it.
#[test]
fn an_unlisted_tool_is_found_by_its_exact_name_only() {
    let mut cat = vec![
        entry("web_fetch", "Fetch a page"),
        entry("describe_image", "Look at an image"),
        entry("history_lookup", "Look up the session"),
        entry("use_skill", "Load a skill"),
    ];
    let mut unlisted = entry(
        "mcp_list_resources",
        "List the resources (files, records) MCP servers offer to read.",
    );
    unlisted.listed = false;
    cat.push(unlisted);
    // A word of its description or of its name does not reach it.
    assert!(loaded(&cat, "records").is_empty());
    assert!(loaded(&cat, "files").is_empty());
    assert!(loaded(&cat, "resources").is_empty());
    assert!(loaded(&cat, "show files").is_empty());
    // "list the files" loads no unlisted tool, and does not lose the tools it
    // names to one: a listed tool that holds "list" and "files" is the one found.
    cat.push(entry("find_files", "List the files of a folder"));
    assert_eq!(loaded(&cat, "list the files"), ["find_files"]);
    // Its exact name loads it, and nothing else.
    assert_eq!(loaded(&cat, "mcp_list_resources"), ["mcp_list_resources"]);
    assert_eq!(
        loaded(&cat, " `mcp_list_resources` "),
        ["mcp_list_resources"]
    );
    // A listed tool with the same name and description is found by words.
    cat[4].listed = true;
    assert_eq!(loaded(&cat, "records"), ["mcp_list_resources"]);
}

/// A tool catalog of `count` tools of a server named `big`.
fn big_server(count: usize) -> Vec<ToolDef> {
    (0..count)
        .map(|i| {
            ToolDef::new(
                format!("mcp__big__tool_{i:03}"),
                format!("MCP `big` tool `tool_{i:03}`: Does thing {i}"),
                serde_json::json!({}),
            )
            .deferred()
        })
        .collect()
}

/// The summary of a load names no tool (they are in `data.loaded`): it says how
/// many loaded and how many more matched, and fits the `MAX_SUMMARY_BYTES` a
/// summary keeps, whatever the names.
#[tokio::test]
async fn the_summary_of_a_load_lists_no_names_and_fits_its_cut() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let long = |i: usize| format!("mcp__srv__{}_{i}", "n".repeat(50));
    let mut defs = vec![def("read", false)];
    for i in 0..8 {
        defs.push(
            ToolDef::new(
                long(i),
                format!("MCP `srv` tool: Thing {i}"),
                serde_json::json!({}),
            )
            .deferred(),
        );
    }
    defs.extend(builtin_catalog().into_iter().map(|entry| {
        ToolDef::new(entry.name, entry.description, serde_json::json!({})).deferred()
    }));
    let _ = request(&capability, &ctx, &defs).await;
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("srv".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(response.summary, "Loaded 8 tool(s), callable now.");
    let data = response.data.unwrap();
    assert_eq!(data.loaded.len(), 8);
    assert!(data
        .loaded
        .iter()
        .all(|loaded_tool| loaded_tool.name.len() >= 60));
    assert!(!response.summary.ends_with('…'));

    // More matched than loaded: the count, in a summary that fits.
    let ctx = CapabilityContext::detached();
    let _ = request(&capability, &ctx, &big_server(13)).await;
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("big".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        response.summary,
        "Loaded 8 tool(s), callable now. 5 more matched and are named under `not_loaded`."
    );
    assert_eq!(response.data.unwrap().not_loaded.len(), 5);
}

/// `not_loaded` holds at most 40 names in every answer, and the summary counts
/// the rest, so that the result of a search over a hundred tools is not spilled.
#[tokio::test]
async fn not_loaded_is_capped_and_the_result_stays_under_the_offload_threshold() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = big_server(130);
    let _ = request(&capability, &ctx, &defs).await;

    // 8 load, 122 matched too: 40 are named, 82 left out.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("big".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        response.summary,
        "Loaded 8 tool(s), callable now. 122 more matched; `not_loaded` names the first 40 \
         (and 82 more)."
    );
    let json = response.to_json();
    let data = response.data.unwrap();
    assert_eq!(data.loaded.len(), 8);
    assert_eq!(data.not_loaded.len(), MAX_NAMED);
    assert!(
        json.len() < capabilities_core::spill::OFFLOAD_THRESHOLD,
        "{} bytes",
        json.len()
    );

    // Nothing matched: the listing of the names is capped too.
    let ctx = CapabilityContext::detached();
    let _ = request(&capability, &ctx, &defs).await;
    for (query, says) in [
        (
            Some("kubernetes"),
            "No tool matched \"kubernetes\", and nothing loaded. Call one of the tools in \
             `not_loaded` (and 90 more) by its name, or search with other words.",
        ),
        (
            None,
            "Nothing loaded. Call one of the tools in `not_loaded` (and 90 more) by its name, or \
             search with words for what you need.",
        ),
        (
            Some("db"),
            "Nothing loaded: a word needs 3 or more letters. Call one of the tools in \
             `not_loaded` (and 90 more) by its name, or search with longer words.",
        ),
    ] {
        let response = capability
            .search_tools(
                ctx.clone(),
                SearchToolsArgs {
                    query: query.map(str::to_string),
                },
            )
            .await
            .unwrap();
        assert_eq!(response.summary, says, "{query:?}");
        assert!(response.summary.len() <= capabilities_core::MAX_SUMMARY_BYTES);
        let json = response.to_json();
        assert_eq!(response.data.unwrap().not_loaded.len(), MAX_NAMED);
        assert!(json.len() < capabilities_core::spill::OFFLOAD_THRESHOLD);
    }
}

/// Through the handler: what loads is advertised on the next request, and the
/// other tools that scored are named.
#[tokio::test]
async fn a_search_loads_one_tool_and_names_the_others_that_scored() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let mut defs = vec![def("read", false)];
    defs.extend(full_catalog().into_iter().map(|entry| {
        ToolDef::new(entry.name, entry.description, serde_json::json!({})).deferred()
    }));
    let _ = request(&capability, &ctx, &defs).await;

    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("the THE".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        response.summary,
        "No tool matched \"the THE\", and nothing loaded. Call one of the tools in \
         `not_loaded` (and 2 more) by its name, or search with other words."
    );
    let data = response.data.unwrap();
    assert!(data.loaded.is_empty());
    assert_eq!(data.not_loaded.len(), MAX_NAMED);
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised, ["read"]);

    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("read the web page".into()),
            },
        )
        .await
        .unwrap();
    assert!(
        response.summary.contains("more matched"),
        "{}",
        response.summary
    );
    let data = response.data.unwrap();
    let loaded: Vec<&str> = data
        .loaded
        .iter()
        .map(|loaded_tool| loaded_tool.name.as_str())
        .collect();
    assert_eq!(loaded, ["web_fetch"]);
    assert!(data.not_loaded.contains(&"web_search".to_string()));
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised, ["read", "web_fetch"]);
}

#[test]
fn search_matches_by_word_and_a_query_with_no_word_matches_nothing() {
    let cat = vec![
        CatalogEntry {
            name: "web_fetch".into(),
            description: "Fetch a URL and return content".into(),
            listed: true,
            group: None,
        },
        CatalogEntry {
            name: "describe_image".into(),
            description: "Analyze an image".into(),
            listed: true,
            group: None,
        },
    ];
    assert_eq!(loaded(&cat, "fetch a web page"), ["web_fetch"]);
    // An empty query matches nothing.
    assert!(loaded(&cat, "").is_empty());
    assert!(loaded(&cat, "  ").is_empty());
    // Only-short-words query matches nothing (no significant tokens).
    assert!(loaded(&cat, "an a").is_empty());
}
