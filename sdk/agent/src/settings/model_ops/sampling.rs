//! The sampling settings of one `provider:model` (temperature, max tokens,
//! top p, …): which there are, how each reads as text and takes text, and the
//! save.
//!
//! They live under `providers.<provider>.models.<model>` (read with
//! `Config::model_settings`, written with `Config::set_model_settings`), the
//! one place `resolve_model` reads. The provider bakes them in when it is
//! built, so a change that was made asks the frontend to rebuild the bundle.

use std::sync::Arc;

use config::{Config, ModelRef, ModelSettings};

use crate::settings::config_writer::{apply_config_change, ConfigWriter};

/// One sampling setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplingField {
    ContextWindow,
    ReasoningBudget,
    Temperature,
    MaxTokens,
    TopP,
    TopK,
    Seed,
    PresencePenalty,
    FrequencyPenalty,
    StopSequences,
}

impl SamplingField {
    pub const ALL: [Self; 10] = [
        Self::ContextWindow,
        Self::ReasoningBudget,
        Self::Temperature,
        Self::MaxTokens,
        Self::TopP,
        Self::TopK,
        Self::Seed,
        Self::PresencePenalty,
        Self::FrequencyPenalty,
        Self::StopSequences,
    ];

    /// Its row's label, which is also the row's id.
    pub const fn label(self) -> &'static str {
        match self {
            Self::ContextWindow => "Context window",
            Self::ReasoningBudget => "Thinking budget",
            Self::Temperature => "Temperature",
            Self::MaxTokens => "Reply room",
            Self::TopP => "Top p",
            Self::TopK => "Top k",
            Self::Seed => "Seed",
            Self::PresencePenalty => "Presence penalty",
            Self::FrequencyPenalty => "Frequency penalty",
            Self::StopSequences => "Stop sequences",
        }
    }

    pub fn of(row: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.label() == row)
    }

    /// The field's stored value as text; `None` when it is unset.
    pub fn stored(self, settings: &ModelSettings) -> Option<String> {
        fn text<T: ToString>(value: Option<T>) -> Option<String> {
            value.map(|value| value.to_string())
        }
        let sampling = settings;
        match self {
            Self::ContextWindow => text(sampling.context_window),
            Self::ReasoningBudget => text(sampling.reasoning_budget),
            Self::Temperature => text(sampling.temperature),
            Self::MaxTokens => text(sampling.max_tokens),
            Self::TopP => text(sampling.top_p),
            Self::TopK => text(sampling.top_k),
            Self::Seed => text(sampling.seed),
            Self::PresencePenalty => text(sampling.presence_penalty),
            Self::FrequencyPenalty => text(sampling.frequency_penalty),
            Self::StopSequences => sampling
                .stop_sequences
                .as_ref()
                .filter(|stops| !stops.is_empty())
                .map(|stops| stops.join(", ")),
        }
    }

    /// Set the field from `text`. Whether the settings changed: empty clears
    /// the field, an unparseable value leaves it as it was.
    pub fn commit(self, settings: &mut ModelSettings, text: &str) -> bool {
        let text = text.trim();
        let sampling = settings;
        match self {
            Self::ContextWindow => set_parsed(&mut sampling.context_window, text),
            Self::ReasoningBudget => set_parsed(&mut sampling.reasoning_budget, text),
            Self::Temperature => set_f64(&mut sampling.temperature, text),
            Self::TopP => set_f64(&mut sampling.top_p, text),
            Self::PresencePenalty => set_f64(&mut sampling.presence_penalty, text),
            Self::FrequencyPenalty => set_f64(&mut sampling.frequency_penalty, text),
            Self::MaxTokens => set_parsed(&mut sampling.max_tokens, text),
            Self::TopK => set_parsed(&mut sampling.top_k, text),
            Self::Seed => set_parsed(&mut sampling.seed, text),
            Self::StopSequences => set_stops(&mut sampling.stop_sequences, text),
        }
    }

    pub const fn detail(self) -> &'static str {
        match self {
            Self::ContextWindow => {
                "Tokens the model reads at most. Blank is automatic: what the server reports."
            }
            Self::ReasoningBudget => {
                "Tokens a reply may spend thinking, on top of the answer's room. Blank is automatic: a quarter of the output cap."
            }
            Self::MaxTokens => {
                "The room held for one reply's answer. Blank is automatic: a share of the window."
            }
            Self::StopSequences => "Comma-separated; the reply ends at the first one.",
            _ => "Blank uses the provider's default.",
        }
    }

    /// Whether this is one of the three limits (the window, the reply room, the
    /// thinking budget) whose values are tokens and whose words are the
    /// context page's.
    #[must_use]
    pub const fn is_limit(self) -> bool {
        matches!(
            self,
            Self::ContextWindow | Self::MaxTokens | Self::ReasoningBudget
        )
    }

    /// Whether `text` could be saved for this field: what the resolver would
    /// ignore (a reply room or thinking budget of `0`, a window outside what
    /// a window can be) is refused, so a saved value is one in force. Empty
    /// clears the field and is always accepted.
    ///
    /// # Errors
    /// The [`SamplingRefusal`] that says why.
    pub fn check(self, text: &str) -> Result<(), SamplingRefusal> {
        let text = text.trim();
        if text.is_empty() || self == Self::StopSequences {
            return Ok(());
        }
        match self {
            Self::ContextWindow => {
                let window = text
                    .parse::<usize>()
                    .map_err(|_| SamplingRefusal::NotANumber)?;
                providers::plausible_context_window(window)
                    .map(|_| ())
                    .ok_or(SamplingRefusal::ImplausibleWindow)
            }
            Self::MaxTokens | Self::ReasoningBudget => {
                let tokens = text
                    .parse::<u32>()
                    .map_err(|_| SamplingRefusal::NotANumber)?;
                if tokens == 0 {
                    Err(SamplingRefusal::Zero)
                } else {
                    Ok(())
                }
            }
            // The others: `commit` refuses what is not a number.
            _ => Ok(()),
        }
    }
}

/// Why a value was not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplingRefusal {
    /// Not a number the field takes.
    NotANumber,
    /// `0` for a reply room or a thinking budget, which the resolver ignores.
    Zero,
    /// A context window the resolver would not accept (below 1 or above
    /// [`providers::MAX_REASONABLE_CONTEXT_WINDOW`]).
    ImplausibleWindow,
}

/// What [`save`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedSampling {
    /// Nothing: no such field.
    Nothing,
    /// The value was refused and nothing changed.
    Refused(SamplingRefusal),
    /// Written to the user's own file.
    Written,
    /// Written to the user's own file, but the project's config sets the field
    /// to something else and wins in this session: its value, as text.
    Overridden(String),
}

impl SavedSampling {
    /// Whether the user's file changed, so the frontend rebuilds the bundle.
    #[must_use]
    pub const fn changed(&self) -> bool {
        matches!(self, Self::Written | Self::Overridden(_))
    }
}

/// What the project config at or above `folder` sets on `model`'s settings
/// that lulu honours ([`config::ProjectFile::model_settings`]): nothing when
/// there is none or it cannot be read. This, not a comparison of merged
/// configs, is what says whether a project overrides a field.
#[must_use]
pub fn project_settings(folder: &std::path::Path, model: &ModelRef) -> ModelSettings {
    config::ProjectFile::find(folder)
        .ok()
        .flatten()
        .map(|file| file.model_settings(model))
        .unwrap_or_default()
}

/// What was entered in a field of a model's settings: `text`, in the field
/// named `label` (a [`SamplingField::label`]) of `model`'s settings, with
/// `project` what the project config of the session's folder sets for the
/// model ([`project_settings`]).
pub struct Entered<'a> {
    pub model: &'a ModelRef,
    pub label: &'a str,
    pub text: &'a str,
    pub project: &'a ModelSettings,
}

/// Enter in a field ([`Entered`]): save its text as the model's setting in
/// the user's own file. The field alone is changed, on the model's settings
/// as that file holds them, so what a project's config sets is not copied
/// into it. When the project sets this field to something other than what is
/// now saved, it still wins in the session's config, and on the next start
/// ([`SavedSampling::Overridden`]).
pub fn save(
    entered: &Entered<'_>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> SavedSampling {
    let Entered {
        model,
        label,
        text,
        project,
    } = *entered;
    let Some(field) = SamplingField::of(label) else {
        return SavedSampling::Nothing;
    };
    if let Err(refusal) = field.check(text) {
        return SavedSampling::Refused(refusal);
    }
    // A text the field does not take leaves it as it was.
    if !field.commit(&mut global_cfg.model_settings(model), text) {
        return SavedSampling::Refused(SamplingRefusal::NotANumber);
    }
    // Each document changes the field on its own settings; the accessor drops
    // an empty entry, keeping the file clean.
    apply_config_change(cfg, global_cfg, writer, |edited_cfg| {
        let mut settings = edited_cfg.model_settings(model);
        field.commit(&mut settings, text);
        edited_cfg.set_model_settings(model, settings);
    });
    // What the project sets stays in force in the config the session runs on.
    let Some(project) = field.stored(project) else {
        return SavedSampling::Written;
    };
    if field.stored(&global_cfg.model_settings(model)).as_deref() == Some(project.as_str()) {
        return SavedSampling::Written;
    }
    let mut kept = (**cfg).clone();
    let mut settings = kept.model_settings(model);
    field.commit(&mut settings, &project);
    kept.set_model_settings(model, settings);
    *cfg = Arc::new(kept);
    SavedSampling::Overridden(project)
}

/// What is known of `model` with `field` (the window, the reply room or the
/// thinking budget) blank and every other setting as configured: the value
/// automatic gives that field, which its blank box shows beside it
/// ([`crate::present::limit_hint`]) and which is the value in force when it
/// is blank.
#[must_use]
pub fn automatic(
    model: &ModelRef,
    cfg: &Config,
    field: SamplingField,
) -> crate::bundle::model_facts::ModelFacts {
    let mut blank = cfg.clone();
    let mut settings = blank.model_settings(model);
    field.commit(&mut settings, "");
    blank.set_model_settings(model, settings);
    crate::bundle::model_facts::ModelFacts::for_model(model, &blank)
}

/// Set a float slot from text: empty clears, a finite parse sets, otherwise
/// leave untouched. Returns whether the slot changed.
fn set_f64(slot: &mut Option<f64>, text: &str) -> bool {
    if text.is_empty() {
        *slot = None;
        return true;
    }
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => {
            *slot = Some(value);
            true
        }
        _ => false,
    }
}

/// Set an integer slot from text via `FromStr`: empty clears to `None`, a
/// successful parse sets, an unparseable value leaves it untouched. Returns
/// whether the slot changed. Shared by the `usize` / `u32` / `i64` fields
/// (`set_f64` stays separate for its `is_finite` guard).
fn set_parsed<T: std::str::FromStr>(slot: &mut Option<T>, text: &str) -> bool {
    if text.is_empty() {
        *slot = None;
        return true;
    }
    match text.parse::<T>() {
        Ok(value) => {
            *slot = Some(value);
            true
        }
        Err(_) => false,
    }
}

/// Set the stop-sequences slot from comma-separated text. Empty (or all-blank)
/// clears it; otherwise each non-blank, trimmed segment becomes an entry.
fn set_stops(slot: &mut Option<Vec<String>>, text: &str) -> bool {
    let stops: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|stop| !stop.is_empty())
        .map(str::to_owned)
        .collect();
    *slot = if stops.is_empty() { None } else { Some(stops) };
    true
}

#[cfg(test)]
mod tests;
