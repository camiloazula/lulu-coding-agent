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

/// The fetch of one object of an address, which follows.
const FETCH_ONE: [&str; 7] = [
    "fetch",
    "--quiet",
    "--depth",
    "1",
    "--no-tags",
    "--no-recurse-submodules",
    "--",
];

/// How long git may take to say how it rewrites an address, which it does
/// without reaching it.
const REWRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// `address` as git will read it when it fetches into `dest`. The user's git
/// config may rewrite it (`url.insteadOf`), also for repositories in some
/// folders only (`includeIf "gitdir:"`), so git is asked from a fresh
/// repository beside `dest`: never from the current folder, whose own config
/// the fetch does not read. As it is when git cannot say.
fn rewritten(address: &str, dest: &Path) -> String {
    if address.starts_with('-') {
        return address.to_owned();
    }
    let beside = dest.with_extension("asked");
    // Only a folder made here is removed below.
    let made = beside
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::create_dir(&beside));
    if made.is_err() {
        return address.to_owned();
    }
    let rules = GitRules::of_transport(Transport::of(address));
    let deadline = Instant::now() + REWRITE_TIMEOUT;
    let mut init = git(rules);
    init.args(["init", "--quiet", "--template=", "--"])
        .arg(&beside);
    let mut ask = git(rules);
    ask.arg("--git-dir").arg(beside.join(".git"));
    ask.args(["ls-remote", "--get-url", "--"]).arg(address);
    let said = match finish(init, deadline) {
        Ok(Some(made)) if made.status.success() => match finish(ask, deadline) {
            Ok(Some(done)) if done.status.success() => {
                Some(String::from_utf8_lossy(&done.stdout).trim().to_owned())
            }
            _ => None,
        },
        _ => None,
    };
    let _ = std::fs::remove_dir_all(&beside);
    said.filter(|said| !said.is_empty())
        .unwrap_or_else(|| address.to_owned())
}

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
        if is_helper_address(address) {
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

/// Whether git reads `address` as `<helper>::<rest>` and runs
/// `git-remote-<helper>`: `::` directly after a leading name of a scheme's
/// characters. `::` anywhere else (`http://[::1]/x`, `/tmp/a::b`) is part of
/// the address.
fn is_helper_address(address: &str) -> bool {
    address
        .trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || "+-.".contains(ch))
        .starts_with("::")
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
    /// For an address the person gave, the transport git really uses for it.
    over: Option<Transport>,
}

impl GitRules {
    /// For an address the user typed or configured, fetched into `dest`: its
    /// own transport and no other, so that a checked host cannot send the
    /// fetch on to an unchecked one. An `http` address may be sent on to
    /// `https`. The user's git config may rewrite an address
    /// (`url.insteadOf`): it is the rewritten one's transport.
    #[must_use]
    pub fn typed(address: &str, dest: &Path) -> Self {
        let transport = Transport::of(&rewritten(address, dest));
        Self {
            over: Some(transport),
            ..Self::of_transport(transport)
        }
    }

    /// The transport git really uses for an address the person gave; `None`
    /// under rules that allow only checked ones.
    pub(crate) const fn over(self) -> Option<Transport> {
        self.over
    }

    /// For an address fetched over `transport`.
    pub(crate) const fn of_transport(transport: Transport) -> Self {
        let protocols = match transport {
            Transport::Https => "https",
            Transport::Ssh => "ssh",
            Transport::File => "file",
            Transport::Git => "git",
            Transport::Http => "http:https",
            Transport::Other => "https:ssh",
        };
        Self {
            protocols,
            over: None,
        }
    }

    /// For a repository a registry's index names: an authenticated host.
    pub const LISTED: Self = Self {
        protocols: "https:ssh",
        over: None,
    };
    /// For a repository named by the index of a registry on this machine,
    /// which may also be on this machine.
    pub const LISTED_LOCAL: Self = Self {
        protocols: "file:https:ssh",
        over: None,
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

/// The user name and password or token of `address`, when it holds any.
fn userinfo(address: &str) -> Option<&str> {
    if let Some((_, rest)) = address.split_once("://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        return rest[..end].rsplit_once('@').map(|(held, _)| held);
    }
    let (user, _) = address.split_once('@')?;
    (user.contains(':') && !user.contains(['/', '\\'])).then_some(user)
}

/// What of `url` must not be shown wherever it stands on its own: the user
/// info with a password, the password, and a user name long enough to be a
/// token, each also as it reads once decoded.
fn secrets_of(url: &str) -> Vec<String> {
    let Some(held) = userinfo(url) else {
        return Vec::new();
    };
    let found = match held.split_once(':') {
        Some((_, password)) => vec![held, password],
        // `git@host` names a user and no secret.
        None if held.len() >= 6 => vec![held],
        None => Vec::new(),
    };
    found
        .into_iter()
        .filter(|secret| secret.len() >= 4)
        .flat_map(|secret| [secret.to_owned(), percent_decoded(secret)])
        .collect()
}

/// `text` with each `%xx` as the byte it stands for.
fn percent_decoded(text: &str) -> String {
    let digit = |byte: u8| char::from(byte).to_digit(16);
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let escaped = match after {
            [high, low, ..] if first == b'%' => digit(*high).zip(digit(*low)),
            _ => None,
        };
        if let Some((high, low)) = escaped {
            bytes.push((high * 16 + low) as u8);
            rest = &after[2..];
        } else {
            bytes.push(first);
            rest = after;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// git's words with no user name, password or token in them. Git writes an
/// address back without its path (`could not read Password for
/// 'http://TOKEN@host'`), so every address in the words is cleaned, after the
/// credentials of `url` are.
fn without_secrets(said: &str, url: &str) -> String {
    let mut words = said.to_owned();
    if !url.is_empty() {
        words = words.replace(url, &without_credentials(url));
    }
    for secret in secrets_of(url) {
        words = words.replace(&secret, "…");
    }
    let mut clean = String::with_capacity(words.len());
    let mut rest = words.as_str();
    while let Some(at) = rest.find("://") {
        let (before, address) = rest.split_at(at + 3);
        clean.push_str(before);
        let end = address
            .find(|ch: char| ch.is_whitespace() || "/?#'\"".contains(ch))
            .unwrap_or(address.len());
        let (authority, after) = address.split_at(end);
        clean.push_str(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        rest = after;
    }
    clean.push_str(rest);
    clean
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
    let deadline = Instant::now() + CLONE_TIMEOUT;
    clone_into(url, git_ref, dest, rules, deadline)?;
    head_of(dest, rules, deadline)
}

/// [`clone_shallow`] of the tag `tag`, and never of a branch of the same name,
/// which `clone --branch` would take first. The repository is cloned, so that
/// git learns its object format, and `refs/tags/<tag>` is then fetched and
/// checked out; what its `HEAD` names, if anything, is not needed. Both have
/// [`CLONE_TIMEOUT`] between them.
///
/// # Errors
///
/// As [`clone_shallow`], and the repository has no such tag.
pub fn clone_tag(
    url: &str,
    tag: &str,
    dest: &Path,
    rules: GitRules,
) -> Result<String, SourceError> {
    if tag.starts_with('-') {
        return Err(SourceError::CloneDash);
    }
    let deadline = Instant::now() + CLONE_TIMEOUT;
    clone_into(url, None, dest, rules, deadline)?;
    let mut fetch = git(rules);
    fetch.arg("--git-dir").arg(dest.join(".git"));
    fetch
        .args(FETCH_ONE)
        .arg(url)
        .arg(format!("refs/tags/{tag}"));
    clone_step(fetch, url, Some(tag), deadline)?;
    let mut checkout = git(rules);
    checkout.arg("--git-dir").arg(dest.join(".git"));
    checkout.arg("--work-tree").arg(dest);
    checkout.args(["checkout", "--quiet", "--force", "--detach", "FETCH_HEAD"]);
    clone_step(checkout, url, Some(tag), deadline)?;
    head_of(dest, rules, deadline)
}

/// Run one step of a clone of `url`, as [`SourceError::Clone`] says when it
/// fails.
fn clone_step(
    command: Command,
    url: &str,
    git_ref: Option<&str>,
    deadline: Instant,
) -> Result<(), SourceError> {
    let done = finish(command, deadline)?.ok_or_else(|| SourceError::CloneTimedOut {
        url: shown_address(url),
        git_ref: git_ref.map(one_line),
        seconds: CLONE_TIMEOUT.as_secs(),
    })?;
    if done.status.success() {
        return Ok(());
    }
    Err(SourceError::Clone {
        url: shown_address(url),
        git_ref: git_ref.map(one_line),
        said: done.last_words(url),
    })
}

/// `git clone` of `url` into `dest`.
fn clone_into(
    url: &str,
    git_ref: Option<&str>,
    dest: &Path,
    rules: GitRules,
    deadline: Instant,
) -> Result<(), SourceError> {
    if url.starts_with('-') || git_ref.is_some_and(|name| name.starts_with('-')) {
        return Err(SourceError::CloneDash);
    }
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
    clone_step(command, url, git_ref, deadline)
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
    // A pin is a SHA-1 commit, whatever format the user's git makes by
    // default. The variable beats `init.defaultObjectFormat`, and a git too
    // old to know it makes SHA-1 only; `--object-format` would stop that one.
    init.env("GIT_DEFAULT_HASH", "sha1");
    init.args(["init", "--quiet", "--template=", "--"])
        .arg(dest);
    step(init)?;
    // No `-C`: a relative `url` is read from where lulu runs, as a clone's is.
    let mut fetch = git(rules);
    fetch.arg("--git-dir").arg(dest.join(".git"));
    // Version 2 of the protocol gives a commit that is no branch's tip.
    fetch.args(["-c", "protocol.version=2"]);
    fetch.args(FETCH_ONE);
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
    /// credentials of `url` or of any address, cut to 300 characters.
    fn last_words(&self, url: &str) -> String {
        let said = without_secrets(&String::from_utf8_lossy(&self.stderr), url);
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
