//! Shared no-follow filesystem helpers for workspace-local state.
//!
//! Callers pass a trusted workspace root plus a workspace-relative path. These
//! helpers walk each component with `symlink_metadata`, reject symlink and
//! non-directory parents, and verify the resolved path stays under the resolved
//! workspace before opening, creating, or deleting anything.

use std::path::{Component, Path, PathBuf};

mod git;
mod locked_jsonl;
mod path;
mod walk;

pub use git::{git_core_config, nested_worktrees, GitCoreConfig, LinkedWorktrees};
pub use locked_jsonl::{append_jsonl_locked, LockedJsonlOptions, LockedJsonlOutcome};
pub use path::{
    is_share_or_device, is_unasked_share, normalize_absolute, resolve_candidate_anywhere,
    resolve_existing, resolve_existing_anywhere, resolve_workspace_candidate, slash_spelled,
    tool_path, workspace_root_for, ResolvedWorkspacePath, ToolSpelling,
};
pub use walk::{walk_nofollow, WalkEntry, WalkEntryKind, WalkOptions, WorkspaceWalk};

fn invalid_input(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message)
}

fn validate_workspace(workspace: &Path, label: &str) -> std::io::Result<PathBuf> {
    if !workspace.is_absolute() {
        return Err(invalid_input(match label {
            "history" => "history workspace must be absolute",
            "session" => "session workspace must be absolute",
            _ => "workspace must be absolute",
        }));
    }
    dunce::canonicalize(workspace)
}

/// Whether `place` lies under `root` ([`rest_under`]).
fn lands_under(place: &Path, root: &Path) -> bool {
    rest_under(place, root).is_some()
}

/// What of `place` is below `root`, both as [`dunce::canonicalize`] names
/// them; `None` when it is not under it. On Windows a place too long for the
/// plain spelling keeps its `\\?\` while its root has none, so the root is
/// tried with it too.
fn rest_under<'place>(place: &'place Path, root: &Path) -> Option<&'place Path> {
    place.strip_prefix(root).ok().or_else(|| {
        let mut verbatim = std::ffi::OsString::from(r"\\?\");
        verbatim.push(root);
        place.strip_prefix(verbatim).ok()
    })
}

fn validate_relative(relative: &Path, label: &str) -> std::io::Result<()> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(invalid_input(match label {
            "spill-read" => "spill read path must be normal and workspace-relative",
            "history-read" => "history read path must be normal and workspace-relative",
            "history" => "history path must use normal components",
            "session" => "session path must use normal components",
            _ => "workspace path must use normal relative components",
        }));
    }
    Ok(())
}

fn is_lulu_relative(relative: &Path) -> bool {
    relative
        .components()
        .next()
        .is_some_and(|component| component.as_os_str() == ".lulu")
}

fn ensure_lulu_gitignore(workspace: &Path) -> std::io::Result<()> {
    use std::io::Write as _;

    let lulu_dir = workspace.join(".lulu");
    let gitignore = lulu_dir.join(".gitignore");
    match std::fs::symlink_metadata(&gitignore) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    set_nofollow(&mut options);
    match options.open(&gitignore) {
        Ok(mut file) => file.write_all(b"*\n"),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

/// Reject an existing symlink final target. Missing targets are accepted so the
/// caller can safely create them with `O_NOFOLLOW`/`create_new` afterward.
pub fn reject_symlink(path: &Path, label: &str) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{label} target is a symlink: {}", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Read metadata for an absolute target without accepting a symlink final
/// component. Workspace consumers use this instead of open-coding
/// `exists`/`is_file`/`is_dir` probes that can race or follow links.
pub fn metadata_nofollow(path: &Path, label: &str) -> std::io::Result<std::fs::Metadata> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{label} target is a symlink: {}", path.display()),
        ));
    }
    Ok(metadata)
}

/// Make a file created through `options` owner-private (`0600`) on Unix. The
/// mode applies at creation only, so an existing file keeps its bits.
///
/// A no-op elsewhere: Windows has no POSIX mode bits, and the workspace ACL
/// is the only boundary there.
fn set_private_mode(options: &mut std::fs::OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = options;
}

/// Create one directory component of a no-follow walk. Under `.lulu/`
/// (`private`) the directory is owner-only (`0700`): the session spill
/// stores, history journals and tool cache land there. Elsewhere the umask
/// default applies, as before.
///
/// Non-Unix targets have no mode bits, so `private` changes nothing there.
fn create_dir_component(path: &Path, private: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        if private {
            use std::os::unix::fs::DirBuilderExt as _;
            return std::fs::DirBuilder::new().mode(0o700).create(path);
        }
    }
    #[cfg(not(unix))]
    let _ = private;
    std::fs::create_dir(path)
}

/// Tighten an existing `.lulu/` directory component to `0700`, so a store a
/// previous build created world-readable is locked down the next time it is
/// used. Best effort: a failure (for example a component owned by another
/// user) must not stop the write that follows. No-op off Unix.
fn tighten_private_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Make `options` open a link itself, never the file it names: `O_NOFOLLOW`
/// on Unix, where the open then fails, and `FILE_FLAG_OPEN_REPARSE_POINT` on
/// Windows, where it gives a handle on the link. That handle is no regular
/// file, so whoever opens a file that may be there asks that of the handle.
pub fn set_nofollow(options: &mut std::fs::OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
}

/// Open `path` with `options`, never following a link that is its last part.
///
/// On Windows the flag that does so ([`set_nofollow`]) also opens any other
/// reparse point as itself: a file `OneDrive` keeps in the cloud, or one NTFS
/// deduplicated, whose content is not behind that handle. Such a file is
/// opened again as any program opens it, and taken only if it is the file the
/// first handle is on. `options` must not truncate: the file is not known to be
/// the right one until this returns.
fn open_nofollow(path: &Path, mut options: std::fs::OpenOptions) -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    let followed = {
        let mut followed = options.clone();
        followed.create(false).create_new(false);
        followed
    };
    set_nofollow(&mut options);
    let file = options.open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;

        let metadata = file.metadata()?;
        if content_is_elsewhere(
            metadata.file_attributes(),
            metadata.file_type().is_symlink(),
        ) {
            let through = followed.open(path)?;
            if same_file::Handle::from_file(through.try_clone()?)?
                != same_file::Handle::from_file(file)?
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("workspace target changed while opened: {}", path.display()),
                ));
            }
            return Ok(through);
        }
    }
    Ok(file)
}

/// Whether a handle opened as itself, with these Windows `attributes`, holds
/// less than the file: a reparse point (`0x400`) that is not a link (a symlink
/// or a junction, which `is_link` says).
#[cfg(any(windows, test))]
const fn content_is_elsewhere(attributes: u32, is_link: bool) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !is_link
}

/// Open an absolute file path for reading, without following a symlink
/// final component.
pub fn open_read_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    open_regular_nofollow(path, options)
}

/// Open an absolute file path for reading and writing, creating it when it
/// is missing, without following a symlink final component. A file this call
/// creates is owner-private (`0600` on Unix): the only callers are the
/// session journal / manifest stores and their lock files under `.lulu/`.
pub fn open_or_create_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    set_private_mode(&mut options);
    open_regular_nofollow(path, options)
}

/// Open `path` with `options` and no-follow, once it is no symlink, and
/// only as a regular file.
fn open_regular_nofollow(
    path: &Path,
    options: std::fs::OpenOptions,
) -> std::io::Result<std::fs::File> {
    reject_symlink(path, "workspace")?;
    let file = open_nofollow(path, options)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "workspace target is not a regular file",
        ));
    }
    Ok(file)
}

/// Read a UTF-8 file through the no-follow open boundary.
pub fn read_to_string_nofollow(path: &Path, label: &str) -> std::io::Result<String> {
    use std::io::Read as _;

    let _ = metadata_nofollow(path, label)?;
    let mut file = open_read_nofollow(path)?;
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
}

/// Create a workspace-relative directory one component at a time, rejecting
/// symlinks and verifying the final directory remains under the workspace.
pub fn ensure_dir_nofollow(
    workspace: &Path,
    relative: &Path,
    label: &str,
) -> std::io::Result<PathBuf> {
    let canonical_workspace = validate_workspace(workspace, label)?;
    validate_relative(relative, label)?;

    let mut current = workspace.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            unreachable!()
        };
        current.push(name);
        loop {
            match std::fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!("unsafe {label} path component: {}", current.display()),
                    ));
                }
                Ok(_) => {
                    if is_lulu_relative(relative) {
                        tighten_private_dir(&current);
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match create_dir_component(&current, is_lulu_relative(relative)) {
                        Ok(()) => continue,
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    if !lands_under(&dunce::canonicalize(&current)?, &canonical_workspace) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{label} path resolves outside workspace"),
        ));
    }
    if is_lulu_relative(relative) {
        ensure_lulu_gitignore(workspace)?;
    }
    Ok(current)
}

/// Return an existing workspace-relative directory after the same no-follow
/// component walk used by [`ensure_dir_nofollow`]. Missing directories return
/// `Ok(None)`.
pub fn existing_dir_nofollow(
    workspace: &Path,
    relative: &Path,
    label: &str,
) -> std::io::Result<Option<PathBuf>> {
    let canonical_workspace = match validate_workspace(workspace, label) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    validate_relative(relative, label)?;

    let mut current = workspace.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            unreachable!()
        };
        current.push(name);
        let metadata = match std::fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("unsafe {label} path component: {}", current.display()),
            ));
        }
    }

    if !lands_under(&dunce::canonicalize(&current)?, &canonical_workspace) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{label} path resolves outside workspace"),
        ));
    }
    Ok(Some(current))
}

/// List safe direct child directories under a workspace-relative directory.
/// Symlinked and non-directory entries are omitted; callers that need files
/// should open named files explicitly through [`open_file_nofollow`].
pub fn list_dir_nofollow(
    workspace: &Path,
    relative: &Path,
    label: &str,
) -> std::io::Result<Vec<PathBuf>> {
    let Some(dir) = existing_dir_nofollow(workspace, relative, label)? else {
        return Ok(Vec::new());
    };
    let canonical_workspace = validate_workspace(workspace, label)?;

    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            continue;
        }
        if !lands_under(&dunce::canonicalize(&path)?, &canonical_workspace) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{label} path resolves outside workspace"),
            ));
        }
        out.push(path);
    }
    out.sort();
    Ok(out)
}

/// Open a workspace-relative regular file for reading without following symlink
/// parents or the final target.
pub fn open_file_nofollow(
    workspace: &Path,
    relative: &Path,
    label: &str,
) -> std::io::Result<std::fs::File> {
    let canonical_workspace = validate_workspace(workspace, label)?;
    validate_relative(relative, label)?;

    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    let current = if parent.as_os_str().is_empty() {
        workspace.to_path_buf()
    } else {
        existing_dir_nofollow(workspace, parent, label)?.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{label} parent does not exist"),
            )
        })?
    };
    if !lands_under(&dunce::canonicalize(&current)?, &canonical_workspace) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{label} path resolves outside workspace"),
        ));
    }

    let path = workspace.join(relative);
    reject_symlink(&path, label)?;
    let meta = std::fs::symlink_metadata(&path)?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{label} target is not a regular file"),
        ));
    }
    open_read_nofollow(&path)
}

/// Write an absolute file path without following a symlink final target. The
/// file is created owner-private (`0600` on Unix): every caller spills
/// session state (tool cache, artifacts) under `.lulu/`.
pub fn write_file_nofollow(path: &Path, content: &[u8], label: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    reject_symlink(path, label)?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(false);
    set_private_mode(&mut options);
    let mut file = open_nofollow(path, options)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{label} target is not a regular file"),
        ));
    }
    file.set_len(0)?;
    file.write_all(content)
}

/// Atomically publish a workspace-relative file after creating and validating
/// each parent directory without following symlinks.
///
/// A target under `.lulu/` is created owner-private (`0600` on Unix): that is
/// lulu's own session state. Any other target is the user's source tree,
/// written by the `write` tool, and keeps the umask default so files stay
/// readable to whatever else shares the checkout.
pub fn write_workspace_file_atomic_nofollow(
    workspace: &Path,
    relative: &Path,
    content: &[u8],
    label: &str,
) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    validate_relative(relative, label)?;
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    if parent.as_os_str().is_empty() {
        let _ = validate_workspace(workspace, label)?;
    } else {
        ensure_dir_nofollow(workspace, parent, label)?;
    }
    let target = workspace.join(relative);
    reject_symlink(&target, label)?;

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let stem = target.file_name().map_or_else(
        || "tmp".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let temp = target.with_file_name(format!(".{stem}.lulu-{pid}-{nanos}-{sequence}.tmp"));

    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    set_nofollow(&mut options);
    if is_lulu_relative(relative) {
        set_private_mode(&mut options);
    }
    let publish = (|| {
        let mut file = options.open(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        std::fs::rename(&temp, &target)
    })();
    if publish.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    publish
}

/// Remove one regular file at a workspace-relative path. A missing file is an
/// error (`NotFound`), a symlink is refused, and no directory is created or
/// removed.
pub fn remove_workspace_file_nofollow(
    workspace: &Path,
    relative: &Path,
    label: &str,
) -> std::io::Result<()> {
    validate_relative(relative, label)?;
    let target = workspace.join(relative);
    let metadata = metadata_nofollow(&target, label)?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{label} target is not a regular file: {}", target.display()),
        ));
    }
    std::fs::remove_file(target)
}

/// Remove an existing workspace-relative directory tree after a no-follow walk.
/// Missing workspaces or directories are treated as already clean.
pub fn remove_dir_all_nofollow(
    workspace: &Path,
    relative: &Path,
    label: &str,
) -> std::io::Result<()> {
    let Some(path) = existing_dir_nofollow(workspace, relative, label)? else {
        return Ok(());
    };
    std::fs::remove_dir_all(path)
}

/// Async facade over [`ensure_dir_nofollow`].
pub async fn ensure_dir_nofollow_async(
    workspace: &Path,
    relative: &Path,
    label: &'static str,
) -> std::io::Result<PathBuf> {
    let workspace = workspace.to_path_buf();
    let relative = relative.to_path_buf();
    tokio::task::spawn_blocking(move || ensure_dir_nofollow(&workspace, &relative, label))
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))?
}

/// Async facade over [`write_file_nofollow`].
pub async fn write_file_nofollow_async(
    path: &Path,
    content: Vec<u8>,
    label: &'static str,
) -> std::io::Result<()> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || write_file_nofollow(&path, &content, label))
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))?
}

/// Async facade over [`remove_dir_all_nofollow`].
pub async fn remove_dir_all_nofollow_async(
    workspace: &Path,
    relative: &Path,
    label: &'static str,
) -> std::io::Result<()> {
    let workspace = workspace.to_path_buf();
    let relative = relative.to_path_buf();
    tokio::task::spawn_blocking(move || remove_dir_all_nofollow(&workspace, &relative, label))
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))?
}

#[cfg(test)]
mod tests;
