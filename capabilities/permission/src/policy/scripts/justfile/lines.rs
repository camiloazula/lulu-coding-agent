//! The scripts a recipe's body runs, with each `{{…}}` given its value.

use std::collections::HashMap;

use milo_guards::shell::Shell;

use super::super::{
    program_key, quote, unknown_value, unplaced, Place, RunnerTarget, ScriptLine, UNKNOWN_VALUE,
};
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
    let interpreter = match (&recipe.attrs.script, body.first()) {
        (Body::Marked(named), _) => Some((
            named
                .clone()
                .or_else(|| context.file.script_interpreter.clone())
                .unwrap_or_else(|| "sh".to_string()),
            body,
        )),
        (Body::Lines, Some(first)) if first.starts_with("#!") => {
            shebang(first).map(|program| (program, &body[1..]))
        }
        _ => None,
    };
    if let Some((program, script)) = interpreter {
        let text = script.join("\n");
        let script = if let Some(shell) = Shell::for_program(&program) {
            ScriptLine {
                label,
                line: interpolate(&text, &value, shell),
                shell,
                cwd,
            }
        } else {
            // Python, JavaScript, Ruby and Perl are read by the guard as inline code.
            let key = program_key(&program);
            let flag = if key.starts_with("python") {
                "-c"
            } else if matches!(key.as_str(), "node" | "nodejs" | "bun" | "perl") || is_ruby(&key) {
                "-e"
            } else {
                // Any other interpreter is a language of its own: trusted.
                return Vec::new();
            };
            // A value only known when it runs lands inside the code, where the
            // code reader would take a stand-in for it as a plain file name.
            // So the code is not read: it is unknown.
            if has_unknown_value(&text, &value) {
                return vec![RunnerTarget::Unknown {
                    reason: format!("{label} runs code with a value only known when it runs"),
                    target: None,
                }];
            }
            let code = interpolate(&text, &value, Shell::Cmd);
            ScriptLine {
                label,
                line: format!("{key} {flag} {}", quote(&code, Shell::Posix)),
                shell: Shell::Posix,
                cwd,
            }
        };
        return vec![RunnerTarget::Script(script)];
    }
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
                label: label.clone(),
                line: interpolate(text, &value, context.shell),
                shell: context.shell,
                cwd: cwd.clone(),
            }));
        }
        joined.clear();
    }
    out
}

/// Whether `key` names a Ruby the shell guard reads as one: `ruby` and
/// `ruby3.3` or `ruby-3.3`, `rubyw`, `rvm-auto-ruby`, and `jruby` and
/// `truffleruby`, each bare or with a version (`jruby9.4`, `jruby-9.4`).
fn is_ruby(key: &str) -> bool {
    matches!(key, "rubyw" | "rvm-auto-ruby")
        || ["ruby", "jruby", "truffleruby"]
            .iter()
            .any(|name| versioned(key, name) || versioned(key, &format!("{name}-")))
}

/// Whether `key` is `name`, or `name` and a version (`ruby3.3`, `ruby-3.3`).
fn versioned(key: &str, name: &str) -> bool {
    key.strip_prefix(name).is_some_and(|version| {
        version.is_empty()
            || (version.starts_with(|ch: char| ch.is_ascii_digit())
                && version.chars().all(|ch| ch.is_ascii_digit() || ch == '.'))
    })
}

/// The interpreter a `#!` line names: `bash` for `#!/usr/bin/env -S bash -x`.
fn shebang(line: &str) -> Option<String> {
    let mut words = line.strip_prefix("#!")?.split_whitespace();
    let program = words.next()?;
    if program_key(program) != "env" {
        return Some(program.to_string());
    }
    words
        .find(|word| !word.starts_with('-') && !word.contains('='))
        .map(str::to_string)
}

/// Whether any `{{…}}` in `text` is a value only known when it runs.
fn has_unknown_value(text: &str, value: &impl Fn(&str) -> Value) -> bool {
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{{{{") {
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{{") {
            let Some(end) = after.find("}}") else {
                return false;
            };
            if matches!(evaluate(after[..end].trim(), value), Value::Unknown) {
                return true;
            }
            rest = &after[end + 2..];
        } else {
            let next = rest.chars().next().map_or(1, char::len_utf8);
            rest = &rest[next..];
        }
    }
    false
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
