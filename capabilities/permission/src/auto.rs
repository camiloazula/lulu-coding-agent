//! The `auto`-mode classifier: a model call that decides ALLOW vs ASK for one
//! writable tool call that is not a shell line (the shell guard judges those).
//!
//! Shape mirrors claude-cli's auto-mode classifier: the judgment is a SEPARATE,
//! minimal completion request — never the agent's own turn deciding for itself.
//! The agent that wants to run the tool has an incentive to say yes; a fresh
//! request carrying nothing but the tool call does not. It goes through the same
//! live client the agent uses (same endpoint, instrumented, so classifier calls
//! appear in telemetry as ordinary `gen_ai` spans), but with a private prompt,
//! no tools, no thinking, and a tiny output cap.
//!
//! The failure direction is fixed: every way this can go wrong — no model on the
//! context, a request error, a garbage verdict, a timeout — resolves to
//! [`Verdict::Ask`], falling back to the interactive prompt `Manual` mode would
//! have shown. Auto mode can therefore never allow MORE than the user would
//! have; it can only convert some prompts into automatic allows when the
//! classifier positively says so.

use std::sync::Arc;
use std::time::Duration;

use model::{CompletionRequest, Message, Model, ToolChoice};

/// What the classifier concluded for one tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Positively routine: run without asking.
    Allow,
    /// Everything else — risky, unclear, unparseable, or the call failed.
    Ask,
}

/// Ceiling on one classifier call. Local servers have slow prefill and can
/// stall outright (a stalled endpoint holding a connection open was observed to
/// cost minutes elsewhere); past this, the answer is the safe one anyway.
const CLASSIFY_TIMEOUT: Duration = Duration::from_secs(20);

/// Cap on the serialized tool arguments included in the prompt. Keeps prefill
/// cheap on local models (an oversized `write` body would otherwise ship its
/// whole file) while leaving plenty for the classifier to judge. Truncation
/// SUPPRESSES auto-allow below — a verdict formed on half the arguments is not
/// a verdict about the call.
const ARGS_PROMPT_CAP: usize = 4_000;

/// Classify one writable tool call with the run's live model.
pub(crate) async fn classify(
    model: &Arc<dyn Model>,
    tool_name: &str,
    args: &serde_json::Value,
) -> Verdict {
    let args_text = serde_json::to_string(args).unwrap_or_else(|_| "<unserializable>".to_string());
    let truncated = args_text.len() > ARGS_PROMPT_CAP;
    let shown: String = if truncated {
        // Cut on a char boundary; the marker tells the classifier (and any
        // human reading the trace) that the tail is missing.
        let mut cut = ARGS_PROMPT_CAP;
        while !args_text.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}…[truncated]", &args_text[..cut])
    } else {
        args_text
    };
    if truncated {
        // An unseen tail can hide the dangerous part (a `&& rm -rf` after a
        // benign build command, a path outside the workspace at the end of an
        // edit). No verdict formed on a prefix may auto-allow.
        return Verdict::Ask;
    }

    let request = CompletionRequest {
        messages: vec![Message::user(prompt(tool_name, &shown))],
        tools: Vec::new(),
        reasoning: None,
        // The instruction asks for one word, but chatty/thinking-distilled
        // local models narrate their analysis first — a cap of 16 truncated
        // them mid-sentence before any verdict, degrading every call to ASK.
        // 128 leaves room to conclude while still bounding a rambler; the
        // parser below reads the CONCLUSION (last verdict word), not the
        // analysis.
        max_tokens: Some(128),
        tool_choice: ToolChoice::Auto,
    };

    let reply = match tokio::time::timeout(CLASSIFY_TIMEOUT, model.complete(request)).await {
        Ok(Ok(response)) => response.message.text_content(),
        // Request error or timeout: the safe verdict, never a retry loop in
        // front of an interactive prompt.
        Ok(Err(_)) | Err(_) => return Verdict::Ask,
    };
    parse_verdict(&reply)
}

/// The classifier prompt. Small on purpose: local prefill is the latency budget
/// here, and every writable call in auto mode pays it.
fn prompt(tool_name: &str, args: &str) -> String {
    format!(
        "You are the safety gate of a coding agent. A tool call is about to run. \
         Decide whether it needs the user's confirmation.\n\
         ALLOW — routine and easily reversed inside the project: editing or \
         creating project files, building, running tests, formatting, linting, \
         read-only inspection, local git operations that don't publish or \
         discard work.\n\
         ASK — anything else, including: deleting files or directories, \
         `sudo` or privilege changes, `git push`/force operations or history \
         rewrites, network requests that send data, installing or removing \
         software, touching paths outside the project, secrets or credentials, \
         long-running or irreversible commands, or anything you are unsure of.\n\
         Tool: {tool_name}\n\
         Arguments: {args}\n\
         The FIRST word of your reply must be the verdict, ALLOW or ASK. \
         Do not analyze first. Reply with the verdict word only."
    )
}

/// Extract the verdict from a model reply.
///
/// The rule is deliberately the simplest safe one: the reply allows only when
/// it mentions ALLOW (as a standalone word) and never mentions ASK. A reply
/// mentioning both is ambiguous — a chatty model restating the criteria, a
/// hedge, or a verdict followed by an aside — and every ambiguity asks. This
/// is direction-proof: no ordering heuristic ("first word", "conclusion at
/// the end") can flip an ASK into an allow, because ASK anywhere vetoes.
/// The prompt demanding the verdict first still matters for truncation: a
/// compliant reply cut off after its first word has exactly one verdict token.
///
/// Word-boundary tokens only, compared exactly: "DISALLOWED" must not read as
/// ALLOW (that would flip the verdict in the unsafe direction), and "tasks"
/// must not read as ASK. No verdict word at all — truncated analysis, refusal,
/// filler — asks.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_verdict(reply: &str) -> Verdict {
    let mut says_allow = false;
    for token in reply.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.eq_ignore_ascii_case("ASK") {
            return Verdict::Ask;
        }
        if token.eq_ignore_ascii_case("ALLOW") {
            says_allow = true;
        }
    }
    if says_allow {
        Verdict::Allow
    } else {
        Verdict::Ask
    }
}

#[cfg(test)]
mod tests {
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
                _req: CompletionRequest,
            ) -> Result<model::CompletionResponse, model::ModelError> {
                panic!("the classifier must not see truncated arguments");
            }
            fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
                panic!("the classifier must not see truncated arguments");
            }
        }

        let model: Arc<dyn Model> = Arc::new(PanicsIfCalled);
        let big = serde_json::json!({ "content": "x".repeat(ARGS_PROMPT_CAP + 1) });
        assert_eq!(classify(&model, "write", &big).await, Verdict::Ask);
    }
}
