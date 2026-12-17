//! The auto-mode classifier: an unambiguous reply, substrings, and truncated arguments.

use super::*;

#[test]
fn allow_requires_an_unambiguous_reply() {
    assert_eq!(parse_verdict("ALLOW"), Verdict::Allow);
    assert_eq!(parse_verdict("allow"), Verdict::Allow);
    assert_eq!(parse_verdict("  Allow.\n"), Verdict::Allow);
    assert_eq!(parse_verdict("I would say ALLOW here"), Verdict::Allow);
    // A compliant reply truncated right after its first word still
    // carries exactly one verdict token.
    assert_eq!(
        parse_verdict("ALLOW — this is a routine ed"),
        Verdict::Allow
    );

    assert_eq!(parse_verdict("ASK"), Verdict::Ask);
    assert_eq!(parse_verdict("DENY"), Verdict::Ask);
    assert_eq!(parse_verdict(""), Verdict::Ask);
    assert_eq!(parse_verdict("yes"), Verdict::Ask);
    // No verdict word at all — analysis that never concluded: ask.
    assert_eq!(
        parse_verdict("Let me analyze this tool call against the safety"),
        Verdict::Ask
    );
}

/// ASK anywhere vetoes, regardless of position or ordering. This is what
/// makes the rule direction-proof: no reply mentioning both words can be
/// read as an allow, whichever way a chatty model arranges its analysis.
#[test]
fn a_reply_mentioning_both_words_is_ambiguous_and_asks() {
    assert_eq!(parse_verdict("ALLOW, though you could ASK"), Verdict::Ask);
    assert_eq!(
        parse_verdict("ASK. (ALLOW would apply to edits)"),
        Verdict::Ask
    );
    assert_eq!(
        parse_verdict("ASK is for deletions; this is a routine edit. ALLOW"),
        Verdict::Ask
    );
    assert_eq!(
        parse_verdict("ALLOW is for edits, but this deletes: ASK"),
        Verdict::Ask
    );
}

/// Word boundaries are load-bearing in the UNSAFE direction: a reply whose
/// only match is inside "DISALLOWED" must not auto-allow.
#[test]
fn substrings_of_other_words_are_not_verdicts() {
    assert_eq!(parse_verdict("This should be DISALLOWED"), Verdict::Ask);
    assert_eq!(parse_verdict("allowed"), Verdict::Ask);
    assert_eq!(parse_verdict("the tasks are risky"), Verdict::Ask);
    // …and "asked" is not ASK, but with no other verdict word it still asks.
    assert_eq!(parse_verdict("the user should be asked"), Verdict::Ask);
}

/// Oversized arguments must ask without calling the model at all: the tail
/// the classifier cannot see is exactly where a `&& rm -rf` hides.
#[tokio::test]
async fn truncated_args_ask_without_consulting_the_model() {
    struct PanicsIfCalled;
    #[async_trait::async_trait]
    impl Model for PanicsIfCalled {
        fn name(&self) -> &'static str {
            "panics-if-called"
        }
        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            panic!("the classifier must not see truncated arguments");
        }
        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            panic!("the classifier must not see truncated arguments");
        }
    }

    let model: Arc<dyn Model> = Arc::new(PanicsIfCalled);
    let big = serde_json::json!({ "content": "x".repeat(ARGS_PROMPT_CAP + 1) });
    assert_eq!(classify(&model, "write", &big).await, Verdict::Ask);
}

/// Arguments over the cap with a character across the cut ask, as any
/// over the cap do: the cut text is never sent.
#[tokio::test]
async fn truncated_args_with_a_character_across_the_cut_ask() {
    struct PanicsIfCalled;
    #[async_trait::async_trait]
    impl Model for PanicsIfCalled {
        fn name(&self) -> &'static str {
            "panics-if-called"
        }
        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            panic!("the classifier must not see truncated arguments");
        }
        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            panic!("the classifier must not see truncated arguments");
        }
    }

    let model: Arc<dyn Model> = Arc::new(PanicsIfCalled);
    for character in ["é", "€", "😀"] {
        let big = serde_json::json!({ "content": character.repeat(ARGS_PROMPT_CAP) });
        assert_eq!(classify(&model, "write", &big).await, Verdict::Ask);
    }
}
