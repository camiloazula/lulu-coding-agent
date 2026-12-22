//! Tests of the model facts, the context page, the meter's limits and folder names.

use capabilities_core::budget::WindowPlan;

use super::{exact_tokens, model_fact_rows, model_fact_summary};

#[test]
fn exact_tokens_group_their_thousands() {
    assert_eq!(exact_tokens(0), "0");
    assert_eq!(exact_tokens(999), "999");
    assert_eq!(exact_tokens(1_000), "1,000");
    assert_eq!(exact_tokens(262_144), "262,144");
    assert_eq!(exact_tokens(1_050_000), "1,050,000");
}

/// The facts read the same everywhere: the engine and how it was known,
/// each limit with its source, the budget, and the engine's own knob only
/// beside a window it reports.
#[test]
fn model_facts_read_as_rows() {
    use crate::bundle::model_facts::{EngineFound, ModelFacts};
    use model::{Engine, Limit, LimitSource, ModelLimits};
    let limits = ModelLimits {
        output_cap: Some(Limit::new(4_096, LimitSource::Configured)),
        ..ModelLimits::with_window(32_768, LimitSource::Engine)
    };
    let facts = ModelFacts {
        engine: EngineFound::Detected(Engine::Ollama),
        limits,
        input_budget: Some(26_214),
        plan: WindowPlan::compute(&limits, &model::EngineProfile::UNKNOWN),
        knob: Some("num_ctx"),
    };
    let rows: Vec<(String, String)> = model_fact_rows(&facts)
        .into_iter()
        .map(|row| (row.field, row.value))
        .collect();
    let row = |field: &str, value: &str| (field.to_string(), value.to_string());
    assert_eq!(
        rows,
        vec![
            row("Engine", "Ollama, detected"),
            row("Window", "32,768 tokens, reported by the engine"),
            row("Input limit", "unknown"),
            row("Output cap", "4,096 tokens, set in config"),
            row("Input budget", "26,214 tokens"),
            row("Reply room", "4,096 tokens"),
            row("Thinking allowance", "none beyond the reply room"),
            row(
                "Tool result cap",
                "4,000 characters each, more goes to a file"
            ),
            row("To raise the window", "num_ctx"),
        ]
    );
    let unknown = ModelFacts {
        engine: EngineFound::NotDetected,
        limits: ModelLimits::UNKNOWN,
        input_budget: None,
        plan: WindowPlan::compute(&ModelLimits::UNKNOWN, &model::EngineProfile::UNKNOWN),
        knob: None,
    };
    // Where the engine names the model's training maximum it has a row of
    // its own, before the knob, which keeps its words.
    let below = ModelLimits {
        training_max: Some(262_144),
        ..ModelLimits::with_window(32_768, LimitSource::Engine)
    };
    let facts_below = ModelFacts {
        limits: below,
        plan: WindowPlan::compute(&below, &model::EngineProfile::UNKNOWN),
        ..facts
    };
    let rows = model_fact_rows(&facts_below);
    let at = rows
        .iter()
        .position(|row| row.field == "Training maximum")
        .expect("a training maximum row");
    assert_eq!(rows[at].value, "262,144 tokens, named by the engine");
    assert_eq!(rows[at + 1].field, "To raise the window");
    assert_eq!(rows[at + 1].value, "num_ctx");
    let rows = model_fact_rows(&unknown);
    assert_eq!(rows.len(), 8, "no knob without an engine window");
    assert_eq!(rows[0].value, "not detected yet");
    assert_eq!(rows[4].value, "no limit while the window is unknown");
    assert_eq!(rows[5].field, "Reply room");
    assert_eq!(model_fact_summary(&facts), "Ollama · 32,768 tokens");
    assert_eq!(model_fact_summary(&unknown), "not detected yet · unknown");
}

/// A folder under the home starts with `~`, a sandbox elsewhere is whole, and
/// an empty or relative "home" (`HOME=""`) shortens nothing.
#[test]
fn a_folder_is_named_with_a_tilde_under_the_real_home() {
    use std::path::{Path, PathBuf};
    // Absolute on this platform, and named with its separator.
    let at = |path: &str| PathBuf::from(if cfg!(windows) { "C:" } else { "" }.to_string() + path);
    let shown = |path: &str| {
        if cfg!(windows) {
            path.replace('/', "\\")
        } else {
            path.to_string()
        }
    };
    let whole = |path: &str| shown(&at(path).to_string_lossy());
    let home = at("/Users/me");
    assert_eq!(
        super::folder(&at("/Users/me/.lulu"), Some(&home)),
        shown("~/.lulu")
    );
    assert_eq!(super::folder(&home, Some(&home)), "~");
    assert_eq!(
        super::folder(&at("/tmp/agent-1"), Some(&home)),
        whole("/tmp/agent-1")
    );
    assert_eq!(
        super::folder(&at("/tmp/agent-1"), None),
        whole("/tmp/agent-1")
    );
    assert_eq!(
        super::folder(Path::new(".lulu"), Some(Path::new(""))),
        ".lulu",
        "an empty home is no home"
    );
}

/// A name under a folder is joined as the folder is spelled.
#[test]
fn a_name_in_a_folder_takes_the_folders_separator() {
    assert_eq!(super::in_folder("~/.lulu", "logs"), "~/.lulu/logs");
    let windows = if cfg!(windows) {
        r"~\.lulu\logs"
    } else {
        r"~\.lulu/logs"
    };
    assert_eq!(super::in_folder(r"~\.lulu", "logs"), windows);
}

/// The context page's words: where a conversation compacts itself, what
/// compacting now does, the notes under the parts, and what each limit's
/// hint says blank gives.
#[test]
fn the_context_page_words_say_where_it_compacts_and_what_blank_gives() {
    use crate::bundle::model_facts::{EngineFound, ModelFacts};
    use crate::settings::model_ops::sampling::SamplingField;
    use capabilities_core::CompactionEstimate;
    use model::{Limit, LimitSource, ModelLimits};

    let plan = WindowPlan::compute(
        &ModelLimits::with_window(262_144, LimitSource::Engine),
        &model::EngineProfile::UNKNOWN,
    );
    assert_eq!(
        super::compaction_trigger(&plan),
        format!(
            "Compacts itself at ~{}, {}% of the window",
            super::meter_tokens(plan.compact_trigger),
            plan.compact_trigger * 100 / 262_144
        )
    );
    let unknown = WindowPlan::compute(&ModelLimits::UNKNOWN, &model::EngineProfile::UNKNOWN);
    assert_eq!(
        super::compaction_trigger(&unknown),
        "Compacts itself once the window is known"
    );
    assert_eq!(
        super::compaction_preview(&CompactionEstimate {
            folded_messages: 9,
            folded_turns: 4,
            folded_tokens: 12_300,
            summary_tokens: 1_200,
        }),
        "Folds 4 turns (~12.3K) into a summary of ~1.2K and frees ~11.1K"
    );
    assert_eq!(super::turns_carried(1), "1 turn");
    assert_eq!(super::turns_carried(3), "3 turns");
    assert_eq!(
        super::workspace_share(300),
        "~300 of it is the project and skills"
    );
    assert_eq!(
        super::limit_words(Some(Limit::new(32_768, LimitSource::Engine))),
        "32,768 tokens, reported by the engine"
    );
    assert_eq!(super::limit_words(None), "unknown");

    // One name for each setting, in every frontend and the plan's rows.
    assert_eq!(SamplingField::ContextWindow.label(), "Context window");
    assert_eq!(SamplingField::MaxTokens.label(), "Reply room");
    assert_eq!(SamplingField::ReasoningBudget.label(), "Thinking budget");
    assert_eq!(
        super::window_line(Some(Limit::new(32_768, LimitSource::Configured))),
        "Window: 32,768 tokens, set in config"
    );

    let facts = ModelFacts {
        engine: EngineFound::NotDetected,
        limits: ModelLimits::with_window(32_768, LimitSource::Engine),
        input_budget: None,
        plan: WindowPlan::compute(
            &ModelLimits::with_window(32_768, LimitSource::Engine),
            &model::EngineProfile::UNKNOWN,
        ),
        knob: None,
    };
    assert_eq!(
        super::limit_hint(SamplingField::ContextWindow, &facts),
        "Tokens the model reads at most. Blank is automatic: 32,768 tokens, reported by the engine."
    );
    assert_eq!(
        super::limit_hint(SamplingField::MaxTokens, &facts),
        format!(
            "The room held for one reply's answer. Blank is automatic: {} tokens.",
            exact_tokens(facts.plan.reply)
        )
    );
    assert!(
        super::limit_hint(SamplingField::ReasoningBudget, &facts).contains("Blank is automatic: "),
        "{}",
        super::limit_hint(SamplingField::ReasoningBudget, &facts)
    );
    let none = ModelFacts {
        limits: ModelLimits::UNKNOWN,
        plan: unknown,
        ..facts
    };
    assert_eq!(
        super::limit_hint(SamplingField::ContextWindow, &none),
        "Tokens the model reads at most. Blank is automatic, and nothing says the window yet."
    );
}

/// A limit's box says what automatic is, and what a save or a refusal says.
#[test]
fn a_limit_box_says_what_automatic_is_and_what_saving_says() {
    use crate::bundle::model_facts::{EngineFound, ModelFacts};
    use crate::settings::model_ops::sampling::{SamplingField, SamplingRefusal};
    use model::{LimitSource, ModelLimits};

    let limits = ModelLimits::with_window(32_768, LimitSource::Engine);
    let facts = ModelFacts {
        engine: EngineFound::NotDetected,
        limits,
        input_budget: None,
        plan: WindowPlan::compute(&limits, &model::EngineProfile::UNKNOWN),
        knob: None,
    };
    assert_eq!(
        super::limit_placeholder(SamplingField::ContextWindow, &facts),
        "automatic · 32,768"
    );
    assert_eq!(
        super::limit_placeholder(SamplingField::MaxTokens, &facts),
        format!("automatic · {}", exact_tokens(facts.plan.reply))
    );
    let unknown = ModelFacts {
        limits: ModelLimits::UNKNOWN,
        plan: WindowPlan::compute(&ModelLimits::UNKNOWN, &model::EngineProfile::UNKNOWN),
        ..facts
    };
    assert_eq!(
        super::limit_placeholder(SamplingField::ContextWindow, &unknown),
        "automatic"
    );
    assert_eq!(
        super::limits_note("local:qwen", true),
        "Set for local:qwen, the model of the session in front. A blank box is automatic."
    );
    assert_eq!(
        super::limits_note("local:qwen", false),
        "Set for local:qwen, the default model. A blank box is automatic."
    );
    assert_eq!(
        super::setting_refused(SamplingField::MaxTokens, SamplingRefusal::NotANumber),
        "Reply room takes a whole number of tokens, or nothing for automatic."
    );
    assert_eq!(
        super::setting_refused(SamplingField::MaxTokens, SamplingRefusal::Zero),
        "A reply room of 0 is ignored: use a number above 0, or nothing for automatic."
    );
    assert!(
        super::setting_refused(SamplingField::ReasoningBudget, SamplingRefusal::Zero)
            .ends_with("Thinking switch.")
    );
    assert_eq!(
        super::setting_refused(SamplingField::ContextWindow, SamplingRefusal::ImplausibleWindow),
        "Context window must be between 1 and 100,000,000 tokens; a window outside that is ignored. Leave it blank for automatic."
    );
    assert_eq!(
        super::limit_saved(SamplingField::ContextWindow, "local:qwen", "32768"),
        "Context window for local:qwen is 32768 tokens."
    );
    assert_eq!(
        super::limit_saved(SamplingField::ReasoningBudget, "local:qwen", " "),
        "Thinking budget for local:qwen is automatic again."
    );
    assert_eq!(
        super::setting_overridden(SamplingField::Temperature, "local:qwen", "0.9"),
        "Temperature for local:qwen is saved in your config, but this project's config sets it to 0.9, which wins here."
    );
    assert_eq!(
        super::setting_refused(SamplingField::Temperature, SamplingRefusal::NotANumber),
        "Temperature takes a number, or nothing for the default."
    );
}
