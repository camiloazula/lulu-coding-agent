//! Repetition tests of fences and continuations, and of light lines that may repeat.

use super::*;

const STRADDLE: &str = include_str!("../../../tests/looping_replies/straddle.txt");

const FENCED_CALL: &str = include_str!("../../../tests/looping_replies/fenced_call.txt");

/// A list marker or a quote mark opens a fence, but a content line of an
/// open fence is not read as one: markdown or a diff shown in a fence has
/// lines such as `- ``` ` that must not close it.
#[test]
fn a_container_marker_in_an_open_fence_is_content() {
    let wait = "Waiting for the database to be ready to accept connections on port 5432\n";
    let diff = format!(
        "Here is the change:\n\n```diff\n 1. Start the stack:\n \n-   ```\n{}-   ```\n```\n\nThat tags the log block as text.\n",
        wait.repeat(20)
    );
    let shown = format!("```markdown\n- ```\n{}```\n\nDone.\n", wait.repeat(20));
    // A quoted fence is a fence, closed by a quoted marker.
    let quote = format!(
        "> ```\n{}> ```\n\nThe database never came up.\n",
        wait.repeat(30).replace("Waiting", "> Waiting")
    );
    for (what, reply) in [("a diff", diff), ("markdown", shown), ("a quote", quote)] {
        for step in [7, 1_000] {
            assert_eq!(loops_at(&reply, step), None, "{what}, pieces of {step}");
        }
        // The fence is closed where it should be: a loop after it is cut.
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        let closed = format!("{reply}\n{looping}");
        assert!(loops_at(&closed, 7).is_some(), "{what}, closed");
    }
}

/// A unit with one fence marker (an odd number of them) opens the fence
/// one copy and closes it the next; it takes the copies of a fence every
/// time, not every other.
#[test]
fn a_unit_with_one_fence_marker_takes_the_copies_of_a_fence_every_time() {
    let unit = "Let me try a different approach to this.\n```\n";
    let said = |copies: usize| format!("Intro.\n{}", unit.repeat(copies));
    for copies in [12, 13, 49] {
        assert_eq!(loops_at(&said(copies), 7), None, "{copies} copies");
    }
    assert!(loops_at(&said(50), 7).is_some());
}

const WAIT: &str = "Waiting for the database to be ready to accept connections on port 5432\n";

/// A continuation told to go on may restart the code block it was in, or
/// close it: a bare marker on its first line is read as a reopening, and
/// since it may be a close, everything after it takes the copies of a fence
/// (a long requested log is what meets the length limit).
#[test]
fn a_continuation_that_reopens_the_fence_does_not_close_it() {
    let prior = format!("Here is the full log:\n\n```\n{}", WAIT.repeat(30));
    let rest = format!(
        "```\n{}```\n\nThe database never came up.\n",
        WAIT.repeat(15)
    );
    let mut watch = RepeatWatch::after(&prior);
    assert_eq!(watch.feed(&rest), None);
    // Which it was is not known, so a loop after it takes fifty copies.
    let looping = format!("{PARAGRAPH}\n");
    assert_eq!(watch.feed(&looping.repeat(4)), None);
    assert!(watch.feed(&looping.repeat(60)).is_some());
    // Blank lines before the marker do not make it a closer either, and a
    // continuation that goes on with the log has no marker to read.
    let mut blank = RepeatWatch::after(&prior);
    assert_eq!(blank.feed(&format!("\n{rest}")), None);
    let mut plain = RepeatWatch::after(&prior);
    assert_eq!(plain.feed(&WAIT.repeat(15)), None);
    // A marker that is not the continuation's first line closes the fence.
    let mut later = RepeatWatch::after(&prior);
    assert!(later
        .feed(&format!("{WAIT}```\n{}", WAIT.repeat(14)))
        .is_some());
}

/// A quoted fence ends where the quote does, and a tool call's closing tag
/// with the fence glued to it closes its fence: the log after either is
/// fenced code of its own, not prose.
#[test]
fn a_fence_that_ends_with_its_quote_or_its_glued_call_is_closed() {
    let log = format!("```\n{}```\n\nDone.\n", WAIT.repeat(30));
    let quote = format!("You wrote:\n\n> ```\n> error: the build failed\n\nThe output:\n\n{log}");
    let call =
        format!("```\n<tool_call>\n{{\"name\": \"bash\"}}\n</tool_call>```\n\nOutput:\n\n{log}");
    for (what, reply) in [("a quote", quote), ("a glued call", call)] {
        assert_eq!(loops_at(&reply, 7), None, "{what}");
    }
}

/// Inline code at the start of a line is prose: a loop of such a line is
/// cut at three copies.
#[test]
fn a_line_that_starts_with_inline_code_is_prose() {
    let line = "```cargo test``` fails again, so I will rerun it with more logging enabled now.\n";
    assert!(loops_at(&line.repeat(3), 7).is_some());
}

/// The other reading of a continuation'"'"'s first bare marker: it closes the
/// fence the carried text ended in, and the model goes on to a fence of its
/// own, a log. Read as a reopening it would turn every later marker inside
/// out and cut that log; the rest of the stream is not read as prose.
#[test]
fn a_continuation_that_closes_the_fence_and_opens_another_is_not_cut() {
    let prior = "Here is the script:\n\n```sh\n#!/bin/sh\nset -eu\ndocker compose up -d db\n";
    let rest = format!(
        "```\n\nRun it and you will see:\n\n```\n{}```\n\nThe database never came up.\n",
        WAIT.repeat(30)
    );
    let mut watch = RepeatWatch::after(prior);
    assert_eq!(watch.feed(&rest), None);
}

/// The marker a continuation starts with may complete one the carried text
/// ended in the middle of, and the carried text may end in spaces.
#[test]
fn a_continuation_marker_is_read_as_a_marker_only_at_the_start_of_a_line() {
    let looping = format!("{PARAGRAPH}\n").repeat(4);
    // The marker is split by the length limit: it closes the fence.
    let prior = format!("Log:\n\n```\n{}``", WAIT.repeat(3));
    let mut split = RepeatWatch::after(&prior);
    assert!(split.feed(&format!("`\n\nThen:\n{looping}")).is_some());
    // The carried text ends in spaces: the line is still blank.
    let prior = format!("Here is the full log:\n\n```\n{}  ", WAIT.repeat(30));
    let mut spaced = RepeatWatch::after(&prior);
    let rest = format!(
        "```\n{}```\n\nThe database never came up.\n",
        WAIT.repeat(15)
    );
    assert_eq!(spaced.feed(&rest), None);
}

/// A quoted fence ends where its quote does, text or a blank line; a bare
/// marker is read as its close. A bullet that mentions fences opens none.
#[test]
fn a_fence_that_ends_with_its_quote_or_its_item_is_not_left_open() {
    let log = format!("```\n{}```\n\nDone.\n", WAIT.repeat(30));
    let quote = format!("> ```\n> error: the build failed\nThe output:\n{log}");
    let item =
        format!("- ``` starts a code block in markdown.\n- ~~~ also does.\n\nHere:\n\n{log}");
    for (what, reply) in [("a quote with text after", quote), ("bullets", item)] {
        assert_eq!(loops_at(&reply, 7), None, "{what}");
    }
    // A quoted fence sloppily closed by a bare marker, and quoted content
    // that has a list marker and a marker in it.
    let sloppy = format!(
        "> ```\n> x y z\n```\n\n{}",
        format!("{PARAGRAPH}\n").repeat(4)
    );
    assert!(loops_at(&sloppy, 7).is_some());
    let content = format!(
        "> ```\n> - ```\n{}> ```\n\nDone.\n",
        WAIT.repeat(30).replace("Waiting", "> Waiting")
    );
    assert_eq!(loops_at(&content, 7), None);
}

/// The fence that held a call is closed by a closing tag with a run of its
/// own length glued to it, not a shorter one; a quoted fence holding a call
/// is not ended by a blank line in it.
#[test]
fn a_fence_that_held_a_call_is_closed_by_a_run_as_long_as_its_own() {
    let looping = format!("{PARAGRAPH}\n").repeat(4);
    let shorter = format!("````\n<tool_call>\n{{}}\n</tool_call>```\n\n{looping}");
    assert_eq!(
        loops_at(&shorter, 7),
        None,
        "a shorter run does not close it"
    );
    let equal = shorter.replace("</tool_call>```", "</tool_call>````");
    assert!(loops_at(&equal, 7).is_some(), "an equal one does");
    let quoted = format!("> ```\n> <tool_call>\n\n> </tool_call>\n> ```\n\n{looping}");
    assert!(loops_at(&quoted, 7).is_some());
}

/// The length limit falls anywhere, a log line's end as likely as its
/// start: a continuation that restarts the fence on its next line is read
/// the same whether the carried text ended on a line or in the middle of
/// one (and whether the continuation adds to that line or only ends it).
#[test]
fn a_continuation_that_restarts_the_fence_after_a_partial_line_is_not_cut() {
    let head = "Here is the full log:\n\n```\n";
    let tail = format!(
        "```\n{}```\n\nThe database never came up.\n",
        WAIT.repeat(15)
    );
    let whole = format!("{head}{}", WAIT.repeat(30));
    // Cut before the newline of the last line; the continuation only ends it.
    let prior = whole.strip_suffix('\n').unwrap();
    let mut ends = RepeatWatch::after(prior);
    assert_eq!(ends.feed(&format!("\n{tail}")), None, "ends the line");
    // Cut inside the last line; the continuation finishes it.
    let (prior, finish) = whole.split_at(whole.len() - 12);
    let mut finishes = RepeatWatch::after(prior);
    assert_eq!(
        finishes.feed(&format!("{finish}{tail}")),
        None,
        "finishes it"
    );
    // The same, a line of the log between the carried text and the marker
    // is the model going on with the log, and the marker closes the fence.
    let mut goes_on = RepeatWatch::after(prior);
    let more = format!("{finish}{WAIT}{tail}");
    assert!(goes_on.feed(&more).is_some(), "a line in between");
}

/// Once a continuation'"'"'s first marker could have been a close, the rest of
/// the stream is not read as prose in or out of a fence: not a loop of
/// copies of a unit on one unended line either.
#[test]
fn after_an_ambiguous_marker_an_unended_line_takes_a_fences_copies() {
    let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect. ";
    let mut watch = RepeatWatch::after("```sh\nrun it\n");
    assert_eq!(watch.feed("```\n\nThe log:\n\n```\n"), None);
    assert_eq!(watch.feed(&sentence.repeat(10)), None);
    let mut plain = RepeatWatch::after("Intro.\n");
    assert!(plain.feed(&sentence.repeat(10)).is_some());
}

/// A quoted fence whose info string has a space opens: only a list item's
/// line that says prose after its marker does not.
#[test]
fn a_quoted_fence_with_an_info_string_of_two_words_is_a_fence() {
    let quote = format!(
        "> ```text title=run.log\n{}> ```\n\nDone.\n",
        WAIT.repeat(30).replace("Waiting", "> Waiting")
    );
    assert_eq!(loops_at(&quote, 7), None);
}

/// A tool call written as text inside a fence carries a file's lines,
/// which may repeat, and fences of its own: the fenced block is not
/// watched until it closes after the call has, and the watch is back then.
#[test]
fn a_tool_call_written_in_a_fence_is_not_watched() {
    assert_eq!(FENCED_CALL.matches("Remember to bump").count(), 56);
    // Outside the stand-down the repeated lines are a loop (fifty-six
    // two-line copies in a fence), and the fixture holds fences that
    // would end it early.
    let body = FENCED_CALL
        .split("</parameter>\n</function>")
        .next()
        .unwrap();
    assert!(loops_at(
        &format!("```\n{}", &body[body.find("Remember").unwrap()..]),
        7
    )
    .is_some());
    assert_eq!(loops_at(FENCED_CALL, 7), None);
    let looping = format!("{PARAGRAPH}\n").repeat(4);
    let after = format!("{FENCED_CALL}{looping}");
    assert!(loops_at(&after, 7).is_some(), "the watch is back");
}

// The false positives a review of the rule found: a cut that is wrong costs a
// legitimate reply (inside a fence, the rest of it), so each is pinned.

/// A fence closes only on a bare marker of its own character and at least
/// its own length: a `~~~` block holds a backtick fence, a four-backtick
/// block a three-backtick one, and what is said three times inside is
/// still inside.
#[test]
fn a_fence_is_closed_only_by_its_own_kind_of_marker() {
    let tilde = format!("~~~\n```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n~~~\n");
    let longer = format!(
        "````markdown\n```rust\nfn a() {{}}\n```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n````\n"
    );
    let nested = format!("~~~\n```\nx\n```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n~~~\n");
    for (what, reply) in [
        ("a backtick marker in a tilde fence", tilde),
        ("a three-backtick block in a four-backtick fence", longer),
        ("a block closed inside a tilde fence", nested),
    ] {
        assert_eq!(loops_at(&reply, 7), None, "{what}");
    }
    // The reply goes on after the fence closes, and is read right: a loop
    // after it is a loop, and so is one after a longer closing marker.
    let looping = format!("{PARAGRAPH}\n").repeat(4);
    for (what, fence) in [
        ("tilde", "~~~\n```\nx\n```\n~~~\n"),
        ("longer", "````markdown\n```rust\nx\n```\n`````\n"),
    ] {
        let reply = format!("{fence}{looping}");
        assert!(loops_at(&reply, 7).is_some(), "{what}");
    }
}

/// A marker with an info string is content of the open fence; it does
/// not close it.
#[test]
fn a_marker_with_an_info_string_does_not_close_a_fence() {
    let reply = format!("```\n```rust\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n```\n");
    assert_eq!(loops_at(&reply, 7), None);
}

/// Backticks that open and close on one line are inline code, not a fence
/// that would hide a loop after it.
#[test]
fn inline_code_at_the_start_of_a_line_does_not_open_a_fence() {
    let looping = format!("{PARAGRAPH}\n").repeat(4);
    let reply = format!("```inline``` is how it is written.\n{looping}");
    assert!(loops_at(&reply, 7).is_some());
}

/// Output the person asked for repeats a line for good reasons, and the
/// analysis after it must not be lost to a cut inside the fence.
#[test]
fn a_requested_log_or_list_in_a_fence_is_not_cut() {
    let wait = "Waiting for the database to be ready to accept connections on port 5432\n";
    let log = format!(
        "Here is the output:\n\n```\n{}```\n\nThe database never came up.\n",
        wait.repeat(30)
    );
    let entry = "    \"Lorem ipsum dolor sit amet, consectetur\",\n";
    let list = format!(
        "```python\nWORDS = [\n{}]\n```\n\nThat is thirty entries.\n",
        entry.repeat(30)
    );
    for (what, reply) in [("a log", log), ("a list", list)] {
        for step in [7, 1_000] {
            assert_eq!(loops_at(&reply, step), None, "{what}, pieces of {step}");
        }
    }
}

/// The start of session 1ead766d's looping thought, as the trace kept it.
const FISHY: &str = "Let me think about what \"fishy\" patterns to look for:\n\
        - `eval`, `eval_command`, `eval_string`\n- `Command::new` with shell\n\
        - `unsafe` blocks\n- `process::Command`\n- `system()`\n";

/// Session 1ead766d's model thought ``- `eval` `` again and again until
/// the length limit: one name is too few words for a block of prose, but
/// a hundred copies back to back are a loop, and what is kept has the
/// bullet once. Two such bullets taking turns are one block.
#[test]
fn a_bullet_of_one_name_said_a_hundred_times_is_a_loop() {
    let looped = format!("{FISHY}{}", "- `eval`\n".repeat(2_000));
    assert_eq!(kept_of(&looped), format!("{FISHY}- `eval`\n"));
    let said = |unit: &str, copies: usize| format!("{FISHY}{}", unit.repeat(copies));
    for unit in ["- `eval`\n", "- `eval`\n- `exec`\n", "}\n", "---\n\n"] {
        assert_eq!(loops_at(&said(unit, LIGHT_COPIES - 1), 7), None, "{unit:?}");
        assert!(loops_at(&said(unit, LIGHT_COPIES), 7).is_some(), "{unit:?}");
    }
    // A fixture's row in a fence takes a thousand.
    let fixture = |copies: usize| {
        format!(
            "```rust\nconst ZEROS: [u8; 512] = [\n{}",
            "    0,\n".repeat(copies)
        )
    };
    assert_eq!(loops_at(&fixture(LIGHT_COPIES_IN_FENCE - 1), 7), None);
    assert!(loops_at(&fixture(LIGHT_COPIES_IN_FENCE), 7).is_some());
}

/// Light lines that repeat for good reasons are left alone: a table of
/// empty rows, the braces that close deeply nested code (in a fence or
/// not), a test run's output for many crates, a list of one item asked
/// for thirty times, a lookup table of zeros (512 of them one to a line).
#[test]
fn light_lines_that_repeat_for_good_reasons_are_not_a_loop() {
    let table = format!("| Day | Hours |\n|---|---|\n{}", "|  |  |\n".repeat(300));
    use std::fmt::Write as _;
    let mut closing = String::new();
    for depth in (0..80).rev() {
        let _ = writeln!(closing, "{}}}", "    ".repeat(depth));
    }
    let fenced_closing = format!("```rust\n{closing}```\n");
    let mut crates = String::new();
    for n in 0..150 {
        let _ = write!(
            crates,
            "     Running unittests src/lib.rs (target/debug/deps/crate_{n}-0123abcd)\n\n\
                 running 0 tests\n\n\
                 test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n"
        );
    }
    let fenced_crates = format!("```\n{crates}```\n");
    let dots = format!("```\n{}```\n", ".\n".repeat(400));
    let refrain = "- one item\n".repeat(LIGHT_COPIES - 1);
    let zeros = format!(
        "```\n{}```\n",
        "0 0 0 0\n".repeat(LIGHT_COPIES_IN_FENCE - 1)
    );
    // A lookup table of 512 entries, one to a line.
    let table_512 = format!(
        "```rust\nconst ZEROS: [u8; 512] = [\n{}];\n```\n",
        "    0,\n".repeat(512)
    );
    for (what, reply) in [
        ("a table of empty rows", table),
        ("closing braces", closing),
        ("closing braces in a fence", fenced_closing),
        ("a test run", crates),
        ("a test run in a fence", fenced_crates),
        ("dots in a fence", dots),
        ("a refrain", refrain),
        ("zeros in a fence", zeros),
        ("a table of 512 zeros, one to a line", table_512),
    ] {
        assert_eq!(loops_at(&reply, 7), None, "{what}");
    }
}

/// A short line said again and again takes the copies of a light block,
/// whatever the blank lines between its copies: the blank lines are not lines
/// of a block, so a line said twice and then a blank, twelve times over, is
/// the line said twelve times (it fired at the twelfth copy, the sixth pair,
/// and not at the twelfth pair, when a blank line was a line of the block).
#[test]
fn a_short_line_needs_twelve_copies_however_the_blank_lines_fall_between() {
    let line = "Retrying the connection to the server.\n";
    // The line `copies` times, a blank line after every `every` of them.
    let said = |copies: usize, every: usize| {
        let mut reply = String::from("Intro.\n");
        for copy in 1..=copies {
            reply.push_str(line);
            if copy % every == 0 {
                reply.push('\n');
            }
        }
        reply
    };
    for every in [1, 2, 3] {
        assert_eq!(
            loops_at(&said(11, every), 7),
            None,
            "11, a blank every {every}"
        );
        assert!(
            loops_at(&said(12, every), 7).is_some(),
            "12, a blank every {every}"
        );
    }
    // Two lines, and a blank, say the line twice a block: six blocks, not twelve.
    assert_eq!(loops_at(&said(10, 2), 7), None);
}

/// The same code block three times running (a snippet shown for three
/// shells, a command in three steps) is not a loop: the fence's own
/// lines at the block's edges do not make it prose. Fifty copies are one, and
/// what is kept is the first copy with the blank line after it (the blank
/// line is no line of the block, so the block's second copy begins after it).
#[test]
fn identical_short_code_blocks_in_a_row_are_not_a_loop() {
    let block =
        "```sh\ncargo build --release --all-features\ncargo test --workspace --no-fail-fast\n```\n\n";
    let said = |copies: usize| format!("Run these:\n\n{}", block.repeat(copies));
    for copies in [3, 12, 49] {
        assert_eq!(loops_at(&said(copies), 7), None, "{copies} copies");
    }
    let fifty = said(50);
    assert_eq!(kept_of(&fifty), format!("Run these:\n\n{block}"));
}

/// A line of nothing but spaces is not even searched for a unit (its unit
/// says nothing, and a long one would cost a search every few bytes); a
/// run of it long enough is cut by the blank-run rule instead, which
/// costs nothing to keep.
#[test]
fn a_line_of_spaces_is_never_searched() {
    let mut watch = RepeatWatch::default();
    for _ in 0..10 {
        assert_eq!(watch.feed(&" ".repeat(MAX_BLANK_RUN / 10)), None);
    }
    assert_eq!(watch.next_search, 0, "no search was made");
    assert_eq!(
        watch.feed(&" ".repeat(MAX_BLANK_RUN)),
        Some(0),
        "the run is cut"
    );
    // The same length of text is searched.
    let mut text = RepeatWatch::default();
    assert_eq!(text.feed(&"ab ".repeat(2_000)), None);
    assert!(text.next_search > 0);
}

/// A loop whose copies straddle a length-limit continuation is seen by a
/// watch primed with the text before it, and the cut falls where it would
/// have in one stream.
#[test]
fn copies_that_straddle_a_continuation_are_one_loop() {
    let copy = "Entries are evicted in the order they were written, oldest first, once the cache is full.\n\n";
    let two = STRADDLE.find(copy).expect("a copy") + 2 * copy.len();
    let (prior, rest) = STRADDLE.split_at(two);
    let whole = loops_at(STRADDLE, STRADDLE.len()).expect("a loop in one stream");
    let mut watch = RepeatWatch::after(prior);
    let keep = watch.feed(rest).expect("a loop across the two");
    assert_eq!(keep, whole);
    assert!(keep < prior.len(), "it began in the earlier text");
    assert_eq!(&STRADDLE[..keep].matches(copy.trim_end()).count(), &1);
    // Unprimed, the continuation's first copy is the first the watch sees.
    let mut cold = RepeatWatch::default();
    assert_eq!(cold.feed(&rest[..copy.len()]), None);
}

/// Text before a continuation that is not a block coming round with the
/// continuation is not a loop.
#[test]
fn a_continuation_that_does_not_repeat_the_text_before_it_is_not_a_loop() {
    let copy = "Entries are evicted in the order they were written, oldest first, once the cache is full.\n\n";
    let prior = format!("Intro.\n\n{copy}");
    let mut watch = RepeatWatch::after(&prior);
    assert_eq!(watch.feed(copy), None, "twice is not a loop");
    assert_eq!(
        watch.feed("And that is all there is to say about it.\n"),
        None
    );
    // Mid-line: the prior text ends in the middle of a sentence and the
    // continuation finishes it.
    let mut split =
        RepeatWatch::after("The cache is keyed on the request hash, so two requests with");
    assert_eq!(split.feed(" the same body share an entry.\n"), None);
}
