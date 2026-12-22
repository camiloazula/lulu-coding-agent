//! `.git` by its Windows short name, which the shell guard does not know:
//! `echo x > GIT~1/hooks/pre-commit` writes a git hook. A file tool's path
//! needs none of this, since the disk names it in full; a shell line is judged
//! by its spelling.

use milo_guards::shell::{explain, Rule, Shell};
use milo_guards::{Finding, Paths};

/// A finding for the first argument, redirect or `cd` of `command` that goes
/// through `GIT~1` and the like.
pub(super) fn findings(command: &str, shell: Shell, paths: &Paths) -> Vec<Finding<Rule>> {
    let line = explain(command, shell, paths);
    let of_units = line.units.iter().flat_map(|unit| {
        unit.args
            .iter()
            .map(|arg| arg.written.as_str())
            .chain(unit.dir.as_deref())
    });
    let written = of_units.chain(line.redirects.iter().map(|write| write.target.as_str()));
    written
        .into_iter()
        .find(|word| names_git_by_short_name(word))
        .map(|word| Finding {
            rule: Rule::Unknown,
            reason: "names `.git` by its Windows short name".to_string(),
            target: Some(word.to_string()),
            instead: Some("spell it `.git`".to_string()),
        })
        .into_iter()
        .collect()
}

/// Whether a part of the path `word` is a short name of `.git`: `git~1`, in
/// any case, with the dots, spaces and stream Windows drops.
fn names_git_by_short_name(word: &str) -> bool {
    word.split(['/', '\\', '=']).any(|part| {
        let name = part.split(':').next().unwrap_or_default();
        let lower = name.trim_end_matches(['.', ' ']).to_ascii_lowercase();
        lower.strip_prefix("git~").is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}
