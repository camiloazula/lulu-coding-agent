//! A capability's settings: [`CapabilitySetting`], the key, kind, default and
//! label a frontend shows and checks each value by.

use serde_json::Value;

/// The editor shape and validation rule for a capability-owned setting.
///
/// Settings remain serialized as JSON in [`Config`](config::Config), but frontends consume
/// this type instead of guessing a key's meaning from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySettingKind {
    Text,
    PositiveInteger,
    Boolean,
}

/// A typed default value for a [`CapabilitySetting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySettingDefault {
    Text(&'static str),
    PositiveInteger(u64),
    Boolean(bool),
}

impl CapabilitySettingDefault {
    #[must_use]
    pub fn to_json(self) -> Value {
        match self {
            Self::Text(value) => Value::String(value.to_string()),
            Self::PositiveInteger(value) => Value::Number(value.into()),
            Self::Boolean(value) => Value::Bool(value),
        }
    }

    #[must_use]
    pub fn display(self) -> String {
        match self {
            Self::Text(value) => value.to_string(),
            Self::PositiveInteger(value) => value.to_string(),
            Self::Boolean(value) => value.to_string(),
        }
    }
}

/// Frontend-neutral metadata for one capability configuration value.
///
/// The descriptor owns the canonical key, type, default, sensitivity, and
/// label. Capability UIs should enumerate these descriptors rather than
/// duplicating configuration keys or deciding how values are parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilitySetting {
    key: &'static str,
    label: &'static str,
    kind: CapabilitySettingKind,
    default: CapabilitySettingDefault,
    sensitive: bool,
    materialize_empty: bool,
    /// Largest value a [`CapabilitySettingKind::PositiveInteger`] accepts.
    max: Option<u64>,
}

impl CapabilitySetting {
    #[must_use]
    pub const fn text(
        key: &'static str,
        label: &'static str,
        default: &'static str,
        sensitive: bool,
    ) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::Text,
            default: CapabilitySettingDefault::Text(default),
            sensitive,
            materialize_empty: false,
            max: None,
        }
    }

    #[must_use]
    pub const fn positive_integer(key: &'static str, label: &'static str, default: u64) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::PositiveInteger,
            default: CapabilitySettingDefault::PositiveInteger(default),
            sensitive: false,
            materialize_empty: false,
            max: None,
        }
    }

    /// A positive integer whose absence means "use the logical default".
    /// Default materialization preserves that distinction with an empty config
    /// value, matching optional numeric settings in existing config files.
    #[must_use]
    pub const fn optional_positive_integer(
        key: &'static str,
        label: &'static str,
        default: u64,
    ) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::PositiveInteger,
            default: CapabilitySettingDefault::PositiveInteger(default),
            sensitive: false,
            materialize_empty: true,
            max: None,
        }
    }

    #[must_use]
    pub const fn boolean(key: &'static str, label: &'static str, default: bool) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::Boolean,
            default: CapabilitySettingDefault::Boolean(default),
            sensitive: false,
            materialize_empty: false,
            max: None,
        }
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        self.key
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        self.label
    }

    #[must_use]
    pub const fn kind(self) -> CapabilitySettingKind {
        self.kind
    }

    #[must_use]
    pub const fn default(self) -> CapabilitySettingDefault {
        self.default
    }

    #[must_use]
    pub const fn sensitive(self) -> bool {
        self.sensitive
    }

    /// Cap a [`CapabilitySettingKind::PositiveInteger`] setting: input above
    /// `max` is rejected by [`CapabilitySetting::normalize_input`].
    #[must_use]
    pub const fn with_max(mut self, max: u64) -> Self {
        self.max = Some(max);
        self
    }

    /// The largest value the setting accepts, when it has a cap.
    #[must_use]
    pub const fn max(self) -> Option<u64> {
        self.max
    }

    #[must_use]
    pub fn default_config_value(self) -> Value {
        if self.materialize_empty {
            Value::String(String::new())
        } else {
            self.default.to_json()
        }
    }

    /// Normalize a stored JSON value for display/editing. Invalid values are
    /// treated as absent so the declared default remains effective.
    #[must_use]
    pub fn value_text(self, value: &Value) -> Option<String> {
        match self.kind {
            CapabilitySettingKind::Text => value.as_str().map(ToString::to_string),
            CapabilitySettingKind::PositiveInteger => match value {
                Value::Number(number) => number.as_u64().filter(|value| *value > 0),
                Value::String(value) => value.trim().parse::<u64>().ok().filter(|value| *value > 0),
                _ => None,
            }
            .map(|value| value.to_string()),
            CapabilitySettingKind::Boolean => match value {
                Value::Bool(value) => Some(value.to_string()),
                Value::String(value) if value.eq_ignore_ascii_case("true") => {
                    Some("true".to_string())
                }
                Value::String(value) if value.eq_ignore_ascii_case("false") => {
                    Some("false".to_string())
                }
                _ => None,
            },
        }
    }

    /// Normalize text entered by a frontend into the setting's JSON type.
    ///
    /// `Ok(None)` is a deliberate clear: empty input for a non-text setting
    /// means "use the declared default", so a caller removes the stored value.
    /// Input the setting refuses is an `Err` naming why, and a caller keeps
    /// what is stored.
    ///
    /// # Errors
    ///
    /// [`SettingInputError::PositiveInteger`] for text that is not a whole
    /// number from 1 up to the setting's `max`, [`SettingInputError::Boolean`]
    /// for a boolean that is not `true` or `false`.
    pub fn normalize_input(self, input: &str) -> Result<Option<Value>, SettingInputError> {
        let input = input.trim();
        if input.is_empty() && self.kind != CapabilitySettingKind::Text {
            return Ok(None);
        }
        match self.kind {
            CapabilitySettingKind::Text => Ok(Some(Value::String(input.to_string()))),
            CapabilitySettingKind::PositiveInteger => input
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0 && self.max.is_none_or(|max| *value <= max))
                .map(|value| Some(Value::Number(value.into())))
                .ok_or(SettingInputError::PositiveInteger { max: self.max }),
            CapabilitySettingKind::Boolean => {
                if input.eq_ignore_ascii_case("true") {
                    Ok(Some(Value::Bool(true)))
                } else if input.eq_ignore_ascii_case("false") {
                    Ok(Some(Value::Bool(false)))
                } else {
                    Err(SettingInputError::Boolean)
                }
            }
        }
    }
}

/// Why a setting refused the text a frontend entered. Its `Display` is the
/// reason every frontend shows after the setting's label (`must be between 1
/// and 20`), so the words are written once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingInputError {
    /// Not a whole number from 1 (up to `max`, when the setting has a cap).
    PositiveInteger { max: Option<u64> },
    /// Neither `true` nor `false`.
    Boolean,
}

impl std::fmt::Display for SettingInputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PositiveInteger { max: Some(max) } => {
                write!(formatter, "must be between 1 and {max}")
            }
            Self::PositiveInteger { max: None } => {
                formatter.write_str("must be a whole number from 1")
            }
            Self::Boolean => formatter.write_str("must be true or false"),
        }
    }
}

impl std::error::Error for SettingInputError {}
