//! The golden snapshot of a capability's model-facing tool schemas: each tool's
//! argument schema, exactly as `#[tool]` sends it (`model::slim_schema`), and its
//! result schema, which `#[tool]` does not send. The snapshot records the result
//! so that a change to it shows in review. A capability keeps its snapshot in
//! `tests/golden/<name>.json` and checks it from a test, so a change to
//! model-facing text shows in the PR diff. Regenerate a snapshot with
//! `UPDATE_GOLDEN=1 cargo test -p <crate> golden` and review the diff.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde_json::{json, Value};

/// The schema `#[tool]` sends the model for `T`.
#[must_use]
pub fn model_schema<T: JsonSchema>() -> Value {
    model::slim_schema(
        serde_json::to_value(schemars::schema_for!(T))
            .unwrap_or_else(|_| json!({ "type": "object" })),
    )
}

/// `value` with every object's keys in sorted order, pretty-printed with a
/// trailing newline. `serde_json` keeps insertion order only when a dependency
/// turns on `preserve_order`, which a workspace-wide build may do, so the
/// snapshot sorts them itself.
#[must_use]
pub fn render(value: Value) -> String {
    let mut text = serde_json::to_string_pretty(&sorted(value)).unwrap_or_default();
    text.push('\n');
    text
}

fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map
                .into_iter()
                .map(|(key, item)| (key, sorted(item)))
                .collect();
            sorted.into_iter().collect()
        }
        Value::Array(items) => items.into_iter().map(sorted).collect(),
        other => other,
    }
}

/// Why a snapshot does not match: [`check`]'s error.
#[derive(thiserror::Error)]
pub enum GoldenError {
    /// `UPDATE_GOLDEN=1` asked for the file, and it could not be written.
    #[error("cannot write {}: {error}", .path.display())]
    Unwritable {
        path: PathBuf,
        error: std::io::Error,
    },
    /// The snapshot differs from what the code generates.
    #[error(
        "{} is out of date: regenerate it with `UPDATE_GOLDEN=1 cargo test` for this crate and review the diff",
        .path.display()
    )]
    OutOfDate { path: PathBuf },
}

/// A failing test's `unwrap` prints this: the words, with what to do, as a
/// quoted string.
impl fmt::Debug for GoldenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string(), formatter)
    }
}

/// Compare `generated` with the snapshot at `path`. With `UPDATE_GOLDEN=1` the
/// file is rewritten instead. The error is the message a failing test shows.
///
/// # Errors
/// When the snapshot is out of date, or cannot be rewritten.
pub fn check(path: &Path, generated: &str) -> Result<(), GoldenError> {
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|value| value == "1") {
        return fs::write(path, generated).map_err(|error| GoldenError::Unwritable {
            path: path.to_path_buf(),
            error,
        });
    }
    let golden = fs::read_to_string(path).unwrap_or_default();
    if golden == generated {
        Ok(())
    } else {
        Err(GoldenError::OutOfDate {
            path: path.to_path_buf(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::render;

    #[test]
    fn render_sorts_keys_at_every_depth() {
        let text = render(json!({ "b": { "y": 1, "x": [ { "d": 1, "c": 2 } ] }, "a": 0 }));
        let expected = "{\n  \"a\": 0,\n  \"b\": {\n    \"x\": [\n      {\n        \"c\": 2,\n        \"d\": 1\n      }\n    ],\n    \"y\": 1\n  }\n}\n";
        assert_eq!(text, expected);
    }
}
