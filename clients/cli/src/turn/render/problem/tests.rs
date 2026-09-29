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
}

/// A long cause wraps under the title's words, never under its glyph, and
/// every row stays inside the right margin.
#[test]
fn a_long_cause_wraps_under_the_title() {
    let message = "model: request: error sending request for url \
                   (http://localhost:8000/v1/chat/completions): connection refused";
    let lines = render_failed(AgentErrorSource::Run, message, 50);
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
