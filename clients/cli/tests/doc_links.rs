//! The docs keep their promises: a link lands, a citation names a section, and
//! a design page describes what is built.
//!
//! Three checks, over the files as they sit on disk (no `git`, no network):
//!
//! 1. Every relative link, reference definition and `<img>`/`<a>` target in the
//!    root `*.md`, `docs/**/*.md` and every `README.md` points at a file or
//!    folder that exists, and a `#anchor` on a Markdown target names a heading
//!    there by GitHub's slug rules (lowercase, punctuation dropped but `-` and
//!    `_`, spaces to `-`, a repeated heading takes `-1`, `-2`) or an explicit
//!    `<a id>` / `<a name>`. `http(s)`, `mailto` and every other scheme is
//!    skipped, so are fenced code and inline code, and so are the generated
//!    `THIRD-PARTY-NOTICES-*.md`.
//! 2. Every citation of a section of the app's design, in any `.rs`, `.md`,
//!    `.toml`, `.yml` or `.sh` file of the repository, names a heading in `docs/design/app/*.md`: a
//!    `## N. Title` for a whole section, a `### N.M Title` for a subsection.
//!    The citation is the file name `app.md`, then the section sign and a
//!    number, and may continue as `§A, §B`, `§A and §B` or `§A/§B`; a comment
//!    marker or a line break between the file name and the number is read
//!    through.
//! 3. No page under `docs/` opens a line with a status (`Status:` or
//!    `**Status**`): a design page describes what is built, and what is not yet
//!    built is an issue, not a page.
//!
//! Every offender is listed as `file:line`, so one run shows all of them.

#![expect(
    clippy::expect_used,
    reason = "test harness: a missing file or folder should fail the test loudly"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Folders that are never the repository's own text.
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".claude"];

/// The extensions of the files that may cite the app's design: Rust, Markdown
/// and the manifests and scripts whose comments point at it. (`justfile` has no
/// extension; its one mention is no citation.)
const CITING: &[&str] = &["rs", "md", "toml", "yml", "yaml", "sh"];

/// The repository root, resolved.
fn root() -> PathBuf {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect();
    fs::canonicalize(path).expect("the repository root")
}

/// This file: its examples cite and link on purpose.
fn this_file() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/doc_links.rs")
}

/// Every file under `dir` with one of `extensions`, sorted, skipping
/// [`SKIP_DIRS`] and symbolic links.
fn files_under(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("a readable folder")
        .map(|entry| entry.expect("a readable entry"))
        .collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type().expect("a file type");
        if kind.is_dir() {
            let name = entry.file_name();
            if !SKIP_DIRS.iter().any(|skip| name == *skip) {
                files_under(&path, extensions, out);
            }
        } else if kind.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.contains(&e))
        {
            out.push(path);
        }
    }
}

fn read(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).expect("a readable file")).into_owned()
}

/// `path` as the reports name it: relative to the root.
fn shown(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn generated_notice(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("THIRD-PARTY-NOTICES-"))
}

/// The Markdown files whose links are checked: the root's, `docs/`'s, and every
/// crate's or example's `README.md`.
fn linked_docs(root: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    files_under(root, &["md"], &mut all);
    let docs = root.join("docs");
    all.into_iter()
        .filter(|p| !generated_notice(p))
        .filter(|p| {
            p.parent() == Some(root)
                || p.starts_with(&docs)
                || p.file_name().is_some_and(|n| n == "README.md")
        })
        .collect()
}

/// `text`'s lines with their numbers (from 1), without the lines of a fenced
/// code block or its fences. A fence is three or more backticks or tildes; it
/// closes on a line of the same character, at least as long, and nothing else.
fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut open: Option<(char, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = marker.map_or(0, |m| trimmed.chars().take_while(|c| *c == m).count());
        match (open, marker) {
            (Some((fence, length)), Some(m)) if m == fence && run >= length => {
                if trimmed[run..].trim().is_empty() {
                    open = None;
                }
            }
            (Some(_), _) => {}
            (None, Some(m)) if run >= 3 && !(m == '`' && trimmed[run..].contains('`')) => {
                open = Some((m, run));
            }
            _ => lines.push((number, line)),
        }
    }
    lines
}

/// `line` with each inline code span emptied: a span opens on a run of
/// backticks and closes on the next run of the same length.
fn without_code_spans(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'`' {
            let next = line[at..]
                .find('`')
                .map_or(bytes.len(), |offset| at + offset);
            out.push_str(&line[at..next]);
            at = next;
            continue;
        }
        let length = bytes[at..].iter().take_while(|b| **b == b'`').count();
        let after = at + length;
        let mut search = after;
        let mut close = None;
        while let Some(offset) = line[search..].find('`') {
            let start = search + offset;
            let run = bytes[start..].iter().take_while(|b| **b == b'`').count();
            if run == length {
                close = Some(start + run);
                break;
            }
            search = start + run;
        }
        if let Some(end) = close {
            at = end;
        } else {
            out.push_str(&line[at..after]);
            at = after;
        }
    }
    out
}

/// The targets a prose line points at: inline links, a reference definition,
/// and the `src` / `href` of an `<img>` or `<a>`.
fn link_targets(line: &str) -> Vec<String> {
    let line = without_code_spans(line);
    let mut targets = Vec::new();
    for (open, _) in line.match_indices("](") {
        if let Some(target) = inline_destination(&line[open + 2..]) {
            targets.push(target);
        }
    }
    if let Some(target) = definition_destination(&line) {
        targets.push(target);
    }
    for tag in html_tags(&line, &["<img", "<a"]) {
        for attribute in ["src=\"", "href=\""] {
            if let Some(value) = attribute_value(tag, attribute) {
                targets.push(value.to_string());
            }
        }
    }
    targets
}

/// The destination of an inline link, given the text after `](`: a bare
/// word or one in `<>`, then an optional `"title"`, then `)`. Anything else is
/// not a link.
fn inline_destination(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    let (destination, after) = if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        (&inner[..end], &inner[end + 1..])
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ')')
            .unwrap_or(rest.len());
        (&rest[..end], &rest[end..])
    };
    let mut after = after.trim_start();
    if let Some(title) = after.strip_prefix('"') {
        after = title[title.find('"')? + 1..].trim_start();
    }
    after.starts_with(')').then(|| destination.to_string())
}

/// The destination of a reference definition (`[label]: target`), if the line
/// is one. A footnote (`[^1]: text`) is not.
fn definition_destination(line: &str) -> Option<String> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ').strip_prefix('[')?;
    let end = rest.find(']')?;
    let label = &rest[..end];
    if label.is_empty() || label.starts_with('^') {
        return None;
    }
    let target = rest[end + 1..]
        .strip_prefix(':')?
        .split_whitespace()
        .next()?;
    Some(target.trim_matches(['<', '>']).to_string())
}

/// The text of each `<name ...>` tag in `line` for the opening `names`
/// (`"<img"`, `"<a"`), from the name to the closing `>`.
fn html_tags<'a>(line: &'a str, names: &[&str]) -> Vec<&'a str> {
    let mut tags = Vec::new();
    for name in names {
        for (start, _) in line.match_indices(name) {
            let rest = &line[start..];
            let after_name = &rest[name.len()..];
            if !after_name.starts_with(char::is_whitespace) {
                continue;
            }
            tags.push(&rest[..rest.find('>').unwrap_or(rest.len())]);
        }
    }
    tags
}

/// The value of `attribute` (given with its `="`) in `tag`.
fn attribute_value<'a>(tag: &'a str, attribute: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(offset) = tag[from..].find(attribute) {
        let start = from + offset;
        let after = start + attribute.len();
        // A whole attribute name, not the tail of `data-src`.
        let whole = tag[..start]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        if whole {
            return tag[after..].find('"').map(|end| &tag[after..after + end]);
        }
        from = after;
    }
    None
}

/// `text` as plain words: a link or image keeps its label, an HTML tag goes.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['[', '<']) {
        out.push_str(&rest[..at]);
        let here = &rest[at..];
        rest = &here[1..];
        if here.starts_with('<') {
            if let Some(end) = here.find('>') {
                rest = &here[end + 1..];
            } else {
                out.push('<');
            }
        } else if let Some(label_end) = here.find(']') {
            let after = &here[label_end + 1..];
            let (open, close) = if after.starts_with('(') {
                ('(', ')')
            } else {
                ('[', ']')
            };
            if after.starts_with(open) {
                if let Some(end) = after.find(close) {
                    out.push_str(&here[1..label_end]);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('[');
        } else {
            out.push('[');
        }
    }
    out.push_str(rest);
    out
}

/// GitHub's anchor for a heading: its words without links and tags, trimmed,
/// lowercased, every character dropped that is not a letter, a digit, `-` or
/// `_` (a space becomes `-`).
fn slug(heading: &str) -> String {
    plain(heading)
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// The text of an ATX heading line (`## Title ##`), if it is one.
fn heading_text(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ');
    let hashes = rest.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let text = &rest[hashes..];
    if !text.starts_with(char::is_whitespace) {
        return None;
    }
    let text = text.trim();
    let closed = text.trim_end_matches('#');
    Some(
        if closed.is_empty() || closed.ends_with(char::is_whitespace) {
            closed.trim_end()
        } else {
            text
        },
    )
}

/// A Markdown file's headings and every anchor that reaches into it.
struct Page {
    headings: Vec<String>,
    anchors: HashSet<String>,
}

fn page(path: &Path) -> Page {
    let text = read(path);
    let mut headings = Vec::new();
    let mut anchors = HashSet::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (_, line) in prose_lines(&text) {
        if let Some(heading) = heading_text(line) {
            headings.push(heading.to_string());
            let base = slug(heading);
            let count = seen.entry(base.clone()).or_insert(0);
            anchors.insert(if *count == 0 {
                base
            } else {
                format!("{base}-{count}")
            });
            *count += 1;
        }
        for tag in html_tags(line, &["<a"]) {
            for attribute in ["id=\"", "name=\""] {
                if let Some(value) = attribute_value(tag, attribute) {
                    anchors.insert(value.to_lowercase());
                }
            }
        }
    }
    Page { headings, anchors }
}

/// `path` with `.` and `..` folded away, without touching the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `%20` and its kind, undone.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        if bytes[at] == b'%' {
            if let (Some(high), Some(low)) = (hex(at + 1), hex(at + 2)) {
                out.push(u8::try_from(high * 16 + low).expect("two hex digits fit a byte"));
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `target` names another scheme (`https:`, `mailto:`): not a file here.
fn has_scheme(target: &str) -> bool {
    let mut chars = target.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && target.split_once(':').is_some_and(|(scheme, _)| {
            scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        })
}

/// `#L10` and `#L10-L20`: a line of a file, not a heading.
fn is_line_anchor(fragment: &str) -> bool {
    let Some(range) = fragment.strip_prefix('L') else {
        return false;
    };
    let mut ends = range.splitn(2, '-');
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    ends.next().is_some_and(digits)
        && ends
            .next()
            .is_none_or(|end| digits(end.strip_prefix('L').unwrap_or(end)))
}

/// Each relative link in `docs` that lands nowhere, as `file:line: why`.
fn broken_links(root: &Path, docs: &[PathBuf]) -> Vec<String> {
    let mut pages: HashMap<PathBuf, Page> = HashMap::new();
    let mut broken = Vec::new();
    for doc in docs {
        let text = read(doc);
        for (number, line) in prose_lines(&text) {
            for target in link_targets(line) {
                if target.is_empty() || has_scheme(&target) {
                    continue;
                }
                let (path, fragment) = target.split_once('#').unwrap_or((&target, ""));
                let (path, fragment) = (percent_decoded(path), percent_decoded(fragment));
                let file = if path.is_empty() {
                    doc.clone()
                } else if let Some(from_root) = path.strip_prefix('/') {
                    normalize(&root.join(from_root))
                } else {
                    normalize(&doc.parent().expect("a file has a folder").join(&path))
                };
                let at = format!("{}:{number}", shown(root, doc));
                if !file.exists() {
                    broken.push(format!("{at}: `{target}` names no file"));
                    continue;
                }
                let markdown = file.is_file() && file.extension().is_some_and(|e| e == "md");
                if fragment.is_empty() || !markdown || is_line_anchor(&fragment) {
                    continue;
                }
                let found = pages.entry(file.clone()).or_insert_with(|| page(&file));
                if !found.anchors.contains(&fragment.to_lowercase()) {
                    broken.push(format!(
                        "{at}: `{target}`: no heading of {} makes the anchor `#{fragment}`",
                        shown(root, &file)
                    ));
                }
            }
        }
    }
    broken
}

/// Skips white space from `at`; the new offset.
fn skip_space(text: &str, at: usize) -> usize {
    at + (text[at..].len() - text[at..].trim_start().len())
}

/// Skips one comment marker (`//`, `///`, `//!`, `#`, `*`) and the space after
/// it, if there is one.
fn skip_marker(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    let marker = if let Some(slashes) = rest.strip_prefix("//") {
        2 + usize::from(slashes.starts_with(['/', '!']))
    } else {
        usize::from(rest.starts_with(['#', '*']))
    };
    skip_space(text, at + marker)
}

/// `§` and a section number (`9`, `9.16`) at `at`: the number and where it ends.
fn section_at(text: &str, at: usize) -> Option<(String, usize)> {
    text[at..].strip_prefix('§')?;
    let start = skip_space(text, at + '§'.len_utf8());
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = start + digits(start);
    if end == start {
        return None;
    }
    while bytes.get(end) == Some(&b'.') && digits(end + 1) > 0 {
        end += 1 + digits(end + 1);
    }
    Some((text[start..end].to_string(), end))
}

/// The separator of a list of sections (`,`, `and`, `, and`, `/`) from `at`:
/// where the next section's sign may start.
fn list_separator(text: &str, at: usize) -> Option<usize> {
    let mut at = skip_space(text, at);
    if text[at..].starts_with('/') {
        return Some(skip_marker(text, at + 1));
    }
    let comma = text[at..].starts_with(',');
    if comma {
        at = skip_space(text, at + 1);
    }
    let rest = &text[at..];
    if rest.starts_with("and") && rest[3..].starts_with(char::is_whitespace) {
        at += 3;
    } else if !comma {
        return None;
    }
    Some(skip_marker(text, at))
}

/// Every section of the app's design that `text` cites, with the byte offset of
/// the citation: the file name `app.md`, then (past closing quotes and
/// brackets, white space and one comment marker) `§N` or `§N.M`, then any more
/// sections the list goes on with.
fn citations(text: &str) -> Vec<(usize, String)> {
    let name = "app.md";
    let mut found = Vec::new();
    for (start, _) in text.match_indices(name) {
        let after = start + name.len();
        let closed = text[after..].trim_start_matches(['`', ')', ']']);
        let at = after + (text[after..].len() - closed.len());
        let at = skip_marker(text, skip_space(text, at));
        let Some((first, mut end)) = section_at(text, at) else {
            continue;
        };
        found.push((start, first));
        while let Some((next, next_end)) =
            list_separator(text, end).and_then(|from| section_at(text, from))
        {
            found.push((start, next));
            end = next_end;
        }
    }
    found
}

/// The sections `docs/design/app/*.md` has: `## N. Title` (a whole section) and
/// `### N.M Title` (a subsection), as `N` and `N.M`.
fn app_sections(root: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    let dir = root.join("docs/design/app");
    if dir.is_dir() {
        files_under(&dir, &["md"], &mut files);
    }
    let mut sections = BTreeSet::new();
    for file in files {
        for heading in page(&file).headings {
            let number: String = heading
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let rest = &heading[number.len()..];
            let dots = number.matches('.').count();
            let whole = dots == 1 && number.ends_with('.') && rest.starts_with(' ');
            let sub = dots == 1
                && !number.ends_with('.')
                && !number.starts_with('.')
                && rest.starts_with(' ');
            if whole {
                sections.insert(number.trim_end_matches('.').to_string());
            } else if sub {
                sections.insert(number);
            }
        }
    }
    sections
}

/// Each citation of a section that has no heading, as `file:line: why`.
fn missing_sections(root: &Path) -> Vec<String> {
    let sections = app_sections(root);
    let mut files = Vec::new();
    files_under(root, CITING, &mut files);
    let mut missing = Vec::new();
    for file in files {
        if file == this_file() || generated_notice(&file) {
            continue;
        }
        let text = read(&file);
        for (offset, number) in citations(&text) {
            if !sections.contains(&number) {
                let line = text[..offset].matches('\n').count() + 1;
                missing.push(format!(
                    "{}:{line}: `app.md` §{number} has no heading in docs/design/app/",
                    shown(root, &file)
                ));
            }
        }
    }
    missing
}

/// Whether `line` opens as a status: `Status:`, `**Status**` or `**Status:**`,
/// in any case, past a quote marker.
fn is_status_line(line: &str) -> bool {
    let line = line.trim_start().trim_start_matches('>').trim_start();
    let lower = line.to_lowercase();
    lower.starts_with("status:") || lower.starts_with("**status")
}

/// Each status line of a page under `docs/`, as `file:line: the line`.
fn status_lines(root: &Path) -> Vec<String> {
    let mut pages = Vec::new();
    files_under(&root.join("docs"), &["md"], &mut pages);
    let mut found = Vec::new();
    for page in pages {
        for (number, line) in prose_lines(&read(&page)) {
            if is_status_line(line) {
                found.push(format!("{}:{number}: {}", shown(root, &page), line.trim()));
            }
        }
    }
    found
}

#[test]
fn every_relative_link_lands() {
    let root = root();
    let docs = linked_docs(&root);
    assert!(
        docs.len() > 10,
        "the scan found only {} Markdown files; is the root right?",
        docs.len()
    );
    let broken = broken_links(&root, &docs);
    assert!(
        broken.is_empty(),
        "{} link(s) land nowhere (a file that is not there, or an #anchor no heading makes):\n  {}",
        broken.len(),
        broken.join("\n  ")
    );
}

#[test]
fn every_cited_app_section_exists() {
    let root = root();
    assert!(
        app_sections(&root).len() > 10,
        "docs/design/app/ has too few numbered headings; has the app's design moved?"
    );
    let missing = missing_sections(&root);
    assert!(
        missing.is_empty(),
        "{} citation(s) name a section of the app's design that is not there:\n  {}",
        missing.len(),
        missing.join("\n  ")
    );
}

#[test]
fn no_page_under_docs_carries_a_status() {
    let found = status_lines(&root());
    assert!(
        found.is_empty(),
        "{} status line(s): a design page describes what is built, so say what is built and \
         drop the status:\n  {}",
        found.len(),
        found.join("\n  ")
    );
}

// The checker's own tests: each rule above is only as good as its reading.

#[test]
fn slugs_follow_github() {
    assert_eq!(
        slug("The `agent` crate, in 3 steps!"),
        "the-agent-crate-in-3-steps"
    );
    assert_eq!(
        slug("[Plugins](plugins.md) & <b>hooks</b>"),
        "plugins--hooks"
    );
    assert_eq!(
        slug("snake_case and kebab-case"),
        "snake_case-and-kebab-case"
    );
    assert_eq!(slug("9.16 Starters"), "916-starters");
}

#[test]
fn headings_are_atx_lines_without_their_closing_hashes() {
    assert_eq!(heading_text("## Title ##"), Some("Title"));
    assert_eq!(heading_text("### C#"), Some("C#"));
    assert_eq!(heading_text("#hashtag"), None);
    assert_eq!(heading_text("    # indented code"), None);
    assert_eq!(heading_text("####### seven"), None);
}

#[test]
fn a_fence_hides_its_lines() {
    let text = "a\n```text\n[x](gone.md)\n```\nb\n~~~~\n```\n~~~~\nc\n";
    let seen: Vec<_> = prose_lines(text).into_iter().map(|(n, _)| n).collect();
    assert_eq!(seen, [1, 5, 9]);
}

#[test]
fn links_are_read_outside_code() {
    let line = "see [a](a.md#x), `[b](b.md)`, [c](<c d.md> \"t\"), ![i](i.png) and [d][r].";
    assert_eq!(link_targets(line), ["a.md#x", "c d.md", "i.png"]);
    assert_eq!(link_targets("[r]: ./r.md \"title\""), ["./r.md"]);
    assert!(link_targets("[^1]: a footnote, not a link").is_empty());
    assert_eq!(
        link_targets(r#"<img alt="x" src="docs/a.png"> <a href="b.md">b</a>"#),
        ["docs/a.png", "b.md"]
    );
}

#[test]
fn a_target_is_a_file_unless_it_has_a_scheme() {
    assert!(has_scheme("https://example.com/a"));
    assert!(has_scheme("mailto:a@b.c"));
    assert!(!has_scheme("docs/a.md"));
    assert!(!has_scheme("#anchor"));
    assert!(is_line_anchor("L10") && is_line_anchor("L10-L20") && is_line_anchor("L10-20"));
    assert!(!is_line_anchor("Lines") && !is_line_anchor("L"));
    assert_eq!(percent_decoded("a%20b%2"), "a b%2");
    assert_eq!(
        normalize(Path::new("/r/docs/../a/./b.md")),
        Path::new("/r/a/b.md")
    );
}

#[test]
fn citations_are_read_through_comments_and_lists() {
    let one = |text: &str| {
        citations(text)
            .into_iter()
            .map(|(_, n)| n)
            .collect::<Vec<_>>()
    };
    assert_eq!(one("(`app.md` §9.16)"), ["9.16"]);
    assert_eq!(one("[app.md](docs/design/app.md) §11 boards"), ["11"]);
    assert_eq!(
        one("//! the `app.md`\n//! §5, §6.2 and §7/§8."),
        ["5", "6.2", "7", "8"]
    );
    assert_eq!(one("app.md §4, and the rest"), ["4"]);
    assert_eq!(one("app.md § 12 and §3"), ["12", "3"]);
    assert!(one("the app.md page, a § sign, §5 alone").is_empty());
    let (offset, _) = citations("one\ntwo app.md §1").remove(0);
    assert_eq!(offset, 8);
}

#[test]
fn a_status_opens_a_line() {
    assert!(is_status_line("Status: planned"));
    assert!(is_status_line("**Status**: built"));
    assert!(is_status_line("> **Status:** draft"));
    assert!(!is_status_line("The status row of the TUI"));
    assert!(!is_status_line("- Status: in a list"));
}

#[test]
fn a_broken_link_and_a_missing_section_are_reported() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let root = fs::canonicalize(dir.path()).expect("its path");
    fs::create_dir_all(root.join("docs/design/app")).expect("folders");
    let write = |file: &str, text: &str| fs::write(root.join(file), text).expect("a file");
    write(
        "docs/design/app/a.md",
        "# App\n\n## 1. One\n\n### 1.2 Two\n\n## Same\n\n## Same\n\n<a id=\"Named\"></a>\n",
    );
    write(
        "README.md",
        "[ok](docs/design/app/a.md#same-1) [id](docs/design/app/a.md#named) [dir](docs/)\n\
         [no file](docs/gone.md) [no anchor](docs/design/app/a.md#nope)\n\
         ```\n[fenced](gone.md)\n```\n[web](https://example.com/x.md) [self](#top)\n\n# Top\n",
    );
    write(
        "lib.rs",
        "//! `app.md` §1.2 and §1, §9.\n//! see `app.md` §3\n",
    );
    let mut docs = Vec::new();
    files_under(&root, &["md"], &mut docs);
    let broken = broken_links(&root, &docs);
    assert_eq!(broken.len(), 2, "{broken:#?}");
    assert!(broken[0].starts_with("README.md:2: `docs/gone.md` names no file"));
    assert!(broken[1].contains("README.md:2") && broken[1].contains("#nope"));
    let missing = missing_sections(&root);
    assert_eq!(missing.len(), 2, "{missing:#?}");
    assert!(missing[0].starts_with("lib.rs:1: `app.md` §9 "));
    assert!(missing[1].starts_with("lib.rs:2: `app.md` §3 "));
}
