//! The rows counted over a package's files together: `mutable-draw`, `foreign-impl` and the duplicates.

use std::collections::{BTreeMap, BTreeSet};

use super::{FileReport, SourceFile, APP, SHARED_FILE_NAMES, TERMINAL};

/// The `mutable-draw` rows, `(file, functions)`, over the production files of
/// [`APP`]: a function or method that draws takes no view by `&mut`, so that
/// drawing reads what an update wrote. A `type` alias the package declares is
/// read as the type it names.
pub(crate) fn mutable_draws(parsed: &[(&SourceFile, FileReport)]) -> Vec<(String, usize)> {
    let app: Vec<(&SourceFile, &FileReport)> = parsed
        .iter()
        .filter(|(file, report)| file.package == APP && report.production)
        .map(|(file, report)| (*file, report))
        .collect();
    let aliases: BTreeMap<&str, &str> = app
        .iter()
        .flat_map(|(_, report)| &report.aliases)
        .map(|(alias, aliased)| (alias.as_str(), aliased.as_str()))
        .collect();
    let views: BTreeSet<&str> = app
        .iter()
        .flat_map(|(_, report)| &report.renders)
        .map(|name| resolve(&aliases, name))
        .collect();
    app.iter()
        .map(|(file, report)| {
            let count = report
                .mutable_draws
                .iter()
                .filter(|taken| {
                    taken
                        .iter()
                        .any(|name| views.contains(resolve(&aliases, name)))
                })
                .count();
            (file.path.clone(), count)
        })
        .filter(|(_, count)| *count > 0)
        .collect()
}

/// The terminal's `mutable-draw` rows, `(file, functions)`, over the
/// production files of [`TERMINAL`]: a function that draws a frame takes
/// nothing else by `&mut`, so that drawing reads what an update wrote.
pub(crate) fn frame_draws(parsed: &[(&SourceFile, FileReport)]) -> Vec<(String, usize)> {
    parsed
        .iter()
        .filter(|(file, report)| {
            file.package == TERMINAL && report.production && report.frame_draws > 0
        })
        .map(|(file, report)| (file.path.clone(), report.frame_draws))
        .collect()
}

/// The type `name` stands for, through `aliases`; bounded, so that an alias
/// cycle ends.
fn resolve<'a>(aliases: &BTreeMap<&'a str, &'a str>, mut name: &'a str) -> &'a str {
    for _ in 0..=aliases.len() {
        match aliases.get(name) {
            Some(aliased) => name = aliased,
            None => break,
        }
    }
    name
}

/// The package-wide rows over production files, each `(rule, key, files)`:
/// `foreign-impl`, `duplicate-file-name` and `duplicate-type-name`.
pub(crate) fn package_rows(
    parsed: &[(&SourceFile, FileReport)],
) -> Vec<(String, String, Vec<String>)> {
    let mut by_package: BTreeMap<&str, Vec<(&SourceFile, &FileReport)>> = BTreeMap::new();
    for (file, report) in parsed {
        if report.production {
            by_package
                .entry(&file.package)
                .or_default()
                .push((file, report));
        }
    }
    let mut rows = Vec::new();
    for (package, files) in by_package {
        let mut names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut homes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (file, report) in &files {
            let name = file.path.rsplit('/').next().unwrap_or_default();
            if !SHARED_FILE_NAMES.contains(&name) {
                names.entry(name).or_default().insert(&file.path);
            }
            for declared in &report.declared {
                homes.entry(declared).or_default().insert(&file.path);
            }
        }
        let mut held: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut parts: BTreeSet<&str> = BTreeSet::new();
        for (_, report) in &files {
            for (whole, fields) in &report.held {
                held.entry(whole)
                    .or_default()
                    .extend(fields.iter().map(String::as_str));
            }
            parts.extend(report.parts.iter().map(String::as_str));
        }
        // One declaration of a name.
        let once = |name: &str| homes.get(name).is_some_and(|home| home.len() == 1);
        // One declaration of a name, in `path`.
        let alone_in = |name: &str, path: &str| {
            homes
                .get(name)
                .is_some_and(|home| home.len() == 1 && home.contains(path))
        };
        // A file that alone declares a struct with named fields, or an enum,
        // that the target holds in a field, or that one of its parts holds,
        // to any depth, holds one of its parts, and may tie the part to the
        // whole. A target declared twice in the package exempts nothing:
        // which of the two holds the part is not known; nor does a part
        // declared twice lead to the parts it holds.
        let holds_a_part = |target: &str, path: &str| {
            if !once(target) {
                return false;
            }
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            let mut next = vec![target];
            while let Some(whole) = next.pop() {
                for &field in held.get(whole).into_iter().flatten() {
                    if parts.contains(field) && once(field) && seen.insert(field) {
                        if alone_in(field, path) {
                            return true;
                        }
                        next.push(field);
                    }
                }
            }
            false
        };
        let mut foreign: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (file, report) in &files {
            for target in &report.inherent_impls {
                if homes
                    .get(target.as_str())
                    .is_some_and(|home| !home.contains(file.path.as_str()))
                    && !holds_a_part(target, &file.path)
                {
                    foreign.entry(target).or_default().insert(&file.path);
                }
            }
        }
        let mut push = |rule: &str, name: &str, involved: &BTreeSet<&str>| {
            let involved = involved.iter().map(ToString::to_string).collect();
            rows.push((rule.to_string(), format!("{package}::{name}"), involved));
        };
        for (name, involved) in names.iter().filter(|(_, involved)| involved.len() > 1) {
            push("duplicate-file-name", name, involved);
        }
        for (name, involved) in homes.iter().filter(|(_, involved)| involved.len() > 1) {
            push("duplicate-type-name", name, involved);
        }
        for (name, involved) in &foreign {
            push("foreign-impl", name, involved);
        }
    }
    rows
}
