//! The sanitizer in a real run: what it cleans, what it must never touch, and
//! why `lulu` registers it ahead of `redaction` (pinned in
//! `clients/cli/src/registration.rs`).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use capabilities_core::FinishHooks;
use capability_io::LocalIo;
use capability_permission::{Mode, PermissionCapability};

/// Every tool result body in `messages`, in order.
fn tool_results(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect()
}

/// Every tool call's arguments in `messages`, in order.
fn tool_call_args(messages: &[Message]) -> Vec<serde_json::Value> {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter_map(|part| match part {
            Part::ToolCall { args, .. } => Some(args.clone()),
            _ => None,
        })
        .collect()
}

/// A program whose log colours part of a secret, so the escape codes split
/// it: no redaction rule matches it until the colour codes are stripped.
fn coloured_secret_run() -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "bash",
            "runs a command",
            serde_json::json!({"type":"object","properties":{"command":{"type":"string"}}}),
        ),
        |_ctx: CapabilityContext, _args: serde_json::Value| async move {
            let key = fake_anthropic_key();
            let output = format!(
                "connecting with {}\x1b[33m{}\x1b[0m",
                &key[..17],
                &key[17..]
            );
            Ok::<String, String>(
                serde_json::json!({
                    "code": "ok",
                    "data": {"exit": 0, "output": output}
                })
                .to_string(),
            )
        },
    )
    .read_only()
}

async fn history_after_coloured_secret(capabilities: Vec<Arc<dyn Capability>>) -> Vec<String> {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", r#"{"command":"cargo run"}"#),
        text_turn("It connected."),
    ]);
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(coloured_secret_run())
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    let result = runner
        .run_request(CapabilityContext::detached(), RunRequest::prompt("run it"))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("It connected.".into()));
    tool_results(&result.new_messages)
}

#[tokio::test]
async fn sanitizer_registered_before_redaction_lets_redaction_mask_the_cleaned_secret() {
    let results = history_after_coloured_secret(vec![
        capability_sanitizer::register(),
        capability_redaction::register(),
        capability_grounding::register(),
    ])
    .await;
    assert_eq!(results.len(), 1);
    assert!(
        results[0].contains("connecting with [redacted:api_key]"),
        "{}",
        results[0]
    );
    assert!(
        !results[0].contains("sk-ant-"),
        "raw key in history: {}",
        results[0]
    );
}

/// The counterfactual: registered after redaction, the sanitizer joins the
/// secret back together once redaction has already looked, and the raw key
/// lands in the run's history.
#[tokio::test]
async fn sanitizer_registered_after_redaction_would_reveal_the_secret() {
    let results = history_after_coloured_secret(vec![
        capability_redaction::register(),
        capability_sanitizer::register(),
        capability_grounding::register(),
    ])
    .await;
    assert!(
        results[0].contains(&fake_anthropic_key()),
        "expected the joined raw key when redaction runs first: {}",
        results[0]
    );
}

/// A file whose text looks like noise: a colour code, a carriage return
/// inside a line, and repeated lines.
const NOISY_FILE: &str = "red: \x1b[31mstop\x1b[0m\nx\ry\n}\n}\n}\n";

/// A test run with colour codes, passing and failing tests, a repeated line
/// and a progress bar, standing in for `cargo test` (the comment names the
/// runner, which is how the io capability recognises a test run).
const TEST_RUN: &str = concat!(
    r"printf 'running 4 tests\ntest a ... \033[32mok\033[0m\ntest b ... ok\n",
    r"test c ... FAILED\ntest d ... ok\nwaiting\nwaiting\nwaiting\n 10%%\r100%%\n",
    r"thread c panicked at src/lib.rs:3:5\n",
    r"test result: FAILED. 3 passed; 1 failed\n'; exit 101 # cargo test",
);

#[tokio::test]
async fn real_tools_command_output_is_cleaned_and_file_text_and_arguments_are_not() {
    let dir = tempfile::tempdir().expect("temp workspace");
    std::fs::write(dir.path().join("noisy.txt"), NOISY_FILE).expect("write fixture");
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("sanitizer");
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    set_session_mode(&ctx, Mode::Bypass);

    let edit_args = serde_json::json!({
        "path": "noisy.txt",
        "old_str": "x\ry\n}\n}\n}\n",
        "new_str": "done\n",
    });
    let bash_args = serde_json::json!({ "command": TEST_RUN });
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", r#"{"path":"noisy.txt"}"#),
        call_turn("b1", "bash", &bash_args.to_string()),
        call_turn("e1", "edit", &edit_args.to_string()),
        text_turn("Test c fails; noisy.txt is edited."),
    ]);
    let requests = model.requests.clone();
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys");
    for tool in io.tools() {
        builder = builder.tool(tool);
    }
    let runner = Arc::new(
        builder
            .capabilities(vec![
                Arc::new(io) as Arc<dyn Capability>,
                capability_sanitizer::register(),
                Arc::new(PermissionCapability::default()),
            ])
            .build()
            .expect("test agent has a model"),
    );
    let result = runner
        .run_request(ctx, RunRequest::prompt("run the tests and fix noisy.txt"))
        .await
        .expect("the run ends");
    assert_eq!(
        result.end,
        RunEnd::Output("Test c fails; noisy.txt is edited.".into())
    );
    let results = results_as_sent(&requests.lock().unwrap());
    assert_eq!(results.len(), 3, "{results:#?}");

    // `read` output reaches the model exactly as the file holds it.
    let read: serde_json::Value = serde_json::from_str(&results[0]).expect("read envelope");
    let listing = read.to_string();
    assert!(listing.contains("\\u001b[31mstop\\u001b[0m"), "{listing}");
    assert!(listing.contains("x\\ry"), "{listing}");

    // The test run: passes folded, the failure, panic and summary kept, the
    // colour codes, progress bar and repeated line cleaned.
    let bash: serde_json::Value = serde_json::from_str(&results[1]).expect("bash envelope");
    let output = bash["data"]["output"].as_str().expect("bash output");
    assert_eq!(
        output,
        "running 4 tests\n[… 2 passing tests omitted …]\ntest c ... FAILED\n\
         [… 1 passing test omitted …]\nwaiting … (repeated 3 times)\n100%\n\
         thread c panicked at src/lib.rs:3:5\ntest result: FAILED. 3 passed; 1 failed"
    );

    // The edit's arguments are the model's, byte for byte, and its `old_str`
    // (carriage return and repeated lines included) matched the file.
    let args = tool_call_args(&result.new_messages);
    assert_eq!(args[1], bash_args);
    assert_eq!(args[2], edit_args);
    assert!(results[2].contains("\"ok\""), "{}", results[2]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("noisy.txt")).expect("edited file"),
        "red: \x1b[31mstop\x1b[0m\ndone\n"
    );
}

/// A validator registered after the sanitizer, recording every answer
/// `before_finish` is asked about.
struct SeesAnswer(Arc<HookMutex<Vec<String>>>);

#[async_trait::async_trait]
impl Capability for SeesAnswer {
    fn name(&self) -> &'static str {
        "sees-answer"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl FinishHooks for SeesAnswer {
    async fn before_finish(&self, _ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        self.0.lock().expect("seen lock").push(output.to_string());
        OutputVerdict::Accept
    }
}

/// A code block whose blank lines, trailing spaces and tabs all matter.
const ANSWER_CODE: &str = "```make\nall:   \n\n\n\n\tcc -o app main.c\t\n```\n";

#[tokio::test]
async fn the_final_answer_is_cleaned_after_every_check_and_its_code_block_is_untouched() {
    let raw = format!("Fixed the build.   \n\n\n\n\n{ANSWER_CODE}\u{200B}Run `make`.  \n");
    let seen = Arc::new(HookMutex::new(Vec::new()));
    let model = ScriptedModel::new(vec![text_turn(&raw)]);
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![
                capability_sanitizer::register(),
                Arc::new(SeesAnswer(seen.clone())) as Arc<dyn Capability>,
            ])
            .build()
            .expect("test agent has a model"),
    );
    let result = runner
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("fix the build"),
        )
        .await
        .expect("the run ends");

    let RunEnd::Output(answer) = &result.end else {
        panic!("expected an answer, got {:?}", result.end);
    };
    assert_eq!(
        *answer,
        format!("Fixed the build.\n\n{ANSWER_CODE}Run `make`.\n")
    );
    assert!(answer.contains(ANSWER_CODE), "the code block changed");
    // Registered after the sanitizer, the validator still judged the raw
    // reply, and the run's own messages keep it as the model wrote it.
    assert_eq!(*seen.lock().expect("seen lock"), std::slice::from_ref(&raw));
    let last = result.new_messages.last().expect("the reply");
    assert_eq!(last.text_content(), raw);
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize, schemars::JsonSchema)]
struct Report {
    body: String,
}

#[tokio::test]
async fn a_structured_answer_is_data_and_is_never_cleaned() {
    let body = "a   \n\n\n\n\nb\u{200B}";
    let args = serde_json::json!({ "body": body }).to_string();
    let model = ScriptedModel::new(vec![call_turn("ret-1", "_return_output", &args)]);
    let runner = Arc::new(
        Runner::<CapabilityContext, Report>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![capability_sanitizer::register()])
            .build()
            .expect("test agent has a model"),
    );
    let result = runner
        .run_request(CapabilityContext::detached(), RunRequest::prompt("report"))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output(Report { body: body.into() }));
}

#[tokio::test]
async fn leaked_blocks_that_hold_inline_code_leave_the_final_answer_whole() {
    let raw = "Done.<thinking>I should check `foo` first</thinking>\n<tool_call>{\"name\":\"bash\",\"arguments\":{\"command\":\"ls `pwd`\"}}</tool_call>\nRun `make`.";
    // The reply looks like a tool call, so the loop asks for a real one until
    // its retries are spent and then takes the reply as the answer.
    let turns = (0..=MALFORMED_TOOL_RETRY_LIMIT)
        .map(|_| text_turn(raw))
        .collect();
    let model = ScriptedModel::new(turns);
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![capability_sanitizer::register()])
            .build()
            .expect("test agent has a model"),
    );
    let result = runner
        .run_request(CapabilityContext::detached(), RunRequest::prompt("check"))
        .await
        .expect("the run ends");
    // Both blocks go whole, inline code and all; the answer's own span stays.
    assert_eq!(
        result.end,
        RunEnd::Output("Done.\n\nRun `make`.".to_string())
    );
}
