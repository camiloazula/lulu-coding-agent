//! Lulu's notices: retry, copy, clear, saved turns, compaction, thinking cut-offs, reverts.

use super::{count_of, glyph, tokens, SessionSetting};

/// The notice `/retry` leaves where the new turn begins (§9.9): the last
/// question is run again from scratch.
pub const RETRYING: &str = "Running the last question again from scratch.";

/// What `/copy` says when there is no answer yet to copy.
pub const NOTHING_TO_COPY: &str = "Nothing to copy yet.";

/// What `/copy` says once the last answer is on the clipboard.
#[must_use]
pub fn copied_last_response(chars: usize) -> String {
    format!("Copied last response to clipboard ({chars} chars).")
}

/// What `/copy 2` says once the answer before the last is on the clipboard.
#[must_use]
pub fn copied_response_back(back: usize, chars: usize) -> String {
    format!("Copied response {back} from the end to clipboard ({chars} chars).")
}

/// What `/copy N` says when there are fewer than `back` answers.
#[must_use]
pub fn no_response_back(back: usize, have: usize) -> String {
    match have {
        0 => NOTHING_TO_COPY.to_string(),
        1 => format!("There is no response {back} from the end: there is 1 to copy."),
        _ => format!("There is no response {back} from the end: there are {have} to copy."),
    }
}

/// What `/copy` says for words that are not a count.
pub const COPY_USAGE: &str = "Usage: /copy [n]: /copy 2 copies the response before the last.";

/// What `/copy` says when the clipboard would not take it.
#[must_use]
pub fn copy_failed(why: &str) -> String {
    format!("Copy failed: {why}")
}

/// What `/clear` says once the agent started a new conversation.
pub const CONVERSATION_CLEARED: &str = "Conversation cleared.";

/// What `/clear` says when the agent was not there to reset.
pub const CLEARED_AGENT_GONE: &str = "The local view was cleared, but the agent is unavailable.";

/// What an editor is told of a saved session `/resume load` points its
/// thread at (`docs/design/sessions.md`): the load replays none of its turns,
/// so no earlier turn's steps are drawn there; the steps are not gone (the
/// session keeps a record of what each turn did, which the app, the TUI and
/// an editor's `session/load` show, and the model can look up the journal).
pub const SAVED_KEEPS: &str = "The steps of earlier turns are not shown here.";

/// What the app says, once over each run of saved turns that have no record
/// of what they did (saved before the record was kept, or let go past its
/// bound): they are your messages and the answers alone.
pub const UNRECORDED: &str =
    "Saved without a record of the steps: only what you said and what lulu answered.";

/// What a step's page says of a turn read back from its record where the
/// record did not keep the rest of a text: a saved turn keeps the first
/// lines of a thought, a draft and a text, and the last lines too of what a
/// stream that broke during a call wrote.
pub const TEXT_NOT_KEPT: &str =
    "Not kept: a saved turn keeps the first lines of this, and the last where its stream broke.";

/// Where a saved turn's text was cut between its first and its last lines.
#[must_use]
pub fn text_elided(bytes: usize) -> String {
    format!("[… {bytes} bytes not kept …]")
}

/// What it says where the record did not keep a call's arguments (past
/// 2 KB).
pub const ARGS_NOT_KEPT: &str = "Its arguments were not kept: a saved turn keeps them up to 2 KB.";

/// What it says where the record did not keep the rest of a call's output
/// (an edit's diff included: the Changes tab shows what a session wrote).
pub const OUTPUT_NOT_KEPT: &str =
    "The rest of its output was not kept: a saved turn keeps the first lines of each text.";

/// Where a call's whole output was saved, as a page of a saved turn says it.
#[must_use]
pub fn output_saved_at(path: &str) -> String {
    format!("Its whole output was saved to {path}.")
}

/// What the TUI says once a saved session is loaded, above the turns it
/// prints of it.
#[must_use]
pub fn session_loaded(id: &str) -> String {
    format!("Session loaded: {id}.")
}

/// What stands for the turns of a loaded session a frontend does not print,
/// above the ones it does: `… 12 earlier turns`.
#[must_use]
pub fn earlier_turns(n: usize) -> String {
    format!("… {}", count_of(n, "earlier turn", "earlier turns"))
}

/// What a session is doing while a question waits for its answer: the sidebar
/// says it beside the session, and the step it gates says it too.
pub const WAITING_ON_YOU: &str = "waiting on you";

/// The notice words while a turn compacts the conversation to make room
/// for its next request (§9.9); `Compacted …` follows.
pub const COMPACTING: &str = "Compacting the conversation to make room";

/// What a "context full" refusal says once the turn's one in-turn
/// compaction (`COMPACTING`) ran and the request was still too large: the
/// summary failed or changed nothing, so the person does not read the
/// refusal as if nothing had been done. Every frontend prints the refusal's
/// words as they come.
pub const COMPACTION_TRIED: &str =
    "Compacting the conversation inside this turn was tried and did not make enough room.";

/// The same, when the pass did compact the conversation and the request is
/// still too large (it did not make enough room, or the turn has grown
/// since).
pub const COMPACTED_STILL_FULL: &str =
    "The conversation was compacted inside this turn, and the request is still too large.";

/// What `/mode`, `/effort` and `/profile` say to a value they do not know,
/// in every client: `Unknown effort 'max' for openai. Use one of: low,
/// medium, high`. `scope` names what the
/// choices depend on (the provider, for an effort).
#[must_use]
pub fn unknown_setting(
    setting: SessionSetting,
    value: &str,
    scope: Option<&str>,
    choices: &[&str],
) -> String {
    let scope = scope
        .map(|scope| format!(" for {scope}"))
        .unwrap_or_default();
    format!(
        "Unknown {} '{value}'{scope}. Use one of: {}",
        setting.words(),
        choices.join(", "),
    )
}

/// A compaction's notice words (§9.9): `Compacted 42 messages → 6`.
#[must_use]
pub fn compacted(before: usize, after: usize) -> String {
    format!("Compacted {before} messages → {after}")
}

/// What follows a thinking stop's notice, by what the run did about it: it
/// lowered the effort a level or turned thinking off (for the rest of the turn
/// after a thought past its limit, `lasting`; for the next request only after a
/// repeating one), or (where there is nothing to lower) it stopped the thought
/// and told the model to act or answer; the last such stop the turn allows
/// ended it, and a stop while the model was writing its final report asked
/// again as it was.
fn thinking_recovery(recovery: crate::ThinkingRecovery, lasting: bool) -> String {
    match (recovery, lasting) {
        (crate::ThinkingRecovery::SteppedDown { to }, true) => {
            format!("lowered the effort to {to} for the rest of this turn")
        }
        (crate::ThinkingRecovery::SteppedDown { to }, false) => {
            format!("asked again at the {to} effort")
        }
        (crate::ThinkingRecovery::ReasoningOff, true) => {
            "turned thinking off for the rest of this turn".to_string()
        }
        (crate::ThinkingRecovery::ReasoningOff, false) => {
            "asked again without thinking".to_string()
        }
        (crate::ThinkingRecovery::Told, _) => {
            "stopped it and told the model to act or answer".to_string()
        }
        (crate::ThinkingRecovery::Ended, _) => "stopped it and ended the turn".to_string(),
        (crate::ThinkingRecovery::Again, _) => "stopped it and asked again".to_string(),
    }
}

/// A thinking cut-off's notice words (§9.9): `The model thought for 2.5k
/// tokens, past its 2k limit; lowered the effort to high for the rest of this
/// turn` (or `turned thinking off for the rest of this turn`), or, where there
/// is nothing to lower, `...; stopped it and told the model to act or answer`. The run stopped the stream and dropped the half-reply,
/// so the person learns why the reasoning ended where it did and what came
/// next.
#[must_use]
pub fn thinking_cut(thought: usize, limit: usize, recovery: crate::ThinkingRecovery) -> String {
    format!(
        "The model thought for {} tokens, past its {} limit; {}",
        tokens(thought as u64),
        tokens(limit as u64),
        thinking_recovery(recovery, true)
    )
}

/// A repeating thought's notice words (§9.9): `The model's thinking began to
/// repeat itself after 1.2k tokens, about 300 of them the loop; asked again
/// without thinking` (or `asked again at the high effort`, or `stopped it and
/// told the model to act or answer`).
/// The run stopped the stream and dropped the half-reply, as for a thought
/// past its limit, so the person learns why the thinking ended there and what
/// came next.
#[must_use]
pub fn thinking_repeat(thought: usize, looped: usize, recovery: crate::ThinkingRecovery) -> String {
    format!(
        "The model's thinking began to repeat itself after {} tokens, about {} of them the loop; {}",
        tokens(thought as u64),
        tokens(looped as u64),
        thinking_recovery(recovery, false)
    )
}

/// Cut `bytes` off the end of `text`, back to a character boundary: the tail a
/// frontend still holds of a reply the run stopped for repeating itself. More
/// than the text holds empties it.
pub fn drop_tail(text: &mut String, bytes: usize) {
    let mut keep = text.len().saturating_sub(bytes);
    while !text.is_char_boundary(keep) {
        keep -= 1;
    }
    text.truncate(keep);
}

/// The bytes of `text` that are not whitespace: the unit
/// `AgentEvent::DraftRejected::draft_solid_bytes` counts in, because a
/// frontend may have trimmed whitespace from the text it holds (the TUI drops
/// the blank lines between its blocks) and a count that includes it would
/// land short.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn solid_bytes(text: &str) -> usize {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(char::len_utf8)
        .sum()
}

/// Take the draft off the end of `text` and return it: the stream of a reply
/// the run stopped (`AgentEvent::DraftRejected::draft_solid_bytes`), the
/// earlier part of the reply staying in `text`. The draft begins at its first
/// character that is not whitespace, found by counting `solid` bytes of
/// [`solid_bytes`] back from the end, so the whitespace between the two parts
/// stays with the earlier one. A count the text cannot meet takes all of it,
/// and none takes none.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn take_draft(text: &mut String, solid: usize) -> String {
    if solid == 0 {
        return String::new();
    }
    let mut counted = 0;
    let mut start = 0;
    for (at, c) in text.char_indices().rev() {
        if !c.is_whitespace() {
            counted += c.len_utf8();
            if counted >= solid {
                start = at;
                break;
            }
        }
    }
    text.split_off(start)
}

/// A repeating reply's notice words (§9.9): `The reply began to repeat itself;
/// it was stopped and about 600 tokens of the loop dropped`. The loop is taken
/// off every frontend's text; the saved reply ends where it began.
#[must_use]
pub fn repeat_cut(dropped: usize) -> String {
    format!(
        "The reply began to repeat itself; it was stopped and about {} tokens of the loop dropped",
        tokens(dropped as u64)
    )
}

/// The note the request after a revert carries (`system-prompt.md`), one
/// line for a file put back: the model's next edit must not build on content
/// that is gone. A revert is the person's, not the model's.
#[must_use]
pub fn reverted(path: &str) -> String {
    format!(
        "The user put `{path}` back to the content the session first saw, before your changes to it. What you remember of it from after your changes is gone: read it again before you edit it."
    )
}

/// [`reverted`] for a file the session created, which the revert removed.
#[must_use]
pub fn removed(path: &str) -> String {
    format!(
        "The user removed `{path}`: it did not exist when the session first saw it. It is gone with your changes to it; write it again only if you mean to create it."
    )
}

/// A silent cut's notice words (§9.9): `The server read 4k of 9.1k tokens
/// and dropped the rest; old tool output was shed to fit`. The server cut the
/// conversation without an error (some engines do), so the person
/// learns the model answered without part of it.
#[must_use]
pub fn prompt_cut(expected: usize, reported: usize) -> String {
    format!(
        "The server read {} of {} tokens and dropped the rest; old tool output was shed to fit",
        tokens(reported as u64),
        tokens(expected as u64)
    )
}

/// How many tool results shedding cut: `2 old tool results`.
#[must_use]
pub fn shed_results(results: usize) -> String {
    if results == 1 {
        "1 old tool result".to_string()
    } else {
        format!("{results} old tool results")
    }
}

/// A shed's aside in the trace: `Shed 2 old tool results`.
#[must_use]
pub fn shed(results: usize) -> String {
    format!("Shed {}", shed_results(results))
}

/// The trace's quiet aside for what it could not place in a turn:
/// `2 events could not be placed`.
#[must_use]
pub fn unplaced(events: u32) -> String {
    if events == 1 {
        "1 event could not be placed".to_string()
    } else {
        format!("{events} events could not be placed")
    }
}

/// What lulu did after the server ran out of memory, and how to make it
/// last, after the server's own words: `lulu will keep requests under about
/// 13k tokens for this model; set context_window in /model settings to keep
/// it`. The limit holds until the model or its settings change.
#[must_use]
pub fn memory_limit_learned(limit: usize) -> String {
    format!(
        "lulu will keep requests under about {} tokens for this model; set context_window in /model settings to keep it",
        tokens(limit as u64)
    )
}

/// A notice as plain text (§9.9): `→ ` and its words.
#[must_use]
pub fn notice(words: &str) -> String {
    format!("{} {words}", glyph::NOTICE)
}
