//! The naming rules (GUIDELINES.md, "Code standard"), read from a file's
//! items: how many child modules a module has.

use syn::Item;

use super::items::is_cfg_test;

/// A module may have at most this many child modules.
pub(crate) const MAX_CHILD_MODULES: usize = 20;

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
    rows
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
