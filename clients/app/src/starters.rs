//! The empty session's starters (`app.md` §9.16): Pick up, the last session
//! of the workspace as one click, and Or begin with, up to three things to
//! ask drawn from the workspace itself: the files the last session changed
//! (from the io capability's record), the gates (from the justfile), and a
//! symbol (from the code capability's map of the repository).
//!
//! Nothing here is the model's: each starter is a message the person would
//! have typed, and one click sends it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent::capabilities_core::{CodeIntelligence, RepoMapRequest, SessionMemory};
use serde_json::Value;

/// The recipes that stand for "the gates", in the order a project is likely
/// to call them.
const GATE_RECIPES: [&str; 5] = ["verify", "check", "ci", "test", "lint"];

/// How many changed files a starter names before it only counts them.
const NAMED_FILES: usize = 2;

/// The last session of the workspace, as a starter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickUp {
    pub id: String,
    pub title: String,
}

/// One thing to begin with: the words, a part of them set in code, and the
/// message one click sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Starter {
    pub before: String,
    pub code: Option<String>,
    pub after: String,
    pub prompt: String,
}

impl Starter {
    /// The words as plain text.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{}{}{}",
            self.before,
            self.code.as_deref().unwrap_or_default(),
            self.after
        )
    }
}

/// What the empty session offers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Starters {
    pub pick_up: Option<PickUp>,
    pub begin: Vec<Starter>,
}

/// The gates of a justfile: its first recipe named like one
/// ([`GATE_RECIPES`]), asked as "run it and fix what fails".
#[must_use]
pub fn gates(justfile: &str) -> Option<Starter> {
    let recipes: Vec<&str> = justfile.lines().filter_map(recipe_name).collect();
    let recipe = GATE_RECIPES
        .iter()
        .find(|wanted| recipes.contains(wanted))?;
    let command = format!("just {recipe}");
    Some(Starter {
        before: "Run ".to_string(),
        prompt: format!("Run `{command}` and fix what fails."),
        code: Some(command),
        after: " and fix what fails".to_string(),
    })
}

/// The name of the recipe a justfile line declares: `name args:` at the
/// start of a line, never a comment, an assignment or an indented line.
fn recipe_name(line: &str) -> Option<&str> {
    let first = line.chars().next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let ends = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(line.len());
    let (name, rest) = line.split_at(ends);
    let rest = rest.trim_start();
    // `name := value` and `name = value` are variables; a recipe has its
    // parameters, if any, and then a colon.
    if rest.starts_with(":=") || rest.starts_with('=') || !rest.contains(':') {
        return None;
    }
    Some(name)
}

/// A starter that reviews the files the last session changed.
#[must_use]
pub fn changed(paths: &[PathBuf]) -> Option<Starter> {
    if paths.is_empty() {
        return None;
    }
    let shown = |path: &PathBuf| path.to_string_lossy().into_owned();
    let count = paths.len();
    let (before, after) = if count == 1 {
        (
            "Review the file the last session changed".to_string(),
            String::new(),
        )
    } else {
        (
            format!("Review the {count} files the last session changed"),
            String::new(),
        )
    };
    let named: Vec<String> = paths.iter().take(NAMED_FILES).map(shown).collect();
    let more = count.saturating_sub(NAMED_FILES);
    let prompt = if more == 0 {
        format!(
            "Review what the last session changed: {}.",
            named.join(", ")
        )
    } else {
        format!(
            "Review what the last session changed: {} and {more} more.",
            named.join(", ")
        )
    };
    Some(Starter {
        before,
        code: None,
        after,
        prompt,
    })
}

/// A starter that asks what calls a symbol of the repository's map: the first
/// function of the file with the most symbols, which is where the code is.
#[must_use]
pub fn symbol(map: &Value) -> Option<Starter> {
    let files = find_files(map)?;
    let richest = files
        .iter()
        .max_by_key(|file| file["symbols"].as_array().map_or(0, Vec::len))?;
    let symbols = richest["symbols"].as_array()?;
    let named = |symbol: &&Value| symbol["name"].as_str().is_some_and(|name| !name.is_empty());
    let function = |symbol: &&Value| {
        symbol["kind"].as_str().is_some_and(|kind| {
            kind.contains("fn") || kind.contains("func") || kind.contains("method")
        })
    };
    let chosen = symbols
        .iter()
        .filter(named)
        .find(function)
        .or_else(|| symbols.iter().find(named))?;
    let name = chosen["name"].as_str()?.to_string();
    Some(Starter {
        before: "Find what calls ".to_string(),
        prompt: format!("Find what calls `{name}`."),
        code: Some(name),
        after: String::new(),
    })
}

/// The `files` array of a repository map, wherever the tool envelope put it.
fn find_files(value: &Value) -> Option<&Vec<Value>> {
    match value {
        Value::Object(map) => {
            if let Some(Value::Array(files)) = map.get("files") {
                return Some(files);
            }
            map.values().find_map(find_files)
        }
        _ => None,
    }
}

/// The empty session of `workspace`: its last session to pick up, and what
/// to begin with. It lists the workspace's saved sessions itself (so what it
/// reads is what is there when it runs, not what a sidebar had read by then),
/// then reads the justfile, the last session's record and the code
/// capability's map, none of which is needed for the window to draw.
pub async fn gather(
    workspace: PathBuf,
    memory: Arc<dyn SessionMemory>,
    code: Option<Arc<dyn CodeIntelligence>>,
) -> Starters {
    // The same list the sidebar shows: an archived session is not offered.
    let listed = crate::sessions::workspace_sessions(
        |n| agent::sessions::listed(memory.as_ref(), n, false),
        &workspace,
    )
    .await;
    let saved = crate::sessions::rows(listed, chrono::Utc::now(), crate::clock::Zone::Local);
    let last = saved.first().cloned();
    let pick_up = last.as_ref().map(|row| PickUp {
        id: row.id.clone(),
        title: row.title.clone(),
    });
    let mut begin = Vec::new();
    if let Some(last) = &last {
        if let Some(layout) = memory.layout(&last.id) {
            let (root, dir) = (workspace.clone(), layout.changes);
            let paths = tokio::task::spawn_blocking(move || {
                lulu_sdk::capabilities::io::recorded_paths(&root, &dir)
            })
            .await
            .unwrap_or_default();
            begin.extend(changed(&paths));
        }
    }
    if let Some(code) = code {
        let request = RepoMapRequest {
            path: None,
            languages: Vec::new(),
            limit_per_pattern: Some(40),
        };
        if let Ok(map) = code.repo_map(request).await {
            begin.extend(symbol(&map));
        }
    }
    let justfile = read_justfile(&workspace).await;
    begin.extend(justfile.as_deref().and_then(gates));
    begin.truncate(3);
    Starters { pick_up, begin }
}

/// The workspace's justfile, if it has one (any of the names `just` reads).
async fn read_justfile(workspace: &Path) -> Option<String> {
    for name in ["justfile", "Justfile", ".justfile"] {
        if let Ok(text) = tokio::fs::read_to_string(workspace.join(name)).await {
            return Some(text);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gates_are_the_first_recipe_named_like_one() {
        let justfile = "\
# Run `just <target>`.
core := \"-p lulu\"

_default:
    @just --list

# Format.
format:
    cargo fmt

test:
    cargo test

verify: format-check lint test
    echo done

clippy-app flags=\"\":
    cargo clippy
";
        let starter = gates(justfile).expect("a gate");
        assert_eq!(
            starter.code.as_deref(),
            Some("just verify"),
            "verify before test"
        );
        assert_eq!(starter.text(), "Run just verify and fix what fails");
        assert_eq!(starter.prompt, "Run `just verify` and fix what fails.");
        assert_eq!(
            gates("build:\n    make\n"),
            None,
            "no recipe is a gate by its name"
        );
        assert_eq!(gates("test := \"x\"\n"), None, "a variable is not a recipe");
    }

    #[test]
    fn a_recipe_is_a_name_at_the_start_of_a_line_before_a_colon() {
        assert_eq!(recipe_name("verify: a b"), Some("verify"));
        assert_eq!(recipe_name("run-app args=\"\":"), Some("run-app"));
        assert_eq!(recipe_name("    verify:"), None);
        assert_eq!(recipe_name("# verify:"), None);
        assert_eq!(recipe_name("core := \"x\""), None);
        assert_eq!(recipe_name("core := ':'"), None);
    }

    #[test]
    fn the_files_the_last_session_changed_are_counted_and_two_are_named_to_the_model() {
        assert_eq!(changed(&[]), None);
        let one = changed(&[PathBuf::from("src/a.rs")]).unwrap();
        assert_eq!(one.text(), "Review the file the last session changed");
        let three = changed(&[
            PathBuf::from("a.rs"),
            PathBuf::from("b.rs"),
            PathBuf::from("c.rs"),
        ])
        .unwrap();
        assert_eq!(three.text(), "Review the 3 files the last session changed");
        assert_eq!(
            three.prompt,
            "Review what the last session changed: a.rs, b.rs and 1 more."
        );
    }

    #[test]
    fn the_symbol_is_a_function_of_the_file_with_the_most_symbols() {
        let map = serde_json::json!({"ok": true, "data": {"files": [
            {"file": "a.rs", "symbols": [{"kind": "struct", "name": "Small", "line": 1, "language": "rust"}]},
            {"file": "b.rs", "symbols": [
                {"kind": "struct", "name": "Plan", "line": 3, "language": "rust"},
                {"kind": "function", "name": "proactive_threshold", "line": 9, "language": "rust"},
                {"kind": "function", "name": "other", "line": 20, "language": "rust"},
            ]},
        ]}});
        let starter = symbol(&map).unwrap();
        assert_eq!(starter.code.as_deref(), Some("proactive_threshold"));
        assert_eq!(starter.text(), "Find what calls proactive_threshold");
        assert_eq!(symbol(&serde_json::json!({"data": {"files": []}})), None);
        assert_eq!(symbol(&serde_json::json!({"error": "no"})), None);
    }
}
