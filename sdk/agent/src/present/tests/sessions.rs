//! Tests of the words for a loaded session and one open elsewhere.

/// What stands for the turns a loaded session does not print, and the load's
/// notice above them.
#[test]
fn a_loaded_session_says_its_earlier_turns_in_one_line() {
    assert_eq!(super::earlier_turns(1), "… 1 earlier turn");
    assert_eq!(super::earlier_turns(12), "… 12 earlier turns");
    assert_eq!(super::session_loaded("3fa2c1"), "Session loaded: 3fa2c1.");
}

/// A session another lulu process holds is said in one set of words, which
/// every memory failure of that kind takes; any other reads as it is.
#[test]
fn a_session_open_elsewhere_has_one_set_of_words() {
    use capabilities_core::MemoryError;
    assert_eq!(
        super::session_open_elsewhere(),
        "This session is open in another lulu window or editor."
    );
    assert_eq!(
        super::memory_failure(&MemoryError::Busy("s".into())),
        super::session_open_elsewhere()
    );
    assert_eq!(
        super::memory_failure(&MemoryError::NotFound("s".into())),
        "session not found: s"
    );
}
