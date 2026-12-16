//! The fields of a provider's form: the API key, the key variable, the protocol and the engine.

use capabilities_core::sanitize_text;
use config::{BackendProtocol, Config, ProviderName};
use model::{Engine, EngineChoice};

use super::{FormView, AUTO, ENGINE_DETAIL};
use crate::credentials::{provider_account, KeyRefusal};
use crate::present::Unset;
use crate::settings::provider_ops;

/// What the API key field holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyValue {
    /// The key is being written to the OS keyring.
    Saving,
    /// A key is set (never shown).
    Secret,
    /// No key can be kept: the OS keyring is unavailable.
    KeyringUnavailable,
    /// No key.
    NotSet,
    /// The key in use comes from a variable (`from $NAME`, `overridden by
    /// $NAME`), never its value.
    Words(String),
}

impl KeyValue {
    /// The words of the field's value (`Unset`'s, for the ones it has).
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Self::Saving => Unset::Saving.render(),
            Self::Secret => Unset::Secret.render(),
            Self::KeyringUnavailable => Unset::KeyringUnavailable.render(),
            Self::NotSet => Unset::NotSet.render(),
            Self::Words(words) => words.clone(),
        }
    }
}

/// The API key field: its value, its detail line, and whether it is a
/// warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyField {
    pub value: KeyValue,
    pub detail: String,
    pub failing: bool,
}

/// The API key field of `view`. `saving` says the key is being written, which
/// the field shows. The reasons a key is not used (a project config moved
/// the address, the keyring's entry is for another address or cannot be
/// read) are the field's detail, in the words the Providers list and the Model
/// tab use.
#[must_use]
pub fn key_field(view: &FormView, cfg: &Config, saving: bool) -> KeyField {
    let unavailable = cfg.keyring_unavailable();
    let notes_for = if view.creating {
        view.name
            .as_deref()
            .and_then(|name| ProviderName::new(name).ok())
            .or_else(|| ProviderName::new("this provider").ok())
    } else {
        view.name
            .as_deref()
            .and_then(|name| ProviderName::new(name).ok())
    };
    let value = if saving {
        KeyValue::Saving
    } else if view.key_set {
        KeyValue::Secret
    } else if unavailable {
        KeyValue::KeyringUnavailable
    } else {
        KeyValue::NotSet
    };
    let mut field = if unavailable {
        // Without a keyring a key cannot be kept: say where one can come from.
        let detail = notes_for
            .as_ref()
            .map(|provider| cfg.keyring_unavailable_note(provider))
            .unwrap_or_default();
        KeyField {
            value,
            detail,
            failing: !view.key_set,
        }
    } else if view.creating {
        let account = view
            .name
            .as_deref()
            .map_or_else(|| "provider:<name>".to_string(), provider_account);
        KeyField {
            value,
            detail: format!(
                "Typed fresh; a saved key is never shown. Saved to the OS keyring as {account}, never to config.yaml."
            ),
            failing: false,
        }
    } else {
        KeyField {
            value,
            detail: "Typed fresh; a saved key is never shown. Saving it empty keeps the saved key."
                .to_string(),
            failing: false,
        }
    };
    // A key a project config took away is not used here, though one is saved:
    // the field would otherwise say only `not set`.
    if let (Some(words), true) = (&view.withheld, view.key_lost) {
        field.detail = format!(
            "Not used in this project: {words}. A key is used only with the address your \
             own config gives; set the address here, or give this project a provider of \
             its own."
        );
        field.failing = true;
    }
    // A saved key the keyring's entry says is for another address (or that cannot
    // be read) is not used either: say why, where the person is looking.
    if let (Some(refusal), false) = (view.refused, view.key_set) {
        field.detail = refused_words(refusal).to_string();
        field.failing = true;
    }
    // A set variable is the key in use, whatever else is saved: say so, never
    // the value.
    match (&view.from_variable, saving) {
        (Some(variable), false) => variable_key_field(variable, view.key_held),
        _ => field,
    }
}

/// Why a saved key is not used, on the key field's detail line.
#[must_use]
pub const fn refused_words(refusal: KeyRefusal) -> &'static str {
    match refusal {
        KeyRefusal::OtherAddress => {
            "The saved key was entered for another address, so it is not used; enter it again."
        }
        KeyRefusal::Unreadable => {
            "The saved key could not be read, so it is not used; enter it again."
        }
        KeyRefusal::NewerLulu => {
            "The saved key was written by a newer lulu, so it is not used; update lulu, or enter \
             it again."
        }
    }
}

/// The API key field while the set variable `variable` is the key in use: it
/// says so (`from $NAME`, or `overridden by $NAME` when a key is saved beside
/// it), never the value.
#[must_use]
pub fn variable_key_field(variable: &str, held: bool) -> KeyField {
    let (words, detail) = if held {
        (
            format!("overridden by ${variable}"),
            format!(
                "A key saved here is kept, but the set variable ${variable} is the key in use \
                 while it is set."
            ),
        )
    } else {
        (
            format!("from ${variable}"),
            format!(
                "The key is the value of ${variable} (never shown). A key saved here is kept \
                 and used when the variable is not set."
            ),
        )
    };
    KeyField {
        value: KeyValue::Words(words),
        detail,
        failing: false,
    }
}

/// The `API key variable` field: the NAME of the variable the key is read
/// from (plain text, not secret: only the name is ever saved).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableField {
    /// The name as the file spells it, made safe to draw.
    pub shown: Option<String>,
    pub detail: String,
    /// The name is not one that can be used: it is ignored.
    pub failing: bool,
}

/// The `API key variable` field of `view`.
#[must_use]
pub fn variable_field(view: &FormView) -> VariableField {
    let shown = view
        .key_env
        .as_deref()
        .map(|name| sanitize_text(name).into_owned());
    let valid = view
        .key_env
        .as_deref()
        .is_none_or(config::is_key_variable_name);
    let withheld = view.withheld.as_ref().map(|words| {
        format!(
            "Not used in this project: {words}, so the variable is not read here until your own \
             config gives the address. Only the name is saved, in your own config file."
        )
    });
    let detail = if let (true, Some(words)) = (valid, withheld) {
        words
    } else if valid {
        "Read the key from this environment variable when it is set; it wins over the keyring. \
         Only the name is saved."
            .to_string()
    } else {
        "Not a usable variable name (letters, digits and `_`, not starting with a digit, not a \
         system variable such as PATH or HOME): it is ignored."
            .to_string()
    };
    VariableField {
        shown,
        detail,
        failing: !valid,
    }
}

/// The protocol as the form names it.
#[must_use]
pub fn protocol_words(protocol: Option<BackendProtocol>) -> &'static str {
    protocol.map_or("none", BackendProtocol::config_str)
}

/// What speaks `protocol`, the protocol picker's detail line.
#[must_use]
pub const fn protocol_detail(protocol: BackendProtocol) -> &'static str {
    match protocol {
        BackendProtocol::OpenAi => {
            "OpenAI, and the servers that copy its API: Ollama, llama.cpp, vLLM, LM Studio, OpenRouter, Groq."
        }
        BackendProtocol::Anthropic => "Anthropic, and the servers that copy its API.",
    }
}

/// A provider's engine as the picker names it: `auto`, or the engine.
#[must_use]
pub fn engine_words(choice: EngineChoice) -> String {
    choice
        .named()
        .map_or_else(|| AUTO.to_string(), |engine| engine.label().to_string())
}

/// What the Engine field says: its detail line, and whether it is a warning
/// (a named engine left with no base URL still reaches the protocol's own
/// cloud).
#[must_use]
pub fn engine_field(view: &FormView) -> (String, bool) {
    match provider_ops::engine_without_address(view.engine, view.protocol, view.base_url.as_deref())
    {
        Some(words) => (words, true),
        None => (ENGINE_DETAIL.to_string(), false),
    }
}

/// A row of the engine picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOption {
    pub choice: EngineChoice,
    pub label: String,
    /// The address the engine is usually on, beside its name.
    pub aside: Option<&'static str>,
    pub detail: String,
    pub chosen: bool,
}

/// The engine picker's rows: `auto`, then every engine that serves the
/// provider's protocol, each with the address it is usually on.
#[must_use]
pub fn engine_options(
    protocol: Option<BackendProtocol>,
    chosen: EngineChoice,
) -> Vec<EngineOption> {
    let mut options = vec![EngineOption {
        choice: EngineChoice::Auto,
        label: AUTO.to_string(),
        aside: None,
        detail: "Detect the engine from the server's own answers when the model loads.".to_string(),
        chosen: chosen == EngineChoice::Auto,
    }];
    let Some(protocol) = protocol else {
        return options;
    };
    for engine in Engine::ALL
        .into_iter()
        .filter(|engine| providers::engine::serves(*engine, protocol))
    {
        let choice = EngineChoice::Named(engine);
        let preset = providers::engine::preset_base_url(engine, protocol);
        options.push(EngineOption {
            choice,
            label: engine.label().to_string(),
            aside: preset,
            detail: match preset {
                Some(url) => format!("Skip detection; an empty base URL takes {url}."),
                None => "Skip detection.".to_string(),
            },
            chosen: chosen == choice,
        });
    }
    options
}
