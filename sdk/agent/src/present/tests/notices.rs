//! Tests of the notices: thinking, held replies, repeats, compaction, learned limits, unknown settings, copy and clear.

use capabilities_core::budget::WindowPlan;

use super::model_fact_rows;

/// A thinking cut-off's notice names what was thought and the limit applied, in
/// the shared token style.
#[test]
fn a_thinking_cut_off_reads_in_tokens() {
    assert_eq!(
        super::thinking_cut(2_500, 2_000, crate::ThinkingRecovery::ReasoningOff),
        "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest \
         of this turn"
    );
    assert_eq!(
        super::thinking_cut(
            2_500,
            2_000,
            crate::ThinkingRecovery::SteppedDown { to: "high" }
        ),
        "The model thought for 2.5k tokens, past its 2k limit; lowered the effort to high for \
         the rest of this turn"
    );
}

/// Where there is no off switch to ask again with, the notice says the model
/// was told instead.
#[test]
fn a_thinking_stop_says_what_the_run_did_about_it() {
    use crate::ThinkingRecovery::{ReasoningOff, Told};
    assert_eq!(
        super::thinking_cut(2_500, 2_000, Told),
        "The model thought for 2.5k tokens, past its 2k limit; stopped it and told the model \
         to act or answer"
    );
    assert_eq!(
        super::thinking_repeat(1_200, 300, ReasoningOff),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; asked again without thinking"
    );
    // A loop-guard stop lowers the next request only, and says so.
    assert_eq!(
        super::thinking_repeat(
            1_200,
            300,
            crate::ThinkingRecovery::SteppedDown { to: "medium" }
        ),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; asked again at the medium effort"
    );
    assert_eq!(
        super::thinking_cut(2_500, 2_000, crate::ThinkingRecovery::Ended),
        "The model thought for 2.5k tokens, past its 2k limit; stopped it and ended the turn"
    );
    assert_eq!(
        super::thinking_repeat(1_200, 300, crate::ThinkingRecovery::Again),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; stopped it and asked again"
    );
    assert_eq!(
        super::thinking_repeat(1_200, 300, Told),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; stopped it and told the model to act or answer"
    );
}

/// The tail of a held reply is cut back to a character boundary, and more
/// than the text holds empties it.
#[test]
fn the_tail_of_a_held_reply_is_cut_on_a_character_boundary() {
    let mut text = String::from("abcdé");
    super::drop_tail(&mut text, 1);
    assert_eq!(text, "abcd", "the cut falls inside é, so é goes");
    super::drop_tail(&mut text, 2);
    assert_eq!(text, "ab");
    super::drop_tail(&mut text, 99);
    assert_eq!(text, "");
}

/// The draft is found by the text that is not whitespace, counted from the
/// end, so a frontend that trimmed blank lines (or lost none) lands on the
/// same place; the whitespace between the parts stays with the earlier one.
#[test]
fn a_draft_is_taken_off_the_end_by_its_solid_bytes() {
    assert_eq!(super::solid_bytes(" a\nbé\t"), 4, "é is two bytes");
    let mut text = String::from("Hello wor ld draft");
    let draft = super::take_draft(&mut text, super::solid_bytes("ld draft"));
    assert_eq!((text.as_str(), draft.as_str()), ("Hello wor ", "ld draft"));
    // The blank lines the frontend trimmed from the draft change nothing.
    let mut trimmed = String::from("First.\n\nSecond draft");
    let draft = super::take_draft(&mut trimmed, super::solid_bytes("\n\n\n\nSecond draft"));
    assert_eq!(
        (trimmed.as_str(), draft.as_str()),
        ("First.\n\n", "Second draft")
    );
    // A count that falls inside a character takes the whole character.
    let mut accented = String::from("ab éé");
    let draft = super::take_draft(&mut accented, 3);
    assert_eq!((accented.as_str(), draft.as_str()), ("ab ", "éé"));
}

/// A count the text cannot meet takes all of it; none takes none.
#[test]
fn a_draft_count_the_text_cannot_meet_takes_all_of_it() {
    let mut text = String::from("abc");
    assert_eq!(super::take_draft(&mut text, 0), "");
    assert_eq!(text, "abc");
    assert_eq!(super::take_draft(&mut text, 99), "abc");
    assert_eq!(text, "");
}

/// A repeating reply's notice words name how much of the loop was dropped,
/// in the shared token style.
#[test]
fn a_repeat_cut_reads_in_tokens() {
    assert_eq!(
        super::repeat_cut(600),
        "The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
    );
    assert_eq!(
        super::repeat_cut(2_500),
        "The reply began to repeat itself; it was stopped and about 2.5k tokens of the loop dropped"
    );
}

/// The notice words a compaction and a notice read as (§9.9).
#[test]
fn a_compaction_reads_as_its_notice() {
    assert_eq!(super::compacted(42, 6), "Compacted 42 messages → 6");
    assert_eq!(
        super::notice(&super::compacted(42, 6)),
        "→ Compacted 42 messages → 6"
    );
}

/// A limit learned from a refusal for memory reads as the input limit with
/// its source, and the problem's cause says what lulu does with it.
#[test]
fn a_learned_memory_limit_reads_as_the_input_limit() {
    use crate::bundle::model_facts::{EngineFound, ModelFacts};
    use model::{Engine, Limit, LimitSource, ModelLimits};
    let limits = ModelLimits {
        input: Some(Limit::new(13_000, LimitSource::Memory)),
        ..ModelLimits::with_window(24_576, LimitSource::Configured)
    };
    let facts = ModelFacts {
        engine: EngineFound::Detected(Engine::Omlx),
        limits,
        input_budget: Some(13_000),
        plan: WindowPlan::compute(&limits, &model::EngineProfile::UNKNOWN),
        knob: None,
    };
    let input = model_fact_rows(&facts)
        .into_iter()
        .find(|row| row.field == "Input limit")
        .map(|row| row.value);
    assert_eq!(
        input.as_deref(),
        Some("13,000 tokens, learned from an out-of-memory refusal")
    );
    assert_eq!(
        super::memory_limit_learned(13_000),
        "lulu will keep requests under about 13k tokens for this model; set context_window in /model settings to keep it"
    );
}

/// `/mode`, `/effort` and `/profile` answer a value they do not know in one
/// sentence, the same in both clients.
#[test]
fn an_unknown_setting_names_its_choices() {
    assert_eq!(
        super::unknown_setting(
            super::SessionSetting::Effort,
            "max",
            Some("openai"),
            &["low", "medium", "high"]
        ),
        "Unknown effort 'max' for openai. Use one of: low, medium, high"
    );
    assert_eq!(
        super::unknown_setting(
            super::SessionSetting::Profile,
            "x",
            None,
            &["agents", "claude"]
        ),
        "Unknown profile 'x'. Use one of: agents, claude"
    );
}

#[test]
fn copy_and_clear_say_the_same_words_in_every_frontend() {
    use crate::present::{
        copied_last_response, copy_failed, CLEARED_AGENT_GONE, CONVERSATION_CLEARED,
        NOTHING_TO_COPY,
    };
    assert_eq!(NOTHING_TO_COPY, "Nothing to copy yet.");
    assert_eq!(
        copied_last_response(12),
        "Copied last response to clipboard (12 chars)."
    );
    assert_eq!(copy_failed("no display"), "Copy failed: no display");
    assert_eq!(CONVERSATION_CLEARED, "Conversation cleared.");
    assert_eq!(
        CLEARED_AGENT_GONE,
        "The local view was cleared, but the agent is unavailable."
    );
}

/// The byte lengths `cut` leaves of eight `a`s, a character and `count`
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: a cut counted from the end goes across the character
/// somewhere in the range, and somewhere ends at it.
fn kept_tail(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("aaaaaaaa{character}{}", "b".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The tail of a held reply is cut back before a character across the cut,
/// for a character of each width.
#[test]
fn a_dropped_tail_is_cut_before_a_character_across_the_cut() {
    let dropped = |text: &str| {
        let mut held = text.to_string();
        super::drop_tail(&mut held, 4);
        held.len()
    };
    assert_eq!(
        kept_tail(dropped, 0, 4),
        "é 6 7 8 8 10, € 7 8 8 8 11, 😀 8 8 8 8 12"
    );
}
