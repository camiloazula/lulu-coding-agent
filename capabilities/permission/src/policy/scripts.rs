//! What a project's own scripts run: `npm run clean` runs the
//! `clean` script of the nearest `package.json`, and `just clean` runs the
//! `clean` recipe of the nearest justfile.
//!
//! The shell guard trusts a workspace's scripts, as it trusts
//! `python3 scripts/gen.py`, and it reads no file, so it cannot see that a
//! `"clean": "rm -rf ~"` the agent just wrote makes `npm run clean` delete
//! the home directory. Here the gate reads those two formats, whose scripts
//! are plain shell lines, and judges each script the line would run as a line
//! of its own, from the folder it runs in. A script's findings join the line's,
//! with the script named (`the script "clean" deletes your home directory`).
//! A script that runs another (`"clean": "npm run wipe"`) is followed, to
//! [`MAX_DEPTH`] levels; deeper is [`Rule::Unknown`].
//!
//! Makefiles, `cargo run`, `xtask` and runners with languages of their own are
//! not read and stay trusted, as before. A file that is not there, or that its
//! runner could not read either (JSON that does not parse, a recipe that is
//! not in the justfile), leaves the line as the guard judged it. A file too
//! large to read whole is [`Rule::Unknown`]: its runner would still run it.

use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use capabilities_core::guard_paths::{bash_path_on_windows, BashPathOnWindows};
use milo_guards::shell::{
    explain, judge as judge_line, ArgExplanation, ArgKind, Rule, Shell, UnitExplanation,
};
use milo_guards::{Finding, Paths};

mod justfile;
mod package;

/// How many scripts deep a line is followed: a script that runs a script
/// that runs a script. A runner deeper than that is [`Rule::Unknown`].
const MAX_DEPTH: usize = 4;

/// How many script lines one call may judge, every level together. A justfile
/// recipe is one line per line of its body, an interpreter the guard is asked
/// about is one more, and a name only known when the line runs judges every
/// script; past this the rest is [`Rule::Unknown`].
const MAX_SCRIPTS: usize = 256;

/// The largest `package.json` or justfile read. A larger one is
/// [`Rule::Unknown`], never skipped: its runner would read it.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// How many folders up a runner's file is looked for.
const MAX_ANCESTORS: usize = 64;

/// What stands for a value only known when the script runs: a recipe's
/// argument nobody gave, an expression lulu does not evaluate.
const UNKNOWN_VALUE: &str = "${LULU_UNKNOWN_VALUE}";

/// Where a folder or a file a line names is.
#[derive(Clone)]
enum Place {
    At(PathBuf),
    /// Only known when the line runs: the guard's verdict stands.
    WhenRun,
    /// Spelled so that lulu cannot tell where it is on this system (the text,
    /// kept for the question): a runner sent there is asked about.
    Unplaced(String),
}

/// One thing a runner would run.
enum RunnerTarget {
    /// A script line, judged as a line of its own.
    Script(ScriptLine),
    /// A script whose interpreter the guard is still to be asked about.
    Recipe(Box<justfile::ScriptRecipe>),
    /// Something lulu cannot read, which is a finding of its own.
    Unknown {
        reason: String,
        target: Option<String>,
    },
}

/// A script line a runner would run.
struct ScriptLine {
    /// What its findings are prefixed with: `the script "clean"`.
    label: String,
    /// The line, with what the runner passes on appended.
    line: String,
    /// The shell that runs it.
    shell: Shell,
    /// The folder it runs in.
    cwd: PathBuf,
}

/// Every finding of the scripts `command` runs through `npm`, `pnpm`,
/// `yarn`, `bun` or `just`, with the script named in its reason. Empty when
/// the line runs none, or none that lulu reads.
pub(super) fn findings(command: &str, shell: Shell, paths: &Paths) -> Vec<Finding<Rule>> {
    let mut walk = Walk::default();
    walk.line(command, shell, paths, 0);
    walk.found
}

#[derive(Default)]
struct Walk {
    found: Vec<Finding<Rule>>,
    /// How many script lines and interpreters were judged.
    judged: usize,
    /// Whether the [`MAX_SCRIPTS`] finding is in `found`.
    capped: bool,
}

impl Walk {
    fn line(&mut self, command: &str, shell: Shell, paths: &Paths, depth: usize) {
        self.units(explain(command, shell, paths).units, paths, depth);
    }

    /// Follows the runners among the `units` of a line.
    fn units(&mut self, units: Vec<UnitExplanation>, paths: &Paths, depth: usize) {
        for unit in units {
            // A folder only known when the line runs (`cd $X && npm test`)
            // names no file to read: the guard's verdict stands.
            let here = Place::At(paths.cwd.clone());
            let folder = unit
                .dir
                .as_deref()
                .map_or_else(|| here.clone(), |dir| place(dir, &here, paths));
            match &folder {
                Place::WhenRun => continue,
                // A runner's file is looked for from a real folder only, never
                // from lulu's own (a session with no workspace folder).
                Place::At(folder) if !folder.is_absolute() => continue,
                Place::At(_) | Place::Unplaced(_) => {}
            }
            let runs = package::runs(&unit, &folder, paths)
                .or_else(|| justfile::runs(&unit, &folder, paths))
                .unwrap_or_default();
            for run in runs {
                self.run(run, paths, depth);
            }
        }
    }

    fn run(&mut self, run: RunnerTarget, paths: &Paths, depth: usize) {
        match run {
            RunnerTarget::Script(script) => {
                if self.counts(&script.label, depth) {
                    self.script(script, paths, depth);
                }
            }
            RunnerTarget::Recipe(recipe) => {
                if self.counts(&recipe.label, depth) {
                    self.recipe(*recipe, paths, depth);
                }
            }
            RunnerTarget::Unknown { reason, target } => {
                self.found.push(unknown(reason, target));
            }
        }
    }

    /// Whether the guard may be asked about one more thing of `label`, `depth`
    /// runners down. Past a limit, the finding says so.
    fn counts(&mut self, label: &str, depth: usize) -> bool {
        if depth == MAX_DEPTH {
            self.found.push(unknown(
                format!("{label} runs scripts nested deeper than lulu reads"),
                None,
            ));
            return false;
        }
        if self.judged == MAX_SCRIPTS {
            if !self.capped {
                self.capped = true;
                self.found.push(unknown(
                    "runs more script lines than lulu reads".to_string(),
                    None,
                ));
            }
            return false;
        }
        self.judged += 1;
        true
    }

    fn script(&mut self, script: ScriptLine, paths: &Paths, depth: usize) {
        let mut here = paths.clone();
        here.cwd = dunce::canonicalize(&script.cwd).unwrap_or(script.cwd);
        let found = judge_line(&script.line, script.shell, &here)
            .findings()
            .to_vec();
        self.add(&script.label, found);
        self.line(&script.line, script.shell, &here, depth + 1);
    }

    fn recipe(&mut self, recipe: justfile::ScriptRecipe, paths: &Paths, depth: usize) {
        let start = self.found.len();
        let label = recipe.label.clone();
        let started = recipe.start(paths);
        self.add(&label, started.found);
        self.units(started.units, &started.here, depth + 1);
        for script in started.scripts {
            self.run(script, paths, depth);
        }
        // Two readings of one interpreter can find the same thing.
        let mut seen = HashSet::new();
        for finding in self.found.split_off(start) {
            if seen.insert(finding.clone()) {
                self.found.push(finding);
            }
        }
    }

    /// Adds what was found in `label`, named.
    fn add(&mut self, label: &str, found: Vec<Finding<Rule>>) {
        for finding in found {
            self.found.push(Finding {
                rule: finding.rule,
                reason: format!("{label} {}", finding.reason),
                target: finding.target,
                instead: finding.instead,
            });
        }
    }
}

fn unknown(reason: String, target: Option<String>) -> Finding<Rule> {
    Finding {
        rule: Rule::Unknown,
        reason,
        target,
        instead: None,
    }
}

/// Where `written`, a folder or file a line names, is from `base`. On Windows
/// the line is Git Bash's, so `/c/x` is `C:/x`, and a spelling that the text
/// does not place ([`BashPathOnWindows::Unplaced`]) is never joined to a
/// folder: the runner would read a file lulu did not.
fn place(written: &str, base: &Place, paths: &Paths) -> Place {
    if written.is_empty() || written.contains(['$', '`', '%']) {
        return Place::WhenRun;
    }
    if written == "~" {
        return Place::At(paths.home.clone());
    }
    if let Some(rest) = written.strip_prefix("~/") {
        // `~//x` is `x` under the home folder: joined with its separator it
        // would be `/x`.
        return Place::At(
            paths
                .home
                .join(rest.trim_start_matches(std::path::is_separator)),
        );
    }
    if cfg!(windows) {
        match bash_path_on_windows(written) {
            BashPathOnWindows::Drive(path) => return Place::At(PathBuf::from(path)),
            BashPathOnWindows::Unplaced => return Place::Unplaced(written.to_string()),
            BashPathOnWindows::Relative => {}
        }
    }
    let path = Path::new(written);
    match base {
        _ if path.is_absolute() => Place::At(path.to_path_buf()),
        Place::At(base) => Place::At(base.join(path)),
        other => other.clone(),
    }
}

/// The finding for a runner sent to a place lulu cannot tell.
fn unplaced(written: &str) -> RunnerTarget {
    RunnerTarget::Unknown {
        reason: "runs a script from a folder or file lulu cannot place on Windows".to_string(),
        target: Some(written.to_string()),
    }
}

/// The first of `names` in `start` or a folder above it.
fn find_up(start: &Path, names: &[&str]) -> Option<PathBuf> {
    start.ancestors().take(MAX_ANCESTORS).find_map(|folder| {
        names
            .iter()
            .map(|name| folder.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// A runner's file as read.
enum Text {
    /// Its text.
    Read(String),
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// Not there, not a file, or not text: its runner cannot read it either.
    Absent,
}

/// The text of `path`, which [`find_up`] or a line named. Only a regular file
/// is opened, so a pipe left in its place cannot hold the gate.
fn read(path: &Path) -> Text {
    if !std::fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
        return Text::Absent;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return Text::Absent;
    };
    let mut text = String::new();
    match file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text) {
        Ok(read) if read as u64 > MAX_FILE_BYTES => Text::TooLarge,
        Ok(_) => Text::Read(text),
        Err(_) => Text::Absent,
    }
}

/// The program's name as a key: `pnpm` for `/usr/local/bin/pnpm` or `pnpm.cmd`.
fn program_key(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower = name.to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stem) = lower.strip_suffix(suffix) {
            return stem.to_string();
        }
    }
    lower
}

/// The value of `arg` when it is in the text.
fn known(arg: &ArgExplanation) -> Option<&str> {
    (arg.kind == ArgKind::Known).then_some(arg.written.as_str())
}

/// `arg` as `shell` would read it, appended to a script by a runner that
/// passes its arguments on. A `~` is left to expand, as the line's own shell
/// expanded it before the runner saw it; a value only known when the line
/// runs stays unknown.
fn passed_on(arg: &ArgExplanation, shell: Shell) -> String {
    match arg.kind {
        ArgKind::Known => {
            let text = arg.written.as_str();
            if text == "~" {
                "~".to_string()
            } else if let Some(rest) = text.strip_prefix("~/") {
                format!("~/{}", quote(rest, shell))
            } else {
                quote(text, shell)
            }
        }
        ArgKind::Unknown | ArgKind::Template => arg.written.clone(),
        _ => unknown_value(shell).to_string(),
    }
}

/// A value only known when the script runs, as `shell` spells one.
fn unknown_value(shell: Shell) -> &'static str {
    match shell {
        Shell::Cmd => "%LULU_UNKNOWN_VALUE%",
        Shell::PowerShell => "$env:LULU_UNKNOWN_VALUE",
        _ => UNKNOWN_VALUE,
    }
}

/// `text` as one word of `shell`, quoted where it needs to be.
fn quote(text: &str, shell: Shell) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_-./=:,+@".contains(ch));
    if plain {
        return text.to_string();
    }
    match shell {
        Shell::Cmd => format!("\"{}\"", text.replace('"', "\"\"")),
        Shell::PowerShell => format!("'{}'", text.replace('\'', "''")),
        _ => format!("'{}'", text.replace('\'', r"'\''")),
    }
}

#[cfg(test)]
mod tests;
