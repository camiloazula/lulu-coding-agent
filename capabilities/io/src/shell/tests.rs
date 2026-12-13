#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, Provided, SessionState, Shell};
use serde_json::Value;

use crate::LocalIo;

struct Session {
    dir: tempfile::TempDir,
    io: LocalIo,
}

impl Session {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .unwrap()
            .without_sandbox();
        Self { dir, io }
    }

    fn ctx(&self, state: SessionState) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.session.id = Arc::from("s1");
        ctx.session.state = state;
        ctx.session.workspace_dirs = Arc::from([self.dir.path().to_path_buf()]);
        ctx
    }

    async fn run(&self, ctx: &CapabilityContext, command: &str) -> String {
        Provided::of(&self.io)
            .take::<dyn Shell>()
            .unwrap()
            .run(ctx, command, 30)
            .await
    }

    /// What the `bash` tool answers for the same command.
    async fn tool(&self, ctx: &CapabilityContext, command: &str) -> String {
        let tools = self.io.tools();
        let tool = tools.iter().find(|t| t.def.name == "bash").unwrap();
        (tool.handler)(ctx.clone(), serde_json::json!({ "command": command }))
            .await
            .unwrap()
    }
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[tokio::test]
async fn runs_a_command_and_answers_as_the_bash_tool_does() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::default());
    let answer = session.run(&ctx, "printf hi").await;
    let value = json(&answer);
    assert_eq!(value["code"], "ok");
    assert_eq!(value["data"]["exit"], 0);
    assert_eq!(value["data"]["output"], "hi");
    assert_eq!(answer, session.tool(&ctx, "printf hi").await);
}

#[tokio::test]
async fn a_non_zero_exit_is_an_error_result_that_keeps_the_output() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::default());
    let answer = session.run(&ctx, "printf nope; exit 3").await;
    let value = json(&answer);
    assert_eq!(value["code"], "error");
    assert_eq!(value["data"]["exit"], 3);
    assert_eq!(value["data"]["output"], "nope");
    assert_eq!(answer, session.tool(&ctx, "printf nope; exit 3").await);
    assert!(capabilities_core::is_error_result(&answer));
}

#[tokio::test]
async fn the_working_directory_persists_per_session_and_is_shared_with_the_tool() {
    let session = Session::new();
    std::fs::create_dir(session.dir.path().join("sub")).unwrap();
    let ctx = session.ctx(SessionState::default());
    session.run(&ctx, "cd sub").await;
    let in_shell = json(&session.run(&ctx, "basename \"$(pwd)\"").await);
    assert_eq!(in_shell["data"]["output"].as_str().unwrap().trim(), "sub");
    // The `bash` tool of the same session sees the directory the shell left.
    let in_tool = json(&session.tool(&ctx, "basename \"$(pwd)\"").await);
    assert_eq!(in_tool["data"]["output"].as_str().unwrap().trim(), "sub");
    // Another session starts at the workspace root.
    let other = session.ctx(SessionState::default());
    let at_root = json(&session.run(&other, "ls").await);
    assert_eq!(at_root["data"]["output"].as_str().unwrap().trim(), "sub");
}

/// The user's own shell is a synchronous kill at the time it asked for, and the
/// output the command had written is kept, not thrown away.
#[tokio::test]
async fn a_command_killed_at_its_limit_keeps_what_it_wrote() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::default());
    let answer = Provided::of(&session.io)
        .take::<dyn Shell>()
        .unwrap()
        .run(&ctx, "echo partial; sleep 30", 1)
        .await;
    let value = json(&answer);
    assert_eq!(value["code"], "error", "{answer}");
    assert_eq!(value["summary"], "killed at the 1s limit");
    assert_eq!(value["data"]["output"].as_str().unwrap().trim(), "partial");
    assert!(value["data"].get("job").is_none(), "it is never a job");
    // The user's shell has no `background` to be told of.
    let error = value["error"].as_str().expect("an error");
    assert!(!error.contains("background"), "{error}");
    assert!(!error.contains("`wait`"), "{error}");
    // Not refused when it is sent again: there is no timeout to raise.
    let again = Provided::of(&session.io)
        .take::<dyn Shell>()
        .unwrap()
        .run(&ctx, "echo partial; sleep 30", 1)
        .await;
    assert!(again.contains("killed at the 1s limit"), "{again}");
}

/// The user's shell never becomes a job: a command that leaves a process
/// behind is not tracked, and one that would run on is killed at its limit.
#[tokio::test]
async fn the_users_shell_is_never_a_job() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::default());
    let started = std::time::Instant::now();
    let answer = Provided::of(&session.io)
        .take::<dyn Shell>()
        .unwrap()
        .run(&ctx, "sleep 30 & echo started", 2)
        .await;
    let value = json(&answer);
    // The background child holds the pipes, so the call waits for its limit.
    assert_eq!(value["code"], "error", "{answer}");
    assert!(started.elapsed() >= std::time::Duration::from_secs(2));
    assert!(value["data"]["output"]
        .as_str()
        .unwrap()
        .contains("started"));
    assert!(capabilities_core::jobs::JobBoard::of(&ctx.session.state)
        .running()
        .is_none());
}
