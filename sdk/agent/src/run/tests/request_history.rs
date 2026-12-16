use super::*;

#[test]
fn request_messages_prepends_system_without_mutating_history() {
    let history = RunHistory::new(vec![Message::user("hi")], "test-run", None);
    let request = history.request_messages("SYS");
    assert_eq!(request.len(), 2);
    assert!(matches!(request[0].role, Role::System));
    assert_eq!(request[0].text_content(), "SYS");
    assert!(matches!(request[1].role, Role::User));
    assert_eq!(history.len(), 1);
    assert!(matches!(history.to_vec()[0].role, Role::User));
}

#[test]
fn request_messages_keeps_system_prompt_out_of_history() {
    let history = RunHistory::new(vec![Message::user("hi")], "test-run", None);
    let request = history.request_messages("SYS");
    assert_eq!(request.len(), 2);
    assert!(matches!(request[0].role, Role::System));
    assert_messages_byte_identical(&history.to_vec(), &[Message::user("hi")]);
}

#[test]
fn request_messages_empty_prompt_is_passthrough() {
    let history = RunHistory::new(vec![Message::user("hi")], "test-run", None);
    let request = history.request_messages("");
    assert_eq!(request.len(), 1);
    assert!(matches!(request[0].role, Role::User));
}

#[test]
fn transient_context_merges_into_tail_user_message() {
    let history = RunHistory::new(vec![Message::user("hi")], "test-run", None);
    let mut request = history.request_messages("SYS");
    append_transient_user_context(&mut request, "LEDGER LINE");
    assert!(matches!(request[0].role, Role::System));
    let sys = request[0].text_content();
    assert!(sys.starts_with("SYS"), "base prompt must lead the block");
    assert!(
        !sys.contains("LEDGER LINE"),
        "changing ledger must not perturb the stable system prefix"
    );
    assert!(request
        .last()
        .unwrap()
        .text_content()
        .contains("LEDGER LINE"));
    // History is never mutated by the injection.
    assert_eq!(history.len(), 1);
    assert!(matches!(history.to_vec()[0].role, Role::User));
}

#[test]
fn transient_context_empty_is_noop() {
    let history = RunHistory::new(vec![Message::user("hi")], "test-run", None);
    let mut request = history.request_messages("SYS");
    append_transient_user_context(&mut request, "");
    assert_eq!(request[0].text_content(), "SYS");
    let req_none = history.request_messages("SYS");
    assert_eq!(req_none[0].text_content(), "SYS");
    assert_eq!(request.len(), req_none.len());
}

#[test]
fn gathering_call_filter_comes_from_tool_identity_enum() {
    let no_args = serde_json::json!({});
    let none = capabilities_core::ShellScope::NONE;
    for tool in ToolIdentity::GATHERING {
        assert!(is_gathering_call(tool.as_str(), &no_args, none), "{tool:?}");
    }
    for tool in ToolIdentity::ALL
        .iter()
        .copied()
        .filter(|tool| !ToolIdentity::GATHERING.contains(tool))
    {
        assert!(
            !is_gathering_call(tool.as_str(), &no_args, none),
            "{tool:?}"
        );
    }
    assert!(!is_gathering_call("write", &no_args, none));
    assert!(!is_gathering_call("detect_languages", &no_args, none));
    assert!(!is_gathering_call("unknown_tool", &no_args, none));
    // The one argument-dependent case: reading through the shell gathers,
    // running something does not.
    assert!(is_gathering_call(
        "bash",
        &serde_json::json!({"command": "grep -rn memory sdk/"}),
        none
    ));
    assert!(!is_gathering_call(
        "bash",
        &serde_json::json!({"command": "cargo test"}),
        none
    ));
}

/// The order of an object's keys, at any depth, is no part of a call: one
/// spelling for the repeat guard's signature and the ledger's key.
#[test]
fn a_calls_arguments_have_one_spelling_whatever_the_key_order() {
    use super::tools::work_ledger::canonical_json;
    let first: serde_json::Value =
        serde_json::from_str(r#"{"path":"a","start_line":1,"opts":{"x":1,"y":[{"b":2,"a":1}]}}"#)
            .unwrap();
    let second: serde_json::Value =
        serde_json::from_str(r#"{"opts":{"y":[{"a":1,"b":2}],"x":1},"start_line":1,"path":"a"}"#)
            .unwrap();
    assert_eq!(canonical_json(&first), canonical_json(&second));
    assert_eq!(
        canonical_json(&first),
        r#"{"opts":{"x":1,"y":[{"a":1,"b":2}]},"path":"a","start_line":1}"#
    );
    // Arrays keep their order: it is part of the call.
    assert_ne!(
        canonical_json(&serde_json::json!([1, 2])),
        canonical_json(&serde_json::json!([2, 1]))
    );
    assert_eq!(
        normalize_arg_digest(r#"{"path":"a","start_line":1}"#),
        normalize_arg_digest(r#"{"start_line":1,"path":"a"}"#)
    );
}

#[test]
fn work_ledger_dedups_varied_args_and_skips_errors() {
    let mut led = WorkLedger::default();
    // Two trivially-varied repo_map calls returning the same summary must
    // collapse to a single ledger line (the arg-variation evasion defense).
    led.record(
        "repo_map",
        r#"{"path":"."}"#,
        r#"{"code":"ok","summary":"525 symbol(s) across 90 file(s)"}"#,
    );
    led.record(
        "repo_map",
        r#"{ "path": "." }"#, // whitespace-only difference
        r#"{"code":"ok","summary":"525 symbol(s) across 90 file(s)"}"#,
    );
    // An error envelope is not "work done" — must not appear.
    led.record(
        "text_search",
        r#"{"query":"x"}"#,
        r#"{"code":"error","error":"bad pattern"}"#,
    );
    // `_return_output` is never a gather action.
    led.record("_return_output", "{}", r#"{"code":"ok","summary":"done"}"#);

    let rendered = led.render().unwrap_or_default();
    assert_eq!(
        rendered.matches("repo_map").count(),
        1,
        "varied-arg repo_map calls must collapse to one line"
    );
    assert!(rendered.contains("525 symbol(s) across 90 file(s)"));
    assert!(
        !rendered.contains("text_search"),
        "error calls must be skipped"
    );
    assert!(!rendered.contains("_return_output"));
}

#[test]
fn work_ledger_is_bounded() {
    let mut led = WorkLedger::default();
    for i in 0..(WORK_LEDGER_MAX_ENTRIES + 5) {
        led.record(
            "read",
            &format!(r#"{{"path":"f{i}.rs"}}"#),
            r#"{"code":"ok","summary":"read ok"}"#,
        );
    }
    let rendered = led.render().unwrap_or_default();
    let lines = rendered
        .lines()
        .filter(|line| line.starts_with("- "))
        .count();
    assert_eq!(
        lines, WORK_LEDGER_MAX_ENTRIES,
        "ledger must cap at WORK_LEDGER_MAX_ENTRIES entries"
    );
}

/// Two ranged reads of different files under one deep folder are two calls:
/// each has its own line, and each line names its file. The key is the whole
/// signature, not the digest a line shows, and the digest leads with the file.
#[test]
fn ranged_reads_of_different_files_under_one_deep_folder_each_get_a_line() {
    let folder = "crates/very/deep/folder/of/a/project/src";
    let ok = r#"{"code":"ok","summary":"read ok"}"#;
    let mut led = WorkLedger::default();
    for file in ["alpha.rs", "beta.rs"] {
        led.record(
            "read",
            &format!(r#"{{"end_line":120,"path":"{folder}/{file}","start_line":1}}"#),
            ok,
        );
        // The same call, its keys in the other order, is the same line.
        led.record(
            "read",
            &format!(r#"{{"start_line":1,"path":"{folder}/{file}","end_line":120}}"#),
            ok,
        );
    }
    let rendered = led.render().unwrap_or_default();
    let lines: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("- "))
        .collect();
    assert_eq!(lines.len(), 2, "{rendered}");
    assert!(lines[0].contains("alpha.rs"), "{}", lines[0]);
    assert!(lines[1].contains("beta.rs"), "{}", lines[1]);
    assert!(lines
        .iter()
        .all(|line| line.starts_with("- read({\"path\":\"")));

    // Removing one call's line leaves the other.
    led.remove(
        "read",
        &format!(r#"{{"path":"{folder}/alpha.rs","start_line":1,"end_line":120}}"#),
    );
    let rendered = led.render().unwrap_or_default();
    assert!(!rendered.contains("alpha.rs"), "{rendered}");
    assert!(rendered.contains("beta.rs"), "{rendered}");

    // The same file with two ranges is two lines as well, though a digest of
    // the folder alone would cut them alike.
    let mut led = WorkLedger::default();
    for range in [(1, 50), (51, 100)] {
        led.record(
            "read",
            &format!(
                r#"{{"path":"{folder}/gamma.rs","start_line":{},"end_line":{}}}"#,
                range.0, range.1
            ),
            ok,
        );
    }
    let rendered = led.render().unwrap_or_default();
    assert_eq!(rendered.matches("gamma.rs").count(), 2, "{rendered}");
}

#[test]
fn the_digest_leads_with_the_identifying_argument_within_its_length() {
    // `command`, `pattern`, `query`, `url` and `name` lead as `path` does, in
    // that order of preference; the others follow in key order.
    assert_eq!(
        normalize_arg_digest(r#"{"timeout":5,"command":"cargo test"}"#),
        r#"{"command":"cargo test","timeout":5}"#
    );
    assert_eq!(
        normalize_arg_digest(r#"{"query":"q","pattern":"p"}"#),
        r#"{"pattern":"p","query":"q"}"#
    );
    assert_eq!(
        normalize_arg_digest(r#"{"url":"https://a.b","name":"n"}"#),
        r#"{"url":"https://a.b","name":"n"}"#
    );
    assert_eq!(
        normalize_arg_digest(r#"{"name":"n","depth":2}"#),
        r#"{"name":"n","depth":2}"#
    );
    // A path wins over a command.
    assert_eq!(
        normalize_arg_digest(r#"{"command":"c","path":"p"}"#),
        r#"{"path":"p","command":"c"}"#
    );
    // No identifying argument: the arguments as they are, cut.
    assert_eq!(normalize_arg_digest(r#"{"b":1,"a":2}"#), r#"{"a":2,"b":1}"#);
    // Cut at 48 characters and a mark, a long one keeping the end of the path.
    let long = normalize_arg_digest(
        r#"{"path":"crates/very/deep/folder/of/a/project/src/alpha.rs","start_line":10,"end_line":120}"#,
    );
    assert!(long.chars().count() <= 49, "{long}");
    assert!(long.starts_with(r#"{"path":"…"#), "{long}");
    assert!(long.contains("src/alpha.rs"), "{long}");
}

#[test]
fn normalize_arg_digest_collapses_and_empties() {
    assert_eq!(normalize_arg_digest("{}"), "");
    assert_eq!(normalize_arg_digest("   "), "");
    // JSON formatting differences canonicalize to the same compact digest.
    assert_eq!(
        normalize_arg_digest("{ \"path\":  \".\" }"),
        "{\"path\":\".\"}"
    );
    assert_eq!(normalize_arg_digest("{\"path\":\".\"}"), "{\"path\":\".\"}");
}
