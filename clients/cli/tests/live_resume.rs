//! The live check for #58: after a stall, one message of any wording gets
//! the configured model reading files again.
//!
//! It replays the #38 incident state, since a stall does not reproduce on
//! demand: a session whose last turn asked the incident question, read one
//! file, said "Let me read the remaining crates:" and ended incomplete. Then
//! it sends one message with `lulu -s <id> -1` and passes when that turn
//! resumed the question (`turn_recovered` in the journal) and the model read
//! or searched at least one file.
//!
//! The question invites changes, and the configured permission mode may let
//! the model make them, so each replay runs in a throwaway copy of the
//! crates the question is about, never in this repository.
//!
//! It needs a model, so it is `#[ignore]`d and runs by hand, like the
//! dogfood gate; its output goes in the pull request:
//!
//! ```text
//! cargo test -p lulu --locked --test live_resume -- --ignored --nocapture
//! ```
//!
//! `MODEL=provider:id` overrides the model in `~/.lulu/config.yaml`. Each
//! replay is saved as a session in the user's store like any one-shot.

#![allow(
    clippy::expect_used,
    reason = "a manual check: a failed step should fail it loudly"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use capabilities_core::history::{self, HistoryEvent, HistoryKind};
use capabilities_core::{SessionMemory, ToolIdentity};

const QUESTION: &str = "what if the acp needs to search the web?";
const STALLED: &str = "Let me read the remaining crates:";
/// The messages that resume the stalled turn, one replay each.
const WORDINGS: [&str; 3] = ["continue", "?", "go on"];
/// What each replay's workspace holds, copied from this repository.
const COPIED: [&str; 6] = [
    "Cargo.toml",
    "clients/acp",
    "capabilities/web-search-core",
    "capabilities/web-search-ddg",
    "capabilities/web-search-exa",
    "capabilities/web-search-tavily",
];

/// Copy `from` (a file or a directory, without build output) to `to`.
fn copy_tree(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::create_dir_all(to.parent().expect("a parent")).expect("create the parent");
        std::fs::copy(from, to).expect("copy a file");
        return;
    }
    std::fs::create_dir_all(to).expect("create a directory");
    for entry in std::fs::read_dir(from).expect("read a directory") {
        let entry = entry.expect("a directory entry");
        if entry.file_name() == "target" {
            continue;
        }
        copy_tree(&entry.path(), &to.join(entry.file_name()));
    }
}

/// A throwaway workspace holding [`COPIED`].
fn replay_workspace(repository: &Path) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("a temporary workspace");
    for path in COPIED {
        copy_tree(&repository.join(path), &workspace.path().join(path));
    }
    workspace
}

/// Save a session whose last turn is the #38 stall, and return its id.
async fn stalled_session(memory: &Arc<dyn SessionMemory>, root: &Path) -> String {
    let id = memory
        .reserve_session_id(root)
        .await
        .expect("memory reserves an id");
    let run = format!("replay-{id}");
    let run_id: Arc<str> = Arc::from(run.as_str());
    let conversation: Arc<str> = Arc::from(id.as_str());
    let transcript = [
        agent::Message::user(QUESTION).stamped(Some(&run_id), Some(&conversation)),
        agent::Message::assistant_text(format!(
            "<turn_incomplete reason=\"stalled\">\nThe previous assistant turn stopped before \
             finishing: it said \"{STALLED}\" but made no tool call. No final answer was \
             given; the user's request above is still open, and any tool calls from that turn \
             did run.\n</turn_incomplete>"
        ))
        .stamped(Some(&run_id), Some(&conversation)),
    ];
    memory
        .save_transcript(&id, &transcript, "replay", &root.to_string_lossy())
        .await
        .expect("the replay session saves");

    let layout = memory.layout(&id).expect("a valid session id");
    let mut asked = HistoryEvent::new(&id, &run, 0, HistoryKind::UserRequest);
    asked.summary = Some(QUESTION.to_string());
    let read = history::tool_event_from_result(
        &id,
        &run,
        1,
        "read",
        &serde_json::json!({ "path": "clients/acp/Cargo.toml" }),
        r#"{"summary":"FILE clients/acp/Cargo.toml","data":{"path":"clients/acp/Cargo.toml"}}"#,
    );
    let mut nudged = HistoryEvent::new(&id, &run, 2, HistoryKind::StallNudged);
    nudged.summary = Some(format!("ends_with_colon: {STALLED}"));
    let mut stopped = HistoryEvent::new(&id, &run, 3, HistoryKind::TurnIncomplete);
    stopped.summary = Some(format!("stalled: {STALLED}"));
    for event in [asked, read, nudged, stopped] {
        history::append_event_nofollow(root, &layout, &event).expect("the journal takes it");
    }
    id
}

/// The files the model read or searched after the replayed stall, and
/// whether its turn resumed the question.
fn resumed_reads(memory: &Arc<dyn SessionMemory>, root: &Path, id: &str) -> (bool, Vec<String>) {
    let layout = memory.layout(id).expect("a valid session id");
    let events = history::read_events_nofollow(root, &layout).expect("the journal reads");
    let replayed = format!("replay-{id}");
    let resumed = events
        .iter()
        .any(|event| event.kind == HistoryKind::TurnRecovered);
    let reads = events
        .iter()
        .filter(|event| event.run_id != replayed && event.kind == HistoryKind::ToolCompleted)
        .filter(|event| {
            event
                .tool
                .as_deref()
                .and_then(ToolIdentity::parse)
                .is_some_and(ToolIdentity::is_inspection)
        })
        .map(|event| {
            format!(
                "{} {}",
                event.tool.as_deref().unwrap_or("tool"),
                event
                    .path
                    .as_deref()
                    .or(event.target.as_deref())
                    .unwrap_or("")
            )
        })
        .collect();
    (resumed, reads)
}

#[tokio::test]
#[ignore = "needs a model; run by hand (see the module docs)"]
async fn one_message_after_a_stall_gets_the_model_reading_files() {
    let model = std::env::var("MODEL")
        .ok()
        .filter(|model| !model.is_empty());
    let repository: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect();
    let memory = capability_memory::MemoryCapability::default().handle();

    let mut passed = 0;
    for words in WORDINGS {
        let workspace = replay_workspace(&repository);
        let root = workspace
            .path()
            .canonicalize()
            .expect("the replay workspace");
        let id = stalled_session(&memory, &root).await;
        println!("── {id}: after the stall, the user says {words:?}");
        let mut lulu = Command::new(env!("CARGO_BIN_EXE_lulu"));
        if let Some(model) = &model {
            lulu.args(["-m", model]);
        }
        let output = lulu
            .args(["-s", &id, "-1", words])
            .current_dir(&root)
            .output()
            .expect("run lulu");
        print!("{}", String::from_utf8_lossy(&output.stdout));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        let (resumed, reads) = resumed_reads(&memory, &root, &id);
        println!("── resumed: {resumed}; reads: {reads:?}");
        if resumed && !reads.is_empty() {
            println!("── {words:?}: PASS");
            passed += 1;
        } else {
            println!("── {words:?}: FAIL");
        }
    }
    println!("── live resume: {passed}/{} passed", WORDINGS.len());
    assert_eq!(passed, WORDINGS.len());
}
