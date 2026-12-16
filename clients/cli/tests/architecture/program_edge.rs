//! `anyhow` is for a program's edge: a package outside `clients/` and
//! `examples/` has no `anyhow` among its `[dependencies]`
//! (dev-dependencies are free). A library returns an error a caller can
//! match; a program prints one and ends.

use super::{load_workspace, package, Package};

/// The libraries that still depend on `anyhow`. One that stops leaves the
/// list in the same change: a name here that no longer depends on it fails.
const ANYHOW_KNOWN: [&str; 2] = ["telemetry", "lulu-sdk"];

#[test]
fn only_a_program_depends_on_anyhow() {
    let workspace = load_workspace();
    let violations = anyhow_violations(&workspace.packages, &ANYHOW_KNOWN);
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

/// The libraries outside `known` that depend on `anyhow`, and the names in
/// `known` that no longer do.
fn anyhow_violations(packages: &[Package], known: &[&str]) -> Vec<String> {
    let mut violations = Vec::new();
    for listed in packages {
        let program = listed.folder.is_some_and(super::Folder::is_client);
        let uses = listed.crates.contains("anyhow");
        if uses && !program && !known.contains(&listed.name.as_str()) {
            violations.push(format!(
                "`{}` ({}) depends on `anyhow`: a library returns a typed error, and \
                 `anyhow` stays in `clients/` and `examples/`",
                listed.name, listed.dir
            ));
        }
        if !uses && known.contains(&listed.name.as_str()) {
            violations.push(format!(
                "`{}` no longer depends on `anyhow`: remove it from ANYHOW_KNOWN",
                listed.name
            ));
        }
    }
    violations
}

#[test]
fn a_library_on_anyhow_and_a_stale_name_are_caught() {
    let packages = [
        package("lulu", "clients/cli", &["anyhow"]),
        package("http-host", "examples/http-host", &["anyhow"]),
        package("model", "sdk/model", &["anyhow"]),
        package("capability-io", "capabilities/io", &["thiserror"]),
        package("telemetry", "sdk/telemetry", &["thiserror"]),
    ];
    let found = anyhow_violations(&packages, &["telemetry"]);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("`model` (sdk/model) depends on `anyhow`"));
    assert!(found[1].contains("remove it from ANYHOW_KNOWN"));
}
