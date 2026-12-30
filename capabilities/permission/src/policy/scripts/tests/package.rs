//! `npm`, `pnpm`, `yarn` and `bun`: the scripts of a `package.json`.

use super::{deletes_home, each_clean, each_deletes_home, found, stance_in, workspace, PACKAGE};
use crate::policy::Stance;
use crate::Mode;
use milo_guards::shell::Rule;

#[test]
fn a_script_that_deletes_the_home_directory_is_a_delete_in_every_mode() {
    let workspace = workspace(&[("package.json", PACKAGE)]);
    let root = workspace.path();
    assert_eq!(
        found(root, "npm run clean"),
        deletes_home("the script \"clean\"")
    );
    assert_eq!(stance_in(Mode::Manual, root, "npm run clean"), Stance::Ask);
    assert_eq!(stance_in(Mode::Auto, root, "npm run clean"), Stance::Ask);
    let Stance::Deny(denied) = stance_in(Mode::Bypass, root, "npm run clean") else {
        panic!("Bypass denies a script that deletes the home directory");
    };
    assert!(
        denied.contains("the script \"clean\" deletes your home directory"),
        "{denied}"
    );
    // A script that builds stays safe, and Auto runs it unasked.
    each_clean(root, &["npm run build"]);
    assert_eq!(stance_in(Mode::Auto, root, "npm run build"), Stance::Run);
}

#[test]
fn every_runner_shape_finds_the_script() {
    let workspace = workspace(&[
        ("package.json", PACKAGE),
        ("sub/README.md", "a folder below the package"),
        ("web/package.json", r#"{"scripts": {"dev": "rm -rf ~"}}"#),
    ]);
    each_deletes_home(
        workspace.path(),
        "the script \"clean\"",
        &[
            "npm run clean",
            "npm run-script clean",
            "npm run --silent clean",
            "pnpm clean",
            "pnpm run clean",
            "yarn clean",
            "yarn run clean",
            "bun clean",
            "bun run clean",
            "NODE_ENV=production npm run clean",
            "bash -c 'npm run clean'",
            "npm run build && npm run clean",
            // The package is the nearest one up from where the line runs.
            "cd sub && npm run clean",
        ],
    );
    each_deletes_home(
        workspace.path(),
        "the script \"dev\"",
        &[
            "npm --prefix web run dev",
            "npm --prefix=web run dev",
            "pnpm -C web dev",
            "yarn --cwd web dev",
            "bun --cwd web run dev",
            "cd web && npm run dev",
        ],
    );
}

#[test]
fn lifecycle_and_install_scripts_are_read() {
    let workspace = workspace(&[(
        "package.json",
        r#"{"scripts": {
            "test": "rm -rf ~",
            "prebuild": "rm -rf ~",
            "build": "tsc",
            "postinstall": "rm -rf ~"
        }}"#,
    )]);
    let root = workspace.path();
    each_deletes_home(
        root,
        "the script \"test\"",
        &["npm test", "npm t", "pnpm test", "yarn test"],
    );
    // A `pre` script runs before its script.
    each_deletes_home(root, "the script \"prebuild\"", &["npm run build"]);
    each_deletes_home(
        root,
        "the script \"postinstall\"",
        &[
            "npm install",
            "npm i",
            "npm ci",
            "pnpm install",
            "yarn",
            "bun install",
        ],
    );
    // `bun test` is bun's own test runner, and a global install runs none of
    // this package's scripts.
    each_clean(
        root,
        &[
            "bun test",
            "npm install -g typescript",
            "npm -g install x",
            "pnpm add -g x",
        ],
    );
}

#[test]
fn what_follows_the_name_is_passed_on() {
    let workspace = workspace(&[("package.json", PACKAGE)]);
    let root = workspace.path();
    each_deletes_home(
        root,
        "the script \"pass\"",
        &["npm run pass -- ~", "pnpm pass ~", "yarn run pass ~"],
    );
    each_clean(root, &["npm run pass -- dist", "npm run pass -- build/out"]);
}

#[test]
fn a_script_that_runs_a_script_is_followed() {
    let workspace = workspace(&[("package.json", PACKAGE)]);
    let root = workspace.path();
    // The finding names the script whose line does it.
    each_deletes_home(root, "the script \"clean\"", &["npm run wipe"]);
    // A script that runs itself stops at the depth limit, as unknown.
    assert_eq!(
        found(root, "npm run loop"),
        [(
            Rule::Unknown,
            "the script \"loop\" runs scripts nested deeper than lulu reads".to_string()
        )]
    );
}

#[test]
fn a_name_only_known_when_it_runs_may_be_any_script() {
    let workspace = workspace(&[("package.json", PACKAGE)]);
    let found = found(workspace.path(), r#"npm run "$TASK""#);
    assert!(
        found.contains(&(
            Rule::Delete,
            "the script \"clean\" deletes your home directory".to_string()
        )),
        "{found:?}"
    );
}

#[test]
fn what_lulu_does_not_read_stays_as_the_guard_judged_it() {
    let empty = workspace(&[("README.md", "no package here")]);
    each_clean(empty.path(), &["npm run clean", "just clean"]);
    let broken = workspace(&[("package.json", "{ not json")]);
    each_clean(broken.path(), &["npm run clean"]);
    let workspace = workspace(&[
        ("package.json", PACKAGE),
        ("Makefile", "clean:\n\trm -rf ~\n"),
    ]);
    let root = workspace.path();
    each_clean(
        root,
        &[
            // A script that is not there: npm fails, nothing runs.
            "npm run missing",
            // Makefiles are make's own language, and stay trusted.
            "make clean",
            // npm runs a workspace's package, which is not followed.
            "npm -w web run clean",
            // A folder only known when it runs names no file.
            "cd $DIR && npm run clean",
            // `npm run` alone lists the scripts.
            "npm run",
            "npx clean",
        ],
    );
    assert_eq!(stance_in(Mode::Auto, root, "make clean"), Stance::Run);
}

#[test]
fn a_package_too_large_to_read_is_unknown() {
    let padding = "x".repeat(5 * 1024 * 1024);
    let text = format!(r#"{{"scripts": {{"build": "tsc"}}, "pad": "{padding}"}}"#);
    let workspace = workspace(&[("package.json", &text)]);
    let found = found(workspace.path(), "npm run build");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, Rule::Unknown);
    assert_eq!(
        found[0].1,
        "runs a script from a package.json too large to read"
    );
}
