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

use milo_guards::shell::{effect_paths, How, ReadPath, Shell};
use milo_guards::Paths;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use capabilities_core::guard_paths::canonical;

/// How many directory entries the patterns of one line may look at, all of
/// them together, before the line counts as one that cannot be confirmed.
const MAX_ENTRIES: usize = 20_000;

/// How many parts (`a/*/b` is three) a pattern may have. Walking a pattern
/// recurses once for each, so a longer one is a line that cannot be confirmed
/// rather than a stack that is not there.
const MAX_PARTS: usize = 64;

/// How deep the walk of a pattern may nest: a level of recursion for each part,
/// and for each folder below a `**`. The folders of a disk go deeper than a stack
/// has room for, so a deeper walk is a line that cannot be confirmed.
const MAX_DEPTH: usize = 256;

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

/// Whether `place`, a file tool's path as it will touch it (absolute, no `.`
/// or `..`), is inside the workspace on the disk: under a workspace folder,
/// the Lulu home or a temporary folder, its links followed. The places that
/// count are the ones a shell line's reads are held to, so `read /etc/hosts`
/// and `cat /etc/hosts` are the same read. What the disk cannot confirm is
/// beyond.
pub(super) fn place_stays_inside(place: &Path, paths: &Paths, lulu_home: &Path) -> bool {
    resolve(place).is_some_and(|resolved| Inside::new(paths, lulu_home).holds(&resolved))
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
            expands_inside(&place, &segments, inside, looked_at, 0)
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

/// The place `path` names on the disk. A `..` goes up from where the parts
/// before it lead, as the shell's open does, not from their spelling: with
/// `link -> /etc`, `link/../hosts` is `/hosts`.
fn resolve(path: &Path) -> Option<PathBuf> {
    let mut place = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                place = settle(&place)?;
                place.pop();
            }
            other => place.push(other.as_os_str()),
        }
    }
    settle(&place)
}

/// `written` (with no `.` or `..`) with the symlinks of its deepest existing
/// part followed and the rest put back as written. A part that is not there is
/// resolved by its nearest ancestor, and any other answer from the disk (no
/// permission, a link loop, a link whose target is not there) is `None`: it
/// cannot be confirmed.
fn settle(written: &Path) -> Option<PathBuf> {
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
#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    /// A name: no wildcard.
    Name(String),
    /// `*` among plain characters: it picks the entries whose names it
    /// matches, a leading dot too, and a character matches with any case.
    Wild(Vec<char>),
    /// Anything else (`?`, a class, an escape, a quote): any entry may match.
    /// It says whether the part may start with a dot, and so pick `.` and
    /// `..`.
    Any { dots: bool },
    /// `**`: read as `*` (a shell with no `globstar` does, and crosses a link
    /// as `*` does) and as every entry at any depth below, through no link.
    Deep,
}

/// The parts of the rest of a pattern. `None` when the pattern is not one this
/// module can follow (`***` follows links; a brace or an extended pattern may
/// hold a separator; one over [`MAX_PARTS`] parts is too deep to walk).
fn segments_of(rest: &str) -> Option<Vec<Segment>> {
    if rest.contains(['{', '(', ')']) {
        return None;
    }
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let parts: Vec<&str> = rest
        .split(separators)
        .filter(|part| !part.is_empty())
        .take(MAX_PARTS + 1)
        .collect();
    // Each part is a level of recursion below, so their number is bounded.
    if parts.len() > MAX_PARTS {
        return None;
    }
    parts.into_iter().map(segment_of).collect()
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn segment_of(part: &str) -> Option<Segment> {
    if part.chars().all(|c| c == '*') {
        return match part.len() {
            1 => Some(Segment::Wild(vec!['*'])),
            2 => Some(Segment::Deep),
            _ => None,
        };
    }
    let plain = |c: char| c.is_alphanumeric() || "._-+,@%=:^ ".contains(c);
    // A `?` matches a character in one locale and a byte in another, so a
    // part with one is not matched by length: any entry may match.
    if !part.chars().all(|c| plain(c) || c == '*') {
        return Some(Segment::Any {
            dots: may_start_with_dot(part, plain),
        });
    }
    if part.contains('*') {
        Some(Segment::Wild(part.chars().collect()))
    } else {
        Some(Segment::Name(part.to_string()))
    }
}

/// Whether a part that is none of a name or a plain wildcard may pick `.` or
/// `..`. A wildcard never matches a leading dot, so only a part that starts
/// with one, with a class that can hold one, or with anything this does not
/// read (an escape, a quote) may.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// Whether two characters are the same letter in any case: a superset of the
/// shell's own comparison, which is by case on most systems.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase()) || a.to_uppercase().eq(b.to_uppercase())
}

/// Whether `name` may match `pattern` (`*` any run of characters, the others
/// themselves). A name that is not text is one this cannot read, and may match
/// anything.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn wild_matches(pattern: &[char], name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return true;
    };
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let mut resume: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                resume = Some((p, n));
                p += 1;
            }
            Some(c) if same_letter(*c, name[n]) => {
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

/// Counts one more entry looked at; `false` when there is no room for it.
fn spend(looked_at: &mut usize) -> bool {
    *looked_at += 1;
    *looked_at <= MAX_ENTRIES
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
    depth: usize,
) -> bool {
    let Some((head, rest)) = segments.split_first() else {
        return true;
    };
    if depth > MAX_DEPTH {
        return false;
    }
    let below = depth + 1;
    match head {
        Segment::Name(name) => {
            spend(looked_at)
                && entry_inside(
                    folder,
                    OsStr::new(name),
                    false,
                    rest,
                    inside,
                    looked_at,
                    below,
                )
        }
        Segment::Deep => deep_inside(folder, segments, inside, looked_at, below),
        Segment::Wild(_) | Segment::Any { .. } => {
            let Some(names) = names_in(folder, looked_at) else {
                return false;
            };
            let dots = match head {
                Segment::Wild(pattern) => pattern.first() == Some(&'.'),
                Segment::Any { dots } => *dots,
                _ => false,
            };
            names
                .iter()
                .filter(|name| match head {
                    Segment::Wild(pattern) => wild_matches(pattern, name),
                    _ => true,
                })
                .all(|name| entry_inside(folder, name, true, rest, inside, looked_at, below))
                && (!dots
                    || [".", ".."].iter().all(|name| {
                        spend(looked_at)
                            && entry_inside(
                                folder,
                                OsStr::new(name),
                                false,
                                rest,
                                inside,
                                looked_at,
                                below,
                            )
                    }))
        }
    }
}

/// `**` below `folder`, the first of `segments`: no level, then every entry
/// read as `*` reads it (through a link too, as a shell with no `globstar`
/// does), and the same `**` in every folder below, never through a link.
fn deep_inside(
    folder: &Path,
    segments: &[Segment],
    inside: &Inside,
    looked_at: &mut usize,
    depth: usize,
) -> bool {
    // Each visit of a folder is a look, an empty one too, and a level of
    // depth, so no walk is free or bottomless.
    if depth > MAX_DEPTH || !spend(looked_at) {
        return false;
    }
    let below = depth + 1;
    let rest = segments.get(1..).unwrap_or_default();
    if !expands_inside(folder, rest, inside, looked_at, below) {
        return false;
    }
    let Some(names) = names_in(folder, looked_at) else {
        return false;
    };
    names.iter().all(|name| {
        if !entry_inside(folder, name, true, rest, inside, looked_at, below) {
            return false;
        }
        match checked_entry(folder, name, inside, true) {
            Some(Entry::Folder(path)) if !is_link(&folder.join(name)) => {
                deep_inside(&path, segments, inside, looked_at, below)
            }
            _ => true,
        }
    })
}

/// What an entry is, once it is known to be inside.
enum Entry {
    Folder(PathBuf),
    Other,
}

/// Checks the entry `name` of `folder`, and goes on into it when it is a
/// folder and the pattern goes on. `listed` says the name came from the
/// folder's own listing, so it must be there.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn entry_inside(
    folder: &Path,
    name: &OsStr,
    listed: bool,
    rest: &[Segment],
    inside: &Inside,
    looked_at: &mut usize,
    depth: usize,
) -> bool {
    match checked_entry(folder, name, inside, listed) {
        Some(Entry::Folder(path)) => expands_inside(&path, rest, inside, looked_at, depth),
        Some(Entry::Other) => true,
        None => false,
    }
}

/// The entry `name` of `folder` when it is inside: itself when it is not a
/// link, the place the link leads to when it is. `None` when it is outside or
/// cannot be confirmed. A name a pattern spells that is not there is no read;
/// one just listed that is not there cannot be confirmed (`listed`).
fn checked_entry(folder: &Path, name: &OsStr, inside: &Inside, listed: bool) -> Option<Entry> {
    let path = folder.join(name);
    let kind = match fs::symlink_metadata(&path) {
        Ok(meta) => meta.file_type(),
        Err(error) if is_absent(&error) && !listed => return Some(Entry::Other),
        Err(_) => return None,
    };
    if kind.is_symlink() || name == OsStr::new(".") || name == OsStr::new("..") {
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

/// The names of the entries of `folder`. The listing is one look, an empty one
/// too, and each entry is one more. A folder that is not there has none (a
/// pattern in it picks nothing). `None` when the folder cannot be listed or
/// there is no room to look at it.
fn names_in(folder: &Path, looked_at: &mut usize) -> Option<Vec<OsString>> {
    if !spend(looked_at) {
        return None;
    }
    let listing = match fs::read_dir(folder) {
        Ok(listing) => listing,
        Err(error) if is_absent(&error) => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut names = Vec::new();
    for entry in listing {
        if !spend(looked_at) {
            return None;
        }
        names.push(entry.ok()?.file_name());
    }
    Some(names)
}

#[cfg(test)]
mod tests;
