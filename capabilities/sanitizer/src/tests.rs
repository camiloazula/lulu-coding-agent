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
        "data": {"exit": 0, "output": output, "truncated": false, "key_lines": []},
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
        ("bash", json!({"command": "cd src && grep -n '}' f"})),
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
