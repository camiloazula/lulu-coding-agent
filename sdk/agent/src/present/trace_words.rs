//! The turn footer and the trace's words: its sections, a request's place and what it sent.

use super::{duration, plural, tokens, FACT_SEPARATOR};

/// The turn footer (§8): `5.4s · 1.8k in · 312 out`, the time alone when
/// the turn used no tokens.
#[must_use]
pub fn footer(elapsed_ms: u64, input: u64, output: u64) -> String {
    let mut facts = vec![duration(elapsed_ms)];
    if input > 0 || output > 0 {
        facts.push(format!("{} in", tokens(input)));
        facts.push(format!("{} out", tokens(output)));
    }
    facts.join(FACT_SEPARATOR)
}

/// The turn footer with what its work came to, for a frontend with no row of
/// its own for the work (§8; the TUI, ACP): `6 steps · +3 −3 · 24.8s · 6.1k
/// in · 412 out`, the work's facts ([`WorkFacts`], its time said once, by
/// the footer) before [`footer`]'s. A turn that ran no step reads as
/// [`footer`] alone.
#[must_use]
pub fn work_footer(work: crate::turn::Tally, elapsed_ms: u64, input: u64, output: u64) -> String {
    let mut facts = WorkFacts::new(work.steps, work.added, work.removed, None).words();
    facts.push(footer(elapsed_ms, input, output));
    facts.join(FACT_SEPARATOR)
}

/// What a turn's work came to (design spec §15, Folding), each fact apart so
/// a frontend can colour them: `3 steps`, the lines its edits added and
/// removed, and how long the turn took. A fact the turn has none of is
/// left out, never said as a count of nothing: `3 steps · 8.1s` for a turn
/// that edited nothing, the time alone for one that ran no step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkFacts {
    /// `3 steps`, `1 step`.
    pub steps: Option<String>,
    /// The lines added and removed, as numbers: [`lines_changed`] words
    /// them.
    pub lines: Option<(usize, usize)>,
    /// `8.1s`.
    pub time: Option<String>,
}

impl WorkFacts {
    /// The facts of a turn that ran `steps` steps whose edits added `added`
    /// lines and removed `removed`, in `elapsed_ms` when its time is known.
    #[must_use]
    pub fn new(steps: usize, added: usize, removed: usize, elapsed_ms: Option<u64>) -> Self {
        Self {
            steps: (steps > 0).then(|| count_of(steps, "step", "steps")),
            lines: (added > 0 || removed > 0).then_some((added, removed)),
            time: elapsed_ms.map(duration),
        }
    }

    /// Whether there is nothing to say.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_none() && self.lines.is_none() && self.time.is_none()
    }

    /// The facts, in order, each worded.
    #[must_use]
    pub fn words(&self) -> Vec<String> {
        let mut words = Vec::new();
        words.extend(self.steps.clone());
        words.extend(
            self.lines
                .map(|(added, removed)| lines_changed(added, removed)),
        );
        words.extend(self.time.clone());
        words
    }

    /// The row a finished turn's work folds to: `3 steps · +4 −2 · 8.1s`.
    #[must_use]
    pub fn text(&self) -> String {
        self.words().join(FACT_SEPARATOR)
    }
}

/// The lines a turn's edits added and removed: `+4 −2` (a true minus).
#[must_use]
pub fn lines_changed(added: usize, removed: usize) -> String {
    format!("+{added} −{removed}")
}

/// Tokens in and out as a trace says them (a turn's frame, a request's
/// node): `41k → 1.1k`.
#[must_use]
pub fn tokens_in_out(input: u64, output: u64) -> String {
    format!("{} → {}", tokens(input), tokens(output))
}

/// A fact the server, or the run, did not give (a request's cache read when
/// its server reports no usage).
pub const NOT_REPORTED: &str = "not reported";

/// What a turn's facts say of the requests whose tokens its totals leave
/// out: `2 requests reported none`.
#[must_use]
pub fn reported_none(n: usize) -> String {
    format!("{} reported none", count_of(n, "request", "requests"))
}

/// A request's tokens when only its input is known (a stream that broke
/// before the server reported its output): `41k in`.
#[must_use]
pub fn tokens_in_only(input: u64) -> String {
    format!("{} in", tokens(input))
}

/// A call a broken stream delivered, one row of a request's facts:
/// `NAME {"KEY": "VALUE"} · 16 bytes` (the first line of its arguments, cut
/// to a row). `args_first_line` is empty when the arguments are not kept
/// (`bytes` says there were some) or there were none.
#[must_use]
pub fn broken_call(name: &str, args_first_line: &str, bytes: usize) -> String {
    const ROW: usize = 80;
    let size = if bytes == 1 {
        "1 byte".to_string()
    } else {
        format!("{bytes} bytes")
    };
    if bytes == 0 {
        return format!("{name}{FACT_SEPARATOR}no arguments");
    }
    if args_first_line.is_empty() {
        return format!("{name}{FACT_SEPARATOR}{size}{FACT_SEPARATOR}{ARGS_KEPT_NO}");
    }
    let first = match args_first_line.char_indices().nth(ROW) {
        Some((end, _)) => format!("{}…", &args_first_line[..end]),
        None => args_first_line.to_string(),
    };
    format!("{name} {first}{FACT_SEPARATOR}{size}")
}

/// What a row of a broken call says of arguments the record did not keep.
const ARGS_KEPT_NO: &str = "arguments not kept";

/// A fact a saved session does not keep (a saved turn's time).
pub const NOT_KEPT: &str = "not kept";

/// Over the facts of a step or a page of the trace, its section's title.
pub const DETAILS: &str = "Details";

/// Over the bars of where a turn's time went (`TraceTurn::shares`).
pub const TIME_WENT: &str = "Where the time went";

/// Over the calls a request's reply made, each a row that opens its step.
pub const CALLS_MADE: &str = "Calls it made";

/// Over the calls a fold holds, each a row that opens its step.
pub const CALLS_HELD: &str = "Calls it holds";

/// Over the call a wait on you held, a row that opens its step.
pub const CALL_HELD: &str = "The call it held";

/// A node of the trace that was opened and is no longer drawn (taken back,
/// folded away).
pub const NODE_GONE: &str = "This node is no longer drawn.";

/// The Prompt node of a conversation's first request: nothing came before
/// it to compare with.
pub const INITIAL_PROMPT: &str = "Initial system prompt";

/// What a Prompt node says changed since the request before it: `System
/// prompt updated`, `Tools updated`, `Context updated` (the blocks added to
/// the system prompt), or a combination, `System prompt and tools updated`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn prompt_updated(system: bool, tools: bool, context: bool) -> String {
    let parts: Vec<&str> = [
        (system, "system prompt"),
        (tools, "tools"),
        (context, "context"),
    ]
    .into_iter()
    .filter_map(|(changed, noun)| changed.then_some(noun))
    .collect();
    let joined = match parts.as_slice() {
        [] => return INITIAL_PROMPT.to_string(),
        [one] => (*one).to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    let mut chars = joined.chars();
    let head: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!("{head}{} updated", chars.as_str())
}

/// How many of something, as a fact says it: `1 tool`, `3 tools`.
#[must_use]
pub fn count_of(n: usize, one: &str, many: &str) -> String {
    plural(u64::try_from(n).unwrap_or(u64::MAX), one, many)
}

/// Where a request is in the conversation: `turn 2 · request 3`, for the
/// zero-based turn 1.
#[must_use]
pub fn request_place(turn: usize, n: u32) -> String {
    format!("{}{FACT_SEPARATOR}request {n}", turn_place(turn))
}

/// A piece of a request sent as it was before: `unchanged since turn 1 ·
/// request 2`.
#[must_use]
pub fn unchanged_since(turn: usize, n: u32) -> String {
    format!("unchanged since {}", request_place(turn, n))
}

/// A piece of a request first sent as it is with this request.
pub const CHANGED_HERE: &str = "changed here";

/// What a request asked of the model's reasoning: `off`, the level it
/// named (`medium`), or a cap (`up to 2k tokens · high`); `not asked` when
/// it said nothing and the engine decides.
#[must_use]
pub fn reasoning_words(reasoning: Option<&model::Reasoning>) -> String {
    match reasoning {
        None => "not asked".to_string(),
        Some(model::Reasoning::Off) => "off".to_string(),
        Some(model::Reasoning::Effort(level)) => level.clone(),
        Some(model::Reasoning::Capped {
            tokens: limit,
            effort,
        }) => {
            let limit_words = format!(
                "up to {} tokens",
                tokens(u64::try_from(*limit).unwrap_or(u64::MAX))
            );
            match effort {
                Some(level) => format!("{limit_words}{FACT_SEPARATOR}{level}"),
                None => limit_words,
            }
        }
    }
}

/// Whether a request let the model answer or made it call a tool: `auto`,
/// `required`.
#[must_use]
pub const fn tool_choice_words(choice: model::ToolChoice) -> &'static str {
    match choice {
        model::ToolChoice::Auto => "auto",
        model::ToolChoice::Required => "a tool call, required",
    }
}

/// A page of the trace that shows a piece of a request the conversation no
/// longer keeps (its versions are kept to a bound).
pub const SENT_NOT_KEPT: &str = "Not kept: the conversation keeps what its requests were sent up to a bound, and this went first.";

/// The Diff of the conversation's first Prompt node.
pub const NOTHING_BEFORE: &str = "Nothing to compare with: the first request of the conversation.";

/// A request whose system prompt had nothing added to it.
pub const NOTHING_IN_SYSTEM: &str = "Nothing was added to the system prompt.";

/// A request that had nothing added at its end.
pub const NOTHING_AT_END: &str = "Nothing was added at its end.";

/// Over the part of a request's page that says what it was sent.
pub const SENT_WITH: &str = "Sent with this request";

/// Which turn a page of the trace is of, where a step says `step 3 of 7`:
/// `turn 2` for the zero-based turn 1.
#[must_use]
pub fn turn_place(turn: usize) -> String {
    format!("turn {}", turn + 1)
}

/// The time of day `at` was, on a clock `offset` from universal time:
/// `15:44:49`.
#[must_use]
pub fn time_of_day(at: std::time::SystemTime, offset: chrono::FixedOffset) -> String {
    chrono::DateTime::<chrono::Utc>::from(at)
        .with_timezone(&offset)
        .format("%H:%M:%S")
        .to_string()
}

/// What a request that wrote no text did, as its node says it: `Called 3
/// tools`.
#[must_use]
pub fn called_tools(count: usize) -> String {
    format!(
        "Called {count} {}",
        if count == 1 { "tool" } else { "tools" }
    )
}

/// A request that has written nothing yet, as its node says it.
pub const NO_REPLY_YET: &str = "No reply yet";

/// A request that ended having written nothing and made no call.
pub const NO_REPLY: &str = "No reply";

/// How long the turn stood waiting on you on one edge of a trace: the time
/// of one wait (`3.1s`), or how many and their total (`6 waits · 12.4s`).
#[must_use]
pub fn waited(count: usize, total_ms: u64) -> String {
    if count == 1 {
        duration(total_ms)
    } else {
        format!("{count} waits{FACT_SEPARATOR}{}", duration(total_ms))
    }
}

/// How long a request thought, as its node says it: `thought 4.2s`.
#[must_use]
pub fn thought_for(ms: u64) -> String {
    format!("thought {}", duration(ms))
}

/// What a fold of a reply's calls counts (the trace's `Fold` node): `6
/// files` when they are all reads (`noun`, a [`crate::turn::Verb`]'s fold
/// noun), else `6 calls`.
#[must_use]
pub fn folded_calls(count: usize, noun: Option<(&str, &str)>) -> String {
    let (one, many) = noun.unwrap_or(("call", "calls"));
    format!("{count} {}", if count == 1 { one } else { many })
}
