use super::*;

/// A cause reads as a sentence, whatever case and stop the message came in.
#[test]
fn a_cause_is_a_sentence() {
    assert_eq!(
        sentence("it said \"x\" but made no tool call"),
        "It said \"x\" but made no tool call."
    );
    assert_eq!(sentence("  Already one.  "), "Already one.");
    assert_eq!(sentence("really?"), "Really?");
    assert_eq!(sentence(""), "");
    // A mixed-case first word is a name and keeps its spelling.
    assert_eq!(
        sentence("oMLX prefill memory guard rejected this prompt"),
        "oMLX prefill memory guard rejected this prompt."
    );
    assert_eq!(sentence("iOS build failed"), "iOS build failed.");
}

/// A long cause wraps under the title's words, never under its glyph, and
/// every row stays inside the right margin.
#[test]
fn a_long_cause_wraps_under_the_title() {
    let message = "model: request: error sending request for url \
                   (http://localhost:8000/v1/chat/completions): connection refused";
    let lines = render_failed(Failure::Run, message, 50);
    let rows: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    let causes = &rows[1..rows.len() - 1];
    assert!(causes.len() > 1, "{rows:#?}");
    for row in causes {
        assert!(
            row.starts_with("    ") && !row.starts_with("     "),
            "{row:?}"
        );
        assert!(crate::ui_text::display_width(row) <= 48, "{row:?}");
    }
}

/// A command's error with more to say puts the rest on a cause row.
#[test]
fn a_command_error_puts_its_detail_under_the_title() {
    let lines = render_error("Could not save the config\npermission denied", 80);
    let rows: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    assert_eq!(
        rows,
        ["  ✗ Could not save the config", "    Permission denied."]
    );
}

/// The agent gone (§9.10): `✗` and its title in `err`, bold; what to do in
/// `muted`; `/exit` as the key, in the hint style.
#[test]
fn the_agent_gone_is_a_problem_with_the_exit_key() {
    let lines = render_agent_gone(80);
    let title = &lines[0].spans;
    assert_eq!(title[2].content, "The agent stopped unexpectedly");
    for span in &title[1..] {
        assert_eq!(span.style.fg, Some(theme().err));
        assert!(span.style.add_modifier.contains(Modifier::BOLD));
    }
    assert_eq!(lines[1].spans[1].content, "Exit and restart lulu.");
    assert_eq!(lines[1].spans[1].style.fg, Some(theme().muted));
    let key = &lines[2].spans[1];
    assert_eq!(key.content, "/exit");
    assert_eq!(key.style.fg, Some(theme().text));
    assert_eq!(lines.len(), 3);
}

/// A server out of memory (§9.10): `✗ The server ran out of memory`, the
/// server's words as the cause, then `enter try again`, `/compact` and
/// `/model` to cap the window.
#[test]
fn a_server_out_of_memory_names_itself_and_how_to_shrink_the_prompt() {
    let lines = render_failed(
        Failure::OutOfMemory,
        "oMLX prefill memory guard rejected this prompt",
        120,
    );
    let rows: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    assert_eq!(rows[0], "  ✗ The server ran out of memory");
    assert_eq!(
        rows[1],
        "    oMLX prefill memory guard rejected this prompt."
    );
    let keys = &rows[2];
    for key in [
        "enter try again",
        "/compact shrink the conversation",
        "/model cap the context window",
    ] {
        assert!(
            keys.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(key),
            "{key:?} not in {keys:?}"
        );
    }
}
