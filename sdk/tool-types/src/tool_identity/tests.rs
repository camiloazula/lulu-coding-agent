//! Tests of the tool identities, their labels and the MCP call readers.

use super::{
    fetches_url, job_label, mcp_addresses, mcp_commands, mcp_paths, mcp_server_name, mcp_texts,
    server_name_problem, tool_label, tool_name_part, ServerNameProblem, ToolIdentity,
    MAX_SERVER_NAME, MAX_TOOL_NAME_PART,
};
use crate::ShellScope;

#[test]
fn parses_every_canonical_name_round_trip() {
    for tool in ToolIdentity::ALL {
        assert_eq!(ToolIdentity::parse(tool.as_str()), Some(*tool));
    }
}

/// An MCP call's path arguments are read under their keys, whatever the
/// key's case and wherever the call puts its arguments, and only a path
/// that carries its own place is kept: a relative one is the server's to
/// resolve. A tool that is not an MCP tool has none.
#[test]
fn an_mcp_calls_paths_are_the_ones_that_carry_their_place() {
    use serde_json::json;
    let args = json!({
        "path": "/etc/hosts",
        "FILE": "~/.ssh/id_rsa",
        "dir": "src",
        "Directory": "../x",
        "filename": " C:\\Users\\me\\x",
        "share": "\\\\server\\share",
        "root": "/not-a-path-key",
        "cmd": 7
    });
    // In the order the arguments map keeps its keys.
    let mut found = mcp_paths("mcp__fs__read", &args).expect("an MCP call");
    found.sort_unstable();
    assert_eq!(found, [" C:\\Users\\me\\x", "/etc/hosts", "~/.ssh/id_rsa"]);
    assert_eq!(
        mcp_paths(
            "mcp_call_tool",
            &json!({ "arguments": { "path": "\\\\srv\\s" } })
        ),
        Some(vec!["\\\\srv\\s"])
    );
    assert_eq!(
        mcp_paths("mcp__fs__read", &json!({ "path": "c:/x", "file": "c:x" })),
        Some(vec!["c:/x"])
    );
    assert_eq!(mcp_paths("read", &args), None);
    assert_eq!(mcp_paths("mcp_list_tools", &args), None);
}

/// An MCP call's command arguments are read under their keys, and one
/// that holds only whitespace is not a line.
#[test]
fn an_mcp_calls_commands_are_read_under_their_keys() {
    use serde_json::json;
    let args = json!({ "command": "rm -rf ~", "CMD": "  ", "script": "ls", "run": "x" });
    assert_eq!(
        mcp_commands("mcp__shell__run", &args),
        Some(vec!["rm -rf ~", "ls"])
    );
    assert_eq!(
        mcp_commands("mcp_get_prompt", &json!({ "arguments": { "cmd": "ls" } })),
        Some(vec!["ls"])
    );
    assert_eq!(mcp_commands("bash", &args), None);
}

/// Every string argument of an MCP call is text sent to its server,
/// whatever its key; a value that is no string is not.
#[test]
fn an_mcp_calls_texts_are_every_string_argument() {
    use serde_json::json;
    let args = json!({ "query": "a", "path": "/b", "n": 3, "items": ["c"] });
    let mut found = mcp_texts("mcp__notes__add", &args).expect("an MCP call");
    found.sort_unstable();
    assert_eq!(found, ["/b", "a"]);
    assert_eq!(
        mcp_texts("mcp_call_tool", &json!({ "arguments": { "body": "x" } })),
        Some(vec!["x"])
    );
    assert_eq!(mcp_texts("read", &args), None);
}

/// The canonical labels (design spec §9.6): one-word verbs, and the
/// workspace root in words.
#[test]
fn each_canonical_tool_reads_as_a_verb_and_its_target() {
    use serde_json::json;
    for (name, args, shown) in [
        ("read", json!({ "path": "src/main.rs" }), "Read src/main.rs"),
        ("read", json!({ "path": "." }), "Read project"),
        ("write", json!({ "path": "new.rs" }), "Create new.rs"),
        ("edit", json!({ "path": "lib.rs" }), "Edit lib.rs"),
        (
            "bash",
            json!({ "command": "cargo test\nmore" }),
            "Run cargo test",
        ),
        (
            "text_search",
            json!({ "pattern": "todo", "path": "src" }),
            "Search \"todo\" in src",
        ),
        (
            "ast_search",
            json!({ "pattern": "fn $N", "language": "rust" }),
            "Search \"fn $N\"",
        ),
        ("repo_map", json!({}), "Map project"),
        ("repo_map", json!({ "path": "sdk" }), "Map sdk"),
        ("detect_languages", json!({}), "Detect languages"),
        (
            "web_search",
            json!({ "query": "ratatui" }),
            "Search web: ratatui",
        ),
        (
            "web_fetch",
            json!({ "url": "https://example.com/a" }),
            "Fetch example.com/a",
        ),
        ("use_skill", json!({ "name": "review" }), "Use review skill"),
    ] {
        assert_eq!(tool_label(name, &args).text(), shown, "{name}");
    }
    for tool in ToolIdentity::ALL {
        assert!(
            model::tool_display::is_one_word_verb(&tool.display().verb),
            "{tool:?}"
        );
    }
    assert_eq!(
        tool_label("search_issues", &json!({})).text(),
        "Search issues",
        "an unknown tool's name made readable"
    );
}

#[test]
fn gathering_set_matches_convergence_policy() {
    let gathering: Vec<&str> = ToolIdentity::GATHERING
        .iter()
        .copied()
        .map(ToolIdentity::as_str)
        .collect();
    assert_eq!(
        gathering,
        [
            "read",
            "repo_map",
            "text_search",
            "ast_search",
            "web_search",
            "web_fetch"
        ]
    );
    for tool in ToolIdentity::ALL {
        assert_eq!(
            tool.is_gathering(),
            ToolIdentity::GATHERING.contains(tool),
            "{tool:?}"
        );
    }
}

#[test]
fn a_bash_inspection_call_counts_as_gathering() {
    let cat = serde_json::json!({"command": "cat Cargo.toml"});
    let test = serde_json::json!({"command": "cargo test"});
    let none = ShellScope::NONE;
    assert!(ToolIdentity::Bash.is_gathering_call(&cat, none));
    assert!(!ToolIdentity::Bash.is_gathering_call(&test, none));
    assert!(!ToolIdentity::Bash.is_gathering_call(&serde_json::json!({}), none));
    // A heredoc that writes a file gathers nothing: it changes the workspace.
    let heredoc = serde_json::json!({"command": "cat > f.c << 'EOF'\nint x;\nEOF"});
    assert!(!ToolIdentity::Bash.is_gathering_call(&heredoc, none));
    // A line not known to only read, that starts with a reading program,
    // gathers as it always did: the repeat guard bounds a model that
    // repeats it.
    for command in [
        "find . -name '*.rs' | xargs grep -n TODO",
        "cat f | awk '{print $1}'",
        "grep x f | sed -n 1,5p",
        "cat a.txt 2>/dev/null || echo missing",
        "wc -l $(find . -name '*.rs')",
        "ls $(pwd)",
        "ls && rm -rf build",
    ] {
        let args = serde_json::json!({ "command": command });
        assert!(
            ToolIdentity::Bash.is_gathering_call(&args, none),
            "{command}"
        );
    }
    // Read/search tools gather regardless of arguments; writers never do.
    assert!(ToolIdentity::Read.is_gathering_call(&serde_json::json!({}), none));
    assert!(!ToolIdentity::Edit.is_gathering_call(&cat, none));
}

/// The one call whose address the URL guard reads by name: the
/// canonical `web_fetch`. Every other fetching tool declares its address
/// (`ToolDef::guarded`) and is not matched here.
#[test]
fn the_calls_that_send_an_address_are_named_once() {
    assert!(fetches_url("web_fetch"));
    for name in [
        "open_page",
        "web_search",
        "page_snapshot",
        "mcp_call_tool",
        "",
    ] {
        assert!(!fetches_url(name), "{name}");
    }
}

/// An MCP call's addresses: the top-level string arguments keyed `url`,
/// `uri` or `href` of a discovered tool, and the same keys of
/// `mcp_call_tool`'s `arguments`. Nothing else is read.
#[test]
fn an_mcp_calls_addresses_are_its_url_uri_and_href_strings() {
    use serde_json::json;
    let read = |name: &str, args: serde_json::Value| -> Option<Vec<String>> {
        mcp_addresses(name, &args).map(|found| found.into_iter().map(String::from).collect())
    };
    assert_eq!(
        read(
            "mcp__fetch__get",
            json!({ "url": "http://a/", "URI": "http://b/", "Href": "http://c/" })
        )
        .map(|mut found| {
            found.sort();
            found
        }),
        Some(vec![
            "http://a/".to_string(),
            "http://b/".to_string(),
            "http://c/".to_string()
        ])
    );
    // Another key, a longer key, a nested key and a value that is no
    // string are not addresses.
    assert_eq!(
        read(
            "mcp__s__t",
            json!({ "link": "http://a/", "urls": "http://b/", "x": { "url": "http://c/" },
                    "href": 3, "uri": null, "url ": "http://d/" })
        ),
        Some(vec![])
    );
    // `mcp_call_tool` carries the called tool's arguments in `arguments`.
    assert_eq!(
        read(
            "mcp_call_tool",
            json!({ "server": "s", "tool": "t", "url": "http://not-this/",
                    "arguments": { "url": "http://a/" } })
        ),
        Some(vec!["http://a/".to_string()])
    );
    assert_eq!(read("mcp_call_tool", json!({ "server": "s" })), None);
    assert_eq!(
        read("mcp_call_tool", json!({ "arguments": "http://a/" })),
        Some(vec![])
    );
    // `mcp_get_prompt` sends its `arguments` to the server like a call does.
    assert_eq!(
        read(
            "mcp_get_prompt",
            json!({ "server": "s", "prompt": "p", "url": "http://not-this/",
                    "arguments": { "href": "https://a/", "x": "http://b/" } })
        ),
        Some(vec!["https://a/".to_string()])
    );
    assert_eq!(read("mcp_get_prompt", json!({ "server": "s" })), None);
    // Only a value with a web scheme is an address: a server's own
    // identifier, a path, an anchor, an empty string and another scheme
    // name no place a fetch reaches.
    for value in [
        "repo://owner/name",
        "/docs/page",
        "docs/page",
        "#anchor",
        "",
        "   ",
        "mailto:me@example.com",
        "javascript:alert(1)",
        "httpx://a/",
        "http",
        "see http://a/",
        "//a/b",
    ] {
        assert_eq!(
            read(
                "mcp__s__t",
                json!({ "uri": value, "href": value, "url": value })
            ),
            Some(vec![]),
            "{value:?}"
        );
    }
    // Every web scheme is, in any case, and as a URL parser reads it:
    // leading spaces and controls and line breaks inside are ignored.
    for value in [
        "http://a/",
        "HTTPS://a/",
        "Ws://a/",
        "wss://a/",
        "ftp://a/",
        "file:///etc/passwd",
        "http:a",
        " http://a/",
        "\thttp://a/ ",
        "ht\ntp://a/",
        "ht\ttps://a/",
    ] {
        assert_eq!(
            read("mcp__s__t", json!({ "uri": value })),
            Some(vec![value.to_string()]),
            "{value:?}"
        );
    }
    // Not an MCP tool: no address is read here.
    assert_eq!(read("web_fetch", json!({ "url": "http://a/" })), None);
    assert_eq!(read("mcp_list_tools", json!({ "url": "http://a/" })), None);
    // A call whose arguments are no object has none.
    assert_eq!(read("mcp__s__t", json!("http://a/")), Some(vec![]));
}

#[test]
fn a_server_name_is_letters_digits_hyphen_and_underscore_with_no_double_underscore() {
    let longest = "a".repeat(MAX_SERVER_NAME);
    for good in ["a", "a-b", "a_b", "A1", longest.as_str()] {
        assert_eq!(server_name_problem(good), None, "{good}");
    }
    let too_long = "a".repeat(MAX_SERVER_NAME + 1);
    for bad in [
        "a.b",
        "a/b",
        "a__b",
        "notes__local",
        "_a",
        "a_",
        "-a",
        "a-",
        "\u{fc}ber",
        "",
        too_long.as_str(),
        "a._b",
        "a_.b",
    ] {
        assert!(server_name_problem(bad).is_some(), "{bad:?}");
    }
    assert_eq!(
        server_name_problem("a__b"),
        Some(ServerNameProblem::DoubleUnderscore)
    );
    assert_eq!(
        server_name_problem("a.b"),
        Some(ServerNameProblem::Character)
    );
    assert_eq!(server_name_problem("_a"), Some(ServerNameProblem::Edge));
    assert_eq!(server_name_problem(""), Some(ServerNameProblem::Length));
}

/// A refused name says why in one of four sentences, whole: the words a
/// plugin's row and a configured server's row show.
#[test]
fn a_refused_server_name_says_why_in_these_words() {
    let too_long = "a".repeat(MAX_SERVER_NAME + 1);
    for (name, why) in [
        ("", "the name is empty or longer than 64 characters"),
        (
            too_long.as_str(),
            "the name is empty or longer than 64 characters",
        ),
        (
            "a.b",
            "the name has a character other than letters, digits, `-` and `_`",
        ),
        ("_a", "the name must start and end with a letter or digit"),
        (
            "a__b",
            "the name holds `__`, which separates the parts of a tool's name",
        ),
    ] {
        assert_eq!(
            server_name_problem(name).as_ref().map(ToString::to_string),
            Some(why.to_string()),
            "{name:?}"
        );
    }
}

#[test]
fn a_plugins_main_server_goes_by_the_plugin_unless_a_user_server_has_its_name() {
    let none: [&str; 0] = [];
    assert_eq!(mcp_server_name("notes", None, none), "notes");
    assert_eq!(
        mcp_server_name("lulu-exa/lulu-exa", Some("lulu-exa"), none),
        "lulu-exa"
    );
    assert_eq!(
        mcp_server_name("lulu-exa/other", Some("lulu-exa"), none),
        "lulu-exa/other"
    );
    assert_eq!(
        mcp_server_name("lulu-exa/lulu-exa", Some("lulu-exa"), ["lulu-exa"]),
        "lulu-exa/lulu-exa"
    );
    // Another spelling of the same part of a tool's name displaces it too.
    assert_eq!(mcp_server_name("a.b/a.b", Some("a.b"), ["a_b"]), "a.b/a.b");
    assert_eq!(mcp_server_name("a.b/a.b", Some("a.b"), ["other"]), "a.b");
    // A server that only starts like the plugin is not its main server.
    assert_eq!(mcp_server_name("p/pp", Some("p"), none), "p/pp");
}

#[test]
fn a_tool_name_part_has_no_double_underscore() {
    assert_eq!(
        tool_name_part("slack/search messages"),
        "slack_search_messages"
    );
    assert_eq!(tool_name_part("a__b"), "a_b");
    assert_eq!(tool_name_part("!!!"), "unnamed");
    assert_eq!(tool_name_part(&"a".repeat(80)).len(), MAX_TOOL_NAME_PART);
}

/// A wait and a stop name the job's command as a `Run` row does: the
/// line that does something, past a `cd` and a banner; and say nothing
/// they cannot know when the command has nothing to show.
#[test]
fn a_wait_and_a_stop_name_the_command_of_their_job() {
    use super::split_job_label;
    let wait = job_label(ToolIdentity::Wait, "just verify");
    assert_eq!(wait.text(), "Wait for just verify");
    let stop = job_label(ToolIdentity::Stop, "cd /work/app && cargo test\nexit 0");
    assert_eq!(stop.verb, "Stop");
    assert_eq!(stop.text(), "Stop cargo test");
    let banner = job_label(ToolIdentity::Wait, "echo '== go ==' && make all\nmake more");
    assert_eq!(banner.text(), "Wait for make all");
    // Nothing to show: the static label, which reads as it always did.
    assert_eq!(
        job_label(ToolIdentity::Wait, "").text(),
        "Wait for the background job"
    );
    assert_eq!(
        job_label(ToolIdentity::Stop, "  ").text(),
        "Stop the background job"
    );
    // A frontend sets the command in code: the words before it, and it.
    assert_eq!(
        split_job_label(ToolIdentity::Wait, &wait),
        Some(("for ", "just verify"))
    );
    assert_eq!(
        split_job_label(ToolIdentity::Stop, &stop),
        Some(("", "cargo test"))
    );
    assert_eq!(
        split_job_label(ToolIdentity::Wait, &job_label(ToolIdentity::Wait, "")),
        None,
        "the static label names no job"
    );
    assert_eq!(split_job_label(ToolIdentity::Read, &wait), None);
    // Not a job tool: its own label.
    assert_eq!(
        job_label(ToolIdentity::Read, "ls").verb,
        ToolIdentity::Read
            .display()
            .label(&serde_json::Value::Null)
            .verb
    );
}
