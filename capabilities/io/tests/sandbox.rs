//! What a sandboxed `bash` command can and cannot do, run for real.
//!
//! This binary has no test harness (`harness = false` in Cargo.toml): it is
//! its own sandbox launcher, as lulu's programs are, so `main` calls
//! `capability_io::sandbox::enter()` before anything else, then runs each
//! case in turn. A libtest binary cannot be one: its `main` is not ours.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test binary without libtest: its cases are plain functions, so the \
              lints' exemption for `#[test]` does not reach them"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, SessionState};
use capability_io::sandbox::{self, Support};
use capability_io::LocalIo;
use serde_json::Value;

struct Session {
    dir: tempfile::TempDir,
    io: LocalIo,
    ctx: CapabilityContext,
}

impl Session {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().canonicalize().unwrap();
        let io = LocalIo::with_workspace(vec![source.clone()]).unwrap();
        let mut ctx = CapabilityContext::detached();
        ctx.session_id = Arc::from("sandbox-test");
        ctx.session_state = SessionState::default();
        ctx.workspace_dirs = Arc::from([source]);
        Self { dir, io, ctx }
    }

    fn source(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    async fn run(&self, command: &str) -> Value {
        let answer = self.io.shell().unwrap().run(&self.ctx, command, 120).await;
        serde_json::from_str(&answer).unwrap()
    }
}

fn output(value: &Value) -> &str {
    value["data"]["output"].as_str().unwrap_or_default().trim()
}

/// A file under `$HOME` that is none of the sandbox's: not a cache, not a
/// source. The test never makes it: only the sandboxed command tries to.
fn home_file() -> PathBuf {
    let home = std::env::home_dir().unwrap();
    home.join(format!(".lulu-sandbox-test-{}", std::process::id()))
}

async fn writes_inside_the_source_and_not_in_home() {
    let session = Session::new();
    let ok = session.run("touch inside && echo wrote").await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
    assert!(session.source().join("inside").exists());

    let target = home_file();
    let refused = session.run(&format!("touch '{}'", target.display())).await;
    assert_ne!(refused["data"]["exit"], 0, "{refused}");
    assert!(
        output(&refused).contains("Operation not permitted")
            || output(&refused).contains("Permission denied"),
        "{refused}"
    );
    let wrote = target.exists();
    let _ = std::fs::remove_file(&target);
    assert!(!wrote, "the sandbox let a command write $HOME");
}

async fn the_temp_folder_and_dev_null_are_writable() {
    let session = Session::new();
    let ok = session
        .run("f=$(mktemp) && echo x > \"$f\" && rm \"$f\" && echo hi > /dev/null && echo ok")
        .await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
    assert_eq!(output(&ok), "ok");
}

async fn reads_reach_the_whole_disk() {
    let session = Session::new();
    let ok = session
        .run("ls / > /dev/null && cat /etc/hosts > /dev/null && echo ok")
        .await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
}

async fn the_working_directory_and_cd_carry_over() {
    let session = Session::new();
    std::fs::create_dir(session.source().join("sub")).unwrap();
    session.run("cd sub").await;
    let pwd = session.run("pwd").await;
    assert_eq!(Path::new(output(&pwd)), session.source().join("sub"));
}

async fn the_lulu_folder_of_a_source_stays_read_only() {
    let session = Session::new();
    std::fs::create_dir(session.source().join(".lulu")).unwrap();
    let refused = session.run("echo x > .lulu/config.yaml").await;
    // Seatbelt denies inside a grant; Landlock cannot, and inside another lulu
    // sandbox (lulu testing lulu) only the outer one applies.
    let nested = std::env::var_os(sandbox::INSIDE_VAR).is_some();
    if cfg!(target_os = "macos") && !nested {
        assert_ne!(refused["data"]["exit"], 0, "{refused}");
        assert!(!session.source().join(".lulu/config.yaml").exists());
    }
}

async fn the_child_sees_it_is_sandboxed_and_not_the_plan() {
    let session = Session::new();
    let env = session.run("env").await;
    assert!(!output(&env).contains("LULU_SANDBOX_PLAN"), "{env}");
    assert!(output(&env).contains("LULU_SANDBOXED="), "{env}");
}

async fn a_compiler_builds_inside_the_sandbox() {
    let session = Session::new();
    let source = session.source();
    std::fs::write(source.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    // `cc` is on every macOS with the command line tools and every Linux CI
    // image; where it is missing the case says so and moves on.
    let ok = session
        .run("command -v cc >/dev/null || { echo no-cc; exit 0; }; cc main.c -o main && ./main && echo built")
        .await;
    assert_eq!(ok["data"]["exit"], 0, "{ok}");
    assert!(matches!(output(&ok), "built" | "no-cc"), "{ok}");
}

async fn run(name: &str, case: impl std::future::Future<Output = ()>) {
    print!("sandbox::{name} ... ");
    case.await;
    println!("ok");
}

fn main() {
    sandbox::enter();
    if !sandbox::support().is_available() {
        println!(
            "sandbox unavailable here ({:?}): nothing to run",
            sandbox::support()
        );
        return;
    }
    assert!(matches!(sandbox::support(), Support::Available { .. }));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        run(
            "writes_inside_the_source_and_not_in_home",
            writes_inside_the_source_and_not_in_home(),
        )
        .await;
        run(
            "the_temp_folder_and_dev_null_are_writable",
            the_temp_folder_and_dev_null_are_writable(),
        )
        .await;
        run("reads_reach_the_whole_disk", reads_reach_the_whole_disk()).await;
        run(
            "the_working_directory_and_cd_carry_over",
            the_working_directory_and_cd_carry_over(),
        )
        .await;
        run(
            "the_lulu_folder_of_a_source_stays_read_only",
            the_lulu_folder_of_a_source_stays_read_only(),
        )
        .await;
        run(
            "the_child_sees_it_is_sandboxed_and_not_the_plan",
            the_child_sees_it_is_sandboxed_and_not_the_plan(),
        )
        .await;
        run(
            "a_compiler_builds_inside_the_sandbox",
            a_compiler_builds_inside_the_sandbox(),
        )
        .await;
    });
}
