//! End-to-end proof of the deferred-tools pipeline: that the `deferred` tool
//! flag and `capability-tool-search` together withhold the deferred tail's
//! *schemas* from the advertised tool list (while keeping the core), and surface
//! the hidden tools by name so the model can load them.
//!
//! This uses the REAL capability constructions (the same ones the start-up
//! registers) and the REAL `before_request` filter — not synthetic `ToolDef`s —
//! so it catches a regression in the macro tag, the filter, or the wiring. The
//! run loop clones the aggregated tool set into each request and applies exactly
//! this `before_request` before sending (`run.rs`), so the post-filter set
//! below is what actually reaches the model.
use std::sync::Arc;

use agent::capabilities_core::{
    CanonicalTool, Capability, CapabilityContext, RequestEdit, ToolIdentity,
};

#[test]
fn web_tool_names_match_canonical_identities() {
    // `web_search` has no tool of lulu's own: a plugin's alias is published
    // under the canonical contract.
    let search_bound: std::collections::BTreeSet<ToolIdentity> = [CanonicalTool::WebSearch]
        .into_iter()
        .filter_map(|tool| ToolIdentity::parse(&tool.tool_def().name))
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
    // The tool-bearing capabilities, exactly as the start-up registers them.
    let capabilities: Vec<Arc<dyn Capability>> = vec![
        Arc::new(capability_io::LocalIo::new()),
        capability_code::register(),
        capability_web_fetch::register(),
        capability_vision::register(),
        capability_tool_search::register(),
    ];

    // Aggregate every capability's tool defs — what `Agent::all_tool_defs` builds
    // and the run loop clones into each request before `before_request` runs.
    let mut defs: Vec<_> = capabilities
        .iter()
        .flat_map(|loaded| loaded.tools())
        .map(|tool| tool.def)
        .collect();
    // A search plugin's alias is the contract's tool (deferred), served by MCP.
    defs.push(CanonicalTool::WebSearch.tool_def());

    // The macro's `deferred` flag actually compiled onto the real tools.
    assert!(
        defs.iter()
            .any(|definition| definition.name == "web_fetch" && definition.deferred),
        "web_fetch must be tagged deferred"
    );
    assert!(
        defs.iter()
            .any(|definition| definition.name == "read" && !definition.deferred),
        "read must stay non-deferred (core)"
    );

    // Run the REAL filter (tool-search's `before_request`) over the full set,
    // with no tools activated yet.
    let capability = capability_tool_search::register();
    let ctx = CapabilityContext::detached();
    let mut messages = Vec::new();
    let mut suffix = String::new();
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut defs,
        };
        capability
            .hooks()
            .request
            .expect("tool-search names its request hook")
            .before_request(&ctx, &mut edit)
            .await;
    }

    let advertised: Vec<&str> = defs
        .iter()
        .map(|definition| definition.name.as_str())
        .collect();

    // The core (incl. the always-on meta-tool and repo_map, which opens most
    // sessions) is advertised with full schemas.
    for core in [
        "read",
        "write",
        "edit",
        "bash",
        "text_search",
        "search_tools",
        "repo_map",
    ] {
        assert!(
            advertised.contains(&core),
            "core tool `{core}` must be advertised, got {advertised:?}"
        );
    }

    // The deferred tail is HIDDEN from the request (its schema is not sent) but
    // NAMED in the discovery note (so the model knows it exists and can load it).
    // ast_search stays deferred: heaviest schema + a specialist a weak model
    // misuses (text_search covers the common need). detect_languages is deferred
    // too: nothing to guess in its arguments, and the workspace context already
    // carries the languages, so its schema only bought a reflex opening call.
    for hidden in [
        "web_fetch",
        "web_search",
        "ast_search",
        "detect_languages",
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
