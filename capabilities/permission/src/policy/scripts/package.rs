//! `npm`, `pnpm`, `yarn` and `bun`: the scripts of the nearest `package.json`.
//!
//! `npm run clean` (and `run-script`), `npm test`, `start`, `stop` and
//! `restart` run that script, with its `pre` and `post` scripts around it.
//! `pnpm`, `yarn` and `bun` also run a script named as their subcommand
//! (`pnpm clean`), so any subcommand that names a script is judged as one; a
//! built-in that shares a script's name only makes the line ask. An install
//! (`npm install`, `npm ci`, `pnpm i`, a bare `yarn`) runs the package's own
//! install scripts. What follows the script's name is passed on to it
//! (`npm run clean -- ~`). A workspace filter (`--workspace`, `--filter`,
//! `--recursive`) runs another package's scripts and is not followed; nor is a
//! global install, which runs none of this package's.

use std::path::{Path, PathBuf};

use milo_guards::shell::{ArgExplanation, Shell, UnitExplanation};
use milo_guards::Paths;
use serde_json::Value;

use super::{
    find_up, known, passed_on, place, program_key, read, unplaced, Place, RunnerTarget, ScriptLine,
    Text,
};

/// The scripts an install runs, in the order it runs them.
const INSTALL: [&str; 7] = [
    "preinstall",
    "install",
    "postinstall",
    "prepublish",
    "preprepare",
    "prepare",
    "postprepare",
];

/// What the line asks the runner to run.
enum Wanted {
    /// A script by name: `None` when the name is only known when it runs, so
    /// any script may be the one.
    Script(Option<String>),
    /// The install scripts, then `test`'s for `install-test`.
    Install { test: bool },
}

/// A runner's line, read.
struct Invocation<'a> {
    /// The folder the runner starts its search for `package.json` from.
    folder: Place,
    wanted: Wanted,
    /// What follows the script's name, passed on to it.
    extras: &'a [ArgExplanation],
    /// The shell that runs the scripts.
    shell: Option<Shell>,
}

/// What `unit` runs from `package.json`: `None` when it is no package runner.
pub(super) fn runs(
    unit: &UnitExplanation,
    folder: &Place,
    paths: &Paths,
) -> Option<Vec<RunnerTarget>> {
    let key = unit.key.as_deref().map(program_key);
    let invocation = if let Some(tool @ ("npm" | "pnpm" | "yarn" | "bun")) = key.as_deref() {
        read_line(tool, &unit.args, folder, paths)?
    } else {
        // The guard takes `pnpm`, `yarn` and `bun` off as wrappers when
        // what follows may be a program (`pnpm clean`): the program it
        // names is then the script's name.
        let wrapper = program_key(unit.wrappers.last()?);
        if !matches!(wrapper.as_str(), "pnpm" | "yarn" | "bun") {
            return None;
        }
        let name = (!unit.program.contains(['$', '`', '%'])).then(|| unit.program.clone());
        Invocation {
            folder: folder.clone(),
            wanted: Wanted::Script(name),
            extras: &unit.args,
            shell: Some(script_shell()),
        }
    };
    Some(scripts(&invocation))
}

/// The shell a package runner runs its scripts with: `sh`, or `cmd` on
/// Windows.
fn script_shell() -> Shell {
    if cfg!(windows) {
        Shell::Cmd
    } else {
        Shell::Posix
    }
}

/// The options of `tool` that take a value, and what lulu does with it.
enum Valued {
    /// The folder the runner works in.
    Folder,
    /// The shell that runs scripts (`npm --script-shell`).
    ScriptShell,
    /// Runs another package's scripts: not followed.
    Elsewhere,
    /// Anything else.
    Other,
}

fn valued(tool: &str, flag: &str) -> Option<Valued> {
    Some(match (tool, flag) {
        ("npm", "--prefix" | "-C") | ("pnpm", "-C" | "--dir") | ("yarn" | "bun", "--cwd") => {
            Valued::Folder
        }
        ("npm", "--script-shell") => Valued::ScriptShell,
        ("npm", "--workspace" | "-w") | ("pnpm" | "bun", "--filter" | "-F") => Valued::Elsewhere,
        (
            "npm",
            "--userconfig" | "--globalconfig" | "--cache" | "--registry" | "--loglevel" | "--tag"
            | "--otp" | "--include" | "--omit",
        )
        | ("pnpm", "--reporter" | "--loglevel" | "--store-dir" | "--virtual-store-dir")
        | (
            "yarn",
            "--mutex" | "--network-timeout" | "--modules-folder" | "--cache-folder"
            | "--global-folder",
        )
        | ("bun", "--config" | "-c" | "--env-file" | "--preload" | "-r" | "--tsconfig-override") => {
            Valued::Other
        }
        _ => return None,
    })
}

/// Options that make the runner run another package's scripts, or none of
/// this package's.
fn elsewhere(tool: &str, flag: &str) -> bool {
    matches!(
        (tool, flag),
        ("npm", "--workspaces" | "-ws" | "--global" | "-g")
            | ("pnpm", "--recursive" | "-r" | "--global" | "-g")
            | ("yarn", "--global")
            | ("bun", "--global" | "-g")
    )
}

/// `tool`'s line read: the folder, the subcommand and what it runs. `None`
/// when it runs nothing of this package that lulu can name.
fn read_line<'a>(
    tool: &str,
    args: &'a [ArgExplanation],
    folder: &Place,
    paths: &Paths,
) -> Option<Invocation<'a>> {
    let mut folder = folder.clone();
    let mut shell = Some(script_shell());
    let mut at = 0;
    // The runner's own options, before its subcommand.
    while let Some(arg) = args.get(at) {
        let word = known(arg)?;
        if !word.starts_with('-') || word == "--" {
            break;
        }
        at += 1;
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (word, None),
        };
        if elsewhere(tool, flag) {
            return None;
        }
        let Some(kind) = valued(tool, flag) else {
            continue;
        };
        let value = if let Some(value) = inline {
            value
        } else {
            at += 1;
            known(args.get(at - 1)?)?
        };
        match kind {
            Valued::Folder => {
                folder = place(value, &folder, paths);
                if matches!(folder, Place::WhenRun) {
                    return None;
                }
            }
            Valued::ScriptShell => shell = Shell::for_program(value),
            Valued::Elsewhere => return None,
            Valued::Other => {}
        }
    }
    let rest = &args[at..];
    let Some(sub) = rest.first() else {
        // A bare `yarn` installs; a bare `npm`, `pnpm` or `bun` prints help.
        return (tool == "yarn").then_some(Invocation {
            folder,
            wanted: Wanted::Install { test: false },
            extras: &[],
            shell,
        });
    };
    let Some(sub) = known(sub) else {
        // A subcommand only known when it runs may be any script.
        return Some(Invocation {
            folder,
            wanted: Wanted::Script(None),
            extras: &rest[1..],
            shell,
        });
    };
    let after = &rest[1..];
    let (wanted, extras) = match (tool, sub) {
        (_, "run" | "run-script") | ("npm", "rum" | "urn") => named_after(after)?,
        ("bun", "test" | "install" | "i" | "add" | "x" | "exec") => match sub {
            "install" | "i" => (Wanted::Install { test: false }, &[][..]),
            // `bun test` is bun's own test runner, not the `test` script.
            _ => return None,
        },
        (_, "test" | "t" | "tst") => (Wanted::Script(Some("test".to_string())), after),
        (_, "start" | "stop" | "restart") => (Wanted::Script(Some(sub.to_string())), after),
        (
            "npm",
            "install" | "i" | "in" | "ins" | "inst" | "insta" | "instal" | "isnt" | "isnta"
            | "isntal" | "isntall" | "add" | "ci" | "clean-install" | "ic" | "install-clean"
            | "isntall-clean",
        )
        | ("pnpm", "install" | "i")
        | ("yarn", "install") => (Wanted::Install { test: false }, &[][..]),
        ("npm" | "pnpm", "install-test" | "it" | "install-ci-test" | "cit") => {
            (Wanted::Install { test: true }, &[][..])
        }
        // npm runs a script only through the subcommands above.
        ("npm", _) => return None,
        // The others run a script named as their subcommand.
        (_, name) => (Wanted::Script(Some(name.to_string())), after),
    };
    // A global install, wherever its flag is, runs none of this package's.
    if matches!(wanted, Wanted::Install { .. })
        && after
            .iter()
            .filter_map(known)
            .any(|word| elsewhere(tool, word))
    {
        return None;
    }
    Some(Invocation {
        folder,
        wanted,
        extras,
        shell,
    })
}

/// The script named after `run`, past the options before it, and what
/// follows it. `None` when no name follows: `npm run` lists the scripts.
fn named_after(after: &[ArgExplanation]) -> Option<(Wanted, &[ArgExplanation])> {
    let at = after
        .iter()
        .position(|arg| known(arg).is_none_or(|word| !word.starts_with('-')))?;
    let name = known(&after[at]).map(str::to_string);
    Some((Wanted::Script(name), &after[at + 1..]))
}

/// The scripts `invocation` runs, from the nearest `package.json`.
fn scripts(invocation: &Invocation<'_>) -> Vec<RunnerTarget> {
    let folder = match &invocation.folder {
        Place::At(folder) => folder,
        Place::Unplaced(written) => return vec![unplaced(written)],
        Place::WhenRun => return Vec::new(),
    };
    let Some(file) = find_up(folder, &["package.json"]) else {
        return Vec::new();
    };
    let text = match read(&file) {
        Text::Read(text) => text,
        Text::TooLarge => {
            return vec![RunnerTarget::Unknown {
                reason: "runs a script from a package.json too large to read".to_string(),
                target: Some(file.display().to_string()),
            }]
        }
        Text::Absent => return Vec::new(),
    };
    let Ok(Value::Object(package)) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(Value::Object(defined)) = package.get("scripts") else {
        return Vec::new();
    };
    let Some(shell) = invocation.shell else {
        // `--script-shell` named a program lulu does not read: the scripts
        // stay trusted, as a Makefile's recipes do.
        return Vec::new();
    };
    let cwd = file.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    let line_of = |name: &str| defined.get(name).and_then(Value::as_str);
    let mut names: Vec<(String, bool)> = Vec::new();
    match &invocation.wanted {
        Wanted::Script(Some(name)) => {
            if line_of(name).is_some() {
                names.push((format!("pre{name}"), false));
                names.push((name.clone(), true));
                names.push((format!("post{name}"), false));
            }
        }
        Wanted::Script(None) => names.extend(defined.keys().map(|name| (name.clone(), true))),
        Wanted::Install { test } => {
            names.extend(INSTALL.iter().map(|name| ((*name).to_string(), false)));
            if *test {
                names.extend(
                    ["pretest", "test", "posttest"]
                        .iter()
                        .map(|name| ((*name).to_string(), false)),
                );
            }
        }
    }
    names
        .into_iter()
        .filter_map(|(name, passes_on)| {
            let mut line = line_of(&name)?.to_string();
            if passes_on {
                let extras = match invocation.extras.first().and_then(known) {
                    Some("--") => &invocation.extras[1..],
                    _ => invocation.extras,
                };
                for arg in extras {
                    line.push(' ');
                    line.push_str(&passed_on(arg, shell));
                }
            }
            Some(RunnerTarget::Script(ScriptLine {
                label: format!("the script \"{name}\""),
                line,
                shell,
                cwd: cwd.clone(),
            }))
        })
        .collect()
}
