//! The commands that show or change a thread's choices: `/profile`,
//! `/model`, `/mode`, `/thinking` and `/effort`, and the `/settings` table
//! that shows them.

use agent::present::{self, SessionSetting};

use super::super::{current_model_label, format_profiles_markdown, markdown_table, AcpState, Mode};
use super::builtins::command_failure;
use super::{CommandReply, FollowUp};
use crate::session_settings::{EffortRefusal, ThinkingRefusal};

/// `/profile [profile]` for the thread whose conversation is
/// `conversation`: list the profiles with its current one, or switch it
/// (the next model request reads the new profile's instruction files and
/// skills, mid-turn included) and save it as the configured default, as
/// the TUI's does. A change is followed by the thread's commands and
/// options.
pub(crate) async fn profile_command(
    state: &AcpState,
    conversation: &str,
    arg: &str,
) -> CommandReply {
    let current = state.session_profile(conversation);
    let words: Vec<&str> = arg.split_whitespace().collect();
    let profile = match words.as_slice() {
        [] => return CommandReply::said(format_profiles_markdown(current)),
        [word] => agent::config::Profile::parse(word),
        _ => None,
    };
    let Some(profile) = profile else {
        return CommandReply::said(command_failure(format!(
            "{}\n\n{}",
            present::unknown_setting(
                SessionSetting::Profile,
                &words.join(" "),
                None,
                &agent::config::Profile::ALL
                    .iter()
                    .map(|profile| profile.as_str())
                    .collect::<Vec<_>>(),
            ),
            format_profiles_markdown(current)
        )));
    };
    if let Err(error) = state.apply_profile(conversation, profile).await {
        return CommandReply::said(command_failure(format!("Profile unchanged: {error}")));
    }
    let notice = present::saved_as_default(SessionSetting::Profile, profile.as_str(), None);
    // What the profile reads, as the TUI's notice says it.
    CommandReply::said(format!("{notice}; {}", present::profile_reads(profile)))
        .followed_by(&[FollowUp::Commands, FollowUp::Options])
}

/// `/settings`: the thread's settings as the `/status` table shows
/// facts, a row each: the model, the permission mode, the effort and
/// the profile, then the model's engine and limits in the words `/model`
/// and `/status` use (`present::model_fact_rows`).
pub(super) fn settings_table(state: &AcpState, conversation: &str) -> String {
    let mut table = settings_rows_table(state, conversation);
    if let Some(model) = state.current_model() {
        let facts = agent::model_facts::ModelFacts::for_model(&model, &state.current_config());
        let rows: Vec<Vec<String>> = present::model_fact_rows(&facts)
            .into_iter()
            .map(|row| vec![row.field, row.value])
            .collect();
        table.push_str("\n\n");
        table.push_str(&markdown_table(&["Field", "Value"], &rows));
    }
    table
}

fn settings_rows_table(state: &AcpState, conversation: &str) -> String {
    let mut rows = vec![
        vec![
            "Model".to_string(),
            current_model_label(state.current_model()),
        ],
        vec![
            SessionSetting::Mode.label().to_string(),
            state.session_mode(conversation).as_str().to_string(),
        ],
    ];
    // Thinking and effort in the words every frontend shows them in.
    if let Some(words) = state.reasoning_words(conversation) {
        rows.push(vec!["Reasoning".to_string(), words]);
    }
    rows.push(vec![
        SessionSetting::Profile.label().to_string(),
        state.session_profile(conversation).as_str().to_string(),
    ]);
    markdown_table(&["Setting", "Value"], &rows)
}

pub(crate) async fn model_command(state: &AcpState, arg: &str) -> String {
    let requested = arg.trim();
    if requested.is_empty() {
        let cfg = state.current_config();
        let models = state.configured_models(&cfg, state.current_model().as_ref());
        let mut lines = vec![
            markdown_table(
                &["Field", "Value"],
                &[vec![
                    "active".to_string(),
                    current_model_label(state.current_model()),
                ]],
            ),
            String::new(),
            "## Configured Models".to_string(),
            String::new(),
        ];
        if models.is_empty() {
            lines.push("No models configured.".to_string());
        } else {
            // Grouped under the provider's name, as the TUI's Model tab
            // is; each model is the `provider:id` string `/model` takes.
            let mut group: Option<&agent::ProviderName> = None;
            for model in &models {
                if group != Some(&model.provider) {
                    group = Some(&model.provider);
                    if lines.last().is_some_and(|line| line.starts_with('-')) {
                        lines.push(String::new());
                    }
                    lines.push(format!("### {}", model.provider));
                    lines.push(String::new());
                }
                lines.push(format!("- `{model}`"));
            }
        }
        lines.extend([
            String::new(),
            "Use `/model provider:model` or the ACP model selector to switch models.".to_string(),
        ]);
        return lines.join("\n");
    }

    // Slash-command text is another string boundary: parse once, here.
    let reference = match requested.parse::<agent::ModelRef>() {
        Ok(reference) => reference,
        Err(error) => return command_failure(error.to_string()),
    };
    match state.switch_model(reference).await {
        Ok(resolved) => format!("Model set to `{resolved}`."),
        Err(error) => command_failure(format!("Model switch failed: {error}.")),
    }
}

/// `/mode [mode]` (alias `/permissions`) for the thread whose
/// conversation is `conversation`: show its mode, or switch it and save it
/// as the configured default, as the TUI's does. A change is followed by
/// the mode.
pub(crate) async fn mode_command(state: &AcpState, conversation: &str, arg: &str) -> CommandReply {
    let current = state.session_mode(conversation);
    let words: Vec<&str> = arg.split_whitespace().collect();
    let mode = match words.as_slice() {
        [] => {
            return CommandReply::said(format!(
                "{}\n\nUse `/mode manual|auto|bypass` or the ACP mode selector to change it.",
                markdown_table(
                    &["Field", "Value"],
                    &[vec!["mode".to_string(), current.as_str().to_string()]]
                )
            ));
        }
        [word] => Mode::parse(word),
        _ => None,
    };
    let Some(mode) = mode else {
        return CommandReply::said(command_failure({
            let names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.as_str()).collect();
            present::unknown_setting(SessionSetting::Mode, &words.join(" "), None, &names)
        }));
    };
    if let Err(error) = state.apply_permission_mode(conversation, mode).await {
        return CommandReply::said(command_failure(format!(
            "Permission mode unchanged: {error}"
        )));
    }
    CommandReply::said(present::saved_as_default(
        SessionSetting::Mode,
        mode.as_str(),
        None,
    ))
    .followed_by(&[FollowUp::Mode])
}

/// `/thinking [on|off]` for the thread whose conversation is
/// `conversation`: show whether it thinks, or turn thinking on or off (the
/// next model request carries it, mid-turn included; the effort level is
/// kept and applies when thinking is on) and save it as the provider's
/// configured default. Where the engine has no independent thinking
/// switch it says so. A change is followed by the thread's options.
pub(crate) async fn thinking_command(
    state: &AcpState,
    conversation: &str,
    arg: &str,
) -> CommandReply {
    let Some(model) = state.current_model() else {
        return CommandReply::said(command_failure(
            "Assign a model first with /model before turning thinking on or off.",
        ));
    };
    let provider = model.provider;
    let words: Vec<&str> = arg.split_whitespace().collect();
    let current = state.session_thinking(conversation, &provider);
    let requested = match words.as_slice() {
        [] => {
            let Some(current) = current else {
                return CommandReply::said(command_failure(present::THINKING_UNSUPPORTED));
            };
            let text = format!(
                "{}\n\nUse `/thinking on|off` or the ACP thinking selector to change it; the effort level is kept while thinking is off.",
                markdown_table(
                    &["Field", "Value"],
                    &[
                        vec!["current".to_string(), current],
                        vec!["provider".to_string(), provider.as_str().to_string()],
                    ]
                ),
            );
            return CommandReply::said(text);
        }
        [word] => (*word).to_string(),
        _ => words.join(" "),
    };
    match state.apply_thinking(conversation, &requested).await {
        Ok((provider, thinking)) => CommandReply::said(present::saved_as_default(
            SessionSetting::Thinking,
            &thinking,
            Some(provider.as_str()),
        ))
        .followed_by(&[FollowUp::Options]),
        Err(ThinkingRefusal::NoModel) => CommandReply::said(command_failure(
            "Assign a model first with /model before turning thinking on or off.",
        )),
        Err(ThinkingRefusal::Unsupported) => {
            CommandReply::said(command_failure(present::THINKING_UNSUPPORTED))
        }
        Err(ThinkingRefusal::Unknown) => CommandReply::said(command_failure(
            present::unknown_setting(SessionSetting::Thinking, &requested, None, &["on", "off"]),
        )),
        Err(ThinkingRefusal::Agent(error)) => {
            CommandReply::said(command_failure(format!("Thinking unchanged: {error}")))
        }
    }
}

/// `/effort [level]` for the thread whose conversation is
/// `conversation`: show its reasoning effort for the active provider, or
/// switch it (the next model request carries it, mid-turn included) and
/// save it as the provider's configured default, as the TUI's does.
/// A change is followed by the thread's options.
pub(crate) async fn effort_command(
    state: &AcpState,
    conversation: &str,
    arg: &str,
) -> CommandReply {
    let Some(model) = state.current_model() else {
        return CommandReply::said(command_failure(
            "Assign a model first with /model before setting an effort.",
        ));
    };
    // The selection already carries its provider; nothing to parse.
    let provider = model.provider.clone();
    if let Some(reason) = agent::effort_unavailable(&state.current_config(), &model) {
        return CommandReply::said(command_failure(reason.notice()));
    }
    let levels = agent::effort_levels_for(&state.current_config(), &model);
    let words: Vec<&str> = arg.split_whitespace().collect();
    let current = state.shown_effort(conversation, &model);
    let requested = match words.as_slice() {
        [] => {
            let text = format!(
                "{}\n\nAvailable levels: {}\n\nUse `/effort <level>` or the ACP reasoning-effort selector to change it.",
                markdown_table(
                    &["Field", "Value"],
                    &[
                        vec!["current".to_string(), current],
                        vec!["provider".to_string(), provider.as_str().to_string()],
                    ]
                ),
                levels
                    .iter()
                    .map(|level| format!("`{level}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return CommandReply::said(text);
        }
        [word] => (*word).to_string(),
        _ => words.join(" "),
    };
    // Validated by `apply_effort` against the provider it holds under the
    // settings lock: a model switch in flight may change it.
    match state.apply_effort(conversation, &requested).await {
        // The provider the agent filed the level under: a model switch in
        // flight may have changed it since `current_model` above.
        Ok((provider, level)) => {
            let text =
                present::saved_as_default(SessionSetting::Effort, &level, Some(provider.as_str()));
            // Stored while thinking is off, and used again when it is on.
            let text = if state.session_thinking(conversation, &provider).as_deref() == Some("off")
            {
                present::applies_when_thinking_is_on(&text)
            } else {
                text
            };
            CommandReply::said(text).followed_by(&[FollowUp::Options])
        }
        Err(EffortRefusal::NoModel) => CommandReply::said(command_failure(
            "Assign a model first with /model before setting an effort.",
        )),
        Err(EffortRefusal::Unavailable(reason)) => {
            CommandReply::said(command_failure(reason.notice()))
        }
        Err(EffortRefusal::Unknown { provider, levels }) => {
            CommandReply::said(command_failure(present::unknown_setting(
                SessionSetting::Effort,
                &requested,
                Some(provider.as_str()),
                &levels,
            )))
        }
        Err(EffortRefusal::Agent(error)) => {
            CommandReply::said(command_failure(format!("Effort unchanged: {error}")))
        }
    }
}
