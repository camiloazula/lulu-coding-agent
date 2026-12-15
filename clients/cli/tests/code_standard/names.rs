//! The naming rules (GUIDELINES.md, "Code standard"), read from a file's
//! items: how many child modules a module has, and whether two of them
//! share a meaning.

use std::collections::BTreeSet;

use syn::Item;

use super::items::is_cfg_test;
use super::module_folder;

/// A module may have at most this many child modules.
pub(crate) const MAX_CHILD_MODULES: usize = 20;

/// Words that mean the same in a module's name: two siblings do not take
/// one each.
const SYNONYMS: &[&[&str]] = &[
    &["end", "ending", "finish", "done"],
    &["log", "record", "journal"],
    &["start", "begin", "open"],
    &["stop", "cancel", "abort"],
    &["check", "verify", "validate"],
    &["build", "make", "create"],
];

/// The rows the naming rules find in one file, each `(rule, key, count)`.
/// `test_file` makes the whole file test code, which the production rules
/// do not read.
pub(crate) fn rows(
    path: &str,
    syntax: &syn::File,
    test_file: bool,
) -> Vec<(String, String, usize)> {
    let in_test = test_file || is_cfg_test(&syntax.attrs);
    let children = if in_test {
        Vec::new()
    } else {
        child_modules(&syntax.items)
    };
    let mut rows = Vec::new();
    if children.len() > MAX_CHILD_MODULES {
        rows.push(("wide-module".to_string(), path.to_string(), children.len()));
    }
    for pair in sibling_pairs(&children) {
        let key = format!("{}::{pair}", module_folder(path));
        rows.push(("sibling-names".to_string(), key, 1));
    }
    rows
}

/// Each pair of `children` one of which is the other with an `s`, or both of
/// one group of [`SYNONYMS`], as `a+b` in alphabetical order.
fn sibling_pairs(children: &[String]) -> Vec<String> {
    let names: BTreeSet<&str> = children.iter().map(String::as_str).collect();
    let names: Vec<&str> = names.into_iter().collect();
    let mut pairs = Vec::new();
    for (at, first) in names.iter().enumerate() {
        for second in &names[at + 1..] {
            if share_a_meaning(first, second) {
                pairs.push(format!("{first}+{second}"));
            }
        }
    }
    pairs
}

/// Whether two module names are one word: a plural of the other, or two
/// words of one group of [`SYNONYMS`].
fn share_a_meaning(first: &str, second: &str) -> bool {
    let plural = |one: &str, other: &str| other.strip_suffix('s') == Some(one);
    plural(first, second)
        || plural(second, first)
        || SYNONYMS
            .iter()
            .any(|group| group.contains(&first) && group.contains(&second))
}

/// The production child modules of a module whose items are `items`, in
/// source order: each `mod name;` and `mod name { .. }` but a
/// `#[cfg(test)]` one.
pub(crate) fn child_modules(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Mod(module) if !is_cfg_test(&module.attrs) => Some(module.ident.to_string()),
            _ => None,
        })
        .collect()
}
