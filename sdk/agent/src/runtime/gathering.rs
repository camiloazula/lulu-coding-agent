//! What a turn's gathering brought, and the limit on a run of calls that
//! brought nothing (`docs/design/weak-model-guards.md`, "Gathering calls").
//!
//! A gathering call is progress when what it returned is something the turn
//! has not seen: a line of a file not returned before, or one whose text
//! changed; a line of a search, a listing or a command's output not seen
//! before. It is keyed by what came back and never by how it was asked, so
//! varying the arguments of a re-read earns nothing. After
//! [`NO_PROGRESS_LIMIT`] calls in a row that brought nothing, a call known
//! beforehand to bring nothing (a `read` of lines already returned, in a file
//! that has not changed on disk) is refused; at [`NO_PROGRESS_STOP`] the
//! gathering tools are no longer offered. Progress, and any change of the
//! workspace, start the count over.
//!
//! What the turn has seen is what the model still has: a result shed from a
//! request is forgotten ([`Gathering::forget`]), so the re-run its stub invites
//! brings something new.
//!
//! What the turn has seen is the run's own, as the repeat guard's counts are.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use capabilities_core::guard_paths::tool_home;
use capabilities_core::workspace_fs::tool_path;
use capabilities_core::{ShellLine, ToolIdentity};
use serde_json::Value;

use super::{NO_PROGRESS_LIMIT, NO_PROGRESS_NOTICE_AT, NO_PROGRESS_STOP};

/// The fields of a result's `data` that hold what the call found, in the
/// tools' own words: a command's `output`, a search's `hits`, a map, a page's
/// `content`. What else `data` holds (counts, the scope searched, a hint) is
/// the same for a search that found nothing and for one that found it, so it
/// is no finding.
const FOUND: [&str; 7] = [
    "output",
    "hits",
    "map",
    "directories",
    "excerpt",
    "content",
    "results",
];

/// A file as the disk had it when a `read` served it: its size and the time
/// it was last written. A file that has another is not what was read.
type Stamp = (u64, Option<SystemTime>);

/// A gathering call, as the gathering state reads it.
#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    /// The tool that runs, whatever name the model gave it.
    pub(super) tool: Option<ToolIdentity>,
    pub(super) args: &'a Value,
    /// The workspace's roots, so an absolute path and a relative one are one
    /// file. `read` starts a relative path at the first.
    pub(super) roots: &'a [PathBuf],
    /// The folder the shell's next command runs in: where a relative path of
    /// a `bash` line starts. `None` before its first command, when it is the
    /// first root.
    pub(super) cwd: Option<&'a Path>,
}

impl Call<'_> {
    /// Where a relative path of this call starts: the shell's folder for a
    /// `bash` line, the first root for a `read`, which resolves against it
    /// alone.
    fn base(&self) -> Option<&Path> {
        let root = self.roots.first().map(PathBuf::as_path);
        if self.tool == Some(ToolIdentity::Bash) {
            self.cwd.or(root)
        } else {
            root
        }
    }

    /// The place the path `spelled` names, as the tools place it: `~` is the
    /// home folder, a relative path starts at [`Self::base`], `.` and `..`
    /// are folded.
    fn place(&self, spelled: &str) -> PathBuf {
        tool_path(
            self.base().unwrap_or_else(|| Path::new("")),
            tool_home().as_deref(),
            Path::new(spelled),
        )
    }

    /// The key of the file `spelled` names: as the repeat guard keys one
    /// (`./src/../a.rs` is `a.rs`), a place under the first root is the
    /// relative path from it, and any other place (the second root's, a
    /// folder the shell moved to outside it) is its absolute path, so two
    /// roots' `src/lib.rs` are two files.
    pub(super) fn key(&self, spelled: &str) -> String {
        let place = self.place(spelled);
        match self.roots.first().and_then(|root| under(&place, root)) {
            Some(rest) if rest.as_os_str().is_empty() => ".".to_string(),
            Some(rest) => rest.to_string_lossy().into_owned(),
            None => place.to_string_lossy().into_owned(),
        }
    }

    /// The file's size and time of writing now, `None` when it has none (a
    /// missing file, or one this process cannot ask about).
    fn stamp(&self, spelled: &str) -> Option<Stamp> {
        let metadata = std::fs::metadata(self.place(spelled)).ok()?;
        Some((metadata.len(), metadata.modified().ok()))
    }
}

/// `place` relative to `root`, when it is under it, however either is
/// spelled. The shell reports the folder it ends in as the file system names
/// it, and a root can be spelled by a link (`/var` is `/private/var` on
/// macOS, where a temp folder lies), so a lexical test alone would key one
/// file by two spellings, one before the shell's first command and another
/// after it.
fn under(place: &Path, root: &Path) -> Option<PathBuf> {
    if let Ok(rest) = place.strip_prefix(root) {
        return Some(rest.to_path_buf());
    }
    let root = root.canonicalize().ok()?;
    if let Ok(rest) = place.strip_prefix(&root) {
        return Some(rest.to_path_buf());
    }
    // The place spelled by a link: the file system's name for its deepest
    // folder that exists, and the rest as it is.
    let mut tail = PathBuf::new();
    let mut head = place;
    loop {
        let name = head.file_name()?;
        tail = Path::new(name).join(tail);
        head = head.parent()?;
        if let Ok(real) = head.canonicalize() {
            return real
                .join(tail)
                .strip_prefix(&root)
                .ok()
                .map(Path::to_path_buf);
        }
    }
}

/// The `path` a call names, when it names one.
fn path_arg(args: &Value) -> Option<&str> {
    let path = args.get("path")?.as_str()?.trim();
    (!path.is_empty()).then_some(path)
}

/// The gathering call whose result last returned a line: the count of calls
/// observed when it was, so that one result is told from another whatever id
/// or arguments the calls had. A line is forgotten with its owner's result.
type Owner = u64;

/// Gathering in one run: the streak of calls that brought nothing, and what
/// the turn has seen.
#[derive(Debug, Default)]
pub(super) struct Gathering {
    /// Gathering calls in a row that brought nothing new (a refused one
    /// counts: it was one).
    streak: u32,
    /// The notice at [`NO_PROGRESS_NOTICE_AT`] has been given in this streak:
    /// one notice a streak.
    noticed: bool,
    seen: Seen,
    /// The gathering calls observed.
    observed: Owner,
}

impl Gathering {
    /// The calls in a row that brought nothing new.
    pub(super) fn streak(&self) -> u32 {
        self.streak
    }

    /// Whether a call known beforehand to bring nothing is refused now: the
    /// streak is at the limit and `call` would return only what the turn has.
    pub(super) fn refuses(&self, call: Call<'_>) -> bool {
        self.streak >= NO_PROGRESS_LIMIT && self.seen.would_return_only_seen(call)
    }

    /// Whether the streak ended the gathering: requests stop offering the
    /// gathering tools and no gathering call runs until the workspace
    /// changes (a call that runs brings progress or adds to the streak, and
    /// none runs).
    pub(super) fn stopped(&self) -> bool {
        self.streak >= NO_PROGRESS_STOP
    }

    /// A gathering call that ran, and what it returned. Progress ends the
    /// streak. The owner returned names the call's result, to forget it by.
    pub(super) fn observe(&mut self, call: Call<'_>, result: &str) -> Owner {
        self.observed += 1;
        if self.seen.take_in(call, result, self.observed) {
            self.streak = 0;
            self.noticed = false;
        } else {
            self.streak += 1;
        }
        self.observed
    }

    /// The result of the call `owner` is no longer in the request: the model
    /// does not have what it returned, so the turn has not seen it, and the
    /// re-run the stub invites brings something new. Only what that result
    /// was the last to return goes: a line a later result returned again is
    /// still in the request, and sheds go oldest first.
    pub(super) fn forget(&mut self, owner: Owner) {
        self.seen.forget(owner);
    }

    /// A gathering call was refused: it brought nothing, so it is in the
    /// streak, which a model that goes on sending them ends at the stop.
    pub(super) fn refused(&mut self) {
        self.streak += 1;
    }

    /// The workspace changed: nothing the turn saw is known to hold, and the
    /// streak starts over, with its notice.
    pub(super) fn restart(&mut self) {
        *self = Self::default();
    }

    /// The notice to give now, once a streak: the calls made with nothing
    /// new and the calls like them that will still run, when the streak has
    /// reached [`NO_PROGRESS_NOTICE_AT`] and not the limit (a batch that
    /// jumps past it is not told of a limit that is passed).
    pub(super) fn notice(&mut self) -> Option<(u32, u32)> {
        if self.noticed || self.streak < NO_PROGRESS_NOTICE_AT || self.streak >= NO_PROGRESS_LIMIT {
            return None;
        }
        self.noticed = true;
        Some((self.streak, NO_PROGRESS_LIMIT - self.streak))
    }
}

/// What the turn has had returned.
#[derive(Debug, Default)]
struct Seen {
    /// What each file a `read` returned lines of looked like, by the file's
    /// key.
    files: HashMap<String, FileSeen>,
    /// A hash of every line of text any gathering call returned (a `read`'s
    /// without its number), so that `cat f` after `read f` has nothing new,
    /// and the result that last returned it.
    lines: HashMap<u64, Owner>,
}

/// What `read`s of one file returned: its length and, by line number, a hash
/// of each line's text, and how the disk had the file when it was last read.
#[derive(Debug, Default)]
struct FileSeen {
    total: usize,
    bytes: usize,
    stamp: Option<Stamp>,
    /// By number: a hash of the line's text, and the result that last
    /// returned it.
    lines: BTreeMap<usize, (u64, Owner)>,
}

impl FileSeen {
    /// Whether every line of `from..=to` was returned.
    fn has(&self, from: usize, to: usize) -> bool {
        (from..=to).all(|line| self.lines.contains_key(&line))
    }
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The `data` of a `read` result that served something, and whether that is a
/// directory's listing (which has no line numbers: its entries are found
/// like any text). `None` for an error, or what is no envelope.
fn served(result: &str) -> Option<(Value, bool)> {
    let mut value: Value = serde_json::from_str(result).ok()?;
    let failed = value.get("error").is_some_and(|error| !error.is_null())
        || value.get("code").and_then(Value::as_str) == Some("error");
    let is_dir = value
        .get("summary")
        .and_then(Value::as_str)
        .is_some_and(|summary| summary.starts_with("DIR "));
    if failed {
        return None;
    }
    value.get_mut("data").map(|data| (data.take(), is_dir))
}

/// The lines of an excerpt written as `N: text`, by number. The excerpt of a
/// range over the size limit keeps its head and tail around a marker
/// (`…[N chars omitted …]…`): the line before the marker and the one after
/// it are cut, and what is left of a cut line is no line (the tail of
/// `107: x` can read `7: x`), so neither is one, nor is the marker.
fn numbered_lines(excerpt: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = excerpt.lines().collect();
    let marker = lines
        .iter()
        .position(|line| line.starts_with("…[") && line.contains(" chars omitted"));
    lines
        .iter()
        .enumerate()
        .filter(|(at, _)| marker.is_none_or(|marker| *at + 1 != marker && *at != marker + 1))
        .filter_map(|(_, line)| {
            let (number, text) = line.split_once(':')?;
            let number = number.parse::<usize>().ok()?;
            Some((number, text.strip_prefix(' ').unwrap_or(text)))
        })
        .collect()
}

/// What a result found, as the lines of text it holds. An envelope that is
/// an error (a missing file, a command that exited non-zero, a refusal)
/// found nothing. Otherwise [`FOUND`]'s fields of its `data`, or every string
/// in `data` when it has none of them; a result that is no envelope (a tool of
/// someone else's that answers in text) is its own lines.
fn found_lines(result: &str) -> Vec<String> {
    fn strings(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
            Value::Object(map) => map.values().for_each(|item| strings(item, out)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    match serde_json::from_str::<Value>(result) {
        Ok(value @ Value::Object(_)) => {
            let failed = value.get("error").is_some_and(|error| !error.is_null())
                || value.get("code").and_then(Value::as_str) == Some("error");
            if failed {
                return Vec::new();
            }
            let data = value.get("data").unwrap_or(&value);
            let named: Vec<&Value> = FOUND.iter().filter_map(|field| data.get(field)).collect();
            if named.is_empty() {
                strings(data, &mut texts);
            } else {
                for field in named {
                    strings(field, &mut texts);
                }
            }
        }
        _ => texts.push(result.to_string()),
    }
    texts
        .iter()
        .flat_map(|text| text.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The one file a `bash` line prints whole: `cat PATH` and nothing else on
/// the line (no flag, which changes what is printed).
fn cat_target(command: &str) -> Option<String> {
    let line = ShellLine::parse(command);
    if line.unmodelled || line.moves {
        return None;
    }
    let [words] = line.commands.as_slice() else {
        return None;
    };
    let [program, path] = words.as_slice() else {
        return None;
    };
    (program.rsplit('/').next() == Some("cat") && !path.starts_with('-')).then(|| path.clone())
}

impl Seen {
    /// Whether `call` would return only lines this turn has had returned,
    /// from what its arguments say: a `read` of a range that was returned,
    /// and `cat` of a file that was returned whole, in a file the disk still
    /// has as it was read. A call whose result cannot be known beforehand is
    /// not one.
    fn would_return_only_seen(&self, call: Call<'_>) -> bool {
        match call.tool {
            Some(ToolIdentity::Read) => self.read_is_seen(call),
            Some(ToolIdentity::Bash) => call
                .args
                .get("command")
                .and_then(Value::as_str)
                .and_then(cat_target)
                .is_some_and(|path| {
                    self.files.get(&call.key(&path)).is_some_and(|file| {
                        file.stamp == call.stamp(&path) && file.has(1, file.total)
                    })
                }),
            _ => false,
        }
    }

    /// Whether every line a `read` would serve was returned: the range
    /// clamped to the file, the whole file without one. A file known to be
    /// empty, or a range that clamps to nothing, returns nothing. A file the
    /// disk has otherwise than when it was read is not seen: it is read
    /// again.
    fn read_is_seen(&self, call: Call<'_>) -> bool {
        let Some(path) = path_arg(call.args) else {
            return false;
        };
        let Some(file) = self.files.get(&call.key(path)) else {
            return false;
        };
        if file.stamp != call.stamp(path) {
            return false;
        }
        let line = |name: &str| match call.args.get(name) {
            None | Some(Value::Null) => Some(None),
            Some(value) => value.as_i64().map(Some),
        };
        // Arguments the tool would not decode are no known repeat.
        let (Some(start), Some(end)) = (line("start_line"), line("end_line")) else {
            return false;
        };
        let total = file.total;
        // Only a file that is empty is kept with no lines.
        if total == 0 {
            return true;
        }
        // A read of a large file with no range returns its head and tail,
        // lines this code does not guess: it is seen when the file is whole.
        let clamp = |n: i64| usize::try_from(n.max(1)).unwrap_or(usize::MAX).min(total);
        let (from, to) = (start.map_or(1, clamp), end.map_or(total, clamp));
        to < from || file.has(from, to)
    }

    /// Take what a gathering call returned, as the result `owner`, into what
    /// the turn has seen, and say whether any of it was new.
    fn take_in(&mut self, call: Call<'_>, result: &str, owner: Owner) -> bool {
        if call.tool == Some(ToolIdentity::Read) {
            if let (Some(path), Some((data, is_dir))) = (path_arg(call.args), served(result)) {
                let key = call.key(path);
                return if is_dir {
                    self.take_in_listing(&key, &data, owner)
                } else {
                    self.take_in_read(key, call.stamp(path), &data, owner)
                };
            }
        }
        let mut new = false;
        for line in found_lines(result) {
            new |= self.lines.insert(hash_of(&line), owner).is_none();
        }
        new
    }

    /// A directory's listing: each entry is a place under the directory, so
    /// the same layout under another directory (a sibling crate's `src`) is
    /// new.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn take_in_listing(&mut self, key: &str, data: &Value, owner: Owner) -> bool {
        let excerpt = data.get("excerpt").and_then(Value::as_str).unwrap_or("");
        let mut new = false;
        for entry in excerpt.lines().map(str::trim).filter(|e| !e.is_empty()) {
            new |= self
                .lines
                .insert(hash_of(&format!("{key}/{entry}")), owner)
                .is_none();
        }
        new
    }

    /// What a `read` of the file `key` returned: new when the file was not
    /// read before or a line it holds was not returned before, or the file
    /// is no longer what it was (its length, its size on disk, the time it
    /// was written or the text of a line differ), and what was seen of it is
    /// forgotten. A read that served no line (a file too large to open at
    /// all) is kept of nothing, and an empty file is kept as one.
    fn take_in_read(
        &mut self,
        key: String,
        stamp: Option<Stamp>,
        data: &Value,
        owner: Owner,
    ) -> bool {
        let excerpt = data.get("excerpt").and_then(Value::as_str).unwrap_or("");
        let count = |field: &str| {
            data.get(field)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0)
        };
        let (total, bytes) = (count("lines"), count("bytes"));
        let returned = numbered_lines(excerpt);
        if returned.is_empty() && !(total == 0 && bytes == 0) {
            return false;
        }
        let Self { files, lines } = self;
        let prior = files.get(&key);
        let changed = prior.is_some_and(|file| {
            file.total != total
                || file.bytes != bytes
                || file.stamp != stamp
                || returned.iter().any(|(n, text)| {
                    file.lines
                        .get(n)
                        .is_some_and(|(seen, _)| *seen != hash_of(text))
                })
        });
        let mut new = changed || prior.is_none();
        let file = files.entry(key).or_default();
        if changed {
            file.lines.clear();
        }
        file.total = total;
        file.bytes = bytes;
        file.stamp = stamp;
        for (number, text) in &returned {
            let hash = hash_of(text);
            let before = file.lines.insert(*number, (hash, owner));
            new |= before.map(|(seen, _)| seen) != Some(hash);
            let text = text.trim();
            if !text.is_empty() {
                lines.insert(hash_of(text), owner);
            }
        }
        new
    }

    /// Forget what the result `owner` was the last to return.
    fn forget(&mut self, owner: Owner) {
        for file in self.files.values_mut() {
            file.lines.retain(|_, (_, last)| *last != owner);
        }
        self.lines.retain(|_, last| *last != owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A root spelled by a link and the folder the shell reports for it (as
    /// the file system names it, `/private/var` for `/var` on macOS) key one
    /// file once.
    #[cfg(unix)]
    #[test]
    fn a_root_spelled_by_a_link_keys_a_file_as_its_real_folder_does() {
        let real = tempfile::tempdir().expect("a folder");
        let holder = tempfile::tempdir().expect("a folder");
        let link = holder.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).expect("a link");
        let real_path = real.path().canonicalize().expect("canonical");
        let roots = [link.clone()];
        let args = json!({});
        let key = |cwd: Option<&Path>, spelled: &str| {
            Call {
                tool: Some(ToolIdentity::Bash),
                args: &args,
                roots: &roots,
                cwd,
            }
            .key(spelled)
        };
        assert_eq!(key(None, "a.log"), "a.log");
        assert_eq!(key(Some(&real_path), "a.log"), "a.log");
        assert_eq!(key(Some(&real_path), "."), ".");
        // The link spelled in the call, and a file that does not exist yet.
        let spelled = link.join("b/a.log");
        assert_eq!(key(Some(&real_path), spelled.to_str().unwrap()), "b/a.log");
        // Another folder stays its own.
        assert!(key(Some(&real_path), "/etc/hosts").starts_with('/'));
    }

    fn read(path: &str, from: Option<u32>, to: Option<u32>) -> Value {
        let mut args = json!({ "path": path });
        if let Some(from) = from {
            args["start_line"] = json!(from);
        }
        if let Some(to) = to {
            args["end_line"] = json!(to);
        }
        args
    }

    /// The result of a `read` of `path` returning lines `from..=to` of a file
    /// of `total` lines, line `n` saying `text(n)`.
    fn returned(
        path: &str,
        (from, to, total): (usize, usize, usize),
        text: &dyn Fn(usize) -> String,
    ) -> String {
        let excerpt: Vec<String> = (from..=to).map(|n| format!("{n}: {}", text(n))).collect();
        json!({
            "code": "ok",
            "summary": format!("FILE {path} (lines {from}-{to} of {total})"),
            "data": {
                "path": path, "lines": total, "bytes": 0,
                "excerpt": excerpt.join("\n"), "excerpt_range": [from, to],
            },
        })
        .to_string()
    }

    fn same(n: usize) -> String {
        format!("line {n}")
    }

    fn call<'a>(tool: ToolIdentity, args: &'a Value, roots: &'a [PathBuf]) -> Call<'a> {
        Call {
            tool: Some(tool),
            args,
            roots,
            cwd: None,
        }
    }

    /// Observe a `read`; the owner of its result.
    fn observe_read(gathering: &mut Gathering, args: &Value, result: &str) -> Owner {
        gathering.observe(call(ToolIdentity::Read, args, &[]), result)
    }

    fn would_refuse(gathering: &Gathering, args: &Value) -> bool {
        gathering.refuses(call(ToolIdentity::Read, args, &[]))
    }

    /// A file read in pieces is progress for each new piece, and a re-read of
    /// lines returned is none, however the range is asked for.
    #[test]
    fn a_read_is_progress_only_for_lines_not_returned_before() {
        let mut gathering = Gathering::default();
        let first = read("a.rs", Some(1), Some(100));
        observe_read(
            &mut gathering,
            &first,
            &returned("a.rs", (1, 100, 300), &same),
        );
        assert_eq!(gathering.streak(), 0);
        let second = read("a.rs", Some(101), Some(237));
        observe_read(
            &mut gathering,
            &second,
            &returned("a.rs", (101, 237, 300), &same),
        );
        assert_eq!(gathering.streak(), 0, "a second page is new");
        let inside = read("a.rs", Some(50), Some(150));
        observe_read(
            &mut gathering,
            &inside,
            &returned("a.rs", (50, 150, 300), &same),
        );
        assert_eq!(gathering.streak(), 1, "lines 50-150 were all returned");
        let beyond = read("a.rs", Some(200), Some(238));
        observe_read(
            &mut gathering,
            &beyond,
            &returned("a.rs", (200, 238, 300), &same),
        );
        assert_eq!(gathering.streak(), 0, "one line further is new");
    }

    /// A line whose text is not what it was means the file changed: it is
    /// progress, and what was seen of the file is forgotten.
    #[test]
    fn a_changed_file_is_progress_and_forgets_what_was_seen_of_it() {
        let mut gathering = Gathering::default();
        let all = read("a.rs", None, None);
        observe_read(&mut gathering, &all, &returned("a.rs", (1, 10, 10), &same));
        observe_read(&mut gathering, &all, &returned("a.rs", (1, 10, 10), &same));
        assert_eq!(gathering.streak(), 1);
        let line_5 = read("a.rs", Some(5), Some(5));
        let edited = returned("a.rs", (5, 5, 10), &|_| "edited".into());
        observe_read(&mut gathering, &line_5, &edited);
        assert_eq!(gathering.streak(), 0, "a line that says something else");
        gathering.streak = NO_PROGRESS_LIMIT;
        // Lines 1-4 were seen before the change, which forgot them.
        assert!(!would_refuse(&gathering, &read("a.rs", Some(1), Some(4))));
        assert!(would_refuse(&gathering, &line_5));
    }

    /// Only a streak at the limit refuses, and only a call whose lines were
    /// all returned: the length of the file comes from what was returned.
    #[test]
    fn a_read_of_returned_lines_is_refused_only_at_the_limit() {
        let mut gathering = Gathering::default();
        let args = read("a.rs", Some(1), Some(10));
        observe_read(&mut gathering, &args, &returned("a.rs", (1, 10, 10), &same));
        for n in 0..NO_PROGRESS_LIMIT {
            assert!(!would_refuse(&gathering, &args), "call {n}");
            // Asked another way each time: the same ten lines.
            let again = read("./a.rs", None, Some(10 + n));
            observe_read(
                &mut gathering,
                &again,
                &returned("a.rs", (1, 10, 10), &same),
            );
        }
        assert_eq!(gathering.streak(), NO_PROGRESS_LIMIT);
        assert!(would_refuse(&gathering, &args));
        assert!(would_refuse(&gathering, &read("a.rs", None, None)));
        assert!(would_refuse(&gathering, &read("a.rs", Some(8), Some(9999))));
        assert!(
            !would_refuse(&gathering, &read("b.rs", None, None)),
            "a file not read is new"
        );
        let undecodable = json!({"path": "a.rs", "start_line": "x"});
        assert!(!would_refuse(&gathering, &undecodable));
    }

    /// A miss and an empty result are no progress, and a call refused is in
    /// the streak.
    #[test]
    fn a_miss_and_an_empty_result_are_no_progress() {
        let mut gathering = Gathering::default();
        let missing = read("nope.rs", None, None);
        let miss = json!({"code": "error", "summary": "file not found", "error": "no file"});
        observe_read(&mut gathering, &missing, &miss.to_string());
        assert_eq!(gathering.streak(), 1);
        let search = json!({"pattern": "zzz"});
        let search = call(ToolIdentity::TextSearch, &search, &[]);
        let empty = json!({
            "code": "ok",
            "summary": "0 hit(s) across 40 file(s)",
            "data": {"hits": "", "count": 0, "zero_result_scope": "searched `src`"},
        })
        .to_string();
        gathering.observe(search, &empty);
        gathering.observe(search, &empty);
        assert_eq!(gathering.streak(), 3);
        gathering.refused();
        assert_eq!(gathering.streak(), 4);
        let found = json!({
            "code": "ok",
            "summary": "1 hit(s)",
            "data": {"hits": "src/a.rs:1: zzz", "count": 1},
        })
        .to_string();
        gathering.observe(search, &found);
        assert_eq!(gathering.streak(), 0);
        gathering.observe(search, &found);
        assert_eq!(gathering.streak(), 1, "the same hits again");
    }

    /// `cat f` after `read f` has nothing new, and is known to have not.
    #[test]
    fn cat_of_a_file_read_whole_is_a_repeat() {
        let mut gathering = Gathering::default();
        let whole = read("a.rs", None, None);
        observe_read(&mut gathering, &whole, &returned("a.rs", (1, 3, 3), &same));
        let cat = json!({"command": "cat a.rs"});
        let printed = json!({
            "code": "ok", "summary": "exit=0",
            "data": {"exit": 0, "output": "line 1\nline 2\nline 3\n"},
        })
        .to_string();
        for _ in 0..NO_PROGRESS_LIMIT {
            gathering.observe(call(ToolIdentity::Bash, &cat, &[]), &printed);
        }
        assert_eq!(gathering.streak(), NO_PROGRESS_LIMIT);
        let refuses = |command: &str| {
            let args = json!({ "command": command });
            gathering.refuses(call(ToolIdentity::Bash, &args, &[]))
        };
        assert!(refuses("cat ./a.rs"));
        assert!(!refuses("cat a.rs b.rs"), "two files");
        assert!(!refuses("cat -n a.rs"), "a flag changes the output");
        assert!(!refuses("cat b.rs"), "a file not read");
        assert!(!refuses("ls"));
    }

    /// An absolute path under a root is the file the relative path names.
    #[test]
    fn an_absolute_path_is_the_file_under_the_root() {
        let roots = vec![PathBuf::from("/work/project")];
        let mut gathering = Gathering::default();
        let relative = read("src/a.rs", None, None);
        let result = returned("src/a.rs", (1, 3, 3), &same);
        gathering.observe(call(ToolIdentity::Read, &relative, &roots), &result);
        let absolute = read("/work/project/src/a.rs", Some(1), Some(3));
        let result = returned("/work/project/src/a.rs", (1, 3, 3), &same);
        gathering.observe(call(ToolIdentity::Read, &absolute, &roots), &result);
        assert_eq!(gathering.streak(), 1);
    }

    /// One notice a streak: not before two thirds, once, not when the limit
    /// is passed, and progress makes the next streak its own.
    #[test]
    fn the_notice_comes_once_a_streak() {
        let mut gathering = Gathering::default();
        let args = read("a.rs", None, None);
        let result = returned("a.rs", (1, 3, 3), &same);
        observe_read(&mut gathering, &args, &result);
        for _ in 1..NO_PROGRESS_NOTICE_AT {
            observe_read(&mut gathering, &args, &result);
            assert_eq!(gathering.notice(), None);
        }
        observe_read(&mut gathering, &args, &result);
        assert_eq!(
            gathering.notice(),
            Some((
                NO_PROGRESS_NOTICE_AT,
                NO_PROGRESS_LIMIT - NO_PROGRESS_NOTICE_AT
            ))
        );
        observe_read(&mut gathering, &args, &result);
        assert_eq!(gathering.notice(), None, "once");
        let other = read("b.rs", None, None);
        let other_result = returned("b.rs", (1, 3, 3), &same);
        observe_read(&mut gathering, &other, &other_result);
        assert_eq!(gathering.streak(), 0);
        for _ in 0..=NO_PROGRESS_NOTICE_AT {
            observe_read(&mut gathering, &other, &other_result);
        }
        assert!(gathering.notice().is_some(), "the next streak has its own");

        let mut jumped = Gathering {
            streak: NO_PROGRESS_LIMIT,
            ..Gathering::default()
        };
        assert_eq!(jumped.notice(), None);
    }

    /// The stop is twice the limit, and a change starts everything over.
    #[test]
    fn the_stop_comes_at_twice_the_limit_and_a_change_ends_it() {
        let mut gathering = Gathering::default();
        for _ in 0..NO_PROGRESS_STOP - 1 {
            gathering.refused();
        }
        assert!(!gathering.stopped());
        gathering.refused();
        assert!(gathering.stopped());
        assert_eq!(NO_PROGRESS_STOP, 2 * NO_PROGRESS_LIMIT);
        gathering.restart();
        assert!(!gathering.stopped());
        assert_eq!(gathering.streak(), 0);
    }

    /// Like [`returned`], for a file of `bytes` bytes.
    fn returned_of_size(
        path: &str,
        (from, to, total): (usize, usize, usize),
        bytes: usize,
    ) -> String {
        let mut result: Value = serde_json::from_str(&returned(path, (from, to, total), &same))
            .expect("the fixture is JSON");
        result["data"]["bytes"] = json!(bytes);
        result.to_string()
    }

    fn at_limit(gathering: &mut Gathering) {
        for _ in 0..NO_PROGRESS_LIMIT {
            gathering.refused();
        }
    }

    /// What a result shed from the request is: forgotten, so the re-run its
    /// stub invites is progress, and a read of the same lines is no longer
    /// known to bring nothing. Search lines are forgotten the same way.
    #[test]
    fn what_a_shed_result_returned_is_forgotten() {
        let mut gathering = Gathering::default();
        let first = read("a.rs", Some(1), Some(10));
        let result = returned("a.rs", (1, 10, 10), &same);
        let owner = observe_read(&mut gathering, &first, &result);
        at_limit(&mut gathering);
        assert!(would_refuse(&gathering, &first));
        gathering.forget(owner);
        assert!(!would_refuse(&gathering, &first), "its lines were left out");
        observe_read(&mut gathering, &first, &result);
        assert_eq!(gathering.streak(), 0, "the re-run is new");
        at_limit(&mut gathering);
        assert!(would_refuse(&gathering, &first), "and is had again");

        gathering.restart();
        let search = json!({"pattern": "zzz"});
        let search_call = call(ToolIdentity::TextSearch, &search, &[]);
        let found = json!({
            "code": "ok", "summary": "1 hit(s)",
            "data": {"hits": "src/a.rs:1: zzz", "count": 1},
        })
        .to_string();
        let hits = gathering.observe(search_call, &found);
        assert_eq!(gathering.streak(), 0);
        gathering.observe(search_call, &found);
        assert_eq!(gathering.streak(), 1, "the same hits");
        gathering.forget(hits);
        // The second search owns the hits now: the first result's shed leaves
        // them.
        gathering.observe(search_call, &found);
        assert_eq!(gathering.streak(), 2);
        gathering.forget(99);
    }

    /// A line is forgotten with the result that last returned it: a result
    /// shed that a later one served the same lines again leaves them, since
    /// the later is still in the request. A no-range read of a large file
    /// returns lines an earlier range did.
    #[test]
    fn a_line_a_later_result_returned_again_is_not_forgotten_with_the_earlier() {
        let mut gathering = Gathering::default();
        let range = read("a.rs", Some(1), Some(100));
        let first = observe_read(
            &mut gathering,
            &range,
            &returned("a.rs", (1, 100, 300), &same),
        );
        let whole = read("a.rs", None, None);
        let second = observe_read(
            &mut gathering,
            &whole,
            &returned("a.rs", (1, 150, 300), &same),
        );
        at_limit(&mut gathering);
        assert!(would_refuse(&gathering, &range));
        gathering.forget(first);
        assert!(
            would_refuse(&gathering, &range),
            "the later result has them"
        );
        assert!(!would_refuse(&gathering, &read("a.rs", Some(1), Some(300))));
        gathering.forget(second);
        assert!(!would_refuse(&gathering, &range), "no result has them now");
    }

    /// Two results of one call (the same arguments, run twice) are two
    /// results: shedding the earlier leaves what the later returned.
    #[test]
    fn two_results_of_one_call_are_forgotten_one_at_a_time() {
        let mut gathering = Gathering::default();
        let args = read("a.rs", Some(1), Some(10));
        let result = returned("a.rs", (1, 10, 10), &same);
        let earlier = observe_read(&mut gathering, &args, &result);
        let later = observe_read(&mut gathering, &args, &result);
        assert_ne!(earlier, later);
        at_limit(&mut gathering);
        gathering.forget(earlier);
        assert!(would_refuse(&gathering, &args), "the later is still there");
        gathering.forget(later);
        assert!(!would_refuse(&gathering, &args));
    }

    /// `~` is the home folder, as the io tool places it: a file named from it
    /// has a stamp, and is the same file as its absolute path.
    #[test]
    fn a_home_path_is_placed_under_the_home_folder() {
        let Some(home) = tool_home() else {
            return;
        };
        let roots = vec![PathBuf::from("/work")];
        let args = read("~/notes/a.md", None, None);
        let place = call(ToolIdentity::Read, &args, &roots).place("~/notes/a.md");
        assert_eq!(place, home.join("notes/a.md"));
        let cat = json!({"command": "cat ~/a.md"});
        let place = Call {
            tool: Some(ToolIdentity::Bash),
            args: &cat,
            roots: &roots,
            cwd: Some(Path::new("/work/sub")),
        }
        .place("~/a.md");
        assert_eq!(place, home.join("a.md"), "not under the shell's folder");
    }

    /// The excerpt of a range over the size limit keeps its head and tail
    /// around a marker: the line either side of the marker is cut and is no
    /// line, and `107: x` cut to `7: x` is not line 7.
    #[test]
    fn the_lines_a_cut_excerpt_is_cut_at_are_no_lines() {
        let excerpt = "1: a\n2: b\n3: half a li\n…[9 chars omitted — hint]…\n7: x\n108: y\n109: z";
        assert_eq!(
            numbered_lines(excerpt),
            vec![(1, "a"), (2, "b"), (108, "y"), (109, "z")]
        );
        let whole = "1: a\n2: b\n3: c";
        assert_eq!(numbered_lines(whole).len(), 3, "no marker, no cut");
    }

    /// A range that was cut for size and the same file read in part are one
    /// file: alternating them is a streak, and does not read as the file
    /// changing at every call.
    #[test]
    fn a_range_cut_for_size_and_a_smaller_one_are_the_same_file() {
        let cut = {
            let mut lines: Vec<String> = (1..=112).map(|n| format!("{n}: line {n}")).collect();
            lines.push("113: line".into());
            lines.push("…[4000 chars omitted — hint]…".into());
            lines.push("7: line 247".into());
            lines.extend((248..=250).map(|n| format!("{n}: line {n}")));
            json!({
                "code": "ok", "summary": "FILE f.rs (lines 1-250 of 250; excerpt capped)",
                "data": {
                    "path": "f.rs", "lines": 250, "bytes": 9000,
                    "excerpt": lines.join("\n"), "excerpt_range": [1, 250],
                },
            })
            .to_string()
        };
        let part = {
            let mut result: Value =
                serde_json::from_str(&returned("f.rs", (1, 120, 250), &same)).expect("JSON");
            result["data"]["bytes"] = json!(9000);
            result.to_string()
        };
        let mut gathering = Gathering::default();
        let big = read("f.rs", Some(1), Some(250));
        let small = read("f.rs", Some(1), Some(120));
        observe_read(&mut gathering, &big, &cut);
        for _ in 0..NO_PROGRESS_LIMIT {
            observe_read(&mut gathering, &small, &part);
            observe_read(&mut gathering, &big, &cut);
        }
        assert!(
            gathering.streak() >= NO_PROGRESS_LIMIT,
            "{}",
            gathering.streak()
        );
        assert!(would_refuse(&gathering, &small));
        assert!(
            !would_refuse(&gathering, &big),
            "its middle was never returned"
        );
    }

    /// A file whose length or size changed is not what was read: what was
    /// seen of it is forgotten, though no line returned says it changed.
    #[test]
    fn a_file_that_grew_is_new_though_no_line_returned_differs() {
        let mut gathering = Gathering::default();
        let head = read("a.rs", Some(1), Some(3));
        observe_read(
            &mut gathering,
            &head,
            &returned_of_size("a.rs", (1, 3, 10), 100),
        );
        let tail = read("a.rs", Some(4), Some(5));
        observe_read(
            &mut gathering,
            &tail,
            &returned_of_size("a.rs", (4, 5, 10), 101),
        );
        at_limit(&mut gathering);
        assert!(!would_refuse(&gathering, &head), "lines 1-3 were forgotten");
        assert!(would_refuse(&gathering, &tail));
    }

    /// A read that served no line (a file too large to open without a range)
    /// is kept of nothing: the ranges that follow are read, not refused. A
    /// file that is empty is kept as one.
    #[test]
    fn a_file_too_large_to_open_is_not_a_file_seen() {
        let mut gathering = Gathering::default();
        at_limit(&mut gathering);
        let unranged = read("big.log", None, None);
        let too_large = json!({
            "code": "truncated", "summary": "large file (900000 bytes); pass start_line/end_line",
            "data": {
                "path": "big.log", "lines": 0, "bytes": 900_000,
                "excerpt": "", "excerpt_range": [0, 0],
            },
            "next": "Nothing was read.",
        })
        .to_string();
        observe_read(&mut gathering, &unranged, &too_large);
        at_limit(&mut gathering);
        assert!(!would_refuse(
            &gathering,
            &read("big.log", Some(1), Some(250))
        ));
        assert!(!would_refuse(&gathering, &unranged));

        let empty = json!({
            "code": "ok", "summary": "FILE e.txt (lines 1-0 of 0)",
            "data": {
                "path": "e.txt", "lines": 0, "bytes": 0,
                "excerpt": "", "excerpt_range": [1, 0],
            },
        })
        .to_string();
        observe_read(&mut gathering, &read("e.txt", None, None), &empty);
        at_limit(&mut gathering);
        assert!(would_refuse(&gathering, &read("e.txt", None, None)));
    }

    /// `read` starts a relative path at the first root alone: the same
    /// relative path in two roots is two files, and the second's is its
    /// absolute path.
    #[test]
    fn two_roots_files_of_one_relative_path_are_two_files() {
        let roots = vec![PathBuf::from("/work/a"), PathBuf::from("/work/b")];
        let mut gathering = Gathering::default();
        let first = read("src/lib.rs", None, None);
        let result = returned("src/lib.rs", (1, 3, 3), &same);
        gathering.observe(call(ToolIdentity::Read, &first, &roots), &result);
        let under_first = read("/work/a/src/lib.rs", None, None);
        gathering.observe(call(ToolIdentity::Read, &under_first, &roots), &result);
        assert_eq!(gathering.streak(), 1, "the first root's, either way");
        let second = read("/work/b/src/lib.rs", None, None);
        gathering.observe(call(ToolIdentity::Read, &second, &roots), &result);
        assert_eq!(gathering.streak(), 0, "the second root's is another file");
    }

    fn listing(path: &str, entries: &[&str]) -> String {
        json!({
            "code": "ok",
            "summary": format!("DIR {path} ({} entries)", entries.len()),
            "data": {
                "path": path, "lines": entries.len(), "bytes": 0,
                "excerpt": entries.join("\n"), "excerpt_range": [1, entries.len()],
            },
        })
        .to_string()
    }

    /// A directory's listing is its entries under it: sibling directories of
    /// one layout are each something new, and the same one again is not. A
    /// listing is no file read (it has no lines to be seen).
    #[test]
    fn a_listing_is_new_for_each_directory_it_lists() {
        let mut gathering = Gathering::default();
        for n in 0..17 {
            let path = format!("crates/c{n}");
            let args = read(&path, None, None);
            observe_read(
                &mut gathering,
                &args,
                &listing(&path, &["Cargo.toml", "src"]),
            );
            assert_eq!(gathering.streak(), 0, "{path}");
        }
        let again = read("crates/c3", None, None);
        observe_read(
            &mut gathering,
            &again,
            &listing("crates/c3", &["Cargo.toml", "src"]),
        );
        assert_eq!(gathering.streak(), 1);
        at_limit(&mut gathering);
        assert!(
            !would_refuse(&gathering, &again),
            "a listing is not known beforehand"
        );
    }

    /// A `cat` starts where the shell is: in the folder the shell moved to it
    /// is another file than the first root's of that name.
    #[test]
    fn cat_is_a_file_of_the_folder_the_shell_is_in() {
        let roots = vec![PathBuf::from("/work")];
        let mut gathering = Gathering::default();
        let whole = read("a.rs", None, None);
        let result = returned("a.rs", (1, 3, 3), &same);
        gathering.observe(call(ToolIdentity::Read, &whole, &roots), &result);
        at_limit(&mut gathering);
        let refuses = |command: &str, cwd: Option<&str>| {
            let args = json!({ "command": command });
            let cwd = cwd.map(Path::new);
            gathering.refuses(Call {
                tool: Some(ToolIdentity::Bash),
                args: &args,
                roots: &roots,
                cwd,
            })
        };
        assert!(refuses("cat a.rs", None), "the shell is in the root");
        assert!(refuses("cat a.rs", Some("/work")));
        assert!(!refuses("cat a.rs", Some("/work/sub")), "sub/a.rs");
        assert!(refuses("cat ../a.rs", Some("/work/sub")), "a.rs again");
        assert!(refuses("cat /work/a.rs", Some("/work/sub")));
    }

    /// A file the disk has otherwise than when it was read is read again, not
    /// refused: its size or its time of writing changed, or it is gone.
    #[test]
    fn a_file_changed_on_disk_is_never_refused() {
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let roots = vec![dir.path().to_path_buf()];
        let file = dir.path().join("a.rs");
        std::fs::write(&file, "line 1\nline 2\nline 3\n").expect("write");
        let mut gathering = Gathering::default();
        let whole = read("a.rs", None, None);
        let result = returned("a.rs", (1, 3, 3), &same);
        gathering.observe(call(ToolIdentity::Read, &whole, &roots), &result);
        at_limit(&mut gathering);
        let cat = json!({"command": "cat a.rs"});
        let refuses = |gathering: &Gathering| {
            (
                gathering.refuses(call(ToolIdentity::Read, &whole, &roots)),
                gathering.refuses(call(ToolIdentity::Bash, &cat, &roots)),
            )
        };
        assert_eq!(refuses(&gathering), (true, true), "as it was read");

        // The same size, written later.
        let handle = std::fs::File::options()
            .write(true)
            .open(&file)
            .expect("open");
        handle
            .set_modified(SystemTime::now() + std::time::Duration::from_secs(60))
            .expect("set the time");
        assert_eq!(refuses(&gathering), (false, false), "written since");

        gathering.observe(call(ToolIdentity::Read, &whole, &roots), &result);
        at_limit(&mut gathering);
        assert_eq!(refuses(&gathering), (true, true), "read as it is now");
        std::fs::write(&file, "line 1\nline 2\nline 3\nline 4\n").expect("write");
        assert_eq!(refuses(&gathering), (false, false), "longer");
        std::fs::remove_file(&file).expect("remove");
        assert_eq!(refuses(&gathering), (false, false), "gone");
    }
}
