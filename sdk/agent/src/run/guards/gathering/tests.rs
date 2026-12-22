//! Tests of the gathering guard: what counts as progress, and when a read is refused.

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
    let real_path = dunce::canonicalize(real.path()).expect("canonical");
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
fn returned_of_size(path: &str, (from, to, total): (usize, usize, usize), bytes: usize) -> String {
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
