//! The scripts a recipe's body runs, with each `{{…}}` given its value.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use milo_guards::shell::Shell;
use milo_guards::Paths;

use super::super::{
    quote, unknown_value, unplaced, Place, RunnerTarget, ScriptLine, UNKNOWN_VALUE,
};
use super::interpreter::{from_shebang, from_words, reading, Interpreter, Reading};
use super::{place_in_file, Body, Context, Recipe, Value};

/// The scripts `recipe`'s body runs.
pub(super) fn lines_of(
    context: &Context<'_>,
    recipe: &Recipe,
    values: &HashMap<String, Value>,
) -> Vec<RunnerTarget> {
    let value = |name: &str| -> Value {
        values
            .get(name)
            .cloned()
            .or_else(|| {
                recipe
                    .params
                    .iter()
                    .find(|param| param.name == name)
                    .map(|param| param.default.clone().unwrap_or(Value::Unknown))
            })
            .or_else(|| context.overrides.get(name).cloned())
            .or_else(|| context.file.vars.get(name).cloned())
            .unwrap_or(Value::Unknown)
    };
    let cwd = if recipe.attrs.no_cd {
        context.invoked.to_path_buf()
    } else if let Some(dir) = &recipe.attrs.working_directory {
        match place_in_file(dir, &Place::At(context.cwd.clone()), context.paths) {
            Place::At(dir) => dir,
            Place::Unplaced(written) => return vec![unplaced(&written)],
            Place::WhenRun => return Vec::new(),
        }
    } else {
        context.cwd.clone()
    };
    let label = format!("the recipe \"{}\"", recipe.name);
    let mut body: &[String] = &recipe.body;
    while let Some((last, rest)) = body.split_last() {
        if !last.trim().is_empty() {
            break;
        }
        body = rest;
    }
    let (interpreter, script) = match (&recipe.attrs.script, body.first()) {
        (Body::Marked(named), _) => (marked(context, named), body),
        (Body::Lines, Some(first)) if first.starts_with("#!") => {
            (from_shebang(&splice(first, &value)), &body[1..])
        }
        _ => return each_line(context.shell, &label, &cwd, body, &value),
    };
    let whole = Whole {
        label,
        cwd,
        interpreter,
        body: script,
    };
    whole_script(whole, context.paths, &value)
}

/// The interpreter of a `[script]` recipe: the words its attribute names,
/// else those of `set script-interpreter`, else `sh`.
fn marked(context: &Context<'_>, named: &[String]) -> Interpreter {
    if !named.is_empty() {
        return from_words(named.to_vec());
    }
    let Some(items) = &context.file.script_interpreter else {
        return from_words(vec!["sh".to_string()]);
    };
    // A setting sees the variables, and no recipe's parameters.
    let value = |name: &str| -> Value {
        context
            .overrides
            .get(name)
            .or_else(|| context.file.vars.get(name))
            .cloned()
            .unwrap_or(Value::Unknown)
    };
    from_words(
        items
            .iter()
            .map(|item| filled(evaluate(item.trim(), &value)))
            .collect(),
    )
}

/// A recipe whose body is one script.
struct Whole<'a> {
    label: String,
    /// The folder just runs it from, before `env` moves.
    cwd: PathBuf,
    interpreter: Interpreter,
    body: &'a [String],
}

/// What one script runs, read as its interpreter reads it.
fn whole_script(
    whole: Whole<'_>,
    paths: &Paths,
    value: &impl Fn(&str) -> Value,
) -> Vec<RunnerTarget> {
    let Whole {
        label,
        cwd,
        interpreter,
        body,
    } = whole;
    let (program, folders) = match interpreter {
        Interpreter::Program { program, folders } => (program, folders),
        Interpreter::Nothing => return Vec::new(),
        Interpreter::Untold => {
            return vec![cannot_read(format!(
                "{label} runs with an interpreter lulu cannot tell"
            ))];
        }
    };
    let Some(reading) = reading(&program) else {
        return Vec::new();
    };
    let cwd = match moved(cwd, &folders, &label, paths) {
        Ok(cwd) => cwd,
        Err(run) => return vec![run],
    };
    let text = body.join("\n");
    let script = match reading {
        Reading::Shell(shell) => ScriptLine {
            label,
            line: interpolate(&text, value, shell),
            shell,
            cwd,
        },
        Reading::Inline { program, flag } => {
            // A value only known when it runs lands inside the code, where
            // the code reader would take a stand-in for it as a plain file
            // name. So the code is not read: it is unknown.
            let code = splice(&text, value);
            if code.contains(unknown_value(Shell::Cmd)) {
                return vec![cannot_read(format!(
                    "{label} runs code with a value only known when it runs"
                ))];
            }
            // `deno eval` takes a word that starts with a dash as an option.
            let code = if program == "deno" {
                format!("\n{code}")
            } else {
                code
            };
            ScriptLine {
                label,
                line: format!("{program} {flag} {}", quote(&code, Shell::Posix)),
                shell: Shell::Posix,
                cwd,
            }
        }
    };
    vec![RunnerTarget::Script(script)]
}

/// `cwd` after each `env -C` of the interpreter.
fn moved(
    mut cwd: PathBuf,
    folders: &[String],
    label: &str,
    paths: &Paths,
) -> Result<PathBuf, RunnerTarget> {
    for folder in folders {
        cwd = match place_in_file(folder, &Place::At(cwd), paths) {
            Place::At(dir) => dir,
            Place::Unplaced(written) => return Err(unplaced(&written)),
            Place::WhenRun => {
                return Err(cannot_read(format!(
                    "{label} runs from a folder only known when it runs"
                )));
            }
        };
    }
    Ok(cwd)
}

fn cannot_read(reason: String) -> RunnerTarget {
    RunnerTarget::Unknown {
        reason,
        target: None,
    }
}

/// Each line of a recipe's body as a line of the justfile's shell.
fn each_line(
    shell: Shell,
    label: &str,
    cwd: &Path,
    body: &[String],
    value: &impl Fn(&str) -> Value,
) -> Vec<RunnerTarget> {
    let mut out = Vec::new();
    let mut joined = String::new();
    for line in body {
        joined.push_str(line);
        if line.ends_with('\\') {
            joined.push('\n');
            continue;
        }
        let mut text = joined.trim_start();
        // `@` and `-` in front of a line only change how just runs it.
        for _ in 0..2 {
            text = text
                .strip_prefix('@')
                .or_else(|| text.strip_prefix('-'))
                .unwrap_or(text);
        }
        if !text.trim().is_empty() {
            out.push(RunnerTarget::Script(ScriptLine {
                label: label.to_string(),
                line: interpolate(text, value, shell),
                shell,
                cwd: cwd.to_path_buf(),
            }));
        }
        joined.clear();
    }
    out
}

/// What a value is spelled as where no shell reads it: one only known when it
/// runs is [`unknown_value`] of [`Shell::Cmd`].
fn filled(value: Value) -> String {
    match value {
        Value::Known(text) => text,
        Value::Unknown => unknown_value(Shell::Cmd).to_string(),
    }
}

/// `text` with each `{{…}}` given its value, as just fills in a `#!` line and
/// code no shell reads.
fn splice(text: &str, value: &impl Fn(&str) -> Value) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("{{") {
        let (before, braces) = rest.split_at(at);
        out.push_str(before);
        if let Some(after) = braces.strip_prefix("{{{{") {
            out.push_str("{{");
            rest = after;
            continue;
        }
        let Some((expression, after)) = braces[2..].split_once("}}") else {
            rest = braces;
            break;
        };
        out.push_str(&filled(evaluate(expression.trim(), value)));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `text` with each `{{…}}` replaced, as just splices it in before the
/// shell reads the line. A known value goes in as it is; a value only known
/// when it runs goes in as an unknown variable, outside any single quotes
/// around it, so that the shell guard still sees it as unknown.
fn interpolate(text: &str, value: &impl Fn(&str) -> Value, shell: Shell) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quoted: Option<char> = None;
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{{{{") {
            out.push_str("{{");
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("{{") {
            if let Some(end) = after.find("}}") {
                let spliced = match evaluate(after[..end].trim(), value) {
                    Value::Known(text) => text,
                    Value::Unknown => match (shell, quoted) {
                        (Shell::Posix, Some('\'')) => format!("'\"{UNKNOWN_VALUE}\"'"),
                        _ => unknown_value(shell).to_string(),
                    },
                };
                if shell == Shell::Posix {
                    track(&mut quoted, &spliced);
                }
                out.push_str(&spliced);
                rest = &after[end + 2..];
                continue;
            }
        }
        let next = rest.chars().next().map_or(1, char::len_utf8);
        let (head, tail) = rest.split_at(next);
        // A backslash outside single quotes escapes what follows: both go in
        // together, so an escaped quote does not change what is quoted.
        let (head, tail) = if head == "\\" && quoted != Some('\'') && !tail.is_empty() {
            let more = tail.chars().next().map_or(0, char::len_utf8);
            rest.split_at(next + more)
        } else {
            (head, tail)
        };
        if shell == Shell::Posix && head.len() == 1 {
            track(&mut quoted, head);
        }
        out.push_str(head);
        rest = tail;
    }
    out
}

/// The POSIX quote `text` leaves open, from `quoted`.
fn track(quoted: &mut Option<char>, text: &str) {
    let mut escaped = false;
    for ch in text.chars() {
        match (*quoted, ch) {
            (_, _) if escaped => escaped = false,
            (None | Some('"'), '\\') => escaped = true,
            (None, '\'' | '"') => *quoted = Some(ch),
            (Some(open), ch) if ch == open => *quoted = None,
            _ => {}
        }
    }
}

/// The value of a `{{…}}` expression: a string, or a variable or parameter by
/// name. Anything else is only known when just evaluates it.
fn evaluate(expression: &str, value: &impl Fn(&str) -> Value) -> Value {
    if let Some(text) = literal(expression) {
        return Value::Known(text);
    }
    if is_name(expression) {
        return value(expression);
    }
    Value::Unknown
}

pub(super) fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        && !text.starts_with('-')
}

/// The text of a plain string literal: `'a'`, or `"a"` with no escape in it.
pub(super) fn literal(text: &str) -> Option<String> {
    let text = text.trim();
    for quote in ['\'', '"'] {
        if let Some(inner) = text
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            if inner.contains(quote) || (quote == '"' && inner.contains('\\')) {
                return None;
            }
            return Some(inner.to_string());
        }
    }
    None
}

/// The first string literal in `text`: `bash` in `["bash", "-uc"]`.
pub(super) fn first_string(text: &str) -> Option<String> {
    let start = text.find(['\'', '"'])?;
    let quote = text[start..].chars().next()?;
    let rest = &text[start + 1..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}
