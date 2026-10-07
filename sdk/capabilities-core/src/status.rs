//! Rows a capability contributes to the `/status` report.

/// One `field | value` line in a `/status` section. Frontends render these
/// as table rows (headless Markdown) or native panel rows (the TUI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRow {
    pub field: String,
    pub value: String,
}

impl StatusRow {
    /// A row. Both words pass through [`crate::mark_hostile`]: a row holds
    /// paths, branch names and settings read from disk (the `cwd`, the `home`),
    /// and every frontend prints it, so the one place that builds a row is the
    /// one place that takes out what a terminal would obey. Each such character
    /// shows as U+FFFD, not as nothing: a path with one removed could read as
    /// another real directory.
    #[must_use]
    pub fn new(field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        Self {
            field: crate::mark_hostile(&field).into_owned(),
            value: crate::mark_hostile(&value).into_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StatusRow;

    #[test]
    fn a_row_carries_no_terminal_control() {
        let row = StatusRow::new("c\x1bwd", "/tmp/a\x1b]0;x\x07b\u{202e}c");
        assert_eq!(row.field, "c\u{fffd}wd");
        assert_eq!(row.value, "/tmp/a\u{fffd}]0;x\u{fffd}b\u{fffd}c");
        assert_eq!(
            StatusRow::new("note", "line\nand\ttab").value,
            "line\nand\ttab"
        );
    }
}
