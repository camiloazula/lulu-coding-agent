//! Rows a capability contributes to the `/status` report.

/// One `field | value` line in a `/status` section. Frontends render these
/// as table rows (headless Markdown) or native panel rows (the TUI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRow {
    pub field: String,
    pub value: String,
}

impl StatusRow {
    #[must_use]
    pub fn new(field: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            value: value.into(),
        }
    }
}
