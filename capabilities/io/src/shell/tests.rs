use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, SessionState};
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
        ctx.session_id = Arc::from("s1");
        ctx.session_state = state;
        ctx.workspace_dirs = Arc::from([self.dir.path().to_path_buf()]);
        ctx
    }

    async fn run(&self, ctx: &CapabilityContext, command: &str) -> String {
        self.io.shell().unwrap().run(ctx, command, 30).await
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

#[tokio::test]
async fn a_command_that_timed_out_is_refused_the_second_time_as_for_the_tool() {
    let session = Session::new();
    let ctx = session.ctx(SessionState::default());
    let first = session.io.shell().unwrap().run(&ctx, "sleep 5", 1).await;
    assert_eq!(json(&first)["code"], "error");
    assert!(first.contains("timeout after 1s"), "{first}");
    let second = session.io.shell().unwrap().run(&ctx, "sleep 5", 1).await;
    assert!(second.contains("refused"), "{second}");
}
