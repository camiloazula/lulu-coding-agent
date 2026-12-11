//! What a `read` of a file that is not there says about the files that are.
//!
//! A model guesses a path from another language's habits (`runtime/mod.rs`
//! where the repo has `runtime.rs` and `runtime/`), is told `not found`, and
//! spends a `find` or a repeat to learn what a look at the folder shows. The
//! read answers it instead, in this order:
//!
//! 1. The module's other spelling: `X/mod.rs` asked and `X.rs` there, or the
//!    reverse. That file is read in its place ([`Near::Twin`]), and the
//!    result says so in one line: a module has one file, so there is no
//!    other the model can have meant. A twin with a hidden part (a name that
//!    starts with `.`) below the workspace root is not read in its place; it
//!    is named, as the old error did (see below).
//! 2. The same path in another folder of the project: the asked path, below
//!    the primary root, is looked for under each of the other roots, and a
//!    file there is named by its absolute path ([`elsewhere`]).
//! 3. Failing that, at most [`MAX_NAMES`] close names in the folder the asked
//!    path would be in ([`rank`]), and then in the same folder of each of the
//!    project's other folders.
//! 4. Failing that, what the folder holds: the asked path's folder, or the
//!    nearest one above it that is there, as many names as fit an error.
//!
//! Only the workspace is looked in and no symlink is followed. The lists of
//! names skip hidden and ignored entries. A path with a `.lulu` part below
//! the workspace root is never helped (that is session data, found through
//! its own markers); a workspace that itself sits under a `.lulu` folder, as
//! an app worktree does, is helped. All traversal goes through `workspace_fs`.
//!
//! A name is a hint, not a grant: a `read` of it is judged by the permission
//! gate like any other. The twin is the one file read without a call of its
//! own, so the gate has judged the asked path and never the twin's. It is
//! read in place only when that cannot matter:
//!
//! - [`is_file`] holds: the twin is a regular file (a link is not followed or
//!   read), inside a workspace root, and not under a `.lulu` folder of it.
//!   A path outside the workspace, which is what the gate's file guard asks
//!   about in `Manual` (`read_outside`), is never read here.
//! - No part of the twin's path below the workspace root is hidden
//!   ([`hidden_below_root`]: a folder or file name that starts with `.`).
//!   What the file guard finds in a `read` is a key or a credential, told by
//!   the place (`.ssh`, `.aws`, `.gnupg`, all hidden folders) or by a key
//!   file's name; the twin's own name is `X.rs` or `mod.rs`, and with no
//!   hidden part in the path the place cannot be one of those folders. A
//!   `read` the guard has no finding for is not judged at all and runs
//!   unasked in every mode (`policy.rs`), so reading the twin here asks
//!   nothing the gate would have asked. A twin with a hidden part is only
//!   named, and its `read` goes through the gate.
//!
//! The twin is one folder from the asked path: for `X/mod.rs` it is `X.rs`, in
//! the folder above `X/`; for `X.rs` it is `X/mod.rs`, in the folder below
//! it. It is one file and is never followed to a twin of its own.

use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{self, ToolSpelling, WalkEntryKind, WalkOptions};

/// Names an error offers when it has no module twin to name.
const MAX_NAMES: usize = 2;
/// Entries of the folder looked at; a bigger one is not read past this.
const MAX_ENTRIES: usize = 5_000;
/// A shorter name is not compared by edits: one edit changes a short name
/// into another word.
const MIN_NAME_CHARS: usize = 5;

/// What a `read` of a path nothing is at gets instead of the plain error.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Near {
    /// The module's other spelling, an absolute path: a regular file inside
    /// the workspace, read in the asked path's place.
    Twin(PathBuf),
    /// The error to give: close names, or what the folder holds.
    Said(String),
}

/// What to give for a `read` of `asked`, an absolute path nothing is at, or
/// `None` when there is nothing true and short to add. `workspace` is the
/// session's roots.
pub(crate) fn near(workspace: &[PathBuf], asked: &Path) -> Option<Near> {
    if in_lulu(workspace, asked) {
        return None;
    }
    let spelling = ToolSpelling::new(workspace.first()?);
    if let Some(twin) = module_twin(asked).filter(|twin| is_file(workspace, twin)) {
        if !hidden_below_root(workspace, &twin) {
            return Some(Near::Twin(twin));
        }
        // Not read unasked (see the module docs): named, for the model to
        // `read` through the gate.
        if let Some(said) = twin_error(workspace, &twin) {
            return Some(Near::Said(said));
        }
    }
    // The same path in another folder of the project, if a file is there.
    let others = elsewhere(workspace, asked);
    if let Some(found) = others
        .iter()
        .find(|place| is_file(workspace, place) && !hidden_below_root(workspace, place))
    {
        if let Some(said) = fit(&[spelling.of(found)], |names| {
            format!(
                "No file at that path, but {names} is in another folder of this project. Read \
                 that."
            )
        }) {
            return Some(Near::Said(said));
        }
    }
    // Each name with the place it was found for: the asked path's own folder,
    // or the same folder of another folder of the project.
    let found = std::iter::once(asked)
        .chain(others.iter().map(PathBuf::as_path))
        .enumerate()
        .flat_map(|(n, place)| {
            close_names(workspace, place)
                .unwrap_or_default()
                .into_iter()
                .map(move |name| (n == 0, place.parent().map(Path::to_path_buf), name))
        })
        .take(MAX_NAMES)
        .collect::<Vec<_>>();
    let names = found
        .iter()
        .map(|(_, _, (place, directory))| {
            let name = spelling.of(place);
            if *directory {
                format!("{name}/")
            } else {
                name
            }
        })
        .collect::<Vec<_>>();
    // Where they are: that folder, when all are in it; else the folder they
    // are in, named, so a path that is another folder's is not taken for the
    // asked one's.
    let mut folders: Vec<String> = Vec::new();
    for (own, parent, _) in &found {
        let Some(parent) = parent.as_ref().filter(|_| !own) else {
            continue;
        };
        let text = spelling.of(parent);
        if !folders.contains(&text) {
            folders.push(text);
        }
    }
    let whence = if folders.is_empty() {
        "that folder".to_string()
    } else {
        format!(
            "the same folder of the project's other folders ({})",
            folders.join(", ")
        )
    };
    let close = (!names.is_empty())
        .then(|| {
            fit(&names, |names| {
                format!("No file at that path. Similar names in {whence}: {names}.")
            })
        })
        .flatten();
    close
        .or_else(|| listing(workspace, asked, &spelling))
        .map(Near::Said)
}

/// Where `asked`, a path below the primary root, would be in each of the
/// project's other folders: the same path below them. Empty for a path that is
/// not below the primary root, and for a project of one folder.
fn elsewhere(workspace: &[PathBuf], asked: &Path) -> Vec<PathBuf> {
    let Some(primary) = workspace.first() else {
        return Vec::new();
    };
    let Some(rest) = below_root(std::slice::from_ref(primary), asked) else {
        return Vec::new();
    };
    workspace
        .iter()
        .skip(1)
        .map(|root| root.join(&rest))
        .collect()
}

/// The error of a `read` whose module twin is `twin` (an absolute path) that
/// is not read in its place: the twin named.
fn twin_error(workspace: &[PathBuf], twin: &Path) -> Option<String> {
    let spelling = ToolSpelling::new(workspace.first()?);
    fit(&[spelling.of(twin)], |names| {
        format!("No file at that path, but {names} is there. Read that.")
    })
}

/// What the asked path's folder holds, or the nearest folder above it that is
/// there: `None` when that folder is not a real directory of the workspace
/// (a link, a file, outside every root) or holds nothing to show. The names
/// are relative to the folder, a directory with a `/` after it, sorted, as
/// many as fit an error, with how many more there are.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn listing(workspace: &[PathBuf], asked: &Path, spelling: &ToolSpelling) -> Option<String> {
    let parent = asked.parent()?;
    let under_a_root = |place: &Path| {
        workspace
            .iter()
            .flat_map(|root| std::iter::once(root.clone()).chain(root.canonicalize().ok()))
            .any(|root| place.starts_with(root))
    };
    // The nearest place above the asked path that is there at all. A link or
    // a file there ends the look: it is not climbed past, and not listed.
    let there = parent
        .ancestors()
        .take_while(|place| under_a_root(place))
        .find(|place| {
            workspace_fs::metadata_nofollow(place, "io").map_or_else(
                |error| error.kind() != std::io::ErrorKind::NotFound,
                |_| true,
            )
        })?;
    let folder = workspace_fs::resolve_existing(workspace, Some(there)).ok()?;
    if !workspace_fs::metadata_nofollow(&folder.path, "io")
        .ok()?
        .is_dir()
        || in_lulu_for_real(workspace, &folder.path)
    {
        return None;
    }
    let options = WalkOptions {
        max_depth: Some(1),
        max_entries: Some(MAX_ENTRIES),
        enter_worktrees: true,
        ..WalkOptions::default()
    };
    let mut names = workspace_fs::walk_nofollow(&folder.path, &options)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| !entry.relative.as_os_str().is_empty())
        .filter_map(|entry| {
            let name = entry.path.file_name()?.to_str()?.to_string();
            Some(if entry.kind == WalkEntryKind::Directory {
                format!("{name}/")
            } else {
                name
            })
        })
        .collect::<Vec<_>>();
    if names.is_empty() {
        return None;
    }
    names.sort_by(|a, b| (a.to_lowercase(), a).cmp(&(b.to_lowercase(), b)));
    let shown = spelling.of(there);
    let lead = if there == parent {
        format!("No file at that path, and no close name. {shown:?} holds:")
    } else {
        format!(
            "No file at that path, and no folder {:?}. The nearest folder there, {shown:?}, \
             holds:",
            spelling.of(parent)
        )
    };
    fit_list(&lead, &names)
}

/// `lead`, then the most of `names` that fit an error, quoted, with how many
/// were left out; `None` when not even one fits. One forward pass: the room
/// the closing words need is known from the total (`.` when all are shown,
/// ` and N more.` otherwise), so the pass stops at the first name past the
/// error size, however many names there are.
fn fit_list(lead: &str, names: &[String]) -> Option<String> {
    let total = names.len();
    let mut quoted_len = 0;
    let mut best = None;
    for (index, name) in names.iter().enumerate() {
        let count = index + 1;
        // `lead`, a space, the names joined by `, `, and the closing words.
        quoted_len += format!("{name:?}").len() + if index == 0 { 0 } else { 2 };
        let more = total - count;
        let closing = if more == 0 {
            1
        } else {
            " and  more.".len() + more.to_string().len()
        };
        if lead.len() + 1 + quoted_len + 1 > capabilities_core::MAX_ERROR_BYTES {
            // Not even the shortest closing fits, and a later name only adds.
            break;
        }
        if lead.len() + 1 + quoted_len + closing <= capabilities_core::MAX_ERROR_BYTES {
            best = Some(count);
        }
    }
    let count = best?;
    let quoted = names[..count]
        .iter()
        .map(|name| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(match total - count {
        0 => format!("{lead} {quoted}."),
        more => format!("{lead} {quoted} and {more} more."),
    })
}

/// What of `place` is below the workspace root it is under (in either
/// spelling of the root), the shortest such rest; `None` when it is under none.
fn below_root(workspace: &[PathBuf], place: &Path) -> Option<PathBuf> {
    let canonical = |root: &PathBuf| root.canonicalize().ok().filter(|real| real != root);
    workspace
        .iter()
        .flat_map(|root| std::iter::once(root.clone()).chain(canonical(root)))
        .filter_map(|root| place.strip_prefix(root).ok().map(Path::to_path_buf))
        .min_by_key(|rest| rest.components().count())
}

/// Whether `asked` has a `.lulu` part below the workspace root it is under (in
/// either spelling of the root). A root that is itself below a `.lulu` folder
/// (an app worktree is `<repo>/.lulu/worktrees/<name>`) does not count.
fn in_lulu(workspace: &[PathBuf], asked: &Path) -> bool {
    below_root(workspace, asked)
        .is_some_and(|rest| rest.components().any(|part| part.as_os_str() == ".lulu"))
}

/// Whether any part of `place` below the workspace root it is under starts
/// with `.`. A place under no root counts as hidden: it is not one to read
/// unasked. Parts of the root itself do not count (a workspace in
/// `~/.cache/project` is a workspace like any other).
fn hidden_below_root(workspace: &[PathBuf], place: &Path) -> bool {
    below_root(workspace, place).is_none_or(|rest| {
        rest.components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
    })
}

/// [`in_lulu`] for the place a path leads to: one that reaches a `.lulu` folder
/// of the workspace through a link in the middle of it is in it too. A place
/// that cannot be resolved is not helped.
fn in_lulu_for_real(workspace: &[PathBuf], place: &Path) -> bool {
    place
        .canonicalize()
        .map_or(true, |real| in_lulu(workspace, &real))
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
    !in_lulu(workspace, place)
        && workspace_fs::resolve_existing(workspace, Some(place))
            .ok()
            .filter(|found| !in_lulu_for_real(workspace, &found.path))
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
        || in_lulu_for_real(workspace, &folder.path)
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// The slow way, which the forward pass must agree with: the most names
    /// whose whole text fits.
    fn fit_list_by_trying_each_count(lead: &str, names: &[String]) -> Option<String> {
        (1..=names.len()).rev().find_map(|count| {
            let quoted = names[..count]
                .iter()
                .map(|name| format!("{name:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            let more = names.len() - count;
            let text = if more == 0 {
                format!("{lead} {quoted}.")
            } else {
                format!("{lead} {quoted} and {more} more.")
            };
            (text.len() <= capabilities_core::MAX_ERROR_BYTES).then_some(text)
        })
    }

    #[test]
    fn a_list_is_cut_where_the_error_ends_and_counts_the_rest() {
        let lead = "\"src\" holds:";
        let few = vec!["a.rs".to_string(), "b/".to_string()];
        assert_eq!(
            fit_list(lead, &few),
            Some("\"src\" holds: \"a.rs\", \"b/\".".to_string())
        );
        let many: Vec<String> = (0..120).map(|n| format!("file_{n:03}.txt")).collect();
        let said = fit_list(lead, &many).expect("the first names fit");
        assert!(said.len() <= capabilities_core::MAX_ERROR_BYTES, "{said}");
        let shown = said.matches("file_").count();
        assert!(
            said.ends_with(&format!(" and {} more.", 120 - shown)),
            "{said}"
        );
        // Not even one name fits.
        assert_eq!(fit_list(lead, &["x".repeat(450)]), None);
        assert_eq!(fit_list(lead, &[]), None);
    }

    #[test]
    fn the_forward_pass_agrees_with_trying_every_count() {
        // Every length of lead and of name around the error size, and totals
        // that change the digits of the count left out, including the case
        // where all of the names fit but one fewer would not.
        for total in [1, 2, 3, 9, 10, 11, 99, 100, 101, 400] {
            for name_len in [1, 3, 7, 20, 60, 395, 450] {
                for lead_len in [0, 12, 70, 300, 390] {
                    let lead = "l".repeat(lead_len);
                    let names: Vec<String> =
                        (0..total).map(|n| format!("{n:0>name_len$}")).collect();
                    assert_eq!(
                        fit_list(&lead, &names),
                        fit_list_by_trying_each_count(&lead, &names),
                        "{total} names of {name_len}, a lead of {lead_len}"
                    );
                }
            }
        }
        // Names of every size from one near the whole error down.
        let lead = "No file at that path, and no close name. \"src\" holds:";
        for edge in 330..=360 {
            let names = vec!["a".repeat(edge), "b".to_string(), "c".to_string()];
            assert_eq!(
                fit_list(lead, &names),
                fit_list_by_trying_each_count(lead, &names),
                "{edge}"
            );
        }
    }

    #[test]
    fn a_hidden_part_below_the_root_is_hidden_and_one_of_the_root_is_not() {
        let roots = [PathBuf::from("/home/me/.cache/work")];
        let hidden = |place: &str| hidden_below_root(&roots, Path::new(place));
        assert!(!hidden("/home/me/.cache/work/src/runtime.rs"));
        assert!(hidden("/home/me/.cache/work/.config/runtime.rs"));
        assert!(hidden("/home/me/.cache/work/src/.hidden/mod.rs"));
        assert!(hidden("/home/me/.cache/work/src/.runtime.rs"));
        // Under no root, it is not one to read unasked.
        assert!(hidden("/elsewhere/src/runtime.rs"));
    }

    /// A read of a path that is only in another folder of the project names
    /// that file by its absolute path; close names are looked for in the other
    /// folders too; a project of one folder says what it did.
    #[test]
    fn the_hints_cover_every_folder_of_the_project() {
        let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (root, file) in [
            (&primary, "src/main.rs"),
            (&source, "src/parser.rs"),
            (&source, "docs/overview_guide.md"),
        ] {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let project = vec![primary.path().to_path_buf(), source.path().to_path_buf()];

        // The same relative path, a file only in the source.
        let asked = primary.path().join("src/parser.rs");
        let Some(Near::Said(said)) = near(&project, &asked) else {
            panic!("a hint");
        };
        let there = source.path().join("src/parser.rs");
        assert!(
            said.contains(&format!("{:?}", there.display().to_string())),
            "{said}"
        );
        assert!(said.contains("another folder of this project"), "{said}");

        // A near miss of a name that is in the source's folder.
        let asked = primary.path().join("docs/overview_guides.md");
        let Some(Near::Said(said)) = near(&project, &asked) else {
            panic!("a hint");
        };
        let near_name = source.path().join("docs/overview_guide.md");
        assert!(said.contains(&near_name.display().to_string()), "{said}");
        // It says which folder the name is in, not "that folder".
        assert!(!said.contains("in that folder"), "{said}");
        assert!(
            said.contains(&source.path().join("docs").display().to_string()),
            "{said}"
        );

        // A project of one folder is as it was: the folder's own listing.
        let alone = vec![primary.path().to_path_buf()];
        let asked = primary.path().join("src/parser.rs");
        let Some(Near::Said(said)) = near(&alone, &asked) else {
            panic!("a hint");
        };
        assert!(!said.contains("another folder"), "{said}");
        assert!(said.contains("main.rs"), "{said}");

        // A near miss in the asked path's own folder keeps its words.
        let asked = primary.path().join("src/mainn.rs");
        let Some(Near::Said(said)) = near(&project, &asked) else {
            panic!("a hint");
        };
        assert!(said.contains("Similar names in that folder"), "{said}");
    }
}
