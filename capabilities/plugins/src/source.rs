//! Where `lulu plugin add` takes a plugin from, and how it gets the folder:
//! a registry name, a folder on disk, or a git repository.
//!
//! Git is a child process ([`git_run`]) run with the user's own credentials;
//! nothing here links a git library. A folder is copied entry by entry and a
//! link inside it is refused, never followed: what lands in a plugin root is
//! regular files and folders only.

use std::path::{Component, Path, PathBuf};

use crate::manifest::valid_name;
use crate::trust::{MAX_HASHED_BYTES, MAX_HASHED_ENTRIES};

mod git_run;
pub(crate) use git_run::shown_address;
pub use git_run::{
    clone_shallow, clone_tag, fetch_commit, without_credentials, GitRules, Transport, CLONE_TIMEOUT,
};

/// The registry `lulu plugin add <name>` and `lulu plugin search` read when
/// `capabilities.plugins.configurations.registry` names none: a git repository holding an
/// `index.json` (see [`crate::registry`]).
pub const DEFAULT_REGISTRY: &str = "https://github.com/camiloazula/lulu-coding-agents-plugins.git";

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
    /// repository.
    pub fn parse(arg: &str) -> Result<Self, SourceError> {
        let arg = arg.trim();
        if arg.is_empty() {
            return Err(SourceError::Unnamed);
        }
        let (head, fragment) = match arg.split_once('#') {
            Some((head, fragment)) => (head, Some(fragment)),
            None => (arg, None),
        };
        if head.is_empty() {
            return Err(SourceError::NoAddress);
        }
        let git_like = head.contains("://") || scp_like(head);
        if !git_like {
            if let Some((name, tag)) = bare_name(head) {
                if fragment.is_some() {
                    return Err(SourceError::NameWithFragment {
                        name: name.to_owned(),
                    });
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
            return Err(SourceError::AddressDash);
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
fn split_fragment(fragment: &str) -> Result<(Option<String>, Option<&str>), SourceError> {
    let (dir, tag) = match fragment.split_once('@') {
        Some((dir, "")) => {
            return Err(SourceError::NoTag {
                dir: dir.to_owned(),
            });
        }
        Some((dir, tag)) => (dir, Some(tag)),
        None => (fragment, None),
    };
    if dir.is_empty() {
        return Ok((None, tag));
    }
    if !plain_subdir(dir) {
        return Err(SourceError::NotInside {
            dir: dir.to_owned(),
        });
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

/// The most a Git LFS pointer file holds.
const MAX_LFS_POINTER_BYTES: u64 = 1024;

/// Whether the file at `path`, of `size` bytes, is what Git LFS leaves in a
/// file's place when it did not fetch it.
fn is_lfs_pointer(path: &Path, size: u64) -> bool {
    size <= MAX_LFS_POINTER_BYTES
        && std::fs::read(path).is_ok_and(|bytes| {
            let text = String::from_utf8_lossy(&bytes);
            text.starts_with("version https://git-lfs.github.com/spec/")
                && text.contains("\noid sha256:")
                && text.contains("\nsize ")
        })
}

/// Copy the folder `from` to `to` (which must not exist): regular files and
/// folders only, each file keeping its permissions. A link, anywhere inside,
/// refuses the copy, and so does a Git LFS pointer in a file's place; the top-level `.git` folder is left out; at most as many
/// entries and bytes as a plugin may be hashed over.
///
/// # Errors
///
/// A link, an LFS pointer or another kind of entry is inside, the folder is
/// too large, or a copy failed.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), SourceError> {
    let mut budget = CopyLimits {
        entries: MAX_HASHED_ENTRIES,
        bytes: MAX_HASHED_BYTES,
    };
    copy_dir(from, to, Path::new(""), &mut budget)
}

struct CopyLimits {
    entries: usize,
    bytes: u64,
}

fn copy_dir(
    from: &Path,
    to: &Path,
    relative: &Path,
    budget: &mut CopyLimits,
) -> Result<(), SourceError> {
    std::fs::create_dir(to).map_err(|error| SourceError::Create {
        path: to.to_path_buf(),
        error,
    })?;
    let mut names: Vec<_> = std::fs::read_dir(from)
        .map_err(|error| SourceError::ReadFolder {
            path: from.to_path_buf(),
            error,
        })?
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
            .ok_or(SourceError::TooManyEntries)?;
        let source = from.join(&name);
        let target = to.join(&name);
        let metadata =
            std::fs::symlink_metadata(&source).map_err(|error| SourceError::ReadEntry {
                path: shown.clone(),
                error,
            })?;
        let kind = metadata.file_type();
        if kind.is_symlink() {
            return Err(SourceError::Link { path: shown });
        } else if kind.is_dir() {
            copy_dir(&source, &target, &shown, budget)?;
        } else if kind.is_file() {
            if is_lfs_pointer(&source, metadata.len()) {
                return Err(SourceError::LfsPointer { path: shown });
            }
            budget.bytes = budget
                .bytes
                .checked_sub(metadata.len())
                .ok_or(SourceError::TooLarge)?;
            std::fs::copy(&source, &target).map_err(|error| SourceError::Copy {
                path: shown.clone(),
                error,
            })?;
        } else {
            return Err(SourceError::NotFileOrFolder { path: shown });
        }
    }
    Ok(())
}

/// Why a plugin's source cannot be read, or its folder cannot be got: the
/// argument of `lulu plugin add`, a `git clone`, a copy of a folder. What a
/// person reads is its `Display`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SourceError {
    #[error("name a plugin: a registry name, a folder or a git address")]
    Unnamed,
    #[error("the address before `#` is empty")]
    NoAddress,
    #[error(
        "`{name}` is a registry name and takes no `#`; write ./{name}#... for a repository in the current folder"
    )]
    NameWithFragment { name: String },
    #[error("an address may not start with `-`")]
    AddressDash,
    #[error("`#{dir}@` names no tag after the `@`")]
    NoTag { dir: String },
    #[error(
        "`#{dir}` must be a folder inside the repository, written without `..` or a leading `/`"
    )]
    NotInside { dir: String },
    #[error("an address or a tag may not start with `-`")]
    CloneDash,
    #[error(
        "git did not finish cloning {url}{} within {seconds} s, so it was stopped",
        at(.git_ref.as_deref())
    )]
    CloneTimedOut {
        url: String,
        git_ref: Option<String>,
        seconds: u64,
    },
    #[error("git is not installed or not on PATH")]
    GitMissing,
    #[error("git could not start: {error}")]
    GitStart { error: std::io::Error },
    /// `said` is the last line git wrote to stderr, cut to 300 characters.
    #[error("git could not clone {url}{}: {said}", at(.git_ref.as_deref()))]
    Clone {
        url: String,
        git_ref: Option<String>,
        said: String,
    },
    #[error("git could not fetch commit {commit} from {url}: {said}")]
    Fetch {
        url: String,
        commit: String,
        said: String,
    },
    #[error(
        "git did not finish fetching commit {commit} from {url} within {seconds} s, so it was \
         stopped"
    )]
    FetchTimedOut {
        url: String,
        commit: String,
        seconds: u64,
    },
    #[error("{url} gave commit {got} when {asked} was asked for, so nothing was installed")]
    WrongCommit {
        url: String,
        asked: String,
        got: String,
    },
    #[error("git cannot say which commit was fetched: {said}")]
    NoHead { said: String },
    #[error("cannot create {}: {error}", .path.display())]
    Create {
        path: PathBuf,
        error: std::io::Error,
    },
    /// The folder copied from cannot be listed.
    #[error("cannot read {}: {error}", .path.display())]
    ReadFolder {
        path: PathBuf,
        error: std::io::Error,
    },
    /// An entry inside it, at `path` from the top, cannot be looked at.
    #[error("cannot read {}: {error}", .path.display())]
    ReadEntry {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("the plugin holds more than {} entries", MAX_HASHED_ENTRIES)]
    TooManyEntries,
    #[error(
        "{} is a link: a plugin holds no links, so nothing was installed",
        .path.display()
    )]
    Link { path: PathBuf },
    #[error("the plugin holds more than {} MiB", MAX_HASHED_BYTES >> 20)]
    TooLarge,
    #[error(
        "{} is a Git LFS pointer, not the file itself: lulu fetches no LFS files, so nothing was \
         installed",
        .path.display()
    )]
    LfsPointer { path: PathBuf },
    #[error("cannot copy {}: {error}", .path.display())]
    Copy {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error(
        "{} is neither a file nor a folder, so nothing was installed",
        .path.display()
    )]
    NotFileOrFolder { path: PathBuf },
}

/// ` at <tag>` after a clone's address when a tag was asked for.
fn at(git_ref: Option<&str>) -> String {
    git_ref.map_or_else(String::new, |name| format!(" at {name}"))
}

#[cfg(test)]
mod tests;
