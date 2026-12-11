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

use crate::config_writer::{apply_config_change, ConfigWriter};

/// One sampling setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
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

impl Field {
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn stored(self, settings: &ModelSettings) -> Option<String> {
        fn text<T: ToString>(value: Option<T>) -> Option<String> {
            value.map(|value| value.to_string())
        }
        let s = settings;
        match self {
            Self::ContextWindow => text(s.context_window),
            Self::ReasoningBudget => text(s.reasoning_budget),
            Self::Temperature => text(s.temperature),
            Self::MaxTokens => text(s.max_tokens),
            Self::TopP => text(s.top_p),
            Self::TopK => text(s.top_k),
            Self::Seed => text(s.seed),
            Self::PresencePenalty => text(s.presence_penalty),
            Self::FrequencyPenalty => text(s.frequency_penalty),
            Self::StopSequences => s
                .stop_sequences
                .as_ref()
                .filter(|stops| !stops.is_empty())
                .map(|stops| stops.join(", ")),
        }
    }

    /// Set the field from `text`. Whether the settings changed: empty clears
    /// the field, an unparseable value leaves it as it was.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn commit(self, settings: &mut ModelSettings, text: &str) -> bool {
        let text = text.trim();
        let s = settings;
        match self {
            Self::ContextWindow => set_parsed(&mut s.context_window, text),
            Self::ReasoningBudget => set_parsed(&mut s.reasoning_budget, text),
            Self::Temperature => set_f64(&mut s.temperature, text),
            Self::TopP => set_f64(&mut s.top_p, text),
            Self::PresencePenalty => set_f64(&mut s.presence_penalty, text),
            Self::FrequencyPenalty => set_f64(&mut s.frequency_penalty, text),
            Self::MaxTokens => set_parsed(&mut s.max_tokens, text),
            Self::TopK => set_parsed(&mut s.top_k, text),
            Self::Seed => set_parsed(&mut s.seed, text),
            Self::StopSequences => set_stops(&mut s.stop_sequences, text),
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
    /// The [`Refusal`] that says why.
    pub fn check(self, text: &str) -> Result<(), Refusal> {
        let text = text.trim();
        if text.is_empty() || self == Self::StopSequences {
            return Ok(());
        }
        match self {
            Self::ContextWindow => {
                let window = text.parse::<usize>().map_err(|_| Refusal::NotANumber)?;
                providers::plausible_context_window(window)
                    .map(|_| ())
                    .ok_or(Refusal::ImplausibleWindow)
            }
            Self::MaxTokens | Self::ReasoningBudget => {
                let tokens = text.parse::<u32>().map_err(|_| Refusal::NotANumber)?;
                if tokens == 0 {
                    Err(Refusal::Zero)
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
pub enum Refusal {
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
pub enum Saved {
    /// Nothing: no such field.
    Nothing,
    /// The value was refused and nothing changed.
    Refused(Refusal),
    /// Written to the user's own file.
    Written,
    /// Written to the user's own file, but the project's config sets the field
    /// to something else and wins in this session: its value, as text.
    Overridden(String),
}

impl Saved {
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

/// Enter in the field named `label` (a [`Field::label`]): save `text` as
/// `model`'s setting in the user's own file. The field alone is changed, on
/// the model's settings as that file holds them, so what a project's config
/// sets is not copied into it. `project` is what the project config of the
/// session's folder sets for the model ([`project_settings`]): when it sets
/// this field to something other than what is now saved, it still wins in the
/// session's config, and on the next start ([`Saved::Overridden`]).
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn save(
    model: &ModelRef,
    label: &str,
    text: &str,
    project: &ModelSettings,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Saved {
    let Some(field) = Field::of(label) else {
        return Saved::Nothing;
    };
    if let Err(refusal) = field.check(text) {
        return Saved::Refused(refusal);
    }
    // A text the field does not take leaves it as it was.
    if !field.commit(&mut global_cfg.model_settings(model), text) {
        return Saved::Refused(Refusal::NotANumber);
    }
    // Each document changes the field on its own settings; the accessor drops
    // an empty entry, keeping the file clean.
    apply_config_change(cfg, global_cfg, writer, |c| {
        let mut settings = c.model_settings(model);
        field.commit(&mut settings, text);
        c.set_model_settings(model, settings);
    });
    // What the project sets stays in force in the config the session runs on.
    let Some(project) = field.stored(project) else {
        return Saved::Written;
    };
    if field.stored(&global_cfg.model_settings(model)).as_deref() == Some(project.as_str()) {
        return Saved::Written;
    }
    let mut kept = (**cfg).clone();
    let mut settings = kept.model_settings(model);
    field.commit(&mut settings, &project);
    kept.set_model_settings(model, settings);
    *cfg = Arc::new(kept);
    Saved::Overridden(project)
}

/// What is known of `model` with `field` (the window, the reply room or the
/// thinking budget) blank and every other setting as configured: the value
/// automatic gives that field, which its blank box shows beside it
/// ([`crate::present::limit_hint`]) and which is the value in force when it
/// is blank.
#[must_use]
pub fn automatic(model: &ModelRef, cfg: &Config, field: Field) -> crate::model_facts::ModelFacts {
    let mut blank = cfg.clone();
    let mut settings = blank.model_settings(model);
    field.commit(&mut settings, "");
    blank.set_model_settings(model, settings);
    crate::model_facts::ModelFacts::for_model(model, &blank)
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn commit_parses_sets_and_clears() {
        let mut s = ModelSettings::default();
        assert!(Field::Temperature.commit(&mut s, "0.2"));
        assert_eq!(s.temperature, Some(0.2));
        assert!(Field::MaxTokens.commit(&mut s, "2048"));
        assert_eq!(s.max_tokens, Some(2048));
        // Empty clears to None.
        assert!(Field::Temperature.commit(&mut s, ""));
        assert_eq!(s.temperature, None);
        // Unparseable leaves the value untouched and reports "no change".
        s.top_k = Some(40);
        assert!(!Field::TopK.commit(&mut s, "abc"));
        assert_eq!(s.top_k, Some(40));
    }

    #[test]
    fn stop_sequences_round_trip_and_clear() {
        let mut s = ModelSettings::default();
        assert!(Field::StopSequences.commit(&mut s, "END, STOP ,, done"));
        assert_eq!(
            s.stop_sequences,
            Some(vec!["END".into(), "STOP".into(), "done".into()])
        );
        assert_eq!(
            Field::StopSequences.stored(&s).as_deref(),
            Some("END, STOP, done")
        );
        assert!(Field::StopSequences.commit(&mut s, "   "));
        assert_eq!(s.stop_sequences, None);
    }

    fn local_with(settings: ModelSettings) -> (Config, ModelRef) {
        let model = ModelRef::new(config::ProviderName::openai(), "m");
        let mut cfg = Config::default();
        cfg.providers.insert(
            config::ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some("http://127.0.0.1:9/v1".into()),
                ..Default::default()
            },
        );
        cfg.set_model_settings(&model, settings);
        (cfg, model)
    }

    /// What automatic gives a field is read with that field blank and the
    /// others as configured: a set window shapes the reply room a blank box
    /// would get, so the hint equals what is in force once it is blank.
    #[test]
    fn automatic_blanks_only_the_field_it_is_asked_about() {
        use model::LimitSource;
        let (cfg, model) = local_with(ModelSettings {
            context_window: Some(262_144),
            max_tokens: Some(512),
            temperature: Some(0.3),
            ..ModelSettings::default()
        });
        let in_force = |cfg: &Config| crate::model_facts::ModelFacts::for_model(&model, cfg);
        // The window is blank in the window's own answer, and not in the others'.
        let window = automatic(&model, &cfg, Field::ContextWindow);
        assert_ne!(
            window.limits.window.map(|w| w.source),
            Some(LimitSource::Configured)
        );
        let reply = automatic(&model, &cfg, Field::MaxTokens);
        assert_eq!(
            reply.limits.window.map(|w| w.tokens),
            Some(262_144),
            "the set window stays"
        );
        assert_ne!(reply.plan.reply, 512);
        // That is the room a blank box gets: clearing it makes the plan equal.
        let mut cleared = cfg.clone();
        let mut settings = cleared.model_settings(&model);
        settings.max_tokens = None;
        cleared.set_model_settings(&model, settings);
        assert_eq!(in_force(&cleared).plan.reply, reply.plan.reply);
        // And the budget's hint reads the configured window and reply room.
        let budget = automatic(&model, &cfg, Field::ReasoningBudget);
        assert_eq!(budget.plan.reply, 512);
        assert_eq!(
            cfg.model_settings(&model).context_window,
            Some(262_144),
            "the config keeps what it had"
        );
    }

    #[test]
    fn a_value_the_resolver_would_ignore_is_refused() {
        assert_eq!(Field::MaxTokens.check("0"), Err(Refusal::Zero));
        assert_eq!(Field::ReasoningBudget.check(" 0 "), Err(Refusal::Zero));
        assert_eq!(Field::MaxTokens.check("lots"), Err(Refusal::NotANumber));
        assert_eq!(Field::MaxTokens.check("-1"), Err(Refusal::NotANumber));
        assert_eq!(
            Field::ContextWindow.check("0"),
            Err(Refusal::ImplausibleWindow)
        );
        assert_eq!(
            Field::ContextWindow.check("100000001"),
            Err(Refusal::ImplausibleWindow)
        );
        assert_eq!(Field::ContextWindow.check("x"), Err(Refusal::NotANumber));
        for ok in ["1", "32768", "100000000", ""] {
            assert_eq!(Field::ContextWindow.check(ok), Ok(()), "{ok:?}");
        }
        assert_eq!(Field::MaxTokens.check(""), Ok(()));
        assert_eq!(Field::Temperature.check("0"), Ok(()));
    }

    /// A save changes the user's own file's field and nothing else, so what a
    /// project's config sets is not copied into the file; where the project
    /// config sets the field it keeps winning in the session's config, and the
    /// save says so, even when the user's file holds the very value the
    /// project does.
    #[test]
    fn a_save_writes_the_users_file_and_a_project_value_still_wins() {
        let (runtime, model) = local_with(ModelSettings {
            temperature: Some(0.9),
            max_tokens: Some(1_000),
            ..ModelSettings::default()
        });
        // The user's file holds the same temperature the project does.
        let (user, _) = local_with(ModelSettings {
            temperature: Some(0.9),
            max_tokens: Some(1_000),
            ..ModelSettings::default()
        });
        let project = ModelSettings {
            temperature: Some(0.9),
            ..ModelSettings::default()
        };
        let mut runtime = Arc::new(runtime);
        let mut global = Arc::new(user);
        let writer = ConfigWriter::test_sink();

        // A field the project does not set: written.
        let saved = save(
            &model,
            "Reply room",
            "2048",
            &project,
            &mut runtime,
            &mut global,
            &writer,
        );
        assert_eq!(saved, Saved::Written);
        assert_eq!(global.model_settings(&model).max_tokens, Some(2048));
        assert_eq!(runtime.model_settings(&model).max_tokens, Some(2048));

        // A field the project sets, to what the user's file holds too: the
        // user's file changes, the session does not.
        let saved = save(
            &model,
            "Temperature",
            "0.2",
            &project,
            &mut runtime,
            &mut global,
            &writer,
        );
        assert_eq!(saved, Saved::Overridden("0.9".into()));
        assert_eq!(global.model_settings(&model).temperature, Some(0.2));
        assert_eq!(runtime.model_settings(&model).temperature, Some(0.9));
        let saved = save(
            &model,
            "Temperature",
            "",
            &project,
            &mut runtime,
            &mut global,
            &writer,
        );
        assert_eq!(saved, Saved::Overridden("0.9".into()));
        assert_eq!(global.model_settings(&model).temperature, None);
        assert_eq!(runtime.model_settings(&model).temperature, Some(0.9));
        // Typing the project's own value is no conflict.
        let saved = save(
            &model,
            "Temperature",
            "0.9",
            &project,
            &mut runtime,
            &mut global,
            &writer,
        );
        assert_eq!(saved, Saved::Written);

        // Refusals change nothing.
        let none = ModelSettings::default();
        assert_eq!(
            save(
                &model,
                "Reply room",
                "0",
                &none,
                &mut runtime,
                &mut global,
                &writer
            ),
            Saved::Refused(Refusal::Zero)
        );
        assert_eq!(global.model_settings(&model).max_tokens, Some(2048));
        assert_eq!(
            save(
                &model,
                "Nope",
                "1",
                &none,
                &mut runtime,
                &mut global,
                &writer
            ),
            Saved::Nothing
        );
    }

    /// A project config cannot set the window, the reply room or the thinking
    /// budget (they are the user's own file's), so none is ever an override;
    /// what it may set is read from the file itself.
    #[test]
    fn what_a_project_may_set_is_read_from_its_file() {
        let dir =
            std::env::temp_dir().join(format!("lulu-project-settings-{}", std::process::id()));
        let lulu = dir.join(".lulu");
        std::fs::create_dir_all(&lulu).unwrap();
        std::fs::write(
            lulu.join("config.yaml"),
            "providers:\n  openai:\n    protocol: openai-compatible\n    models:\n      m:\n        temperature: 0.9\n        context_window: 4096\n        max_tokens: 64\n",
        )
        .unwrap();
        let model = ModelRef::new(config::ProviderName::openai(), "m");
        let project = project_settings(&dir, &model);
        assert_eq!(project.temperature, Some(0.9));
        assert_eq!(project.context_window, None);
        assert_eq!(project.max_tokens, None);
        let bare = std::env::temp_dir().join(format!("lulu-no-project-{}", std::process::id()));
        std::fs::create_dir_all(&bare).unwrap();
        assert_eq!(project_settings(&bare, &model), ModelSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bare);
    }

    #[test]
    fn integer_field_rejects_float() {
        let mut s = ModelSettings::default();
        assert!(!Field::MaxTokens.commit(&mut s, "0.5"));
        assert_eq!(s.max_tokens, None);
    }
}
