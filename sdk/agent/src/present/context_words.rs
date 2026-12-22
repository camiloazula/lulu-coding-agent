//! The context's words: token limits, the window plan, the model's facts, compaction and folders.

use capabilities_core::StatusRow;

use super::{approx_tokens, plural, FACT_SEPARATOR};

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
pub fn model_fact_rows(facts: &crate::bundle::model_facts::ModelFacts) -> Vec<StatusRow> {
    use crate::bundle::model_facts::EngineFound;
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
pub fn model_fact_summary(facts: &crate::bundle::model_facts::ModelFacts) -> String {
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

/// The row under the context meter's card that opens the context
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
/// ([`crate::settings::model_ops::sampling::automatic`]): `Tokens the model reads at
/// most. Blank is automatic: 262,144 tokens, reported by the engine.`
#[must_use]
pub fn limit_hint(
    field: crate::settings::model_ops::sampling::SamplingField,
    automatic: &crate::bundle::model_facts::ModelFacts,
) -> String {
    use crate::settings::model_ops::sampling::SamplingField;
    match field {
        SamplingField::ContextWindow => match automatic.limits.window {
            Some(window) => format!(
                "Tokens the model reads at most. Blank is automatic: {}.",
                limit_words(Some(window))
            ),
            None => "Tokens the model reads at most. Blank is automatic, and nothing says the window yet."
                .to_string(),
        },
        SamplingField::MaxTokens => format!(
            "The room held for one reply's answer. Blank is automatic: {} tokens.",
            exact_tokens(automatic.plan.reply)
        ),
        SamplingField::ReasoningBudget => format!(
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
    field: crate::settings::model_ops::sampling::SamplingField,
    automatic: &crate::bundle::model_facts::ModelFacts,
) -> String {
    use crate::settings::model_ops::sampling::SamplingField;
    let value = match field {
        SamplingField::ContextWindow => automatic
            .limits
            .window
            .map(|window| exact_tokens(window.tokens)),
        SamplingField::MaxTokens => Some(exact_tokens(automatic.plan.reply)),
        SamplingField::ReasoningBudget => (automatic.plan.reasoning_allowance > 0)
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
    field: crate::settings::model_ops::sampling::SamplingField,
    refusal: crate::settings::model_ops::sampling::SamplingRefusal,
) -> String {
    use crate::settings::model_ops::sampling::{SamplingField, SamplingRefusal};
    let title = field.label();
    match (refusal, field) {
        (
            SamplingRefusal::NotANumber,
            SamplingField::ContextWindow
            | SamplingField::MaxTokens
            | SamplingField::ReasoningBudget,
        ) => {
            format!("{title} takes a whole number of tokens, or nothing for automatic.")
        }
        (SamplingRefusal::NotANumber, _) => {
            format!("{title} takes a number, or nothing for the default.")
        }
        (SamplingRefusal::Zero, SamplingField::ReasoningBudget) => format!(
            "A {} of 0 is ignored: use a number above 0, or nothing for automatic. Thinking is turned off with the Thinking switch.",
            title.to_lowercase()
        ),
        (SamplingRefusal::Zero, _) => format!(
            "A {} of 0 is ignored: use a number above 0, or nothing for automatic.",
            title.to_lowercase()
        ),
        (SamplingRefusal::ImplausibleWindow, _) => format!(
            "{title} must be between 1 and {} tokens; a window outside that is ignored. Leave it blank for automatic.",
            exact_tokens(providers::MAX_REASONABLE_CONTEXT_WINDOW as usize)
        ),
    }
}

/// Said once a limit was saved for `model` (`provider:id`): `Context window
/// for local:qwen is 32768 tokens.`; a cleared box says it is automatic again.
#[must_use]
pub fn limit_saved(
    field: crate::settings::model_ops::sampling::SamplingField,
    model: &str,
    value: &str,
) -> String {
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
    field: crate::settings::model_ops::sampling::SamplingField,
    model: &str,
    project: &str,
) -> String {
    format!(
        "{} for {model} is saved in your config, but this project's config sets it to {project}, which wins here.",
        field.label()
    )
}

/// A folder as a title row or a status table names it: under `home` it starts
/// with `~` (`~/Development/lulu-coding-agent`), elsewhere it is whole. On
/// Windows it has `\` throughout, whichever separator it was given in.
#[must_use]
pub fn folder(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    let path: std::path::PathBuf = if cfg!(windows) {
        path.components().collect()
    } else {
        path.to_path_buf()
    };
    // An empty or relative "home" (`HOME=""`) is no home to shorten under.
    let home = home.filter(|home| home.is_absolute());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    }
}

/// `name` in the folder spelled `folder` ([`folder()`]'s words), joined with
/// the separator that spelling uses.
#[must_use]
pub fn in_folder(folder: &str, name: &str) -> String {
    let separator = if cfg!(windows) && folder.contains('\\') {
        '\\'
    } else {
        '/'
    };
    format!("{folder}{separator}{name}")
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
    let file = in_folder(home, "config.yaml");
    if with_keys {
        format!("saved to {file} · API keys in the OS keyring")
    } else {
        format!("saved to {file}")
    }
}
