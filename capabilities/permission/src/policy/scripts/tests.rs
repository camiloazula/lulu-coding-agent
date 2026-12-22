//! Real `package.json` files and justfiles in temporary folders: what a
//! project's scripts run.
//!
//! A tempdir is under a temporary folder, which the guard counts as harmless,
//! so a script that does harm reaches out of it: the home directory.

#![cfg(unix)]

use super::findings;
use crate::policy::{judge, stance, Stance};
use crate::Mode;
use capabilities_core::CapabilityContext;
use milo_guards::shell::{Rule, Shell};
use milo_guards::Paths;
use std::path::Path;

/// A workspace holding `files`, each a path and its text.
fn workspace(files: &[(&str, &str)]) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("a workspace");
    for (path, text) in files {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
        std::fs::write(path, text).expect("the file");
    }
    workspace
}

/// The rule and reason of each finding of the scripts `line` runs, from the
/// workspace's root.
fn found(workspace: &Path, line: &str) -> Vec<(Rule, String)> {
    let root = dunce::canonicalize(workspace).expect("the workspace");
    let paths = Paths::new(&root, "/home/me", [&root]);
    findings(line, Shell::Posix, &paths)
        .into_iter()
        .map(|finding| (finding.rule, finding.reason))
        .collect()
}

/// What deleting the home directory from `label` reads as.
fn deletes_home(label: &str) -> Vec<(Rule, String)> {
    vec![(Rule::Delete, format!("{label} deletes your home directory"))]
}

/// Each line's scripts delete the home directory, from the script `label`.
fn each_deletes_home(workspace: &Path, label: &str, lines: &[&str]) {
    for line in lines {
        assert_eq!(found(workspace, line), deletes_home(label), "{line}");
    }
}

/// Each line runs no script lulu finds anything in.
fn each_clean(workspace: &Path, lines: &[&str]) {
    for line in lines {
        assert_eq!(found(workspace, line), [], "{line}");
    }
}

/// The stance the gate takes in `mode` on `line`, run from the workspace.
fn stance_in(mode: Mode, workspace: &Path, line: &str) -> Stance {
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.to_path_buf()]);
    let judged = judge(
        &ctx,
        mode,
        "bash",
        false,
        &serde_json::json!({ "command": line }),
    );
    stance(mode, judged.as_ref())
}

const PACKAGE: &str = r#"{
  "name": "app",
  "scripts": {
    "clean": "rm -rf ~",
    "build": "tsc -p .",
    "wipe": "npm run clean",
    "pass": "rm -rf",
    "loop": "npm run loop"
  }
}"#;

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

const JUSTFILE: &str = r#"
# The recipes of a project.
target := "dist"
home := "~"

alias c := clean

build:
    cargo build --release {{target}}

clean: wipe
    @echo cleaned

wipe:
    -@rm -rf {{home}}

remove dir:
    rm -rf {{dir}}

quoted dir:
    rm -rf '{{dir}}'

tidy:
    rm -rf {{target}}

after: tidy
    @echo tidied

[unix]
system:
    rm -rf ~

[windows]
system:
    rmdir /s /q C:\

shebang:
    #!/usr/bin/env bash
    set -eu
    rm -rf ~

ruby:
    #!/usr/bin/env ruby
    FileUtils.rm_rf(Dir.home)

[script]
whole:
    cd /tmp
    rm -rf ~
"#;

#[test]
fn a_recipe_that_deletes_the_home_directory_is_a_delete_in_every_mode() {
    let workspace = workspace(&[("justfile", JUSTFILE)]);
    let root = workspace.path();
    each_deletes_home(
        root,
        "the recipe \"wipe\"",
        &[
            "just wipe",
            // A dependency runs before the recipe, and an alias is its recipe.
            "just clean",
            "just c",
            "just build wipe",
        ],
    );
    assert_eq!(stance_in(Mode::Auto, root, "just wipe"), Stance::Ask);
    assert!(matches!(
        stance_in(Mode::Bypass, root, "just wipe"),
        Stance::Deny(_)
    ));
    each_clean(root, &["just build", "just tidy"]);
    assert_eq!(stance_in(Mode::Auto, root, "just build"), Stance::Run);
}

#[test]
fn a_recipe_takes_in_its_arguments_and_variables() {
    let workspace = workspace(&[("justfile", JUSTFILE)]);
    let root = workspace.path();
    each_clean(root, &["just remove build", "just quoted build"]);
    each_deletes_home(root, "the recipe \"remove\"", &["just remove '~'"]);
    // An argument nobody gave is only known when it runs, quoted or not.
    for line in ["just remove", "just quoted"] {
        let recipe = line.trim_start_matches("just ");
        assert_eq!(
            found(root, line),
            [(
                Rule::Delete,
                format!("the recipe \"{recipe}\" deletes a path only known when it runs")
            )],
            "{line}"
        );
    }
    // A variable set on the line wins over the justfile's own, in a
    // dependency too, and loses to a recipe's parameter.
    each_deletes_home(
        root,
        "the recipe \"tidy\"",
        &["just target=~ tidy", "just target=~ after"],
    );
    each_clean(root, &["just dir=~ remove build"]);
}

#[test]
fn whole_scripts_and_systems_are_read_as_just_runs_them() {
    let workspace = workspace(&[("justfile", JUSTFILE)]);
    let root = workspace.path();
    // Only the recipe for this system runs.
    each_deletes_home(root, "the recipe \"system\"", &["just system"]);
    // A `#!` recipe and a `[script]` recipe are one script each.
    each_deletes_home(root, "the recipe \"shebang\"", &["just shebang"]);
    each_deletes_home(root, "the recipe \"whole\"", &["just whole"]);
    // Ruby is read as inline code, so the recipe is a delete.
    each_deletes_home(root, "the recipe \"ruby\"", &["just ruby"]);
}

#[test]
fn a_recipe_for_an_interpreter_the_guard_does_not_read_stays_trusted() {
    let workspace = workspace(&[(
        "justfile",
        "lua:\n    #!/usr/bin/env lua\n    os.execute('rm -rf ~')\n",
    )]);
    each_clean(workspace.path(), &["just lua"]);
}

#[test]
fn a_perl_recipe_is_read_as_inline_code() {
    let workspace = workspace(&[(
        "justfile",
        "pl:\n    #!/usr/bin/env perl\n    unlink glob(\"$ENV{HOME}/*\");\n",
    )]);
    let found = found(workspace.path(), "just pl");
    assert!(
        found
            .iter()
            .any(|(rule, reason)| *rule == Rule::Delete && reason.starts_with("the recipe \"pl\"")),
        "{found:?}"
    );
}

#[test]
fn a_versioned_ruby_recipe_is_read_as_inline_code() {
    let workspace = workspace(&[(
        "justfile",
        "rb:\n    #!/usr/bin/env ruby3.3\n    FileUtils.rm_rf(Dir.home)\n",
    )]);
    let found = found(workspace.path(), "just rb");
    assert!(
        found
            .iter()
            .any(|(rule, reason)| *rule == Rule::Delete && reason.starts_with("the recipe \"rb\"")),
        "{found:?}"
    );
}

#[test]
fn a_recipe_for_any_ruby_the_guard_reads_is_read_as_inline_code() {
    for program in [
        "jruby",
        "ruby-3.3",
        "truffleruby-24.0",
        "rubyw",
        "rvm-auto-ruby",
    ] {
        let workspace = workspace(&[(
            "justfile",
            &format!("rb:\n    #!/usr/bin/env {program}\n    FileUtils.rm_rf(Dir.home)\n"),
        )]);
        let found = found(workspace.path(), "just rb");
        assert!(
            found
                .iter()
                .any(|(rule, reason)| *rule == Rule::Delete
                    && reason.starts_with("the recipe \"rb\"")),
            "{program}: {found:?}"
        );
    }
}

#[test]
fn a_python_recipe_is_read_as_inline_code() {
    let workspace = workspace(&[(
        "justfile",
        "py:\n    #!/usr/bin/env python3\n    import shutil, os\n    shutil.rmtree(os.path.expanduser('~'))\n",
    )]);
    let found = found(workspace.path(), "just py");
    assert!(
        found
            .iter()
            .any(|(rule, reason)| *rule == Rule::Delete && reason.starts_with("the recipe \"py\"")),
        "{found:?}"
    );
}

/// A recipe in each language the guard reads as inline code, which writes to
/// the file `{{target}}` names, with `target` only known when it runs.
#[test]
fn an_inline_code_recipe_with_a_value_only_known_when_it_runs_is_unknown() {
    for (program, code) in [
        ("python3", "open('{{target}}', 'w').write('x')"),
        ("ruby", "File.write(\"{{target}}\", \"x\")"),
        ("perl", "open(my $fh, '>', '{{target}}'); print $fh 'x';"),
    ] {
        let workspace = workspace(&[(
            "justfile",
            &format!(
                "target := env_var('HOME') / '.bashrc'\n\nwrite:\n    #!/usr/bin/env {program}\n    {code}\n"
            ),
        )]);
        assert_eq!(
            found(workspace.path(), "just write"),
            [(
                Rule::Unknown,
                "the recipe \"write\" runs code with a value only known when it runs".to_string()
            )],
            "{program}"
        );
    }
}

#[test]
fn an_inline_code_recipe_with_a_known_value_is_read_with_it() {
    let workspace = workspace(&[(
        "justfile",
        "target := '.bashrc'\n\nwrite:\n    #!/usr/bin/env ruby\n    File.write(\"{{target}}\", \"{{{{x}}\")\n",
    )]);
    each_clean(workspace.path(), &["just write"]);
}

#[test]
fn a_ruby_recipe_that_requires_a_library_is_unknown_and_one_that_prints_is_clean() {
    for library in ["json", "fileutils"] {
        let workspace = workspace(&[(
            "justfile",
            &format!("rb:\n    #!/usr/bin/env ruby\n    require \"{library}\"\n    puts 1\n"),
        )]);
        let found = found(workspace.path(), "just rb");
        assert!(
            !found.is_empty()
                && found.iter().all(|(rule, reason)| *rule == Rule::Unknown
                    && reason.starts_with("the recipe \"rb\"")),
            "{library}: {found:?}"
        );
    }
    let workspace = workspace(&[("justfile", "rb:\n    #!/usr/bin/env ruby\n    puts 1\n")]);
    each_clean(workspace.path(), &["just rb"]);
}

#[test]
fn a_nodejs_or_bun_recipe_is_read_as_inline_code() {
    for program in ["nodejs", "bun"] {
        let workspace = workspace(&[(
            "justfile",
            &format!(
                "js:\n    #!/usr/bin/env {program}\n    require('fs').rmSync(require('os').homedir(), {{ recursive: true }})\n"
            ),
        )]);
        let found = found(workspace.path(), "just js");
        assert!(
            !found.is_empty()
                && found
                    .iter()
                    .all(|(_, reason)| reason.starts_with("the recipe \"js\"")),
            "{program}: {found:?}"
        );
    }
}

#[test]
fn the_justfile_is_found_and_chosen_as_just_finds_it() {
    let workspace = workspace(&[
        (
            "Justfile",
            "first:\n    rm -rf ~\n\nsecond:\n    cargo test\n",
        ),
        ("sub/README.md", "a folder below the justfile"),
        (
            "other.just",
            "import 'more.just'\n\n[default]\nmain:\n    cargo test\n",
        ),
        ("more.just", "imported:\n    rm -rf ~\n"),
    ]);
    let root = workspace.path();
    // A bare `just` runs the first recipe, from the nearest justfile up.
    each_deletes_home(
        root,
        "the recipe \"first\"",
        &["just", "cd sub && just", "just --justfile Justfile first"],
    );
    // `[default]` wins over the first, and an import's recipes are read.
    each_clean(root, &["just -f other.just", "just second"]);
    each_deletes_home(
        root,
        "the recipe \"imported\"",
        &["just -f other.just imported"],
    );
    // `--command` runs its own line from the justfile's folder.
    each_deletes_home(root, "the command", &["just --command 'rm -rf ~'"]);
}

#[test]
fn a_line_that_runs_no_recipe_reads_none() {
    let workspace = workspace(&[("justfile", JUSTFILE)]);
    each_clean(
        workspace.path(),
        &[
            "just --dry-run wipe",
            "just -n wipe",
            "just --list",
            "just --show wipe",
            "just --evaluate",
            // A recipe that is not there: just fails, nothing runs.
            "just missing wipe",
        ],
    );
}

#[test]
fn the_rest_of_what_just_reads() {
    let workspace = workspace(&[
        (
            "justfile",
            r#"set shell := ["bash", "-uc"]

all +targets:
    rm -rf {{targets}}

braces:
    echo '{{{{literal}}' && rm -rf ~

long:
    rm -rf \
      ~

[no-cd]
here:
    rm -rf ~

[working-directory('sub')]
there:
    rm -rf ~

node:
    #!/usr/bin/env node
    require('fs').rmSync(require('os').homedir(), { recursive: true })
"#,
        ),
        ("sub/README.md", "a folder"),
        (
            "nu/justfile",
            "set shell := [\"nu\", \"-c\"]\n\nclean:\n    rm -rf ~\n",
        ),
    ]);
    let root = workspace.path();
    each_deletes_home(root, "the recipe \"all\"", &["just all build ~"]);
    each_clean(root, &["just all build dist"]);
    each_deletes_home(root, "the recipe \"braces\"", &["just braces"]);
    each_deletes_home(
        root,
        "the recipe \"long\"",
        &["just long", "just -d sub long"],
    );
    each_deletes_home(root, "the recipe \"here\"", &["just here"]);
    each_deletes_home(root, "the recipe \"there\"", &["just there"]);
    // A recipe only known when it runs, or one a person chooses, may be any.
    for line in [r#"just "$RECIPE""#, "just --choose"] {
        let found = found(root, line);
        assert!(
            found.contains(&(
                Rule::Delete,
                "the recipe \"here\" deletes your home directory".to_string()
            )),
            "{line}: {found:?}"
        );
    }
    let found = found(root, "just node");
    assert!(
        !found.is_empty()
            && found
                .iter()
                .all(|(_, reason)| reason.starts_with("the recipe \"node\"")),
        "{found:?}"
    );
    // A shell lulu does not read is a language of its own: trusted.
    each_clean(
        root,
        &["just -f nu/justfile clean", "just --shell nu clean"],
    );
}

#[test]
fn a_justfile_too_large_to_read_is_unknown() {
    let text = format!(
        "build:\n    cargo build\n# {}\n",
        "x".repeat(5 * 1024 * 1024)
    );
    let workspace = workspace(&[("justfile", &text)]);
    let found = found(workspace.path(), "just build");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        (found[0].0, found[0].1.as_str()),
        (
            Rule::Unknown,
            "runs a recipe from a justfile too large to read"
        )
    );
}

#[test]
fn separators_after_the_tilde_name_a_folder_under_the_home() {
    let home = workspace(&[
        ("repo/package.json", PACKAGE),
        ("repo/justfile", "clean:\n    rm -rf ~\n"),
    ]);
    let workspace = workspace(&[]);
    let root = dunce::canonicalize(workspace.path()).expect("the workspace");
    let paths = Paths::new(&root, home.path(), [&root]);
    let deleting = |line: &str| {
        findings(line, Shell::Posix, &paths)
            .into_iter()
            .any(|finding| finding.rule == Rule::Delete)
    };
    for line in [
        "cd ~//repo && npm run clean",
        "npm --prefix ~///repo run clean",
        "just -f ~//repo/justfile clean",
    ] {
        assert!(deleting(line), "{line}");
    }
}
