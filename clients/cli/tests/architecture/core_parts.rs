//! The seven crates below `capabilities-core`: which workspace crates each may name, which the
//! core itself names, and that nothing but the core and the seven themselves names one, so
//! callers have one import path. It reads the workspace crates under `[dependencies]` only: a
//! dev- or build-dependency, a third-party crate, a file pulled in by `#[path]` or `include!`,
//! and whether a part uses every crate its row says it may name are not seen.

use super::*;

/// The crates `capabilities-core` is built on and re-exports, each with the
/// workspace crates its `[dependencies]` may name, lowest first.
const CORE_PARTS: &[(&str, &[&str])] = &[
    ("shell-syntax", &["model"]),
    ("tool-types", &["model", "shell-syntax"]),
    ("session-state", &["config", "poisoned-lock"]),
    ("workspace-files", &["model", "shell-syntax"]),
    ("shell-jobs", &["session-state"]),
    (
        "context-store",
        &[
            "model",
            "session-state",
            "shell-syntax",
            "tool-types",
            "workspace-files",
        ],
    ),
    (
        "integrations",
        &["config", "model", "tool-macro", "tool-types"],
    ),
];

/// The one crate outside [`CORE_PARTS`] that may name one of them: callers
/// take what the parts hold from `capabilities_core`.
const CORE: &str = "capabilities-core";

/// The workspace crates [`CORE`] names besides its parts.
const CORE_OTHER: &[&str] = &["config", "model"];

/// Every dependency of `packages` that breaks the parts' rules: a part that
/// names a workspace crate its row does not list, a crate other than
/// [`CORE`] and the parts that names a part, [`CORE`] naming a workspace
/// crate that is neither a part nor in [`CORE_OTHER`], or a part that
/// [`CORE`] does not name.
fn core_part_violations(packages: &[Package]) -> Vec<String> {
    let is_part = |name: &str| CORE_PARTS.iter().any(|(part, _)| *part == name);
    let mut violations = Vec::new();
    if let Some(core) = packages.iter().find(|package| package.name == CORE) {
        for dep in &core.deps {
            if !is_part(dep) && !CORE_OTHER.contains(&dep.as_str()) {
                violations.push(format!(
                    "`{CORE}` depends on `{dep}`: it names only its parts and {}",
                    CORE_OTHER.join(", ")
                ));
            }
        }
        for package in packages.iter().filter(|package| is_part(&package.name)) {
            if !core.deps.contains(&package.name) {
                violations.push(format!(
                    "`{CORE}` does not depend on `{}`: it re-exports every part",
                    package.name
                ));
            }
        }
    }
    for package in packages {
        let allowed = CORE_PARTS
            .iter()
            .find(|(part, _)| *part == package.name)
            .map(|(_, allowed)| *allowed);
        for dep in &package.deps {
            match allowed {
                Some(allowed) if !allowed.contains(&dep.as_str()) => violations.push(format!(
                    "`{}` depends on `{dep}`: a part of `{CORE}` names only {}",
                    package.name,
                    allowed.join(", ")
                )),
                None if package.name != CORE && is_part(dep) => violations.push(format!(
                    "`{}` depends on `{dep}`: only `{CORE}` names a part of it; \
                     take it from `capabilities_core`",
                    package.name
                )),
                _ => {}
            }
        }
    }
    violations
}

#[test]
fn the_parts_of_capabilities_core_keep_their_arrows() {
    let workspace = load_workspace();
    for (part, _) in CORE_PARTS {
        assert!(
            workspace
                .packages
                .iter()
                .any(|package| package.name == *part),
            "`{part}` is not a workspace member"
        );
    }
    let violations = core_part_violations(&workspace.packages);
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

/// A workspace that keeps the parts' rules: two parts, the core, a capability
/// and a crate the core may not name.
fn parts_fine() -> Vec<Package> {
    vec![
        package("model", "sdk/model", &[]),
        package("shell-syntax", "sdk/shell-syntax", &["model"]),
        package("tool-types", "sdk/tool-types", &["model", "shell-syntax"]),
        package(
            "capabilities-core",
            "sdk/capabilities-core",
            &["model", "shell-syntax", "tool-types"],
        ),
        package("capability-io", "capabilities/io", &["capabilities-core"]),
        package("providers", "sdk/providers", &["model"]),
    ]
}

#[test]
fn an_arrow_off_the_table_and_a_part_named_from_outside_are_caught() {
    assert_eq!(core_part_violations(&parts_fine()), Vec::<String>::new());

    let mut upward = parts_fine();
    upward[1].deps.insert("tool-types".to_owned());
    assert_eq!(
        core_part_violations(&upward),
        ["`shell-syntax` depends on `tool-types`: a part of `capabilities-core` names only model"]
    );

    let mut around = parts_fine();
    around[4].deps.insert("tool-types".to_owned());
    assert_eq!(
        core_part_violations(&around),
        [
            "`capability-io` depends on `tool-types`: only `capabilities-core` names a part of \
             it; take it from `capabilities_core`"
        ]
    );
}

#[test]
fn the_core_naming_another_crate_or_leaving_a_part_out_is_caught() {
    let mut core_up = parts_fine();
    core_up[3].deps.insert("providers".to_owned());
    assert_eq!(
        core_part_violations(&core_up),
        ["`capabilities-core` depends on `providers`: it names only its parts and config, model"]
    );

    let mut core_short = parts_fine();
    core_short[3].deps.remove("tool-types");
    assert_eq!(
        core_part_violations(&core_short),
        ["`capabilities-core` does not depend on `tool-types`: it re-exports every part"]
    );
}
