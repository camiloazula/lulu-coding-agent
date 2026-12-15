//! A tool call whose arguments loop is cut (#889): the stream is dropped within
//! a few copies of the loop, not read to the length limit. A call that writes a
//! file, and a shell call with a here-document, may repeat all they like.
//!
//! The streams are scripted events pulled one at a time, counted by the model;
//! the tools are stubs.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// One unit of the loop, as the model writes it inside an argument.
const UNIT: &str = r"(eval|exec|spawn)|";
const COPIES_SCRIPTED: usize = 400;

fn stub(name: &str, calls: &Arc<AtomicUsize>) -> Tool<CapabilityContext> {
    let calls = calls.clone();
    Tool::from_def(
        ToolDef::new(
            name,
            "a stub",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, _args: serde_json::Value| {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    )
    .read_only()
}

struct Run {
    result: AgentResult<String>,
    events: Vec<RunEvent<String>>,
    pulled: usize,
    bash: usize,
    write: usize,
}

async fn run(turns: Vec<Vec<StreamEvent>>) -> Run {
    let model = ScriptedModel::new(turns);
    let pulled = model.pulled.clone();
    let bash = Arc::new(AtomicUsize::new(0));
    let write = Arc::new(AtomicUsize::new(0));
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(stub("bash", &bash))
            .tool(stub("write", &write))
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(4096);
    let result = agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("go").events(tx),
        )
        .await
        .expect("the run ends");
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    Run {
        result,
        events,
        pulled: pulled.load(Ordering::SeqCst),
        bash: bash.load(Ordering::SeqCst),
        write: write.load(Ordering::SeqCst),
    }
}

/// A call to `name` whose arguments are `opening`, then `COPIES_SCRIPTED`
/// pieces of `unit`, then `closing` (and the call's end and the reply's).
fn looping_call(name: &str, opening: &str, unit: &str, closing: &str) -> Vec<StreamEvent> {
    let mut turn = vec![
        StreamEvent::ToolCallStart {
            id: "c1".into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c1".into(),
            fragment: opening.into(),
        },
    ];
    turn.extend(
        (0..COPIES_SCRIPTED).map(|_| StreamEvent::ToolCallArgsDelta {
            id: "c1".into(),
            fragment: unit.into(),
        }),
    );
    turn.push(StreamEvent::ToolCallArgsDelta {
        id: "c1".into(),
        fragment: closing.into(),
    });
    turn.push(StreamEvent::ToolCallEnd { id: "c1".into() });
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    turn
}

fn nudged(run: &Run) -> Vec<String> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::Nudged {
                kind: crate::NudgeKind::CallCut,
                text: Some(text),
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A looping `bash` call is cut within the copies a loop takes: 512 bytes of
/// the unit, found at the next search, not at the 400 copies scripted.
#[tokio::test]
async fn a_looping_call_is_cut_within_a_few_copies() {
    let run = run(vec![
        looping_call(
            "bash",
            r#"{"command":"grep -rn --include=*.rs -E \""#,
            UNIT,
            r#"\" ."}"#,
        ),
        text_turn("That search was too long to write."),
    ])
    .await;

    assert_eq!(
        run.result.end,
        RunEnd::Output("That search was too long to write.".into())
    );
    assert_eq!(run.bash, 0, "the looping call never ran");
    let needed = 512_usize.div_ceil(UNIT.len());
    // The start, the opening, the copies a loop takes, the search's step.
    let most = 2 + needed + 64_usize.div_ceil(UNIT.len()) + 2;
    assert!(
        run.pulled <= most + 1,
        "{} frames pulled of {}; a loop takes {needed} copies",
        run.pulled,
        COPIES_SCRIPTED + 5
    );
    assert!(run.pulled >= 2 + needed, "{}", run.pulled);
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    let said = nudged(&run);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(
        said[0],
        "Lulu stopped your last reply: the arguments of your `bash` call were repeating the \
         same text over and over, and none of that call arrived. Nothing ran. Make that call \
         again if you still need it, and write it out once, without repeating."
    );
    let kept = run
        .events
        .iter()
        .find_map(|event| match event {
            RunEvent::RequestEnd { n: 1, broke, .. } => broke.clone(),
            _ => None,
        })
        .expect("the cut is kept");
    assert_eq!(kept.code.as_deref(), Some("args_loop"));
}

/// The same repetition in a call that writes a file is the file's content.
#[tokio::test]
async fn the_same_repetition_in_a_write_call_is_not_cut() {
    let run = run(vec![
        looping_call("write", r#"{"path":"table.txt","content":""#, UNIT, r#""}"#),
        text_turn("written"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("written".into()));
    assert_eq!(run.write, 1, "the write ran");
    assert!(nudged(&run).is_empty());
    assert_eq!(endings(&run.events)[0], (1, RequestEnding::Answered));
}

/// A shell call that writes a file through a here-document is not cut either.
#[tokio::test]
async fn the_same_repetition_in_a_bash_heredoc_is_not_cut() {
    let run = run(vec![
        looping_call(
            "bash",
            r#"{"command":"cat > table.txt <<'EOF'\n"#,
            "same line of a fixture, said again and again\\n",
            r#"EOF\n"}"#,
        ),
        text_turn("written"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("written".into()));
    assert_eq!(run.bash, 1, "the command ran");
    assert!(nudged(&run).is_empty());
}

/// A call whose arguments are long and varied is no loop.
#[tokio::test]
async fn long_arguments_that_never_repeat_are_not_cut() {
    let mut turn = vec![StreamEvent::ToolCallStart {
        id: "c1".into(),
        name: "bash".into(),
    }];
    turn.push(StreamEvent::ToolCallArgsDelta {
        id: "c1".into(),
        fragment: r#"{"command":"echo "#.into(),
    });
    turn.extend((0..400).map(|n| StreamEvent::ToolCallArgsDelta {
        id: "c1".into(),
        fragment: format!("word{n} "),
    }));
    turn.push(StreamEvent::ToolCallArgsDelta {
        id: "c1".into(),
        fragment: r#""}"#.into(),
    });
    turn.push(StreamEvent::ToolCallEnd { id: "c1".into() });
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    let run = run(vec![turn, text_turn("done")]).await;
    assert_eq!(run.bash, 1);
    assert!(nudged(&run).is_empty());
}
