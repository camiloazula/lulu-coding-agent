//! The words for providers: the keys a frontend does not use, web search and key summaries.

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
        cfg.held_keys
            .refused_keys
            .get(provider)
            .map(|refusal| match refusal {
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
    pub const fn pointer(self, frontend: ActionWords) -> &'static str {
        match (frontend, self) {
            (ActionWords::Tui, Self::ProjectConfig) => " ctrl+e for details.",
            (ActionWords::Tui, Self::OtherAddress | Self::Unreadable) => {
                " ctrl+e to enter it again."
            }
            (ActionWords::Tui, Self::NewerLulu) => " Update lulu first.",
            (ActionWords::App, Self::NewerLulu) => " Update lulu first.",
            (ActionWords::App, _) => "",
        }
    }

    /// The sentence the Model tab or popover gives in place of "No API key",
    /// for a provider whose model list is not asked for, in `frontend`'s words.
    #[must_use]
    pub fn line(self, frontend: ActionWords) -> String {
        format!("{}{}", self.reason(), self.pointer(frontend))
    }
}

/// Which frontend's words a notice or a line is written in, where an action
/// has a name of its own in each: a key in the terminal, a link or a window in
/// the app. The SDK writes the sentence once and the table here says the action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionWords {
    /// The terminal UI: actions are keys (`ctrl+e`).
    Tui,
    /// The desktop app: actions are rows, links and windows beside the words.
    App,
}

impl ActionWords {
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
pub fn web_search_refused(member: &crate::settings::capability_rows::Member) -> String {
    format!(
        "{} cannot serve web search: {}.",
        member.name,
        member.aside()
    )
}

/// What `/websearch <text>` says when no choice is named `text`, with the
/// names there are.
#[must_use]
pub fn unknown_web_search(
    text: &str,
    members: &[crate::settings::capability_rows::Member],
) -> String {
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
