use std::path::{Component, Path, PathBuf};

/// A path resolved against one of the configured workspace roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWorkspacePath {
    pub root: PathBuf,
    pub path: PathBuf,
}

fn permission_denied(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, message.into())
}

/// Lexically normalize an absolute path without consulting the filesystem.
/// Parent components are folded, but never allowed to remove the platform
/// prefix/root component.
#[must_use]
pub fn normalize_absolute(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(normalize_absolute(path))
    } else {
        Ok(normalize_absolute(&std::env::current_dir()?.join(path)))
    }
}

/// Each root as given (absolute) and as the file system names it. The first
/// root must be there: relative paths resolve against it. A later one that is
/// not there now (a project's source on a disk not mounted) is left out, so
/// it holds nothing to read or write and the other roots keep working.
fn canonical_roots(roots: &[PathBuf]) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let Some((primary, others)) = roots.split_first() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "at least one workspace root is required",
        ));
    };
    let pair = |root: &PathBuf| -> std::io::Result<(PathBuf, PathBuf)> {
        let absolute = absolute(root)?;
        let canonical = absolute.canonicalize()?;
        Ok((absolute, canonical))
    };
    let mut pairs = vec![pair(primary)?];
    pairs.extend(others.iter().filter_map(|root| pair(root).ok()));
    Ok(pairs)
}

/// Return the workspace root that lexically contains `path`. Longest roots
/// win, so a nested workspace is selected ahead of its parent.
pub fn workspace_root_for(roots: &[PathBuf], path: &Path) -> std::io::Result<PathBuf> {
    let path = absolute(path)?;
    canonical_roots(roots)?
        .into_iter()
        .filter(|(root, _)| path.starts_with(root))
        .max_by_key(|(root, _)| root.components().count())
        .map(|(root, _)| root)
        .ok_or_else(|| {
            permission_denied(format!(
                "path `{}` is outside the workspace",
                path.display()
            ))
        })
}

/// Resolve an existing absolute or primary-root-relative path and verify its
/// canonical target remains below one configured root. This is the canonical
/// read/search path gate for workspace tools.
pub fn resolve_existing(
    roots: &[PathBuf],
    path: Option<&Path>,
) -> std::io::Result<ResolvedWorkspacePath> {
    let root_pairs = canonical_roots(roots)?;
    let primary = root_pairs[0].0.clone();
    let candidate = match path {
        None => primary,
        Some(path) if path.is_absolute() => absolute(path)?,
        Some(path) => normalize_absolute(&primary.join(path)),
    };
    if !root_pairs
        .iter()
        .any(|(root, _)| candidate.starts_with(root))
    {
        return Err(permission_denied(format!(
            "path `{}` is outside the workspace",
            candidate.display()
        )));
    }
    let metadata = std::fs::symlink_metadata(&candidate)?;
    if metadata.file_type().is_symlink() {
        return Err(permission_denied(format!(
            "workspace target is a symlink: {}",
            candidate.display()
        )));
    }
    let canonical = candidate.canonicalize()?;
    let Some((root, _)) = root_pairs
        .into_iter()
        .filter(|(_, canonical_root)| canonical.starts_with(canonical_root))
        .max_by_key(|(_, canonical_root)| canonical_root.components().count())
    else {
        return Err(permission_denied(format!(
            "path `{}` resolves outside the workspace",
            candidate.display()
        )));
    };
    Ok(ResolvedWorkspacePath {
        root,
        path: candidate,
    })
}

/// Resolve a path that may not exist yet. The deepest existing ancestor is
/// canonicalized and confined before the caller creates anything below it.
pub fn resolve_workspace_candidate(
    roots: &[PathBuf],
    path: &Path,
) -> std::io::Result<ResolvedWorkspacePath> {
    let root_pairs = canonical_roots(roots)?;
    let primary = root_pairs[0].0.clone();
    let candidate = if path.is_absolute() {
        absolute(path)?
    } else {
        normalize_absolute(&primary.join(path))
    };

    let mut anchor = candidate.as_path();
    loop {
        match std::fs::symlink_metadata(anchor) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(permission_denied(format!(
                        "workspace path contains a symlink: {}",
                        anchor.display()
                    )));
                }
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                anchor = anchor.parent().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "path has no existing ancestor",
                    )
                })?;
            }
            Err(error) => return Err(error),
        }
    }
    let canonical_anchor = anchor.canonicalize()?;
    let Some((root, _)) = root_pairs
        .into_iter()
        .filter(|(_, canonical_root)| canonical_anchor.starts_with(canonical_root))
        .max_by_key(|(_, canonical_root)| canonical_root.components().count())
    else {
        return Err(permission_denied(format!(
            "path `{}` resolves outside the workspace",
            candidate.display()
        )));
    };
    Ok(ResolvedWorkspacePath {
        root,
        path: candidate,
    })
}
