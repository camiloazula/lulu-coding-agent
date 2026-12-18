//! What each request was sent, as the reducer keeps it: the Prompt node
//! where it changed, its facts, its four views and the diff, a request's
//! "Sent with this request", and the bound on what is kept
//! (`docs/design/frontends.md`, the trace).

use std::sync::Arc;

use super::support::{done, request_end, Held};
use crate::conversation::sent::{RequestSent, Source};
use crate::present;
use crate::turn::detail::PieceTone;
use crate::turn::trace::{Caption, NodeKind, PageTab, PromptFacts, TraceTurn, TurnFacts};
use crate::AgentEvent;

const SYSTEM: &str = "You are lulu, a local coding agent.\nYou work in the user's folder.\nModel: deepseek-flash (cloud)\nPaths prefixed with @ are files.";

fn workspace(date: &str) -> String {
    format!("# Workspace context\n- Today's date: {date}\n- Working directory: ~/src")
}

/// A request sent `system`, the tools `tools` (name, description) and the
/// workspace block of `date`, with `recall` at its end: every text carried.
fn sent(system: &str, tools: &[(&str, &str)], date: &str, recall: &str) -> RequestSent {
    let mut sent = RequestSent::of_system(system)
        .with_block(
            Source::Capability("workspace-context".into()),
            &workspace(date),
            false,
        )
        .with_block(Source::Capability("memory".into()), recall, true);
    for (name, description) in tools {
        sent = sent.with_tool(name, description);
    }
    sent
}

/// `sent` as the run says it when the session sent every text before: the
/// versions alone.
fn bare(mut sent: RequestSent) -> RequestSent {
    sent.system.text = None;
    for block in sent.blocks.iter_mut().chain(sent.tail.iter_mut()) {
        block.text = None;
    }
    for tool in &mut sent.tools {
        tool.tool = None;
    }
    sent
}

fn start(n: u32, sent: RequestSent) -> AgentEvent {
    AgentEvent::RequestStart {
        n,
        model: "nemotron".to_string(),
        sent: Arc::new(sent),
    }
}

/// The estimated tokens of `bytes`, in words.
fn tokens(bytes: usize) -> String {
    present::tokens(
        u64::try_from(bytes.div_ceil(model::estimate::BYTES_PER_TOKEN)).unwrap_or(u64::MAX),
    )
}

const TOOLS: &[(&str, &str)] = &[
    ("read", "Read a UTF-8 text file"),
    ("web_search", "Search the web"),
];

/// The Prompt nodes of `turn`.
fn prompts(turn: &TraceTurn) -> Vec<&PromptFacts> {
    turn.nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Prompt(facts) => Some(facts),
            _ => None,
        })
        .collect()
}

/// One turn: requests sent `each` in order, each answered.
fn turn_of(held: &mut Held, at: u64, each: Vec<RequestSent>) {
    held.begin(at, "go");
    for (n, sent) in (1..).zip(each) {
        let ms = at + u64::from(n) * 100;
        held.on(ms, &start(n, sent));
        held.on(ms + 50, &request_end(n, 1_000, 10, 0, 20));
    }
    held.on(at + 900, &done());
}

/// The node appears on the conversation's first request, and then only
/// when the system prompt, the tool set or a standing block changed, never
/// for the end alone; its title names what changed, its card the numbers.
#[test]
fn a_prompt_node_comes_only_where_something_changed() {
    let mut held = Held::new();
    turn_of(
        &mut held,
        0,
        vec![
            sent(SYSTEM, TOOLS, "2026-11-06", "recall 1"),
            // The end changed, nothing else: no node.
            bare(sent(SYSTEM, TOOLS, "2026-11-06", "recall 2")),
        ],
    );
    let changed = SYSTEM.replace("deepseek-flash (cloud)", "nemotron-3.5 (local)");
    turn_of(
        &mut held,
        1_000,
        vec![
            // Another model, one tool gone, another date.
            sent(&changed, &TOOLS[..1], "2026-11-07", "recall 3"),
            // A tool's description changed.
            sent(
                &changed,
                &[("read", "Read a file")],
                "2026-11-07",
                "recall 4",
            ),
            // The block alone changed.
            sent(
                &changed,
                &[("read", "Read a file")],
                "2026-11-08",
                "recall 4",
            ),
        ],
    );
    let trace = held.trace(3_000);

    let first = prompts(&trace.turns[0]);
    assert_eq!(first.len(), 1, "the end alone makes no node");
    assert!(first[0].initial);
    assert_eq!(first[0].title(), "Initial system prompt");
    assert_eq!(first[0].n, 1);
    assert_eq!(first[0].offered, 2);
    assert_eq!(
        first[0].meta(),
        format!("{} · 2 tools", tokens(SYSTEM.len()))
    );

    let later = prompts(&trace.turns[1]);
    assert_eq!(later.len(), 3);
    assert_eq!(later[0].title(), "System prompt, tools and context updated");
    assert_eq!(later[0].since, Some((Some(0), 2)));
    assert_eq!(later[0].lines, Some((1, 1)));
    assert_eq!(later[0].removed, ["web_search"]);
    assert!(later[0].added.is_empty() && later[0].changed.is_empty());
    assert_eq!(later[0].blocks_changed, ["workspace-context"]);
    assert_eq!(later[0].meta(), "1 line · −1 tool · 1 block");
    assert_eq!(later[1].title(), "Tools updated");
    assert_eq!(later[1].changed, ["read"]);
    assert_eq!(later[2].title(), "Context updated");
    let turn = &trace.turns[1];
    let node = turn
        .nodes
        .iter()
        .find(|node| matches!(node.kind, NodeKind::Prompt(_)))
        .expect("a Prompt node");
    let words = turn.words(node);
    assert_eq!(words.word, "Prompt");
    assert_eq!(words.title, "System prompt, tools and context updated");
    assert_eq!(words.took, None);
    // The caption says what changed in a line: no payload.
    let caption = Caption::of(turn, node, chrono::FixedOffset::east_opt(0).expect("utc"));
    let said: Vec<(&str, &str)> = caption
        .facts
        .iter()
        .map(|fact| (fact.name, fact.value.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("Since", "turn 1 · request 2"),
            ("Changed", "1 line · −1 tool · 1 block")
        ]
    );
    // Its page's facts.
    let facts = TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(node);
    let named = |name: &str| {
        facts
            .iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.clone())
    };
    assert_eq!(named("Since").as_deref(), Some("turn 1 · request 2"));
    assert_eq!(
        named("System prompt").as_deref(),
        Some(
            format!(
                "1 line changed · {} tokens · 4 lines",
                tokens(changed.len())
            )
            .as_str()
        )
    );
    assert_eq!(named("Tools").as_deref(), Some("1 offered · 1 removed"));
    assert_eq!(named("Removed").as_deref(), Some("web_search"));
    assert_eq!(named("Context").as_deref(), Some("workspace-context"));
    assert_eq!(named("Reasoning").as_deref(), Some("not asked"));
    assert_eq!(named("Tool choice").as_deref(), Some("auto"));
}

/// The Diff: the system prompt's changed line, the tools by name (one
/// removed, one added) and a changed tool whole, a changed block; the other
/// views whole. A first node has nothing to compare with.
#[test]
fn the_diff_and_the_views_read_what_was_sent() {
    let mut held = Held::new();
    let changed = SYSTEM.replace("deepseek-flash (cloud)", "nemotron-3.5 (local)");
    turn_of(
        &mut held,
        0,
        vec![
            sent(SYSTEM, TOOLS, "2026-11-06", "recall 1"),
            sent(
                &changed,
                &[("read", "Read a file"), ("edit", "Change a file")],
                "2026-11-07",
                "recall 2",
            ),
        ],
    );
    let trace = held.trace(1_000);
    let turn = &trace.turns[0];
    let ids: Vec<_> = turn
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Prompt(_)))
        .map(|node| node.id)
        .collect();
    let [first, second] = ids.as_slice() else {
        panic!("two Prompt nodes: {:#?}", turn.nodes);
    };

    let page = |id, tab| {
        held.transcript
            .prompt_page(0, id, tab)
            .expect("a Prompt page")
    };
    let nothing = page(*first, PageTab::Diff);
    assert_eq!(nothing.rows[0].text, present::NOTHING_BEFORE);
    assert!(nothing.diff.is_empty());

    let diff = page(*second, PageTab::Diff);
    let titles: Vec<&str> = diff
        .diff
        .iter()
        .map(|section| section.title.as_str())
        .collect();
    assert_eq!(
        titles,
        [
            "System prompt",
            "Tools",
            "Tool read",
            "Context · workspace-context"
        ]
    );
    let text: Vec<&str> = diff.rows.iter().map(|row| row.text.as_str()).collect();
    for line in [
        "− Model: deepseek-flash (cloud)",
        "+ Model: nemotron-3.5 (local)",
        "− web_search  Search the web",
        "+ edit  Change a file",
        "−   Read a UTF-8 text file",
        "+   Read a file",
        "− - Today's date: 2026-11-06",
        "+ - Today's date: 2026-11-07",
    ] {
        assert!(text.contains(&line), "{line} in {text:#?}");
    }
    assert_eq!(
        diff.rows[0].tone,
        PieceTone::Strong,
        "a section's title leads it"
    );
    the_last_tool_kept_is_no_change();

    let system = page(*second, PageTab::SystemPrompt);
    assert_eq!(
        system
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        changed
    );
    let tools = page(*second, PageTab::Tools);
    assert_eq!(tools.rows[0].text, "read");
    assert_eq!(tools.rows[0].tone, PieceTone::Strong);
    assert_eq!(tools.rows[1].text, "Read a file");
    assert!(tools.rows.iter().any(|row| row.text == "edit"));
    assert!(
        tools
            .rows
            .iter()
            .any(|row| row.tone == PieceTone::Muted && row.text.contains("\"type\"")),
        "the schema, laid out"
    );
    let context = page(*second, PageTab::Context);
    assert!(context.rows[0].text.starts_with("workspace-context · "));
    assert!(context
        .rows
        .iter()
        .any(|row| row.text == "- Today's date: 2026-11-07"));
    assert!(held
        .transcript
        .prompt_page(0, *second, PageTab::Reply)
        .is_none());
}

/// The tool kept at the end of a list is not taken for a change.
fn the_last_tool_kept_is_no_change() {
    let kept = held_with_last_tool_kept();
    let trace = kept.trace(1_000);
    let id = trace.turns[0]
        .nodes
        .iter()
        .rev()
        .find(|node| matches!(node.kind, NodeKind::Prompt(_)))
        .map(|node| node.id)
        .expect("a Prompt node");
    let tools = kept
        .transcript
        .prompt_page(0, id, PageTab::Diff)
        .expect("a page");
    let tools: Vec<&str> = tools.rows.iter().map(|row| row.text.as_str()).collect();
    assert!(
        tools.contains(&"− web_search  Search the web"),
        "{tools:#?}"
    );
    assert!(
        !tools.iter().any(|line| line.starts_with("+ read")),
        "{tools:#?}"
    );
}

/// A turn whose second request drops the last of its two tools, `read`
/// kept.
fn held_with_last_tool_kept() -> Held {
    let mut held = Held::new();
    turn_of(
        &mut held,
        0,
        vec![
            sent(SYSTEM, TOOLS, "2026-11-06", "r"),
            sent(SYSTEM, &TOOLS[..1], "2026-11-06", "r"),
        ],
    );
    held
}

/// A request's page says what it was sent: each piece changed here or
/// unchanged since an earlier request (with the Prompt node that says so),
/// how it asked to be answered, and the blocks at its end, read whole from
/// what is kept although the event carried no text.
#[test]
fn a_requests_page_says_what_it_was_sent() {
    let mut held = Held::new();
    let mut second = bare(sent(SYSTEM, TOOLS, "2026-11-06", "recall 1"));
    second.max_tokens = Some(8_192);
    second.reasoning = Some(model::Reasoning::Effort("medium".into()));
    turn_of(
        &mut held,
        0,
        vec![sent(SYSTEM, TOOLS, "2026-11-06", "recall 1"), second],
    );
    let trace = held.trace(1_000);
    let node = trace.turns[0]
        .nodes
        .iter()
        .find(|node| matches!(node.kind, NodeKind::Prompt(_)))
        .expect("the first request's Prompt node");

    let first = held
        .transcript
        .sent_with(0, 1)
        .expect("what request 1 was sent");
    assert!(first
        .pieces
        .iter()
        .all(|piece| piece.words == present::CHANGED_HERE));
    assert_eq!(first.pieces[0].prompt, Some((node.id, 0)));
    let second = held
        .transcript
        .sent_with(0, 2)
        .expect("what request 2 was sent");
    let names: Vec<&str> = second.pieces.iter().map(|piece| piece.name).collect();
    assert_eq!(names, ["System prompt", "Tools", "Context"]);
    for piece in &second.pieces {
        assert_eq!(piece.words, "unchanged since turn 1 · request 1");
        assert_eq!(
            piece.prompt,
            Some((node.id, 0)),
            "it links to its Prompt node"
        );
    }
    let said: Vec<(&str, &str)> = second
        .facts
        .iter()
        .map(|fact| (fact.name, fact.value.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("Reasoning", "medium"),
            ("Max tokens", "8.1k"),
            ("Tool choice", "auto"),
            ("At its end", "memory 3 tokens"),
        ]
    );
    let tail = held.transcript.sent_tail(0, 2).expect("its end");
    assert_eq!(tail.rows[0].text, "memory · 3 tokens");
    assert_eq!(tail.rows[1].text, "recall 1", "kept from the first request");
}

/// What is kept is bounded: the versions no request referred to for
/// longest go first, and a page says it is gone, never shows another.
#[test]
fn the_store_is_bounded_and_says_what_it_let_go() {
    let mut held = Held::new();
    held.transcript.set_sent_bound(600);
    let long = |n: usize| format!("{SYSTEM}\nversion {n}\n{}", "x".repeat(200));
    turn_of(
        &mut held,
        0,
        (0..4)
            .map(|n| sent(&long(n), &[], "2026-11-06", "r"))
            .collect(),
    );
    let trace = held.trace(1_000);
    let ids: Vec<_> = trace.turns[0]
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Prompt(_)))
        .map(|node| node.id)
        .collect();
    assert_eq!(ids.len(), 4, "each request changed the system prompt");
    let oldest = held
        .transcript
        .prompt_page(0, ids[0], PageTab::SystemPrompt)
        .expect("a page");
    assert_eq!(oldest.rows[0].text, present::SENT_NOT_KEPT);
    assert_eq!(oldest.rows[0].tone, PieceTone::Hint);
    let newest = held
        .transcript
        .prompt_page(0, ids[3], PageTab::SystemPrompt)
        .expect("a page");
    assert!(newest.rows.iter().any(|row| row.text == "version 3"));
    // The diff against a version let go says so, rather than diff another.
    let diff = held
        .transcript
        .prompt_page(0, ids[1], PageTab::Diff)
        .expect("a page");
    assert_eq!(diff.diff[0].note, Some(present::SENT_NOT_KEPT));
}

/// What a request carries is kept with no turn open, so a later request
/// that refers to it by its version alone finds it; with no turn there is
/// no node, and the next turn's same prompt makes none either.
#[test]
fn what_arrives_outside_a_turn_is_kept() {
    let mut held = Held::new();
    held.on(0, &start(1, sent(SYSTEM, TOOLS, "2026-11-06", "r")));
    turn_of(
        &mut held,
        100,
        vec![bare(sent(SYSTEM, TOOLS, "2026-11-06", "r"))],
    );
    let trace = held.trace(1_000);
    assert!(prompts(&trace.turns[0]).is_empty(), "nothing changed");
    let with = held.transcript.sent_with(0, 1).expect("what it was sent");
    assert_eq!(with.pieces[0].words, "unchanged since request 1");
    assert_eq!(with.pieces[0].prompt, None);
}

/// The ids of the Prompt nodes of turn `turn`.
fn prompt_ids(held: &Held, turn: usize) -> Vec<crate::turn::trace::NodeId> {
    held.trace(100_000).turns[turn]
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Prompt(_)))
        .map(|node| node.id)
        .collect()
}

/// A conversation cleared (a new session, `/clear`) starts over, and so
/// does one a saved session is put into: its next request is the first
/// again, with nothing named as unchanged since a turn that is gone.
#[test]
fn a_cleared_or_resumed_conversation_starts_over() {
    let mut held = Held::new();
    turn_of(
        &mut held,
        0,
        vec![
            sent(SYSTEM, TOOLS, "2026-11-06", "r"),
            sent(SYSTEM, TOOLS, "2026-11-06", "r"),
        ],
    );
    held.transcript.clear();
    turn_of(
        &mut held,
        1_000,
        vec![sent(SYSTEM, TOOLS, "2026-11-06", "r")],
    );
    let first = prompts(&held.trace(2_000).turns[0])
        .first()
        .map(|facts| facts.initial);
    assert_eq!(first, Some(true), "the first request again");
    let with = held.transcript.sent_with(0, 1).expect("what it was sent");
    assert!(
        with.pieces
            .iter()
            .all(|piece| piece.words == present::CHANGED_HERE),
        "{with:#?}"
    );

    // A saved session put into the conversation.
    held.transcript
        .replay_saved("what is it?".to_string(), "A reducer.".to_string());
    turn_of(
        &mut held,
        3_000,
        vec![sent(SYSTEM, TOOLS, "2026-11-06", "r")],
    );
    let trace = held.trace(4_000);
    let resumed = prompts(&trace.turns[2]);
    assert_eq!(resumed.len(), 1);
    assert!(resumed[0].initial, "the resumed session's first request");
}

/// A tool left out for a while and offered again is readable: the run
/// carries it again, and the reducer keeps it again though the bound let
/// it go meanwhile.
#[test]
fn a_tool_offered_again_is_readable() {
    let mut held = Held::new();
    held.transcript.set_sent_bound(700);
    let long = |n: usize| format!("{SYSTEM}\nversion {n}\n{}", "x".repeat(200));
    let mut requests = vec![sent(&long(0), TOOLS, "2026-11-06", "r")];
    for n in 1..4 {
        requests.push(sent(&long(n), &TOOLS[1..], "2026-11-06", "r"));
    }
    requests.push(sent(&long(4), TOOLS, "2026-11-06", "r"));
    turn_of(&mut held, 0, requests);
    let last = *prompt_ids(&held, 0).last().expect("a Prompt node");
    let tools = held
        .transcript
        .prompt_page(0, last, PageTab::Tools)
        .expect("a page");
    assert_eq!(tools.rows[0].text, "read");
    assert_eq!(tools.rows[1].text, "Read a UTF-8 text file");
}

/// A tool whose schema alone changed: its own section says so, and the list
/// of tools by name, the same, is no section of its own.
#[test]
fn a_schema_change_is_its_tools_section_alone() {
    let mut held = Held::new();
    let wider = {
        let mut sent = sent(SYSTEM, &TOOLS[..1], "2026-11-06", "r");
        let tool = crate::conversation::sent::ToolText {
            name: "read".to_string(),
            description: "Read a UTF-8 text file".to_string(),
            parameters: serde_json::json!({"type": "object", "required": ["path"]}),
        };
        sent.tools[0] = crate::conversation::sent::SentTool {
            name: Arc::from("read"),
            version: crate::conversation::sent::Version::of_tool(
                &tool.name,
                &tool.description,
                &tool.parameters,
            ),
            tool: Some(Arc::new(tool)),
        };
        sent
    };
    turn_of(
        &mut held,
        0,
        vec![sent(SYSTEM, &TOOLS[..1], "2026-11-06", "r"), wider],
    );
    let last = *prompt_ids(&held, 0).last().expect("a Prompt node");
    let diff = held
        .transcript
        .prompt_page(0, last, PageTab::Diff)
        .expect("a page");
    let titles: Vec<&str> = diff
        .diff
        .iter()
        .map(|section| section.title.as_str())
        .collect();
    assert_eq!(titles, ["Tool read"]);
}

/// The Tools view of a request offered MCP tools besides the built-in
/// ones: each server's tools under a heading that names it and counts them,
/// the built-in ones under `Built in`; each tool a fold whose head is its
/// name, its summary the first line of its description, its body its
/// description, its schema and a blank row.
#[test]
fn the_tools_view_folds_each_tool_under_its_server() {
    const MIXED: &[(&str, &str)] = &[
        ("read", "Read a UTF-8 text file\nWhole or a range."),
        ("mcp__lulu-chrome__chrome_click", "Click an element"),
        ("mcp__lulu-chrome__chrome_fill", "Fill a field"),
    ];
    let mut held = Held::new();
    turn_of(&mut held, 0, vec![sent(SYSTEM, MIXED, "2026-11-06", "r")]);
    let first = prompt_ids(&held, 0)[0];
    let tools = held
        .transcript
        .prompt_page(0, first, PageTab::Tools)
        .expect("a page");
    let text = |at: usize| tools.rows[at].text.as_str();
    assert_eq!(tools.groups.len(), 2, "{:#?}", tools.rows);
    assert_eq!(text(tools.groups[0].row), "Built in · 1 tool");
    assert_eq!(text(tools.groups[1].row), "lulu-chrome · 2 tools");
    assert_eq!(tools.groups[1].folds, 1..3);
    assert_eq!(tools.folds.len(), 3);
    let read = &tools.folds[0];
    assert_eq!(text(read.head), "read");
    assert_eq!(tools.rows[read.head].tone, PieceTone::Strong);
    assert_eq!(read.summary, "Read a UTF-8 text file");
    assert_eq!(text(read.body.start), "Read a UTF-8 text file");
    assert_eq!(text(read.body.end - 1), "", "a blank row ends it");
    assert_eq!(
        read.body.end, tools.groups[1].row,
        "the next group after it"
    );
    assert_eq!(text(tools.folds[2].head), "mcp__lulu-chrome__chrome_fill");
    assert_eq!(tools.fold_of(read.body.start + 1), Some(0));
    assert_eq!(tools.fold_of(tools.groups[1].row), None);
}

/// Tools that are all built in have no heading: the view starts with the
/// first tool's name.
#[test]
fn built_in_tools_alone_have_no_heading() {
    let mut held = Held::new();
    turn_of(&mut held, 0, vec![sent(SYSTEM, TOOLS, "2026-11-06", "r")]);
    let first = prompt_ids(&held, 0)[0];
    let tools = held
        .transcript
        .prompt_page(0, first, PageTab::Tools)
        .expect("a page");
    assert!(tools.groups.is_empty());
    assert_eq!(tools.rows[0].text, "read");
    assert_eq!(tools.folds.len(), 2);
}
