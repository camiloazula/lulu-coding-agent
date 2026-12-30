//! The interpreter of a `#!` or `[script]` recipe: what `env` runs in front
//! of it, from which folder, and what cannot be told.

use super::{deletes_home, found, stance_in, workspace};
use crate::policy::Stance;
use crate::Mode;
use milo_guards::shell::Rule;

/// What the recipe `r` of `justfile` is found to do.
fn found_in(justfile: &str) -> Vec<(Rule, String)> {
    found(workspace(&[("justfile", justfile)]).path(), "just r")
}

/// A justfile whose recipe `r` is the `#!` line `shebang` and then `body`.
fn shebang(shebang: &str, body: &str) -> String {
    format!("r:\n    {shebang}\n    {body}\n")
}

/// A justfile whose recipe `r` has `header` above it and then `body`.
fn marked(header: &str, body: &str) -> String {
    format!("{header}\nr:\n    {body}\n")
}

/// The shell script of each justfile deletes the home directory.
fn each_shell_deletes(justfiles: &[String]) {
    for justfile in justfiles {
        assert_eq!(
            found_in(justfile),
            deletes_home("the recipe \"r\""),
            "{justfile}"
        );
    }
}

fn each_is_clean(justfiles: &[String]) {
    for justfile in justfiles {
        assert_eq!(found_in(justfile), [], "{justfile}");
    }
}

/// Each justfile's recipe is unknown, for `reason`.
fn each_is_unknown(reason: &str, justfiles: &[String]) {
    let expected = [(Rule::Unknown, format!("the recipe \"r\" {reason}"))];
    for justfile in justfiles {
        assert_eq!(found_in(justfile), expected, "{justfile}");
    }
}

/// The code of each justfile is read, and deletes.
fn each_code_deletes(justfiles: &[String]) {
    for justfile in justfiles {
        let found = found_in(justfile);
        assert!(
            found.iter().any(|(rule, _)| *rule == Rule::Delete),
            "{justfile}: {found:?}"
        );
    }
}

const NO_INTERPRETER: &str = "runs with an interpreter lulu cannot tell";
const PYTHON_DELETES: &str = "import shutil, os; shutil.rmtree(os.path.expanduser('~'))";

#[test]
fn what_env_takes_before_the_program_is_not_the_program() {
    let lines = [
        "-u NAME bash",
        "-uNAME bash",
        "--unset NAME bash",
        "--unset=NAME bash",
        "--uns NAME bash",
        "-iu NAME bash",
        "-ivuNAME bash",
        "-C /tmp bash",
        "--chdir=/tmp bash",
        "-P /usr/bin bash",
        "-a name bash",
        "--argv0 name bash",
        "--argv0=name bash",
        "-i bash",
        "-0 --debug --block-signal=INT bash",
        "--ignore-environment bash",
        "- bash",
        "-- bash",
        "-u NAME -- LANG=C bash",
        "A=1 B= bash",
        "env -u NAME /usr/bin/env bash",
    ];
    let justfiles: Vec<String> = lines
        .iter()
        .map(|words| shebang(&format!("#!/usr/bin/env {words}"), "rm -rf ~"))
        .collect();
    each_shell_deletes(&justfiles);
    each_code_deletes(&[shebang("#!/usr/bin/env -u NAME python3", PYTHON_DELETES)]);
    each_is_clean(&[shebang("#!/usr/bin/env -u PYTHONPATH python3", "print(1)")]);
}

#[test]
fn an_env_string_is_split_into_more_of_its_words() {
    let lines = [
        "-S bash -x",
        "-Sbash",
        "-S bash",
        "-iS bash -eu",
        "--split-string=bash -x",
        "--split-string bash -x",
        "--split bash",
        "-S -u NAME bash",
        "-S \"bash\" -x",
        "-S -u 'A NAME' bash",
        "-S -C '/tmp' A=\"1 2\" bash",
        "-S -S bash",
        "-S bash # a comment",
    ];
    let justfiles: Vec<String> = lines
        .iter()
        .map(|words| shebang(&format!("#!/usr/bin/env {words}"), "rm -rf ~"))
        .collect();
    each_shell_deletes(&justfiles);
    // An attribute's words are each one argument, so the string is one.
    each_shell_deletes(&[
        marked("[script('env', '-S', 'bash -x')]", "rm -rf ~"),
        marked("[script('env', '-S', '-u \"A NAME\" bash')]", "rm -rf ~"),
    ]);
}

#[test]
fn env_moves_the_script_into_the_folder_it_is_given() {
    let justfiles: Vec<String> = [
        "-C /home/me bash",
        "-C/home/me bash",
        "-iC /home/me bash",
        "--chdir /home/me bash",
        "--chd=/home/me bash",
        "-C /tmp -C /home/me bash",
        "-C /home env -C me bash",
        "-S -C /home/me bash",
    ]
    .iter()
    .map(|words| shebang(&format!("#!/usr/bin/env {words}"), "rm -rf ."))
    .collect();
    each_shell_deletes(&justfiles);
    each_shell_deletes(&[marked(
        "[script('/usr/bin/env', '-C', '/home/me', 'bash')]",
        "rm -rf .",
    )]);
    each_code_deletes(&[shebang(
        "#!/usr/bin/env -C /home/me python3",
        "import shutil; shutil.rmtree('.')",
    )]);
    each_is_clean(&[shebang("#!/usr/bin/env -C sub bash", "rm -rf build")]);
    each_is_unknown(
        "runs from a folder only known when it runs",
        &[
            shebang("#!/usr/bin/env -C {{ invocation_directory() }} bash", "ls"),
            marked("[script('env', '--chdir=$DIR', 'bash')]", "ls"),
        ],
    );
}

#[test]
fn a_script_recipe_runs_every_word_of_its_interpreter() {
    each_code_deletes(&[
        marked(
            "[script('/usr/bin/env', 'ruby')]",
            "FileUtils.rm_rf(Dir.home)",
        ),
        marked(
            "set script-interpreter := ['env', '-S', 'python3 -u']\n[script]",
            PYTHON_DELETES,
        ),
        marked(
            "set script-interpreter := ['env', 'python3'] # ']'\n[script]",
            PYTHON_DELETES,
        ),
    ]);
    each_shell_deletes(&[
        marked("[script: 'bash']", "rm -rf ~"),
        marked("[script('env', 'bash',)] # trailing", "rm -rf ~"),
        marked("[script, no-cd]", "rm -rf ~"),
        marked("[script]", "rm -rf ~"),
        marked(
            "set script-interpreter := ['env', 'bash', ]\n[script]",
            "rm -rf ~",
        ),
        // An item is an expression: a variable is its value.
        marked(
            "set script-interpreter := ['env', program]\nprogram := 'bash'\n[script]",
            "rm -rf ~",
        ),
    ]);
    each_is_unknown(
        NO_INTERPRETER,
        &[
            marked(
                "set script-interpreter := [env_var('SHELL'), '-eu']\n[script]",
                "ls",
            ),
            marked("set script-interpreter := ['env', missing]\n[script]", "ls"),
            // A list that goes on to another line is not read.
            marked(
                "set script-interpreter := [\n  'python3',\n]\n[script]",
                "ls",
            ),
        ],
    );
    // A value only known when it runs that is not the program changes nothing.
    each_shell_deletes(&[marked(
        "set script-interpreter := ['bash', env_var('FLAGS')]\n[script]",
        "rm -rf ~",
    )]);
}

#[test]
fn the_values_of_a_shebang_line_are_filled_in_first() {
    each_shell_deletes(&[
        format!(
            "program := 'bash'\n{}",
            shebang("#!/usr/bin/env {{ program }}", "rm -rf ~")
        ),
        "r program='bash':\n    #!/usr/bin/env {{program}}\n    rm -rf ~\n".to_string(),
        shebang("#!{{ justfile_directory() }}/bin/bash", "rm -rf ~"),
        shebang("#!/usr/bin/env -u {{ env_var('X') }} bash", "rm -rf ~"),
    ]);
    each_code_deletes(&[shebang(
        "#!{{ justfile_directory() }}/.venv/bin/python",
        PYTHON_DELETES,
    )]);
    each_is_unknown(
        NO_INTERPRETER,
        &[
            shebang("#!/usr/bin/env {{ shell }}", "ls"),
            shebang("#!{{ env_var('SHELL') }}", "ls"),
            shebang("#!/opt/python{{ env_var('V') }}", "ls"),
            shebang("#!/usr/bin/env -S {{ shell }} -x", "ls"),
            shebang("#!/usr/bin/env -{{ flags }} bash", "ls"),
        ],
    );
}

#[test]
fn an_env_line_lulu_does_not_read_is_unknown() {
    let justfiles: Vec<String> = [
        "-Z bash",
        "--frob bash",
        "--ignore bash",
        "-S bash $FLAGS",
        "-S bash\\_-x",
        "-S 'bash",
    ]
    .iter()
    .map(|words| shebang(&format!("#!/usr/bin/env {words}"), "ls"))
    .collect();
    each_is_unknown(NO_INTERPRETER, &justfiles);
    let workspace = workspace(&[("justfile", &justfiles[0])]);
    assert_eq!(
        stance_in(Mode::Auto, workspace.path(), "just r"),
        Stance::Ask
    );
}

#[test]
fn an_env_line_that_names_no_program_runs_nothing() {
    let justfiles: Vec<String> = ["", " -i", " -u NAME", " A=1", " --version", " -u", " -S"]
        .iter()
        .map(|words| shebang(&format!("#!/usr/bin/env{words}"), "rm -rf ~"))
        .collect();
    each_is_clean(&justfiles);
}

#[test]
fn every_python_and_deno_the_guard_names_is_read_as_inline_code() {
    for program in [
        "pypy",
        "pypy3",
        "pypy3.10",
        "pypy-c",
        "py",
        "pyw",
        "graalpy",
        "graalpy24.0",
        "micropython",
        "micropython1.22",
    ] {
        each_code_deletes(&[shebang(
            &format!("#!/usr/bin/env {program}"),
            PYTHON_DELETES,
        )]);
    }
    let remove = "Deno.removeSync(Deno.env.get('HOME'), { recursive: true })";
    each_code_deletes(&[
        shebang("#!/usr/bin/env deno", remove),
        marked("[script('deno', 'run', '-A')]", remove),
        // A script that starts with a dash is code all the same.
        shebang("#!/usr/bin/env deno", &format!("-1; {remove}")),
    ]);
    // Other names and other languages stay trusted.
    for program in ["pyfoo", "pypyr", "ipython", "tsx", "ts-node", "uv", "lua"] {
        each_is_clean(&[shebang(
            &format!("#!/usr/bin/env {program}"),
            PYTHON_DELETES,
        )]);
    }
}

#[test]
fn a_variable_env_expands_matters_only_where_it_decides_the_program() {
    let path = "#!/usr/bin/env -S PATH=${HOME}/bin:${PATH} bash";
    each_is_clean(&[shebang(path, "ls")]);
    each_shell_deletes(&[
        shebang(path, "rm -rf ~"),
        shebang("#!/usr/bin/env -S bash ${FLAGS}", "rm -rf ~"),
        shebang("#!/usr/bin/env -S -u \"${NAME}\" bash", "rm -rf ~"),
        shebang("#!/usr/bin/env -S -u A${NAME} ${DIR}/bash", "rm -rf ~"),
        // `env` takes `$` as it is inside single quotes.
        shebang("#!/usr/bin/env -S -u '$X ${' -u '$' bash", "rm -rf ~"),
    ]);
    each_code_deletes(&[shebang(
        "#!/usr/bin/env -S node --require ${PWD}/x.js",
        "require('fs').rmSync(require('os').homedir(), { recursive: true })",
    )]);
    let justfiles: Vec<String> = [
        "-S ${SHELL}",
        "-S \"${SHELL}\"",
        "-S /opt/python${V}",
        // Unset, each leaves no word, and `env` reads the next in its place.
        "-S ${FLAGS} bash",
        "-S -u ${NAME} lua bash",
        "-S -u${NAME} lua bash",
        "-S \"\"-u${NAME} lua bash",
        "-S env ${FLAGS} bash",
        "-S -S ${SHELL}",
        "-S -S '${SHELL}'",
        "-S ${NAME}#lua bash",
        // `${NAME}` is the one form `env` expands.
        "-S bash $X",
        "-S bash \"$X\"",
        "-S bash ${1}",
        "-S bash ${A-B}",
        "-S bash ${}",
        "-S bash ${A",
    ]
    .iter()
    .map(|words| shebang(&format!("#!/usr/bin/env {words}"), "ls"))
    .collect();
    each_is_unknown(NO_INTERPRETER, &justfiles);
    each_is_unknown(
        "runs from a folder only known when it runs",
        &[shebang("#!/usr/bin/env -S -C ${HOME}/x bash", "ls")],
    );
}

#[test]
fn only_ascii_blanks_end_a_word() {
    each_shell_deletes(&[
        shebang("#!\t/usr/bin/env\t-S\tbash", "rm -rf ~"),
        // A no-break space is part of the name `env -u` unsets.
        shebang("#!/usr/bin/env -S -u A\u{a0}lua bash", "rm -rf ~"),
        marked("[script('env', '-S', '-u\x0bA\x0cbash')]", "rm -rf ~"),
    ]);
    // And part of the program's name, which is then not `bash`.
    each_is_clean(&[shebang("#!/usr/bin/env bash\u{a0}-x", "rm -rf ~")]);
}

#[test]
fn a_line_of_env_after_env_is_read_only_so_far() {
    let envs = |count: usize| {
        shebang(
            &format!("#!/usr/bin/env{} bash", " env -C .".repeat(count - 1)),
            "rm -rf ~",
        )
    };
    let splits = |count: usize| {
        shebang(
            &format!("#!/usr/bin/env{} bash", " -S".repeat(count)),
            "rm -rf ~",
        )
    };
    each_shell_deletes(&[envs(8), splits(8)]);
    each_is_unknown(NO_INTERPRETER, &[envs(9), envs(20_000), splits(9)]);
}
