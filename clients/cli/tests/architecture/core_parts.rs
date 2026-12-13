//! The seven crates below `capabilities-core`: which workspace crates each may name, and that
//! nothing but the core and the seven themselves names one, so callers have one import path.

use super::*;

/// The crates `capabilities-core` is built on and re-exports, each with the
/// workspace crates its `[dependencies]` may name, lowest first.
const CORE_PARTS: &[(&str, &[&str])] = &[
    ("shell-syntax", &["model"]),
    ("tool-types", &["model", "shell-syntax"]),
    ("session-state", &["config"]),
    ("workspace-files", &["model"]),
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

/// Every dependency of `packages` that breaks the parts' rules: a part that
/// names a workspace crate its row does not list, or a crate other than
/// [`CORE`] and the parts that names a part.
fn core_part_violations(packages: &[Package]) -> Vec<String> {
    let is_part = |name: &str| CORE_PARTS.iter().any(|(part, _)| *part == name);
    let mut violations = Vec::new();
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

#[test]
fn an_arrow_off_the_table_and_a_part_named_from_outside_are_caught() {
    let fine = || {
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
        ]
    };
    assert_eq!(core_part_violations(&fine()), Vec::<String>::new());

    let mut upward = fine();
    upward[1].deps.insert("tool-types".to_owned());
    assert_eq!(
        core_part_violations(&upward),
        ["`shell-syntax` depends on `tool-types`: a part of `capabilities-core` names only model"]
    );

    let mut around = fine();
    around[4].deps.insert("tool-types".to_owned());
    assert_eq!(
        core_part_violations(&around),
        [
            "`capability-io` depends on `tool-types`: only `capabilities-core` names a part of \
             it; take it from `capabilities_core`"
        ]
    );
}
