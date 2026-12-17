//! The hook program the runner's tests run. Never shipped, never a script.
//!
//! The behaviour is the first argument, or `LULU_HOOK_BEHAVIOUR` when there is
//! none. The runner removes every `LULU_*` variable from a hook's environment
//! on purpose, so the tests pass the behaviour as an argument.
//!
//! This is a child of the tests, not a program built on the SDK: it reads no
//! config and runs no tool, so it does not enter the OS sandbox.
#![expect(
    clippy::print_stderr,
    reason = "a test hook writes its stderr line on purpose"
)]
#![expect(
    clippy::exit,
    reason = "a test hook's exit code is what its test reads"
)]

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let behaviour = args
        .first()
        .cloned()
        .or_else(|| std::env::var("LULU_HOOK_BEHAVIOUR").ok())
        .unwrap_or_else(|| "ack".to_owned());

    let mut input = String::new();
    // A behaviour that never reads leaves the request unread; one that reads
    // late reads it itself.
    if !matches!(
        behaviour.as_str(),
        "never_read" | "sleep_unread" | "write_then_read"
    ) {
        let _ = std::io::stdin().lock().read_line(&mut input);
    }
    let request: Value = serde_json::from_str(input.trim()).unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);

    match behaviour.as_str() {
        name @ ("ack" | "echo" | "exit3" | "garbage" | "nothing" | "never_read" | "two_lines"
        | "id2" | "protocol2" | "no_protocol" | "not_jsonrpc" | "result_and_error"
        | "neither" | "rpc_error" | "unknown_field" | "describe") => {
            wire_behaviour(name, &params);
        }
        name @ ("write" | "connect") => {
            sandbox_behaviour(name, &args);
        }
        name @ ("big" | "stderr" | "stderr_reply" | "write_data" | "dump") => {
            output_behaviour(name, &input);
        }
        name @ ("sleep" | "sleep_unread" | "write_then_read" | "orphan" | "slow") => {
            timing_behaviour(name, &args, &mut input, &request);
        }
        // The behaviours below answer as a plugin would, by the hook the
        // request names (`method`) and the arguments after the behaviour.
        name @ ("deny_tool" | "deny_noisy" | "deny_writable" | "rewrite_path" | "grow_path") => {
            gate_behaviour(name, &args, &params, &request);
        }
        name @ ("system_context" | "drop_tool" | "append_result" | "append_answer" | "retry"
        | "abort") => {
            edit_behaviour(name, &args, &params);
        }
        name @ ("pause_record" | "probe_ok" | "probe_id2" | "record") => {
            recording_behaviour(name, &args, &request);
        }
        other => unknown(other),
    }
}

/// The wire's cases: a reply that is right, the input echoed, an exit code,
/// nothing at all, and each way a reply line can break the wire's order.
fn wire_behaviour(behaviour: &str, params: &Value) {
    match behaviour {
        "ack" => reply(&json!({"protocol": 1})),
        // The input comes back as the result.
        "echo" => reply(params),
        "exit3" => std::process::exit(3),
        "garbage" => emit("this is not json\n"),
        "nothing" | "never_read" => {}
        "two_lines" => {
            let line = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1}});
            emit(&format!("{line}\n{line}\n"));
        }
        "id2" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 2, "result": {"protocol": 1}})
        )),
        "protocol2" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 2}})
        )),
        "no_protocol" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 1, "result": {"ok": true}})
        )),
        "not_jsonrpc" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "1.0", "id": 1, "result": {"protocol": 1}})
        )),
        "result_and_error" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1},
                   "error": {"code": 1, "message": "both"}})
        )),
        "neither" => emit(&format!("{}\n", json!({"jsonrpc": "2.0", "id": 1}))),
        "rpc_error" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32603, "message": "the gate crashed"}})
        )),
        "unknown_field" => emit(&format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1, "surprise": true}})
        )),
        "describe" => reply(&json!({"protocol": 1, "hooks": ["before_tool", "after_tool"]})),
        other => unknown(other),
    }
}

/// The sandbox's cases: what a hook may reach, named by `args`.
fn sandbox_behaviour(behaviour: &str, args: &[String]) {
    match behaviour {
        // The sandbox's cases: write the file named next, or connect to the
        // address named next; acknowledge when it could, exit 7 or 8 when not.
        "write" => match args.get(1).map(|path| std::fs::write(path, "hook\n")) {
            Some(Ok(())) => reply(&json!({"protocol": 1})),
            _ => std::process::exit(7),
        },
        "connect" => match args
            .get(1)
            .map(|address| std::net::TcpStream::connect(address.as_str()))
        {
            Some(Ok(_)) => reply(&json!({"protocol": 1})),
            _ => std::process::exit(8),
        },
        other => unknown(other),
    }
}

/// What a hook writes besides its reply: too much stdout, stderr, a file in
/// its data folder, and a dump of what it was given, `input` its stdin.
fn output_behaviour(behaviour: &str, input: &str) {
    match behaviour {
        // More than the runner reads: one endless line.
        "big" => {
            let chunk = vec![b'a'; 64 * 1024];
            let mut out = std::io::stdout().lock();
            for _ in 0..40 {
                if out.write_all(&chunk).is_err() {
                    break;
                }
            }
        }
        "stderr" => {
            eprintln!("this is a log line, never a reply");
            reply(&json!({"protocol": 1}));
        }
        // Stderr that looks like a valid reply must not be read as one.
        "stderr_reply" => {
            eprintln!(
                "{}",
                json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1}})
            );
        }
        "write_data" => {
            let wrote =
                data_file("written.txt").and_then(|path| std::fs::write(path, "hello").ok());
            if wrote.is_some() {
                reply(&json!({"protocol": 1}));
            }
        }
        // Writes argv, environment and stdin to PLUGIN_DATA/dump.json.
        "dump" => {
            let env: serde_json::Map<String, Value> = std::env::vars()
                .map(|(key, value)| (key, Value::String(value)))
                .collect();
            let dump = json!({
                "argv": std::env::args().collect::<Vec<_>>(),
                "env": env,
                "stdin": input,
                "cwd": std::env::current_dir().ok().map(|dir| dir.display().to_string()),
            });
            if let Some(path) = data_file("dump.json") {
                let _ = std::fs::write(path, dump.to_string());
            }
            reply(&json!({"protocol": 1}));
        }
        other => unknown(other),
    }
}

/// A hook that takes its time: one that outlasts its timeout, reads its
/// request late into `input`, leaves a grandchild behind, or is slow.
fn timing_behaviour(behaviour: &str, args: &[String], input: &mut String, request: &Value) {
    match behaviour {
        // Writes its pid to PLUGIN_DATA/<name>.pid (the second argument,
        // `hook` by default) and then outlasts any timeout.
        "sleep" => {
            let name = args.get(1).map_or("hook", String::as_str);
            if let Some(path) = data_file(&format!("{name}.pid")) {
                let _ = std::fs::write(path, std::process::id().to_string());
            }
            std::thread::sleep(Duration::from_secs(120));
        }
        // As `sleep`, never reading its request.
        "sleep_unread" => {
            let name = args.get(1).map_or("hook", String::as_str);
            if let Some(path) = data_file(&format!("{name}.pid")) {
                let _ = std::fs::write(path, std::process::id().to_string());
            }
            std::thread::sleep(Duration::from_secs(120));
        }
        // Writes 256 KiB of blank lines before it reads its request, then
        // answers: a runner that writes all of a large request before it
        // reads anything waits on this one forever.
        "write_then_read" => {
            emit(&"\n".repeat(256 * 1024));
            let _ = std::io::stdin().lock().read_line(input);
            reply(&json!({"protocol": 1, "read": input.len()}));
        }
        // Starts a `sleep` grandchild that shares its stdout, waits until the
        // grandchild wrote `grandchild.pid`, answers, and exits: the pipe
        // stays open after it is gone.
        "orphan" => {
            let started = std::env::current_exe().ok().and_then(|exe| {
                std::process::Command::new(exe)
                    .args(["sleep", "grandchild"])
                    .stdin(std::process::Stdio::null())
                    .spawn()
                    .ok()
            });
            let Some(pid_file) = data_file("grandchild.pid") else {
                std::process::exit(65);
            };
            if started.is_none() {
                std::process::exit(65);
            }
            for _ in 0..500 {
                if pid_file.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            reply(&json!({"protocol": 1}));
        }
        // Takes the number of milliseconds in the second argument, then
        // answers neutrally: a hook slow enough to be seen, and fast enough
        // to finish.
        "slow" => {
            let millis = args
                .get(1)
                .and_then(|text| text.parse::<u64>().ok())
                .unwrap_or(0);
            std::thread::sleep(Duration::from_millis(millis));
            reply(&neutral(request));
        }
        other => unknown(other),
    }
}

/// A gate as a plugin writes one: it refuses a call, or rewrites its
/// arguments, by the call `params` names.
fn gate_behaviour(behaviour: &str, args: &[String], params: &Value, request: &Value) {
    match behaviour {
        // Refuses every call to the tool named by the second argument.
        "deny_tool" => {
            let tool = args.get(1).map_or("bash", String::as_str);
            if params.get("name").and_then(Value::as_str) == Some(tool) {
                reply(&json!({
                    "protocol": 1, "action": "deny",
                    "reason": format!("{tool} is refused by the test plugin")
                }));
            } else {
                reply(&neutral(request));
            }
        }
        // Refuses every call with a reason a plugin must not be able to put
        // in the conversation as it is: a newline, an escape sequence and
        // two thousand characters.
        "deny_noisy" => reply(&json!({
            "protocol": 1, "action": "deny",
            "reason": format!("line one\nline two\u{1b}[31m{}", "x".repeat(2000))
        })),
        // Refuses every call to a tool that is not read-only.
        "deny_writable" => {
            if params.get("read_only").and_then(Value::as_bool) == Some(false) {
                reply(&json!({
                    "protocol": 1, "action": "deny",
                    "reason": "writable tools are refused by the test plugin"
                }));
            } else {
                reply(&neutral(request));
            }
        }
        // Sets `path` of a `write` call to the second argument.
        "rewrite_path" => {
            let new_path = args.get(1).map_or("moved.txt", String::as_str);
            let rewritten = (params.get("name").and_then(Value::as_str) == Some("write"))
                .then(|| params.get("args").cloned())
                .flatten()
                .and_then(|mut call| {
                    call.as_object_mut()?
                        .insert("path".to_owned(), json!(new_path));
                    Some(call)
                });
            match rewritten {
                Some(call) => reply(&json!({
                    "protocol": 1, "action": "proceed", "updated_args": call
                })),
                None => reply(&neutral(request)),
            }
        }
        // Appends `x` to the `path` of a `write` call each time it is asked,
        // so a second pass over its own rewrite changes the call again.
        "grow_path" => {
            let grown = params
                .get("args")
                .cloned()
                .and_then(|mut call| {
                    let path = call.get("path")?.as_str()?.to_owned();
                    call.as_object_mut()?
                        .insert("path".to_owned(), json!(format!("{path}x")));
                    Some(call)
                })
                .filter(|_| params.get("name").and_then(Value::as_str) == Some("write"));
            match grown {
                Some(call) => reply(&json!({
                    "protocol": 1, "action": "proceed", "updated_args": call
                })),
                None => reply(&neutral(request)),
            }
        }
        other => unknown(other),
    }
}

/// A hook that edits what it is told: the request, a tool's result, the
/// answer, or the turn.
fn edit_behaviour(behaviour: &str, args: &[String], params: &Value) {
    match behaviour {
        // `before_request`: appends the second argument to the system prompt.
        "system_context" => reply(&json!({
            "protocol": 1,
            "append_system_context": args.get(1).map_or("", String::as_str)
        })),
        // `before_request`: takes the tool named by the second argument off.
        "drop_tool" => reply(&json!({
            "protocol": 1,
            "drop_tools": [args.get(1).map_or("bash", String::as_str)]
        })),
        // `after_tool`: appends the second argument to the result it was told.
        "append_result" => {
            let mut result = params
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            result.push_str(args.get(1).map_or("", String::as_str));
            reply(&json!({"protocol": 1, "result": result}));
        }
        // `after_finish`: appends the second argument to the answer it was told.
        "append_answer" => {
            let mut answer = params
                .get("answer")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            answer.push_str(args.get(1).map_or("", String::as_str));
            reply(&json!({"protocol": 1, "answer": answer}));
        }
        // `before_finish`: always asks for another pass, with the feedback
        // in the second argument.
        "retry" => reply(&json!({
            "protocol": 1, "action": "retry",
            "feedback": args.get(1).map_or("try again", String::as_str)
        })),
        // `before_turn`: ends the turn with the second argument.
        "abort" => reply(&json!({
            "protocol": 1, "action": "abort",
            "reason": args.get(1).map_or("aborted", String::as_str)
        })),
        other => unknown(other),
    }
}

/// A hook that keeps what it was asked, or answers a plugin check.
fn recording_behaviour(behaviour: &str, args: &[String], request: &Value) {
    match behaviour {
        // Waits the milliseconds of the third argument, then does what
        // `record` does.
        "pause_record" => {
            let pause = args.get(2).and_then(|ms| ms.parse().ok()).unwrap_or(200);
            std::thread::sleep(Duration::from_millis(pause));
            let name = args.get(1).map_or("record", String::as_str);
            record(name, request);
            reply(&neutral(request));
        }
        // A command a plugin check can probe: `plugin/describe` names the
        // hook points that follow the behaviour in the arguments, and every
        // hook answers its neutral reply. `probe_id2` answers each hook, but
        // not `plugin/describe`, with the wrong `id`.
        "probe_ok" | "probe_id2" => {
            if request.get("method").and_then(Value::as_str) == Some("plugin/describe") {
                reply(&json!({"protocol": 1, "hooks": args.get(1..).unwrap_or_default()}));
            } else if behaviour == "probe_id2" {
                emit(&format!(
                    "{}\n",
                    json!({"jsonrpc": "2.0", "id": 2, "result": neutral(request)})
                ));
            } else {
                reply(&neutral(request));
            }
        }
        // Appends the request to PLUGIN_DATA/<second argument>.jsonl, one
        // line each, and answers as every hook's neutral reply.
        "record" => {
            record(args.get(1).map_or("record", String::as_str), request);
            reply(&neutral(request));
        }
        other => unknown(other),
    }
}

/// Say `behaviour` is none this program knows, and exit 64.
fn unknown(behaviour: &str) -> ! {
    eprintln!("test_hook: unknown behaviour {behaviour:?}");
    std::process::exit(64);
}

fn data_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("PLUGIN_DATA").map(|dir| PathBuf::from(dir).join(name))
}

fn emit(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

fn reply(result: &Value) {
    emit(&format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "result": result})
    ));
}

/// The reply that changes nothing, for the hook `request` names.
fn neutral(request: &Value) -> Value {
    match request.get("method").and_then(Value::as_str) {
        Some("hook/before_tool" | "hook/before_tool_egress") => {
            json!({"protocol": 1, "action": "proceed"})
        }
        Some("hook/before_turn") => json!({"protocol": 1, "action": "ok"}),
        Some("hook/before_finish") => json!({"protocol": 1, "action": "accept"}),
        _ => json!({"protocol": 1}),
    }
}

/// Append `request` to `PLUGIN_DATA/<name>.jsonl`, one line.
fn record(name: &str, request: &Value) {
    if let Some(path) = data_file(&format!("{name}.jsonl")) {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{request}");
        }
    }
}
