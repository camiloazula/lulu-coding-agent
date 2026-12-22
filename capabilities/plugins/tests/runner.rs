//! The hook runner against the real `test_hook` program: every failure mode
//! maps to its `Reason`, none yields a reply, and a timed-out child is gone.
//! Whether a process is gone is asked by its pid, on Unix only.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use capabilities_core::plugin_wire::{AckReply, HookPoint};
use capability_plugins::hooks::{HookMode, HookSpec};
use capability_plugins::runner::MAX_ASYNC;
use capability_plugins::{
    describe, run_hook, AsyncProcesses, AsyncStart, HookOutcome, ProtocolError, Reason, RunContext,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const HOOK: &str = env!("CARGO_BIN_EXE_test_hook");

struct Fx {
    _tmp: TempDir,
    ctx: RunContext,
}

impl Fx {
    fn new() -> Self {
        let tmp = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let dir = tmp.path().join("plugins").join("probe");
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        let ctx = RunContext {
            plugin: "probe".to_owned(),
            dir,
            // Not made: the runner makes it before the first spawn.
            data_dir: tmp.path().join("plugins").join("data").join("probe"),
            session: "s-1".to_owned(),
            secret_env: Vec::new(),
            sandbox: None,
        };
        Self { _tmp: tmp, ctx }
    }

    fn data(&self, name: &str) -> PathBuf {
        self.ctx.data_dir.join(name)
    }

    fn hook_in_plugin(&self) {
        // A link, not a copy, as in turns.rs: a file this process wrote can be
        // open for writing in a child forked and not yet exec'd, and running it
        // then fails with "Text file busy".
        let hook = format!("hook{}", std::env::consts::EXE_SUFFIX);
        std::fs::hard_link(HOOK, self.ctx.dir.join("dev.lulu").join(hook)).unwrap();
    }
}

fn spec(command: &[&str], timeout: Duration) -> HookSpec {
    HookSpec {
        command: command.iter().map(|part| (*part).to_owned()).collect(),
        timeout,
        timeout_given: true,
        matcher: None,
        is_async: false,
        status_message: None,
        mode: HookMode::Command,
        command_outside_root: false,
    }
}

/// A link to the folder `target` at `link`: a symlink on Unix, a junction on
/// Windows, which needs no privilege there.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        // `mklink` reads a `/` as the start of a switch.
        let spelled = |path: &Path| path.components().collect::<PathBuf>();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([spelled(link), spelled(target)])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

fn behaviour(name: &str) -> HookSpec {
    spec(&[HOOK, name], Duration::from_secs(10))
}

async fn run(fixture: &Fx, hook: &HookSpec) -> HookOutcome<Value> {
    run_hook(
        &fixture.ctx,
        HookPoint::BeforeFinish,
        hook,
        json!({"protocol": 1, "draft": "Done."}),
    )
    .await
}

fn failed(outcome: HookOutcome<Value>) -> Reason {
    match outcome {
        HookOutcome::Failed(reason) => reason,
        HookOutcome::Reply(reply) => panic!("a failure must never be a reply, got {reply}"),
    }
}

#[cfg(unix)]
fn gone(pid: u32) -> bool {
    use nix::errno::Errno;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    kill(Pid::from_raw(i32::try_from(pid).unwrap()), None) == Err(Errno::ESRCH)
}

#[cfg(unix)]
fn pid_of(path: &Path) -> u32 {
    std::fs::read_to_string(path)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// Wait for the pid file at `path` and its text: a file is there before what
/// is written to it, so a read that saw it appear could find it empty.
async fn wait_for(path: &Path) {
    let start = Instant::now();
    while std::fs::read_to_string(path).map_or(true, |text| text.trim().parse::<u32>().is_err()) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{} never appeared",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_valid_reply_is_the_reply() {
    let fixture = Fx::new();
    let reply = run(&fixture, &behaviour("ack")).await.reply().unwrap();
    assert_eq!(reply, json!({"protocol": 1}));
    let typed: HookOutcome<AckReply> = run_hook(
        &fixture.ctx,
        HookPoint::AfterTurn,
        &behaviour("ack"),
        json!({"protocol": 1}),
    )
    .await;
    assert_eq!(typed, HookOutcome::Reply(AckReply::default()));
}

#[tokio::test]
async fn the_input_comes_back_on_stdin() {
    let fixture = Fx::new();
    let reply = run(&fixture, &behaviour("echo")).await.reply().unwrap();
    assert_eq!(reply["draft"], "Done.");
}

#[tokio::test]
async fn every_failure_mode_has_its_reason_and_none_is_a_reply() {
    let fixture = Fx::new();
    let cases = [
        ("exit3", Reason::Exit(3)),
        ("nothing", Reason::NoReply),
        ("never_read", Reason::NoReply),
        ("two_lines", Reason::ExtraOutput),
        ("big", Reason::ExtraOutput),
        ("id2", Reason::Protocol(ProtocolError::IdMismatch)),
        ("not_jsonrpc", Reason::Protocol(ProtocolError::NotJsonRpc)),
        (
            "result_and_error",
            Reason::Protocol(ProtocolError::ResultAndError),
        ),
        ("neither", Reason::Protocol(ProtocolError::ResultAndError)),
        ("protocol2", Reason::Protocol(ProtocolError::Version(2))),
        ("no_protocol", Reason::Protocol(ProtocolError::Version(0))),
        (
            "rpc_error",
            Reason::RpcError {
                code: -32603,
                message: "the gate crashed".to_owned(),
            },
        ),
        ("stderr_reply", Reason::NoReply),
    ];
    for (name, reason) in cases {
        assert_eq!(
            failed(run(&fixture, &behaviour(name)).await),
            reason,
            "{name}"
        );
    }
    for name in ["garbage"] {
        let reason = failed(run(&fixture, &behaviour(name)).await);
        assert!(matches!(reason, Reason::BadJson(_)), "{name}: {reason:?}");
    }
    // Replies refuse unknown fields: the typed parse is the last step.
    let typed: HookOutcome<AckReply> = run_hook(
        &fixture.ctx,
        HookPoint::AfterTurn,
        &behaviour("unknown_field"),
        json!({"protocol": 1}),
    )
    .await;
    assert!(matches!(typed.failure(), Some(Reason::BadJson(_))));
    // The reply type is the last step: a good line that is not the type.
    let typed: HookOutcome<capabilities_core::plugin_wire::BeforeTurnReply> = run_hook(
        &fixture.ctx,
        HookPoint::BeforeTurn,
        &behaviour("ack"),
        json!({"protocol": 1}),
    )
    .await;
    assert!(matches!(typed.failure(), Some(Reason::BadJson(_))));
    // An unknown behaviour exits 64, a program that is simply broken.
    assert_eq!(
        failed(run(&fixture, &behaviour("no_such")).await),
        Reason::Exit(64)
    );
}

#[tokio::test]
async fn a_program_that_cannot_start_is_spawn() {
    let fixture = Fx::new();
    let missing = spec(&["no-such-program-lulu-test"], Duration::from_secs(5));
    assert_eq!(failed(run(&fixture, &missing).await), Reason::Spawn);
    let missing_relative = spec(&["./dev.lulu/absent"], Duration::from_secs(5));
    assert_eq!(
        failed(run(&fixture, &missing_relative).await),
        Reason::Spawn
    );
}

#[tokio::test]
async fn a_relative_command_runs_from_the_plugin_folder() {
    let fixture = Fx::new();
    fixture.hook_in_plugin();
    let hook = spec(&["./dev.lulu/hook", "dump"], Duration::from_secs(10));
    run(&fixture, &hook).await.reply().unwrap();
    let dump: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture.data("dump.json")).unwrap()).unwrap();
    let cwd = dunce::canonicalize(PathBuf::from(dump["cwd"].as_str().unwrap())).unwrap();
    assert_eq!(cwd, dunce::canonicalize(&fixture.ctx.dir).unwrap());
}

#[tokio::test]
async fn a_command_that_leaves_the_plugin_is_spawn() {
    let fixture = Fx::new();
    // The loader marks `./../x`; the runner refuses it on every run.
    let mut outside = spec(&["./../hook", "ack"], Duration::from_secs(5));
    outside.command_outside_root = true;
    assert_eq!(failed(run(&fixture, &outside).await), Reason::Spawn);
    // A `..` the loader did not see through a link: a link out of the folder,
    // to the folder that holds the hook program.
    let out = fixture.ctx.dir.join("dev.lulu").join("out");
    link_folder(Path::new(HOOK).parent().unwrap(), &out);
    let linked = spec(&["./dev.lulu/out/test_hook", "ack"], Duration::from_secs(5));
    assert_eq!(failed(run(&fixture, &linked).await), Reason::Spawn);
}

#[tokio::test]
async fn the_environment_has_the_plugin_variables_and_no_keys() {
    let fixture = Fx::new();
    // Safe in edition 2021; unique names, so no other test reads them.
    std::env::set_var("LULU_RUNNER_PROBE", "leak");
    std::env::set_var("OPENAI_API_KEY", "sk-leak");
    std::env::set_var("RUNNER_PROBE_STORE_KEY", "leak");
    let mut ctx = fixture.ctx.clone();
    ctx.secret_env = vec!["RUNNER_PROBE_STORE_KEY".to_owned()];
    let hook = spec(
        &[HOOK, "dump", "${PLUGIN_DATA}/arg", "x/${PLUGIN_ROOT}"],
        Duration::from_secs(10),
    );
    let input = json!({"protocol": 1, "draft": "SECRET-DRAFT-TEXT"});
    run_hook::<Value>(&ctx, HookPoint::BeforeFinish, &hook, input)
        .await
        .reply()
        .unwrap();

    let dump: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture.data("dump.json")).unwrap()).unwrap();
    let env = dump["env"].as_object().unwrap();
    for gone in [
        "LULU_RUNNER_PROBE",
        "OPENAI_API_KEY",
        "RUNNER_PROBE_STORE_KEY",
    ] {
        assert!(!env.contains_key(gone), "{gone} reached the hook");
    }
    // Windows spells it `Path`.
    assert!(
        env.keys().any(|name| name.eq_ignore_ascii_case("PATH")),
        "the rest of the environment stays"
    );
    assert_eq!(env["LULU_PLUGIN"], "probe");
    assert_eq!(env["LULU_SESSION"], "s-1");
    assert_eq!(env["LULU_HOOK"], "before_finish");
    assert_eq!(env["PLUGIN_ROOT"], fixture.ctx.dir.to_str().unwrap());
    assert_eq!(env["PLUGIN_DATA"], fixture.ctx.data_dir.to_str().unwrap());

    // The placeholders expand in the arguments after `command[0]`.
    let argv: Vec<&str> = dump["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    assert_eq!(argv[2], format!("{}/arg", fixture.ctx.data_dir.display()));
    assert_eq!(argv[3], format!("x/{}", fixture.ctx.dir.display()));

    // The input is on stdin, and nowhere in argv or the environment.
    assert!(dump["stdin"]
        .as_str()
        .unwrap()
        .contains("SECRET-DRAFT-TEXT"));
    assert!(dump["stdin"]
        .as_str()
        .unwrap()
        .contains("\"method\":\"hook/before_finish\""));
    assert!(!dump["argv"].to_string().contains("SECRET-DRAFT-TEXT"));
    assert!(!dump["env"].to_string().contains("SECRET-DRAFT-TEXT"));
}

#[tokio::test]
async fn the_data_folder_exists_and_is_writable_before_the_first_spawn() {
    let fixture = Fx::new();
    assert!(!fixture.ctx.data_dir.exists());
    run(&fixture, &behaviour("write_data"))
        .await
        .reply()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(fixture.data("written.txt")).unwrap(),
        "hello"
    );
    // Even a program that cannot start leaves the folder made.
    let fresh = Fx::new();
    let missing = spec(&["no-such-program-lulu-test"], Duration::from_secs(5));
    assert_eq!(failed(run(&fresh, &missing).await), Reason::Spawn);
    assert!(fresh.ctx.data_dir.is_dir());
}

#[tokio::test]
async fn stderr_never_reaches_the_reply() {
    let fixture = Fx::new();
    // Stderr is drained to the debug log; stdout alone is parsed.
    let reply = run(&fixture, &behaviour("stderr")).await.reply().unwrap();
    assert_eq!(reply, json!({"protocol": 1}));
}

#[tokio::test]
async fn a_timeout_returns_timeout_and_the_child_is_gone() {
    let fixture = Fx::new();
    let hook = spec(&[HOOK, "sleep"], Duration::from_millis(1500));
    let outcome = run(&fixture, &hook).await;
    assert_eq!(failed(outcome), Reason::Timeout);
    #[cfg(unix)]
    {
        let pid = pid_of(&fixture.data("hook.pid"));
        assert!(gone(pid), "the child {pid} outlived its timeout");
    }
}

#[tokio::test]
async fn a_fifty_millisecond_timeout_is_cut_short() {
    let fixture = Fx::new();
    let hook = spec(&[HOOK, "sleep"], Duration::from_millis(50));
    let start = Instant::now();
    assert_eq!(failed(run(&fixture, &hook).await), Reason::Timeout);
    assert!(start.elapsed() < Duration::from_secs(5));
    // Killed this early it may not have written its pid; a child still
    // alive would within this pause, and one that did must be gone.
    tokio::time::sleep(Duration::from_millis(500)).await;
    #[cfg(unix)]
    if fixture.data("hook.pid").exists() {
        let pid_file = fixture.data("hook.pid");
        let pid = pid_of(&pid_file);
        assert!(gone(pid), "the child {pid} outlived its 50 ms timeout");
    }
}

/// Polls until `pid` is gone: a killed grandchild is reaped by the system,
/// not by the runner, a moment later.
#[cfg(unix)]
async fn assert_goes(pid: u32, what: &str) {
    let start = Instant::now();
    while !gone(pid) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{what} {pid} outlived the run"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_grandchild_that_holds_stdout_open_is_cut_off_and_killed() {
    let fixture = Fx::new();
    // The program answers and exits; the grandchild it started keeps the
    // output open, so the reply never ends and the timeout fires.
    let hook = spec(&[HOOK, "orphan"], Duration::from_millis(1500));
    assert_eq!(failed(run(&fixture, &hook).await), Reason::Timeout);
    #[cfg(unix)]
    assert_goes(pid_of(&fixture.data("grandchild.pid")), "the grandchild").await;
}

/// A request larger than any pipe buffer.
fn large_input() -> Value {
    json!({"protocol": 1, "draft": "x".repeat(2 * 1024 * 1024)})
}

#[tokio::test]
async fn a_large_request_is_written_while_the_reply_is_read() {
    let fixture = Fx::new();
    // It writes before it reads: written first and read after, the two
    // pipes fill and each side waits on the other until the timeout.
    let hook = spec(&[HOOK, "write_then_read"], Duration::from_secs(10));
    let start = Instant::now();
    let reply = run_hook::<Value>(&fixture.ctx, HookPoint::BeforeFinish, &hook, large_input())
        .await
        .reply()
        .unwrap();
    assert!(reply["read"].as_u64().unwrap() > 2 * 1024 * 1024);
    assert!(start.elapsed() < Duration::from_secs(5));
    // The large request comes back whole on stdin.
    let echoed = run_hook::<Value>(
        &fixture.ctx,
        HookPoint::BeforeFinish,
        &behaviour("echo"),
        json!({"protocol": 1, "draft": "y".repeat(512 * 1024)}),
    )
    .await
    .reply()
    .unwrap();
    assert_eq!(echoed["draft"].as_str().unwrap().len(), 512 * 1024);
}

#[tokio::test]
async fn a_large_request_the_program_never_reads_fails_without_a_panic() {
    let fixture = Fx::new();
    // The program exits without reading: the write fails on a closed pipe,
    // and the outcome is what the program did (no line), never a panic.
    let outcome = run_hook::<Value>(
        &fixture.ctx,
        HookPoint::BeforeFinish,
        &behaviour("never_read"),
        large_input(),
    )
    .await;
    assert_eq!(failed(outcome), Reason::NoReply);
    // One that holds its stdin open without reading times out.
    let hook = spec(&[HOOK, "sleep_unread"], Duration::from_millis(1500));
    let outcome =
        run_hook::<Value>(&fixture.ctx, HookPoint::BeforeFinish, &hook, large_input()).await;
    assert_eq!(failed(outcome), Reason::Timeout);
    #[cfg(unix)]
    assert!(gone(pid_of(&fixture.data("hook.pid"))));
}

#[tokio::test]
async fn describe_answers_the_hook_points() {
    let fixture = Fx::new();
    let reply = describe(&fixture.ctx, &behaviour("describe"))
        .await
        .reply()
        .unwrap();
    assert_eq!(
        reply.hooks,
        vec![HookPoint::BeforeTool, HookPoint::AfterTool]
    );
    let wrong = describe(&fixture.ctx, &behaviour("garbage")).await;
    assert!(matches!(wrong.failure(), Some(Reason::BadJson(_))));
}

#[tokio::test]
async fn async_hooks_are_capped_at_eight_and_killed_together() {
    let fixture = Fx::new();
    let set = AsyncProcesses::new();
    let input = json!({"protocol": 1});
    for index in 0..MAX_ASYNC {
        let hook = spec(
            &[HOOK, "sleep", &format!("a{index}")],
            Duration::from_secs(1),
        );
        let started = set.start(&fixture.ctx, HookPoint::AfterTurn, &hook, &input);
        assert_eq!(started, AsyncStart::Started, "process {index}");
    }
    assert_eq!(set.running(), MAX_ASYNC);
    // The ninth is dropped, never queued.
    let ninth = spec(&[HOOK, "sleep", "a8"], Duration::from_secs(1));
    assert_eq!(
        set.start(&fixture.ctx, HookPoint::AfterTurn, &ninth, &input),
        AsyncStart::Dropped
    );
    assert_eq!(set.running(), MAX_ASYNC);

    let pid_files: Vec<PathBuf> = (0..MAX_ASYNC)
        .map(|index| fixture.data(&format!("a{index}.pid")))
        .collect();
    for path in &pid_files {
        wait_for(path).await;
    }
    assert!(
        !fixture.data("a8.pid").exists(),
        "a dropped hook never started"
    );

    set.kill_all().await;
    assert_eq!(set.running(), 0);
    #[cfg(unix)]
    for pid in pid_files.iter().map(|path| pid_of(path)) {
        assert!(gone(pid), "async process {pid} outlived kill_all");
    }
    // A slot is free again.
    let again = spec(&[HOOK, "ack"], Duration::from_secs(1));
    assert_eq!(
        set.start(&fixture.ctx, HookPoint::AfterTurn, &again, &input),
        AsyncStart::Started
    );
    set.kill_all().await;
}

#[tokio::test]
async fn an_async_hook_is_killed_after_its_lifetime() {
    let fixture = Fx::new();
    let set = AsyncProcesses::new();
    let hook = spec(&[HOOK, "sleep", "life"], Duration::from_secs(1));
    let started = set.start_for(
        &fixture.ctx,
        HookPoint::AfterTurn,
        &hook,
        json!({"protocol": 1}),
        Duration::from_millis(1500),
    );
    assert_eq!(started, AsyncStart::Started);
    wait_for(&fixture.data("life.pid")).await;
    let start = Instant::now();
    while set.running() > 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "never killed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    #[cfg(unix)]
    {
        let pid = pid_of(&fixture.data("life.pid"));
        assert!(gone(pid), "the process {pid} outlived its lifetime");
    }
}

#[tokio::test]
async fn an_async_hook_that_never_reads_a_large_request_is_still_killed() {
    let fixture = Fx::new();
    let set = AsyncProcesses::new();
    // Blocked on writing the request, it must still meet its lifetime.
    let hook = spec(&[HOOK, "sleep_unread", "unread"], Duration::from_secs(1));
    let started = set.start_for(
        &fixture.ctx,
        HookPoint::AfterTool,
        &hook,
        large_input(),
        Duration::from_millis(1500),
    );
    assert_eq!(started, AsyncStart::Started);
    wait_for(&fixture.data("unread.pid")).await;
    let start = Instant::now();
    while set.running() > 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "never killed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    #[cfg(unix)]
    {
        let pid = pid_of(&fixture.data("unread.pid"));
        assert!(gone(pid), "the process {pid} outlived its lifetime");
    }

    // And `kill_all` ends one that is blocked the same way.
    let hook = spec(&[HOOK, "sleep_unread", "held"], Duration::from_secs(1));
    assert_eq!(
        set.start(&fixture.ctx, HookPoint::AfterTool, &hook, large_input()),
        AsyncStart::Started
    );
    wait_for(&fixture.data("held.pid")).await;
    tokio::time::timeout(Duration::from_secs(10), set.kill_all())
        .await
        .expect("kill_all waits on a blocked write");
    #[cfg(unix)]
    {
        let pid = pid_of(&fixture.data("held.pid"));
        assert!(gone(pid), "the process {pid} outlived kill_all");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn what_an_async_hook_started_dies_when_it_ends() {
    let fixture = Fx::new();
    let set = AsyncProcesses::new();
    let hook = spec(&[HOOK, "orphan"], Duration::from_secs(1));
    assert_eq!(
        set.start(
            &fixture.ctx,
            HookPoint::AfterTurn,
            &hook,
            json!({"protocol": 1})
        ),
        AsyncStart::Started
    );
    wait_for(&fixture.data("grandchild.pid")).await;
    // The pid file exists before its text: wait for the text too.
    let start = Instant::now();
    while std::fs::read_to_string(fixture.data("grandchild.pid"))
        .unwrap()
        .trim()
        .is_empty()
    {
        assert!(start.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pid = pid_of(&fixture.data("grandchild.pid"));
    let start = Instant::now();
    while set.running() > 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "never ended");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_goes(pid, "the grandchild").await;
}

#[tokio::test]
async fn an_async_hook_that_cannot_start_fails_and_takes_no_slot() {
    let fixture = Fx::new();
    let set = AsyncProcesses::new();
    let missing = spec(&["no-such-program-lulu-test"], Duration::from_secs(1));
    let started = set.start(
        &fixture.ctx,
        HookPoint::AfterTurn,
        &missing,
        json!({"protocol": 1}),
    );
    assert_eq!(started, AsyncStart::Failed(Reason::Spawn));
    assert_eq!(set.running(), 0);
}

/// With the sandbox on and no launcher in this program (a test binary is
/// never one), a hook does not run in its place: it fails safe, and says the
/// sandbox is why. With the sandbox off it runs as it is.
#[tokio::test]
async fn a_hook_the_sandbox_cannot_be_applied_to_does_not_run() {
    let mut fixture = Fx::new();
    let marker = fixture.ctx.data_dir.join("ran");
    let hook = spec(
        &[HOOK, "write", marker.to_str().unwrap()],
        Duration::from_secs(10),
    );
    fixture.ctx.sandbox = Some(capability_io::sandbox::Settings::default());
    if capability_io::sandbox::PLATFORM_HAS_SANDBOX {
        match failed(run(&fixture, &hook).await) {
            Reason::Sandbox(why) => assert!(why.contains("launcher"), "{why}"),
            other => panic!("expected the sandbox's refusal, got {other:?}"),
        }
        assert!(!marker.exists(), "the hook ran without its sandbox");
    }
    fixture.ctx.sandbox = Some(capability_io::sandbox::Settings {
        enabled: false,
        ..capability_io::sandbox::Settings::default()
    });
    assert!(matches!(run(&fixture, &hook).await, HookOutcome::Reply(_)));
    assert!(
        marker.exists(),
        "with the sandbox off the hook runs as it is"
    );
}
