//! End-to-end proof of the deferred-tools pipeline: that the `deferred` tool
//! flag and `capability-tool-search` together withhold the deferred tail's
//! *schemas* from the advertised tool list (while keeping the core), and surface
//! the hidden tools by name so the model can load them.
//!
//! This uses the REAL capability constructions (the same ones `main.rs`
//! registers) and the REAL `before_request` filter — not synthetic `ToolDef`s —
//! so it catches a regression in the macro tag, the filter, or the wiring. The
//! run loop clones the aggregated tool set into each request and applies exactly
//! this `before_request` before sending (`runtime.rs`), so the post-filter set
//! below is what actually reaches the model.

use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, RequestEdit, ToolIdentity};

#[test]
fn web_tool_names_match_canonical_identities() {
    let search_bound: std::collections::BTreeSet<ToolIdentity> =
        capability_web_search_ddg::register()
            .tools()
            .into_iter()
            .filter_map(|tool| ToolIdentity::parse(&tool.def.name))
            .collect();
    let fetch_bound: std::collections::BTreeSet<ToolIdentity> = capability_web_fetch::register()
        .tools()
        .into_iter()
        .filter_map(|tool| ToolIdentity::parse(&tool.def.name))
        .collect();

    assert_eq!(
        search_bound,
        std::collections::BTreeSet::from([ToolIdentity::WebSearch])
    );
    assert_eq!(
        fetch_bound,
        std::collections::BTreeSet::from([ToolIdentity::WebFetch])
    );

    let covered: std::collections::BTreeSet<ToolIdentity> =
        search_bound.union(&fetch_bound).copied().collect();
    let expected: std::collections::BTreeSet<ToolIdentity> =
        ToolIdentity::WEB_ALL.iter().copied().collect();
    assert_eq!(covered, expected);
}

#[tokio::test]
async fn deferred_tail_is_hidden_core_is_advertised_and_named() {
    // The tool-bearing capabilities, exactly as `main.rs` registers them.
    let caps: Vec<Arc<dyn Capability>> = vec![
        Arc::new(capability_io::LocalIo::new()),
        capability_code::register(),
        capability_web_search_ddg::register(),
        capability_web_fetch::register(),
        capability_vision::register(),
        capability_tool_search::register(),
    ];

    // Aggregate every capability's tool defs — what `Agent::all_tool_defs` builds
    // and the run loop clones into each request before `before_request` runs.
    let mut defs: Vec<_> = caps.iter().flat_map(|c| c.tools()).map(|t| t.def).collect();

    // The macro's `deferred` flag actually compiled onto the real tools.
    assert!(
        defs.iter().any(|d| d.name == "web_fetch" && d.deferred),
        "web_fetch must be tagged deferred"
    );
    assert!(
        defs.iter().any(|d| d.name == "read" && !d.deferred),
        "read must stay non-deferred (core)"
    );

    // Run the REAL filter (tool-search's `before_request`) over the full set,
    // with no tools activated yet.
    let cap = capability_tool_search::register();
    let ctx = CapabilityContext::detached();
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut thinking = None;
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut defs,
            thinking: &mut thinking,
        };
        cap.before_request(&ctx, &mut edit).await;
    }

    let advertised: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();

    // The core (incl. the always-on meta-tool and the everyday code-intel tools)
    // is advertised with full schemas. repo_map + detect_languages are always-on
    // because a weak model rarely calls search_tools to discover deferred tools,
    // and they're the tools it needs to understand/identify a repo.
    for core in [
        "read",
        "write",
        "edit",
        "bash",
        "text_search",
        "search_tools",
        "repo_map",
        "detect_languages",
    ] {
        assert!(
            advertised.contains(&core),
            "core tool `{core}` must be advertised, got {advertised:?}"
        );
    }

    // The deferred tail is HIDDEN from the request (its schema is not sent) but
    // NAMED in the discovery note (so the model knows it exists and can load it).
    // ast_search stays deferred: heaviest schema + a specialist a weak model
    // misuses (text_search covers the common need).
    for hidden in [
        "web_fetch",
        "web_search",
        "instant_answer",
        "ast_search",
        "describe_image",
    ] {
        assert!(
            !advertised.contains(&hidden),
            "deferred tool `{hidden}` must be withheld from the request, got {advertised:?}"
        );
        assert!(
            suffix.contains(hidden),
            "discovery note must name `{hidden}` so the model can load it via search_tools"
        );
    }
}
