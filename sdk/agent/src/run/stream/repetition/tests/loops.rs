//! Repetition tests of what is a loop: paragraphs, lines, short units and blocks said again.

use super::*;

pub(super) const OTHER: &str =
    "A second paragraph, as long as the first, saying something quite different.";

/// The loop in the shape the 2026-10-04 session had: a paragraph said
/// again and again after the reply had made its point.
fn looping_reply() -> String {
    format!("Here is the answer.\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n")
}

/// A paragraph said a third time, back to back, is a loop, and what is
/// kept is the reply up to the second copy.
#[test]
fn a_paragraph_said_a_third_time_is_a_loop() {
    let reply = looping_reply();
    let keep = loops_at(&reply, reply.len()).expect("a loop");
    assert_eq!(
        &reply[..keep],
        format!("Here is the answer.\n\n{PARAGRAPH}\n\n")
    );
}

/// A reply that turns into nothing but newlines is a loop once the run
/// reaches the limit, however it streams in, and what is kept ends where
/// the run began (163,624 newlines, ten minutes, until the length
/// limit).
#[test]
fn a_flood_of_newlines_is_a_loop() {
    let reply = format!("The answer is 42.{}", "\n".repeat(5_000));
    for step in [1, 3, 64, reply.len()] {
        let keep = loops_at(&reply, step).expect("a loop");
        assert_eq!(&reply[..keep], "The answer is 42.", "pieces of {step}");
    }
    // Mixed blank space counts the same; a reply of nothing keeps nothing.
    let spaces = " \t\n ".repeat(MAX_BLANK_RUN);
    assert_eq!(loops_at(&spaces, 7), Some(0));
}

/// Blank space that real text has is never a loop: blank lines between
/// blocks, deep indentation, a run just under the limit, in a fence or
/// out of one, and any amount inside a tool call written as text.
#[test]
fn blank_space_short_of_the_limit_or_in_a_call_is_not_a_loop() {
    let code = format!(
        "```rust\nfn main() {{{}let x = 1;\n}}\n```\n",
        format!("\n{}", " ".repeat(200)).repeat(5)
    );
    assert_eq!(loops_at(&code, 5), None);
    let under = format!("a{}b", "\n".repeat(MAX_BLANK_RUN - 1));
    assert_eq!(loops_at(&under, 11), None);
    let call = format!(
        "<function=write>\n<parameter=content>{}</parameter>\n</function>",
        " ".repeat(3 * MAX_BLANK_RUN)
    );
    assert_eq!(loops_at(&call, 13), None);
}

/// Where the pieces break does not change the verdict.
#[test]
fn the_verdict_does_not_depend_on_how_the_reply_is_cut_into_pieces() {
    let reply = looping_reply();
    let whole = loops_at(&reply, reply.len());
    assert!(whole.is_some());
    for step in [1, 2, 7, 64] {
        assert_eq!(loops_at(&reply, step), whole, "pieces of {step}");
    }
}

/// The model may quote itself once: two copies are not a loop.
#[test]
fn a_paragraph_said_twice_is_not_a_loop() {
    let reply = format!("{PARAGRAPH}\n\n{OTHER}\n\n{PARAGRAPH}\n\n");
    assert_eq!(loops_at(&reply, 5), None);
}

/// A line said three times in a reply is not a loop when the copies are
/// not a block coming round: the same line in unfenced test output, a
/// bullet shared by three entries. What stands between the copies is
/// different each time, and none of it may be dropped.
#[test]
fn a_line_said_three_times_among_other_things_is_not_a_loop() {
    let reply = format!(
        "{PARAGRAPH}\n\nFirst, {OTHER}\n\n{PARAGRAPH}\n\nThen, a third thing, said at some length here.\n\n{PARAGRAPH}\n\nThat is all.\n\n"
    );
    assert_eq!(loops_at(&reply, 9), None);
}

/// The loop can be a pair of paragraphs; the kept text ends before the
/// first one's second copy.
#[test]
fn two_paragraphs_said_again_and_again_are_a_loop() {
    let reply = format!("{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n");
    let keep = loops_at(&reply, 9).expect("a loop");
    assert_eq!(&reply[..keep], format!("{PARAGRAPH}\n{OTHER}\n"));
}

/// A block that opens with a short line (a heading) is cut back to its
/// heading, so the saved reply does not end on a heading with nothing
/// under it.
#[test]
fn the_cut_takes_back_the_heading_the_block_opens_with() {
    let block = format!("## Summary\n{PARAGRAPH}\n");
    let reply = format!("Intro.\n\n{block}{block}{block}");
    let keep = loops_at(&reply, 13).expect("a loop");
    assert_eq!(&reply[..keep], format!("Intro.\n\n{block}"));
}

/// The same words with other spacing are the same line.
#[test]
fn spacing_does_not_hide_a_loop() {
    let spaced = PARAGRAPH.replace(' ', "   ");
    let reply = format!("{PARAGRAPH}\n  {spaced}  \n{PARAGRAPH}\n");
    assert!(loops_at(&reply, 3).is_some());
}

/// Short lines, code and tables repeat for good reasons.
#[test]
fn short_lines_code_and_tables_may_repeat() {
    let table_row = format!("| {PARAGRAPH} | {PARAGRAPH} |");
    let fenced = format!("```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n```\n");
    let reply = format!(
        "- one item\n- one item\n- one item\n- one item\n{table_row}\n{table_row}\n{table_row}\n{fenced}"
    );
    assert_eq!(loops_at(&reply, 4), None);
}

/// A tool call written as text carries a file's lines, which may repeat: the
/// watch stands down for the rest of the stream once one opens.
#[test]
fn a_tool_call_written_as_text_is_not_watched() {
    let body = format!("{PARAGRAPH}\n").repeat(4);
    let reply = format!(
        "Writing it.\n<function=write_file>\n<parameter=content>\n{body}</parameter>\n</function>\n"
    );
    assert_eq!(loops_at(&reply, 7), None);
    let call = reply.replace("<function=write_file>", "<tool_call>");
    assert_eq!(loops_at(&call, 7), None);
}

/// Mentioning a call's opener (in inline code, or in a fenced example) is
/// not opening one: the watch stays on, and a loop after it is cut.
#[test]
fn a_mention_of_a_tool_call_opener_does_not_stand_the_watch_down() {
    let mention = "Models sometimes write `<function=write_file>` or `<tool_call>` as text.\n";
    let fenced = "```\n<function=write_file>\n</function>\n```\n";
    let looping = format!("{PARAGRAPH}\n").repeat(4);
    for before in [mention.to_string(), fenced.to_string()] {
        let reply = format!("{before}{looping}");
        assert!(loops_at(&reply, 7).is_some(), "{before:?}");
    }
}

/// A line that is not ended yet is not counted: a loop shows once it has
/// lines.
#[test]
fn a_line_still_streaming_is_not_counted() {
    let reply = format!("{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}");
    assert_eq!(loops_at(&reply, 11), None);
}

/// A guard, not a fit: nothing the repository itself says in markdown (its
/// docs, the crates' folders and the files at its top) is a loop, so a change
/// to the rule that cuts real prose fails here. The loop fixtures are
/// `.txt`, so they are not among the files.
#[test]
fn the_repositorys_own_prose_is_never_a_loop() {
    fn markdown(dir: &std::path::Path, deep: bool, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if deep {
                    markdown(&path, true, found);
                }
            } else if path.extension().is_some_and(|ext| ext == "md") {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    markdown(&root, false, &mut files);
    for dir in ["docs", "sdk", "clients", "capabilities", "examples"] {
        markdown(&root.join(dir), true, &mut files);
    }
    assert!(
        files.len() > 10,
        "found the repository's markdown: {files:?}"
    );
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(loops_at(&text, 61), None, "{}", file.display());
    }
}

// The loop shapes the watch reads. The fixtures used here, in
// `tests/looping_replies/`, are written by hand to those shapes, in the
// voice of a weak local model. The one recorded reply (a real one, kept on
// 2026-10-08) is a shape the watch does not read; it is pinned as a blind
// spot in `tests/recorded_loop.rs`.
pub(super) const UNBROKEN: &str = include_str!("../../../tests/looping_replies/unbroken_line.txt");

pub(super) const SHORT_LINES: &str = include_str!("../../../tests/looping_replies/short_lines.txt");

const FENCED_BLOCK: &str = include_str!("../../../tests/looping_replies/fenced_block.txt");

/// One line that never ends, whose sentence comes round again and again, is
/// a loop; what is kept is the reply with the sentence once.
#[test]
fn a_sentence_said_again_and_again_on_one_line_is_a_loop() {
    assert!(!UNBROKEN.trim_end().contains("\n\n\n"));
    assert_eq!(
        UNBROKEN.matches('\n').count(),
        2,
        "one line after the intro"
    );
    let kept = kept_of(UNBROKEN);
    let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect until the next one. ";
    assert_eq!(kept.matches(sentence.trim_end()).count(), 1, "{kept}");
    assert!(kept.ends_with(sentence), "{kept}");
    assert!(kept.starts_with("The setting lives in the session state"));
}

/// What looks like such a loop and is not is left alone.
#[test]
fn a_long_line_that_only_looks_repetitive_is_not_a_loop() {
    let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect until the next one. ";
    let numbered = (0..30)
        .map(|n| format!("Item {n} is processed by the worker pool in the order it arrived. "))
        .collect::<Vec<_>>()
        .concat();
    for (what, reply) in [
        ("twice", format!("{sentence}{sentence}")),
        ("a rule", "=".repeat(600)),
        ("one word", "ab ".repeat(200)),
        ("a few words", "0000 0000 ffff ffff ".repeat(30)),
        ("a table row", format!("| {} |", sentence.repeat(4))),
        (
            "a JSON array",
            format!(
                "[{}]",
                r#"{{"name": "the same record, repeated here as it was", "kind": "plain"}}, "#
                    .repeat(8)
            ),
        ),
        ("numbered items", numbered),
        ("a fence line", format!("```{}", sentence.repeat(4))),
        (
            "a call",
            format!("<function=write_file>{}", sentence.repeat(5)),
        ),
    ] {
        assert_eq!(loops_at(&reply, 16), None, "{what}");
    }
}

/// A tool call written as JSON text carries its file as one line of
/// escaped text, whose repeated lines are the file's: not a loop. Nor is
/// the same text in a JSON fence.
#[test]
fn a_json_tool_call_with_a_repeated_body_is_not_a_loop() {
    let card = r#"<div class=\"card\"><h2>Title of the card</h2><p>Some words to fill it out.</p></div>\n"#;
    let call = format!(
        r#"{{"name": "write_file", "arguments": {{"path": "a.html", "content": "{}"}}}}"#,
        card.repeat(8)
    );
    assert_eq!(loops_at(&call, 16), None, "bare");
    assert_eq!(
        loops_at(&format!("```json\n{call}\n```\n"), 16),
        None,
        "fenced"
    );
    assert_eq!(
        loops_at(&format!("Writing it:\n\n{}", card.repeat(8)), 16),
        None,
        "an escape in the line"
    );
}

/// An unended line needs five copies of its unit to be a loop, fifty in a
/// fenced block, and it is found whichever bytes the unit starts with.
#[test]
fn an_unended_line_needs_more_copies_than_lines_do() {
    let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect. ";
    let said = |copies: usize| format!("{}The retry budget", sentence.repeat(copies));
    assert_eq!(loops_at(&said(4), 16), None);
    assert!(loops_at(&said(5), 16).is_some());
    let fenced = |copies: usize| format!("```\n{}", said(copies));
    assert_eq!(loops_at(&fenced(49), 16), None);
    assert!(loops_at(&fenced(50), 16).is_some());
}

/// A unit that begins with a character whose last byte is also the last
/// byte of the character before the run is still found, and cut on a
/// character boundary.
#[test]
fn a_loop_after_a_character_that_shares_a_byte_is_found() {
    let unit = "¡Cuidado, el valor se lee una sola vez al arrancar el servicio y no se vuelve a leer nunca¡";
    let reply = format!("á{}", unit.repeat(6));
    let kept = kept_of(&reply);
    assert_eq!(kept, format!("á{unit}"));
}

/// A short unit said many times is cut back to one copy of it, not to the
/// several that make up the 60 characters a unit needs.
#[test]
fn a_short_unit_is_cut_back_to_one_copy() {
    let unit = "The quick brown fox jumps over. ";
    let reply = format!("Intro. {}", unit.repeat(40));
    let kept = kept_of(&reply);
    assert_eq!(kept, format!("Intro. {unit}"));
    let line = "The quick brown fox jumps over.\n";
    let lines = format!("Intro.\n{}", line.repeat(40));
    assert_eq!(kept_of(&lines), format!("Intro.\n{line}"));
}

/// One short line said again and again takes twelve copies to be a loop
/// (a log line, a refrain, a list the person asked for), fifty in a
/// fenced block.
#[test]
fn one_short_line_needs_many_copies() {
    let line = "WARN retrying connection to the database in 5 seconds\n";
    let said = |copies: usize| format!("Intro.\n{}", line.repeat(copies));
    assert_eq!(loops_at(&said(11), 7), None);
    assert!(loops_at(&said(12), 7).is_some());
    let fenced = |copies: usize| format!("```\n{}", line.repeat(copies));
    assert_eq!(loops_at(&fenced(49), 7), None);
    assert!(loops_at(&fenced(50), 7).is_some());
}

/// Short lines that together make a block, said again and again, are a
/// loop; the kept reply has the block once.
#[test]
fn a_block_of_short_lines_said_again_and_again_is_a_loop() {
    let block = "Let me check the lockfile first.\nThe versions there may not match the manifest.\nThen I will run the build again and compare.\n";
    assert!(block.lines().all(|line| line.len() < MIN_LINE_CHARS));
    let kept = kept_of(SHORT_LINES);
    assert_eq!(
        kept,
        format!("I looked into why the build fails on a clean checkout.\n\n{block}")
    );
}

/// Short lines that repeat for good reasons are left alone: a list, a
/// block that says too little, a block that comes round only twice, a
/// block with something else between its copies, a table.
#[test]
fn short_lines_that_only_look_repetitive_are_not_a_loop() {
    let block = "Let me check the lockfile first.\nThe versions there may not match the manifest.\nThen I will run the build again and compare.\n";
    let list = "- one item\n".repeat(30);
    let small = "Yes.\nNo.\nMaybe so.\n".repeat(10);
    let twice = format!("Intro.\n\n{block}{block}Done.\n");
    let apart = format!("{block}First, a note.\n{block}Second, a note.\n{block}Last.\n");
    let table = "| a | b |\n| the first cell here | the second cell here |\n".repeat(6);
    // Twelve lines make sixty characters, and three of them are too many
    // for a block.
    let words = "- item a\n- item b\n- item c\n".repeat(8);
    for (what, reply) in [
        ("a list", list),
        ("a small block", small),
        ("twice", twice),
        ("apart", apart),
        ("a table", table),
        ("a block too long to be one", words),
    ] {
        assert_eq!(loops_at(&reply, 7), None, "{what}");
    }
}

/// A block of lines in a fenced block comes round: a loop once it has
/// done so fifty times, and what is kept is the reply with it once.
#[test]
fn a_block_inside_a_fence_said_fifty_times_is_a_loop() {
    let block = "    let table: Table = toml::from_str(&text)?;\n    validate(&table)?;\n    log::debug!(\"loaded the table from {}\", path.display());\n";
    let kept = kept_of(FENCED_BLOCK);
    assert!(kept.ends_with(block), "{kept}");
    assert_eq!(kept.matches("validate(&table)").count(), 1, "{kept}");
    // Forty-nine copies of it are a fixture, not a loop.
    let fixture = format!("```\n{}", block.repeat(49));
    assert_eq!(loops_at(&fixture, 9), None);
}

/// Placeholder markup, a fixture of identical records and a quoted
/// traceback repeat inside a fence for good reasons, and a log line, or a
/// line with a blank after it, repeats outside one; none is a loop at the count a
/// block of prose is.
#[test]
fn repeats_that_only_look_like_loops_are_left_alone() {
    let card = "<div class=\"card\">\n  <h2>Title of the card</h2>\n  <p>Some words to fill the card out.</p>\n  <a href=\"#\">Read more about it</a>\n</div>\n";
    let html = format!("```html\n{}```\n", card.repeat(9));
    let trace = "Traceback (most recent call last):\n  File \"app.py\", line 12, in main\n    run(config)\n  File \"app.py\", line 7, in run\n    raise ValueError(\"bad config\")\nValueError: bad config\n";
    let quoted = format!("```\n{}```\n", trace.repeat(6));
    let wait = "Waiting for postgres...\npostgres:5432 - no response\n".repeat(6);
    let retry = "Retrying the connection to the server now.\n\n".repeat(6);
    // Spaces are not a block coming round; a run of them long enough is
    // the blank-run shape, tested on its own.
    let spaces = " ".repeat(MAX_BLANK_RUN - 1);
    for (what, reply) in [
        ("cards", html),
        ("a traceback", quoted),
        ("a two-line log", wait),
        ("a line and a blank", retry),
        ("a line of spaces", spaces),
    ] {
        assert_eq!(loops_at(&reply, 11), None, "{what}");
    }
    // The same lines, twelve times, are a loop outside a fence.
    let wait = "Waiting for postgres...\npostgres:5432 - no response\n";
    assert!(loops_at(&wait.repeat(12), 11).is_some());
    let retry = "Retrying the connection to the server now.\n\n";
    assert!(loops_at(&retry.repeat(12), 11).is_some());
}

/// A fence may open on a list item's line; read otherwise, its closing
/// marker would open one and the reply after it would be read inside out
/// (the requested log below, cut through the code block it is in).
#[test]
fn a_fence_opened_on_a_list_item_is_a_fence() {
    let log = "connection refused, retrying in five seconds now\n".repeat(30);
    for item in ["1. ```sh", "- ```sh", "  2) ~~~", "* - ```"] {
        let close = if item.contains('~') { "~~~" } else { "```" };
        let reply = format!(
            "{item}\n   docker compose up\n   {close}\n\nThe output:\n\n```\n{log}```\n\nThe database never came up.\n"
        );
        assert_eq!(loops_at(&reply, 7), None, "{item}");
    }
    // A rule, a bold run or a number are not list items.
    assert_eq!(without_containers("---", true), ("---", false));
    assert_eq!(
        without_containers("**bold** ```x", true),
        ("**bold** ```x", false)
    );
    assert_eq!(without_containers("2024. ```x", true), ("```x", false));
    assert_eq!(
        without_containers("1234567890. ```", true),
        ("1234567890. ```", false)
    );
    // A bullet or number needs its digits and a space after it.
    assert_eq!(without_containers(". ```", true), (". ```", false));
    assert_eq!(without_containers(") ```", true), (") ```", false));
    assert_eq!(without_containers("-```", true), ("-```", false));
}

/// A block with a line of prose long enough to count is found by that
/// line at three copies, a code block in it or not.
#[test]
fn a_loop_of_prose_and_a_code_block_is_cut_at_three_copies() {
    let block = format!("{PARAGRAPH}\n```sh\ncargo build\n```\n");
    assert!(loops_at(&block.repeat(3), 7).is_some());
    assert_eq!(loops_at(&block.repeat(2), 7), None);
}

/// A line that never ends, of sentences with characters of every width,
/// longer than the window searched: each place the search starts, its
/// needle, a run's start and its unit fall on a character, and what is kept
/// is the same in pieces of every size.
#[test]
fn an_unbroken_loop_of_wide_characters_is_cut_on_a_character() {
    let sentence =
        "Le délai de reprise € est lu 😀 dans les réglages de la session à chaque tour. ";
    let intro = "é€😀".repeat(1000);
    let reply = format!("{intro}{}", sentence.repeat(20));
    let kept = kept_of(&reply);
    assert!(kept.ends_with(sentence), "{kept}");
    assert_eq!(kept.len(), 9086);
}
