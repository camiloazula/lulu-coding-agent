use super::*;

/// The note says whose words these are, that the user has not seen the
/// answer, and that the next answer replaces it whole; the check's feedback
/// is in it as written.
#[test]
fn the_note_frames_the_feedback_as_lulus() {
    let feedback = "Your answer quotes `Command::new(program)` at \
                    `capabilities/mcp/src/transport.rs:112`, but no call of it is on those lines.";
    let note = note(feedback);
    assert!(note.starts_with("Note from lulu (the program running you), not from the user."));
    assert!(note.contains(&format!("\n\n{feedback}\n\n")));
    assert!(note.contains("The user has not seen that answer"));
    assert!(note.contains("write the complete answer again"));
    assert!(note.ends_with("Do not reply to this note."));
}
