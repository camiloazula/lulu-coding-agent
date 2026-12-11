//! The hook program of the `redact-paths` example plugin.
//!
//! lulu starts it once per event, writes one JSON-RPC line on its stdin, and
//! reads one JSON-RPC line from its stdout. It answers three methods:
//!
//! - `plugin/describe`: the hook points it implements;
//! - `hook/before_tool`: deny a `bash` call that runs `rm` with both a
//!   recursive and a force flag;
//! - `hook/after_tool`: write the user's home folder as `~` in the result the
//!   model is about to read.
//!
//! Every other line gets a JSON-RPC error, still one line, so lulu reads a
//! clear failure instead of a crash.
//!
//! It depends on `serde_json` and nothing of lulu's, as a plugin outside this
//! repository would: the contract is the JSON in `docs/plugins.md`, and this
//! crate's tests hold its replies to lulu's own types and run it through
//! lulu's runner, so it cannot drift from them.

use std::io::{BufRead, Write};
use std::process::ExitCode;

use serde_json::{json, Value};

/// The hook contract's version, in every `params` and every `result`.
const PROTOCOL: u64 = 1;

/// JSON-RPC: the line is not JSON.
const PARSE_ERROR: i64 = -32700;
/// JSON-RPC: the JSON is not a request.
const INVALID_REQUEST: i64 = -32600;
/// JSON-RPC: the method is not one this program answers.
const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC: the params are not the method's input.
const INVALID_PARAMS: i64 = -32602;

fn main() -> ExitCode {
    let mut line = Vec::new();
    if std::io::stdin()
        .lock()
        .read_until(b'\n', &mut line)
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    let home = std::env::home_dir();
    let response = handle(&line, home.as_deref().and_then(|home| home.to_str()));
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{response}")
        .and_then(|()| out.flush())
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Answer one request line. `home` is the user's home folder, the one lulu's
/// file tools read `~` as.
fn handle(line: &[u8], home: Option<&str>) -> Value {
    let Ok(request) = serde_json::from_slice::<Value>(line) else {
        return failure(&Value::Null, PARSE_ERROR, "the line is not JSON");
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request.get("method").and_then(Value::as_str);
    let (Some("2.0"), Some(method)) = (request.get("jsonrpc").and_then(Value::as_str), method)
    else {
        return failure(&id, INVALID_REQUEST, "not a JSON-RPC 2.0 request");
    };
    let params = request.get("params").unwrap_or(&Value::Null);
    if params.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
        return failure(&id, INVALID_PARAMS, "this program speaks protocol 1");
    }
    let result = match method {
        "plugin/describe" => Ok(json!({
            "protocol": PROTOCOL,
            "hooks": ["before_tool", "after_tool"],
        })),
        "hook/before_tool" => gate(params),
        "hook/after_tool" => redact(params, home),
        other => {
            return failure(
                &id,
                METHOD_NOT_FOUND,
                &format!("{other} is not implemented"),
            )
        }
    };
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(message) => failure(&id, INVALID_PARAMS, message),
    }
}

fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

/// `before_tool`: deny `rm -rf`, let everything else go.
fn gate(params: &Value) -> Result<Value, &'static str> {
    let args = params
        .get("args")
        .and_then(Value::as_object)
        .ok_or("before_tool params need an args object")?;
    let command = args.get("command").and_then(Value::as_str);
    Ok(if command.is_some_and(runs_rm_recursive_force) {
        json!({
            "protocol": PROTOCOL,
            "action": "deny",
            "reason": "rm with -r and -f is refused in this project; remove named files \
                       one at a time, or ask the user",
        })
    } else {
        json!({ "protocol": PROTOCOL, "action": "proceed" })
    })
}

/// `after_tool`: write the home folder as `~`. The result is only sent back
/// when it changed.
fn redact(params: &Value, home: Option<&str>) -> Result<Value, &'static str> {
    let result = params
        .get("result")
        .and_then(Value::as_str)
        .ok_or("after_tool params need a result string")?;
    let redacted = home.map_or_else(|| result.to_owned(), |home| redact_home(result, home));
    Ok(if redacted == result {
        json!({ "protocol": PROTOCOL })
    } else {
        json!({ "protocol": PROTOCOL, "result": redacted })
    })
}

// ---------------------------------------------------------------------------
// rm -rf
// ---------------------------------------------------------------------------

/// Whether `command` runs `rm` with a recursive flag and a force flag, in any
/// spelling: `-rf`, `-fr`, `-Rf`, `-r -f`, `--recursive --force`, flags after
/// the files, `sudo rm`, `/bin/rm`, inside `a && b`, `$(...)` or quotes.
///
/// It does not catch other ways to delete a tree: `find -delete`, `git clean`,
/// `rsync --delete`, a script, an alias or a variable that holds `rm`, `\rm`,
/// shortened long flags (`--rec --for`), or `rm` built from pieces. It also
/// refuses a command that only mentions `rm -rf`, such as `echo rm -rf`. It is
/// a guard against the model's habit, not a sandbox.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn runs_rm_recursive_force(command: &str) -> bool {
    command
        .split(|c: char| {
            matches!(
                c,
                ';' | '|' | '&' | '\n' | '\r' | '(' | ')' | '`' | '{' | '}'
            )
        })
        .any(segment_runs_rm_recursive_force)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn segment_runs_rm_recursive_force(segment: &str) -> bool {
    let words: Vec<&str> = segment
        .split_whitespace()
        .map(|word| word.trim_matches(|c| c == '"' || c == '\''))
        .collect();
    let mut rms: Vec<usize> = words
        .iter()
        .enumerate()
        .filter(|(_, word)| **word == "rm" || word.ends_with("/rm"))
        .map(|(index, _)| index)
        .collect();
    rms.push(words.len());
    rms.windows(2).any(|pair| {
        let (mut recursive, mut force) = (false, false);
        for word in &words[pair[0] + 1..pair[1]] {
            if *word == "--" {
                break;
            }
            if let Some(long) = word.strip_prefix("--") {
                recursive |= long == "recursive";
                force |= long == "force";
            } else if let Some(short) = word.strip_prefix('-') {
                recursive |= short.contains(['r', 'R']);
                force |= short.contains('f');
            }
        }
        recursive && force
    })
}

// ---------------------------------------------------------------------------
// The home folder
// ---------------------------------------------------------------------------

/// `text` with every mention of the folder `home` written as `~`, so with
/// `home` `/Users/me`, `/Users/me/app/main.rs` reads `~/app/main.rs`. lulu's
/// file tools read `~` back as the same folder, so the model can use the path.
///
/// Only the user's own home is written so: another user's (`/home/bob`) is
/// left as it is, since `~` would name the wrong folder. A home of `/` or a
/// relative one changes nothing. It does not catch a path split over two
/// lines, or the home spelled another way (through a link, or `$HOME`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn redact_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    if !home.starts_with('/') || home.len() < 2 {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
        if rest.starts_with(home) && is_home_at(text, at, home.len()) {
            out.push('~');
            at += home.len();
        } else if let Some(c) = rest.chars().next() {
            out.push(c);
            at += c.len_utf8();
        }
    }
    out
}

/// Whether the `len` bytes at `at` (which spell the home) are the whole
/// folder: a path starts there (`/tmp/Users/me` is not the home) and the name
/// ends there (`/Users/me2` is not `/Users/me`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_home_at(text: &str, at: usize, len: usize) -> bool {
    let name_char = |c: char| c.is_alphanumeric() || "_-.".contains(c);
    let starts_a_path = text[..at]
        .chars()
        .next_back()
        .is_none_or(|before| !(name_char(before) || "/~".contains(before)));
    // The folder ends only where a path or the text plainly does: a `/`, the
    // end, a space or a delimiter. Any other character goes on with the name
    // (`/Users/me+shared`, `/Users/me2`), since nearly anything is legal in a
    // file name; a lone `.` before a space or the end is the sentence's
    // (`in /Users/me.`).
    let delimiter = |c: char| c.is_whitespace() || "\"'`),;:]}>|".contains(c);
    let after = &text[at + len..];
    let ends_here = match after.chars().next() {
        None => true,
        Some(c) if c == '/' || delimiter(c) => true,
        Some('.') => after[1..].chars().next().is_none_or(delimiter),
        Some(_) => false,
    };
    starts_a_path && ends_here
}

#[cfg(test)]
mod tests {

    use super::*;
    use agent::capabilities_core::plugin_wire::{
        AfterToolReply, DescribeReply, HookMethod, HookPoint, HookRequest, HookResponse,
        ToolGateReply,
    };

    const HOME: &str = "/Users/me";

    /// The reply to `line`, parsed by lulu's own envelope.
    fn answer(line: &str) -> HookResponse {
        let reply = handle(line.as_bytes(), Some(HOME)).to_string();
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
            let reply = handle(line.as_bytes(), Some(HOME));
            assert_eq!(reply["jsonrpc"], "2.0", "{line}");
            assert_eq!(reply["error"]["code"], code, "{line}");
            assert!(reply.get("result").is_none(), "{line}");
        }
        let reply = handle(&[0xff, 0xfe, b'\n'], Some(HOME));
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
}
