//! Repetition tests of the holes the watch had and no longer has, and of the
//! look-alikes each fix has to leave alone: blank lines that change between
//! copies, punctuation that flips and case and markers that do not, a block of many lines, an unended
//! line that opens with a backtick or a bracket, a loop after a tool call
//! written as text, and a call that never closes.

use super::loops::{OTHER, SHORT_LINES};
use super::*;

/// The sizes of piece the reply is fed in, besides the whole of it.
const PIECES: [usize; 4] = [1, 3, 7, 64];

/// Where `reply` becomes a loop, the same in pieces of every size and whole:
/// the bytes of it kept.
fn caught(reply: &str) -> usize {
    let whole = loops_at(reply, reply.len()).expect("a loop");
    for step in PIECES {
        assert_eq!(loops_at(reply, step), Some(whole), "pieces of {step}");
    }
    whole
}

/// The reply is not a loop in pieces of any size, nor whole.
fn spared(reply: &str) {
    assert_eq!(loops_at(reply, reply.len()), None, "whole");
    for step in PIECES {
        assert_eq!(loops_at(reply, step), None, "pieces of {step}");
    }
}

/// The parts, one after the other.
fn joined(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().fold(String::new(), |mut text, part| {
        text.push_str(&part);
        text
    })
}

/// Lines that say something different each, in a file of 8 KB and more.
fn filler() -> String {
    joined((0..160).map(|at| {
        format!("Line {at} of the file, which says something different from the rest.\n")
    }))
}

/// `block` said once per entry of `gaps`, with that many line breaks after
/// it (so `gaps` is how the blank lines jitter), after `lead`.
fn jittered(lead: &str, block: &str, gaps: &[usize]) -> String {
    let mut reply = lead.to_string();
    for gap in gaps {
        reply.push_str(block);
        reply.push_str(&"\n".repeat(*gap));
    }
    reply
}

/// Long lines whose copies have a different number of blank lines between
/// them, with no pattern: found by the third copy, and kept up to the second.
#[test]
fn long_lines_with_jittered_blank_lines_are_a_loop_by_the_third_copy() {
    let block = format!("{PARAGRAPH}\n{OTHER}");
    let lead = "Here is the answer.\n\n";
    for gaps in [[1, 3, 2], [4, 1, 7], [2, 2, 1], [1, 6, 1]] {
        let reply = jittered(lead, &block, &gaps);
        let keep = caught(&reply);
        // The cut is where the second copy begins: after the first copy and
        // the blank lines that follow it.
        let first = jittered(lead, &block, &gaps[..1]);
        assert_eq!(&reply[..keep], first, "{gaps:?}");
        let two = jittered(lead, &block, &gaps[..2]);
        spared(&format!("{two}Something else.\n"));
    }
    // One paragraph, copies four to eleven lines apart with nothing else.
    let paragraphs = jittered("", PARAGRAPH, &[2, 5, 1, 9, 3]);
    caught(&paragraphs);
}

/// Short lines that say sixty characters together, with blank lines between
/// the copies and between the lines that change from copy to copy: found by
/// the third copy.
#[test]
fn short_lines_with_jittered_blank_lines_are_a_loop_by_the_third_copy() {
    let lines = [
        "Let me check the lockfile first.",
        "The versions there may not match the manifest.",
        "Then I will run the build again and compare.",
    ];
    let breaks = [[1, 2, 1], [3, 1, 2], [2, 4, 1], [1, 1, 5]];
    let copy = |gaps: [usize; 3]| {
        joined(
            lines
                .iter()
                .zip(gaps)
                .map(|(line, gap)| format!("{line}{}", "\n".repeat(gap))),
        )
    };
    let lead = "I looked into why the build fails.\n\n";
    let three = format!(
        "{lead}{}{}{}",
        copy(breaks[0]),
        copy(breaks[1]),
        copy(breaks[2])
    );
    let keep = caught(&three);
    assert_eq!(&three[..keep], format!("{lead}{}", copy(breaks[0])));
    let two = format!("{lead}{}{}", copy(breaks[0]), copy(breaks[1]));
    spared(&two);
    spared(&format!("{two}Done.\n"));
    // The fixture of the shape, with its blank lines taken out and put back
    // between other lines.
    let jittered = joined(
        SHORT_LINES
            .lines()
            .enumerate()
            .map(|(at, line)| format!("{line}{}", "\n".repeat(1 + at * 7 % 4))),
    );
    caught(&jittered);
}

/// The copies of a loop that say it with other punctuation at the edge of a
/// word (a sentence mark, quotes) are the same lines. Digits are not folded.
#[test]
fn punctuation_that_flips_does_not_hide_a_loop() {
    let stopped = PARAGRAPH.replace(',', "").replace('.', "!");
    let quoted = format!("\"{PARAGRAPH}\"");
    let bare = PARAGRAPH.trim_end_matches('.');
    for (first, second, third) in [
        (PARAGRAPH, stopped.as_str(), bare),
        (PARAGRAPH, quoted.as_str(), stopped.as_str()),
        (bare, PARAGRAPH, quoted.as_str()),
    ] {
        let reply = format!("Intro.\n\n{first}\n\n{second}\n{third}\n\n");
        let keep = caught(&reply);
        assert_eq!(&reply[..keep], format!("Intro.\n\n{first}\n\n"));
    }
    // Short lines too, in a block: "Let me check." / "Let me check!" / "Let me check".
    let block = |mark: &str| {
        format!(
            "Let me check the lockfile first{mark}\nThe versions there may not match the manifest{mark}\nThen I will run the build again and compare{mark}\n"
        )
    };
    caught(&format!("{}{}{}", block("."), block("!"), block("")));
    caught(&format!("{}{}{}", block(","), block("?"), block(".")));
    // A digit is not punctuation: lines that differ in one are other lines.
    let counting = joined((1..=9).map(|step| {
        format!("Step {step}: the retry budget is read when a turn starts, so it holds until the next one.\n")
    }));
    spared(&counting);
}

/// Case and the markers of markdown and code are said, not spelling: lines
/// that differ in them may mean different things (a file name, a header, a
/// keyword, an optional field), and a cut of a reply cannot be retried.
#[test]
fn lines_that_differ_in_case_or_a_marker_are_not_copies_of_one_another() {
    // `variants` of one line, each said once and the three said twice over.
    let lists = |variants: [String; 3]| {
        let once = joined(variants.iter().map(|line| format!("{line}\n")));
        (once.clone(), format!("{once}{once}"))
    };
    let cases: Vec<(&str, [String; 3])> = vec![
        ("file names", ["Config.toml", "config.toml", "CONFIG.TOML"].map(|name| {
            format!("- `{name}` resolves to the same file on a case-insensitive file system")
        })),
        ("headers", ["Content-Type:", "content-type:", "CONTENT-TYPE:"].map(|name| {
            format!("{name} application/json; charset=utf-8 (sent by the browser client)")
        })),
        ("Self", ["Self", "self", "SELF"].map(|name| {
            format!("- `{name}` is used in the impl block to name the type that the methods are defined on")
        })),
        ("optional fields", ["name?:", "name:", "name!:"].map(|name| {
            format!("  {name} string; // the display name shown in the list and in the window title")
        })),
        ("emphasis", ["*emphasis*", "_emphasis_", "**emphasis**"].map(|name| {
            format!("- {name} renders as italic text in every markdown renderer we tested so far")
        })),
        ("grep summaries", ["Config", "config", "CONFIG"].map(|name| {
            format!("- {name} appears in src/settings/load.rs, src/settings/merge.rs and the tests")
        })),
        ("status lines", ["PASS", "pass", "Pass"].map(|name| {
            format!("{name}: the integration tests for the provider layer and the stream reader")
        })),
    ];
    for (_, variants) in cases {
        let (once, twice) = lists(variants);
        for lead in ["", "Here is what I found:\n\n"] {
            spared(&format!("{lead}{once}"));
            spared(&format!("{lead}{twice}"));
        }
    }
    // A paragraph said in three cases is three lines, not one said three times.
    let (upper, lower) = (PARAGRAPH.to_uppercase(), PARAGRAPH.to_lowercase());
    spared(&format!("{PARAGRAPH}\n{upper}\n{lower}\n"));
    // The same line, as said, three times is a loop whatever the case it has.
    caught(&format!("{upper}\n").repeat(3));
}

/// Known blind spot, left as it is: copies whose list marker changes (`-`,
/// `*`, `1.`) are different lines, since the marker is a word of the line.
#[test]
fn known_blind_spot_copies_whose_list_marker_changes_are_spared() {
    let said = "Check that the retry budget is read when the turn starts, not when it is built.";
    spared(&format!("- {said}\n* {said}\n1. {said}\n"));
    spared(&format!(
        "Plan:\n\n- {said}\n\n* {said}\n\n1. {said}\n\n2. {said}\n"
    ));
    // A block of three lines, its marker changing with each copy.
    let rest = [
        "Check that the retry budget is read when the turn starts.",
        "Then compare it with the budget the settings file says.",
        "Last, say which of the two the run is really using now.",
    ];
    let copy = |marker: &str| joined(rest.iter().map(|line| format!("{marker} {line}\n")));
    spared(&format!("{}{}{}", copy("-"), copy("*"), copy("+")));
    // The control: with the marker unchanged, three copies are a loop.
    caught(&format!("{}{}{}", copy("-"), copy("-"), copy("-")));
    caught(&format!("- {said}\n").repeat(3));
}

/// A block of more than 24 lines, under 4 KB, said three times is a loop. A
/// block that says more than 4 KB in short lines is not read.
#[test]
fn a_block_of_more_than_24_lines_and_under_4_kb_is_a_loop() {
    // Distinct lines of a few words each; `tail` makes them longer.
    let block = |lines: usize, tail: &str| {
        joined((0..lines).map(|at| format!("Item {at}: check it{tail}\n")))
    };
    // Thirty short lines, about 600 bytes: three copies.
    let thirty = block(30, "");
    assert!(thirty.len() < MAX_BLOCK_BYTES);
    let reply = format!("Checklist:\n{}", thirty.repeat(3));
    let keep = caught(&reply);
    assert_eq!(&reply[..keep], format!("Checklist:\n{thirty}"));
    spared(&format!("Checklist:\n{}", thirty.repeat(2)));
    // Many lines: 190 of 19 bytes, 3.6 KB.
    let most = block(190, "");
    assert!(most.len() < MAX_BLOCK_BYTES, "{}", most.len());
    caught(&most.repeat(3));
    // Past 4 KB the block is not read (its lines are not long enough to be a
    // paragraph's), whatever the copies.
    let long = block(120, ", and then note what it says");
    assert!(long.len() > MAX_BLOCK_BYTES);
    assert!(long.lines().all(|line| solid_chars(line) < MIN_LINE_CHARS));
    spared(&long.repeat(5));
}

/// A line that never ends and opens with a backtick, a bracket or a tilde is
/// searched like any other, unless it is JSON.
#[test]
fn an_unended_line_that_opens_with_a_backtick_or_a_bracket_is_a_loop() {
    let sentence = "the retry budget is read from the session settings when a turn starts, so it holds until the next one. ";
    for opener in ["`", "[", "~", "`Note: ", "[Note: ", "{Note: ", "~~~ "] {
        let reply = format!("{opener}{}", sentence.repeat(7));
        let keep = caught(&reply);
        assert!(keep < reply.len() / 2, "{opener:?}: {keep}");
        assert!(reply[..keep].matches("the retry budget").count() <= 2);
    }
    // After a lead line, and four copies are not a loop.
    caught(&format!("Intro.\n`{}", sentence.repeat(6)));
    spared(&format!("`{}", sentence.repeat(4)));
}

/// What really is JSON is not searched: a minified array of five equal
/// objects, an object holding one, a call written as JSON text. A line that
/// only opens with a bracket, and says a word outside a string, is not.
#[test]
fn a_line_that_really_is_json_is_not_searched() {
    let object = r#"{"name": "the same record, repeated here as it was", "kind": "plain", "size": -12.5e3, "ok": true, "next": null}"#;
    let array = |copies: usize| format!("[{}]", vec![object; copies].join(","));
    for copies in [5, 6, 40] {
        spared(&array(copies));
        // Still streaming: the line is cut off anywhere in it.
        let text = array(copies);
        spared(&text[..text.len() - 7]);
        spared(&text[..text.len() / 2]);
    }
    let holder = format!(r#"{{"records": {}, "after": "x"}}"#, array(8));
    spared(&holder);
    spared(&format!("  {}", array(9)));
    // The same bracket, with a word of prose in it, is a loop.
    let prose = format!("[{}]", [object; 9].join(", and then "));
    assert!(loops_at(&prose, 7).is_some());
    // The control: not JSON, the same six objects are searched and cut, so the
    // cases above test the exemption.
    caught(&format!("x{}", array(6)));
    // The floats that the encoders of Python and JavaScript write are JSON.
    let floats = r#"{"id": "worker", "score": NaN, "limit": Infinity, "floor": -Infinity, "message": "no restarts in the last hour"}"#;
    spared(&format!("[{}]", [floats; 8].join(",")));
}

/// Data that opens with a bracket and is not strict JSON is searched like
/// prose: a Python repr of equal records is cut once five copies have been
/// said (the search runs every 16 bytes, so the sixth has begun).
#[test]
fn a_python_repr_of_equal_records_is_cut_at_the_fifth_copy() {
    let record = "{'id': 'worker', 'status': 'ready', 'restarts': 0, 'ok': True, 'err': None}";
    let said = |copies: usize| format!("[{}, {}", vec![record; copies].join(", "), &record[..20]);
    spared(&said(4));
    let reply = said(5);
    let keep = caught(&reply);
    assert_eq!(&reply[..keep], format!("[{record}, "));
}

/// The test of what is JSON, on its own.
#[test]
fn a_json_prefix_is_told_from_text_that_opens_with_a_bracket() {
    let json = |text: &str| {
        let mut line = JsonLine::default();
        text.chars().for_each(|ch| line.feed(ch));
        line.is_json()
    };
    for text in [
        "[",
        "{",
        r#"{"a": [1, 2.5, -3e+2, true, false, null], "b": "x \" y"#,
        "[1, 2, tr",
        "[nul",
        r#"[{"a":{"b":[]}},{}]"#,
        r#"{"a": "}]"#,
        "  [ ]  ",
        "[NaN, Infinity, -Infinity, -Infin",
        "[Na",
    ] {
        assert!(json(text), "{text:?}");
    }
    for text in [
        "",
        "   ",
        "Let me think",
        "[Let me think about this again.",
        "{Let me think}",
        "[1, 2] and then",
        "[1, 2][3]",
        "[1, 2}",
        "]",
        r#"{"a": truee}"#,
        "[tru e]",
        &"[".repeat(65),
        "[1, 2,, 3] x",
        "[nan]",
        "[NaNa]",
        "[-Inf, 1]",
        ",",
    ] {
        assert!(!json(text), "{text:?}");
    }
}

/// A call written as text is left alone until its closing tag, and the
/// reply is read again after it: a loop that follows is a loop.
#[test]
fn a_loop_after_a_closed_tool_call_written_as_text_is_cut() {
    let body = format!("{PARAGRAPH}\n").repeat(4);
    let looping = format!("{OTHER}\n\n{PARAGRAPH}\n\n").repeat(4);
    let calls = [
        format!("<function=write_file>\n<parameter=content>\n{body}</parameter>\n</function>\n"),
        format!("<tool_call>\n{{\"name\": \"write_file\", \"arguments\": {{\"content\": \"{body}\"}}}}\n</tool_call>\n"),
        "<tool_call>{\"name\": \"x\"}</tool_call>\n".to_string(),
        format!("<tool_call>\n<function=write_file>\n<parameter=content>\n{body}</parameter>\n</function>\n</tool_call>\n"),
        format!("<FUNCTION=write_file>\n{body}</FUNCTION>  \n"),
    ];
    for call in &calls {
        let reply = format!("Writing it.\n{call}Done, now the rest.\n{looping}");
        let keep = caught(&reply);
        assert!(keep > reply.find("Done").unwrap(), "{call}");
        // The same call and no loop after it: not cut.
        spared(&format!(
            "Writing it.\n{call}Done, now the rest.\n{OTHER}\n"
        ));
    }
}

/// A line that says the closing tag in passing does not close the call, and a
/// call is not read as one block with the prose before and after it: lines
/// said before a call and after it are not copies of one block.
#[test]
fn a_call_is_closed_by_its_tag_at_the_end_of_a_line_and_splits_the_lines() {
    let open = "<function=write_file>\n<parameter=content>\n";
    let mention = "Close it with </function> when the body ends, as above.\n";
    let tail = format!("{PARAGRAPH}\n").repeat(5);
    // Still a call: the lines after the mention are the file's.
    spared(&format!("{open}{mention}{tail}"));
    // The same text prose, after a real close: a loop.
    assert!(loops_at(&format!("{open}x</parameter>\n</function>\n{tail}"), 7).is_some());
    // The paragraph said before a call, between two calls and after: three
    // copies with calls between them are not a block coming round.
    let call = "<function=run>\n<parameter=command>ls</parameter>\n</function>\n";
    spared(&format!(
        "{PARAGRAPH}\n{call}{PARAGRAPH}\n{call}{PARAGRAPH}\n{call}"
    ));
    spared(&format!(
        "{PARAGRAPH}\n{call}{PARAGRAPH}\n{call}{PARAGRAPH}\n"
    ));
}

/// A call closes at the line that ends with its closing tag only when no
/// parameter is open: a file line that ends with `</function>` is the file's
/// (the tool recovery reads a parameter's value up to `</parameter>`). The
/// same in a fence and out of one, and the loop after the real close is cut.
#[test]
fn a_closing_tag_that_ends_a_line_of_a_parameter_does_not_close_the_call() {
    let same = format!("{PARAGRAPH}\n").repeat(4);
    let call = format!(
        "<function=write_file>\n<parameter=path>docs/tools.md</parameter>\n<parameter=content>\nA call ends with </function>\n{same}</parameter>\n</function>\n"
    );
    let tool_call = format!("<tool_call>\n{call}</tool_call>\n");
    let looping = format!("{OTHER}\n\n{PARAGRAPH}\n\n").repeat(4);
    for (what, call) in [
        ("bare", call.clone()),
        ("in a fence", format!("```\n{call}```\n")),
        (
            "in a fence, glued",
            format!("```\n{}```\n", call.trim_end()),
        ),
        ("in tool_call tags", tool_call),
    ] {
        spared(&call);
        spared(&format!(
            "Writing it.\n{call}Done, now the rest.\n{OTHER}\n"
        ));
        let reply = format!("Writing it.\n{call}Done, now the rest.\n{looping}");
        let keep = caught(&reply);
        assert!(keep > reply.find("Done").unwrap(), "{what}");
    }
    // Close the call by its tag and the lines after it are read.
    let closed = call.replacen("A call ends with </function>\n", "A call ends here.\n", 1);
    assert!(loops_at(&format!("{closed}{same}"), 7).is_some());
    // A parameter closed on the line of its last value, then the call.
    let one = "<function=run>\n<parameter=command>ls</parameter></function>\n";
    assert!(loops_at(&format!("{one}{same}"), 7).is_some());
    // A stray `</parameter>` does not take the call below closed.
    assert!(loops_at(
        &format!("<function=run>\n</parameter>\n</function>\n{same}"),
        7
    )
    .is_some());
}

/// A call in a fence leaves a line of its own where it closed, as one out of
/// a fence does: the same lead said before each of three calls that write
/// different files is not a paragraph said three times.
#[test]
fn calls_in_a_fence_each_leave_a_line_where_they_closed() {
    let lead = "Now I will write the next file of the module with the changes we agreed on.\n";
    assert!(solid_chars(lead) >= MIN_LINE_CHARS);
    let call = |path: &str, close: &str| {
        format!(
            "{lead}```\n<function=write_file>\n<parameter=path>{path}</parameter>\n<parameter=content>\n{path} body\n</parameter>\n</function>{close}"
        )
    };
    for close in ["\n```\n", "```\n"] {
        spared(&joined(
            ["a.rs", "b.rs", "c.rs"].map(|path| call(path, close)),
        ));
    }
}

/// The body of a call written as text may hold three equal long lines, and
/// more: a file of repeated lines, open past 8 KB or closed.
#[test]
fn a_tool_call_whose_file_has_three_equal_long_lines_is_not_cut() {
    let same = format!("{PARAGRAPH}\n").repeat(3);
    let filler = filler();
    assert!(filler.len() > CALL_BYTES);
    let open = "<function=write_file>\n<parameter=content>\n";
    // Closed: the three lines are the call's.
    spared(&format!("{open}{same}</parameter>\n</function>\n"));
    spared(&format!("{open}{filler}{same}</parameter>\n</function>\n"));
    // Open past 8 KB, and still open: read as a fence is, which wants fifty.
    spared(&format!("{open}{filler}{same}"));
    spared(&format!(
        "{open}{filler}{}",
        format!("{PARAGRAPH}\n").repeat(49)
    ));
    spared(&format!(
        "```\n{open}{filler}{}",
        format!("{PARAGRAPH}\n").repeat(49)
    ));
    // And a call that ran on for 8 KB with no end is a loop at fifty copies.
    let fifty = format!("{open}{filler}{}", format!("{PARAGRAPH}\n").repeat(50));
    caught(&fifty);
    // A short block repeated in it needs a fence's copies too.
    spared(&format!("{open}{filler}{}", SHORT_LINES.repeat(5)));
    // The same body in a tool call whose JSON is on one line is as before.
    let one_line = format!(
        r#"<tool_call>{{"name": "w", "arguments": {{"content": "{}"}}}}</tool_call>"#,
        "same long line of the file, said again, \\n".repeat(30)
    );
    spared(&one_line);
}

/// The unended line inside a call that has gone on past 8 KB is searched with
/// a fence's copies: fifty, not five.
#[test]
fn an_unended_line_in_a_call_that_never_closes_takes_a_fences_copies() {
    let sentence = "the retry budget is read from the session settings when a turn starts, so it holds until the next one. ";
    let filler = filler();
    let open = format!("<function=write_file>\n<parameter=content>\n{filler}");
    spared(&format!("{open}{}", sentence.repeat(49)));
    // (The search runs every 16 bytes, so the line goes on a little.)
    caught(&format!(
        "{open}{}the retry budget is read",
        sentence.repeat(50)
    ));
    // Before 8 KB it is the call's argument whatever it says.
    spared(&format!("<function=write_file>\n{}", sentence.repeat(70)));
}

/// What the report says of a watch: a call that has closed is no longer
/// switched off, and neither is one that went past 8 KB.
#[test]
fn the_view_of_a_call_says_off_only_while_the_watch_is_off() {
    let open = "Plan.\n<function=write>\nbody\n";
    assert!(watched_view(open).off.is_some());
    assert_eq!(watched_view(&format!("{open}</function>\n")).off, None);
    let long = format!(
        "{open}{}",
        joined((0..500).map(|at| format!("a line of the file, number {at}\n")))
    );
    assert!(long.len() > CALL_BYTES);
    assert_eq!(watched_view(&long).off, None, "read as a fence is");
    assert!(watched_view(&long).in_fence, "and said so");
    assert!(!watched_view(&format!("{open}</function>\n")).in_fence);
}

fn watched_view(reply: &str) -> WatchView {
    let mut watch = RepeatWatch::default();
    assert_eq!(watch.feed(reply), None);
    watch.view()
}
