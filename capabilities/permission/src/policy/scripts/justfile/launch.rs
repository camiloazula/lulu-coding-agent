//! What an interpreter's words start: the program itself, or the one a
//! wrapper in front of it runs (`sudo bash`, `nice python3`, `mise exec --
//! node`). The words are written as a line of a POSIX shell and read by the
//! shell guard, which looks through wrappers, with a stand-in for the file
//! `just` writes the script into: a program that takes that file may read the
//! script. The guard can read one line several ways, so there may be several.

use std::collections::HashSet;
use std::path::Path;

use milo_guards::shell::{explain, judge, Explanation, Rule, Shell, UnitExplanation};
use milo_guards::{Finding, Paths};

use super::super::{program_key, quote, unknown_value, UNKNOWN_VALUE};
use super::interpreter::{reading, Reading};

/// The name that stands for the script's file, in the recipe's folder. It is
/// named from the root, so a wrapper that moves elsewhere still names it.
const SCRIPT_FILE: &str = "lulu-recipe-script";

/// A way the script may be read, with the folder a wrapper moves to first.
type Reader = (Reading, Option<String>);

/// A program handed the script's file, `None` when it cannot be told, with
/// the folder a wrapper moves to first.
type Taker = (Option<String>, Option<String>);

pub(super) struct Launch {
    /// What the words do on their own, whatever the script holds (`sudo`,
    /// `bash -c 'rm -rf ~'`).
    pub(super) found: Vec<Finding<Rule>>,
    /// The programs of the words' line.
    pub(super) units: Vec<UnitExplanation>,
    /// The paths that line was read with, from the folder it starts in.
    pub(super) here: Paths,
    pub(super) readers: Vec<Reader>,
    /// Whether lulu cannot tell which program reads the script.
    pub(super) untold: bool,
}

impl Launch {
    /// What `program` and the `words` after it start from the folder `from`,
    /// for a recipe of the folder `recipe`.
    pub(super) fn of(
        program: &str,
        words: Vec<Option<String>>,
        recipe: &Path,
        from: &Path,
        paths: &Paths,
    ) -> Self {
        let canonical =
            |folder: &Path| dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let mut here = paths.clone();
        here.cwd = canonical(from);
        let file = canonical(recipe)
            .join(SCRIPT_FILE)
            .to_string_lossy()
            .into_owned();
        let mut words = words_of(program, words);
        let ask = |words: &[Option<String>]| {
            let line = line_of(words);
            let with_file = format!("{line} {}", quote(&file, Shell::Posix));
            (explain(&with_file, Shell::Posix, &here), line)
        };
        let (mut explanation, mut line) = ask(&words);
        // The guard says little of a program it cannot tell (not even that
        // `sudo` runs it as root), so it is asked again by the file name.
        if cut_folders(&mut words, &explanation.units) {
            (explanation, line) = ask(&words);
        }
        // Whether the guard gave up on some of the line, so that what takes
        // the file may be a wrapper it never got past.
        let gave_up = explanation
            .line
            .iter()
            .any(|finding| finding.rule == Rule::Unreadable);
        let (readers, untold) = readers(program, takers(&explanation.units, &file), gave_up);
        Self {
            found: own_harm(&explanation, &line, &here),
            units: explanation.units,
            here,
            readers,
            untold,
        }
    }

    /// Whether nothing comes of it: a language lulu does not read, started by
    /// words that do no harm.
    pub(super) fn is_quiet(&self) -> bool {
        self.found.is_empty() && self.readers.is_empty() && !self.untold
    }
}

/// What the words of `line` do on their own: the findings of the line with the
/// file, of the rules the line without it breaks too, so none is there only
/// because the guard cannot read the file (`psql -f`). What it cannot tell or
/// read is no harm either: `awk -f` and a shell reading its input are trusted
/// or read.
fn own_harm(explanation: &Explanation, line: &str, here: &Paths) -> Vec<Finding<Rule>> {
    let mut found: Vec<_> = explanation
        .findings()
        .iter()
        .filter(|finding| {
            !matches!(
                finding.rule,
                Rule::Unknown | Rule::RunInput | Rule::Unreadable
            )
        })
        .cloned()
        .collect();
    if !found.is_empty() {
        let alone = judge(line, Shell::Posix, here);
        found.retain(|finding| {
            alone
                .findings()
                .iter()
                .any(|other| other.rule == finding.rule)
        });
    }
    found
}

/// Each program and folder that is handed `file`, each pair once.
fn takers(units: &[UnitExplanation], file: &str) -> Vec<Taker> {
    let mut seen = HashSet::new();
    units
        .iter()
        .filter(|unit| unit.args.last().is_some_and(|arg| arg.written == file))
        .map(|unit| {
            let program = unit.key.is_some().then(|| unit.program.clone());
            (program, unit.dir.as_deref().map(str::to_string))
        })
        .filter(|taker| seen.insert(taker.clone()))
        .collect()
}

/// How the script is read, and whether it cannot be told which program reads
/// it. `named` is the interpreter's first program.
fn readers(named: &str, takers: Vec<Taker>, gave_up: bool) -> (Vec<Reader>, bool) {
    let readers: Vec<Reader> = takers
        .iter()
        .filter_map(|(program, folder)| Some((reading(program.as_deref()?)?, folder.clone())))
        .collect();
    if !readers.is_empty() {
        return (readers, false);
    }
    if gave_up || takers.iter().any(|(program, _)| program.is_none()) {
        return (readers, true);
    }
    // No program handed the file is one lulu reads (`bun x tsx`), or none is
    // handed it: the named one may be.
    let folder = takers.into_iter().next().and_then(|(_, folder)| folder);
    let named = reading(named).map(|reading| (reading, folder));
    (named.into_iter().collect(), false)
}

/// `program` and the `words` after it, as the guard is to read them.
fn words_of(program: &str, words: Vec<Option<String>>) -> Vec<Option<String>> {
    // A folder only known when it runs (`{{…}}/bin/bash`) does not hide which
    // program its file name says it is.
    let program = behind_folder(program).unwrap_or(program);
    let mut words: Vec<Option<String>> = std::iter::once(Some(program.to_string()))
        .chain(words)
        .collect();
    rewrite_uv(&mut words);
    words
}

/// The file name of `word`, when it is known and the folder in front of it is
/// only known when it runs.
fn behind_folder(word: &str) -> Option<&str> {
    let marker = unknown_value(Shell::Cmd);
    let (_, name) = word.rsplit_once(['/', '\\'])?;
    (word.contains(marker) && !name.is_empty() && !name.contains(marker)).then_some(name)
}

/// Cuts each of `words` that is a program of `units` behind such a folder
/// (`nice {{…}}/bin/python`) down to its file name, and says whether any was.
fn cut_folders(words: &mut [Option<String>], units: &[UnitExplanation]) -> bool {
    let untold: HashSet<&str> = units
        .iter()
        .filter(|unit| unit.key.is_none())
        .map(|unit| unit.program.as_str())
        .collect();
    let mut cut = false;
    for word in words {
        let name = word
            .as_deref()
            .filter(|word| untold.contains(written(Some(word)).as_str()))
            .and_then(behind_folder)
            .map(str::to_string);
        if name.is_some() {
            *word = name;
            cut = true;
        }
    }
    cut
}

/// `words` as a line of a POSIX shell.
fn line_of(words: &[Option<String>]) -> String {
    words
        .iter()
        .map(|word| written(word.as_deref()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Writes `uv`'s words so that the guard reads them as `uv` does: without
/// `--project`, which moves no program, and with `uv run --script FILE`, which
/// reads `FILE` as Python under uv's own name, as `uv run python FILE`. uv's
/// other options stay and the guard looks through it as through any `uv run`.
fn rewrite_uv(words: &mut Vec<Option<String>>) {
    let Some(uv) = words
        .iter()
        .position(|word| word.as_deref().map(program_key).as_deref() == Some("uv"))
    else {
        return;
    };
    let mut after_uv = words.split_off(uv + 1).into_iter();
    while let Some(word) = after_uv.next() {
        match word.as_deref() {
            Some("--project") => {
                after_uv.next();
            }
            Some(option) if option.starts_with("--project=") => {}
            _ => words.push(word),
        }
    }
    let Some(run) = words
        .iter()
        .skip(uv)
        .position(|word| word.as_deref() == Some("run"))
    else {
        return;
    };
    let mut after_run = words.split_off(uv + run + 1);
    let before = after_run.len();
    after_run.retain(|word| !word.as_deref().is_some_and(is_script_flag));
    let script = after_run.len() < before;
    words.append(&mut after_run);
    if script {
        words.push(Some("python".to_string()));
    }
}

/// `--script`, `--gui-script`, or `-s`, alone or among `uv run`'s other
/// letters that take no value (`-qs`, `-sv`).
fn is_script_flag(word: &str) -> bool {
    matches!(word, "--script" | "--gui-script")
        || word.strip_prefix('-').is_some_and(|letters| {
            letters.contains('s') && letters.chars().all(|letter| "nqvs".contains(letter))
        })
}

/// `word` as one word of a POSIX shell, each value only known when it runs
/// left unknown. `None`, which may be no word at all, is one unquoted.
fn written(word: Option<&str>) -> String {
    let marker = unknown_value(Shell::Cmd);
    match word {
        None => UNKNOWN_VALUE.to_string(),
        Some(word) if word.contains(marker) => word
            .split(marker)
            .map(|part| {
                if part.is_empty() {
                    String::new()
                } else {
                    quote(part, Shell::Posix)
                }
            })
            .collect::<Vec<_>>()
            .join(&format!("\"{UNKNOWN_VALUE}\"")),
        Some(word) => quote(word, Shell::Posix),
    }
}
