//! Adding a unit to a split: the wrappers in front of a program come off
//! (`sudo rm` is `rm`, run as root), and a program started with a script
//! (`bash -c`, `cmd /c`, `powershell -Command`, `eval`,
//! `Invoke-Expression`) has that script split in its own grammar.

use crate::powershell::Params;
use crate::unit::{self, has_flag, Arg, Reads, Split, Unit};
use crate::{Rule, Shell};

/// How many wrappers may stand in front of a program before the line is
/// too wrapped to read.
const MAX_WRAPPERS: usize = 16;

/// The POSIX shells, which run a script with `-c` or read one from their
/// input.
pub(crate) const SHELLS: [&str; 11] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "yash", "fish", "csh", "tcsh",
];

/// Language interpreters that read code from their input when given no
/// script.
pub(crate) const INTERPRETERS: [&str; 9] = [
    "python", "python2", "python3", "perl", "ruby", "node", "nodejs", "php", "lua",
];

/// What a program does with the rest of its arguments.
enum Launch {
    /// It is the program the rules judge.
    Itself,
    /// It runs the program at `start` with the arguments after it.
    Runs(usize),
    /// `xargs`: it runs the program at `start` with what its input gives,
    /// put where `replace` stands or after the arguments.
    Input {
        start: usize,
        replace: Option<String>,
    },
    /// It runs another unit, built from its own parameters.
    Replace(Box<Unit>),
    /// It runs `script` in `shell`.
    Script(Shell, Arg),
    /// It runs a script given encoded.
    Encoded,
    /// It reads its commands from its input.
    Reads(Reads),
}

pub(crate) fn add(split: &mut Split, mut unit: Unit, depth: usize) {
    for _ in 0..MAX_WRAPPERS {
        let Some(key) = unit.key() else {
            split.problem(
                Rule::Unknown,
                "runs a program only known when it runs",
                Some(unit.program.text()),
            );
            split.push(unit);
            return;
        };
        match launch(&key, &unit) {
            Launch::Itself => {
                if key == "find" && unit.shell == Shell::Posix {
                    find_exec(split, &unit, depth);
                }
                split.push(unit);
                return;
            }
            Launch::Runs(start) => unit = inner(unit, key, start, &Hands::Nothing),
            Launch::Input { start, replace } => {
                let hands = replace.map_or(Hands::After, Hands::Where);
                unit = inner(unit, key, start, &hands);
            }
            Launch::Replace(replacement) => unit = *replacement,
            Launch::Script(shell, script) => {
                split.push(unit);
                match script {
                    Arg::Known(text) => unit::script(split, &text, shell, depth + 1),
                    other => split.problem(
                        Rule::Unknown,
                        "runs a script only known when it runs",
                        Some(other.text()),
                    ),
                }
                return;
            }
            Launch::Encoded => {
                split.problem(
                    Rule::Unknown,
                    "runs an encoded script that cannot be read",
                    None,
                );
                split.push(unit);
                return;
            }
            Launch::Reads(reads) => {
                unit.reads = reads;
                split.push(unit);
                return;
            }
        }
    }
    split.problem(
        Rule::Unreadable,
        "wraps a program in too many others to read",
        None,
    );
    split.push(unit);
}

/// What a wrapper hands the program it runs, besides its arguments.
enum Hands {
    Nothing,
    /// Its input, after the arguments (`xargs rm`).
    After,
    /// Its input, in each argument holding this text (`xargs -I{} rm {}`).
    Where(String),
}

/// The unit a wrapper named `key` runs: the program at `start`, handed what
/// `hands` says.
fn inner(unit: Unit, key: String, start: usize, hands: &Hands) -> Unit {
    let Unit {
        shell,
        args,
        mut wrappers,
        stage,
        ..
    } = unit;
    let mut rest = args.into_iter().skip(start);
    let program = rest.next().unwrap_or(Arg::Unknown(String::new()));
    let mut args: Vec<Arg> = rest.collect();
    match hands {
        Hands::Where(replace) => {
            for arg in &mut args {
                if arg
                    .known()
                    .is_some_and(|text| text.contains(replace.as_str()))
                {
                    *arg = Arg::Input;
                }
            }
        }
        Hands::After => args.push(Arg::Input),
        Hands::Nothing => {}
    }
    wrappers.push(key);
    Unit {
        shell,
        program,
        args,
        wrappers,
        stage,
        reads: Reads::Nothing,
        dir: None,
    }
}

fn launch(key: &str, unit: &Unit) -> Launch {
    let args = &unit.args;
    let posix = unit.shell != Shell::Cmd;
    match key {
        "sudo" | "doas" | "gsudo" | "pkexec" => runs(
            args,
            after_options(
                args,
                &[
                    "-u",
                    "-g",
                    "-h",
                    "-p",
                    "-C",
                    "-D",
                    "-r",
                    "-t",
                    "-U",
                    "-T",
                    "-R",
                    "--user",
                    "--group",
                    "--host",
                    "--prompt",
                    "--chdir",
                    "--role",
                    "--type",
                    "--other-user",
                    "--close-from",
                    "--command-timeout",
                ],
            ),
        ),
        // systemd's own `sudo`, and a command started as a transient unit.
        "run0" if posix => runs(
            args,
            after_options(
                args,
                &[
                    "-u",
                    "-g",
                    "-D",
                    "--user",
                    "--group",
                    "--chdir",
                    "--setenv",
                    "--property",
                    "--description",
                    "--slice",
                    "--unit",
                    "--nice",
                    "--machine",
                ],
            ),
        ),
        "systemd-run" if posix => runs(
            args,
            after_options(
                args,
                &[
                    "-u",
                    "-p",
                    "-E",
                    "-M",
                    "-H",
                    "--unit",
                    "--property",
                    "--setenv",
                    "--machine",
                    "--host",
                    "--description",
                    "--slice",
                    "--uid",
                    "--gid",
                    "--nice",
                    "--working-directory",
                    "--on-active",
                    "--on-boot",
                    "--on-startup",
                    "--on-unit-active",
                    "--on-unit-inactive",
                    "--on-calendar",
                    "--timer-property",
                    "--path-property",
                    "--socket-property",
                    "--service-type",
                ],
            ),
        ),
        // `rsync -e CMD` runs CMD here to reach the other side.
        "rsync" if posix => rsh(args).map_or(Launch::Itself, |command| {
            Launch::Script(Shell::Posix, command)
        }),
        "su" => option_value(args, "-c", "--command").map_or(Launch::Itself, |script| {
            Launch::Script(Shell::Posix, script)
        }),
        "env" if posix => env(args),
        "nice" if posix => runs(args, after_options(args, &["-n", "--adjustment"])),
        "ionice" if posix => runs(
            args,
            after_options(args, &["-c", "-n", "-p", "-t", "--class", "--classdata"]),
        ),
        "nohup" | "builtin" | "unbuffer" | "setsid" if posix => {
            runs(args, after_options(args, &[]))
        }
        "time" if posix => runs(
            args,
            after_options(args, &["-f", "-o", "--format", "--output"]),
        ),
        "timeout" | "gtimeout" if posix => runs(
            args,
            after_options(args, &["-s", "-k", "--signal", "--kill-after"])
                .map(|duration| duration + 1),
        ),
        "stdbuf" if posix => runs(args, after_options(args, &["-i", "-o", "-e"])),
        "caffeinate" if posix => runs(args, after_options(args, &["-t", "-w"])),
        "chroot" if posix => runs(args, after_options(args, &[]).map(|root| root + 1)),
        "exec" if unit.shell == Shell::Posix => runs(args, after_options(args, &["-a"])),
        "command" if unit.shell == Shell::Posix => {
            if has_flag(args, Some('v'), None) || has_flag(args, Some('V'), None) {
                Launch::Itself
            } else {
                runs(args, after_options(args, &[]))
            }
        }
        "xargs" if posix => xargs(args),
        // `busybox rm …` runs its applet: the applet is the program.
        "busybox" if posix => runs(args, after_options(args, &[])),
        "flock" if posix => option_value(args, "-c", "--command").map_or_else(
            || {
                runs(
                    args,
                    after_options(args, &["-w", "--timeout", "-E", "--conflict-exit-code"])
                        .map(|file| file + 1),
                )
            },
            |script| Launch::Script(Shell::Posix, script),
        ),
        "taskset" if posix => runs(
            args,
            after_options(args, &["-c", "--cpu-list"]).map(|mask| mask + 1),
        ),
        "chrt" if posix => runs(
            args,
            after_options(
                args,
                &[
                    "-T",
                    "--sched-runtime",
                    "-P",
                    "--sched-period",
                    "-D",
                    "--sched-deadline",
                ],
            )
            .map(|prio| prio + 1),
        ),
        "setarch" | "arch" if posix => runs(args, after_options(args, &[])),
        "unshare" if posix => runs(
            args,
            after_options(
                args,
                &[
                    "--map-user",
                    "--map-group",
                    "-S",
                    "--setuid",
                    "-G",
                    "--setgid",
                    "--wd",
                    "--propagation",
                ],
            ),
        ),
        "prlimit" if posix => runs(args, after_options(args, &[])),
        "xcrun" if posix => runs(
            args,
            after_options(args, &["--sdk", "-sdk", "--toolchain", "-toolchain"]),
        ),
        "screen" if posix => runs(
            args,
            after_options(args, &["-S", "-p", "-t", "-c", "-s", "-e", "-T"]),
        ),
        "tmux" if posix => tmux(args),
        // `at`/`batch` run the commands piped into them through a shell.
        "at" | "batch" if posix => Launch::Reads(Reads::Shell),
        "watch" if posix => {
            let start = after_options(args, &["-n", "--interval"]);
            match start {
                Some(start) if has_flag(args, Some('x'), Some("exec")) => Launch::Runs(start),
                Some(start) => Launch::Script(Shell::Posix, join(&args[start..])),
                None => Launch::Itself,
            }
        }
        "eval" if unit.shell == Shell::Posix => Launch::Script(Shell::Posix, join(args)),
        "source" | "." if unit.shell == Shell::Posix => match args.first() {
            Some(Arg::Known(script)) if is_stdin(script) => Launch::Reads(Reads::Shell),
            Some(Arg::Known(_)) | None => Launch::Itself,
            Some(script) => Launch::Script(Shell::Posix, script.clone()),
        },
        key if SHELLS.contains(&key) && posix => shell(args),
        key if posix && (INTERPRETERS.contains(&key) || key.starts_with("python3.")) => {
            interpreter(key, args)
        }
        "cmd" => cmd(args),
        "powershell" | "pwsh" => powershell(args),
        "invoke-expression" if unit.shell == Shell::PowerShell => {
            let params = Params::read(args);
            match params
                .values(&["command"])
                .first()
                .or(params.positional.first())
            {
                Some(script) => Launch::Script(Shell::PowerShell, (*script).clone()),
                None => Launch::Reads(Reads::Shell),
            }
        }
        "start-process" if unit.shell == Shell::PowerShell => start_process(unit),
        "start" if unit.shell == Shell::Cmd => start(args),
        "runas" => match unit::plain(args).last() {
            Some(program) => Launch::Script(Shell::Cmd, (*program).clone()),
            None => Launch::Itself,
        },
        _ => Launch::Itself,
    }
}

/// A script path that is the program's own input: what is piped into it.
fn is_stdin(path: &str) -> bool {
    matches!(path, "-" | "/dev/stdin" | "/dev/fd/0" | "/proc/self/fd/0")
}

fn runs(args: &[Arg], start: Option<usize>) -> Launch {
    start
        .filter(|start| *start < args.len())
        .map_or(Launch::Itself, Launch::Runs)
}

/// The index of the first argument after a wrapper's options; `values`
/// names the options that take the next argument as their value.
fn after_options(args: &[Arg], values: &[&str]) -> Option<usize> {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        match arg.known() {
            Some("--") => return (at + 1 < args.len()).then_some(at + 1),
            Some(text) if text.len() > 1 && text.starts_with('-') => {
                at += if values.contains(&text) { 2 } else { 1 };
            }
            _ => return Some(at),
        }
    }
    None
}

/// The value of `short` or `--long` (also `--long=value`).
fn option_value(args: &[Arg], short: &str, long: &str) -> Option<Arg> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.known() else { continue };
        if text == short || text == long {
            return iter.next().cloned();
        }
        if let Some(value) = text
            .strip_prefix(long)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return Some(Arg::Known(value.to_string()));
        }
    }
    None
}

/// The command `rsync -e` (`--rsh`) runs: also at the end of a bundle
/// (`-avze 'ssh -p 22'`) or joined (`-essh`, `--rsh=ssh`).
fn rsh(args: &[Arg]) -> Option<Arg> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.known() else { continue };
        if text == "--" {
            break;
        }
        if let Some(command) = text.strip_prefix("--rsh=") {
            return Some(Arg::Known(command.to_string()));
        }
        if text == "--rsh" {
            return iter.next().cloned();
        }
        if let Some(bundle) = text
            .strip_prefix('-')
            .filter(|bundle| !bundle.starts_with('-'))
        {
            if bundle.ends_with('e') {
                return iter.next().cloned();
            }
            if let Some(command) = bundle.strip_prefix('e').filter(|rest| !rest.is_empty()) {
                return Some(Arg::Known(command.to_string()));
            }
        }
    }
    None
}

/// `env`: assignments and options, then the program; `-S` splits a string
/// into the command.
fn env(args: &[Arg]) -> Launch {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        match arg.known() {
            Some("-S" | "--split-string") => {
                return args.get(at + 1).map_or(Launch::Itself, |script| {
                    Launch::Script(Shell::Posix, script.clone())
                });
            }
            Some("-u" | "--unset" | "-C" | "--chdir") => at += 2,
            Some(text)
                if text.starts_with('-') || (text.contains('=') && !text.starts_with('=')) =>
            {
                at += 1;
            }
            _ => return Launch::Runs(at),
        }
    }
    Launch::Itself
}

/// `xargs`: its options, then the program its input is handed to.
fn xargs(args: &[Arg]) -> Launch {
    let mut replace = None;
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        let Some(text) = arg.known() else {
            break;
        };
        match text {
            "-I" => {
                replace = args.get(at + 1).and_then(Arg::known).map(str::to_string);
                at += 2;
            }
            "-J" => {
                replace = args.get(at + 1).and_then(Arg::known).map(str::to_string);
                at += 2;
            }
            "-n" | "-P" | "-L" | "-s" | "-d" | "-E" | "-a" | "-R" | "-S" | "--max-args"
            | "--max-procs" | "--max-lines" | "--max-chars" | "--delimiter" | "--eof"
            | "--arg-file" | "--process-slot-var" => at += 2,
            text if text.starts_with("-I") => {
                replace = Some(text[2..].to_string());
                at += 1;
            }
            text if text.starts_with("--replace=") => {
                replace = Some(text["--replace=".len()..].to_string());
                at += 1;
            }
            text if text.starts_with("-i") => {
                replace = Some(if text.len() > 2 {
                    text[2..].to_string()
                } else {
                    "{}".to_string()
                });
                at += 1;
            }
            text if text.starts_with('-') && text.len() > 1 => at += 1,
            _ => break,
        }
    }
    if at < args.len() {
        Launch::Input { start: at, replace }
    } else {
        Launch::Itself
    }
}

/// A POSIX shell: `-c` runs its first operand; a script file is its own
/// business; with neither, it reads commands from its input.
fn shell(args: &[Arg]) -> Launch {
    let mut command = false;
    let mut stdin = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.known() else {
            return Launch::Script(Shell::Posix, arg.clone());
        };
        match text {
            "--" => break,
            "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file" => {
                iter.next();
            }
            "-" => {
                stdin = true;
                break;
            }
            text if text.starts_with("--") => {}
            text if (text.starts_with('-') || text.starts_with('+')) && text.len() > 1 => {
                if text[1..].contains('c') {
                    command = true;
                }
                if text[1..].contains('s') {
                    stdin = true;
                }
            }
            _ => {
                return if command {
                    Launch::Script(Shell::Posix, arg.clone())
                } else if stdin || is_stdin(text) {
                    Launch::Reads(Reads::Shell)
                } else {
                    Launch::Itself
                };
            }
        }
    }
    match (command, iter.next()) {
        (true, Some(script)) => Launch::Script(Shell::Posix, script.clone()),
        (true, None) => Launch::Itself,
        (false, Some(Arg::Known(script))) if !stdin && !is_stdin(script) => Launch::Itself,
        (false, Some(script @ (Arg::Unknown(_) | Arg::Input))) if !stdin => {
            Launch::Script(Shell::Posix, script.clone())
        }
        _ => Launch::Reads(Reads::Shell),
    }
}

/// An interpreter runs code lulu does not read when it is given code inline
/// or reads it from its input; a script file or a module is its own
/// business. The flags that carry inline code differ per interpreter, so a
/// bundle (`-le`, `-Sc`) is read letter by letter: `-E` is code for perl
/// but an encoding for ruby.
fn interpreter(key: &str, args: &[Arg]) -> Launch {
    let (short, long): (&[char], &[&str]) = if key.starts_with("python") {
        (&['c'], &[])
    } else {
        match key {
            "perl" => (&['e', 'E'], &[]),
            "ruby" => (&['e'], &["--eval"]),
            "node" | "nodejs" => (&['e', 'p'], &["--eval", "--print"]),
            "php" => (&['r', 'R', 'F'], &[]),
            "lua" => (&['e'], &[]),
            _ => (&['c', 'e'], &["--eval", "--print"]),
        }
    };
    let code = args.iter().any(|arg| {
        arg.known()
            .is_some_and(|text| match text.strip_prefix('-') {
                Some(bundle) if !bundle.is_empty() && !bundle.starts_with('-') => {
                    bundle.chars().any(|letter| short.contains(&letter))
                }
                _ => long.contains(&text),
            })
    });
    let file = args
        .iter()
        .any(|arg| !arg.known().is_some_and(|text| text.starts_with('-')));
    let stdin = args.iter().any(|arg| arg.known().is_some_and(is_stdin));
    // `perl -pi -e 's/a/b/' FILE` is an in-place edit like `sed -i`: its
    // files are judged as writes instead.
    if key == "perl" && perl_edits(args).is_some() {
        return Launch::Itself;
    }
    if code || stdin || !file {
        Launch::Reads(Reads::Interpreter)
    } else {
        Launch::Itself
    }
}

/// The files `perl -pi -e CODE FILE…` edits in place, when every piece of
/// `CODE` is a plain substitution or transliteration (`s/a/b/g`, `tr/a-z/A-Z/`)
/// that runs nothing; `None` for any other perl line.
pub(crate) fn perl_edits(args: &[Arg]) -> Option<Vec<&Arg>> {
    let mut in_place = false;
    let mut each_line = false;
    let mut codes = Vec::new();
    let mut files = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.known() else {
            files.push(arg);
            continue;
        };
        if text == "-e" || text == "-E" {
            codes.push(iter.next()?.known()?);
        } else if text == "-I" || text == "-M" {
            iter.next();
        } else if let Some(bundle) = text.strip_prefix('-').filter(|b| !b.starts_with('-')) {
            if let Some(at) = bundle.find('i') {
                in_place = true;
                // `-i` takes the rest of the bundle as a backup suffix, so a
                // later `e` there is not `-e`.
                each_line |= bundle[..at].contains(['p', 'n']);
                continue;
            }
            each_line |= bundle.contains(['p', 'n']);
            if bundle.ends_with(['e', 'E']) {
                codes.push(iter.next()?.known()?);
            } else if bundle.contains(['e', 'E']) {
                return None;
            }
        } else {
            files.push(arg);
        }
    }
    let edits = in_place
        && each_line
        && !codes.is_empty()
        && codes.iter().all(|code| perl_code_edits(code));
    edits.then_some(files)
}

/// Whether perl code is only substitutions and transliterations whose
/// replacement runs nothing: no `/e` flag, no `@{[…]}` or `${…}`
/// interpolation, no backticks, no `system`/`exec`/`qx`.
fn perl_code_edits(code: &str) -> bool {
    if code.contains(['`'])
        || code.contains("@{")
        || code.contains("${")
        || ["system", "exec", "qx", "open", "unlink", "eval", "require"]
            .iter()
            .any(|word| code.contains(word))
    {
        return false;
    }
    code.split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .all(perl_substitution)
}

/// One `s/…/…/flags`, `tr/…/…/flags` or `y/…/…/flags` with a plain
/// delimiter and no `e` (evaluate) flag.
fn perl_substitution(statement: &str) -> bool {
    let rest = statement
        .strip_prefix("tr")
        .or_else(|| statement.strip_prefix('y'))
        .or_else(|| statement.strip_prefix('s'));
    let Some(rest) = rest else {
        return false;
    };
    let Some(delimiter) = rest.chars().next() else {
        return false;
    };
    if delimiter.is_alphanumeric() || delimiter.is_whitespace() || "{[(<\\".contains(delimiter) {
        return false;
    }
    let mut fields = 0;
    let mut escaped = false;
    let mut flags = None;
    for (at, c) in rest.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == delimiter {
            fields += 1;
            if fields == 2 {
                flags = rest.get(at + c.len_utf8()..);
                break;
            }
        }
    }
    flags.is_some_and(|flags| flags.chars().all(|flag| "gimsxrdcaulnpo".contains(flag)))
}

/// `tmux` runs a command through the user's shell in its sessions and
/// windows: the last operand of such a subcommand is that command.
fn tmux(args: &[Arg]) -> Launch {
    let runs = args.iter().filter_map(Arg::known).any(|text| {
        matches!(
            text,
            "new"
                | "new-session"
                | "neww"
                | "new-window"
                | "splitw"
                | "split-window"
                | "respawnp"
                | "respawn-pane"
                | "respawnw"
                | "respawn-window"
                | "send-keys"
                | "send"
        )
    });
    match args
        .iter()
        .rev()
        .find(|arg| arg.known().is_some_and(|text| !text.starts_with('-')))
    {
        Some(command) if runs => Launch::Script(Shell::Posix, command.clone()),
        _ => Launch::Itself,
    }
}

/// `cmd /c …` or `cmd /k …` runs the rest of the line in cmd; without
/// either, cmd reads commands from its input.
fn cmd(args: &[Arg]) -> Launch {
    for (at, arg) in args.iter().enumerate() {
        let Some(text) = arg.known() else { continue };
        let lower = text.to_ascii_lowercase();
        if lower == "/c" || lower == "/k" || lower == "/r" {
            return Launch::Script(Shell::Cmd, join(&args[at + 1..]));
        }
        if let Some(rest) = ["/c", "/k", "/r"]
            .iter()
            .find_map(|switch| lower.strip_prefix(switch))
        {
            if !rest.starts_with(' ') && !rest.is_empty() && !rest.starts_with(':') {
                let mut script = vec![Arg::Known(text[2..].to_string())];
                script.extend(args[at + 1..].iter().cloned());
                return Launch::Script(Shell::Cmd, join(&script));
            }
        }
    }
    if unit::plain(args).is_empty() {
        Launch::Reads(Reads::Shell)
    } else {
        Launch::Itself
    }
}

/// `powershell` and `pwsh`: `-Command` (or, in Windows PowerShell, a first
/// argument that is not a parameter) runs the rest; `-EncodedCommand` runs
/// what cannot be read; `-File` runs a script file; with none of them it
/// reads commands from its input.
fn powershell(args: &[Arg]) -> Launch {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        let Some(text) = arg.known() else {
            return Launch::Script(Shell::PowerShell, join(&args[at..]));
        };
        let Some(name) = text.strip_prefix('-').or_else(|| text.strip_prefix('/')) else {
            return Launch::Script(Shell::PowerShell, join(&args[at..]));
        };
        let name = name.trim_end_matches(':').to_ascii_lowercase();
        if name.is_empty() {
            return Launch::Reads(Reads::Shell);
        }
        if matches!(name.as_str(), "help" | "h" | "?") {
            return Launch::Itself;
        }
        // `-Version 2` picks the engine and the command after it still runs;
        // `-Version` alone prints the version.
        if name == "v" || (name.len() >= 2 && "version".starts_with(&name)) {
            let value = args
                .get(at + 1)
                .and_then(Arg::known)
                .is_some_and(|next| !next.starts_with(['-', '/']));
            if !value {
                return Launch::Itself;
            }
            at += 2;
        } else if matches!(name.as_str(), "ex" | "ep")
            || (name.len() >= 3 && "executionpolicy".starts_with(&name))
        {
            at += 2;
        } else if name == "e"
            || name == "ec"
            || (name.len() >= 2 && "encodedcommand".starts_with(&name))
        {
            return Launch::Encoded;
        } else if "command".starts_with(&name) {
            let rest = &args[at + 1..];
            return match rest {
                [] => Launch::Itself,
                [only] if only.known() == Some("-") => Launch::Reads(Reads::Shell),
                rest => Launch::Script(Shell::PowerShell, join(rest)),
            };
        } else if "file".starts_with(&name) {
            return match args.get(at + 1) {
                Some(Arg::Known(stdin)) if is_stdin(stdin) => Launch::Reads(Reads::Shell),
                Some(Arg::Known(_)) | None => Launch::Itself,
                Some(script) => Launch::Script(Shell::PowerShell, script.clone()),
            };
        } else if matches!(
            name.as_str(),
            "windowstyle"
                | "w"
                | "win"
                | "configurationname"
                | "outputformat"
                | "of"
                | "o"
                | "inputformat"
                | "if"
                | "workingdirectory"
                | "wd"
                | "settingsfile"
                | "custompipename"
        ) {
            at += 2;
        } else {
            at += 1;
        }
    }
    Launch::Reads(Reads::Shell)
}

/// `Start-Process`: the program in `-FilePath` (or first), its arguments in
/// `-ArgumentList` (or after it), and `-Verb RunAs` to run it elevated.
fn start_process(unit: &Unit) -> Launch {
    let params = Params::read(&unit.args);
    let mut positional = params.positional.iter();
    let program = params
        .values(&["filepath"])
        .first()
        .copied()
        .or_else(|| positional.next().copied());
    let Some(program) = program else {
        return Launch::Itself;
    };
    let mut args = Vec::new();
    for arg in params
        .values(&["argumentlist"])
        .into_iter()
        .chain(positional.copied())
    {
        match arg {
            Arg::Known(text) => args.extend(
                text.split_whitespace()
                    .map(|word| Arg::Known(word.to_string())),
            ),
            other => args.push(other.clone()),
        }
    }
    let mut wrappers = unit.wrappers.clone();
    wrappers.push("start-process".to_string());
    if params.values(&["verb"]).iter().any(|verb| {
        verb.known()
            .is_some_and(|verb| verb.eq_ignore_ascii_case("runas"))
    }) {
        wrappers.push("runas".to_string());
    }
    Launch::Replace(Box::new(Unit {
        shell: unit.shell,
        program: program.clone(),
        args,
        wrappers,
        stage: unit.stage,
        reads: Reads::Nothing,
        dir: None,
    }))
}

/// cmd's `start`: a quoted title first, its `/` options, then the program.
fn start(args: &[Arg]) -> Launch {
    let mut at = 0;
    if args
        .first()
        .and_then(Arg::known)
        .is_some_and(|title| title.is_empty() || title.contains(char::is_whitespace))
    {
        at = 1;
    }
    while let Some(arg) = args.get(at) {
        match arg.known().map(str::to_ascii_lowercase) {
            Some(text) if matches!(text.as_str(), "/d" | "/affinity" | "/node") => at += 2,
            Some(text) if text.starts_with('/') => at += 1,
            _ => return Launch::Runs(at),
        }
    }
    Launch::Itself
}

/// `find`'s `-exec`, `-execdir`, `-ok` and `-okdir` run a program for each
/// file found: each becomes a unit, with `{}` a file under each place it
/// searches.
fn find_exec(split: &mut Split, unit: &Unit, depth: usize) {
    let targets = find_targets(&unit.args);
    let mut iter = unit.args.iter();
    while let Some(arg) = iter.next() {
        if !matches!(arg.known(), Some("-exec" | "-execdir" | "-ok" | "-okdir")) {
            continue;
        }
        let command: Vec<&Arg> = iter
            .by_ref()
            .take_while(|arg| !matches!(arg.known(), Some(";" | "+")))
            .collect();
        let Some((program, rest)) = command.split_first() else {
            continue;
        };
        let placeholder = rest
            .iter()
            .any(|arg| arg.known().is_some_and(|text| text.contains("{}")));
        for target in &targets {
            let mut args: Vec<Arg> = rest
                .iter()
                .map(|arg| match (arg.known(), target) {
                    (Some(text), Arg::Known(path)) if text.contains("{}") => {
                        Arg::Known(text.replace("{}", path))
                    }
                    (Some(text), _) if text.contains("{}") => Arg::Unknown(text.to_string()),
                    _ => (*arg).clone(),
                })
                .collect();
            // `-exec rm \;` with no `{}` passes the file as the last argument.
            if !placeholder {
                args.push(target.clone());
            }
            let mut found = Unit::new(Shell::Posix, (*program).clone(), args, None);
            found.wrappers.push("find".to_string());
            add(split, found, depth);
        }
    }
}

/// The paths a `find` acts on: the folders it searches themselves when its
/// filter can match `.git` or every name, else an entry inside each.
pub(crate) fn find_targets(args: &[Arg]) -> Vec<Arg> {
    let starts = find_starts(args);
    if find_can_match_git(args) {
        starts
    } else {
        starts
            .into_iter()
            .map(|start| match start {
                Arg::Known(text) => Arg::Known(format!("{text}/x")),
                other => other,
            })
            .collect()
    }
}

/// Whether a `find`'s name filter can match `.git` (or there is none, so
/// every name including `.git` is matched).
fn find_can_match_git(args: &[Arg]) -> bool {
    let mut names = Vec::new();
    let mut paths = Vec::new();
    // A negation (`!`, `-not`) or an alternative (`-o`, `-or`, `,`) can turn
    // any name filter into "everything else": then every name counts.
    let mut open = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.known() {
            Some("-name" | "-iname" | "-lname" | "-ilname") => {
                names.extend(iter.next().and_then(Arg::known));
            }
            Some("-path" | "-ipath" | "-wholename" | "-iwholename") => {
                paths.extend(iter.next().and_then(Arg::known));
            }
            Some("-regex" | "-iregex" | "!" | "-not" | "-o" | "-or" | ",") => open = true,
            Some(_) => {}
            None => open = true,
        }
    }
    // `-path` matches the whole path from where find starts (`./.git/x`).
    let starts: Vec<String> = find_starts(args)
        .iter()
        .map(|start| {
            start
                .known()
                .unwrap_or(".")
                .trim_end_matches('/')
                .to_string()
        })
        .collect();
    let path_hits_git = paths.iter().any(|pattern| {
        starts.iter().any(|start| {
            glob_can_match(pattern, &format!("{start}/.git"))
                || glob_can_match(pattern, &format!("{start}/.git/x"))
        })
    });
    open || path_hits_git
        || (names.is_empty() && paths.is_empty())
        || names.iter().any(|name| glob_can_match(name, ".git"))
}

/// Whether the shell pattern `pattern` can match `name`. A `[…]` class is
/// read as `?` (one character), which can only widen the match, so the
/// answer is never wrongly `false`.
fn glob_can_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = {
        let mut out = Vec::new();
        let mut chars = pattern.chars();
        while let Some(c) = chars.next() {
            if c == '[' {
                out.push('?');
                for inner in chars.by_ref() {
                    if inner == ']' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    };
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = n;
            p += 1;
        } else if let Some(at) = star {
            p = at + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// The places `find` searches: its arguments before the first test or
/// action, after its own options (`-H`, `-L`, `-P`, `-D …`, `-O…`); `.` when
/// none.
pub(crate) fn find_starts(args: &[Arg]) -> Vec<Arg> {
    let mut at = 0;
    while let Some(text) = args.get(at).and_then(Arg::known) {
        match text {
            "-H" | "-L" | "-P" => at += 1,
            "-D" | "-O" => at += 2,
            text if text.starts_with("-O") && text.len() > 2 => at += 1,
            _ => break,
        }
    }
    let starts: Vec<Arg> = args
        .get(at..)
        .unwrap_or_default()
        .iter()
        .take_while(|arg| {
            !arg.known()
                .is_some_and(|text| text.starts_with('-') || text == "(" || text == "!")
        })
        .cloned()
        .collect();
    if starts.is_empty() {
        vec![Arg::Known(".".to_string())]
    } else {
        starts
    }
}

/// Arguments joined back into a line, as `eval`, `cmd /c` and
/// `powershell -Command` join them: with spaces, then read again. Unknown
/// when any part is.
fn join(args: &[Arg]) -> Arg {
    let line = args.iter().map(Arg::text).collect::<Vec<_>>().join(" ");
    if args.iter().all(|arg| arg.known().is_some()) {
        Arg::Known(line)
    } else {
        Arg::Unknown(line)
    }
}
