//! `just`: the recipes of the nearest justfile.
//!
//! `just clean` runs the `clean` recipe, after the recipes it depends on, and
//! a bare `just` runs the default one (the `[default]` recipe, else the first).
//! Each line of a recipe's body is a line of its own, run by the justfile's
//! shell (`sh` unless `set shell` says otherwise) from the justfile's folder.
//! A recipe whose body starts with `#!`, or that is marked `[script]`, is one
//! script. Its interpreter is the program its words run, through `env` as
//! `env` reads them (`interpreter`) and through the wrappers the shell guard
//! looks through, `sudo` or `uv run` among them (`launch`): a script for a
//! shell is read as that shell, one in Python, JavaScript, Ruby or Perl as
//! inline code (`python3 -c`, `node -e`, `deno eval`, `ruby -e`, `perl -e`),
//! and any other is left trusted. An interpreter that cannot be told (a value
//! only known when it runs, an `env` option lulu does not know) is unknown.
//! What those words do on their own (`sudo`, `bash -c 'rm -rf ~'`) is found
//! as for a line.
//!
//! A `{{…}}` takes the value of a recipe's argument given on the line, of a
//! parameter's default, or of a plain string assigned at the top
//! (`target := "dist"`); anything else (a function, a backtick, a
//! concatenation) is a value only known when it runs. Aliases and literal
//! `import`s are followed, an import's settings holding for every recipe; a
//! module's recipes (`mod`) are not read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use milo_guards::shell::{Shell, UnitExplanation};
use milo_guards::Paths;

use super::{find_up, known, place, program_key, unplaced, Place, RunnerTarget, ScriptLine};

mod interpreter;
mod launch;
mod lines;
mod load;

use lines::lines_of;
pub(super) use lines::ScriptRecipe;
use load::load;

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
    /// Whether it is `[script]`.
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
    /// `[script]`, with the words of the interpreter it names, if any.
    Marked(Vec<String>),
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
    /// The items of `set script-interpreter`, each an expression as written.
    script_interpreter: Option<Vec<String>>,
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
    folder: &Place,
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

/// [`place`] for a folder or file a justfile names. No shell reads it, so on
/// Windows `just.exe` takes `/c/x` for `C:\c\x`, not for Git Bash's drive: a
/// path from a root is not placed there.
fn place_in_file(written: &str, base: &Place, paths: &Paths) -> Place {
    if cfg!(windows) && written.starts_with(['/', '\\']) {
        return Place::Unplaced(written.to_string());
    }
    place(written, base, paths)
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

fn recipes_run(line: &Line, from: &Place, paths: &Paths) -> Option<Vec<RunnerTarget>> {
    let folder = match from {
        Place::At(folder) => folder.as_path(),
        Place::Unplaced(written) => return Some(vec![unplaced(written)]),
        Place::WhenRun => return None,
    };
    let path = match &line.file {
        Some(file) => match place(file, from, paths) {
            Place::At(path) => path,
            Place::Unplaced(written) => return Some(vec![unplaced(&written)]),
            Place::WhenRun => return None,
        },
        None => find_up(folder, &NAMES)?,
    };
    let file = match load(&path, paths) {
        Ok(file) => file?,
        Err(run) => return Some(vec![run]),
    };
    let root = path.parent()?.to_path_buf();
    let cwd = match (&line.workdir, &file.working_directory) {
        (Some(dir), _) => place(dir, from, paths),
        (None, Some(dir)) => place_in_file(dir, &Place::At(root), paths),
        (None, None) => Place::At(root),
    };
    let cwd = match cwd {
        Place::At(cwd) => cwd,
        Place::Unplaced(written) => return Some(vec![unplaced(&written)]),
        Place::WhenRun => return None,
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
