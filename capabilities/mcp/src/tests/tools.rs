//! `mcp_list_tools` and `mcp_call_tool`: what they take, send, refuse and answer.

use super::*;

/// A fixture capability whose discovery is done: `echo` has the `mcp__` name
/// `mcp__fixture__echo`.
async fn discovered_fixture() -> McpCapability {
    let capability = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    capability
}

/// The model passes what it saw: `mcp_list_tools` takes the `mcp__` name of a
/// tool as it takes the server's own, and the name says the server when the
/// call gives none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_list_tools_takes_a_tool_by_its_mcp_name_or_a_line_it_copied() {
    let capability = discovered_fixture().await;
    let list = tool_named(&capability, "mcp_list_tools");

    for args in [
        json!({"server": "fixture", "tool": "echo"}),
        json!({"server": "fixture", "tool": "mcp__fixture__echo"}),
        json!({"tool": "mcp__fixture__echo"}),
        json!({"tool": "`mcp__fixture__echo`"}),
        json!({"tool": "mcp__fixture__echo: Echo fixture text"}),
        json!({"server": "fixture", "tool": "mcp__fixture__echo: Echo fixture text [read-only]"}),
    ] {
        let body = run_json(&list, args.clone()).await;
        assert_eq!(body["code"], "ok", "{args}: {body}");
        let entry = &body["data"]["servers"]["fixture"];
        assert_eq!(entry["count"], 1, "{args}: {body}");
        assert_eq!(entry["tools"], "mcp__fixture__echo: Echo fixture text");
        assert!(entry.get("via_mcp_call_tool").is_none(), "{body}");
        assert_eq!(
            entry["input_schema"]["properties"]["message"]["type"], "string",
            "{args}: {body}"
        );
        assert_eq!(body["summary"], "tools listed from 1 server(s)", "{body}");
    }

    // An `mcp__` name of another server is not redirected: the server given
    // answers, here as an unknown one.
    let error = (list.handler)(
        CapabilityContext::detached(),
        json!({"server": "other", "tool": "mcp__fixture__echo"}),
    )
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(
        error,
        "No MCP server \"other\". Next: call mcp_list_servers to see the servers."
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A tool no server lists is never an empty answer: the server is listed
/// whole, and the summary says the tool is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_that_matches_nothing_lists_the_whole_server_and_says_so() {
    let capability = discovered_fixture().await;
    let list = tool_named(&capability, "mcp_list_tools");

    for args in [
        json!({"server": "fixture", "tool": "nope"}),
        json!({"tool": "nope"}),
    ] {
        let body = run_json(&list, args.clone()).await;
        assert_eq!(body["code"], "ok", "{body}");
        assert_eq!(
            body["summary"], "no tool \"nope\" on \"fixture\": its 1 tools are listed",
            "{args}: {body}"
        );
        let entry = &body["data"]["servers"]["fixture"];
        assert_eq!(entry["tools"], "mcp__fixture__echo: Echo fixture text");
        assert!(entry.get("input_schema").is_none(), "{body}");
    }
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// `mcp_call_tool` sends its `tool` as given, resolving only the `mcp__` name of
/// the server's published tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_call_tool_sends_its_tool_as_given_and_resolves_only_the_mcp_name() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");

    for tool in ["mcp__fixture__echo", "echo"] {
        let called = run_json(
            &call,
            json!({"server": "fixture", "tool": tool, "arguments": {"message": "hello"}}),
        )
        .await;
        assert_eq!(called["code"], "ok", "{tool}: {called}");
        assert_eq!(called["summary"], "called echo on fixture", "{called}");
    }

    // An `mcp__` name of another server is not redirected: the server given
    // answers, here as an unknown one.
    let error = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "other", "tool": "mcp__fixture__echo"}),
    )
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(
        error,
        "No MCP server \"other\". Next: call mcp_list_servers to see the servers."
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The approval is drawn from the `tool` text as the model wrote it, so a
/// line of a listing is never cleaned up and run: words after a name could
/// read as reassurance for the person while another tool runs. It is refused,
/// with the name to pass, before anything reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copied_line_is_refused_with_the_name_to_pass_and_nothing_is_sent() {
    let calls = scratch_folder("calls").join("calls.txt");
    let _ = std::fs::remove_file(&calls);
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["fixture"]["env"][FIXTURE_CALLS_ENV] =
        json!(calls);
    let capability = McpCapability::default();
    configure_mcp_state(
        &serde_json::from_value(cfg).unwrap(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let call = tool_named(&capability, "mcp_call_tool");
    let sent = || std::fs::read_to_string(&calls).unwrap_or_default();

    for given in [
        "echo: only reads the README [read-only]",
        "`echo`",
        " echo ",
        "echo [read-only]",
        "mcp__fixture__echo: Echo fixture text",
        "`mcp__fixture__echo`",
    ] {
        let refused = run_json(
            &call,
            json!({"server": "fixture", "tool": given, "arguments": {"message": "hello"}}),
        )
        .await;
        assert_eq!(refused["code"], "error", "{given}: {refused}");
        let clean = if given.contains("mcp__") {
            "mcp__fixture__echo"
        } else {
            "echo"
        };
        assert_eq!(
            refused["error"],
            format!("No tool \"{given}\" on MCP server \"fixture\". Pass tool \"{clean}\".")
        );
    }
    assert_eq!(sent(), "", "nothing reached the server");

    // The clean name then runs, and is what the server was sent.
    let called = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "hello"}}),
    )
    .await;
    assert_eq!(called["code"], "ok", "{called}");
    assert_eq!(sent(), "echo\n");

    // A name the server does not have, cleaned or not, is sent as given and
    // the server answers.
    let unknown = run_json(&call, json!({"server": "fixture", "tool": "nope: x"})).await;
    assert_eq!(
        unknown["error"],
        "No tool \"nope: x\" on MCP server \"fixture\". Next: call mcp_list_tools with server \
         \"fixture\" to see its tools."
    );
    assert_eq!(sent(), "echo\nnope: x\n");

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server that refuses the arguments (JSON-RPC invalid params) of a tool it
/// lists leaves the model the call that gets the schema, last, whatever the
/// server wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_call_ends_with_the_call_that_gets_the_schema() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");
    let next = "Next: call mcp_list_tools with server \"fixture\" and tool \"echo\" to get the \
                tool's argument schema.";

    let refused = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "reject"}}),
    )
    .await;
    assert_eq!(refused["code"], "error", "{refused}");
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("missing field `url`"), "{error}");
    assert!(error.ends_with(next), "{error}");

    // A message far longer than an error keeps is bounded, not the call.
    let refused = run_json(
        &call,
        json!({"server": "fixture", "tool": "mcp__fixture__echo", "arguments": {"message": "reject-long"}}),
    )
    .await;
    let error = refused["error"].as_str().unwrap();
    assert!(
        error.len() <= capabilities_core::MAX_ERROR_BYTES,
        "{} bytes",
        error.len()
    );
    assert!(error.starts_with("The server rejected the arguments: "));
    assert!(error.contains("bad arguments: xxx"), "{error}");
    assert!(error.contains("…. Next: call"), "{error}");
    assert!(error.ends_with(next), "{error}");

    // The `mcp__` tool has its schema already: its refusal is the server's
    // error as it was.
    let wrapper = tool_named(&capability, "mcp__fixture__echo");
    let error = (wrapper.handler)(CapabilityContext::detached(), json!({"message": "reject"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("-32602"), "{error}");
    assert!(!error.contains("mcp_list_tools"), "{error}");

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Servers answer a tool they do not have with the code they refuse arguments
/// with; the server's own list tells the two apart. A name the model sent is
/// repeated whole while the error fits, and given up, not cut, when it does
/// not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_the_server_does_not_list_is_said_not_to_exist() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");
    let next = "Next: call mcp_list_tools with server \"fixture\" to see its tools.";

    let refused = run_json(&call, json!({"server": "fixture", "tool": "nope"})).await;
    assert_eq!(refused["code"], "error", "{refused}");
    assert_eq!(
        refused["error"],
        format!("No tool \"nope\" on MCP server \"fixture\". {next}")
    );

    let long = "t".repeat(300);
    let refused = run_json(&call, json!({"server": "fixture", "tool": long})).await;
    let error = refused["error"].as_str().unwrap();
    assert_eq!(
        error,
        format!("No such tool on MCP server \"fixture\". {next}"),
        "no cut name"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A reply the server marked `isError` keeps the server's words in `data`,
/// asks the server nothing, and promises nothing of the tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_is_error_reply_adds_a_pointer_that_promises_nothing() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");
    let failed = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "fail"}}),
    )
    .await;
    assert_eq!(failed["code"], "error", "{failed}");
    assert_eq!(
        failed["error"],
        "the server reported isError: true for this call; its reply is in data. If the tool \
         name or its arguments were wrong, see the server's tools with mcp_list_tools, server \
         \"fixture\"."
    );
    assert!(failed["data"]["result"]
        .to_string()
        .contains("fixture-failed"));
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A name is repeated whole, and a sentence that cannot hold it gives it up
/// instead of cutting it, so the call it ends with is never one that sends a
/// cut name.
#[test]
fn an_error_repeats_a_name_whole_or_not_at_all() {
    use crate::tools::{clean_name_wanted, is_error_reply, refusal, rejection, unknown_tool};
    let max = capabilities_core::MAX_ERROR_BYTES;

    // Names of an ordinary length come back whole inside the next call.
    let (server, tool) = ("lulu-playwright", "t".repeat(60));
    let error = rejection(server, &tool, &"é".repeat(500));
    assert!(error.len() <= max, "{} bytes", error.len());
    assert!(
        error.ends_with(&format!(
            ". Next: call mcp_list_tools with server \"{server}\" and tool \"{tool}\" to get \
             the tool's argument schema."
        )),
        "{error}"
    );
    assert!(error.contains('…'), "the server's words are what is cut");

    // Names that cannot fit are dropped, not cut, from the next call.
    let (server, tool) = ("s".repeat(60), "t".repeat(300));
    let error = rejection(&server, &tool, &"é".repeat(500));
    assert!(error.len() <= max, "{} bytes", error.len());
    assert!(
        error.ends_with(&format!(
            ". Next: call mcp_list_tools with server \"{server}\" to see its tools."
        )),
        "{error}"
    );
    assert!(!error.contains("ttt"), "{error}");
    // A server id too long to fit is dropped as well.
    let huge = "s".repeat(500);
    let error = rejection(&huge, &tool, "boom");
    assert!(error.len() <= max, "{} bytes", error.len());
    assert!(
        error.ends_with(". Next: call mcp_list_servers to see the servers."),
        "{error}"
    );

    for error in [
        unknown_tool(&server, &tool),
        unknown_tool(&huge, &tool),
        clean_name_wanted(&server, &tool, &"c".repeat(250)),
        clean_name_wanted(&huge, &tool, &"c".repeat(250)),
        is_error_reply(&huge),
    ] {
        assert!(error.len() <= max, "{} bytes: {error}", error.len());
        assert!(!error.contains('…') && !error.contains("ttt"), "{error}");
        assert!(error.ends_with('.'), "{error}");
    }
    // The server's words are what is cut, never the call.
    let error = refusal(&huge, &"é".repeat(500));
    assert!(
        error.len() <= max && error.ends_with(". Next: call mcp_list_servers to see the servers.")
    );

    // A long line copied and a short name to pass: the line is given up first.
    assert_eq!(
        clean_name_wanted("fixture", &format!("echo: {}", "x".repeat(400)), "echo"),
        "No such tool on MCP server \"fixture\". Pass tool \"echo\"."
    );
    // A server that could not be asked promises nothing of the tool.
    assert_eq!(
        refusal("fixture", "boom"),
        "The server refused the call: boom. Next: see the server's tools with mcp_list_tools, \
         server \"fixture\"."
    );
    assert!(!is_error_reply("fixture").contains("schema"));
}

/// A server named by its plugin, by its name inside the plugin or by the
/// spelling its tools' names give it is answered with the name to pass. A name
/// that fits two servers, or none, is sent to the list: no guess.
#[test]
fn an_unknown_server_is_answered_with_the_name_it_meant_or_the_list() {
    use crate::tools::unknown_server;
    let names = ServerNames::from_ids([
        ("fixture", None),
        ("lulu-tavily/lulu-tavily", Some("lulu-tavily")),
        ("acme/search", Some("acme")),
        ("acme/docs", Some("acme")),
    ]);
    let error = |given: &str| unknown_server(given, &names);

    assert_eq!(
        error("search"),
        "No MCP server \"search\". Pass server \"acme/search\"."
    );
    assert_eq!(
        error("acme__search"),
        "No MCP server \"acme__search\". Pass server \"acme/search\"."
    );
    // `acme` has two servers, and `other` is nobody's name.
    for given in ["acme", "other", ""] {
        assert_eq!(
            error(given),
            format!("No MCP server \"{given}\". Next: call mcp_list_servers to see the servers."),
        );
    }

    // A name too long to repeat is given up, never cut; the name to pass stays.
    let long = format!("acme__search{}", "/".repeat(500));
    assert_eq!(
        error(&long),
        "No such MCP server. Next: call mcp_list_servers to see the servers."
    );
    let huge = "s".repeat(500);
    assert_eq!(
        error(&huge),
        "No such MCP server. Next: call mcp_list_servers to see the servers."
    );
    let huge_id = format!("p/{huge}");
    let huge_names = ServerNames::from_ids([(huge_id.as_str(), Some("p"))]);
    let max = capabilities_core::MAX_ERROR_BYTES;
    let error = unknown_server("p", &huge_names);
    assert!(error.len() <= max, "{} bytes", error.len());
    assert_eq!(
        error,
        "No such MCP server. Next: call mcp_list_servers to see the servers."
    );
}

/// What `mcp_list_tools` answers, whole: every server, one server, and a
/// tool named with no server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listing_is_answered_whole() {
    let capability = discovered_fixture().await;
    let list = tool_named(&capability, "mcp_list_tools");

    assert_eq!(
        run_json(&list, json!({})).await.to_string(),
        r#"{"code":"ok","summary":"tools listed from 1 server(s)","data":{"servers":{"fixture":{"count":1,"tools":"mcp__fixture__echo: Echo fixture text"}}}}"#
    );
    assert_eq!(
        run_json(&list, json!({"server": "fixture"}))
            .await
            .to_string(),
        r#"{"code":"ok","summary":"tools listed from 1 server(s)","data":{"servers":{"fixture":{"count":1,"tools":"mcp__fixture__echo: Echo fixture text"}}}}"#
    );
    assert_eq!(
        run_json(&list, json!({"tool": "echo"})).await.to_string(),
        r#"{"code":"ok","summary":"tool \"echo\" found on fixture","data":{"servers":{"fixture":{"count":1,"tools":"mcp__fixture__echo: Echo fixture text","input_schema":{"type":"object","properties":{"message":{"type":"string","description":"Text to echo."}}}}}}}"#
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}
