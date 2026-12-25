//! Git as a child process: which transport an address uses, what git may do
//! while it fetches, a shallow clone, and the fetch of one commit.
//!
//! Git runs with the user's own credentials (`HOME`, the SSH agent and
//! credential helpers are left as they are) and is narrowed to what a fetch
//! needs: only the transports of the [`GitRules`] given (never `ext::` or
//! `fd::`, and a redirect to another transport is refused with them), no
//! submodule, no hook (the user's own `core.hooksPath` and templates
//! included), no `fsmonitor` program, no line-ending conversion, no large
//! file download, no prompt for a user name or password
//! (`GIT_TERMINAL_PROMPT=0`; a credential helper still answers), no `GIT_DIR`
//! or `GIT_WORK_TREE` of the caller's, and `--` before the address.

use std::io::Read;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use capabilities_core::program_path::no_window;

use super::SourceError;
use crate::sheet::one_line;

/// How long one fetch may take before git is stopped, so a fetch that hangs
/// (a server that never answers, a prompt nobody sees) cannot hang
/// `lulu plugin add` or `search`.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(180);

/// The most of git's output kept, on each stream.
const MAX_GIT_OUTPUT: u64 = 64 * 1024;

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

/// How git reaches an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Https,
    /// `ssh://`, `git+ssh://`, or the short form `user@host:path`.
    Ssh,
    /// A folder on this machine, with or without `file://`.
    File,
    /// `git://`, which checks nothing.
    Git,
    /// `http://`, which checks nothing.
    Http,
    /// Anything else: a remote helper (`ext::`) or a scheme lulu does not
    /// know.
    Other,
}

impl Transport {
    /// The transport `address` is fetched over.
    #[must_use]
    pub fn of(address: &str) -> Self {
        if address.contains("::") {
            return Self::Other;
        }
        if let Some((scheme, _)) = address.split_once("://") {
            return match scheme {
                "https" => Self::Https,
                "http" => Self::Http,
                "ssh" | "git+ssh" | "ssh+git" => Self::Ssh,
                "file" => Self::File,
                "git" => Self::Git,
                _ => Self::Other,
            };
        }
        // Git reads `host:path` as ssh when the colon comes before any slash,
        // with a user name or without; a drive letter is no host.
        match address.split_once(':') {
            Some((host, path)) if !host.contains(['/', '\\']) && !is_drive(host, path) => Self::Ssh,
            _ => Self::File,
        }
    }

    /// The word for it, as a refusal or a warning says it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Https => "https",
            Self::Ssh => "ssh",
            Self::File => "file",
            Self::Git => "git",
            Self::Http => "http",
            Self::Other => "an unknown transport",
        }
    }

    /// Whether what arrives over it comes from where the address says: the
    /// host is checked, or nothing leaves this machine.
    #[must_use]
    pub const fn authenticated(self) -> bool {
        matches!(self, Self::Https | Self::Ssh | Self::File)
    }
}

/// Whether `host:path` is a Windows path (`C:\repo`, `C:/repo`).
fn is_drive(host: &str, path: &str) -> bool {
    host.len() == 1
        && host.chars().all(|ch| ch.is_ascii_alphabetic())
        && path.starts_with(['/', '\\'])
}

/// Which transports git may use for one fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitRules {
    /// `GIT_ALLOW_PROTOCOL`.
    protocols: &'static str,
}

impl GitRules {
    /// For an address the user typed or configured: every transport but the
    /// ones that run a command.
    pub const TYPED: Self = Self {
        protocols: "file:git:http:https:ssh",
    };
    /// For a repository a registry's index names: an authenticated host.
    pub const LISTED: Self = Self {
        protocols: "https:ssh",
    };
    /// For a repository named by the index of a registry on this machine,
    /// which may also be on this machine.
    pub const LISTED_LOCAL: Self = Self {
        protocols: "file:https:ssh",
    };
}

/// `address` without the user name and password or token in it, for what is
/// shown or kept.
#[must_use]
pub fn without_credentials(address: &str) -> String {
    if let Some((scheme, rest)) = address.split_once("://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        return format!("{scheme}://{host}{tail}");
    }
    // `user@host:path` names a user and no secret; with a `:` before the `@`
    // there is a password.
    match address.split_once('@') {
        Some((user, rest)) if user.contains(':') && !user.contains(['/', '\\']) => rest.to_owned(),
        _ => address.to_owned(),
    }
}

/// An address as a message shows it.
pub(crate) fn shown_address(address: &str) -> String {
    one_line(&without_credentials(address))
}

/// Clone `url` (at `git_ref`, when given) into `dest`, one commit deep, under
/// `rules`, and return the commit that is checked out. A clone that runs past
/// [`CLONE_TIMEOUT`] is stopped. This blocks while git runs.
///
/// # Errors
///
/// Git is missing, refused, or too slow; its last words are part of the
/// error.
pub fn clone_shallow(
    url: &str,
    git_ref: Option<&str>,
    dest: &Path,
    rules: GitRules,
) -> Result<String, SourceError> {
    if url.starts_with('-') || git_ref.is_some_and(|name| name.starts_with('-')) {
        return Err(SourceError::CloneDash);
    }
    let deadline = Instant::now() + CLONE_TIMEOUT;
    let mut command = git(rules);
    command.args([
        "clone",
        "--quiet",
        "--template=",
        "--depth",
        "1",
        "--no-recurse-submodules",
    ]);
    if let Some(name) = git_ref {
        command.args(["--branch", name]);
    }
    command.arg("--").arg(url).arg(dest);
    let done = finish(command, deadline)?.ok_or_else(|| SourceError::CloneTimedOut {
        url: shown_address(url),
        git_ref: git_ref.map(one_line),
        seconds: CLONE_TIMEOUT.as_secs(),
    })?;
    if !done.status.success() {
        return Err(SourceError::Clone {
            url: shown_address(url),
            git_ref: git_ref.map(one_line),
            said: done.last_words(url),
        });
    }
    head_of(dest, rules, deadline)
}

/// Fetch the one commit `commit` of `url` into `dest` (which must not exist)
/// under `rules`, and check it out. No branch and no tag is asked for, and
/// what is checked out must be `commit` itself. The whole fetch has
/// [`CLONE_TIMEOUT`]. This blocks while git runs.
///
/// # Errors
///
/// Git is missing, the repository does not give the commit, git was too slow,
/// or what arrived is another commit.
pub fn fetch_commit(
    url: &str,
    commit: &str,
    dest: &Path,
    rules: GitRules,
) -> Result<(), SourceError> {
    if url.starts_with('-') || commit.starts_with('-') {
        return Err(SourceError::CloneDash);
    }
    let deadline = Instant::now() + CLONE_TIMEOUT;
    let step = |command: Command| -> Result<(), SourceError> {
        let done = finish(command, deadline)?.ok_or_else(|| SourceError::FetchTimedOut {
            url: shown_address(url),
            commit: one_line(commit),
            seconds: CLONE_TIMEOUT.as_secs(),
        })?;
        if done.status.success() {
            return Ok(());
        }
        Err(SourceError::Fetch {
            url: shown_address(url),
            commit: one_line(commit),
            said: done.last_words(url),
        })
    };
    let mut init = git(rules);
    init.args(["init", "--quiet", "--template=", "--"])
        .arg(dest);
    step(init)?;
    // No `-C`: a relative `url` is read from where lulu runs, as a clone's is.
    let mut fetch = git(rules);
    fetch.arg("--git-dir").arg(dest.join(".git"));
    // Version 2 of the protocol gives a commit that is no branch's tip.
    fetch.args(["-c", "protocol.version=2"]);
    fetch.args([
        "fetch",
        "--quiet",
        "--depth",
        "1",
        "--no-tags",
        "--no-recurse-submodules",
        "--",
    ]);
    fetch.arg(url).arg(commit);
    step(fetch)?;
    let mut checkout = git(rules);
    checkout.arg("--git-dir").arg(dest.join(".git"));
    checkout.arg("--work-tree").arg(dest);
    checkout.args(["checkout", "--quiet", "--detach", "FETCH_HEAD"]);
    step(checkout)?;
    let got = head_of(dest, rules, deadline)?;
    if !got.eq_ignore_ascii_case(commit) {
        return Err(SourceError::WrongCommit {
            url: shown_address(url),
            asked: one_line(commit),
            got,
        });
    }
    Ok(())
}

/// The commit checked out in the clone at `dest`.
fn head_of(dest: &Path, rules: GitRules, deadline: Instant) -> Result<String, SourceError> {
    let mut command = git(rules);
    command.arg("--git-dir").arg(dest.join(".git"));
    command.args(["rev-parse", "--verify", "HEAD^{commit}"]);
    let done = finish(command, deadline)?.ok_or_else(|| SourceError::NoHead {
        said: "git did not answer in time".to_owned(),
    })?;
    let head = String::from_utf8_lossy(&done.stdout).trim().to_owned();
    if done.status.success() && !head.is_empty() {
        return Ok(head);
    }
    Err(SourceError::NoHead {
        said: done.last_words(""),
    })
}

/// A `git` command narrowed as the module says.
fn git(rules: GitRules) -> Command {
    let mut command = Command::new("git");
    no_window(&mut command);
    command.args([
        "-c",
        "advice.detachedHead=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "core.autocrlf=false",
    ]);
    command
        .env("GIT_ALLOW_PROTOCOL", rules.protocols)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    for name in GIT_PLACE_VARS {
        command.env_remove(name);
    }
    command
}

/// What a finished program left.
struct GitOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl GitOutput {
    /// The last line written to stderr, as a message shows it: without the
    /// credentials of `url`, cut to 300 characters.
    fn last_words(&self, url: &str) -> String {
        let mut said = String::from_utf8_lossy(&self.stderr).into_owned();
        if !url.is_empty() {
            said = said.replace(url, &without_credentials(url));
        }
        let last = said
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no reason given");
        one_line(last.trim()).chars().take(300).collect()
    }
}

/// Run `command` until `deadline`: `Ok(None)` when it was stopped there.
fn finish(command: Command, deadline: Instant) -> Result<Option<GitOutput>, SourceError> {
    let limit = deadline.saturating_duration_since(Instant::now());
    output_within(command, limit).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            SourceError::GitMissing
        } else {
            SourceError::GitStart { error }
        }
    })
}

/// Run `command` with stdin closed and its output kept (at most
/// [`MAX_GIT_OUTPUT`] bytes of each stream, the rest drained), and stop it
/// after `limit`: `Ok(None)` then. A program git started that still holds a
/// stream open (an ssh connection kept for reuse) is not waited on for more
/// than a moment.
fn output_within(mut command: Command, limit: Duration) -> std::io::Result<Option<GitOutput>> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let stdout = child.stdout.take().map(kept);
    let stderr = child.stderr.take().map(kept);
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            let read = |stream: Option<Receiver<Vec<u8>>>| {
                stream
                    .and_then(|bytes| bytes.recv_timeout(Duration::from_secs(2)).ok())
                    .unwrap_or_default()
            };
            return Ok(Some(GitOutput {
                status,
                stdout: read(stdout),
                stderr: read(stderr),
            }));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Read `pipe` on a thread of its own, keeping its start.
fn kept(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut pipe).take(MAX_GIT_OUTPUT).read_to_end(&mut bytes);
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        let _ = sender.send(bytes);
    });
    receiver
}

#[cfg(test)]
mod tests;
