//! What is wrong with a provider, in two parts: a short line a frontend shows
//! as a pill, and the raw words behind it, shown only when the person asks.
//!
//! A server's own words are long and untrusted (a transport error names the
//! address and the layers it went through, a gateway sends HTML), so no
//! frontend prints them beside a control. The summary says what is wrong and
//! where; the detail is what the transport or the server said, stripped of what
//! a terminal would obey, on one line and without any secret.

use capabilities_core::sanitize_text;
use providers::ProbeError;

/// What is wrong with a provider: [`summary`](Self::summary) always, and the raw
/// words behind it ([`detail`](Self::detail)) when there are any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderProblem {
    /// A short line a person can act on: `Not reachable at localhost:9090`.
    pub summary: String,
    /// The transport's or the server's own words, for a person who asks.
    pub detail: Option<String>,
}

impl ProviderProblem {
    /// A problem the config alone tells, with nothing behind it.
    #[must_use]
    pub fn plain(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            detail: None,
        }
    }

    /// `error` as a person reads it, for the server at `host`. `secrets` never
    /// show in its words.
    #[must_use]
    pub fn of(error: &ProbeError, host: &str, secrets: &[String]) -> Self {
        Self {
            summary: error.summary(host),
            detail: error
                .detail()
                .map(|words| one_line(words, secrets))
                .filter(|words| !words.is_empty()),
        }
    }
}

impl From<&str> for ProviderProblem {
    fn from(summary: &str) -> Self {
        Self::plain(summary)
    }
}

impl From<String> for ProviderProblem {
    fn from(summary: String) -> Self {
        Self::plain(summary)
    }
}

/// `words` as one printable line, without `secrets`. They are taken out last
/// of the clean-up: a server that echoes a key with a control or zero-width
/// character inside it would otherwise have the key whole again once those are
/// stripped.
fn one_line(words: &str, secrets: &[String]) -> String {
    let clean = sanitize_text(words);
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    secrets
        .iter()
        .filter(|secret| !secret.is_empty())
        .fold(line, |line, secret| line.replace(secret, "…"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_problem_says_what_is_wrong_and_keeps_the_raw_words_apart() {
        let error = ProbeError::Unreachable("error sending request\nfor url (http://h/v1)".into());
        let problem = ProviderProblem::of(&error, "h:9090", &[]);
        assert_eq!(problem.summary, "Not reachable at h:9090");
        assert_eq!(
            problem.detail.as_deref(),
            Some("error sending request for url (http://h/v1)"),
            "one line"
        );
    }

    #[test]
    fn a_problem_with_nothing_behind_it_has_no_detail() {
        let error = ProbeError::TimedOut(Duration::from_secs(8));
        let problem = ProviderProblem::of(&error, "h", &[]);
        assert_eq!(problem.summary, "No answer from h after 8 s");
        assert_eq!(problem.detail, None);
        assert_eq!(ProviderProblem::plain("No API key"), "No API key".into());
        assert_eq!(ProviderProblem::from("x".to_string()).detail, None);
        // Words that clean up to nothing are no detail.
        let blank = ProbeError::Failed("\u{1b}\n  ".into());
        assert_eq!(ProviderProblem::of(&blank, "h", &[]).detail, None);
    }

    #[test]
    fn the_detail_never_holds_a_secret_or_a_control_sequence() {
        let key = "sk-secret-0123456789".to_string();
        let error = ProbeError::Failed(format!("echo \u{1b}[31m{key}\u{1b}[0m and more"));
        let problem = ProviderProblem::of(&error, "h", std::slice::from_ref(&key));
        let detail = problem.detail.expect("the server's words");
        assert!(!detail.contains(&key), "{detail}");
        assert!(!detail.contains('\u{1b}'), "{detail}");
        assert!(detail.contains('…'), "{detail}");
        assert!(!problem.summary.contains(&key));
    }

    #[test]
    fn the_detail_is_not_cut() {
        let words = "word ".repeat(80);
        let error = ProbeError::Failed(words.clone());
        let detail = ProviderProblem::of(&error, "h", &[]).detail.unwrap();
        assert_eq!(detail, words.trim());
    }
}
