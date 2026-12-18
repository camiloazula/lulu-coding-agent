//! What an archive, a close and a delete say: the SDK's words for one
//! session, how many for several, the first thing that went wrong, and the
//! words under the titles of the Delete and Archive all done asks.

use std::fmt::Write as _;

use crate::views::shell::closing::{in_use_stay, sessions};

/// What many archives came to, in one line: the SDK's own words for one
/// session, how many for several, and the first thing that went wrong when
/// something did.
pub(super) fn archived_words(outcomes: &[agent::sessions::SessionChange]) -> String {
    many_words(
        outcomes,
        |outcome| matches!(outcome, agent::sessions::SessionChange::Archived(_)),
        "Archived",
    )
}

/// What many sessions' `done` outcomes came to, in one line: the SDK's own
/// words for one, `verb` and how many for several, and the first outcome that
/// is not `done` when there is one.
pub(in crate::views::shell) fn many_words(
    outcomes: &[agent::sessions::SessionChange],
    done: impl Fn(&agent::sessions::SessionChange) -> bool,
    verb: &str,
) -> String {
    if let Some(trouble) = outcomes.iter().find(|outcome| !done(outcome)) {
        return trouble.words().to_string();
    }
    match outcomes {
        [one] => one.words().to_string(),
        many => format!("{verb} {}", sessions(many.len())),
    }
}

/// How many titles the Delete ask names before `and N more`.
const NAMED: usize = 3;

/// What Close says when it is done: how many closed and how many stay.
pub(in crate::views::shell) fn closed_words(closed: usize, staying: usize) -> String {
    match (closed, staying) {
        (0, staying) => in_use_stay(staying),
        (closed, 0) => format!("Closed {}", sessions(closed)),
        (closed, staying) => format!("Closed {}; {}", sessions(closed), in_use_stay(staying)),
    }
}

/// The words under the title of the Delete ask: the first few titles, then how
/// many more, and how many sessions in use stay.
pub(in crate::views::shell) fn delete_body(titles: &[String], staying: usize) -> String {
    let mut body = titles
        .iter()
        .take(NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if titles.len() > NAMED {
        let _ = write!(body, " and {} more", titles.len() - NAMED);
    }
    if staying > 0 {
        let _ = write!(body, ". {}", in_use_stay(staying));
    }
    body
}

/// What many deletes came to, in one line: the SDK's own words for one
/// session, how many for several, and the first thing that went wrong when
/// something did.
pub(in crate::views::shell) fn deleted_words(
    outcomes: &[agent::sessions::SessionChange],
) -> String {
    many_words(
        outcomes,
        |outcome| matches!(outcome, agent::sessions::SessionChange::Deleted(_)),
        "Deleted",
    )
}

/// What the Archive all done ask says under its title: where the sessions go
/// and, when some are in use, that they stay.
pub(super) fn archive_all_body(staying: usize) -> String {
    let mut body = "They leave the sidebar and stay saved: search finds them and Archived \
                    brings them back."
        .to_string();
    if staying > 0 {
        let _ = write!(body, " {}", in_use_stay(staying));
    }
    body
}

#[cfg(test)]
mod tests {
    use agent::sessions::SessionChange;

    use super::*;

    #[test]
    fn one_archive_says_the_sdks_words_and_many_say_how_many() {
        let one = [SessionChange::Archived("Archived fix the bridge".into())];
        assert_eq!(archived_words(&one), "Archived fix the bridge");
        let many = [
            SessionChange::Archived("Archived a".into()),
            SessionChange::Archived("Archived b".into()),
        ];
        assert_eq!(archived_words(&many), "Archived 2 sessions");
    }

    #[test]
    fn the_ask_says_how_many_sessions_in_use_stay_in_the_right_number() {
        assert!(archive_all_body(0).ends_with("brings them back."));
        assert!(archive_all_body(1).ends_with(" 1 session in use stays."));
        assert!(archive_all_body(2).ends_with(" 2 sessions in use stay."));
    }

    #[test]
    fn the_first_thing_that_went_wrong_is_what_is_said() {
        let outcomes = [
            SessionChange::Archived("Archived a".into()),
            SessionChange::Failed("Could not archive b: disk full".into()),
            SessionChange::Said("Session c not found".into()),
        ];
        assert_eq!(archived_words(&outcomes), "Could not archive b: disk full");
    }

    #[test]
    fn close_says_how_many_closed_and_how_many_in_use_stay() {
        assert_eq!(closed_words(2, 0), "Closed 2 sessions");
        assert_eq!(closed_words(1, 0), "Closed 1 session");
        assert_eq!(
            closed_words(2, 1),
            "Closed 2 sessions; 1 session in use stays."
        );
        assert_eq!(
            closed_words(1, 2),
            "Closed 1 session; 2 sessions in use stay."
        );
        assert_eq!(closed_words(0, 2), "2 sessions in use stay.");
    }

    #[test]
    fn the_delete_ask_names_three_titles_and_counts_the_rest() {
        let titles: Vec<String> = ["A", "B", "C", "D", "E"]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(delete_body(&titles[..2], 0), "A, B");
        assert_eq!(delete_body(&titles[..3], 0), "A, B, C");
        assert_eq!(delete_body(&titles, 0), "A, B, C and 2 more");
        assert_eq!(
            delete_body(&titles[..2], 1),
            "A, B. 1 session in use stays."
        );
    }

    #[test]
    fn many_deletes_say_how_many_and_the_first_thing_that_went_wrong() {
        let two = [
            SessionChange::Deleted("Session a deleted".into()),
            SessionChange::Deleted("Session b deleted".into()),
        ];
        assert_eq!(deleted_words(&two), "Deleted 2 sessions");
        assert_eq!(deleted_words(&two[..1]), "Session a deleted");
        let trouble = [
            SessionChange::Deleted("Session a deleted".into()),
            SessionChange::Failed("Could not delete b".into()),
        ];
        assert_eq!(deleted_words(&trouble), "Could not delete b");
    }
}
