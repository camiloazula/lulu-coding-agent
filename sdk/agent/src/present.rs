//! The words every frontend says about a turn (design spec §8, §9.6, §9.10):
//! durations, token counts, the turn footer, a step's size and a failure's
//! rows, the file change an edit reports, and the problem titles with the
//! commands that fix them. Every frontend takes them from here (the TUI
//! first; ACP and one-shot as they show these parts of a turn), so an
//! editor and the terminal read a turn in the same words; how each lays
//! them out (colours, keys, rows) stays in the frontend.

use capabilities_core::{StatusRow, ToolIdentity};
use serde_json::Value;

/// The status glyphs a turn's words carry in every frontend (design spec
/// §5). The TUI's `Glyph` vocabulary draws these same symbols; one meaning
/// each.
pub mod glyph {
    /// Failed, followed by a cause and the next step.
    pub const FAILED: &str = "✗";
    /// Attention: the turn stopped before finishing.
    pub const INCOMPLETE: &str = "▲";
    /// A draft rejected and retried.
    pub const RETRIED: &str = "↻";
    /// A notice from Lulu.
    pub const NOTICE: &str = "→";
}

/// What lulu is, said after its version in the terminal's welcome and in the
/// app's About.
pub const TAGLINE: &str = "coding agent for local LLMs";

/// Between facts on one row: `5.4s · 1.8k in · 312 out`.
pub const FACT_SEPARATOR: &str = " · ";

/// What a first `esc` on an idle input with text says the second does: the
/// words the TUI's status row and the app's tray both show while it is armed
/// (the esc ladder's last step).
pub const ESC_AGAIN_TO_CLEAR: &str = "press esc again to clear";

/// What a first `ctrl+c` on an idle, empty input says the second does.
pub const CTRL_C_AGAIN_TO_EXIT: &str = "press ctrl+c again to exit";

/// A model's id by its short name, for a row too narrow for the whole of it:
/// the last path component of the id, up to its first `-` or `:`
/// (`nemotron-3.5-lightning` is `nemotron`, `mlx-community/Qwen3-30B` is
/// `Qwen3`). The TUI's status row and the app's tray both use it.
#[must_use]
pub fn short_model_name(id: &str) -> &str {
    let name = id.rsplit('/').next().unwrap_or(id);
    name.split(['-', ':'])
        .find(|part| !part.is_empty())
        .unwrap_or(name)
}

/// What a pill that holds an error offers: to show, and to hide, the raw words
/// behind it (an MCP server's status, a provider's failed model list or
/// connection test).
pub const SHOW_ERROR_LABEL: &str = "Show error";
pub const HIDE_ERROR_LABEL: &str = "Hide error";

/// A secret's stored value, never shown.
pub const SECRET_MASK: &str = "••••••••";

/// A count of models, as the connection test says what a server offers:
/// `1 model`, `12 models`.
#[must_use]
pub fn models(count: usize) -> String {
    match count {
        1 => "1 model".to_string(),
        n => format!("{n} models"),
    }
}

/// A setting with no value of its own, in exactly one of the words the design
/// spec (§8) allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unset<'a> {
    /// Unset, so the default applies; with the default's value when known.
    Default(Option<&'a str>),
    /// Unset, with no default.
    NotSet,
    /// A secret that is set: its mask, then `set`.
    Secret,
    /// A key that cannot be kept: the OS keyring is unavailable.
    KeyringUnavailable,
    /// A key being written to the OS keyring right now (the write is off the
    /// event loop, so the row says so until the keyring answers).
    Saving,
}

impl Unset<'_> {
    /// `default` or `60 seconds  default`, `not set`, `••••••••  set`, `no
    /// key needed`, `keyring unavailable`, `saving…`.
    #[must_use]
    pub fn render(self) -> String {
        match self {
            Unset::Default(None) => "default".to_string(),
            Unset::Default(Some(value)) => format!("{value}  default"),
            Unset::NotSet => "not set".to_string(),
            Unset::Secret => format!("{SECRET_MASK}  set"),
            Unset::KeyringUnavailable => "keyring unavailable".to_string(),
            Unset::Saving => "saving…".to_string(),
        }
    }
}

/// A duration given in milliseconds: `12ms` under a second, `1.2s` under a
/// minute (a whole second drops its `.0`: `14s`), `2m 05s` after. Rounds
/// down, so a value never reads as the next unit early.
#[must_use]
pub fn duration(ms: u64) -> String {
    if ms < 1_000 {
        return format!("{ms}ms");
    }
    if ms < 60_000 {
        let tenths = ms / 100;
        return match tenths % 10 {
            0 => format!("{}s", tenths / 10),
            tenth => format!("{}.{tenth}s", tenths / 10),
        };
    }
    let secs = ms / 1_000;
    format!("{}m {:02}s", secs / 60, secs % 60)
}

/// A counter that ticks once a second, such as the live line's: `0s`, `14s`,
/// `2m 05s`. It never drops to milliseconds, so the first second reads `0s`.
#[must_use]
pub fn whole_seconds(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_string();
    }
    duration(secs.saturating_mul(1_000))
}

/// How long ago something happened, `secs` seconds back: `just now`, `5m
/// ago`, `2h ago`, `yesterday`, `3 days ago`. Rounds down.
#[must_use]
pub fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "just now".to_string(),
        60..=3_599 => format!("{}m ago", secs / 60),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        86_400..=172_799 => "yesterday".to_string(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// [`ago`] for an RFC 3339 `timestamp` (a saved session's) seen at `now`;
/// `None` when it does not parse. A time ahead of `now` is `just now`.
#[must_use]
pub fn since(timestamp: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(timestamp).ok()?;
    let secs = now.signed_duration_since(then).num_seconds().max(0);
    Some(ago(u64::try_from(secs).unwrap_or_default()))
}

/// A token count: `312`, `1.8k`, `38k`, `1.2M`. One decimal below ten of a
/// unit, none above; rounds down, and a whole value drops its `.0`.
#[must_use]
pub fn tokens(n: u64) -> String {
    fn scaled(n: u64, unit: u64, suffix: char) -> String {
        if n < 10 * unit {
            let tenths = n / (unit / 10);
            match tenths % 10 {
                0 => format!("{}{suffix}", tenths / 10),
                tenth => format!("{}.{tenth}{suffix}", tenths / 10),
            }
        } else {
            format!("{}{suffix}", n / unit)
        }
    }
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => scaled(n, 1_000, 'k'),
        _ => scaled(n, 1_000_000, 'M'),
    }
}

/// A count as the context meter's card writes it: `840`, `1.4K`, `39.1K`,
/// `262K`, `1.2M`. One decimal below a hundred of a unit, none above;
/// rounds down, and a whole value drops its `.0`.
fn meter_tokens(n: usize) -> String {
    fn scaled(n: usize, unit: usize, suffix: char) -> String {
        if n < 100 * unit {
            let tenths = n / (unit / 10);
            match tenths % 10 {
                0 => format!("{}{suffix}", tenths / 10),
                tenth => format!("{}.{tenth}{suffix}", tenths / 10),
            }
        } else {
            format!("{}{suffix}", n / unit)
        }
    }
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => scaled(n, 1_000, 'K'),
        _ => scaled(n, 1_000_000, 'M'),
    }
}

/// The words after the context meter's percent in its card.
pub const OF_CONTEXT_USED: &str = "of context used";

/// An estimated count, as the context meter's card lists a part: `~1.4K`.
#[must_use]
pub fn approx_tokens(n: usize) -> String {
    format!("~{}", meter_tokens(n))
}

/// What the context meter's card says is used of the window: `~39.1K /
/// 262K`, the used count alone when the window is unknown (`0`).
#[must_use]
pub fn context_used(used: usize, window: usize) -> String {
    if window == 0 {
        approx_tokens(used)
    } else {
        format!("{} / {}", approx_tokens(used), meter_tokens(window))
    }
}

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
            tokens: cap,
            effort,
        }) => {
            let cap = format!(
                "up to {} tokens",
                tokens(u64::try_from(*cap).unwrap_or(u64::MAX))
            );
            match effort {
                Some(level) => format!("{cap}{FACT_SEPARATOR}{level}"),
                None => cap,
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

/// What ran a step, which decides the words its result gives (§9.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The model's call to a tool: its canonical identity, `None` for a
    /// tool with none (an MCP server's, a call to a missing tool).
    Call(Option<ToolIdentity>),
    /// The user's own command (`!cmd`): a run that keeps its whole output,
    /// because the user asked to see it.
    Shell,
}

/// The kind of step a size or a failure's rows depend on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Search,
    Run,
    Other,
}

impl Step {
    const fn kind(self) -> Kind {
        match self {
            Self::Call(Some(ToolIdentity::Read)) => Kind::Read,
            Self::Call(Some(
                ToolIdentity::TextSearch | ToolIdentity::AstSearch | ToolIdentity::WebSearch,
            )) => Kind::Search,
            Self::Call(Some(ToolIdentity::Bash)) | Self::Shell => Kind::Run,
            Self::Call(_) => Kind::Other,
        }
    }
}

/// What the meta of a `write` of the bytes the file already held says: it
/// changed nothing, so it is neither a new file nor a diff.
pub const UNCHANGED: &str = "unchanged";

/// Whether a result's `data` is a `write` that found the file as it would
/// leave it (the io tool's `unchanged` marker): its `after` is empty because
/// nothing was captured, not because the file is empty.
fn is_unchanged_write(data: &Value) -> bool {
    data.get("unchanged").and_then(Value::as_bool) == Some(true)
}

/// The verb a settled step of the tool `name` shows, where `label_verb` is the
/// one its call was labelled with: a `write` that changed nothing does not
/// `Create` anything, so it reads [`UNCHANGED_VERB`]. Every frontend says it.
#[must_use]
pub fn settled_verb(name: &str, label_verb: &str, result: Option<&str>) -> String {
    let unchanged = ToolIdentity::parse(name) == Some(ToolIdentity::Write)
        && result.is_some_and(write_unchanged);
    if unchanged {
        UNCHANGED_VERB.to_string()
    } else {
        label_verb.to_string()
    }
}

/// The verb of a `write` that left the file as it was.
pub const UNCHANGED_VERB: &str = "Write";

/// Whether `result` is a successful `write` that changed nothing. Such a
/// write has no [`file_change`] and its meta says [`UNCHANGED`].
#[must_use]
pub fn write_unchanged(result: &str) -> bool {
    serde_json::from_str::<Value>(result)
        .ok()
        .and_then(|parsed| parsed.get("data").map(is_unchanged_write))
        .unwrap_or(false)
}

/// What the live row says while the request has delivered no output for a
/// while (`AgentEvent::StreamQuiet`): the model may be writing a call the
/// engine sends whole when it is done, or be stuck. Said once, the same in
/// every frontend; the time quiet goes beside it.
pub const QUIET_CALL: &str = "writing a tool call, no output yet";

/// The size a settled step reports, the first half of its meta: `112
/// lines`, `4 matches` (`4+ matches` when the search was cut short), a
/// failed run's `exit 101` (the failing stage's code when an earlier stage
/// of its pipeline failed, `search failed (exit 2)` when only a search did),
/// a `write` of what the file held `unchanged`.
/// `None` when the result says no size.
#[must_use]
pub fn size(step: Step, failed: bool, result: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(result).ok()?;
    let data = parsed.get("data")?;
    if !failed && is_unchanged_write(data) {
        return Some(UNCHANGED.to_string());
    }
    let count = |key: &str| data.get(key).and_then(Value::as_u64);
    match (step.kind(), failed) {
        (Kind::Read, false) => count("lines").map(|n| plural(n, "line", "lines")),
        (Kind::Search, false) => count("count").map(|n| {
            let more = data.get("truncated").and_then(Value::as_bool) == Some(true);
            let noun = if n == 1 && !more { "match" } else { "matches" };
            format!("{n}{} {noun}", if more { "+" } else { "" })
        }),
        (Kind::Run, true) => {
            let exit = data.get("exit").and_then(Value::as_i64);
            let stage = data
                .get("pipe_status")
                .and_then(Value::as_array)
                .and_then(|stages| failing_stage(stages.iter().filter_map(Value::as_i64)));
            match (exit, stage) {
                // The line ended well and a search in it did not: the row
                // failed on that stage, and `exit 0` would say the opposite.
                (Some(0), Some(code)) => Some(format!("search failed (exit {code})")),
                (_, Some(code)) | (Some(code), None) => Some(format!("exit {code}")),
                (None, None) => None,
            }
        }
        _ => None,
    }
}

/// The stage of a pipeline a failed row is about, from its stages' exit codes
/// in order: the first that exited 2 or more (a program's own failure; a
/// search's 1 only says it matched nothing), else the first non-zero one.
/// A broken pipe (141, `grep … | head`) is neither.
fn failing_stage(stages: impl Iterator<Item = i64> + Clone) -> Option<i64> {
    let real = |code: &i64| *code != 0 && *code != BROKEN_PIPE;
    stages
        .clone()
        .find(|code| *code >= 2 && real(code))
        .or_else(|| stages.into_iter().find(real))
}

/// The exit code of a stage that wrote into a pipe nobody reads any more
/// (`SIGPIPE`, 128 + 13).
const BROKEN_PIPE: i64 = 141;

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A settled step's meta (§9.6): its size, then its time, `112 lines ·
/// 12ms`, a failed run's `exit 101 · 2.1s`; either alone when the other is
/// unknown (a replayed step has no time), empty when both are.
#[must_use]
pub fn meta(step: Step, failed: bool, result: &str, elapsed_ms: Option<u64>) -> String {
    let mut facts: Vec<String> = size(step, failed, result).into_iter().collect();
    facts.extend(elapsed_ms.map(duration));
    facts.join(FACT_SEPARATOR)
}

/// A settled step's words and its meta on one line, as a title carries
/// them where there is no column for the meta: `Read src/main.rs · 112
/// lines · 12ms`.
#[must_use]
pub fn with_meta(words: &str, meta: &str) -> String {
    if meta.is_empty() {
        words.to_string()
    } else {
        format!("{words}{FACT_SEPARATOR}{meta}")
    }
}

/// One row under a step: a line of what it printed, or of its error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputRow {
    pub text: String,
    /// The row is the step's error, not its output.
    pub error: bool,
}

/// Why a step settled without its own end (§9.6, §9.11): the user denied
/// the call.
pub const STEP_DENIED: &str = "Denied by you";

/// How a step ends that the run itself refused to run (a guard, `Held`): the
/// words of the outcome, beside [`STEP_DENIED`]. What lulu did and why is
/// [`crate::Held::notice`].
pub const STEP_HELD: &str = "Held by lulu";

/// What the row of a step that was held says where its size and time would
/// be: nothing ran, so there are none. [`STEP_HELD`] in lower case, as a meta
/// slot reads (a test keeps the two one).
pub const HELD_META: &str = "held by lulu";

/// Why a step settled without its own end: the turn stopped (Esc, a deny's
/// stop, a failed run) while it ran.
pub const STEP_STOPPED: &str = "Stopped before it finished";

/// Why a step settled without its own end: the turn finished (or ended
/// incomplete) and the step never reported a result.
pub const STEP_NO_RESULT: &str = "Ended without a result";

/// What a running command's output says when the tool shows no more of it
/// until it ends (its budget for what it shows while it runs is spent).
pub const OUTPUT_AT_END: &str = "More output when the command ends";

/// What a step that settled without its output in its result says above the
/// lines it printed before.
pub const PARTIAL_OUTPUT: &str = "What it printed before it ended:";

/// The tag of a `bash` step that started a background job, for a frontend
/// that tags it.
pub const BACKGROUND: &str = "background";

/// What a `wait` or a `stop` step's link to the `bash` step that started its
/// job reads before the step.
pub const STARTED_BY: &str = "Started by";

/// What a `bash` step's link to the `wait` and `stop` steps of its job reads
/// before the steps.
pub const WAITED_BY: &str = "Waited on by";

/// The words a turn you stopped closes on (§9.10), before how long it ran:
/// a choice of yours, not a failure.
pub const STOPPED_BY_YOU: &str = "Stopped by you";

/// `Stopped by you after 12s`.
#[must_use]
pub fn stopped_by_you(elapsed_ms: u64) -> String {
    format!("{STOPPED_BY_YOU} after {}", duration(elapsed_ms))
}

/// The result a step settled without its own end carries: a failure whose
/// error is `why` ([`STEP_DENIED`], [`STEP_STOPPED`], [`STEP_NO_RESULT`]), so
/// its `└` row reads it the way a failed call's does, in every frontend.
#[must_use]
pub fn unfinished_step(why: &str) -> String {
    capabilities_core::error_envelope(why)
}

/// Whether `result` is one a step settled without its own end carries
/// ([`unfinished_step`]): there is no tool output behind it.
#[must_use]
pub fn is_unfinished_step(result: &str) -> bool {
    [STEP_DENIED, STEP_STOPPED, STEP_NO_RESULT]
        .into_iter()
        .any(|why| result == unfinished_step(why))
}

/// The rows under a settled step (§9.6): only for a failure, where they say
/// why. A failed run shows the last 3 lines of its output (else of its
/// error), any other failed step its whole error. The user's own `!cmd`
/// keeps its output: all of it when it worked, its whole error when it
/// printed nothing.
#[must_use]
pub fn output(step: Step, failed: bool, result: &str) -> Vec<OutputRow> {
    let parsed: Option<Value> = serde_json::from_str(result).ok();
    let field = |key: &str| {
        parsed
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .map(ToString::to_string)
    };
    let shell = step == Step::Shell;
    if !failed {
        if !shell {
            return Vec::new();
        }
        // Every line, blank ones too: it is what the command printed.
        return field("summary")
            .unwrap_or_default()
            .lines()
            .map(|line| OutputRow {
                text: line.to_string(),
                error: false,
            })
            .collect();
    }
    let run = step.kind() == Kind::Run;
    let run_output = parsed
        .as_ref()
        .and_then(|value| value.pointer("/data/output"))
        .and_then(Value::as_str)
        .filter(|output| run && !output.trim().is_empty());
    if let Some(output) = run_output {
        return last_lines(output, 3, false);
    }
    let error = field("error")
        .or_else(|| field("summary"))
        .unwrap_or_else(|| result.to_string());
    last_lines(&error, if run && !shell { 3 } else { usize::MAX }, true)
}

/// The last `keep` non-blank lines of `text`.
fn last_lines(text: &str, keep: usize, error: bool) -> Vec<OutputRow> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let skip = lines.len().saturating_sub(keep);
    lines
        .into_iter()
        .skip(skip)
        .map(|line| OutputRow {
            text: line.to_string(),
            error,
        })
        .collect()
}

/// The file an `edit` or `write` changed, as its result reports it (§9.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// The file before the call; `None` for a file the call created.
    pub before: Option<String>,
    pub after: String,
}

impl FileChange {
    /// The lines the change added and removed, `(+A, −D)`: a created file
    /// adds all of its lines.
    #[must_use]
    pub fn line_changes(&self) -> (usize, usize) {
        let before = self.before.as_deref().unwrap_or("");
        similar::TextDiff::from_lines(before, self.after.as_str())
            .iter_all_changes()
            .fold((0, 0), |(added, removed), change| match change.tag() {
                similar::ChangeTag::Insert => (added + 1, removed),
                similar::ChangeTag::Delete => (added, removed + 1),
                similar::ChangeTag::Equal => (added, removed),
            })
    }
}

/// The file change a successful `edit` or `write` result reports, or `None`
/// when the call is neither, failed, or carries no text to compare. A capture
/// cut at its limit is `truncated`, not `ok`, so it has no diff rather than a
/// wrong one.
#[must_use]
pub fn file_change(tool: ToolIdentity, result: &str) -> Option<FileChange> {
    if !matches!(tool, ToolIdentity::Edit | ToolIdentity::Write) {
        return None;
    }
    let parsed: Value = serde_json::from_str(result).ok()?;
    if parsed.get("code").and_then(Value::as_str) != Some("ok") {
        return None;
    }
    let data = parsed.get("data")?;
    // A write of what the file held changed nothing: no diff, whatever its
    // `after` leaves out.
    if is_unchanged_write(data) {
        return None;
    }
    let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_string);
    let created = data.get("created").and_then(Value::as_bool) == Some(true);
    let before = match tool {
        ToolIdentity::Edit => Some(text("before")?),
        _ if created => None,
        _ => text("before"),
    };
    Some(FileChange {
        path: text("path")?,
        before,
        after: text("after")?,
    })
}

/// One line summing up a call an approval asks about when it has no better
/// preview (§9.11): the path of a file tool, the skill a trust prompt names,
/// else the call's first argument. Values are quoted so the line reads as
/// the thing being allowed; a skill's trust prompt names the skill rather
/// than its hash.
#[must_use]
pub fn approval_summary(name: &str, args: &Value) -> String {
    match ToolIdentity::parse(name) {
        Some(identity) if identity.uses_path_arg() => {
            let path = args.get("path").and_then(Value::as_str).unwrap_or("");
            format!("\"{path}\"")
        }
        Some(ToolIdentity::UseSkill) => {
            // Name the skill being trusted, not its hash: the generic object
            // summary below would take the alphabetically-first key
            // (`content_hash`), leaving the user approving blind.
            let skill = args.get("skill").and_then(Value::as_str).unwrap_or("");
            let root = args.get("root").and_then(Value::as_str).unwrap_or("");
            let dir = args.get("directory").and_then(Value::as_str).unwrap_or("");
            format!("{root} skill \"{skill}\" ({dir})")
        }
        _ => {
            if let Some(path) = args.get("path").and_then(Value::as_str) {
                return format!("\"{path}\"");
            }
            if let Value::Object(map) = args {
                if let Some((key, value)) = map.iter().next() {
                    let shown = match value {
                        Value::String(text) => {
                            let cut: String = text.chars().take(60).collect();
                            format!("\"{cut}\"")
                        }
                        other => other.to_string(),
                    };
                    return format!("{key}: {shown}");
                }
            }
            String::new()
        }
    }
}

/// An approval's first choice (§9.11): run this call.
pub const ALLOW_ONCE: &str = "Allow once";

/// The words around the rule of `Allow <rule> for this session` (§9.11),
/// for a frontend that styles the rule apart; [`allow_for_session`] joins
/// them.
pub const ALLOW_FOR_SESSION: [&str; 2] = ["Allow ", " for this session"];

/// An approval's last choice (§9.11): the call is denied and the turn stops,
/// so the user says why in their next message, which resumes it.
pub const DENY_AND_SAY_WHY: &str = "Deny, and tell Lulu why";

/// `Allow cargo test for this session`: allow every call the session rule
/// `rule` covers until the session ends.
#[must_use]
pub fn allow_for_session(rule: &str) -> String {
    let [before, after] = ALLOW_FOR_SESSION;
    format!("{before}{rule}{after}")
}

/// One row of what made a command risky, under the command (§9.11), the
/// same in every frontend: the reason, where the finding is about an
/// argument that argument, and where the guard knows a way out what to do
/// instead (`deletes your home directory · ~`, `throws away uncommitted
/// changes · instead, stash the changes first`).
#[must_use]
pub fn risk_row(finding: &model::RiskFinding) -> String {
    let mut row = finding.reason.clone();
    if let Some(target) = &finding.target {
        row.push_str(FACT_SEPARATOR);
        row.push_str(target);
    }
    if let Some(instead) = &finding.instead {
        row.push_str(FACT_SEPARATOR);
        row.push_str("instead, ");
        row.push_str(instead);
    }
    row
}

/// How the shell guard read a command (§9.11, under `why am I asked?`): one
/// row per line of the guard's own account, each program with what it was
/// read as, its arguments and where each lands, and what it found. The
/// command and the verdict are left out, since the card shows the command
/// and one row per finding already. Read against `workspace` as the folder
/// the line runs in, with the shell the session runs `bash` with. Empty when
/// the guard has nothing to say (an empty line).
#[must_use]
pub fn reading_rows(command: &str, workspace: &std::path::Path) -> Vec<String> {
    use milo_guards::shell::{explain, Shell};
    let shell = Shell::for_program(&capabilities_core::shell_program()).unwrap_or(Shell::Posix);
    let paths = capabilities_core::guard_paths::guard_paths_in(
        workspace,
        std::env::home_dir(),
        &[workspace.to_path_buf()],
        config::StorageDirs::lulu_home().root(),
    );
    explain(command, shell, &paths)
        .to_string()
        .lines()
        .filter(|row| !(row.starts_with("line (") || row.starts_with("verdict: ")))
        .map(str::to_string)
        .collect()
}

/// A problem a turn ends in (§9.10), for its title and the commands that
/// fix it. Each frontend adds the cause and its own way to redo the turn
/// (the TUI's `enter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The model stopped before finishing; `again` on the second strike,
    /// when nothing resumes the turn on its own any more.
    Incomplete { again: bool },
    /// The run failed.
    Failed,
    /// The model's server ran out of memory for the request.
    OutOfMemory,
    /// The session layer could not run the turn.
    NotRun,
    /// The agent itself stopped: nothing in the session can run again.
    AgentGone,
}

/// A command that fixes a problem and what it does: `/retry start over`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hint {
    pub command: &'static str,
    pub words: &'static str,
}

const RETRY_START_OVER: Hint = Hint {
    command: "/retry",
    words: "start over",
};
const MODEL_TRY_ANOTHER: Hint = Hint {
    command: "/model",
    words: "try another model",
};
const MODEL_CHANGE_PROVIDER: Hint = Hint {
    command: "/model",
    words: "change provider",
};
const COMPACT_SHRINK: Hint = Hint {
    command: "/compact",
    words: "shrink the conversation",
};
const MODEL_CAP_WINDOW: Hint = Hint {
    command: "/model",
    words: "cap the context window",
};
const EXIT_QUIT: Hint = Hint {
    command: "/exit",
    words: "quit",
};

impl Problem {
    /// Every problem, the second strike included.
    pub const ALL: [Self; 6] = [
        Self::Incomplete { again: false },
        Self::Incomplete { again: true },
        Self::Failed,
        Self::OutOfMemory,
        Self::NotRun,
        Self::AgentGone,
    ];

    /// The problem a turn's [`crate::AgentEvent::Error`] is, by its source;
    /// `None` for a cancel, which is a stop, not a problem.
    #[must_use]
    pub const fn of_error(source: crate::AgentErrorSource) -> Option<Self> {
        match source {
            crate::AgentErrorSource::Run => Some(Self::Failed),
            crate::AgentErrorSource::OutOfMemory => Some(Self::OutOfMemory),
            crate::AgentErrorSource::Agent => Some(Self::NotRun),
            crate::AgentErrorSource::Cancel => None,
        }
    }

    /// The problem a turn that failed ([`crate::turn::Block::Failed`]) is,
    /// by where it failed.
    #[must_use]
    pub const fn of_failure(failure: crate::turn::Failure) -> Self {
        match failure {
            crate::turn::Failure::Run => Self::Failed,
            crate::turn::Failure::OutOfMemory => Self::OutOfMemory,
            crate::turn::Failure::Session => Self::NotRun,
        }
    }

    /// The problem an incomplete turn is.
    #[must_use]
    pub const fn incomplete(ending: &crate::TurnIncomplete) -> Self {
        Self::Incomplete {
            again: ending.recovery_spent,
        }
    }

    /// The title after the glyph: `Stopped before finishing`, `The turn
    /// failed`, `The server ran out of memory`, `Lulu could not run the
    /// turn`, `The agent stopped unexpectedly`.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Incomplete { again: false } => crate::runtime::INCOMPLETE_TITLE,
            Self::Incomplete { again: true } => crate::runtime::INCOMPLETE_TITLE_AGAIN,
            Self::Failed => "The turn failed",
            Self::OutOfMemory => "The server ran out of memory",
            Self::NotRun => "Lulu could not run the turn",
            Self::AgentGone => "The agent stopped unexpectedly",
        }
    }

    /// The commands after the frontend's own redo, in order. A server out of
    /// memory needs a smaller prompt: shrink the conversation now, or cap the
    /// window so lulu keeps it smaller from here on.
    #[must_use]
    pub const fn hints(self) -> &'static [Hint] {
        match self {
            Self::Incomplete { .. } => &[RETRY_START_OVER, MODEL_TRY_ANOTHER],
            Self::Failed | Self::NotRun => &[MODEL_CHANGE_PROVIDER],
            Self::OutOfMemory => &[COMPACT_SHRINK, MODEL_CAP_WINDOW],
            Self::AgentGone => &[EXIT_QUIT],
        }
    }

    /// What a frontend with buttons offers after this problem, first the one
    /// to press (§9.10): the way to redo the turn where there is one
    /// ([`Self::redo`]), then one for each command of [`Self::hints`] that is
    /// an action (`/exit` is not).
    #[must_use]
    pub const fn ways(self) -> &'static [Way] {
        match self {
            Self::Incomplete { again: false } => {
                &[Way::Resume, Way::StartOver, Way::TryAnotherModel]
            }
            Self::Incomplete { again: true } => &[Way::StartOver, Way::TryAnotherModel],
            Self::Failed => &[Way::TryAgain, Way::ChangeProvider],
            Self::OutOfMemory => &[Way::TryAgain, Way::Compact, Way::CapWindow],
            Self::NotRun => &[Way::ChangeProvider],
            Self::AgentGone => &[],
        }
    }

    /// The glyph before the title: `▲` for a turn that stopped early, `✗`
    /// for a failure.
    #[must_use]
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Incomplete { .. } => glyph::INCOMPLETE,
            Self::Failed | Self::OutOfMemory | Self::NotRun | Self::AgentGone => glyph::FAILED,
        }
    }

    /// How a frontend without the TUI's `enter` offers the redo, in words
    /// that name what to do, never a key: `send a message to resume` (a
    /// first stall), `/retry try again` (a failed run). `None` where the
    /// TUI offers no redo either.
    #[must_use]
    pub const fn redo(self) -> Option<&'static str> {
        match self {
            Self::Incomplete { again: false } => Some("send a message to resume"),
            Self::Failed | Self::OutOfMemory => Some("/retry try again"),
            Self::Incomplete { again: true } | Self::NotRun | Self::AgentGone => None,
        }
    }

    /// The problem as plain text (§8: glyph and title, one line of cause,
    /// then the way forward), for a frontend that draws no rows:
    ///
    /// ```text
    /// ▲ Stopped before finishing
    /// It said "Let me read the rest:" but made no tool call.
    /// send a message to resume · /retry start over · /model try another model
    /// ```
    ///
    /// With `hints` false the way-forward line is left out.
    #[must_use]
    pub fn text(self, cause: &str, hints: bool) -> String {
        let mut lines = vec![format!("{} {}", self.glyph(), self.title())];
        let cause = sentence(cause);
        if !cause.is_empty() {
            lines.push(cause);
        }
        if hints {
            let way: Vec<String> = self
                .redo()
                .map(str::to_string)
                .into_iter()
                .chain(
                    self.hints()
                        .iter()
                        .map(|hint| format!("{} {}", hint.command, hint.words)),
                )
                .collect();
            if !way.is_empty() {
                lines.push(way.join(FACT_SEPARATOR));
            }
        }
        lines.join("\n")
    }
}

/// One thing a button after a problem does (§9.10): the same ways the TUI
/// offers as `enter` and as commands, worded for a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Send the message that resumes the turn that stopped early.
    Resume,
    /// Run the question that failed again (`/retry`).
    TryAgain,
    /// Run the last question again from scratch (`/retry`).
    StartOver,
    /// Choose another model (`/model`).
    TryAnotherModel,
    /// Choose another provider (`/model`).
    ChangeProvider,
    /// Shrink the conversation (`/compact`).
    Compact,
    /// Cap the model's context window so lulu keeps requests smaller
    /// (`/model`).
    CapWindow,
}

impl Way {
    /// The button's label; one that opens a chooser ends in `…`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Resume => "Resume",
            Self::TryAgain => "Try again",
            Self::StartOver => "Start over",
            Self::TryAnotherModel => "Try another model…",
            Self::ChangeProvider => "Change provider…",
            Self::Compact => "Compact the conversation",
            Self::CapWindow => "Cap the context window…",
        }
    }

    /// The command that does the same, as the TUI offers it; `None` for
    /// resuming, which is any message.
    #[must_use]
    pub const fn command(self) -> Option<&'static str> {
        match self {
            Self::Resume => None,
            Self::TryAgain | Self::StartOver => Some("/retry"),
            Self::TryAnotherModel | Self::ChangeProvider | Self::CapWindow => Some("/model"),
            Self::Compact => Some("/compact"),
        }
    }
}

/// `text` as a sentence (§8's one line of cause): its whitespace folded,
/// its first letter upper case (a mixed-case first word, a name like `oMLX`,
/// keeps its spelling), a full stop at the end.
#[must_use]
pub fn sentence(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    // A first word already in mixed case is a name (`oMLX`, `iOS`, `macOS`)
    // and keeps its spelling.
    let first_word = text.split(' ').next().unwrap_or("");
    let named = first_word.chars().skip(1).any(char::is_uppercase);
    let mut out: String = if named {
        text.clone()
    } else {
        first.to_uppercase().chain(chars).collect()
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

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
    setting: Setting,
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

/// A session setting a command changes (§9.9): the permission mode, the
/// reasoning effort or the convention profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Mode,
    Effort,
    Thinking,
    Profile,
}

impl Setting {
    /// Its name at the start of a notice: `Permission mode`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mode => "Permission mode",
            Self::Effort => "Effort",
            Self::Thinking => "Thinking",
            Self::Profile => "Profile",
        }
    }

    /// Its name inside a notice: `permission mode`.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Mode => "permission mode",
            Self::Effort => "effort",
            Self::Thinking => "thinking",
            Self::Profile => "profile",
        }
    }
}

/// The reasoning a session runs at, in the words every frontend shows:
/// `Thinking: on · Effort: low`, `Thinking: off` (the effort is
/// kept, but without thinking there is none to show), or just
/// `Effort: low` on an engine with no independent thinking switch, where there
/// is no `thinking` to show; empty with neither. `thinking` is `Some` only
/// for an engine that has the switch.
#[must_use]
pub fn reasoning(thinking: Option<&str>, effort: Option<&str>) -> String {
    match (thinking, effort) {
        (Some("off"), _) => "Thinking: off".to_string(),
        (Some(state), Some(level)) => {
            format!("Thinking: {state}{FACT_SEPARATOR}Effort: {level}")
        }
        (Some(state), None) => format!("Thinking: {state}"),
        (None, Some(level)) => format!("Effort: {level}"),
        (None, None) => String::new(),
    }
}

/// The reasoning in one or two words, for a place that already says it is
/// the reasoning (the app's tray, behind its brain icon): the effort's title
/// while thinking is on or has no switch (`Low`), `Off` while thinking is
/// off, `On` where there is a switch and no effort; empty with neither. The
/// full sentence is [`reasoning`]'s.
#[must_use]
pub fn reasoning_brief(thinking: Option<&str>, effort: Option<&str>) -> String {
    match (thinking, effort) {
        (Some("off"), _) => "Off".to_string(),
        (_, Some(level)) => effort_title(level),
        (Some(state), None) => effort_title(state),
        (None, None) => String::new(),
    }
}

/// An effort level, or a thinking state, as a choice's name: `xhigh` is
/// `Extra`, any other its own word with a capital (`none` is `None`, `max`
/// is `Max`, `on` is `On`).
#[must_use]
pub fn effort_title(level: &str) -> String {
    if level == "xhigh" {
        return "Extra".to_string();
    }
    let mut chars = level.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What `/thinking` says where the engine has no independent thinking switch
/// recorded: it reports that instead of mapping `on` or `off` onto some effort
/// level.
pub const THINKING_UNSUPPORTED: &str = "This engine has no independent thinking switch: lulu has not detected it yet or has no recorded off switch for it. Use /effort to set how much it reasons.";

/// What `/effort` says where the engine ignores a reasoning-effort hint (its
/// profile records it, measured or documented) or the model's list says it
/// takes none: there is no level to set, and lulu sends none. `/thinking`
/// still works where the engine has a switch.
pub const EFFORT_IGNORED: &str = "This engine or model takes no reasoning-effort hint, so there is no effort to set and lulu sends none. Use /thinking to turn its thinking on or off where it has a switch.";

/// What `/effort` says where lulu cannot tell which levels the engine or model
/// takes (no list read for it, no engine row, none declared): it offers and
/// sends none, because it will not claim a control it cannot back (#356).
pub const EFFORT_UNKNOWN: &str = "lulu does not know which reasoning-effort levels this engine or model takes, so it offers and sends none. Declare them under the provider in your config (effort_levels: [low, medium, high]; names the protocol does not have are ignored), or run `lulu engine check --efforts` to find out.";

/// An effort notice said while thinking is off: the level
/// is stored, and applies once thinking is turned on.
#[must_use]
pub fn applies_when_thinking_is_on(notice: &str) -> String {
    format!("{notice}; it applies when thinking is on")
}

/// The notice for a change the session took that could not be saved yet,
/// because the agent is rebuilding for `waiting` (§9.9): `Permission mode is
/// bypass for this session; not saved while waiting for model change`.
/// A change is saved as the default otherwise ([`saved_as_default`]).
#[must_use]
pub fn for_this_session_only(setting: Setting, value: &str, waiting: &str) -> String {
    format!(
        "{} is {value} for this session; not saved while waiting for {waiting}",
        setting.label()
    )
}

/// The notice for a change saved as the default (§9.9): `Saved as default:
/// effort high for openai`; `for` names the provider an effort is saved
/// for.
#[must_use]
pub fn saved_as_default(setting: Setting, value: &str, provider: Option<&str>) -> String {
    let mut notice = format!("Saved as default: {} {value}", setting.words());
    if let Some(provider) = provider {
        notice.push_str(" for ");
        notice.push_str(provider);
    }
    notice
}

/// What a convention profile reads, after its notice (§9.9): `it reads
/// AGENTS.md and the skills in .agents/skills`.
#[must_use]
pub fn profile_reads(profile: config::Profile) -> String {
    if profile.instruction_files().is_empty() && profile.skill_roots().is_empty() {
        return "it reads no guide and no skills".to_string();
    }
    format!(
        "it reads {} and the skills in {}",
        profile.instruction_files().join(", "),
        profile.skill_roots().join(", ")
    )
}

/// The aside card's title (§9.17).
pub const ASIDE: &str = "Aside";

/// What `/aside` with no question says (§9.17).
pub const ASIDE_NEEDS_QUESTION: &str = "Ask a question after /aside.";

/// The notice an aside's answer follows (§9.17): `Aside · <question>`.
#[must_use]
pub fn aside_notice(question: &str) -> String {
    format!("{ASIDE}{FACT_SEPARATOR}{question}")
}

/// The question before a session is deleted (§9.11), without its `?`:
/// `Delete session 3fa2c1`.
#[must_use]
pub fn delete_session(id: &str) -> String {
    format!("Delete session {id}")
}

/// A session cannot be deleted while a turn of it runs: its save would bring
/// it back (`docs/design/sessions.md`).
#[must_use]
pub fn session_in_use(id: &str) -> String {
    format!("Session {id} is in use; finish or cancel the turn first.")
}

/// Another lulu process holds the session's writer lock
/// (`capabilities_core::MemoryError::Busy`): it cannot be opened, saved,
/// cleared or deleted here (`docs/design/sessions.md`, "One agent writes a
/// session").
#[must_use]
pub const fn session_open_elsewhere() -> &'static str {
    "This session is open in another lulu window or editor."
}

/// A session memory error as a frontend says it: a session another lulu
/// process holds in [`session_open_elsewhere`]'s words, any other as it reads.
#[must_use]
pub fn memory_failure(error: &capabilities_core::MemoryError) -> String {
    match error {
        capabilities_core::MemoryError::Busy(_) => session_open_elsewhere().to_string(),
        error => error.to_string(),
    }
}

/// A delete named a session that is not saved.
#[must_use]
pub fn session_not_found(id: &str) -> String {
    format!("Session not found: {id}")
}

/// The memory capability could not delete a session, for `why`.
#[must_use]
pub fn session_delete_failed(why: &str) -> String {
    format!("Delete failed: {why}")
}

/// `Session deleted: 3fa2c1`.
#[must_use]
pub fn session_deleted(id: &str) -> String {
    format!("Session deleted: {id}")
}

/// `/archive` before the first message is saved: there is no session to put
/// away.
pub const ARCHIVE_NOTHING_SAVED: &str =
    "Nothing is saved yet to archive; send a message first, then archive the session.";

/// `Archived Bridge rewrite`: the session `title` was put away.
#[must_use]
pub fn session_archived(title: &str) -> String {
    format!("Archived {title}")
}

/// `Restored Bridge rewrite`: the session `title` was taken back.
#[must_use]
pub fn session_restored(title: &str) -> String {
    format!("Restored {title}")
}

/// The memory capability could not archive (or, with `archived` false,
/// restore) a session, for `why`.
#[must_use]
pub fn session_archive_failed(archived: bool, why: &str) -> String {
    let verb = if archived { "Archive" } else { "Restore" };
    format!("{verb} failed: {why}")
}

/// What pinning a session not saved yet says: there is nothing to pin.
pub const PIN_NOTHING_SAVED: &str =
    "Nothing is saved yet to pin; send a message first, then pin the session.";

/// `Pinned Bridge rewrite`: the session `title` was pinned.
#[must_use]
pub fn session_pinned(title: &str) -> String {
    format!("Pinned {title}")
}

/// `Unpinned Bridge rewrite`: the pin of the session `title` was taken off.
#[must_use]
pub fn session_unpinned(title: &str) -> String {
    format!("Unpinned {title}")
}

/// The memory capability could not pin (or, with `pinned` false, unpin) a
/// session, for `why`.
#[must_use]
pub fn session_pin_failed(pinned: bool, why: &str) -> String {
    let verb = if pinned { "Pin" } else { "Unpin" };
    format!("{verb} failed: {why}")
}

/// The answer to `/title` with no words.
pub const TITLE_USAGE: &str = "Usage: /title <words>, or /title --clear for the first message";

/// The flag that takes a title back, so the session is called its first
/// message again.
pub const TITLE_CLEAR_FLAG: &str = "--clear";

/// `/title --clear`: the session is called its first message again.
pub const TITLE_CLEARED: &str = "Session title cleared; it is called its first message again.";

/// `/title` before the first message is saved: there is no session to name.
pub const TITLE_NOTHING_SAVED: &str =
    "Nothing is saved yet to title; send a message first, then name the session.";

/// The answer to `/title`: `Session titled: Bridge rewrite`.
#[must_use]
pub fn title_set(title: &str) -> String {
    format!("Session titled: {title}")
}

/// `/title` could not name the session, for `why`.
#[must_use]
pub fn title_failed(why: &str) -> String {
    format!("Could not title the session: {why}")
}

/// A worktree was asked for and `git` is not installed.
pub const WORKTREE_NO_GIT: &str = "A worktree needs git, and git was not found.";

/// A read of a folder's git state ran past its time and was stopped.
pub const GIT_TOO_SLOW: &str = "git took too long and was stopped.";

/// A worktree was asked for in a folder that is not in a git repository.
pub const WORKTREE_NOT_A_REPOSITORY: &str =
    "A worktree needs a git repository; this folder is not in one.";

/// A worktree was asked for in a repository with no commit: there is no
/// `HEAD` to start from.
pub const WORKTREE_NO_COMMIT: &str =
    "A worktree starts from a commit, and this repository has none yet.";

/// A session leaves its worktree and another session still works in it.
pub const WORKTREE_IN_USE: &str = "The worktree stays: another session still works in it.";

/// A worktree's folder is gone, so `git` cannot be asked anything in it.
#[must_use]
pub fn worktree_folder_gone(folder: &str) -> String {
    format!("{folder} is gone.")
}

/// `2 worktrees with uncommitted files kept`: what a batch of leavings did not
/// remove, because it does not ask.
#[must_use]
pub fn worktrees_kept(count: usize) -> String {
    match count {
        1 => "1 worktree with uncommitted files kept".to_string(),
        n => format!("{n} worktrees with uncommitted files kept"),
    }
}

/// `2 worktrees kept: other sessions work in them`.
#[must_use]
pub fn worktrees_in_use(count: usize) -> String {
    match count {
        1 => "1 worktree kept: another session works in it".to_string(),
        n => format!("{n} worktrees kept: other sessions work in them"),
    }
}

/// The terminal's question about a deleted session's worktree that has files
/// not committed (`enter` deletes it, `esc` keeps it): `Delete the worktree of
/// 3fa2c1?`
#[must_use]
pub fn worktree_delete_question(session_id: &str) -> String {
    format!("Delete the worktree of {session_id}?")
}

/// The title has nothing a branch can be named after.
pub const WORKTREE_NO_NAME: &str = "The title has no letters or digits to name a branch with.";

/// A worktree of this name is there already.
#[must_use]
pub fn worktree_exists(name: &str) -> String {
    format!("A worktree named {name} is there already.")
}

/// The branch of a session's worktree is not one lulu made, so it keeps its
/// name.
#[must_use]
pub fn worktree_not_ours(branch: &str) -> String {
    format!("The worktree is on {branch}, which lulu did not make; the branch keeps its name.")
}

/// The branch has commits of its own, so it keeps its name.
#[must_use]
pub fn worktree_has_commits(branch: &str) -> String {
    format!("{branch} has commits of its own; the branch keeps its name.")
}

/// The branch was pushed, so it keeps its name.
#[must_use]
pub fn worktree_pushed(branch: &str) -> String {
    format!("{branch} was pushed; the branch keeps its name.")
}

/// A branch of the name the title would give is there already.
#[must_use]
pub fn worktree_taken(branch: &str) -> String {
    format!("A branch named {branch} is there already; the worktree's keeps its name.")
}

/// `git` could not make, rename or remove a worktree, for `why`.
#[must_use]
pub fn worktree_failed(why: &str) -> String {
    format!("Worktree failed: {why}")
}

/// A `!cmd` was typed in a session whose folder is gone: nothing ran.
#[must_use]
pub fn shell_folder_gone(folder: &str) -> String {
    format!("The folder of this session is gone ({folder}); the command was not run.")
}

/// A saved session ran in a worktree whose folder is gone: it runs in the
/// project's folder now.
#[must_use]
pub fn worktree_gone(folder: &str) -> String {
    format!("The worktree of this session is gone ({folder}); it runs in the project's folder.")
}

/// A session's worktree was removed; its branch stays.
#[must_use]
pub fn worktree_removed(branch: Option<&str>) -> String {
    match branch {
        Some(branch) => format!("Removed the worktree; {branch} is kept."),
        None => "Removed the worktree.".to_string(),
    }
}

/// What a worktree with uncommitted changes asks before it goes, under the
/// ask's title: the files (`lines` are `git status --porcelain`'s, the first
/// few named) and that the branch is kept.
#[must_use]
pub fn worktree_uncommitted(lines: &[String]) -> String {
    const NAMED: usize = 3;
    let names: Vec<&str> = lines
        .iter()
        .take(NAMED)
        .map(|line| line.get(3..).unwrap_or(line).trim())
        .collect();
    let tail = match lines.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Uncommitted: {}{tail}. Remove deletes them; the branch is kept.",
        names.join(", ")
    )
}

/// A project of the user's config, as a notice names it: by its name
/// (`"lulu"`), or by its place in the list, counted from 1, when it has none
/// (`number 2`). The name is from a file, so a client passes the words
/// through its sanitiser.
#[must_use]
pub fn project_entry(name: &str, position: usize) -> String {
    let name = name.trim();
    if name.is_empty() {
        format!("number {position}")
    } else {
        format!("\"{name}\"")
    }
}

/// Why a project cannot be used: its name is empty. This and the clauses below
/// are what follows the colon of [`project_skipped`] and [`project_not_saved`],
/// one set of words for the entry skipped at start and the one the app's
/// dialog refuses to save.
pub const PROJECT_NO_NAME: &str = "it has no name";

/// Why a project cannot be used: it lists no folder.
pub const PROJECT_NO_FOLDERS: &str = "it has no folders";

/// Why a project cannot be used: a folder is not an absolute path (an empty
/// one is said as such, not as a blank).
#[must_use]
pub fn project_relative_folder(folder: &str) -> String {
    if folder.is_empty() {
        "it lists an empty folder".to_string()
    } else {
        format!("{folder} is not an absolute path")
    }
}

/// Why a project cannot be saved: a folder is not a folder on this machine (a
/// file, or not there).
#[must_use]
pub fn project_not_a_folder(folder: &str) -> String {
    format!("{folder} is not a folder")
}

/// Why a project cannot be used: an earlier project (`entry`, as
/// [`project_entry`] names it) has the same primary folder, and one folder
/// finds one project.
#[must_use]
pub fn project_primary_taken(folder: &str, entry: &str) -> String {
    format!("{folder} is already the primary folder of project {entry}")
}

/// The notice for a project the SDK skips: `Project "lulu" in your config is
/// skipped: it has no folders.`
#[must_use]
pub fn project_skipped(entry: &str, why: &str) -> String {
    format!("Project {entry} in your config is skipped: {why}.")
}

/// A project that is not saved, for `why` (one of the clauses above): `The
/// project is not saved: it has no name.`
#[must_use]
pub fn project_not_saved(why: &str) -> String {
    format!("The project is not saved: {why}.")
}

/// Said after a project refused for a folder that is not on this machine: the
/// file keeps such an entry (a disk not mounted), the app's dialog does not.
pub const PROJECT_EDIT_IN_FILE: &str =
    "A folder that is not there today can be kept in projects: in your config.yaml.";

/// The user's config file could not be written, for `why` (the writer's
/// words; control characters a path may hold are left out): `Could not save
/// the config: …`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn config_not_saved(why: &str) -> String {
    let why: String = why.chars().filter(|c| !c.is_control()).collect();
    format!("Could not save the config: {why}")
}

/// Said in the session in front once a project is saved: a running agent's
/// folders were fixed when its session started, so the sources reach the
/// sessions started after. `Saved project "lulu". Its folders apply to new
/// sessions.` The name is the user's, so a client passes the words through
/// its sanitiser.
#[must_use]
pub fn project_saved(name: &str) -> String {
    format!(
        "Saved project \"{}\". Its folders apply to new sessions.",
        name.trim()
    )
}

/// A project removal named a primary folder no project has.
#[must_use]
pub fn project_not_found(folder: &str) -> String {
    format!("No project has {folder} as its primary folder.")
}

/// Why a project cannot be saved: a folder is listed twice.
#[must_use]
pub fn project_duplicate_folder(folder: &str) -> String {
    format!("{folder} is listed twice")
}

/// Why a project cannot be saved: the primary folder is listed again as a
/// source.
#[must_use]
pub fn project_primary_as_source(folder: &str) -> String {
    format!("{folder} is the primary folder, which is not a source as well")
}

/// Why a project cannot be saved: `inner` is a folder inside `outer`, which
/// the project lists as well, so a search would find each hit in it twice.
#[must_use]
pub fn project_nested_folder(inner: &str, outer: &str) -> String {
    format!("{inner} is inside {outer}, which the project lists too")
}

/// Why a source cannot be removed: the project does not list the folder.
#[must_use]
pub fn project_not_a_source(folder: &str) -> String {
    format!("{folder} is not a source folder of this project")
}

/// Why a source cannot be removed: the folder is the project's primary.
#[must_use]
pub fn project_remove_primary(folder: &str) -> String {
    format!("{folder} is the primary folder, which stays with the project")
}

/// What `/project` takes.
pub const PROJECT_USAGE: &str =
    "Usage: /project, /project add <path>, /project remove <path> or /project new <name>";

/// `/project add`, `remove` or `new` has saved the project `name`: a running
/// session works in the folders it started with, so these reach the next
/// start. The name is the user's, so a client passes the words through its
/// sanitiser.
#[must_use]
pub fn project_saved_restart(name: &str) -> String {
    format!(
        "Saved project \"{}\". Restart lulu to use its folders.",
        name.trim()
    )
}

/// `/project`: the project's name, primary and sources, then the folders in
/// effect when the session started with others than a start now would give
/// (`saved`: the saved ones, the session's own folder first). `home` shortens
/// the paths ([`folder`]).
#[must_use]
pub fn project_report(
    name: &str,
    defined: bool,
    folders: &[std::path::PathBuf],
    saved: &[std::path::PathBuf],
    in_effect: &[std::path::PathBuf],
    home: Option<&std::path::Path>,
) -> String {
    let mut lines = vec![if defined {
        format!("Project: {name}")
    } else {
        format!("Project: {name} (this folder alone; nothing is saved for it)")
    }];
    if let Some((primary, sources)) = folders.split_first() {
        lines.push(format!("Primary folder: {}", folder(primary, home)));
        lines.push(if sources.is_empty() {
            "Source folders: none".to_string()
        } else {
            let named: Vec<String> = sources.iter().map(|path| folder(path, home)).collect();
            format!("Source folders: {}", named.join(", "))
        });
    }
    if !in_effect.is_empty() && !same_folders(saved, in_effect) {
        lines.push(format!(
            "In effect in this session: {}",
            in_effect
                .iter()
                .map(|path| folder(path, home))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push("Restart lulu to use the saved folders.".to_string());
    }
    if !defined {
        lines.push(
            "Add a folder with /project add <path>, or name this project with /project new <name>."
                .to_string(),
        );
    }
    lines.join("\n")
}

/// Whether two lists of folders hold the same folders, in any order.
fn same_folders(saved: &[std::path::PathBuf], in_effect: &[std::path::PathBuf]) -> bool {
    saved.len() == in_effect.len()
        && saved.iter().all(|path| {
            in_effect
                .iter()
                .any(|other| crate::worktree::same_folder(path, other))
        })
}

/// `/project` typed in the app with words after it: the app has no `add` or
/// `remove`, its dialog does them.
pub const PROJECT_IN_APP: &str =
    "In the app, /project opens the project dialog; add and remove folders there.";

/// A skill or plugin command is named `project`, a name `/project` keeps for
/// itself: the command is not offered.
pub const PROJECT_COMMAND_HIDDEN: &str =
    "A skill or plugin command named /project is hidden: /project is lulu's own.";

/// A count of tokens in full, its thousands grouped: `262,144`. A limit is
/// shown exactly, since it is compared with the engine's own settings.
#[must_use]
pub fn exact_tokens(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Where a limit came from, as `/model`, `/status` and ACP's `/settings`
/// say it.
#[must_use]
pub const fn limit_source(source: model::LimitSource) -> &'static str {
    match source {
        model::LimitSource::Configured => "set in config",
        model::LimitSource::Memory => "learned from an out-of-memory refusal",
        model::LimitSource::Engine => "reported by the engine",
        model::LimitSource::CloudFacts => "published by the provider",
        model::LimitSource::Advertised => "advertised, not enforced",
        model::LimitSource::TrainingMax => "the model's training maximum",
    }
}

/// A limit with where it came from, as every frontend says it: `262,144
/// tokens, reported by the engine`; `unknown` when nothing is known.
#[must_use]
pub fn limit_words(limit: Option<model::Limit>) -> String {
    limit.map_or_else(
        || "unknown".to_string(),
        |limit| {
            format!(
                "{} tokens, {}",
                exact_tokens(limit.tokens),
                limit_source(limit.source)
            )
        },
    )
}

/// What each part of a request may take under `plan`, a row each, in the words
/// every frontend shows them in (`/model`, `/status`, ACP's `/settings`,
/// `/context`): the room held for the reply, the room a reasoning request adds
/// for thinking (none when the caps leave no room: the thinking then shares the
/// reply room, unbounded by the client), and the length past which a tool
/// result goes to a file (counted in characters; a `read` is never moved).
#[must_use]
pub fn plan_rows(plan: &capabilities_core::budget::WindowPlan) -> Vec<StatusRow> {
    vec![
        StatusRow::new("Reply room", format!("{} tokens", exact_tokens(plan.reply))),
        StatusRow::new("Thinking allowance", allowance_words(plan)),
        StatusRow::new(
            "Tool result cap",
            format!(
                "{} characters each, more goes to a file",
                exact_tokens(plan.offload_chars)
            ),
        ),
    ]
}

/// The tokens a reply may spend thinking under `plan`, as [`plan_rows`] says
/// them.
fn allowance_words(plan: &capabilities_core::budget::WindowPlan) -> String {
    if plan.reasoning_allowance == 0 {
        "none beyond the reply room".to_string()
    } else {
        format!("{} tokens", exact_tokens(plan.reasoning_allowance))
    }
}

/// What is known of a model's server and limits, a row each, in the words
/// every frontend shows them in (`/model`, `/status`, ACP's `/settings`):
/// the engine and how it was known, each limit with its source, the input
/// budget they leave, what each part of a request may take under the plan
/// ([`plan_rows`]), and the engine's own setting for its window.
#[must_use]
pub fn model_fact_rows(facts: &crate::model_facts::ModelFacts) -> Vec<StatusRow> {
    use crate::model_facts::EngineFound;
    let engine = match facts.engine {
        EngineFound::Detected(engine) => format!("{}, detected", engine.label()),
        EngineFound::Configured(engine) => format!("{}, set in config", engine.label()),
        EngineFound::OfficialCloud(engine) => format!("{}, the official endpoint", engine.label()),
        EngineFound::NotDetected => "not detected yet".to_string(),
    };
    let mut rows = vec![
        StatusRow::new("Engine", engine),
        StatusRow::new("Window", limit_words(facts.limits.window)),
        StatusRow::new("Input limit", limit_words(facts.limits.input)),
        StatusRow::new("Output cap", limit_words(facts.limits.output_cap)),
        StatusRow::new(
            "Input budget",
            facts.input_budget.map_or_else(
                || "no limit while the window is unknown".to_string(),
                |tokens| format!("{} tokens", exact_tokens(tokens)),
            ),
        ),
    ];
    rows.extend(plan_rows(&facts.plan));
    // The model's own maximum, where the engine names one: the number the
    // window can be raised to, on a row of its own so a long setting beside
    // it cannot cut it off.
    if let Some(training_max) = facts.limits.training_max {
        rows.push(StatusRow::new(
            "Training maximum",
            format!("{} tokens, named by the engine", exact_tokens(training_max)),
        ));
    }
    if let Some(knob) = facts.knob {
        rows.push(StatusRow::new("To raise the window", knob));
    }
    rows
}

/// The facts in one line, as a link to them reads: the engine and the
/// window, in [`model_fact_rows`]' words (`oMLX · 262,144 tokens`,
/// `not detected yet · unknown`).
#[must_use]
pub fn model_fact_summary(facts: &crate::model_facts::ModelFacts) -> String {
    let engine = facts
        .engine
        .engine()
        .map_or("not detected yet", model::Engine::label);
    let window = facts.limits.window.map_or_else(
        || "unknown".to_string(),
        |window| format!("{} tokens", exact_tokens(window.tokens)),
    );
    format!("{engine}{FACT_SEPARATOR}{window}")
}

/// The row under the context meter's card (§9.19) that opens the context
/// page of the settings.
pub const CONTEXT_DETAILS: &str = "Context details…";

/// What the Context section's headline says it holds (the settings search's
/// description of it).
pub const CONTEXT_SECTION: &str = "What a request carries, the model's limits and compaction";

/// The headings of the context page's three blocks.
pub const CONTEXT_THIS_SESSION: &str = "This session";
pub const CONTEXT_LIMITS: &str = "Limits for this model";
pub const CONTEXT_COMPACTION: &str = "Compaction";

/// Said where a page needs a model and there is none: the settings pages that
/// are for the default model (Effort and thinking) and the context page's
/// limits.
pub const NO_MODEL_YET: &str = "no model yet: choose one in Defaults";

/// Said under the compact row until the agent's report of the conversation
/// arrives.
pub const READING_REPORT: &str = "reading…";

/// The window's line on the context page: `Window: 262,144 tokens, set in
/// config`.
#[must_use]
pub fn window_line(window: Option<model::Limit>) -> String {
    format!("Window: {}", limit_words(window))
}

/// The word after the percent on the context page's headline: `14% used`.
pub const PERCENT_USED: &str = "used";

/// The button that compacts the conversation now (`/compact`).
pub const COMPACT_NOW: &str = "Compact now";

/// Said while the conversation compacts from the context page.
pub const COMPACTING_NOW: &str = "Compacting the conversation…";

/// The context page's row that compacts the conversation, and what it says
/// it does.
pub const COMPACT_ROW: &str = "Compact the conversation";

/// What [`COMPACT_ROW`] does, where there is nothing to say of the size yet.
pub const COMPACT_ROW_DESCRIPTION: &str = "Folds the older turns into a summary to make room";

/// The note over the limits of a model on the context page: whose they are.
/// `from_session` is whether `model` is the one the session in front runs
/// (it is the default model when the session has none, or none is in front).
#[must_use]
pub fn limits_note(model: &str, from_session: bool) -> String {
    let whose = if from_session {
        "the model of the session in front"
    } else {
        "the default model"
    };
    format!("Set for {model}, {whose}. A blank box is automatic.")
}

/// Said when compacting cannot be asked of an agent: the window has none.
pub const COMPACT_UNAVAILABLE: &str = "Compacting is not available here.";

/// Said by the context page when compacting has nothing to fold: the
/// conversation is short, or no compaction capability is on.
pub const NOTHING_TO_COMPACT: &str = "Nothing to compact yet.";

/// The note under the system prompt's count: how much of it the workspace and
/// the skills add to every request.
#[must_use]
pub fn workspace_share(tokens: usize) -> String {
    format!("{} of it is the project and skills", approx_tokens(tokens))
}

/// The note under the messages' count: the turns the conversation carries.
#[must_use]
pub fn turns_carried(turns: usize) -> String {
    plural(turns as u64, "turn", "turns")
}

/// Where a conversation compacts itself: `Compacts itself at ~209K, 80% of the
/// window`. An unknown window has no such point.
#[must_use]
pub fn compaction_trigger(plan: &capabilities_core::budget::WindowPlan) -> String {
    if !plan.is_bounded() {
        return "Compacts itself once the window is known".to_string();
    }
    format!(
        "Compacts itself at {}, {}% of the window",
        approx_tokens(plan.compact_trigger),
        plan.compact_trigger as u128 * 100 / plan.window as u128
    )
}

/// What compacting now would do: `Folds 4 turns (~12.3K) into a summary of
/// ~1.2K and frees ~11.1K`.
#[must_use]
pub fn compaction_preview(estimate: &capabilities_core::CompactionEstimate) -> String {
    format!(
        "Folds {} ({}) into a summary of {} and frees {}",
        plural(estimate.folded_turns as u64, "turn", "turns"),
        approx_tokens(estimate.folded_tokens),
        approx_tokens(estimate.summary_tokens),
        approx_tokens(estimate.freed_tokens())
    )
}

/// What a limit's setting does and what blank gives, from `automatic`, the
/// model's facts with the limit's settings blank
/// ([`crate::model_ops::settings::automatic`]): `Tokens the model reads at
/// most. Blank is automatic: 262,144 tokens, reported by the engine.`
#[must_use]
pub fn limit_hint(
    field: crate::model_ops::settings::Field,
    automatic: &crate::model_facts::ModelFacts,
) -> String {
    use crate::model_ops::settings::Field;
    match field {
        Field::ContextWindow => match automatic.limits.window {
            Some(window) => format!(
                "Tokens the model reads at most. Blank is automatic: {}.",
                limit_words(Some(window))
            ),
            None => "Tokens the model reads at most. Blank is automatic, and nothing says the window yet."
                .to_string(),
        },
        Field::MaxTokens => format!(
            "The room held for one reply's answer. Blank is automatic: {} tokens.",
            exact_tokens(automatic.plan.reply)
        ),
        Field::ReasoningBudget => format!(
            "Tokens a reply may spend thinking, on top of the answer's room. Blank is automatic: {}.",
            allowance_words(&automatic.plan)
        ),
        other => other.detail().to_string(),
    }
}

/// What an empty limit box shows: `automatic · 262,144`, or `automatic` where
/// automatic gives no number (an unknown window, no thinking allowance).
#[must_use]
pub fn limit_placeholder(
    field: crate::model_ops::settings::Field,
    automatic: &crate::model_facts::ModelFacts,
) -> String {
    use crate::model_ops::settings::Field;
    let value = match field {
        Field::ContextWindow => automatic
            .limits
            .window
            .map(|window| exact_tokens(window.tokens)),
        Field::MaxTokens => Some(exact_tokens(automatic.plan.reply)),
        Field::ReasoningBudget => (automatic.plan.reasoning_allowance > 0)
            .then(|| exact_tokens(automatic.plan.reasoning_allowance)),
        _ => None,
    };
    value.map_or_else(
        || "automatic".to_string(),
        |value| format!("automatic{FACT_SEPARATOR}{value}"),
    )
}

/// Said when a setting's box was left holding something that is not saved,
/// and why: nothing was changed.
#[must_use]
pub fn setting_refused(
    field: crate::model_ops::settings::Field,
    refusal: crate::model_ops::settings::Refusal,
) -> String {
    use crate::model_ops::settings::{Field, Refusal};
    let title = field.label();
    match (refusal, field) {
        (Refusal::NotANumber, Field::ContextWindow | Field::MaxTokens | Field::ReasoningBudget) => {
            format!("{title} takes a whole number of tokens, or nothing for automatic.")
        }
        (Refusal::NotANumber, _) => {
            format!("{title} takes a number, or nothing for the default.")
        }
        (Refusal::Zero, Field::ReasoningBudget) => format!(
            "A {} of 0 is ignored: use a number above 0, or nothing for automatic. Thinking is turned off with the Thinking switch.",
            title.to_lowercase()
        ),
        (Refusal::Zero, _) => format!(
            "A {} of 0 is ignored: use a number above 0, or nothing for automatic.",
            title.to_lowercase()
        ),
        (Refusal::ImplausibleWindow, _) => format!(
            "{title} must be between 1 and {} tokens; a window outside that is ignored. Leave it blank for automatic.",
            exact_tokens(providers::MAX_REASONABLE_CONTEXT_WINDOW as usize)
        ),
    }
}

/// Said once a limit was saved for `model` (`provider:id`): `Context window
/// for local:qwen is 32768 tokens.`; a cleared box says it is automatic again.
#[must_use]
pub fn limit_saved(field: crate::model_ops::settings::Field, model: &str, value: &str) -> String {
    let value = value.trim();
    let title = field.label();
    if value.is_empty() {
        format!("{title} for {model} is automatic again.")
    } else {
        format!("{title} for {model} is {value} tokens.")
    }
}

/// Said instead of a save's own words when the project's config sets the
/// field to `project` and wins: the user's file has the value, the session
/// and the next start do not use it.
#[must_use]
pub fn setting_overridden(
    field: crate::model_ops::settings::Field,
    model: &str,
    project: &str,
) -> String {
    format!(
        "{} for {model} is saved in your config, but this project's config sets it to {project}, which wins here.",
        field.label()
    )
}

/// A folder as a title row or a status table names it: under `home` it starts
/// with `~` (`~/Development/lulu-coding-agent`), elsewhere it is whole.
#[must_use]
pub fn folder(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    // An empty or relative "home" (`HOME=""`) is no home to shorten under.
    let home = home.filter(|home| home.is_absolute());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    }
}

/// The `sources` row of `/status`: how many folders the session works in and
/// each as [`folder`] spells it, `2 folders: ~/dev/lulu, ~/dev/guards`.
#[must_use]
pub fn sources(folders: &[std::path::PathBuf], home: Option<&std::path::Path>) -> String {
    let named: Vec<String> = folders.iter().map(|path| folder(path, home)).collect();
    format!(
        "{}: {}",
        plural(folders.len() as u64, "folder", "folders"),
        named.join(", ")
    )
}

/// Said when something that must not change under a running turn is asked for
/// during one: `Finish or cancel the current turn before reloading MCP
/// servers.`
#[must_use]
pub fn finish_turn_first(what: &str) -> String {
    format!("Finish or cancel the current turn before {what}.")
}

/// What a title row says of where a setting is kept: `saved to ~/.lulu/config.yaml`,
/// and for the providers `· API keys in the OS keyring`. `home` is the Lulu home
/// as the client names it ([`folder`]).
#[must_use]
pub fn saved_scope(home: &str, with_keys: bool) -> String {
    if with_keys {
        format!("saved to {home}/config.yaml · API keys in the OS keyring")
    } else {
        format!("saved to {home}/config.yaml")
    }
}

/// Why a key lulu holds, or the keyring has, is not used. The words are every
/// frontend's: the Providers list, the Model tab's provider note and row, and
/// ACP's `/provider`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyNotUsed {
    /// A project config changed where the provider's key would go (its address,
    /// protocol, key variable or cleartext switch), so the key is withheld.
    ProjectConfig,
    /// The keyring's entry says the key was entered for another address.
    OtherAddress,
    /// The keyring's entry is not in the format lulu reads.
    Unreadable,
    /// A newer lulu wrote the keyring's entry.
    NewerLulu,
}

impl KeyNotUsed {
    /// Why `provider` has a key that is not used, or `None`: a project config
    /// withheld one it had to lose ([`config::Config::key_withheld_in_use`]), or
    /// the keyring's entry was refused ([`config::Config::refused_keys`]).
    #[must_use]
    pub fn of(cfg: &config::Config, provider: &model::ProviderName) -> Option<Self> {
        if cfg.key_withheld_in_use(provider).is_some() {
            return Some(Self::ProjectConfig);
        }
        cfg.refused_keys.get(provider).map(|refusal| match refusal {
            config::credentials::KeyRefusal::OtherAddress => Self::OtherAddress,
            config::credentials::KeyRefusal::Unreadable => Self::Unreadable,
            config::credentials::KeyRefusal::NewerLulu => Self::NewerLulu,
        })
    }

    /// The short fact: `key not used (project config)`.
    #[must_use]
    pub const fn fact(self) -> &'static str {
        match self {
            Self::ProjectConfig => "key not used (project config)",
            Self::OtherAddress => "key not used (entered for another address)",
            Self::Unreadable => "key not used (unreadable)",
            Self::NewerLulu => "key not used (written by a newer lulu)",
        }
    }

    /// What to do about it, for `/status`'s warning.
    #[must_use]
    pub const fn advice(self) -> &'static str {
        match self {
            Self::ProjectConfig => {
                "A project config changed where its key goes; set the address in your own config."
            }
            Self::OtherAddress => {
                "The saved key was entered for another address; enter it again in /provider."
            }
            Self::Unreadable => "The saved key could not be read; enter it again in /provider.",
            Self::NewerLulu => {
                "A newer lulu wrote the saved key; update lulu, or enter it again in /provider."
            }
        }
    }

    /// Every reason, in a stable order.
    pub const ALL: [Self; 4] = [
        Self::ProjectConfig,
        Self::OtherAddress,
        Self::Unreadable,
        Self::NewerLulu,
    ];

    /// The reason alone, which every frontend's sentence starts with.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::ProjectConfig => "No API key used: a project config changed where its key goes.",
            Self::OtherAddress => "No API key used: the saved key was entered for another address.",
            Self::Unreadable => "No API key used: the saved key could not be read.",
            Self::NewerLulu => "No API key used: the saved key was written by a newer lulu.",
        }
    }

    /// What `frontend` adds after [`Self::reason`] to say how to act on it: the
    /// terminal's key, or nothing where the row beside the words (the app's
    /// `fix in Providers` link) is the action.
    #[must_use]
    pub const fn pointer(self, frontend: Frontend) -> &'static str {
        match (frontend, self) {
            (Frontend::Tui, Self::ProjectConfig) => " ctrl+e for details.",
            (Frontend::Tui, Self::OtherAddress | Self::Unreadable) => " ctrl+e to enter it again.",
            (Frontend::Tui, Self::NewerLulu) => " Update lulu first.",
            (Frontend::App, Self::NewerLulu) => " Update lulu first.",
            (Frontend::App, _) => "",
        }
    }

    /// The sentence the Model tab or popover gives in place of "No API key",
    /// for a provider whose model list is not asked for, in `frontend`'s words.
    #[must_use]
    pub fn line(self, frontend: Frontend) -> String {
        format!("{}{}", self.reason(), self.pointer(frontend))
    }
}

/// Which frontend's words a notice or a line is written in, where an action
/// has a name of its own in each: a key in the terminal, a link or a window in
/// the app. The SDK writes the sentence once and the table here says the action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frontend {
    /// The terminal UI: actions are keys (`ctrl+e`).
    Tui,
    /// The desktop app: actions are rows, links and windows beside the words.
    App,
}

impl Frontend {
    /// Every frontend, in a stable order, for the tests that walk the tables.
    pub const ALL: [Self; 2] = [Self::Tui, Self::App];

    /// What a provider with no key says in its model list when nothing explains
    /// it further.
    #[must_use]
    pub const fn no_api_key(self) -> &'static str {
        match self {
            Self::Tui => "No API key: ctrl+e to add one.",
            Self::App => "No API key.",
        }
    }

    /// Where to pick another model once the one in use is gone.
    #[must_use]
    pub const fn model_place(self) -> &'static str {
        match self {
            Self::Tui => "the Model tab",
            Self::App => "the Model popover",
        }
    }
}

/// What `/websearch <name>` says once web search uses `name` from the next
/// turn.
#[must_use]
pub fn web_search_chosen(name: &str) -> String {
    format!("Web search uses {name} from the next turn.")
}

/// What the web search chooser and `/websearch <name>` say while the config
/// switches web search off here: a project's `tools: { web_search: {
/// enabled: false } }`.
#[must_use]
pub fn web_search_switched_off() -> String {
    "The config switches web search off here, so no plugin serves it.".to_string()
}

/// What `/websearch <name>` says when web search already uses `name`.
#[must_use]
pub fn web_search_already(name: &str) -> String {
    format!("Web search already uses {name}.")
}

/// What `/websearch <name>` says of a plugin that cannot serve web search
/// (its alias was refused, or it asks before it loads), with why.
#[must_use]
pub fn web_search_refused(member: &crate::capability_rows::Member) -> String {
    format!(
        "{} cannot serve web search: {}.",
        member.name,
        member.aside()
    )
}

/// What `/websearch <text>` says when no choice is named `text`, with the
/// names there are.
#[must_use]
pub fn unknown_web_search(text: &str, members: &[crate::capability_rows::Member]) -> String {
    let names: Vec<&str> = members.iter().map(|member| member.name.as_str()).collect();
    if names.is_empty() {
        format!(
            "No web search choice is named {}: there is none.",
            text.trim()
        )
    } else {
        format!(
            "No web search choice is named {}. Choose one of: {}.",
            text.trim(),
            names.join(", ")
        )
    }
}

/// Whether `words` name a terminal key: a chord (`ctrl+e`) or a key by its name
/// (`esc`, `tab`), as a word of its own. The tests that walk a word
/// table for the app use it.
#[cfg(test)]
pub(crate) fn names_a_terminal_key(words: &str) -> bool {
    words.split_whitespace().any(|word| {
        let word = word
            .trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '+')
            .to_lowercase();
        ["ctrl+", "shift+", "alt+", "cmd+"]
            .iter()
            .any(|chord| word.starts_with(chord))
            || ["esc", "tab"].contains(&word.as_str())
    })
}

/// Whether a provider has a key to use, as every frontend says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKey {
    /// A key is held (from the keyring, the environment or the host).
    Set,
    /// The key is the value of the variable the provider's `api_key_env`
    /// names ([`ProviderSummary::key_variable`]).
    FromVariable,
    /// No key, and none can be kept: the OS keyring is unavailable.
    KeyringUnavailable,
    /// A key exists and is not used, and why.
    NotUsed(KeyNotUsed),
    /// No key.
    NotSet,
}

impl ProviderKey {
    /// `API key set`, `API key from a variable`, `keyring unavailable`,
    /// `key not used (…)` or `no API key`; a provider's own line names the
    /// variable ([`ProviderSummary::key_words`]).
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Set => "API key set",
            Self::FromVariable => "API key from a variable",
            Self::KeyringUnavailable => "keyring unavailable",
            Self::NotUsed(why) => why.fact(),
            Self::NotSet => "no API key",
        }
    }
}

/// The key `provider` has to use in `cfg`, and the variable it comes from when
/// that is [`ProviderKey::FromVariable`].
#[must_use]
pub fn provider_key(
    cfg: &config::Config,
    provider: &model::ProviderName,
) -> (ProviderKey, Option<String>) {
    let variable = cfg.key_from_variable(provider).map(str::to_string);
    let key = if variable.is_some() {
        ProviderKey::FromVariable
    } else if cfg.api_key(provider).is_some() {
        ProviderKey::Set
    } else if cfg.keyring_unavailable() {
        ProviderKey::KeyringUnavailable
    } else if let Some(why) = KeyNotUsed::of(cfg, provider) {
        ProviderKey::NotUsed(why)
    } else {
        ProviderKey::NotSet
    };
    (key, variable)
}

/// One configured provider as the Providers list and ACP's `/provider` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSummary {
    /// The name the user gave it.
    pub name: model::ProviderName,
    /// `openai-compatible` / `anthropic-compatible`, or `no protocol` for a
    /// provider whose protocol cannot be resolved.
    pub protocol: String,
    /// The endpoint: the configured base URL, else the protocol's own address.
    pub endpoint: String,
    /// The engine named in config, or `auto`.
    pub engine: String,
    pub key: ProviderKey,
    /// The variable the key comes from, when [`ProviderKey::FromVariable`]: a
    /// valid variable name (`GROQ_KEY`), never its value.
    pub key_variable: Option<String>,
}

impl ProviderSummary {
    /// What the Providers list and ACP's `/provider` say of the key: the
    /// [`ProviderKey`] words, with the variable named when the key is its value
    /// (`API key from $GROQ_KEY`).
    #[must_use]
    pub fn key_words(&self) -> String {
        key_words(self.key, self.key_variable.as_deref())
    }
}

fn key_words(key: ProviderKey, variable: Option<&str>) -> String {
    match (key, variable) {
        (ProviderKey::FromVariable, Some(variable)) => format!("API key from ${variable}"),
        (key, _) => key.words().to_string(),
    }
}

/// What the Providers list, the Model tab's provider note and ACP's `/provider`
/// say of `provider`'s key ([`ProviderSummary::key_words`]).
#[must_use]
pub fn provider_key_words(cfg: &config::Config, provider: &model::ProviderName) -> String {
    let (key, variable) = provider_key(cfg, provider);
    key_words(key, variable.as_deref())
}

/// Every configured provider in name order ([`config::Config::provider_names`]),
/// one [`ProviderSummary`] each.
#[must_use]
pub fn provider_summaries(cfg: &config::Config) -> Vec<ProviderSummary> {
    cfg.provider_names()
        .into_iter()
        .map(|name| {
            let (key, key_variable) = provider_key(cfg, &name);
            ProviderSummary {
                protocol: cfg.protocol_of(&name).map_or_else(
                    || "no protocol".to_string(),
                    |protocol| protocol.config_str().to_string(),
                ),
                endpoint: providers::resolver::resolved_base_url(&name, cfg),
                engine: cfg
                    .provider_engine(&name)
                    .named()
                    .map_or_else(|| "auto".to_string(), |engine| engine.label().to_string()),
                key,
                key_variable,
                name,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod profile_reads_tests {
    use super::profile_reads;
    use config::Profile;

    #[test]
    fn each_profile_says_what_it_reads_and_off_reads_nothing() {
        assert_eq!(
            profile_reads(Profile::Claude),
            "it reads CLAUDE.md and the skills in .claude/skills"
        );
        assert_eq!(
            profile_reads(Profile::Off),
            "it reads no guide and no skills"
        );
    }
}
