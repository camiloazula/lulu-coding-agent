//! What the walker and the workspace context need to know of a git
//! repository's layout: which repository a folder is in, whether a nested
//! folder is another checkout of it, and the two facts of `[core]` that say a
//! repository has no working tree of its own. Every read goes through this
//! module's no-follow helpers and is bounded; anything unreadable answers "not
//! known", which the callers treat as "not a worktree".

use std::io::Read as _;
use std::path::{Path, PathBuf};

use super::{metadata_nofollow, open_read_nofollow};

/// The most of a `.git` pointer or a `commondir` file that is read.
const POINTER_BYTES: u64 = 4096;

/// The most of a repository's `config` that is read.
const CONFIG_BYTES: u64 = 64 * 1024;

/// The text of the regular file at `path`, at most `limit` bytes. A symlink,
/// a FIFO, a folder or any read error is `None`: the file is checked as a
/// regular file before it is opened (a FIFO would block the open) and again on
/// the open handle.
fn read_regular_nofollow(path: &Path, limit: u64) -> Option<String> {
    if !metadata_nofollow(path, "git").ok()?.is_file() {
        return None;
    }
    let file = open_read_nofollow(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What a `.git` file names on its first line, `gitdir: <path>`, as written.
/// `None` when `.git` is not a regular file or does not read like that.
fn gitdir_target(dot_git: &Path) -> Option<PathBuf> {
    let text = read_regular_nofollow(dot_git, POINTER_BYTES)?;
    let target = Path::new(text.lines().next()?.trim().strip_prefix("gitdir:")?.trim());
    (!target.as_os_str().is_empty()).then(|| target.to_path_buf())
}

/// The folder a `.git` file names, a relative path resolved against the
/// folder holding the file.
fn gitdir_pointer(dot_git: &Path) -> Option<PathBuf> {
    let target = gitdir_target(dot_git)?;
    Some(match dot_git.parent() {
        Some(holder) if target.is_relative() => holder.join(target),
        _ => target,
    })
}

/// `path` with its `.` and `..` components folded away, without looking at the
/// file system.
fn fold(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut folded = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                folded.pop();
            }
            other => folded.push(other),
        }
    }
    folded
}

/// The common git directory of the repository a folder at `root` is in, or
/// `None` when a walk there should hide nothing: no repository, anything
/// unreadable, or a bare repository (it has no working tree, so what sits
/// beside its `worktrees` folder is not a duplicate of anything walked).
///
/// The nearest `.git` from `root` upwards (from its parent when `root` is a
/// file) decides. A folder is that repository's common git directory itself;
/// a `gitdir:` file names the git directory of a linked worktree, whose
/// `commondir` leads on to the common one, or of a submodule, a
/// `--separate-git-dir` checkout or a bare repository (`.git` holding
/// `gitdir: ./.bare`), which is its own. A bare one is `None` either way.
pub(super) fn common_git_dir(root: &Path) -> Option<PathBuf> {
    let root = dunce::canonicalize(root).ok()?;
    let start = if root.is_dir() {
        Some(root.as_path())
    } else {
        root.parent()
    };
    for holder in start?.ancestors() {
        let dot_git = holder.join(".git");
        match std::fs::symlink_metadata(&dot_git) {
            Ok(meta) if meta.is_dir() => {
                let common = dunce::canonicalize(&dot_git).ok()?;
                return (!git_core_config(&common).bare).then_some(common);
            }
            Ok(meta) if meta.is_file() => {
                let admin = dunce::canonicalize(&gitdir_pointer(&dot_git)?).ok()?;
                return match read_regular_nofollow(&admin.join("commondir"), POINTER_BYTES) {
                    Some(text) => {
                        let common = Path::new(text.lines().next()?.trim());
                        if common.as_os_str().is_empty() {
                            return None;
                        }
                        dunce::canonicalize(admin.join(common)).ok()
                    }
                    // No `commondir`: a submodule's or a separate git
                    // directory's own folder, which is also what a bare
                    // repository's `.git` file (`gitdir: ./.bare`) names.
                    None => (!git_core_config(&admin).bare).then_some(admin),
                };
            }
            Ok(_) => return None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

/// Whether a walk rooted at `root` lies below the top of a git working tree,
/// so that the ignore files between the two belong to it: `root` is a folder
/// with a `.git` (a folder, or the file of a linked worktree or a submodule)
/// or a `.jj` above it. The nearest one from `root` upwards decides, as for
/// [`common_git_dir`], and a bare repository counts like any other, since all
/// that matters is where git's own rules stop. A `root` that has one itself,
/// a file, or a folder with none above it is not below one.
///
/// What counts as a top is what the `ignore` crate counts under
/// `require_git(true)`: a `.git` or `.jj` that exists, a link followed. The
/// walk hands the crate this answer, so the two must agree (a dangling `.git`
/// link is no top for either).
pub(super) fn is_below_repository_top(root: &Path) -> bool {
    let Ok(root) = dunce::canonicalize(root) else {
        return false;
    };
    if !root.is_dir() {
        return false;
    }
    root.ancestors()
        .find(|holder| holder.join(".git").exists() || holder.join(".jj").exists())
        .is_some_and(|top| top != root)
}

/// Whether `dir` is a linked worktree of the repository whose (canonical)
/// common git directory is `common`, as `git worktree` itself would find it.
/// The checks run from the cheapest and safest:
///
/// 1. `dir/.git` is a regular file `gitdir: <G>`.
/// 2. Read lexically, with no access to `<G>`: it is
///    `<common>/worktrees/<name>`. A relative `<G>` is joined to the canonical
///    `dir` first; `.` and `..` are folded. A pointer anywhere else is not
///    resolved at all, so a `.git` file cannot make a walk touch a path of its
///    author's choosing.
/// 3. `<G>` exists, and canonically is still `<common>/worktrees/<name>`.
/// 4. Git's back-link: `<G>/gitdir` (first line; a relative path is relative
///    to `<G>`) names this `dir/.git`, compared canonically. A copied folder,
///    or a pointer forged at another worktree's admin folder, fails here.
///
/// A worktree moved by hand (git calls it prunable) fails the back-link and is
/// walked, as is one whose admin folder is gone.
pub(super) fn is_worktree_of(dir: &Path, common: &Path) -> bool {
    let dot_git = dir.join(".git");
    let Some(target) = gitdir_target(&dot_git) else {
        return false;
    };
    let worktrees = common.join("worktrees");
    let in_worktrees = |admin: &Path| {
        admin
            .strip_prefix(&worktrees)
            .is_ok_and(|name| name.components().count() == 1)
    };
    let lexical = if target.is_relative() {
        let Ok(dir) = dunce::canonicalize(dir) else {
            return false;
        };
        fold(&dir.join(&target))
    } else {
        fold(&target)
    };
    if !in_worktrees(&lexical) {
        return false;
    }
    let Ok(admin) = dunce::canonicalize(&lexical) else {
        return false;
    };
    if !in_worktrees(&admin) {
        return false;
    }
    let Some(back) = read_regular_nofollow(&admin.join("gitdir"), POINTER_BYTES) else {
        return false;
    };
    let Some(back) = back
        .lines()
        .next()
        .map(str::trim)
        .filter(|back| !back.is_empty())
    else {
        return false;
    };
    let back = admin.join(back);
    matches!(
        (dunce::canonicalize(&back), dunce::canonicalize(&dot_git)),
        (Ok(back), Ok(dot_git)) if back == dot_git
    )
}

/// The most of a repository's `worktrees` folder that is read: more entries
/// than any checkout holds, so a folder of thousands cannot stall a call.
const MAX_ADMIN_ENTRIES: usize = 512;

/// The linked worktrees a repository lists, read once: the candidates its
/// `worktrees` folder names (at most [`MAX_ADMIN_ENTRIES`] of them), each as
/// the folder its back-link gives. A caller that asks about several roots of
/// one repository (a shell line that names three folders) reads the list once
/// and filters it for each root ([`Self::below`]); nothing is verified until a
/// root asks, so a root with none below it costs a prefix test per candidate.
#[derive(Debug, Clone)]
pub struct LinkedWorktrees {
    common: PathBuf,
    /// Canonical folders, sorted; each still to be checked by
    /// [`is_worktree_of`].
    candidates: Vec<PathBuf>,
}

impl LinkedWorktrees {
    /// The list of the repository `root` is in, or `None` when a walk there
    /// hides nothing: no repository, a bare one, or a `worktrees` folder that
    /// cannot be read.
    #[must_use]
    pub fn of(root: &Path) -> Option<Self> {
        let common = common_git_dir(root)?;
        let admins = std::fs::read_dir(common.join("worktrees")).ok()?;
        let mut candidates: Vec<PathBuf> = Vec::new();
        for admin in admins.take(MAX_ADMIN_ENTRIES).flatten() {
            let Some(back) = read_regular_nofollow(&admin.path().join("gitdir"), POINTER_BYTES)
            else {
                continue;
            };
            let Some(back) = back
                .lines()
                .next()
                .map(str::trim)
                .filter(|line| !line.is_empty())
            else {
                continue;
            };
            let Some(dir) = admin.path().join(back).parent().map(fold) else {
                continue;
            };
            if let Ok(dir) = dunce::canonicalize(&dir) {
                candidates.push(dir);
            }
        }
        candidates.sort();
        Some(Self { common, candidates })
    }

    /// Whether `root` is in the repository this list was read from.
    #[must_use]
    pub fn serves(&self, root: &Path) -> bool {
        common_git_dir(root).is_some_and(|common| common == self.common)
    }

    /// The linked worktrees strictly below `root` (a canonical folder of this
    /// repository), the outermost of each, sorted: what a walk rooted there
    /// hides.
    #[must_use]
    pub fn below(&self, root: &Path) -> Vec<PathBuf> {
        let mut outermost: Vec<PathBuf> = Vec::new();
        for dir in &self.candidates {
            // Named below `root` as `root` is spelled: on Windows a folder
            // past the plain spelling's length is listed with `\\?\`.
            let Some(rest) = super::rest_under(dir, root) else {
                continue;
            };
            let listed = root.join(rest);
            if !rest.as_os_str().is_empty()
                && !outermost.iter().any(|outer| listed.starts_with(outer))
                && is_worktree_of(dir, &self.common)
            {
                outermost.push(listed);
            }
        }
        outermost
    }
}

/// The linked worktrees of the repository `root` is in that lie strictly
/// below `root`, the outermost of each, sorted: the folders a walk rooted at
/// `root` hides ([`is_worktree_of`]), so a caller that says "this folder holds
/// other checkouts" names what the walk leaves out. Absolute and canonical.
///
/// It reads the repository's `worktrees` folder (at most 512 entries, so with
/// more than that the answer is a subset of what the walk hides and a count of
/// it is a floor) and the back-link of each, never the folders below `root`,
/// and starts no process. A root in a bare repository, in no repository or in
/// a worktree folder that cannot be read has none; a root inside a worktree
/// has the worktrees below it, not the folder it is in (the opt-in is by
/// path).
#[must_use]
pub fn nested_worktrees(root: &Path) -> Vec<PathBuf> {
    let Ok(root) = dunce::canonicalize(root) else {
        return Vec::new();
    };
    LinkedWorktrees::of(&root).map_or_else(Vec::new, |list| list.below(&root))
}

/// What a repository's `config` says in its `[core]` section about having a
/// working tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GitCoreConfig {
    /// `bare` is true: `bare`, or `bare = true|yes|on|1` in any case.
    pub bare: bool,
    /// `worktree` is set: the working tree is somewhere other than beside the
    /// git directory.
    pub worktree: bool,
}

/// The facts of `[core]` that say whether the folder above `git_dir` is its
/// checkout, from `<git_dir>/config` and, when that sets
/// `[extensions] worktreeConfig` (git does so on the first sparse checkout,
/// moving `bare` and `worktree` out of `config`), `<git_dir>/config.worktree`,
/// whose values win. Section and key names are case-insensitive, `[core "x"]`
/// is not `[core]`, `#` and `;` start comments, a leading BOM is skipped, a
/// later `bare` overrides an earlier one, and includes are not followed. An
/// unreadable config is `bare = false, worktree = false`.
#[must_use]
pub fn git_core_config(git_dir: &Path) -> GitCoreConfig {
    let Some(text) = read_regular_nofollow(&git_dir.join("config"), CONFIG_BYTES) else {
        return GitCoreConfig::default();
    };
    let shared = parse_config(&text);
    let mut found = GitCoreConfig {
        bare: shared.bare.unwrap_or(false),
        worktree: shared.worktree,
    };
    if shared.worktree_config {
        if let Some(text) = read_regular_nofollow(&git_dir.join("config.worktree"), CONFIG_BYTES) {
            let own = parse_config(&text);
            found.bare = own.bare.unwrap_or(found.bare);
            found.worktree |= own.worktree;
        }
    }
    found
}

/// What one config file says of the keys that matter.
#[derive(Default)]
struct ParsedConfig {
    /// `core.bare`, when set.
    bare: Option<bool>,
    /// `core.worktree` is set.
    worktree: bool,
    /// `extensions.worktreeConfig` is true.
    worktree_config: bool,
}

/// Git's reading of a boolean: no value, or `true`, `yes`, `on`, `1`.
fn truthy(value: Option<&str>) -> bool {
    value.is_none_or(|value| {
        ["true", "yes", "on", "1"]
            .iter()
            .any(|truthy| value.eq_ignore_ascii_case(truthy))
    })
}

fn parse_config(text: &str) -> ParsedConfig {
    #[derive(PartialEq)]
    enum Section {
        Core,
        Extensions,
        Other,
    }
    let mut parsed = ParsedConfig::default();
    let mut section = Section::Other;
    for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        let mut rest = without_comment(line).trim();
        if let Some(header) = rest.strip_prefix('[') {
            let Some((name, after)) = header.split_once(']') else {
                section = Section::Other;
                continue;
            };
            section = if name.eq_ignore_ascii_case("core") {
                Section::Core
            } else if name.eq_ignore_ascii_case("extensions") {
                Section::Extensions
            } else {
                Section::Other
            };
            rest = after.trim();
        }
        if section == Section::Other || rest.is_empty() {
            continue;
        }
        let (key, value) = match rest.split_once('=') {
            Some((key, value)) => (key.trim(), Some(value.trim().trim_matches('"'))),
            None => (rest, None),
        };
        match section {
            Section::Core if key.eq_ignore_ascii_case("bare") => {
                parsed.bare = Some(truthy(value));
            }
            Section::Core if key.eq_ignore_ascii_case("worktree") => parsed.worktree = true,
            Section::Extensions if key.eq_ignore_ascii_case("worktreeConfig") => {
                parsed.worktree_config = truthy(value);
            }
            _ => {}
        }
    }
    parsed
}

/// `line` up to the first `#` or `;` that is not inside double quotes.
fn without_comment(line: &str) -> &str {
    let mut quoted = false;
    for (at, ch) in line.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '#' | ';' if !quoted => return &line[..at],
            _ => {}
        }
    }
    line
}
