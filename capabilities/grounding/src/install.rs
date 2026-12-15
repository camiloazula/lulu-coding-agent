// ── The install gate: install-command parsing + registries ───────────────────

use capabilities_core::ShellLine;

use crate::private_registry::names_an_index;

/// A package registry lulu can existence-check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ecosystem {
    Pypi,
    Npm,
    Crates,
}

impl Ecosystem {
    /// The registry's name as the refusal says it.
    #[must_use]
    pub(crate) fn registry_name(self) -> &'static str {
        match self {
            Ecosystem::Pypi => "PyPI",
            Ecosystem::Npm => "npm",
            Ecosystem::Crates => "crates.io",
        }
    }

    /// The address that answers whether `name` is on the registry.
    #[must_use]
    pub(crate) fn url(self, name: &str) -> String {
        match self {
            Ecosystem::Pypi => format!("https://pypi.org/pypi/{name}/json"),
            Ecosystem::Npm => format!("https://registry.npmjs.org/{name}"),
            Ecosystem::Crates => format!("https://crates.io/api/v1/crates/{name}"),
        }
    }
}

// An install line is read only as far as it is known. A flag that is in neither
// list below means a tool or an option this check does not know: it cannot tell
// whether the word after it is a value or a package, so NO name of that command
// is checked (an unknown flag abstains). The lists are short and per the tools'
// real flags, and one that any tool they serve (pip, uv, poetry, pdm, npm, pnpm,
// yarn, cargo) takes a value with, or that a tool treats differently from
// another (`-f`, `-w`, `-i`, `-E`, `-p`, `-t`, `-c`, `-e`, `--editable`,
// `--optional`, `--build`, `--prefix`, `--root`), is left out, so it is unknown.

/// Flags that take no value.
const KNOWN_SWITCHES: &[&str] = &[
    // pip, uv
    "-U",
    "--upgrade",
    "-q",
    "--quiet",
    "-v",
    "--verbose",
    "--user",
    "--pre",
    "--no-deps",
    "--no-cache-dir",
    "--force-reinstall",
    "--ignore-installed",
    "--no-build-isolation",
    "--break-system-packages",
    "--disable-pip-version-check",
    "--no-warn-script-location",
    "--prefer-binary",
    // npm, pnpm, yarn
    "-D",
    "--save-dev",
    "--save",
    "-S",
    "--save-exact",
    "--save-optional",
    "-g",
    "--global",
    "--no-save",
    "--legacy-peer-deps",
    "--force",
    "--silent",
    "--no-audit",
    "--no-fund",
    // cargo, uv, poetry
    "--dev",
    "--dry-run",
    "--no-default-features",
    "--offline",
    "--locked",
    "--frozen",
];

/// Flags that consume the FOLLOWING word as a value (a path, a feature, a
/// version), so that value isn't mistaken for a package name.
const KNOWN_VALUE_FLAGS: &[&str] = &[
    "-r",
    "--requirement",
    "--constraint",
    "--target",
    "--python",
    "--platform",
    "--python-version",
    "--implementation",
    "--abi",
    "--only-binary",
    "--no-binary",
    "--cache-dir",
    "--features",
    "-F",
    "--package",
    "--manifest-path",
    "--rev",
];

/// Parts of a flag's name that say it names an index, a registry, a place to
/// find links or a source: a private one is not ours to check.
const INDEX_FLAG_PARTS: [&str; 4] = ["index", "registry", "find-links", "source"];

/// Whether `word` is a flag (`-q`, `--index-url`, `--target=dir`).
fn is_flag(word: &str) -> bool {
    word.starts_with('-')
}

/// Whether `word` is a flag that names an index or a registry: `-i` or `-f`,
/// or one whose name (before any `=value`, joined or not) holds `index`,
/// `registry`, `find-links` or `source` (`--index-url`, `--no-index`,
/// `--default-index=…`, `--@corp:registry=…`, `--find-links`).
fn is_index_flag(word: &str) -> bool {
    if !is_flag(word) {
        return false;
    }
    let name = word.split_once('=').map_or(word, |(name, _)| name);
    if matches!(name, "-i" | "-f") {
        return true;
    }
    let name = name.to_ascii_lowercase();
    INDEX_FLAG_PARTS.iter().any(|part| name.contains(part))
}

/// Whether `word` assigns a variable (`NAME=value`, not a comparison such as
/// `name==1.0`) whose name holds `INDEX`, `REGISTRY` or `FIND_LINKS` in any
/// letter case (`PIP_INDEX_URL=…`, `npm_config_registry=…`, as a command's
/// prefix or after `export`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn assigns_an_index(word: &str) -> bool {
    let Some((name, value)) = word.split_once('=') else {
        return false;
    };
    let identifier = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    identifier && !value.starts_with('=') && names_an_index(name)
}

/// How a flag after the verb is read.
enum FlagKind {
    /// Takes no value.
    Switch,
    /// Takes the next word as its value.
    Value,
    /// Carries its value in itself (`--features=derive`).
    Joined,
    /// Not in a list: nothing about what follows it is known.
    Unknown,
}

fn flag_kind(flag: &str) -> FlagKind {
    if KNOWN_SWITCHES.contains(&flag) {
        FlagKind::Switch
    } else if KNOWN_VALUE_FLAGS.contains(&flag) {
        FlagKind::Value
    } else if flag.starts_with("--") && flag.contains('=') {
        FlagKind::Joined
    } else {
        FlagKind::Unknown
    }
}

/// Parse `(ecosystem, package-name)` pairs from a shell command's install/add
/// subcommands. The command is read the way a shell reads it
/// ([`ShellLine`]): a redirect (`2>&1`, `> log`), a heredoc and the targets of
/// both are no words, a pipe stage and everything after `&&` or `;` is a
/// command of its own. It fails open on what it cannot read: a line the
/// tokenizer does not fully model (a command substitution, say), a line that
/// assigns a variable whose name holds `INDEX`, `REGISTRY` or `FIND_LINKS`, an
/// install command with a flag that names an index, a registry, links or a
/// source (`--index-url`, `-i`, `--default-index=…`: a private index is not
/// ours to check) and one with a flag not in the lists above (it cannot tell
/// a value from a package) all name nothing. Otherwise
/// the words after the verb are the names, less the values of the flags that
/// take one and the words that are no registry name (paths, URLs, requirements
/// files, markers, numbers).
pub(super) fn parse_install_packages(command: &str) -> Vec<(Ecosystem, String)> {
    let line = ShellLine::parse(command);
    if line.unmodelled
        || line
            .commands
            .iter()
            .flatten()
            .any(|word| assigns_an_index(word))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for words in &line.commands {
        let tokens: Vec<&str> = words.iter().map(String::as_str).collect();
        let Some((eco, start)) = detect_install(&tokens) else {
            continue;
        };
        if tokens.iter().any(|word| is_index_flag(word)) {
            continue;
        }
        let args = &tokens[start..];
        let mut names = Vec::new();
        let mut i = 0;
        while i < args.len() {
            if !is_flag(args[i]) {
                names.extend(extract_name(args[i]).map(|name| (eco, name)));
                i += 1;
                continue;
            }
            match flag_kind(args[i]) {
                FlagKind::Switch | FlagKind::Joined => i += 1,
                FlagKind::Value => i += 2,
                FlagKind::Unknown => {
                    names.clear();
                    break;
                }
            }
        }
        out.extend(names);
    }
    out
}

/// Recognize an install/add subcommand from its words; return the ecosystem and
/// the index where package arguments begin. `None` if not an install command.
/// The verb is the subcommand: the first word that is no flag after the
/// program (after `-m pip` for `python -m pip`, after `pip` for `uv pip`), so
/// `uv run git add main.py`, `cargo run --bin cli add thing`, `git add
/// install.py`, `npm run install-hooks` and `pip show add` are no install.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn detect_install(tokens: &[&str]) -> Option<(Ecosystem, usize)> {
    let prog = tokens.first()?;
    let base = prog.rsplit('/').next().unwrap_or(prog); // strip any path prefix
                                                        // The first word from `from` on that is no flag, and its index.
    let subcommand = |from: usize| -> Option<(&str, usize)> {
        let at = (from..tokens.len()).find(|&i| !is_flag(tokens[i]))?;
        Some((tokens[at], at))
    };
    // The packages begin after the subcommand when it is one of `verbs`.
    let after = |from: usize, verbs: &[&str], eco: Ecosystem| {
        let (verb, at) = subcommand(from)?;
        verbs.contains(&verb).then_some((eco, at + 1))
    };
    match base {
        "pip" | "pip3" | "pipx" => after(1, &["install"], Ecosystem::Pypi),
        "python" | "python3" => {
            let m = tokens.windows(2).position(|pair| pair == ["-m", "pip"])?;
            after(m + 2, &["install"], Ecosystem::Pypi)
        }
        "uv" => {
            let (verb, at) = subcommand(1)?;
            match verb {
                "add" => Some((Ecosystem::Pypi, at + 1)),
                "pip" => after(at + 1, &["install"], Ecosystem::Pypi),
                _ => None,
            }
        }
        "poetry" | "pdm" => after(1, &["add"], Ecosystem::Pypi),
        "npm" => after(1, &["install", "i", "add"], Ecosystem::Npm),
        "pnpm" => after(1, &["add", "install", "i"], Ecosystem::Npm),
        "yarn" => after(1, &["add"], Ecosystem::Npm),
        "cargo" => after(1, &["add", "install"], Ecosystem::Crates),
        _ => None,
    }
}

/// File name endings of a wheel or an archive: a file to install, not a name.
const ARCHIVE_ENDINGS: [&str; 9] = [
    ".whl", ".tar.gz", ".tgz", ".tar.bz2", ".tar.xz", ".tar", ".zip", ".egg", ".gz",
];

/// Schemes of a URL or a version-control reference.
const LOCATION_PREFIXES: [&str; 6] = ["git+", "hg+", "svn+", "bzr+", "file:", "github:"];

/// Names an environment marker starts with (`python_version < "3.9"`), which
/// a word of a requirement may be on its own.
const MARKER_NAMES: [&str; 12] = [
    "python_version",
    "python_full_version",
    "os_name",
    "sys_platform",
    "platform_system",
    "platform_machine",
    "platform_release",
    "platform_version",
    "platform_python_implementation",
    "implementation_name",
    "implementation_version",
    "extra",
];

/// Whether `word` names somewhere to install from rather than a registry
/// package: a path (relative, absolute or home), a wheel or an archive, a URL
/// or a version-control reference.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_location(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    word.starts_with(['.', '/', '~'])
        || word.contains("://")
        || word.contains('\\')
        || LOCATION_PREFIXES.iter().any(|p| lower.starts_with(p))
        || ARCHIVE_ENDINGS.iter().any(|e| lower.ends_with(e))
}

/// Whether `name` can be a package name: letters, digits, `.`, `_` and `-`,
/// starting with a letter or a digit, and not only digits and dots (`2`, a
/// version, a number a flag took).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_plain_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !name.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Extract a bare package name from an install word, stripping version specs
/// and extras (`foo==1`, `foo@1`, `foo[extra]`, `pkg>=1`, `foo; python_version
/// < "3"`). Returns `None` for anything that isn't a plain registry name:
/// paths, URLs, git sources, wheels, a number, an environment marker, an empty
/// word, a word with a variable or a glob in it.
fn extract_name(word: &str) -> Option<String> {
    let word = word.trim();
    if word.is_empty() || word.starts_with(';') || is_location(word) {
        return None;
    }
    // npm scoped package `@scope/name[@version]`: keep `@scope/name`.
    if let Some(rest) = word.strip_prefix('@') {
        let scope_name = rest.split_once('@').map_or(rest, |(n, _ver)| n);
        let (scope, name) = scope_name.split_once('/')?;
        return (is_plain_name(scope) && is_plain_name(name)).then(|| format!("@{scope_name}"));
    }
    // Plain name: cut at the first version/extra/marker delimiter.
    let end = word
        .find(['=', '<', '>', '~', '!', '@', '[', ';', ' ', '(', ','])
        .unwrap_or(word.len());
    let name = &word[..end];
    (is_plain_name(name) && !MARKER_NAMES.contains(&name)).then(|| name.to_string())
}
