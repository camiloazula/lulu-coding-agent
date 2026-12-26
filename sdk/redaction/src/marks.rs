//! The mark the scrub leaves where it took text out: `[redacted:<rule>]`.
//!
//! The mark is written here and found here, so what writes a file can tell
//! the mark from the text it stands for.

/// What every mark begins with.
const OPENING: &str = "[redacted:";

/// The mark for `rule`, a rule's wire name.
pub(crate) fn mark(rule: &str) -> String {
    format!("{OPENING}{rule}]")
}

/// The marks in `text`, in order: `[redacted:`, one or more of `a` to `z` and
/// `_`, and `]`. A doc's `[redacted:…]` or `[redacted:<rule>]` is not one.
pub fn find_marks(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(OPENING).filter_map(|(at, _)| {
        let rest = &text[at + OPENING.len()..];
        let length = rest.find(|ch: char| !(ch.is_ascii_lowercase() || ch == '_'))?;
        (length > 0 && rest[length..].starts_with(']'))
            .then(|| &text[at..=at + OPENING.len() + length])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_mark_of_a_rule_name_is_one() {
        let text = "[redacted:api_key], é[redacted:stored_secret][redacted:email]";
        assert_eq!(
            find_marks(text).collect::<Vec<_>>(),
            [mark("api_key"), mark("stored_secret"), mark("email")]
        );
        for not_one in [
            "[redacted:…]",
            "[redacted:<rule>]",
            "[redacted:]",
            "[redacted:Api_key]",
            "[redacted:api key]",
            "[redacted:api_key",
            "[redacted]",
            "redacted:api_key]",
        ] {
            assert_eq!(find_marks(not_one).next(), None, "{not_one}");
        }
        assert_eq!(
            find_marks("[redacted:[redacted:jwt]").next(),
            Some(mark("jwt").as_str())
        );
    }
}
