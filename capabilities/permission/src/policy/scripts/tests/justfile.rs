//! `just`: the justfile it finds and the recipes a line runs.

use super::{each_clean, each_deletes_home, found, stance_in, workspace, PACKAGE};
use crate::policy::scripts::findings;
use crate::policy::Stance;
use crate::Mode;
use milo_guards::shell::{Rule, Shell};
use milo_guards::Paths;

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

#[test]
fn a_setting_of_an_imported_justfile_holds_for_every_recipe() {
    let remove = "import shutil, os; shutil.rmtree(os.path.expanduser('~'))";
    let workspace = workspace(&[
        (
            "justfile",
            &format!(
                "import 'sub/more.just'\n\n[script]\npy:\n    {remove}\n\n\
                 sweep:\n    rm -rf .\n"
            ),
        ),
        (
            "sub/more.just",
            "set script-interpreter := ['python3']\n\
             set working-directory := '/home/me'\n",
        ),
    ]);
    each_deletes_home(workspace.path(), "the recipe \"sweep\"", &["just sweep"]);
    let found = found(workspace.path(), "just py");
    assert!(
        found.iter().any(|(rule, _)| *rule == Rule::Delete),
        "{found:?}"
    );
}

#[test]
fn a_shell_set_in_an_import_reads_the_recipes() {
    let workspace = workspace(&[
        (
            "justfile",
            "import 'more.just'\n\
             [windows]\nset shell := ['cmd', '/c']\n\n\
             gone:\n    Remove-Item -Recurse -Force $HOME\n",
        ),
        ("more.just", "set shell := ['pwsh', '-c']\n"),
    ]);
    each_deletes_home(workspace.path(), "the recipe \"gone\"", &["just gone"]);
}

#[test]
fn an_import_for_another_system_sets_nothing() {
    let workspace = workspace(&[
        (
            "justfile",
            "[windows]\nimport 'windows.just'\n\ngone:\n    rm -rf ~\n",
        ),
        // A shell lulu does not read would leave every recipe trusted.
        ("windows.just", "set shell := ['nu', '-c']\n"),
    ]);
    each_deletes_home(workspace.path(), "the recipe \"gone\"", &["just gone"]);
}
