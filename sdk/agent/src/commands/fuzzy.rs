//! The palette's match (tui.md §9.13, app.md §9.13), one for every frontend:
//! where a query is found in a text, how well, and which characters it
//! matched, so the typed part can be drawn bold. Letters compare without
//! case.

/// A query found in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Lower is better: [`START`], [`INSIDE`], [`SPREAD`].
    pub rank: u8,
    /// The matched characters' indices in the text.
    pub hits: Vec<usize>,
}

/// The text starts with the query.
pub const START: u8 = 0;
/// The text holds the query, further in.
pub const INSIDE: u8 = 1;
/// The text holds the query's letters in order, apart.
pub const SPREAD: u8 = 2;

fn lower(text: &str) -> Vec<char> {
    text.chars()
        .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
        .collect()
}

/// Where `query` first sits whole in `text`, both already lower-cased.
fn find(text: &[char], query: &[char]) -> Option<usize> {
    (0..=text.len().checked_sub(query.len())?).find(|at| text[*at..].starts_with(query))
}

/// `query` in `text`: at its start, whole further in, or its letters in
/// order. An empty query matches every text, with nothing bold.
#[must_use]
pub fn fuzzy(text: &str, query: &str) -> Option<Match> {
    let query = lower(query.trim());
    if query.is_empty() {
        return Some(Match {
            rank: START,
            hits: Vec::new(),
        });
    }
    let text = lower(text);
    if let Some(at) = find(&text, &query) {
        return Some(Match {
            rank: if at == 0 { START } else { INSIDE },
            hits: (at..at + query.len()).collect(),
        });
    }
    let mut hits = Vec::with_capacity(query.len());
    let mut from = 0;
    for letter in &query {
        let at = from + text[from..].iter().position(|ch| ch == letter)?;
        hits.push(at);
        from = at + 1;
    }
    Some(Match { rank: SPREAD, hits })
}

/// `query` whole in `text`, anywhere; never letters apart. For values and
/// names that are not the row's label.
#[must_use]
pub fn within(text: &str, query: &str) -> Option<Match> {
    let query = lower(query.trim());
    if query.is_empty() {
        return None;
    }
    let at = find(&lower(text), &query)?;
    Some(Match {
        rank: if at == 0 { START } else { INSIDE },
        hits: (at..at + query.len()).collect(),
    })
}

/// `query` whole at the start of a word of `text` (after its start or any
/// character that is not a letter or a digit); never letters apart, never
/// inside a word. For a command's description and keywords: `diff` and
/// `reason` find `… output, diff, reasoning`, `if` does not.
#[must_use]
pub fn word_start(text: &str, query: &str) -> Option<Match> {
    let query = lower(query.trim());
    if query.is_empty() {
        return None;
    }
    let text = lower(text);
    let at = (0..=text.len().checked_sub(query.len())?).find(|at| {
        (*at == 0 || !text[at - 1].is_alphanumeric()) && text[*at..].starts_with(&query)
    })?;
    Some(Match {
        rank: if at == 0 { START } else { INSIDE },
        hits: (at..at + query.len()).collect(),
    })
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn word_start_wants_the_query_at_a_words_start() {
        let text = "Open the last step in full: output, diff, reasoning";
        assert_eq!(word_start(text, "open").map(|m| m.rank), Some(START));
        assert_eq!(
            word_start(text, "Diff"),
            Some(Match {
                rank: INSIDE,
                hits: (36..40).collect()
            })
        );
        assert!(word_start(text, "reason").is_some());
        assert!(word_start(text, "last step").is_some());
        assert_eq!(word_start(text, "if"), None, "inside a word");
        assert_eq!(word_start(text, "otpt"), None, "never letters apart");
        assert_eq!(word_start(text, " "), None);
        assert_eq!(word_start("ab", "abc"), None);
    }

    #[test]
    fn a_match_at_the_start_beats_one_inside_which_beats_letters_apart() {
        assert_eq!(
            fuzzy("model", "mo"),
            Some(Match {
                rank: START,
                hits: vec![0, 1]
            })
        );
        assert_eq!(
            fuzzy("/model", "OD"),
            Some(Match {
                rank: INSIDE,
                hits: vec![2, 3]
            })
        );
        assert_eq!(
            fuzzy("model", "mdl"),
            Some(Match {
                rank: SPREAD,
                hits: vec![0, 2, 4]
            })
        );
        assert_eq!(fuzzy("model", "ml0"), None);
        assert_eq!(fuzzy("model", "lm"), None, "the letters keep their order");
    }

    #[test]
    fn an_empty_query_matches_everything_and_bolds_nothing() {
        assert_eq!(
            fuzzy("anything", "  "),
            Some(Match {
                rank: START,
                hits: Vec::new()
            })
        );
        assert_eq!(within("anything", ""), None);
    }

    #[test]
    fn within_wants_the_query_whole() {
        assert_eq!(
            within("http://localhost:8000/v1", "LOCALHOST"),
            Some(Match {
                rank: INSIDE,
                hits: (7..16).collect()
            })
        );
        assert_eq!(within("localhost", "lclhst"), None);
    }

    #[test]
    fn hits_count_characters_not_bytes() {
        assert_eq!(
            fuzzy("café au lait", "au").map(|m| m.hits),
            Some(vec![5, 6])
        );
    }
}
