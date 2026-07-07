//! Shared no-follow filesystem helpers for workspace-local state.
//!
//! Callers pass a trusted workspace root plus a workspace-relative path. These
//! helpers walk each component with `symlink_metadata`, reject symlink and
//! non-directory parents, and verify the resolved path stays under the resolved
//! workspace before opening, creating, or deleting anything.

use std::path::{Component, Path, PathBuf};

mod locked_jsonl;

pub use locked_jsonl::{append_jsonl_locked, LockedJsonlOptions, LockedJsonlOutcome};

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
    workspace.canonicalize()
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

/// Add `O_NOFOLLOW` to a standard open options value on Unix.
pub fn set_nofollow(options: &mut std::fs::OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    let _ = options;
}

/// Open an absolute file path without following a symlink final component.
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "small internal wrapper mirrors std::fs::OpenOptions flags at the no-follow choke point"
)]
pub fn open_nofollow(
    path: &Path,
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
) -> std::io::Result<std::fs::File> {
    reject_symlink(path, "workspace")?;
    let mut options = std::fs::OpenOptions::new();
    options
        .read(read)
        .write(write)
        .create(create)
        .truncate(truncate);
    set_nofollow(&mut options);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "workspace target is not a regular file",
        ));
    }
    Ok(file)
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
                Ok(_) => break,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match std::fs::create_dir(&current) {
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

    if !current.canonicalize()?.starts_with(&canonical_workspace) {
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

    if !current.canonicalize()?.starts_with(&canonical_workspace) {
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
        if !path.canonicalize()?.starts_with(&canonical_workspace) {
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
    if !current.canonicalize()?.starts_with(&canonical_workspace) {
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
    open_nofollow(&path, true, false, false, false)
}

/// Write an absolute file path without following a symlink final target.
pub fn write_file_nofollow(path: &Path, content: &[u8], label: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    reject_symlink(path, label)?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    set_nofollow(&mut options);
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{label} target is not a regular file"),
        ));
    }
    file.write_all(content)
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
