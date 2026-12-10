use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::json;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

use super::*;

/// The fields of every event logged while it is installed.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

struct Collect<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
}

impl<S: tracing::Subscriber> Layer<S> for Captured {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut fields = BTreeMap::new();
        event.record(&mut Collect(&mut fields));
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(fields);
    }
}

impl Captured {
    fn events(&self) -> Vec<BTreeMap<String, String>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Run the hook on `result` for a call to `name` with `args`, capturing the
/// log. Returns the result as the hook left it and the logged events.
async fn after_tool(
    name: &str,
    args: &Value,
    result: &str,
) -> (String, Vec<BTreeMap<String, String>>) {
    let captured = Captured::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(captured.clone()));
    let mut result = result.to_string();
    SanitizerCapability {}
        .after_tool(&CapabilityContext::detached(), name, args, &mut result)
        .await;
    (result, captured.events())
}

/// A `bash` result shaped like the io capability's envelope.
fn bash_result(output: &str) -> String {
    json!({
        "code": "ok",
        "summary": "exit=0",
        "data": {"exit": 0, "output": output, "truncated": false},
    })
    .to_string()
}

/// Output with every kind of noise: colour codes, a progress bar and a
/// repeated line.
const NOISY: &str =
    "\x1b[32mok\x1b[0m\n 10%\r 60%\r100%\nretrying\nretrying\nretrying\nretrying\ndone";

#[tokio::test]
async fn command_output_is_cleaned_and_the_clean_up_logged_with_counts() {
    let args = json!({"command": "cargo build"});
    let (result, events) = after_tool("bash", &args, &bash_result(NOISY)).await;
    let value: Value = serde_json::from_str(&result).expect("still an envelope");
    assert_eq!(
        value["data"]["output"],
        "ok\n100%\nretrying … (repeated 4 times)\ndone"
    );
    assert_eq!(value["code"], "ok");
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert_eq!(event["message"], "cleaned tool output");
    assert_eq!(event["tool"], "bash");
    assert_eq!(event["colour_codes"], "2");
    assert_eq!(event["progress_lines"], "1");
    assert_eq!(event["repeated_lines"], "3");
}

#[tokio::test]
async fn clean_output_is_untouched_and_nothing_is_logged() {
    let args = json!({"command": "cargo build"});
    let original = bash_result("   Compiling lulu\n    Finished");
    let (result, events) = after_tool("bash", &args, &original).await;
    assert_eq!(result, original);
    assert!(events.is_empty(), "{events:?}");
}

#[tokio::test]
async fn results_that_carry_file_text_pass_through_byte_for_byte() {
    // A file whose text looks like noise: an escape, a carriage return inside
    // a line, and repeated lines. The model copies from these results into an
    // edit's `old_str`, so not one byte may change.
    let file = "a\x1b[0m\nb\rc\n}\n}\n}\n";
    let calls = [
        ("read", json!({"path": "f"})),
        ("write", json!({"path": "f", "content": file})),
        (
            "edit",
            json!({"path": "f", "old_str": file, "new_str": "x"}),
        ),
        ("text_search", json!({"pattern": "}"})),
        ("ast_search", json!({"pattern": "$A"})),
        ("bash", json!({"command": "cat f"})),
        // A line that also writes a file still prints it to the model.
        ("bash", json!({"command": "cat f | tee g"})),
        ("bash", json!({"command": "cd src && grep -n '}' f"})),
        ("bash", json!({"command": "sed -n 1,5p f"})),
        ("bash", json!({"command": "git show HEAD:f"})),
        ("bash", json!({"command": "cd src && nl -ba f"})),
        ("bash", json!({"command": "awk 'NR<9' f | head"})),
        ("bash", json!({"command": "diff a f"})),
        ("bash", json!({"command": "git --no-pager diff"})),
        ("bash", json!({"command": "git -C src blame f"})),
        ("bash", json!({"command": "git log -p -3 f"})),
    ];
    for (name, args) in calls {
        let original = json!({"code": "ok", "data": {"content": file, "output": file}}).to_string();
        let args_before = args.clone();
        let (result, events) = after_tool(name, &args, &original).await;
        assert_eq!(result, original, "{name} {args}");
        assert_eq!(args, args_before, "{name}: arguments changed");
        assert!(events.is_empty(), "{name}: {events:?}");
    }
}

#[tokio::test]
async fn commands_that_run_things_are_cleaned_even_when_they_mention_a_file_printer() {
    // Only the first command decides: git's other subcommands, a pipeline
    // that ends in `sed`, and `cd` into a build are all cleaned.
    for command in [
        "git log --oneline",
        "git status",
        "cargo build 2>&1 | sed 's/x/y/'",
        "cd src && cargo build",
        "git -C src fetch",
    ] {
        let args = json!({"command": command});
        let (result, events) = after_tool("bash", &args, &bash_result(NOISY)).await;
        let value: Value = serde_json::from_str(&result).expect("still an envelope");
        assert_eq!(
            value["data"]["output"], "ok\n100%\nretrying … (repeated 4 times)\ndone",
            "{command}"
        );
        assert_eq!(events.len(), 1, "{command}: {events:?}");
    }
}

#[tokio::test]
async fn other_tools_output_is_cleaned_too() {
    // An MCP server's plain-text result and a web fetch's envelope.
    let (result, _) = after_tool("mcp__server__run", &json!({}), NOISY).await;
    assert_eq!(result, "ok\n100%\nretrying … (repeated 4 times)\ndone");
    let fetched = json!({"code": "ok", "data": {"text": "\x1b[1mTitle\x1b[0m"}}).to_string();
    let (result, _) = after_tool("web_fetch", &json!({"url": "https://x"}), &fetched).await;
    let value: Value = serde_json::from_str(&result).expect("still JSON");
    assert_eq!(value["data"]["text"], "Title");
}

#[test]
fn the_sanitizer_can_be_switched_off() {
    let capability = register();
    assert_eq!(capability.name(), "sanitizer");
    assert_eq!(capability.kind(), CapabilityKind::Open);
    assert!(!capability.locked());
}

/// Run the answer hook on `answer`, capturing the log. Returns the answer as
/// the hook left it and the logged events.
async fn after_finish(answer: &str) -> (String, Vec<BTreeMap<String, String>>) {
    let captured = Captured::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(captured.clone()));
    let mut answer = answer.to_string();
    SanitizerCapability {}
        .after_finish(&CapabilityContext::detached(), &mut answer)
        .await;
    (answer, captured.events())
}

#[tokio::test]
async fn the_final_answer_is_cleaned_and_the_clean_up_logged_with_counts() {
    let code = "```yaml\nkey:  \n\n\n\n  value: 1\n```\n";
    let answer =
        format!("Fi\u{200B}xed.  \n\n\n\n{code}<tool_call>{{}}</tool_call>\x1b[1mDone\x1b[0m\x07");
    let (out, events) = after_finish(&answer).await;
    assert_eq!(out, format!("Fixed.\n\n{code}Done"));
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert_eq!(event["message"], "cleaned the final answer");
    assert_eq!(event["blank_lines"], "2");
    assert_eq!(event["trailing_spaces"], "1");
    assert_eq!(event["control_chars"], "3");
    assert_eq!(event["zero_width"], "1");
    assert_eq!(event["markup"], "1");
}

#[tokio::test]
async fn a_clean_answer_is_untouched_and_nothing_is_logged() {
    let answer = "All tests pass.\n\n```\n\n\n\nkept   \n```\n";
    let (out, events) = after_finish(answer).await;
    assert_eq!(out, answer);
    assert!(events.is_empty(), "{events:?}");
}

/// lulu's own turn markers, which a small model echoes, go from the final
/// answer: a whole block with its attributes, a stray tag, every listed name;
/// but not when written as inline code.
#[tokio::test]
async fn turn_markers_an_answer_echoes_are_removed() {
    let answer = "Done.\n\n<turn_incomplete reason=\"stalled\">\nThe turn stopped.\n</turn_incomplete>\n\nSee `<turn_cancelled>` for how a cancelled turn reads.</unfinished_turn>";
    let (out, events) = after_finish(answer).await;
    assert_eq!(
        out,
        "Done.\n\nSee `<turn_cancelled>` for how a cancelled turn reads."
    );
    assert_eq!(events[0]["markup"], "2", "{events:?}");

    for tag in capabilities_core::TURN_MARKER_TAGS {
        let (out, _) = after_finish(&format!("A <{tag}>x</{tag}> B")).await;
        assert_eq!(out, "A  B", "{tag}");
        let (out, _) = after_finish(&format!("A </{tag}> B")).await;
        assert_eq!(out, "A  B", "{tag}");
    }
}

/// The label on lulu's own notes goes from an answer too, attribute and all:
/// a model that was shown `<lulu_notice kind="…">` may echo it.
#[tokio::test]
async fn the_label_of_a_lulu_note_an_answer_echoes_is_removed() {
    let answer = "Done.\n\n<lulu_notice kind=\"work_done\">\nDone so far: read a.rs\n</lulu_notice>\n\nSee `<lulu_notice kind=\"context\">` for how it reads.</lulu_notice>";
    let (out, events) = after_finish(answer).await;
    assert_eq!(
        out,
        "Done.\n\nSee `<lulu_notice kind=\"context\">` for how it reads."
    );
    assert_eq!(events[0]["markup"], "2", "{events:?}");
}

/// A label written with spaces around the `<` and the `/` goes as well, whole
/// or stray; a plain `a < b` stays.
#[tokio::test]
async fn a_label_written_with_spaces_is_removed_too() {
    let answer = "Done.\n\n< lulu_notice kind=\"work_done\">\nDone so far\n< / lulu_notice >\n\nAnd < /lulu_notice> and </ lulu_notice> and < turn_cancelled> end, with a < b.";
    let (out, events) = after_finish(answer).await;
    assert_eq!(out, "Done.\n\nAnd  and  and  end, with a < b.");
    assert_eq!(events[0]["markup"], "4", "{events:?}");
}

/// Quoting a marker in a fenced code block (as an answer about lulu's own
/// source does) keeps it, and a stray mention never takes the text after it.
#[tokio::test]
async fn a_marker_quoted_in_code_is_kept_and_a_stray_one_takes_nothing_with_it() {
    let answer = "The cancelled marker:\n\n```rust\nconst M: &str = \"<turn_cancelled>\\nstop\\n</turn_cancelled>\";\n```\n\nIt opens with <turn_cancelled and then the answer goes on.";
    let (out, _) = after_finish(answer).await;
    assert!(
        out.contains("```rust\nconst M: &str = \"<turn_cancelled>"),
        "{out}"
    );
    assert!(out.contains("</turn_cancelled>\";\n```"), "{out}");
    assert!(out.contains("and then the answer goes on."), "{out}");
}
