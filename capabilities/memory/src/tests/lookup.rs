//! `history_lookup`: the journal it reads, each kind, and the forms a model sends.

use super::*;

#[tokio::test]
async fn history_lookup_reads_the_session_journal() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let event = history::tool_event_from_result(
        SESSION,
        "run-1",
        1,
        "bash",
        &serde_json::json!({"command": "cargo check"}),
        r#"{"code":"error","error":"failed","data":{"command":"cargo check","exit_code":101}}"#,
    );
    history::append_event_nofollow(workspace.path(), &layout(SESSION), &event).unwrap();

    let tools = capability.tools();
    assert_eq!(tools.len(), 1);
    let tool = &tools[0];
    assert_eq!(tool.def.name, "history_lookup");
    // The words the model reads, pinned in full (its first sentence is the
    // discovery note's line for the tool; the metadata guard in `clients/cli`
    // holds its length).
    assert_eq!(
        tool.def.description,
        "Look up what already happened in this session. It finds the last failed command, the last passing test run, the events that touched a file, or the events that hold a text. Use it to recover a fact after earlier output was dropped, not to search the code."
    );
    assert!(tool.def.deferred);
    assert!(tool.read_only);
    capabilities_core::check_tool_metadata(&tools).unwrap();
    capabilities_core::check_tool_display(&tools).unwrap();

    let ctx = session_ctx(&capability, workspace.path(), SESSION);
    let output = (tool.handler)(ctx, serde_json::json!({"kind": "last_failed_command"}))
        .await
        .unwrap();
    assert!(output.contains("cargo check"), "{output}");

    let output = (tool.handler)(
        CapabilityContext::detached(),
        serde_json::json!({"kind": "last_failed_command"}),
    )
    .await
    .unwrap();
    assert!(output.contains("no workspace"), "{output}");
}

/// Each kind of `history_lookup`, through the real handler: what it finds, and
/// the kind and value the result echoes. A `value` given to a kind that takes
/// none is ignored.
#[tokio::test]
async fn history_lookup_answers_each_kind() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let events = [
        history::tool_event_from_result(
            SESSION,
            "run-1",
            1,
            "bash",
            &serde_json::json!({"command": "cargo test"}),
            r#"{"data":{"command":"cargo test","exit_code":0}}"#,
        ),
        history::tool_event_from_result(
            SESSION,
            "run-1",
            2,
            "bash",
            &serde_json::json!({"command": "cargo check"}),
            r#"{"code":"error","error":"failed","data":{"command":"cargo check","exit_code":101}}"#,
        ),
        history::tool_event_from_result(
            SESSION,
            "run-1",
            3,
            "read",
            &serde_json::json!({"path": "src/lib.rs"}),
            r#"{"summary":"FILE src/lib.rs","data":{"path":"src/lib.rs"}}"#,
        ),
    ];
    for event in &events {
        history::append_event_nofollow(workspace.path(), &layout(SESSION), event).unwrap();
    }
    let tools = capability.tools();
    let tool = &tools[0];
    let ask = |args: serde_json::Value| {
        let ctx = session_ctx(&capability, workspace.path(), SESSION);
        async move {
            let output = (tool.handler)(ctx, args).await.unwrap();
            serde_json::from_str::<serde_json::Value>(&output).unwrap()
        }
    };

    let failed = ask(serde_json::json!({"kind": "last_failed_command"})).await;
    assert_eq!(failed["code"], "ok", "{failed}");
    assert_eq!(failed["data"]["kind"], "last_failed_command");
    assert!(failed["data"].get("value").is_none(), "{failed}");
    assert!(
        failed["data"]["result"]
            .as_str()
            .unwrap()
            .contains("cargo check"),
        "{failed}"
    );

    // The value of a kind that takes none is ignored, and not echoed.
    let passed = ask(serde_json::json!({"kind": "last_successful_test", "value": "x"})).await;
    assert_eq!(passed["data"]["kind"], "last_successful_test");
    assert!(passed["data"].get("value").is_none(), "{passed}");
    assert!(
        passed["data"]["result"]
            .as_str()
            .unwrap()
            .contains("cargo test"),
        "{passed}"
    );

    let file = ask(serde_json::json!({"kind": "file", "value": "src/lib.rs"})).await;
    assert_eq!(file["data"]["kind"], "file");
    assert_eq!(file["data"]["value"], "src/lib.rs");
    assert!(
        file["data"]["result"]
            .as_str()
            .unwrap()
            .starts_with("read src/lib.rs"),
        "{file}"
    );

    let search = ask(serde_json::json!({"kind": "search", "value": "cargo check"})).await;
    assert_eq!(search["data"]["kind"], "search");
    assert_eq!(search["data"]["value"], "cargo check");
    assert!(
        search["data"]["result"]
            .as_str()
            .unwrap()
            .contains("cargo check"),
        "{search}"
    );
}

/// What the schema does not advertise is not refused: a kind in any case, the
/// old `last_passed_command`, a number for `value`, and the words "None",
/// "null" and "nil" as a text to search for, which argument coercion would
/// otherwise turn into null.
#[tokio::test]
async fn history_lookup_reads_the_forms_a_weak_model_sends() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let events = [
        history::tool_event_from_result(
            SESSION,
            "run-1",
            1,
            "bash",
            &serde_json::json!({"command": "cargo test"}),
            r#"{"data":{"command":"cargo test","exit_code":0}}"#,
        ),
        history::tool_event_from_result(
            SESSION,
            "run-1",
            2,
            "bash",
            &serde_json::json!({"command": "make"}),
            r#"{"code":"error","error":"failed","data":{"command":"make","exit_code":101}}"#,
        ),
        history::tool_event_from_result(
            SESSION,
            "run-1",
            3,
            "read",
            &serde_json::json!({"path": "None"}),
            r#"{"summary":"FILE None","data":{"path":"None"}}"#,
        ),
        history::tool_event_from_result(
            SESSION,
            "run-1",
            4,
            "bash",
            &serde_json::json!({"command": "echo nil null"}),
            r#"{"data":{"command":"echo nil null","exit_code":0}}"#,
        ),
    ];
    for event in &events {
        history::append_event_nofollow(workspace.path(), &layout(SESSION), event).unwrap();
    }
    let tools = capability.tools();
    let tool = &tools[0];
    let ask = |args: serde_json::Value| {
        let ctx = session_ctx(&capability, workspace.path(), SESSION);
        async move {
            let output = (tool.handler)(ctx, args).await.unwrap();
            serde_json::from_str::<serde_json::Value>(&output).unwrap()
        }
    };
    let result = |envelope: &serde_json::Value| envelope["data"]["result"].to_string();

    for kind in ["Search", "SEARCH", "search"] {
        let found = ask(serde_json::json!({"kind": kind, "value": "cargo test"})).await;
        assert_eq!(found["data"]["kind"], "search", "{found}");
        assert!(result(&found).contains("cargo test"), "{found}");
    }
    let upper = ask(serde_json::json!({"kind": "FILE", "value": "None"})).await;
    assert_eq!(upper["data"]["kind"], "file", "{upper}");
    let passed = ask(serde_json::json!({"kind": "last_passed_command"})).await;
    assert_eq!(passed["data"]["kind"], "last_successful_test", "{passed}");
    assert!(result(&passed).contains("echo nil null"), "{passed}");

    // A number is its text: `101` is in the failed `make` event's exit code.
    let number = ask(serde_json::json!({"kind": "search", "value": 101})).await;
    assert_eq!(number["data"]["value"], "101", "{number}");
    assert!(result(&number).contains("make"), "{number}");

    // The words for nothing are texts to look for, for `search` and `file`.
    for word in ["None", "null", "nil", "NONE"] {
        let search = ask(serde_json::json!({"kind": "search", "value": word})).await;
        assert_eq!(search["code"], "ok", "{word}: {search}");
        assert_eq!(search["data"]["value"], word, "{word}: {search}");
        assert!(!result(&search).contains("No matching"), "{word}: {search}");
    }
    let file = ask(serde_json::json!({"kind": "file", "value": "None"})).await;
    assert_eq!(file["data"]["value"], "None", "{file}");
    assert!(result(&file).contains("read None"), "{file}");

    // A real null, or a missing value, is still "no value".
    let none = ask(serde_json::json!({"kind": "file", "value": null})).await;
    assert_eq!(none["code"], "error", "{none}");
}

/// `file` and `search` with nothing to look for are an error that says which
/// argument to add; a kind that is not one of the four is refused by the
/// decoder with the kinds it knows.
#[tokio::test]
async fn history_lookup_without_a_value_or_with_an_unknown_kind_says_what_to_send() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let tools = capability.tools();
    let tool = &tools[0];

    for args in [
        serde_json::json!({"kind": "file"}),
        serde_json::json!({"kind": "search", "value": ""}),
        serde_json::json!({"kind": "file", "value": "  "}),
    ] {
        let ctx = session_ctx(&capability, workspace.path(), SESSION);
        let output = (tool.handler)(ctx, args).await.unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(parsed["code"], "error", "{output}");
        let error = parsed["error"].as_str().unwrap();
        assert!(error.contains("needs `value`"), "{error}");
        assert!(error.contains(r#"{"kind": ""#), "an example call: {error}");
    }

    let ctx = session_ctx(&capability, workspace.path(), SESSION);
    let error = (tool.handler)(ctx, serde_json::json!({"kind": "query"}))
        .await
        .expect_err("an unknown kind does not decode")
        .to_string();
    assert!(error.contains("last_failed_command"), "{error}");
    assert!(error.contains("search"), "{error}");
    // The old argument is gone.
    let ctx = session_ctx(&capability, workspace.path(), SESSION);
    let error = (tool.handler)(ctx, serde_json::json!({"query": "last_failed_command"}))
        .await
        .expect_err("`query` is not an argument any more")
        .to_string();
    assert!(error.contains("kind"), "{error}");
}
