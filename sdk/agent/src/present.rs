//! The words every frontend says about a turn (design spec §8, §9.6, §9.10):
//! durations, token counts, the turn footer, a step's size and a failure's
//! rows, the file change an edit reports, and the problem titles with the
//! commands that fix them. Every frontend takes them from here (the TUI
//! first; ACP and one-shot as they show these parts of a turn), so an
//! editor and the terminal read a turn in the same words; how each lays
//! them out (colours, keys, rows) stays in the frontend.

use capabilities_core::StatusRow;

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

/// What a pill that holds an error offers: to show, and to hide, the raw words
/// behind it (an MCP server's status, a provider's failed model list or
/// connection test).
pub const SHOW_ERROR_LABEL: &str = "Show error";
pub const HIDE_ERROR_LABEL: &str = "Hide error";

/// A secret's stored value, never shown.
pub const SECRET_MASK: &str = "••••••••";

mod approvals;
mod measure;
mod model_words;
mod notices;
mod problem_words;
mod session_words;
mod setting_words;
mod step_words;
mod trace_words;

pub use approvals::*;
pub use measure::*;
pub use model_words::*;
pub use notices::*;
pub use problem_words::*;
pub use session_words::*;
pub use setting_words::*;
pub use step_words::*;
pub use trace_words::*;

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
