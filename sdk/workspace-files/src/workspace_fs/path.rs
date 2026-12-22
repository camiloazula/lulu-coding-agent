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
        let canonical = dunce::canonicalize(&absolute)?;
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

/// The place a file tool touches for the path it was given: `~` alone or
/// `~/…` is under `home` (when there is one; `~user` is left as written), a
/// relative path starts at `primary`, and `.` and `..` are folded. The io
/// tools open this place and the permission gate judges it, so the two never
/// disagree on where a call lands.
#[must_use]
pub fn tool_path(primary: &Path, home: Option<&Path>, spelled: &Path) -> PathBuf {
    let expanded = match (home, spelled.strip_prefix("~")) {
        (Some(home), Ok(rest)) => home.join(rest),
        _ => spelled.to_path_buf(),
    };
    if expanded.is_absolute() {
        normalize_absolute(&expanded)
    } else {
        normalize_absolute(&primary.join(expanded))
    }
}

/// `path` as the model reads it: on Windows with `/` for `\`, which the
/// shell lulu runs takes for an escape and Windows takes either way. A `\\?\`
/// path is left as it is, since only `\` works in one. Elsewhere `\` is a
/// character of a name and stays.
#[must_use]
pub fn slash_spelled(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) && !text.starts_with(r"\\?\") {
        text.replace('\\', "/")
    } else {
        text
    }
}

/// Whether `place` is spelled as Windows spells a network share or a device:
/// two separators first (`\\server\share`, `//server/share`, `\\?\UNC\…`,
/// `\\.\…`), or `\??\`. A drive's long spelling (`\\?\C:\…`) is a drive.
#[must_use]
pub fn is_share_or_device(place: &str) -> bool {
    let separator = |byte: &u8| matches!(byte, b'/' | b'\\');
    let drive = matches!(
        place.as_bytes(),
        [_, _, b'?', third, letter, b':', ..] if separator(third) && letter.is_ascii_alphabetic()
    );
    let two =
        matches!(place.as_bytes(), [first, second, ..] if separator(first) && separator(second));
    (two && !drive) || place.starts_with(r"\??\")
}

/// Whether looking at `place` on the disk may connect to a machine the user
/// has not said yes to: on Windows a share or a device outside every folder of
/// `known`. Opening `\\server\share`, or only asking the file system about it,
/// sends that server the user's NTLM credentials, so nothing does before the
/// user answered for the call. Never on another system, where `//x` is a
/// folder of this disk.
#[must_use]
pub fn is_unasked_share(place: &Path, known: &[PathBuf]) -> bool {
    cfg!(windows)
        && is_share_or_device(&place.to_string_lossy())
        && !known.iter().any(|folder| place.starts_with(folder))
}

/// How a result names a place so that the file tools take it as it stands:
/// the inverse of [`tool_path`]. A place under the primary root is written
/// relative to it (`.` for the root itself), whichever spelling of the root
/// the place carries, the one it was given in or the one the file system names
/// (`/var/…` and `/private/var/…` on macOS); any other place is written
/// absolute. Either is [`slash_spelled`].
#[derive(Debug, Clone)]
pub struct ToolSpelling {
    given: PathBuf,
    canonical: Option<PathBuf>,
}

impl ToolSpelling {
    /// The spelling rule of a workspace whose primary root is `primary`.
    #[must_use]
    pub fn new(primary: &Path) -> Self {
        let given = if primary.is_absolute() {
            normalize_absolute(primary)
        } else {
            std::env::current_dir().map_or_else(
                |_| primary.to_path_buf(),
                |cwd| normalize_absolute(&cwd.join(primary)),
            )
        };
        let canonical = dunce::canonicalize(&given)
            .ok()
            .filter(|real| *real != given);
        Self { given, canonical }
    }

    /// `place`, an absolute path, as a `path` the file tools take. Relative
    /// results join their components with `/`, and a first component of `~`
    /// is written `./~` so that it is not read as the home folder.
    #[must_use]
    pub fn of(&self, place: &Path) -> String {
        let place = normalize_absolute(place);
        let under = std::iter::once(&self.given)
            .chain(self.canonical.as_ref())
            .find_map(|root| place.strip_prefix(root).ok());
        let Some(rest) = under else {
            return slash_spelled(&place);
        };
        let parts: Vec<String> = rest
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        match parts.first().map(String::as_str) {
            None => ".".to_string(),
            Some("~") => format!("./{}", parts.join("/")),
            Some(_) => parts.join("/"),
        }
    }
}

/// How far a resolver lets a path go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bound {
    /// Below one of the roots, as the disk resolves it.
    Workspace,
    /// Anywhere: the caller already decided the path may be touched.
    Anywhere,
}

/// Resolve an existing absolute or primary-root-relative path and verify its
/// canonical target remains below one configured root. This is the canonical
/// read/search path gate for what lulu reads on its own (the change record,
/// `@` expansion, the file picker), where no user was asked.
pub fn resolve_existing(
    roots: &[PathBuf],
    path: Option<&Path>,
) -> std::io::Result<ResolvedWorkspacePath> {
    existing(roots, path, Bound::Workspace)
}

/// [`resolve_existing`] for a tool call the permission gate has decided: the
/// path may be outside every root. A path inside the workspace resolves as
/// [`resolve_existing`] resolves it; one outside, or one that leads out
/// through a link, comes back as the disk names it, with its folder as the
/// root. A symlink as the last part of the path is refused either way.
pub fn resolve_existing_anywhere(
    roots: &[PathBuf],
    path: Option<&Path>,
) -> std::io::Result<ResolvedWorkspacePath> {
    existing(roots, path, Bound::Anywhere)
}

fn existing(
    roots: &[PathBuf],
    path: Option<&Path>,
    bound: Bound,
) -> std::io::Result<ResolvedWorkspacePath> {
    let root_pairs = canonical_roots(roots)?;
    let primary = root_pairs[0].0.clone();
    let candidate = match path {
        None => primary,
        Some(path) if path.is_absolute() => absolute(path)?,
        Some(path) => normalize_absolute(&primary.join(path)),
    };
    let lexically_inside = root_pairs
        .iter()
        .any(|(root, _)| candidate.starts_with(root));
    if !lexically_inside && bound == Bound::Workspace {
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
    let canonical = dunce::canonicalize(&candidate)?;
    let root = root_pairs
        .into_iter()
        .filter(|(_, canonical_root)| super::lands_under(&canonical, canonical_root))
        .max_by_key(|(_, canonical_root)| canonical_root.components().count())
        .map(|(root, _)| root);
    match (root, bound) {
        (Some(root), _) if lexically_inside => Ok(ResolvedWorkspacePath {
            root,
            path: candidate,
        }),
        (_, Bound::Anywhere) => Ok(ResolvedWorkspacePath {
            root: canonical
                .parent()
                .map_or_else(|| canonical.clone(), Path::to_path_buf),
            path: canonical,
        }),
        (_, Bound::Workspace) => Err(permission_denied(format!(
            "path `{}` resolves outside the workspace",
            candidate.display()
        ))),
    }
}

/// Resolve a path that may not exist yet. The deepest existing ancestor is
/// canonicalized and confined before the caller creates anything below it.
pub fn resolve_workspace_candidate(
    roots: &[PathBuf],
    path: &Path,
) -> std::io::Result<ResolvedWorkspacePath> {
    candidate(roots, path, Bound::Workspace)
}

/// [`resolve_workspace_candidate`] for a tool call the permission gate has
/// decided: the path may be outside every root. A path inside the workspace
/// resolves as [`resolve_workspace_candidate`] resolves it. One outside, or
/// one that leads out through a link, comes back as the disk names its
/// deepest existing folder, the rest appended as written, with that folder
/// as the root, so the caller creates what is missing below a real folder
/// without following a link. A symlink as the last part of the path is
/// refused either way; a link to a folder above it is followed (`/tmp` is
/// one on macOS).
pub fn resolve_candidate_anywhere(
    roots: &[PathBuf],
    path: &Path,
) -> std::io::Result<ResolvedWorkspacePath> {
    candidate(roots, path, Bound::Anywhere)
}

fn candidate(
    roots: &[PathBuf],
    path: &Path,
    bound: Bound,
) -> std::io::Result<ResolvedWorkspacePath> {
    let root_pairs = canonical_roots(roots)?;
    let primary = root_pairs[0].0.clone();
    let candidate = if path.is_absolute() {
        absolute(path)?
    } else {
        normalize_absolute(&primary.join(path))
    };

    let mut anchor = candidate.as_path();
    let anchor_is_link = loop {
        match std::fs::symlink_metadata(anchor) {
            Ok(metadata) => break metadata.file_type().is_symlink(),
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
    };
    if anchor_is_link && (bound == Bound::Workspace || anchor == candidate) {
        return Err(permission_denied(format!(
            "workspace path contains a symlink: {}",
            anchor.display()
        )));
    }
    let canonical_anchor = dunce::canonicalize(anchor)?;
    let root = root_pairs
        .into_iter()
        .filter(|(_, canonical_root)| super::lands_under(&canonical_anchor, canonical_root))
        .max_by_key(|(_, canonical_root)| canonical_root.components().count())
        .map(|(root, _)| root);
    let lexically_inside = root
        .as_ref()
        .is_some_and(|root| candidate.starts_with(root));
    match (root, bound) {
        (Some(root), Bound::Workspace) => Ok(ResolvedWorkspacePath {
            root,
            path: candidate,
        }),
        (Some(root), Bound::Anywhere) if lexically_inside && !anchor_is_link => {
            Ok(ResolvedWorkspacePath {
                root,
                path: candidate,
            })
        }
        (_, Bound::Anywhere) => {
            let rest = candidate.strip_prefix(anchor).map_err(|_| {
                permission_denied(format!(
                    "path `{}` could not be placed",
                    candidate.display()
                ))
            })?;
            let root = if rest.as_os_str().is_empty() {
                canonical_anchor
                    .parent()
                    .map_or_else(|| canonical_anchor.clone(), Path::to_path_buf)
            } else {
                canonical_anchor.clone()
            };
            Ok(ResolvedWorkspacePath {
                path: canonical_anchor.join(rest),
                root,
            })
        }
        (_, Bound::Workspace) => Err(permission_denied(format!(
            "path `{}` resolves outside the workspace",
            candidate.display()
        ))),
    }
}
