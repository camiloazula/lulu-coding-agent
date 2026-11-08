//! Where `lulu plugin add` takes a plugin from, and how it gets the folder:
//! a registry name, a folder on disk, or a git repository.
//!
//! Git is a child process (`git clone --depth 1`) run with the user's own
//! credentials; nothing here links a git library. A folder is copied entry by
//! entry and a link inside it is refused, never followed: what lands in a
//! plugin root is regular files and folders only.

use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::manifest::valid_name;
use crate::trust::{MAX_HASHED_BYTES, MAX_HASHED_ENTRIES};

/// How long one `git clone` may take before it is stopped, so a fetch that
/// hangs (a server that never answers, a prompt nobody sees) cannot hang
/// `lulu plugin add` or `search`.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(180);

/// The most of git's stderr kept for the error message.
const MAX_GIT_STDERR: u64 = 64 * 1024;

/// The caller's git variables that would point a clone at another
/// repository, work tree or object store than the fresh one.
const GIT_PLACE_VARS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
];

/// The registry `lulu plugin add <name>` and `lulu plugin search` read when
/// `capabilities.plugins.configurations.registry` names none: a git repository holding an
/// `index.json` (see [`crate::registry`]).
pub const DEFAULT_REGISTRY: &str = "https://github.com/camiloazula/lulu-coding-agents-plugins.git";

/// The transports `git` may use for a plugin's address. `ext::` (which runs a
/// command) and `fd::` are not among them. `file` is: a local repository is a
/// source the user names (`/path/repo#plugin`), and a registry the user chose
/// may point an entry at one on the same machine.
const GIT_PROTOCOLS: &str = "file:git:http:https:ssh";

/// What the user named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A bare name, looked up in the registry's `index.json`. `tag` is the
    /// text after `@`, as written.
    Name { name: String, tag: Option<String> },
    /// A folder to copy.
    Path(PathBuf),
    /// A git repository, cloned shallowly. `subdir` is the plugin's folder in
    /// it (the repository's root when there is none) and `git_ref` the tag to
    /// check out (the default branch when there is none).
    Git {
        url: String,
        subdir: Option<String>,
        git_ref: Option<String>,
    },
}

impl Source {
    /// Read the argument of `lulu plugin add`:
    ///
    /// - `scheme://…`, `git@host:path` and anything with a `#fragment` is a
    ///   git repository (a local folder with a fragment is cloned, not
    ///   copied); the fragment is `<plugin>[@<tag>]`.
    /// - a bare name (`lulu-chrome`, `lulu-chrome@0.2.0`) is the registry's.
    /// - anything else is a folder.
    ///
    /// `@<tag>` names the plugin's release tag, `<plugin>/v<tag>` (a leading
    /// `v` in the tag is dropped); a tag with a `/` in it is a whole tag name
    /// and used as written.
    ///
    /// # Errors
    ///
    /// The argument is empty or its fragment is not a folder inside the
    /// repository; in words to show.
    pub fn parse(arg: &str) -> Result<Self, String> {
        let arg = arg.trim();
        if arg.is_empty() {
            return Err("name a plugin: a registry name, a folder or a git address".to_owned());
        }
        let (head, fragment) = match arg.split_once('#') {
            Some((head, fragment)) => (head, Some(fragment)),
            None => (arg, None),
        };
        if head.is_empty() {
            return Err("the address before `#` is empty".to_owned());
        }
        let git_like = head.contains("://") || scp_like(head);
        if !git_like {
            if let Some((name, tag)) = bare_name(head) {
                if fragment.is_some() {
                    return Err(format!(
                        "`{name}` is a registry name and takes no `#`; write ./{name}#... for a repository in the current folder"
                    ));
                }
                return Ok(Self::Name {
                    name: name.to_owned(),
                    tag: tag.map(str::to_owned),
                });
            }
        }
        if !git_like && fragment.is_none() {
            return Ok(Self::Path(PathBuf::from(head)));
        }
        if head.starts_with('-') {
            return Err("an address may not start with `-`".to_owned());
        }
        let (subdir, tag) = split_fragment(fragment.unwrap_or_default())?;
        let git_ref = tag.map(|tag| {
            let plugin = subdir
                .as_deref()
                .and_then(|dir| Path::new(dir).file_name())
                .and_then(|last| last.to_str());
            release_ref(plugin, tag)
        });
        Ok(Self::Git {
            url: head.to_owned(),
            subdir,
            git_ref,
        })
    }
}

/// `user@host:path`, git's short form for ssh.
fn scp_like(text: &str) -> bool {
    match (text.find('@'), text.find(':'), text.find('/')) {
        (Some(at), Some(colon), slash) => at < colon && slash.is_none_or(|slash| colon < slash),
        _ => false,
    }
}

/// `name` or `name@tag` where `name` follows the plugin name rule.
fn bare_name(text: &str) -> Option<(&str, Option<&str>)> {
    let (name, tag) = match text.split_once('@') {
        Some((name, tag)) => (name, Some(tag)),
        None => (text, None),
    };
    (valid_name(name) && tag.is_none_or(|tag| !tag.is_empty())).then_some((name, tag))
}

/// The fragment `<plugin>[@<tag>]`: the plugin's folder (a relative path of
/// plain names) and the tag, as written.
fn split_fragment(fragment: &str) -> Result<(Option<String>, Option<&str>), String> {
    let (dir, tag) = match fragment.split_once('@') {
        Some((dir, "")) => {
            return Err(format!("`#{dir}@` names no tag after the `@`"));
        }
        Some((dir, tag)) => (dir, Some(tag)),
        None => (fragment, None),
    };
    if dir.is_empty() {
        return Ok((None, tag));
    }
    if !plain_subdir(dir) {
        return Err(format!(
            "`#{dir}` must be a folder inside the repository, written without `..` or a leading `/`"
        ));
    }
    Ok((Some(dir.trim_end_matches('/').to_owned()), tag))
}

/// Whether `dir` is a folder inside a repository: a relative path of plain
/// names, with no `..`, no leading `/` and no backslash.
#[must_use]
pub fn plain_subdir(dir: &str) -> bool {
    !dir.is_empty()
        && !dir.contains('\\')
        && Path::new(dir)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// The git tag of a plugin's release: `<plugin>/v<tag>`. A tag that holds a
/// `/` is a whole tag name, and with no plugin to prefix it is used as given.
#[must_use]
pub fn release_ref(plugin: Option<&str>, tag: &str) -> String {
    match plugin {
        Some(plugin) if !tag.contains('/') => {
            format!("{plugin}/v{}", tag.strip_prefix('v').unwrap_or(tag))
        }
        _ => tag.to_owned(),
    }
}

/// The name a repository gives a plugin at its root: the last part of its
/// address without `.git`.
#[must_use]
pub fn repository_name(url: &str) -> Option<String> {
    let trimmed = url.trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_owned())
}

/// Clone `url` (at `git_ref`, when given) into `dest`, one commit deep, with
/// the user's own git and credentials (`HOME`, the SSH agent and credential
/// helpers are left as they are).
///
/// What the clone may do is narrowed: only the transports in
/// [`GIT_PROTOCOLS`] (never `ext::` or `fd::`), no submodule, no hook (the
/// user's own `core.hooksPath` included) and no `fsmonitor` program, no
/// prompt for a user name or password (`GIT_TERMINAL_PROMPT=0`; a credential
/// helper still answers), no `GIT_DIR` or `GIT_WORK_TREE` of the caller's,
/// and `--` before the address. A clone that runs past [`CLONE_TIMEOUT`] is
/// stopped. This blocks while git runs.
///
/// # Errors
///
/// Git is missing, refused, or too slow; its last words are part of the
/// message.
pub fn clone_shallow(url: &str, git_ref: Option<&str>, dest: &Path) -> Result<(), String> {
    let limit = CLONE_TIMEOUT;
    if url.starts_with('-') || git_ref.is_some_and(|name| name.starts_with('-')) {
        return Err("an address or a tag may not start with `-`".to_owned());
    }
    let mut command = Command::new("git");
    command.args([
        "-c",
        "advice.detachedHead=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "protocol.ext.allow=never",
        "clone",
        "--quiet",
        "--depth",
        "1",
        "--no-recurse-submodules",
    ]);
    if let Some(name) = git_ref {
        command.args(["--branch", name]);
    }
    command
        .arg("--")
        .arg(url)
        .arg(dest)
        .env("GIT_ALLOW_PROTOCOL", GIT_PROTOCOLS)
        .env("GIT_TERMINAL_PROMPT", "0");
    for name in GIT_PLACE_VARS {
        command.env_remove(name);
    }
    let at = git_ref.map_or_else(String::new, |name| format!(" at {name}"));
    let (status, said) = match output_within(command, limit) {
        Ok(Some(done)) => done,
        Ok(None) => {
            return Err(format!(
                "git did not finish cloning {url}{at} within {} s, so it was stopped",
                limit.as_secs()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("git is not installed or not on PATH".to_owned());
        }
        Err(error) => return Err(format!("git could not start: {error}")),
    };
    if status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&said);
    let last = said
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no reason given");
    Err(format!(
        "git could not clone {url}{at}: {}",
        last.trim().chars().take(300).collect::<String>()
    ))
}

/// Run `command` with stdin and stdout closed and stderr kept (at most
/// [`MAX_GIT_STDERR`] bytes, the rest drained), and stop it after `limit`:
/// `Ok(None)` then. A program git started that still holds stderr open (an
/// ssh connection kept for reuse) is not waited on for more than a moment.
fn output_within(
    mut command: Command,
    limit: Duration,
) -> std::io::Result<Option<(ExitStatus, Vec<u8>)>> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let (sender, said) = std::sync::mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = (&mut pipe).take(MAX_GIT_STDERR).read_to_end(&mut bytes);
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            let _ = sender.send(bytes);
        });
    }
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            let said = said
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_default();
            return Ok(Some((status, said)));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Copy the folder `from` to `to` (which must not exist): regular files and
/// folders only, each file keeping its permissions. A link, anywhere inside,
/// refuses the copy; the top-level `.git` folder is left out; at most as many
/// entries and bytes as a plugin may be hashed over.
///
/// # Errors
///
/// A link or another kind of entry is inside, the folder is too large, or a
/// copy failed; in words to show.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let mut budget = Budget {
        entries: MAX_HASHED_ENTRIES,
        bytes: MAX_HASHED_BYTES,
    };
    copy_dir(from, to, Path::new(""), &mut budget)
}

struct Budget {
    entries: usize,
    bytes: u64,
}

fn copy_dir(from: &Path, to: &Path, relative: &Path, budget: &mut Budget) -> Result<(), String> {
    std::fs::create_dir(to).map_err(|error| format!("cannot create {}: {error}", to.display()))?;
    let mut names: Vec<_> = std::fs::read_dir(from)
        .map_err(|error| format!("cannot read {}: {error}", from.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .collect();
    names.sort();
    for name in names {
        if relative.as_os_str().is_empty() && name == ".git" {
            continue;
        }
        let shown = relative.join(&name);
        budget.entries = budget
            .entries
            .checked_sub(1)
            .ok_or_else(|| format!("the plugin holds more than {MAX_HASHED_ENTRIES} entries"))?;
        let source = from.join(&name);
        let target = to.join(&name);
        let metadata = std::fs::symlink_metadata(&source)
            .map_err(|error| format!("cannot read {}: {error}", shown.display()))?;
        let kind = metadata.file_type();
        if kind.is_symlink() {
            return Err(format!(
                "{} is a link: a plugin holds no links, so nothing was installed",
                shown.display()
            ));
        } else if kind.is_dir() {
            copy_dir(&source, &target, &shown, budget)?;
        } else if kind.is_file() {
            budget.bytes = budget.bytes.checked_sub(metadata.len()).ok_or_else(|| {
                format!("the plugin holds more than {} MiB", MAX_HASHED_BYTES >> 20)
            })?;
            std::fs::copy(&source, &target)
                .map_err(|error| format!("cannot copy {}: {error}", shown.display()))?;
        } else {
            return Err(format!(
                "{} is neither a file nor a folder, so nothing was installed",
                shown.display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(url: &str, subdir: Option<&str>, git_ref: Option<&str>) -> Source {
        Source::Git {
            url: url.to_owned(),
            subdir: subdir.map(str::to_owned),
            git_ref: git_ref.map(str::to_owned),
        }
    }

    #[test]
    fn an_argument_is_a_name_a_folder_or_a_repository() {
        assert_eq!(
            Source::parse("lulu-chrome"),
            Ok(Source::Name {
                name: "lulu-chrome".into(),
                tag: None
            })
        );
        assert_eq!(
            Source::parse("lulu-chrome@0.2.0"),
            Ok(Source::Name {
                name: "lulu-chrome".into(),
                tag: Some("0.2.0".into())
            })
        );
        for path in [
            "./thing",
            "../thing",
            "/abs/thing",
            "dir/thing",
            "Thing",
            ".",
        ] {
            assert_eq!(Source::parse(path), Ok(Source::Path(PathBuf::from(path))));
        }
        assert_eq!(
            Source::parse("https://example.com/a/b.git"),
            Ok(git("https://example.com/a/b.git", None, None))
        );
        assert_eq!(
            Source::parse("git@example.com:a/b.git#plug@0.3.0"),
            Ok(git(
                "git@example.com:a/b.git",
                Some("plug"),
                Some("plug/v0.3.0")
            ))
        );
        // A local folder with a fragment is a repository to clone.
        assert_eq!(
            Source::parse("/tmp/repo#plugins/plug@v1.0.0"),
            Ok(git("/tmp/repo", Some("plugins/plug"), Some("plug/v1.0.0")))
        );
        // A whole tag name, and a tag with no plugin to prefix it.
        assert_eq!(
            Source::parse("/tmp/repo#plug@other/v2"),
            Ok(git("/tmp/repo", Some("plug"), Some("other/v2")))
        );
        assert_eq!(
            Source::parse("file:///tmp/repo#@v9"),
            Ok(git("file:///tmp/repo", None, Some("v9")))
        );
    }

    #[test]
    fn a_bad_argument_is_said_plainly() {
        for bad in [
            "",
            "   ",
            "#plug",
            "name#plug",
            "https://x/y.git#../up",
            "https://x/y.git#/abs",
            "https://x/y.git#plug@",
            "-oops#plug",
        ] {
            assert!(Source::parse(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn a_repository_names_its_root_plugin() {
        assert_eq!(
            repository_name("https://github.com/me/lulu-x.git").as_deref(),
            Some("lulu-x")
        );
        assert_eq!(
            repository_name("git@github.com:me/lulu-x").as_deref(),
            Some("lulu-x")
        );
        assert_eq!(repository_name("/tmp/a/lulu-x/").as_deref(), Some("lulu-x"));
        assert_eq!(repository_name("/"), None);
    }

    /// A program that does not end within the limit is stopped, and said so.
    #[cfg(unix)]
    #[test]
    fn a_run_past_its_limit_is_stopped() {
        let mut slow = Command::new("sleep");
        slow.arg("30");
        let started = Instant::now();
        assert!(output_within(slow, Duration::from_millis(200))
            .unwrap()
            .is_none());
        assert!(started.elapsed() < Duration::from_secs(10));
        let mut quick = Command::new("sh");
        quick.args(["-c", "echo said >&2; exit 3"]);
        let (status, said) = output_within(quick, Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(status.code(), Some(3));
        assert_eq!(said, b"said\n");
    }

    /// `ext::` runs a command and is no transport a plugin comes by; an
    /// address or a tag that git would read as an option is refused before
    /// git starts.
    #[test]
    fn a_clone_takes_no_command_transport_and_no_option() {
        let dir = tempfile::TempDir::new().unwrap();
        let marker = dir.path().join("ran");
        let address = format!("ext::sh -c touch% {}", marker.display());
        let error = clone_shallow(&address, None, &dir.path().join("clone")).unwrap_err();
        assert!(error.contains("not allowed"), "{error}");
        assert!(!marker.exists());
        for (url, tag) in [
            ("-uhack", None),
            ("https://x/y.git", Some("--upload-pack=x")),
        ] {
            let error = clone_shallow(url, tag, &dir.path().join("clone")).unwrap_err();
            assert!(error.contains("may not start with `-`"), "{error}");
        }
    }

    #[test]
    fn a_tag_is_the_plugins_release_tag() {
        assert_eq!(release_ref(Some("p"), "1.2.3"), "p/v1.2.3");
        assert_eq!(release_ref(Some("p"), "v1.2.3"), "p/v1.2.3");
        assert_eq!(release_ref(Some("p"), "q/v1"), "q/v1");
        assert_eq!(release_ref(None, "v1"), "v1");
    }
}
