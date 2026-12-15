//! The install gate abstains where a private index may be in play: a package
//! that is not on the public registry may be on one the model's project is set
//! to use, which is not ours to check. The environment lulu runs in and the
//! project's and the user's config files are looked at before any lookup, and
//! only when a command names a package to look up.

use std::ffi::OsStr;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::install::Ecosystem;

/// The most bytes of a config file that are read: the settings that name an
/// index come first or not at all in a file this small.
const CONFIG_READ_BYTES: u64 = 64 * 1024;

/// The longest the config files of one ecosystem may take to read. A file that
/// blocks (a pipe, a device) is not waited for: after this the ecosystem is
/// taken for private, and no lookup is made.
pub(crate) const CONFIG_READ_LIMIT: Duration = Duration::from_secs(2);

/// Variables that name a config file of the tools, which may set an index or a
/// registry: matched whole, in any letter case.
const CONFIG_FILE_VARIABLES: [&str; 4] = [
    "PIP_CONFIG_FILE",
    "UV_CONFIG_FILE",
    "NPM_CONFIG_USERCONFIG",
    "NPM_CONFIG_GLOBALCONFIG",
];

/// Whether the variable `name` (any letter case) names an index, a registry, a
/// place to find links or a config file of the tools: what a private index is
/// set with, or may be set in.
pub(crate) fn names_an_index(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["INDEX", "REGISTRY", "FIND_LINKS"]
        .iter()
        .any(|part| upper.contains(part))
        || CONFIG_FILE_VARIABLES.contains(&upper.as_str())
}

/// The ecosystem whose tools read the variable `name`, by its prefix.
fn ecosystem_of_variable(name: &str) -> Option<Ecosystem> {
    let upper = name.to_ascii_uppercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| upper.starts_with(prefix));
    if starts(&["PIP_", "UV_", "POETRY_", "PDM_"]) {
        Some(Ecosystem::Pypi)
    } else if starts(&["NPM_", "YARN_", "PNPM_"]) {
        Some(Ecosystem::Npm)
    } else if starts(&["CARGO_"]) {
        Some(Ecosystem::Crates)
    } else {
        None
    }
}

/// The ecosystems for which the environment, given as the `names` of its
/// variables (`std::env::vars_os` gives them; a value is never needed), names
/// an index, a registry or a config file: a command of theirs installs from
/// somewhere that is not ours to check. A name that is not valid UTF-8 is not
/// one of those and is ignored (`std::env::vars` panics on it). Taking the
/// names as an iterator lets a test pass its own.
pub(crate) fn private_ecosystems_in<I, S>(names: I) -> Vec<Ecosystem>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut found = Vec::new();
    for name in names {
        let Some(name) = name.as_ref().to_str() else {
            continue;
        };
        if names_an_index(name) {
            if let Some(eco) = ecosystem_of_variable(name) {
                if !found.contains(&eco) {
                    found.push(eco);
                }
            }
        }
    }
    found
}

/// Where a command runs and where config files are: the shell's current
/// directory, the workspace roots, the home directory, the virtual environment
/// the process runs in and the system-wide config files. Each may be unknown
/// or empty.
#[derive(Debug, Clone, Default)]
pub(crate) struct Places {
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) home: Option<PathBuf>,
    /// The directory `VIRTUAL_ENV` names, whose `pip.conf` pip reads.
    pub(crate) virtual_env: Option<PathBuf>,
    /// System-wide config files of the `PyPI` tools (`/etc/pip.conf`): a list
    /// of paths so that a test can give its own.
    pub(crate) system_files: Vec<PathBuf>,
}

impl Places {
    /// The current directory and each workspace root.
    fn project_dirs(&self) -> impl Iterator<Item = &Path> {
        self.cwd.iter().chain(&self.roots).map(PathBuf::as_path)
    }
}

/// The system-wide config files the `PyPI` tools read.
pub(crate) fn system_config_files() -> Vec<PathBuf> {
    vec![PathBuf::from("/etc/pip.conf")]
}

/// The first [`CONFIG_READ_BYTES`] of `path` in lower case. `None` for what is
/// no match: a file that is not there or cannot be read, and anything that is
/// not a regular file (a pipe or a device would block, a folder has no text),
/// checked before the file is opened and again on the handle.
fn head_of(path: &Path) -> Option<String> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(CONFIG_READ_BYTES).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).to_ascii_lowercase())
}

/// Whether the text of an `.npmrc` (lower case) sets a registry that is not
/// npm's: a line, with its spaces taken out and not a comment (`#`, `;`), that
/// holds `registry=` and not `registry.npmjs.org`. The line every logged-in
/// user has (`//registry.npmjs.org/:_authToken=…`) and a registry that is
/// npm's own are not a private one.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn npmrc_sets_a_private_registry(text: &str) -> bool {
    text.lines().any(|line| {
        let line: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        !line.starts_with(['#', ';'])
            && line.contains("registry=")
            && !line.contains("registry.npmjs.org")
    })
}

/// Whether any of `files` holds any of `needles` (lower case).
fn any_file_holds(files: &[PathBuf], needles: &[&str]) -> bool {
    files
        .iter()
        .any(|file| head_of(file).is_some_and(|text| needles.iter().any(|n| text.contains(n))))
}

/// Whether a config file in `places` sets a private index or registry for the
/// `eco` tools:
///
/// - npm, yarn, pnpm: a `.npmrc` in the current directory, a workspace root or
///   home with a line that sets a registry other than npm's
///   ([`npmrc_sets_a_private_registry`]), or a `.yarnrc.yml` there that holds
///   `npmregistryserver`;
/// - `PyPI` (pip, uv, poetry, pdm): a `pyproject.toml` in the current
///   directory or a workspace root that holds `tool.uv.index`,
///   `tool.poetry.source`, `tool.pdm.source` or `index-url`; a `uv.toml` or
///   `pip.conf` there, the `pip.conf` of the virtual environment,
///   `~/.config/pip/pip.conf`, `~/.pip/pip.conf`,
///   `~/Library/Application Support/pip/pip.conf`, `~/.config/uv/uv.toml` or a
///   system file (`/etc/pip.conf`) that holds `index`;
/// - crates.io: a `.cargo/config.toml` or the legacy `.cargo/config` in the
///   current directory, a workspace root or the home directory that holds
///   `[registries` or `[source`. A `.cargo/config.toml` in a folder above the
///   workspace is not seen.
///
/// Blocking: a few small reads. A file that cannot be read is no match.
pub(crate) fn config_names_a_private_registry(eco: Ecosystem, places: &Places) -> bool {
    let in_projects =
        |name: &str| -> Vec<PathBuf> { places.project_dirs().map(|dir| dir.join(name)).collect() };
    let in_home = |names: &[&str]| -> Vec<PathBuf> {
        places
            .home
            .iter()
            .flat_map(|home| names.iter().map(|name| home.join(name)))
            .collect()
    };
    match eco {
        Ecosystem::Npm => {
            let mut files = in_projects(".npmrc");
            files.extend(in_home(&[".npmrc"]));
            let mut yarn = in_projects(".yarnrc.yml");
            yarn.extend(in_home(&[".yarnrc.yml"]));
            files
                .iter()
                .any(|file| head_of(file).is_some_and(|text| npmrc_sets_a_private_registry(&text)))
                || any_file_holds(&yarn, &["npmregistryserver"])
        }
        Ecosystem::Pypi => {
            let mut index_files = in_projects("uv.toml");
            index_files.extend(in_projects("pip.conf"));
            index_files.extend(in_home(&[
                ".config/pip/pip.conf",
                ".pip/pip.conf",
                "Library/Application Support/pip/pip.conf",
                ".config/uv/uv.toml",
            ]));
            index_files.extend(places.virtual_env.iter().map(|dir| dir.join("pip.conf")));
            index_files.extend(places.system_files.iter().cloned());
            any_file_holds(
                &in_projects("pyproject.toml"),
                &[
                    "tool.uv.index",
                    "tool.poetry.source",
                    "tool.pdm.source",
                    "index-url",
                ],
            ) || any_file_holds(&index_files, &["index"])
        }
        Ecosystem::Crates => {
            let mut files = in_projects(".cargo/config.toml");
            files.extend(in_projects(".cargo/config"));
            files.extend(in_home(&[".cargo/config.toml", ".cargo/config"]));
            any_file_holds(&files, &["[registries", "[source"])
        }
    }
}

/// Run `read`, a blocking check of config files, for at most `limit`. A read
/// that has not finished by then, or whose thread was lost, is taken as
/// naming a private registry: the check fails open, and nothing is looked up.
pub(crate) async fn names_a_private_registry_within<F>(limit: Duration, read: F) -> bool
where
    F: FnOnce() -> bool + Send + 'static,
{
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(read)).await {
        Ok(Ok(named)) => named,
        Ok(Err(_)) | Err(_) => true,
    }
}
