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
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[path = "doc_links/markdown.rs"]
mod markdown;

use markdown::{
    citations, has_scheme, heading_text, is_line_anchor, is_status_line, link_targets, page,
    percent_decoded, prose_lines, slug, Page,
};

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
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extensions.contains(&extension))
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
        .filter(|path| !generated_notice(path))
        .filter(|path| {
            path.parent() == Some(root)
                || path.starts_with(&docs)
                || path.file_name().is_some_and(|n| n == "README.md")
        })
        .collect()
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
                let markdown =
                    file.is_file() && file.extension().is_some_and(|extension| extension == "md");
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
                .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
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
