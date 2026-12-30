//! Reading a justfile and its imports: its settings, assignments, aliases and
//! recipes, each with its parameters, attributes and body.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use milo_guards::shell::Shell;
use milo_guards::Paths;

use super::super::{read, unknown_value, unplaced, Place, RunnerTarget, Text};
use super::lines::{first_string, is_name, literal};
use super::{enabled, place_in_file, Attrs, Body, Justfile, Param, Recipe, Value, MAX_FILES};

/// The justfile at `path` and its imports. `Ok(None)` when it is not there
/// or not text; `Err` with a finding when one is too large to read.
pub(super) fn load(path: &Path, paths: &Paths) -> Result<Option<Justfile>, RunnerTarget> {
    let mut main = match read(path) {
        Text::Read(text) => parse(&text),
        Text::TooLarge => return Err(too_large(path)),
        Text::Absent => return Ok(None),
    };
    let mut seen: HashSet<PathBuf> = HashSet::from([canonical(path)]);
    let mut pending: Vec<(PathBuf, String)> = main
        .imports
        .drain(..)
        .map(|import| (path.to_path_buf(), import))
        .collect();
    while let Some((from, import)) = pending.pop() {
        if seen.len() == MAX_FILES {
            break;
        }
        let Some(base) = from.parent() else {
            continue;
        };
        let target = match place_in_file(&import, &Place::At(base.to_path_buf()), paths) {
            Place::At(target) => target,
            Place::Unplaced(written) => return Err(unplaced(&written)),
            Place::WhenRun => continue,
        };
        if !seen.insert(canonical(&target)) {
            continue;
        }
        let mut imported = match read(&target) {
            Text::Read(text) => parse(&text),
            Text::TooLarge => return Err(too_large(&target)),
            Text::Absent => continue,
        };
        pending.extend(
            imported
                .imports
                .drain(..)
                .map(|import| (target.clone(), import)),
        );
        add_import(&mut main, imported);
    }
    Ok(Some(main))
}

/// `imported` as a part of `main`: just reads them as one module, so a setting
/// of either holds for every recipe. It refuses a setting both of them set,
/// and then it does not matter which one is kept.
fn add_import(main: &mut Justfile, mut imported: Justfile) {
    main.recipes.append(&mut imported.recipes);
    for (name, recipe) in imported.aliases {
        main.aliases.entry(name).or_insert(recipe);
    }
    for (name, value) in imported.vars {
        main.vars.entry(name).or_insert(value);
    }
    main.mods.extend(imported.mods);
    main.shell = main.shell.take().or(imported.shell);
    main.windows_shell = main.windows_shell.take().or(imported.windows_shell);
    main.windows_powershell |= imported.windows_powershell;
    main.script_interpreter = main
        .script_interpreter
        .take()
        .or(imported.script_interpreter);
    main.working_directory = main.working_directory.take().or(imported.working_directory);
}

fn canonical(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn too_large(path: &Path) -> RunnerTarget {
    RunnerTarget::Unknown {
        reason: "runs a recipe from a justfile too large to read".to_string(),
        target: Some(path.display().to_string()),
    }
}

/// The recipes, settings, variables and imports of a justfile's text. A line
/// it does not understand is skipped: a recipe it does not find is one the
/// line is judged without.
fn parse(text: &str) -> Justfile {
    let mut file = Justfile::default();
    let mut attrs = Attrs::default();
    let mut current: Option<Recipe> = None;
    let mut indent: Option<String> = None;
    for line in text.lines() {
        if let Some(recipe) = current.as_mut() {
            if line.trim().is_empty() {
                recipe.body.push(String::new());
                continue;
            }
            if line.starts_with([' ', '\t']) {
                let prefix = indent.get_or_insert_with(|| {
                    line[..line.len() - line.trim_start().len()].to_string()
                });
                let body = line
                    .strip_prefix(prefix.as_str())
                    .unwrap_or_else(|| line.trim_start());
                recipe.body.push(body.to_string());
                continue;
            }
            file.recipes.extend(current.take());
            indent = None;
        }
        if line.starts_with([' ', '\t']) || line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.trim_end();
        if line.starts_with('[') {
            read_attrs(line, &mut attrs);
            continue;
        }
        let taken = std::mem::take(&mut attrs);
        let (first, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match first {
            "set" => {
                // `[windows] set …` sets nothing elsewhere.
                if enabled(&taken) {
                    setting(rest, &mut file);
                }
                continue;
            }
            "alias" => {
                if let Some((name, target)) = rest.split_once(":=") {
                    file.aliases
                        .insert(name.trim().to_string(), target.trim().to_string());
                }
                continue;
            }
            "import" | "import?" => {
                // One for another system brings in no recipe and no setting.
                if enabled(&taken) {
                    file.imports.extend(literal(rest));
                }
                continue;
            }
            "mod" | "mod?" => {
                if let Some(name) = rest.split_whitespace().next() {
                    file.mods.insert(name.to_string());
                }
                continue;
            }
            "export" => {
                assignment(rest, &mut file);
                continue;
            }
            "unexport" => continue,
            _ => {}
        }
        if assignment(line, &mut file) {
            continue;
        }
        current = header(line, taken);
    }
    file.recipes.extend(current);
    file
}

/// A `name := value` line, recorded; whether `line` was one.
fn assignment(line: &str, file: &mut Justfile) -> bool {
    let name_end = line
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
        .unwrap_or(line.len());
    let Some(value) = line[name_end..].trim_start().strip_prefix(":=") else {
        return false;
    };
    let value = literal(value).map_or(Value::Unknown, Value::Known);
    file.vars.insert(line[..name_end].to_string(), value);
    true
}

/// A `set` line's setting, recorded when lulu has a use for it.
fn setting(rest: &str, file: &mut Justfile) {
    let (name, value) = rest.split_once(":=").unwrap_or((rest, "true"));
    let value = value.trim();
    match name.trim() {
        "shell" => file.shell = first_string(value),
        "windows-shell" => file.windows_shell = first_string(value),
        "windows-powershell" => file.windows_powershell = value == "true",
        "script-interpreter" => file.script_interpreter = Some(list_items(value)),
        "working-directory" => file.working_directory = literal(value),
        _ => {}
    }
}

/// The items of a `['a', b]` list as written. A list not closed on its line is
/// one item, which no value is read from.
fn list_items(value: &str) -> Vec<String> {
    let whole = || vec![value.to_string()];
    let Some(inner) = value.strip_prefix('[') else {
        return whole();
    };
    match split_outside(inner, ']').as_slice() {
        [items, _, ..] => split_outside(items, ',')
            .into_iter()
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => whole(),
    }
}

/// The words of `[script('a', 'b')]` or `[script: 'a']`, none for a bare
/// `[script]`. One that is not a plain string is a value lulu does not read.
fn script_words(item: &str) -> Vec<String> {
    let Some((_, rest)) = item.split_once(['(', ':']) else {
        return Vec::new();
    };
    let rest = rest.trim();
    split_outside(rest.strip_suffix(')').unwrap_or(rest), ',')
        .into_iter()
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .map(|word| literal(word).unwrap_or_else(|| unknown_value(Shell::Cmd).to_string()))
        .collect()
}

/// The attributes of an `[a, b('x')]` line, added to `attrs`.
fn read_attrs(line: &str, attrs: &mut Attrs) {
    for group in line.split('[').skip(1) {
        let inner = group.split(']').next().unwrap_or(group);
        for item in split_outside(inner, ',') {
            let item = item.trim();
            let name = item
                .split(['(', ':'])
                .next()
                .unwrap_or(item)
                .trim()
                .to_string();
            let arg = first_string(item);
            match name.as_str() {
                "no-cd" => attrs.no_cd = true,
                "working-directory" => attrs.working_directory = arg,
                "script" => attrs.script = Body::Marked(script_words(item)),
                "default" => attrs.default = true,
                "linux" | "macos" | "unix" | "windows" | "openbsd" | "freebsd" | "netbsd"
                | "dragonfly" | "android" | "ios" => attrs.os.push(name),
                _ => {}
            }
        }
    }
}

/// A recipe's header line: `@name param='x' +rest: dep (other "a") && after`.
fn header(line: &str, attrs: Attrs) -> Option<Recipe> {
    let line = line.strip_prefix('@').unwrap_or(line);
    let name_end = line
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
        .unwrap_or(line.len());
    if name_end == 0 {
        return None;
    }
    let (params, deps) = split_colon(&line[name_end..])?;
    let params = split_outside(params, ' ')
        .into_iter()
        .filter(|token| !token.trim().is_empty())
        .map(|token| {
            let token = token.trim();
            let variadic = token.starts_with(['+', '*']);
            let token = token.trim_start_matches(['+', '*']).trim_start_matches('$');
            let (name, default) = match token.split_once('=') {
                Some((name, default)) => (
                    name,
                    Some(literal(default).map_or(Value::Unknown, Value::Known)),
                ),
                None => (token, None),
            };
            Param {
                name: name.to_string(),
                default,
                variadic,
            }
        })
        .collect();
    let deps = split_outside(deps, ' ')
        .into_iter()
        .map(str::trim)
        .filter(|token| !token.is_empty() && *token != "&&")
        .filter_map(|token| {
            let name = token
                .trim_start_matches('(')
                .split([' ', ')'])
                .next()
                .unwrap_or_default();
            is_name(name).then(|| name.to_string())
        })
        .collect();
    Some(Recipe {
        name: line[..name_end].to_string(),
        params,
        deps,
        body: Vec::new(),
        attrs,
    })
}

/// `text` split at its first `:` outside quotes and parentheses that is not
/// `:=`.
fn split_colon(text: &str) -> Option<(&str, &str)> {
    let mut quoted: Option<char> = None;
    let mut depth = 0_usize;
    for (at, ch) in text.char_indices() {
        match (quoted, ch) {
            (Some(open), ch) if ch == open => quoted = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quoted = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ':') if depth == 0 => {
                if text[at + 1..].starts_with('=') {
                    return None;
                }
                return Some((&text[..at], &text[at + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// `text` split at each `separator` outside quotes and parentheses.
fn split_outside(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quoted: Option<char> = None;
    let mut depth = 0_usize;
    let mut start = 0;
    for (at, ch) in text.char_indices() {
        match (quoted, ch) {
            (Some(open), ch) if ch == open => quoted = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quoted = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ch) if ch == separator && depth == 0 => {
                parts.push(&text[start..at]);
                start = at + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}
