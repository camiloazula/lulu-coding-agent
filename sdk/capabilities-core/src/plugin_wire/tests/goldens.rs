//! The golden files under `golden/plugin_wire/`: each is what its type writes, and
//! each fixture parses into its input type.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::plugin_wire::hook_points::to_value;
use crate::plugin_wire::*;
use crate::{check_golden, render_golden};

fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap()
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("golden/plugin_wire")
}

/// Every golden file: its path under `golden/plugin_wire/` and its JSON.
fn golden_files() -> Vec<(String, Value)> {
    let mut files = vec![
        ("envelope.request.json".to_owned(), schema::<HookRequest>()),
        (
            "envelope.response.json".to_owned(),
            schema::<HookResponse>(),
        ),
        ("describe.input.json".to_owned(), schema::<DescribeIn>()),
        ("describe.reply.json".to_owned(), schema::<DescribeReply>()),
        ("ack.reply.json".to_owned(), schema::<AckReply>()),
        (
            "before_turn.input.json".to_owned(),
            schema::<BeforeTurnIn>(),
        ),
        (
            "before_turn.reply.json".to_owned(),
            schema::<BeforeTurnReply>(),
        ),
        (
            "before_request.input.json".to_owned(),
            schema::<BeforeRequestIn>(),
        ),
        (
            "before_request.reply.json".to_owned(),
            schema::<BeforeRequestReply>(),
        ),
        ("before_tool.input.json".to_owned(), schema::<ToolGateIn>()),
        (
            "before_tool.reply.json".to_owned(),
            schema::<ToolGateReply>(),
        ),
        (
            "before_tool_egress.input.json".to_owned(),
            schema::<ToolGateIn>(),
        ),
        (
            "before_tool_egress.reply.json".to_owned(),
            schema::<EgressGateReply>(),
        ),
        ("after_tool.input.json".to_owned(), schema::<AfterToolIn>()),
        (
            "after_tool.reply.json".to_owned(),
            schema::<AfterToolReply>(),
        ),
        (
            "before_finish.input.json".to_owned(),
            schema::<BeforeFinishIn>(),
        ),
        (
            "before_finish.reply.json".to_owned(),
            schema::<BeforeFinishReply>(),
        ),
        (
            "after_finish.input.json".to_owned(),
            schema::<AfterFinishIn>(),
        ),
        (
            "after_finish.reply.json".to_owned(),
            schema::<AfterFinishReply>(),
        ),
        ("after_turn.input.json".to_owned(), schema::<AfterTurnIn>()),
        (
            "session_start.input.json".to_owned(),
            schema::<SessionStartIn>(),
        ),
        (
            "session_end.input.json".to_owned(),
            schema::<SessionEndIn>(),
        ),
    ];
    for point in HookPoint::ALL {
        files.push((
            format!("fixtures/{}.json", point.as_str()),
            point.fixture_params(),
        ));
    }
    files.push((
        "fixtures/plugin_describe.json".to_owned(),
        to_value(&DescribeIn::fixture()),
    ));
    files
}

#[test]
fn golden_files_match_the_types() {
    for (name, value) in golden_files() {
        let path = golden_dir().join(&name);
        if let Some(parent) = path.parent() {
            if std::env::var("UPDATE_GOLDEN").is_ok_and(|value| value == "1") {
                std::fs::create_dir_all(parent).unwrap();
            }
        }
        check_golden(&path, &render_golden(value)).unwrap();
    }
}

#[test]
fn golden_folder_holds_nothing_else() {
    let expected: BTreeSet<String> = golden_files().into_iter().map(|(name, _)| name).collect();
    let mut found = BTreeSet::new();
    for entry in walk(&golden_dir()) {
        let relative = entry.strip_prefix(golden_dir()).unwrap();
        found.insert(relative.to_string_lossy().replace('\\', "/"));
    }
    assert_eq!(
        found, expected,
        "a golden file with no type, or a type with no file"
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn every_fixture_parses_into_its_input_type() {
    fn round_trips<T: DeserializeOwned + Serialize>(params: &Value) -> T {
        let input: T = serde_json::from_value(params.clone()).unwrap();
        assert_eq!(&to_value(&input), params);
        input
    }
    for point in HookPoint::ALL {
        let params = point.fixture_params();
        match point {
            HookPoint::BeforeTurn => _ = round_trips::<BeforeTurnIn>(&params),
            HookPoint::BeforeRequest => _ = round_trips::<BeforeRequestIn>(&params),
            HookPoint::BeforeTool | HookPoint::BeforeToolEgress => {
                let input = round_trips::<ToolGateIn>(&params);
                assert_eq!(input.phase.hook_point(), point);
            }
            HookPoint::AfterTool => _ = round_trips::<AfterToolIn>(&params),
            HookPoint::BeforeFinish => _ = round_trips::<BeforeFinishIn>(&params),
            HookPoint::AfterFinish => _ = round_trips::<AfterFinishIn>(&params),
            HookPoint::AfterTurn => _ = round_trips::<AfterTurnIn>(&params),
            HookPoint::SessionStart => _ = round_trips::<SessionStartIn>(&params),
            HookPoint::SessionEnd => _ = round_trips::<SessionEndIn>(&params),
        }
    }
}
