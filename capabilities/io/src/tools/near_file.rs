//! What a `read` of a file that is not there says about the files that are.
//!
//! A model guesses a path from another language's habits (`runtime/mod.rs`
//! where the repo has `runtime.rs` and `runtime/`), is told `not found`, and
//! spends a `find` or a repeat to learn what a look at the folder shows. The
//! error says it instead, in this order:
//!
//! 1. The module's other spelling: `X/mod.rs` asked and `X.rs` there, or the
//!    reverse. One file, and the sentence says to read it.
//! 2. Failing that, at most [`MAX_NAMES`] close names in the folder the asked
//!    path would be in ([`rank`]).
//!
//! Only the workspace is looked in and no symlink is followed. The twin is
//! named whenever it is a regular file inside the workspace; the list of close
//! names skips hidden and ignored entries. A path with a `.lulu` part below
//! the workspace root is never helped (that is session data, found through
//! its own markers); a workspace that itself sits under a `.lulu` folder, as
//! an app worktree does, is helped. All traversal goes through `workspace_fs`. A name is a hint, not a grant: a read of it is judged by
//! the permission gate like any other.

use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{self, ToolSpelling, WalkEntryKind, WalkOptions};

/// Names an error offers when it has no module twin to name.
const MAX_NAMES: usize = 2;
/// Entries of the folder looked at; a bigger one is not read past this.
const MAX_ENTRIES: usize = 5_000;
/// A shorter name is not compared by edits: one edit changes a short name
/// into another word.
const MIN_NAME_CHARS: usize = 5;

/// The error text of a `read` of `asked`, an absolute path nothing is at, or
/// `None` when there is nothing true and short to add. `workspace` is the
/// session's roots.
pub(crate) fn not_found_error(workspace: &[PathBuf], asked: &Path) -> Option<String> {
    if in_lulu(workspace, asked) {
        return None;
    }
    let spelling = ToolSpelling::new(workspace.first()?);
    if let Some(twin) = module_twin(asked).filter(|twin| is_file(workspace, twin)) {
        return fit(&[spelling.of(&twin)], |names| {
            format!("No file at that path, but {names} is there. Read that.")
        });
    }
    let names = close_names(workspace, asked)?
        .into_iter()
        .map(|(place, directory)| {
            let name = spelling.of(&place);
            if directory {
                format!("{name}/")
            } else {
                name
            }
        })
        .collect::<Vec<_>>();
    fit(&names, |names| {
        format!("No file at that path. Similar names in that folder: {names}.")
    })
}

/// Whether `asked` has a `.lulu` part below the workspace root it is under (in
/// either spelling of the root). A root that is itself below a `.lulu` folder
/// (an app worktree is `<repo>/.lulu/worktrees/<name>`) does not count.
fn in_lulu(workspace: &[PathBuf], asked: &Path) -> bool {
    let canonical = |root: &PathBuf| root.canonicalize().ok().filter(|real| real != root);
    workspace
        .iter()
        .flat_map(|root| std::iter::once(root.clone()).chain(canonical(root)))
        .filter_map(|root| asked.strip_prefix(root).ok().map(Path::to_path_buf))
        .min_by_key(|rest| rest.components().count())
        .is_some_and(|rest| rest.components().any(|part| part.as_os_str() == ".lulu"))
}

/// `say` of the most names that fit an error (they are in order of worth), or
/// `None` when not even the first does: a hint is never written cut.
fn fit(names: &[String], say: impl Fn(&str) -> String) -> Option<String> {
    (1..=names.len()).rev().find_map(|count| {
        let quoted = names[..count]
            .iter()
            // Debug quoting: an ordinary name reads as it is, and a quote or
            // a backslash in one is escaped, so the list always parses.
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let text = say(&quoted);
        (text.len() <= capabilities_core::MAX_ERROR_BYTES).then_some(text)
    })
}

/// The other spelling of a Rust module: `a/b/mod.rs` is `a/b.rs`, and
/// `a/b.rs` is `a/b/mod.rs`.
fn module_twin(asked: &Path) -> Option<PathBuf> {
    let name = asked.file_name()?.to_str()?;
    let folder = asked.parent()?;
    if name == "mod.rs" {
        let module = folder.file_name()?;
        let mut twin = folder.parent()?.join(module);
        twin.set_extension("rs");
        return Some(twin);
    }
    let stem = name.strip_suffix(".rs").filter(|stem| !stem.is_empty())?;
    Some(folder.join(stem).join("mod.rs"))
}

/// Whether `place` is a regular file inside the workspace (never a link).
fn is_file(workspace: &[PathBuf], place: &Path) -> bool {
    workspace_fs::resolve_existing(workspace, Some(place))
        .ok()
        .and_then(|found| workspace_fs::metadata_nofollow(&found.path, "io").ok())
        .is_some_and(|metadata| metadata.is_file())
}

/// The closest names to the asked one in its folder, best first, each with
/// whether it is a directory. `None` when the folder is not a real directory
/// in the workspace or nothing in it is close.
fn close_names(workspace: &[PathBuf], asked: &Path) -> Option<Vec<(PathBuf, bool)>> {
    let wanted = asked.file_name()?.to_str()?.to_lowercase();
    let folder = workspace_fs::resolve_existing(workspace, Some(asked.parent()?)).ok()?;
    if !workspace_fs::metadata_nofollow(&folder.path, "io")
        .ok()?
        .is_dir()
    {
        return None;
    }
    let options = WalkOptions {
        max_depth: Some(1),
        max_entries: Some(MAX_ENTRIES),
        enter_worktrees: true,
        ..WalkOptions::default()
    };
    let mut ranked = workspace_fs::walk_nofollow(&folder.path, &options)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| !entry.relative.as_os_str().is_empty())
        .filter_map(|entry| {
            let exact = entry.path.file_name()?.to_str()?.to_string();
            let name = exact.to_lowercase();
            let how = rank(&wanted, &name)?;
            Some((how, name, exact, entry))
        })
        .collect::<Vec<_>>();
    order(&mut ranked);
    let found = ranked
        .into_iter()
        .take(MAX_NAMES)
        .map(|(_, _, _, entry)| (entry.path, entry.kind == WalkEntryKind::Directory))
        .collect::<Vec<_>>();
    (!found.is_empty()).then_some(found)
}

/// Candidates (rank, lower-case name, name as written, what it names) by rank,
/// then by name; the name as written settles `Foo.rs` and `foo.rs`.
fn order<T>(ranked: &mut [((u8, usize), String, String, T)]) {
    ranked.sort_by(|a, b| (a.0, &a.1, &a.2).cmp(&(b.0, &b.1, &b.2)));
}

/// How close `name` is to `wanted` (both lower case), smaller is closer, or
/// `None` when it is not close: `(0, 0)` the same name; `(1, 0)` the same stem
/// with another extension; `(2, n)` `n` edits apart, up to a quarter of the
/// name (at least 1, at most 3), for a name of [`MIN_NAME_CHARS`] or more.
fn rank(wanted: &str, name: &str) -> Option<(u8, usize)> {
    if wanted == name {
        return Some((0, 0));
    }
    let stem = |text: &str| {
        Path::new(text)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string()
    };
    let wanted_stem = stem(wanted);
    if !wanted_stem.is_empty() && wanted_stem == stem(name) {
        return Some((1, 0));
    }
    let length = wanted.chars().count();
    if length < MIN_NAME_CHARS {
        return None;
    }
    let limit = (length / 4).clamp(1, 3);
    // Names whose lengths are further apart than the limit cannot be as close.
    if name.chars().count().abs_diff(length) > limit {
        return None;
    }
    let apart = edit_distance(wanted, name);
    (apart <= limit).then_some((2, apart))
}

/// The Levenshtein distance of two names, over characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != *y))
                .min(above + 1)
                .min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distance_counts_single_character_changes() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("abc", ""), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("turn.rs", "turns.rs"), 1);
        assert_eq!(edit_distance("flaw", "lawn"), 2);
    }

    #[test]
    fn a_name_ranks_by_case_then_extension_then_edits() {
        assert_eq!(rank("readme.md", "readme.md"), Some((0, 0)));
        assert_eq!(rank("runtime.rs", "runtime.md"), Some((1, 0)));
        assert_eq!(rank("runtime.rs", "runtime"), Some((1, 0)));
        assert_eq!(rank("turn_loop.rs", "turn_loops.rs"), Some((2, 1)));
        // A quarter of 14 characters is 3 edits; a fourth is too many.
        assert_eq!(rank("tool_result.rs", "tool_resolve.rs"), Some((2, 3)));
        assert_eq!(rank("tool_result.rs", "tool_rexxxx.rs"), None);
    }

    #[test]
    fn a_short_name_is_compared_by_stem_and_never_by_edits() {
        // Four characters: one edit would turn a name into another word.
        assert_eq!(rank("a.rs", "b.rs"), None);
        assert_eq!(rank("main", "mail"), None);
        assert_eq!(rank("mod.rs", "mod.md"), Some((1, 0)));
        // Five characters allow one edit.
        assert_eq!(rank("lib.rs", "libs.rs"), Some((2, 1)));
        assert_eq!(rank("lib.rs", "lab.rs"), Some((2, 1)));
        assert_eq!(rank("lib.rs", "xyz.rs"), None);
    }

    #[test]
    fn a_module_has_its_other_spelling() {
        assert_eq!(
            module_twin(Path::new("/w/src/runtime/mod.rs")),
            Some(PathBuf::from("/w/src/runtime.rs"))
        );
        assert_eq!(
            module_twin(Path::new("/w/src/runtime.rs")),
            Some(PathBuf::from("/w/src/runtime/mod.rs"))
        );
        assert_eq!(module_twin(Path::new("/w/src/runtime.py")), None);
        assert_eq!(module_twin(Path::new("/w/.rs")), None);
    }

    #[test]
    fn a_name_with_a_quote_is_escaped_and_an_ordinary_one_is_not() {
        let say = |names: &str| format!("Similar: {names}.");
        let names = vec![
            "src/plain_name.rs".to_string(),
            "src/a\"b\\c.rs".to_string(),
        ];
        assert_eq!(
            fit(&names, say),
            Some("Similar: \"src/plain_name.rs\", \"src/a\\\"b\\\\c.rs\".".to_string())
        );
    }

    #[test]
    fn candidates_of_one_name_in_two_cases_have_a_stable_order() {
        let mut ranked = vec![
            ((1, 0), "foo.rs".to_string(), "foo.rs".to_string(), 'b'),
            ((2, 1), "aoo.rs".to_string(), "aoo.rs".to_string(), 'z'),
            ((1, 0), "foo.rs".to_string(), "Foo.rs".to_string(), 'a'),
        ];
        order(&mut ranked);
        assert_eq!(ranked.iter().map(|row| row.3).collect::<String>(), "abz");
        ranked.reverse();
        order(&mut ranked);
        assert_eq!(ranked.iter().map(|row| row.3).collect::<String>(), "abz");
    }

    #[test]
    fn the_lulu_folder_counts_below_a_root_and_not_above_it() {
        let root = PathBuf::from("/repo/.lulu/worktrees/x");
        let roots = [root];
        // The workspace sits under `.lulu`: its own files are helped.
        assert!(!in_lulu(
            &roots,
            Path::new("/repo/.lulu/worktrees/x/src/a.rs")
        ));
        // A `.lulu` folder of the workspace is not.
        assert!(in_lulu(
            &roots,
            Path::new("/repo/.lulu/worktrees/x/.lulu/sessions/s1/a.txt")
        ));
        // Outside every root is no `.lulu` of the workspace's (the look fails later).
        assert!(!in_lulu(&roots, Path::new("/elsewhere/.lulu/a.txt")));
    }

    #[test]
    fn names_are_dropped_from_the_end_until_the_error_fits() {
        let say = |names: &str| format!("Similar: {names}.");
        let long = "x".repeat(300);
        let names = vec!["a.rs".to_string(), long.clone()];
        assert_eq!(
            fit(&names, say),
            Some(format!("Similar: \"a.rs\", \"{long}\"."))
        );
        let names = vec!["a.rs".to_string(), "x".repeat(450)];
        assert_eq!(fit(&names, say), Some("Similar: \"a.rs\".".to_string()));
        let names = vec!["x".repeat(450)];
        assert_eq!(fit(&names, say), None);
    }
}
