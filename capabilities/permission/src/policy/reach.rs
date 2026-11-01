//! Whether a line the shell guard calls a workspace read really reads inside
//! the workspace, with the disk looked at (lulu#631).
//!
//! The guard judges a path by its spelling, so a symlink in the workspace that
//! points out of it reads as inside: with `link -> /etc`, `cat link/hosts` is
//! a workspace read by spelling. The guard also lists the places such a line
//! reads (`effect_paths`) and says how each is read, and this module checks
//! each on the disk. Anything it cannot confirm is outside: a place that is
//! not inside, an I/O error, a pattern with too many entries to look at, a walk
//! that follows links.

use capabilities_core::workspace_fs::normalize_absolute;
use milo_local_guards::shell::{effect_paths, How, ReadPath, Shell};
use milo_local_guards::Paths;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::canonical;

/// How many directory entries one line's patterns may look at before the line
/// counts as one that cannot be confirmed.
const MAX_ENTRIES: usize = 20_000;

/// Whether every place `command` reads is inside the workspace, on the disk.
/// Only a line the guard calls `ReadsOnly(Reach::Workspace)` is asked about:
/// the guard having no list for it is a line that cannot be confirmed.
pub(super) fn stays_inside(command: &str, shell: Shell, paths: &Paths, lulu_home: &Path) -> bool {
    let Some(reads) = effect_paths(command, shell, paths) else {
        return false;
    };
    let inside = Inside::new(paths, lulu_home);
    let mut looked_at = 0;
    reads
        .iter()
        .all(|read| read_stays_inside(read, &inside, &mut looked_at))
}

fn read_stays_inside(read: &ReadPath, inside: &Inside, looked_at: &mut usize) -> bool {
    let Some(place) = resolve(&read.path) else {
        return false;
    };
    if !inside.holds(&place) {
        return false;
    }
    match &read.how {
        How::Exact
        | How::Tree {
            follows_links: false,
        } => true,
        // A walk that opens what it finds through links can reach out from
        // anywhere below its root, and only walking it would show; it asks.
        How::Tree {
            follows_links: true,
        } => false,
        How::Glob(rest) => {
            let Some(segments) = segments_of(rest) else {
                return false;
            };
            expands_inside(&place, &segments, inside, looked_at)
        }
    }
}

/// The places that count as inside, as the disk names them: the workspace
/// folders, the Lulu home and the temporary folders the guard counts as the
/// workspace. A workspace folder's own `.lulu` is inside by being under it,
/// and is not listed: a `.lulu` that is a link out must not make its target
/// inside.
struct Inside(Vec<PathBuf>);

impl Inside {
    fn new(paths: &Paths, lulu_home: &Path) -> Self {
        let mut roots: Vec<PathBuf> = Vec::new();
        let named = paths
            .workspaces
            .iter()
            .map(PathBuf::as_path)
            .chain(std::iter::once(lulu_home))
            .map(Path::to_path_buf)
            .chain(temporary_folders(&paths.home));
        for folder in named {
            // A folder that is not there is judged by its name.
            let folder = resolve(&folder).unwrap_or_else(|| canonical(&folder));
            if !roots.contains(&folder) {
                roots.push(folder);
            }
        }
        Self(roots)
    }

    fn holds(&self, place: &Path) -> bool {
        self.0.iter().any(|root| place.starts_with(root))
    }
}

/// The temporary folders the guard counts as the workspace: its own list, by
/// system.
fn temporary_folders(home: &Path) -> Vec<PathBuf> {
    if cfg!(windows) {
        let drive: PathBuf = home
            .ancestors()
            .last()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        return vec![
            home.join("AppData").join("Local").join("Temp"),
            drive.join("Windows").join("Temp"),
        ];
    }
    [
        "/tmp",
        "/private/tmp",
        "/var/tmp",
        "/private/var/tmp",
        "/var/folders",
        "/private/var/folders",
    ]
    .map(PathBuf::from)
    .to_vec()
}

/// `path` with the symlinks of its deepest existing part followed and the rest
/// put back as written. A part that is not there is resolved by its nearest
/// ancestor, and any other answer from the disk (no permission, a link loop, a
/// link whose target is not there) is `None`: it cannot be confirmed.
fn resolve(path: &Path) -> Option<PathBuf> {
    let written = normalize_absolute(path);
    for ancestor in written.ancestors() {
        match fs::canonicalize(ancestor) {
            Ok(canonical) => return Some(canonical.join(written.strip_prefix(ancestor).ok()?)),
            Err(error) if is_absent(&error) => {
                // Not there at all, or a link that leads nowhere.
                match fs::symlink_metadata(ancestor) {
                    Err(error) if is_absent(&error) => {}
                    _ => return None,
                }
            }
            Err(_) => return None,
        }
    }
    None
}

fn is_absent(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// One part of a pattern, below its fixed folder.
#[derive(Debug, PartialEq, Eq)]
enum Segment {
    /// A name: no wildcard.
    Name(String),
    /// `*` and `?` among plain characters, lower case: it picks the entries
    /// whose names it matches, a leading dot too.
    Wild(Vec<char>),
    /// Anything else (a class, an escape, a quote): any entry may match. It
    /// says whether the part may start with a dot, and so pick `.` and `..`.
    Any { dots: bool },
    /// `**`: every entry at any depth below.
    Deep,
}

/// The parts of the rest of a pattern. `None` when the pattern is not one this
/// module can follow (`***` follows links; a brace or an extended pattern may
/// hold a separator).
fn segments_of(rest: &str) -> Option<Vec<Segment>> {
    if rest.contains(['{', '(', ')']) {
        return None;
    }
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    rest.split(separators)
        .filter(|part| !part.is_empty())
        .map(segment_of)
        .collect()
}

fn segment_of(part: &str) -> Option<Segment> {
    if part.chars().all(|c| c == '*') {
        return match part.len() {
            1 => Some(Segment::Wild(vec!['*'])),
            2 => Some(Segment::Deep),
            _ => None,
        };
    }
    let plain = |c: char| c.is_alphanumeric() || "._-+,@%=:^ ".contains(c);
    if !part.chars().all(|c| plain(c) || c == '*' || c == '?') {
        return Some(Segment::Any {
            dots: may_start_with_dot(part, plain),
        });
    }
    if part.contains(['*', '?']) {
        Some(Segment::Wild(part.to_lowercase().chars().collect()))
    } else {
        Some(Segment::Name(part.to_string()))
    }
}

/// Whether a part that is none of a name or a plain wildcard may pick `.` or
/// `..`. A wildcard never matches a leading dot, so only a part that starts
/// with one, with a class that can hold one, or with anything this does not
/// read (an escape, a quote) may.
fn may_start_with_dot(part: &str, plain: impl Fn(char) -> bool) -> bool {
    let mut chars = part.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first == '.' {
        return true;
    }
    if first == '*' || first == '?' || (plain(first) && first != '[') {
        return false;
    }
    if first != '[' {
        return true;
    }
    // A class: `[` and what is up to the first `]`. A negated one never
    // matches a leading dot; any other holds a dot when it names one or a
    // range (`+-0`) spans it, and what it does not read (`[:punct:]`, an
    // escape) is taken to.
    let body: Vec<char> = chars.take_while(|c| *c != ']').collect();
    if body.first().is_some_and(|c| matches!(c, '!' | '^')) {
        return false;
    }
    if body.iter().any(|c| matches!(c, '[' | ':' | '\\' | '.')) {
        return true;
    }
    body.windows(3)
        .any(|w| w[1] == '-' && w[0] <= '.' && '.' <= w[2])
}

/// Whether `name` matches `pattern` (`*` any run, `?` any one character).
fn wild_matches(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut resume: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                resume = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((star, at)) = resume else {
                    return false;
                };
                p = star + 1;
                n = at + 1;
                resume = Some((star, at + 1));
            }
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Whether every entry the pattern `segments` can pick below `folder` (as the
/// disk names it, and inside) is inside. It looks at every entry a part could
/// pick, a name that starts with a dot too, so it may ask about a link that the
/// shell would not have matched, and never lets one that it would match pass.
fn expands_inside(
    folder: &Path,
    segments: &[Segment],
    inside: &Inside,
    looked_at: &mut usize,
) -> bool {
    let Some((head, rest)) = segments.split_first() else {
        return true;
    };
    let last = rest.is_empty();
    match head {
        Segment::Name(name) => entry_inside(folder, name, last, rest, inside, looked_at),
        Segment::Deep => {
            // No level, then each entry and the levels below each folder.
            if !expands_inside(folder, rest, inside, looked_at) {
                return false;
            }
            let Some(names) = names_in(folder, looked_at) else {
                return false;
            };
            names.iter().all(|name| {
                match checked_entry(folder, name, inside) {
                    // A folder is entered by its own name, never through a
                    // link (`**` does not cross one).
                    Some(Entry::Folder(path)) if !is_link(&folder.join(name)) => {
                        expands_inside(&path, segments, inside, looked_at)
                    }
                    Some(_) => true,
                    None => false,
                }
            })
        }
        Segment::Wild(_) | Segment::Any { .. } => {
            let Some(names) = names_in(folder, looked_at) else {
                return false;
            };
            let dots = match head {
                Segment::Wild(pattern) => pattern.first() == Some(&'.'),
                Segment::Any { dots } => *dots,
                _ => false,
            };
            let picked: Vec<String> = names
                .into_iter()
                .filter(|name| match head {
                    Segment::Wild(pattern) => {
                        wild_matches(pattern, &name.to_lowercase().chars().collect::<Vec<_>>())
                    }
                    _ => true,
                })
                .chain(
                    dots.then(|| [".", ".."].map(str::to_string))
                        .into_iter()
                        .flatten(),
                )
                .collect();
            picked
                .iter()
                .all(|name| entry_inside(folder, name, last, rest, inside, looked_at))
        }
    }
}

/// What an entry is, once it is known to be inside.
enum Entry {
    Folder(PathBuf),
    Other,
}

/// Checks the entry `name` of `folder`, and goes on into it when it is a
/// folder and the pattern goes on.
fn entry_inside(
    folder: &Path,
    name: &str,
    last: bool,
    rest: &[Segment],
    inside: &Inside,
    looked_at: &mut usize,
) -> bool {
    *looked_at += 1;
    if *looked_at > MAX_ENTRIES {
        return false;
    }
    match checked_entry(folder, name, inside) {
        Some(Entry::Folder(path)) => last || expands_inside(&path, rest, inside, looked_at),
        Some(Entry::Other) => true,
        None => false,
    }
}

/// The entry `name` of `folder` when it is inside: itself when it is not a
/// link, the place the link leads to when it is. `None` when it is outside or
/// cannot be confirmed. A name that is not there is no read.
fn checked_entry(folder: &Path, name: &str, inside: &Inside) -> Option<Entry> {
    let path = folder.join(name);
    let kind = match fs::symlink_metadata(&path) {
        Ok(meta) => meta.file_type(),
        Err(error) if is_absent(&error) => return Some(Entry::Other),
        Err(_) => return None,
    };
    if kind.is_symlink() || name == "." || name == ".." {
        // Where it leads, as a link or as a parent.
        let leads = fs::canonicalize(&path).ok()?;
        if !inside.holds(&leads) {
            return None;
        }
        return Some(if leads.is_dir() {
            Entry::Folder(leads)
        } else {
            Entry::Other
        });
    }
    // A folder that is not a link, in a folder known to be inside, is inside.
    Some(if kind.is_dir() {
        Entry::Folder(path)
    } else {
        Entry::Other
    })
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// The names of the entries of `folder`, counted. `None` when the folder
/// cannot be listed or holds more than there is room to look at.
fn names_in(folder: &Path, looked_at: &mut usize) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).ok()? {
        *looked_at += 1;
        if *looked_at > MAX_ENTRIES {
            return None;
        }
        names.push(entry.ok()?.file_name().to_string_lossy().into_owned());
    }
    Some(names)
}

#[cfg(test)]
mod tests;
