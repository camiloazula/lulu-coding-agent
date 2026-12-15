//! The example hook: its replies, bad lines, the rm guard, and the home folder hidden.

use super::*;
use agent::capabilities_core::plugin_wire::{
    AfterToolReply, DescribeReply, HookMethod, HookPoint, HookRequest, HookResponse, ToolGateReply,
};

const HOME: &str = "/Users/me";

/// The reply to `line`, parsed by lulu's own envelope.
fn answer(line: &str) -> HookResponse {
    let reply = answer_line(line.as_bytes(), Some(HOME)).to_string();
    assert!(!reply.contains('\n'), "one line: {reply}");
    serde_json::from_str(&reply).unwrap()
}

fn result(response: HookResponse) -> Value {
    match response {
        HookResponse::Success(success) => success.result,
        HookResponse::Failure(failure) => panic!("{failure:?}"),
    }
}

fn error_code(response: &HookResponse) -> i64 {
    match response {
        HookResponse::Failure(failure) => failure.error.code,
        HookResponse::Success(success) => panic!("{success:?}"),
    }
}

#[test]
fn the_replies_are_lulus_reply_types() {
    let describe = result(answer(&HookRequest::describe().to_line()));
    let describe: DescribeReply = serde_json::from_value(describe).unwrap();
    assert_eq!(
        describe.hooks,
        [HookPoint::BeforeTool, HookPoint::AfterTool]
    );

    // The fixture `lulu plugin check` sends is `rm -rf build`.
    let point = HookPoint::BeforeTool;
    let gate = result(answer(
        &HookRequest::for_hook(point, point.fixture_params()).to_line(),
    ));
    let gate: ToolGateReply = serde_json::from_value(gate).unwrap();
    assert!(matches!(gate, ToolGateReply::Deny { .. }), "{gate:?}");

    let mut params = point.fixture_params();
    params["args"]["command"] = json!("ls");
    let gate = result(answer(&HookRequest::for_hook(point, params).to_line()));
    let gate: ToolGateReply = serde_json::from_value(gate).unwrap();
    assert!(matches!(
        gate,
        ToolGateReply::Proceed {
            updated_args: None,
            ..
        }
    ));

    let point = HookPoint::AfterTool;
    let mut params = point.fixture_params();
    params["result"] = json!("/Users/me/app");
    let after = result(answer(&HookRequest::for_hook(point, params).to_line()));
    let after: AfterToolReply = serde_json::from_value(after).unwrap();
    assert_eq!(after.result.as_deref(), Some("~/app"));

    let mut params = point.fixture_params();
    params["result"] = json!("nothing to hide");
    let after = result(answer(&HookRequest::for_hook(point, params).to_line()));
    let after: AfterToolReply = serde_json::from_value(after).unwrap();
    assert_eq!(after.result, None, "an unchanged result is not sent back");
}

#[test]
fn every_other_method_gets_a_method_not_found_error() {
    for point in HookPoint::ALL {
        if matches!(point, HookPoint::BeforeTool | HookPoint::AfterTool) {
            continue;
        }
        let response = answer(&HookRequest::for_hook(point, point.fixture_params()).to_line());
        assert_eq!(response.id(), 1, "{}", point.as_str());
        assert_eq!(
            error_code(&response),
            METHOD_NOT_FOUND,
            "{}",
            point.as_str()
        );
    }
    let egress = HookRequest::new(HookMethod::BeforeToolEgress, json!({"protocol": 1}));
    assert_eq!(error_code(&answer(&egress.to_line())), METHOD_NOT_FOUND);
}

#[test]
fn a_line_that_is_not_a_request_gets_an_error_not_a_crash() {
    for (line, code) in [
        ("", PARSE_ERROR),
        ("not json", PARSE_ERROR),
        ("{\"jsonrpc\":\"2.0\",\"id\":1", PARSE_ERROR),
        ("[]", INVALID_REQUEST),
        ("{\"jsonrpc\":\"1.0\",\"id\":1,\"method\":\"plugin/describe\"}", INVALID_REQUEST),
        ("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":7}", INVALID_REQUEST),
        ("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"plugin/describe\"}", INVALID_PARAMS),
        (
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"plugin/describe\",\"params\":{\"protocol\":2}}",
            INVALID_PARAMS,
        ),
        (
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"hook/before_tool\",\"params\":{\"protocol\":1}}",
            INVALID_PARAMS,
        ),
        (
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"hook/after_tool\",\"params\":{\"protocol\":1,\"result\":3}}",
            INVALID_PARAMS,
        ),
    ] {
        let reply = answer_line(line.as_bytes(), Some(HOME));
        assert_eq!(reply["jsonrpc"], "2.0", "{line}");
        assert_eq!(reply["error"]["code"], code, "{line}");
        assert!(reply.get("result").is_none(), "{line}");
    }
    let reply = answer_line(&[0xff, 0xfe, b'\n'], Some(HOME));
    assert_eq!(reply["error"]["code"], PARSE_ERROR);
}

#[test]
fn rm_with_both_flags_is_caught_in_every_spelling() {
    for command in [
        "rm -rf build",
        "rm -fr build",
        "rm -Rf build",
        "rm -rfv build",
        "rm -r -f build",
        "rm -f -r build",
        "rm --recursive --force build",
        "rm -r --force build",
        "rm build -rf",
        "sudo rm -rf /tmp/x",
        "/bin/rm -rf x",
        "cd x && rm -rf .",
        "ls; rm -rf x",
        "echo hi | xargs rm -rf",
        "echo $(rm -rf x)",
        "sh -c \"rm -rf x\"",
        "rm -rf 'a b'",
        "rm a\nrm -rf b",
        "find . -exec rm -rf {} +",
    ] {
        assert!(runs_rm_recursive_force(command), "{command}");
    }
}

#[test]
fn other_commands_pass() {
    for command in [
        "ls",
        "rm file.txt",
        "rm -r build",
        "rm -f file.txt",
        "rm -v file.txt",
        "rm -- -rf",
        "rmdir build",
        "grep -rf patterns src",
        "format -rf",
        "rm -r a && echo -f",
        "rm -r a; ls -f",
        "git status",
        "",
    ] {
        assert!(!runs_rm_recursive_force(command), "{command}");
    }
}

#[test]
fn what_the_guard_does_not_catch_is_stated_in_a_test() {
    // Documented gaps: other ways to delete a tree, and a mention.
    for command in [
        "find build -delete",
        "git clean -fdx",
        "python3 clean.py",
        "\\rm -rf build",
        "rm --rec --for build",
    ] {
        assert!(!runs_rm_recursive_force(command), "{command}");
    }
    assert!(runs_rm_recursive_force("echo rm -rf"));
}

#[test]
fn the_home_folder_becomes_a_tilde() {
    assert_eq!(redact_home("/Users/me/app/main.rs", HOME), "~/app/main.rs");
    assert_eq!(redact_home("/Users/me", HOME), "~");
    assert_eq!(redact_home("at /Users/me.", HOME), "at ~.");
    assert_eq!(
        redact_home("\"/Users/me/x\" and (/Users/me)", HOME),
        "\"~/x\" and (~)"
    );
    assert_eq!(
        redact_home("PATH=/Users/me/bin:/Users/me/.cargo/bin", HOME),
        "PATH=~/bin:~/.cargo/bin",
        "every mention in the text"
    );
    assert_eq!(
        redact_home("Äpfel /home/jürgen/ü", "/home/jürgen/"),
        "Äpfel ~/ü",
        "a trailing slash on the home is the same home"
    );
}

#[test]
fn other_text_is_left_alone() {
    for text in [
        "",
        "no paths here",
        "/Users/bob/x",
        "/home/me/x",
        "/Users/me2/x",
        "/Users/me.bak/x",
        "/Users/me+shared/file",
        "/Users/me.d/x",
        "/Users/me@work/x",
        "/Users/me~/x",
        "/Users/me-old",
        "/tmp/Users/me/x",
        "~/Users/me",
        "my/Users/me",
        "/Users/",
        "C:\\Users\\me\\x",
    ] {
        assert_eq!(redact_home(text, HOME), text);
    }
    for home in ["/", "", "relative/me"] {
        assert_eq!(redact_home("/Users/me/x", home), "/Users/me/x", "{home:?}");
    }
}
