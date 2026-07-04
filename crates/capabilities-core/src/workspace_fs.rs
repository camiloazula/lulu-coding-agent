//! Shared no-follow filesystem helpers for workspace-local state.
//!
//! Callers pass a trusted workspace root plus a workspace-relative path. These
//! helpers walk each component with `symlink_metadata`, reject symlink and
//! non-directory parents, and verify the resolved path stays under the resolved
//! workspace before opening, creating, or deleting anything.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Tunable retention and locking policy for one locked JSONL file.
#[derive(Debug, Clone, Copy)]
pub struct LockedJsonlOptions {
    pub lock_file_name: &'static str,
    pub max_bytes: u64,
    pub tail_read_bytes: u64,
    pub keep_lines: usize,
    pub lock_timeout: Duration,
    pub retry_interval: Duration,
}

/// Outcome of a best-effort locked JSONL append.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockedJsonlOutcome {
    Appended,
    LockTimeout,
}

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

fn open_append_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    reject_symlink(path, "jsonl")?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).read(true).append(true);
    set_nofollow(&mut options);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "jsonl target is not a regular file",
        ));
    }
    Ok(file)
}

fn unique_tmp_path(final_path: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let extension = final_path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("jsonl");
    final_path.with_extension(format!("{extension}.{pid}-{nanos}-{seq}.tmp"))
}

fn try_lock_exclusive_bounded(
    lock: &std::fs::File,
    timeout: Duration,
    retry_interval: Duration,
) -> std::io::Result<bool> {
    use fs2::FileExt as _;

    let started = Instant::now();
    loop {
        match lock.try_lock_exclusive() {
            Ok(()) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= timeout {
                    return Ok(false);
                }
                std::thread::sleep(retry_interval);
            }
            Err(error) => return Err(error),
        }
    }
}

fn retained_jsonl_tail(
    file: &mut std::fs::File,
    tail_read_bytes: u64,
    keep_lines: usize,
) -> std::io::Result<String> {
    use std::io::{Read as _, Seek as _};

    let len = file.metadata()?.len();
    let start = len.saturating_sub(tail_read_bytes);
    file.seek(std::io::SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    file.take(tail_read_bytes).read_to_end(&mut tail)?;
    if start > 0 {
        match tail.iter().position(|byte| *byte == b'\n') {
            Some(end) => {
                tail.drain(..=end);
            }
            None => tail.clear(),
        }
    }
    let contents = String::from_utf8_lossy(&tail);
    let lines: Vec<&str> = contents.lines().collect();
    let keep = lines.len().saturating_sub(keep_lines);
    let mut kept = lines[keep..].join("\n");
    if !kept.is_empty() {
        kept.push('\n');
    }
    Ok(kept)
}

fn prune_jsonl_by_rename(path: &Path, options: &LockedJsonlOptions) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut source = open_nofollow(path, true, false, false, false)?;
    let kept = retained_jsonl_tail(&mut source, options.tail_read_bytes, options.keep_lines)?;
    drop(source);

    let tmp = unique_tmp_path(path);
    let mut tmp_options = std::fs::OpenOptions::new();
    tmp_options.create_new(true).write(true);
    set_nofollow(&mut tmp_options);
    let mut staged = tmp_options.open(&tmp)?;
    staged.write_all(kept.as_bytes())?;
    staged.sync_all()?;
    drop(staged);

    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

/// Append one JSONL record while holding a sidecar lock. If the file needs
/// pruning, the retained tail is staged into a unique temp file, fsynced, and
/// atomically renamed over the target while the lock is still held.
pub fn append_jsonl_locked(
    path: &Path,
    line: &str,
    options: &LockedJsonlOptions,
) -> std::io::Result<LockedJsonlOutcome> {
    use std::io::Write as _;

    let lock_path = path.with_file_name(options.lock_file_name);
    reject_symlink(&lock_path, "jsonl-lock")?;
    let lock = open_nofollow(&lock_path, true, true, true, false)?;
    if !try_lock_exclusive_bounded(&lock, options.lock_timeout, options.retry_interval)? {
        return Ok(LockedJsonlOutcome::LockTimeout);
    }

    let current = open_nofollow(path, true, true, true, false)?;
    let should_prune = current.metadata()?.len() > options.max_bytes;
    drop(current);
    if should_prune {
        prune_jsonl_by_rename(path, options)?;
    }

    let mut file = open_append_nofollow(path)?;
    file.write_all(line.trim_end_matches('\n').as_bytes())?;
    file.write_all(b"\n")?;
    // No per-append fsync: journal/manifest appends are best-effort indexes.
    // The accepted crash-loss window is the newest line; prune rewrites fsync
    // their staged replacement before the atomic rename.
    file.flush()?;
    Ok(LockedJsonlOutcome::Appended)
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
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    #[test]
    fn ensure_dir_rejects_symlinked_component() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), workspace.path().join(".lulu")).unwrap();

        let error = ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test")
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn open_file_rejects_symlinked_target() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        std::fs::create_dir_all(workspace.path().join(".lulu/sessions/s1")).unwrap();
        symlink(
            outside.path(),
            workspace.path().join(".lulu/sessions/s1/events.jsonl"),
        )
        .unwrap();

        let error = open_file_nofollow(
            workspace.path(),
            Path::new(".lulu/sessions/s1/events.jsonl"),
            "test",
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn list_dir_lists_only_safe_child_directories() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(workspace.path().join(".lulu/skills/a")).unwrap();
        std::fs::create_dir_all(workspace.path().join(".lulu/skills/b")).unwrap();
        std::fs::write(workspace.path().join(".lulu/skills/not-dir"), "x").unwrap();

        let dirs = list_dir_nofollow(workspace.path(), Path::new(".lulu/skills"), "test").unwrap();
        let names: Vec<String> = dirs
            .iter()
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .map(String::from)
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[cfg(unix)]
    #[test]
    fn list_dir_rejects_symlinked_subdir_by_omission() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(workspace.path().join(".lulu/skills/real")).unwrap();
        symlink(outside.path(), workspace.path().join(".lulu/skills/link")).unwrap();

        let dirs = list_dir_nofollow(workspace.path(), Path::new(".lulu/skills"), "test").unwrap();
        let names: Vec<String> = dirs
            .iter()
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .map(String::from)
            .collect();
        assert_eq!(names, ["real"]);
    }

    #[test]
    fn lulu_gitignore_is_written_on_fresh_workspace_state_dir() {
        let workspace = tempfile::tempdir().unwrap();

        ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap();

        assert_eq!(
            std::fs::read_to_string(workspace.path().join(".lulu/.gitignore")).unwrap(),
            "*\n"
        );
    }

    #[test]
    fn lulu_gitignore_existing_file_is_not_overwritten() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(workspace.path().join(".lulu")).unwrap();
        std::fs::write(workspace.path().join(".lulu/.gitignore"), "keep\n").unwrap();

        ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap();

        assert_eq!(
            std::fs::read_to_string(workspace.path().join(".lulu/.gitignore")).unwrap(),
            "keep\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn locked_jsonl_prune_stages_and_renames_without_losing_content() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let original = (0..80)
            .map(|i| format!("old-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{original}\n")).unwrap();
        let before_ino = std::fs::metadata(&path).unwrap().ino();

        let options = LockedJsonlOptions {
            lock_file_name: "events.lock",
            max_bytes: 32,
            tail_read_bytes: 512,
            keep_lines: 5,
            lock_timeout: Duration::from_millis(50),
            retry_interval: Duration::from_millis(5),
        };
        assert_eq!(
            append_jsonl_locked(&path, "new-line", &options).unwrap(),
            LockedJsonlOutcome::Appended
        );

        let after_ino = std::fs::metadata(&path).unwrap().ino();
        let contents = std::fs::read_to_string(&path).unwrap();
        assert_ne!(before_ino, after_ino, "prune should publish by rename");
        assert!(contents.contains("old-79"));
        assert!(contents.contains("new-line"));
        assert!(!contents.contains("old-0"));
        assert_eq!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
                .count(),
            0
        );
    }

    #[test]
    fn locked_jsonl_append_times_out_on_held_lock() {
        use fs2::FileExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manifest.jsonl");
        let lock_path = dir.path().join("manifest.lock");
        let lock = open_nofollow(&lock_path, true, true, true, false).unwrap();
        lock.lock_exclusive().unwrap();

        let options = LockedJsonlOptions {
            lock_file_name: "manifest.lock",
            max_bytes: 1024,
            tail_read_bytes: 1024,
            keep_lines: 10,
            lock_timeout: Duration::from_millis(20),
            retry_interval: Duration::from_millis(5),
        };
        let started = Instant::now();
        let outcome = append_jsonl_locked(&path, "blocked", &options).unwrap();
        assert_eq!(outcome, LockedJsonlOutcome::LockTimeout);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "lock timeout test must stay bounded"
        );
        assert!(!path.exists());
    }
}
