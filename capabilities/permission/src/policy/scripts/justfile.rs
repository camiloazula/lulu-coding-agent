//! `just`: the recipes of the nearest justfile.
//!
//! `just clean` runs the `clean` recipe, after the recipes it depends on, and
//! a bare `just` runs the default one (the `[default]` recipe, else the first).
//! Each line of a recipe's body is a line of its own, run by the justfile's
//! shell (`sh` unless `set shell` says otherwise) from the justfile's folder.
//! A recipe whose body starts with `#!`, or that is marked `[script]`, is one
//! script: read as a shell when its interpreter is one, as `python3 -c` or
//! `node -e` when it is Python or JavaScript, and left trusted otherwise.
//!
//! A `{{…}}` takes the value of a recipe's argument given on the line, of a
//! parameter's default, or of a plain string assigned at the top
//! (`target := "dist"`); anything else (a function, a backtick, a
//! concatenation) is a value only known when it runs. Aliases and literal
//! `import`s are followed; a module's recipes (`mod`) are not read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use milo_guards::shell::{Shell, UnitExplanation};
use milo_guards::Paths;

use super::{
    find_up, known, place, program_key, quote, read, unknown_value, RunnerTarget, ScriptLine, Text,
    UNKNOWN_VALUE,
};

/// The names `just` looks for, in each folder up from where it runs.
const NAMES: [&str; 4] = ["justfile", "Justfile", "JUSTFILE", ".justfile"];

/// How many files one justfile and its imports may be.
const MAX_FILES: usize = 16;

/// Options after which `just` runs no recipe: it lists, shows, formats,
/// evaluates or prints.
const RUNS_NOTHING: [&str; 25] = [
    "-n",
    "--dry-run",
    "-l",
    "--list",
    "-s",
    "--show",
    "--summary",
    "--dump",
    "--evaluate",
    "--variables",
    "--fmt",
    "--check",
    "--init",
    "--edit",
    "-e",
    "-h",
    "--help",
    "-V",
    "--version",
    "--changelog",
    "--completions",
    "--groups",
    "--man",
    "--request",
    "--usage",
];

/// Options that take a value lulu has no use for.
const VALUED: [&str; 14] = [
    "--shell-arg",
    "--dotenv-filename",
    "--dotenv-path",
    "-E",
    "--chooser",
    "--color",
    "--command-color",
    "--list-heading",
    "--list-prefix",
    "--timestamp-format",
    "--alias-style",
    "--tempdir",
    "--cygpath",
    "--ceiling",
];

/// A value a recipe's line takes in.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Known(String),
    Unknown,
}

#[derive(Debug)]
struct Param {
    name: String,
    default: Option<Value>,
    /// `+args` or `*args`: takes every argument left.
    variadic: bool,
}

#[derive(Debug, Default)]
struct Attrs {
    no_cd: bool,
    working_directory: Option<String>,
    /// `[script]`, with its interpreter when it names one.
    script: Body,
    default: bool,
    /// The systems it is for (`[macos]`, `[unix]`); empty for every one.
    os: Vec<String>,
}

/// Whether a recipe is `[script]`, run whole by an interpreter.
#[derive(Debug, Default)]
enum Body {
    /// Each line of its body is a line of the shell, unless it starts `#!`.
    #[default]
    Lines,
    /// `[script]`, with its interpreter when it names one.
    Marked(Option<String>),
}

#[derive(Debug)]
struct Recipe {
    name: String,
    params: Vec<Param>,
    deps: Vec<String>,
    /// The body's lines, its indentation taken off.
    body: Vec<String>,
    attrs: Attrs,
}

#[derive(Debug, Default)]
struct Justfile {
    recipes: Vec<Recipe>,
    aliases: HashMap<String, String>,
    vars: HashMap<String, Value>,
    mods: HashSet<String>,
    shell: Option<String>,
    windows_shell: Option<String>,
    windows_powershell: bool,
    script_interpreter: Option<String>,
    working_directory: Option<String>,
    imports: Vec<String>,
}

/// What `just` was asked on the line.
#[derive(Default)]
struct Line {
    file: Option<String>,
    workdir: Option<String>,
    shell: Option<String>,
    command: Option<String>,
    choose: bool,
    /// Recipes and their arguments, `None` where only known when it runs.
    positionals: Vec<Option<String>>,
}

/// What `unit` runs from a justfile: `None` when it is not `just`.
pub(super) fn runs(
    unit: &UnitExplanation,
    folder: &Path,
    paths: &Paths,
) -> Option<Vec<RunnerTarget>> {
    if unit.key.as_deref().map(program_key).as_deref() != Some("just") {
        return None;
    }
    let Some(line) = read_line(unit) else {
        return Some(Vec::new());
    };
    Some(recipes_run(&line, folder, paths).unwrap_or_default())
}

/// The line's options and positionals; `None` when it runs no recipe, or a
/// file or folder lulu cannot name.
fn read_line(unit: &UnitExplanation) -> Option<Line> {
    let mut line = Line::default();
    let mut options_done = false;
    let mut args = unit.args.iter();
    while let Some(arg) = args.next() {
        let Some(word) = known(arg) else {
            line.positionals.push(None);
            continue;
        };
        if options_done || !word.starts_with('-') || word == "-" {
            line.positionals.push(Some(word.to_string()));
            continue;
        }
        if word == "--" {
            options_done = true;
            continue;
        }
        if RUNS_NOTHING.contains(&word) {
            return None;
        }
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (word, None),
        };
        let mut value = || match &inline {
            Some(value) => Some(value.clone()),
            None => args.next().and_then(known).map(str::to_string),
        };
        match flag {
            "-f" | "--justfile" => line.file = Some(value()?),
            "-d" | "--working-directory" => line.workdir = Some(value()?),
            "--shell" => line.shell = Some(value()?),
            "-c" | "--command" => line.command = Some(value()?),
            "--choose" => line.choose = true,
            "--set" => {
                value();
                value();
            }
            flag if VALUED.contains(&flag) => {
                value();
            }
            _ => {}
        }
    }
    Some(line)
}

/// Where a justfile's recipes are judged from, and with what.
struct Context<'a> {
    file: &'a Justfile,
    /// The folder `just` was run in, where a `[no-cd]` recipe runs.
    invoked: &'a Path,
    /// The folder the recipes run in.
    cwd: PathBuf,
    shell: Shell,
    paths: &'a Paths,
    /// The variables the line set (`just target=dist clean`), which win over
    /// the justfile's own and lose to a recipe's parameters.
    overrides: HashMap<String, Value>,
}

fn recipes_run(line: &Line, folder: &Path, paths: &Paths) -> Option<Vec<RunnerTarget>> {
    let path = match &line.file {
        Some(file) => place(file, folder, paths)?,
        None => find_up(folder, &NAMES)?,
    };
    let file = match load(&path, paths) {
        Ok(file) => file?,
        Err(run) => return Some(vec![run]),
    };
    let root = path.parent()?.to_path_buf();
    let cwd = match (&line.workdir, &file.working_directory) {
        (Some(dir), _) => place(dir, folder, paths)?,
        (None, Some(dir)) => place(dir, &root, paths)?,
        (None, None) => root,
    };
    let shell_name = line
        .shell
        .clone()
        .or_else(|| {
            cfg!(windows)
                .then(|| {
                    file.windows_shell
                        .clone()
                        .or_else(|| file.windows_powershell.then(|| "powershell".to_string()))
                })
                .flatten()
        })
        .or_else(|| file.shell.clone())
        .unwrap_or_else(|| "sh".to_string());
    // A shell lulu does not read (`set shell := ["nu", "-c"]`) is a runner
    // with a language of its own: its recipes stay trusted.
    let shell = Shell::for_program(&shell_name)?;
    // `just target=dist clean` sets a variable before the recipes.
    let mut positionals = line.positionals.as_slice();
    let mut overrides = HashMap::new();
    while let Some(Some((name, value))) = positionals
        .first()
        .map(|word| word.as_deref()?.split_once('='))
    {
        if name.is_empty() {
            break;
        }
        overrides.insert(name.to_string(), Value::Known(value.to_string()));
        positionals = &positionals[1..];
    }
    let context = Context {
        file: &file,
        invoked: folder,
        cwd,
        shell,
        paths,
        overrides,
    };
    let mut out = Vec::new();
    if let Some(command) = &line.command {
        out.push(RunnerTarget::Script(ScriptLine {
            label: "the command".to_string(),
            line: command.clone(),
            shell,
            cwd: context.cwd.clone(),
        }));
        return Some(out);
    }
    let mut seen = HashSet::new();
    if line.choose {
        for recipe in file.recipes.iter().filter(|recipe| enabled(&recipe.attrs)) {
            visit(&context, recipe, &HashMap::new(), &mut seen, &mut out);
        }
        return Some(out);
    }
    if positionals.is_empty() {
        let default = file
            .recipes
            .iter()
            .filter(|recipe| enabled(&recipe.attrs))
            .find(|recipe| recipe.attrs.default)
            .or_else(|| file.recipes.iter().find(|recipe| enabled(&recipe.attrs)));
        if let Some(recipe) = default {
            visit(&context, recipe, &HashMap::new(), &mut seen, &mut out);
        }
        return Some(out);
    }
    while let Some(first) = positionals.first() {
        let Some(name) = first else {
            // A recipe only known when it runs may be any of them.
            for recipe in file.recipes.iter().filter(|recipe| enabled(&recipe.attrs)) {
                visit(&context, recipe, &HashMap::new(), &mut seen, &mut out);
            }
            break;
        };
        let name = file.aliases.get(name).unwrap_or(name);
        if name.contains("::") || file.mods.contains(name) {
            break;
        }
        let Some(recipe) = find(&file, name) else {
            break;
        };
        positionals = &positionals[1..];
        let taken = if recipe.params.iter().any(|param| param.variadic) {
            positionals.len()
        } else {
            recipe.params.len().min(positionals.len())
        };
        let bound = bind(&recipe.params, &positionals[..taken]);
        positionals = &positionals[taken..];
        visit(&context, recipe, &bound, &mut seen, &mut out);
    }
    Some(out)
}

/// The recipe `name` that runs on this system.
fn find<'a>(file: &'a Justfile, name: &str) -> Option<&'a Recipe> {
    file.recipes
        .iter()
        .find(|recipe| recipe.name == name && enabled(&recipe.attrs))
}

/// Whether a recipe with these attributes runs on this system.
fn enabled(attrs: &Attrs) -> bool {
    attrs.os.is_empty()
        || attrs.os.iter().any(|os| match os.as_str() {
            "unix" => cfg!(unix),
            os => os == std::env::consts::OS,
        })
}

/// The arguments given on the line, bound to the recipe's parameters in
/// order; a variadic parameter takes the rest.
fn bind(params: &[Param], given: &[Option<String>]) -> HashMap<String, Value> {
    let mut bound = HashMap::new();
    for (at, param) in params.iter().enumerate() {
        let value = if param.variadic {
            let rest = given.get(at..).unwrap_or_default();
            if rest.is_empty() {
                continue;
            }
            rest.iter()
                .cloned()
                .collect::<Option<Vec<_>>>()
                .map_or(Value::Unknown, |words| Value::Known(words.join(" ")))
        } else {
            match given.get(at) {
                Some(Some(word)) => Value::Known(word.clone()),
                Some(None) => Value::Unknown,
                None => continue,
            }
        };
        bound.insert(param.name.clone(), value);
    }
    bound
}

/// `recipe` after its dependencies, each once.
fn visit(
    context: &Context<'_>,
    recipe: &Recipe,
    values: &HashMap<String, Value>,
    seen: &mut HashSet<String>,
    out: &mut Vec<RunnerTarget>,
) {
    if !seen.insert(recipe.name.clone()) {
        return;
    }
    for dep in &recipe.deps {
        if let Some(dep) = find(context.file, dep) {
            // A dependency's arguments are not read: its parameters take
            // their defaults, or a value only known when it runs.
            visit(context, dep, &HashMap::new(), seen, out);
        }
    }
    out.extend(lines_of(context, recipe, values));
}

/// The scripts `recipe`'s body runs.
fn lines_of(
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
        match place(dir, &context.cwd, context.paths) {
            Some(dir) => dir,
            None => return Vec::new(),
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
            // Python and JavaScript are read by the guard as inline code.
            let key = program_key(&program);
            let flag = if key.starts_with("python") {
                "-c"
            } else if key == "node" {
                "-e"
            } else {
                // Any other interpreter is a language of its own: trusted.
                return Vec::new();
            };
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn track(quoted: &mut Option<char>, text: &str) {
    let mut escaped = false;
    for c in text.chars() {
        match (*quoted, c) {
            (_, _) if escaped => escaped = false,
            (None | Some('"'), '\\') => escaped = true,
            (None, '\'' | '"') => *quoted = Some(c),
            (Some(open), c) if c == open => *quoted = None,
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

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !text.starts_with('-')
}

/// The text of a plain string literal: `'a'`, or `"a"` with no escape in it.
fn literal(text: &str) -> Option<String> {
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
fn first_string(text: &str) -> Option<String> {
    let start = text.find(['\'', '"'])?;
    let quote = text[start..].chars().next()?;
    let rest = &text[start + 1..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

/// The justfile at `path` and its imports. `Ok(None)` when it is not there
/// or not text; `Err` with a finding when one is too large to read.
fn load(path: &Path, paths: &Paths) -> Result<Option<Justfile>, RunnerTarget> {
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
        let Some(target) = place(&import, base, paths) else {
            continue;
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
        main.recipes.append(&mut imported.recipes);
        for (name, recipe) in imported.aliases {
            main.aliases.entry(name).or_insert(recipe);
        }
        for (name, value) in imported.vars {
            main.vars.entry(name).or_insert(value);
        }
        main.mods.extend(imported.mods);
    }
    Ok(Some(main))
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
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
                setting(rest, &mut file);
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
                file.imports.extend(literal(rest));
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn assignment(line: &str, file: &mut Justfile) -> bool {
    let name_end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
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
        "script-interpreter" => file.script_interpreter = first_string(value),
        "working-directory" => file.working_directory = literal(value),
        _ => {}
    }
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
                "script" => attrs.script = Body::Marked(arg),
                "default" => attrs.default = true,
                "linux" | "macos" | "unix" | "windows" | "openbsd" | "freebsd" | "netbsd"
                | "dragonfly" | "android" | "ios" => attrs.os.push(name),
                _ => {}
            }
        }
    }
}

/// A recipe's header line: `@name param='x' +rest: dep (other "a") && after`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn header(line: &str, attrs: Attrs) -> Option<Recipe> {
    let line = line.strip_prefix('@').unwrap_or(line);
    let name_end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn split_colon(text: &str) -> Option<(&str, &str)> {
    let mut quoted: Option<char> = None;
    let mut depth = 0_usize;
    for (at, c) in text.char_indices() {
        match (quoted, c) {
            (Some(open), c) if c == open => quoted = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quoted = Some(c),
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn split_outside(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quoted: Option<char> = None;
    let mut depth = 0_usize;
    let mut start = 0;
    for (at, c) in text.char_indices() {
        match (quoted, c) {
            (Some(open), c) if c == open => quoted = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quoted = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, c) if c == separator && depth == 0 => {
                parts.push(&text[start..at]);
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}
