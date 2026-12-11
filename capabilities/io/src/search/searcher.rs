//! Walk a workspace, parse each source file, and run a [`Query`] against
//! it via ast-grep. Returns a flat list of [`Hit`]s.

use std::collections::HashMap;
use std::path::Path;

use ast_grep_core::AstGrep;
use capabilities_core::workspace_fs::{walk_nofollow, WalkEntryKind, WalkOptions};

use super::language::Language;
use super::query::Query;

#[derive(Debug, Clone)]
pub(crate) struct Hit {
    /// File path relative to the search root. A result does not show it as it
    /// is: `tools::result_paths` writes it as the path the file tools take.
    pub(crate) file: String,
    /// 1-based start line of the matched node.
    pub(crate) line: usize,
    /// 1-based end line of the matched node.
    pub(crate) end_line: usize,
    /// The full text of the matched node (truncated to `text_budget`).
    pub(crate) text: String,
    /// Capture name → captured text. Empty when the pattern has no
    /// metavariables like `$NAME`.
    pub(crate) captures: HashMap<String, String>,
}

/// Result of a [`search`] run: the hits plus how many files were actually
/// parsed and searched. `files_scanned` counts only files that survived every
/// filter (language match, gitignore, size cap, readable UTF-8) — so a zero
/// here means "no files of that language under the root", not "found nothing",
/// which is the distinction the zero-hit diagnostics need to make.
#[derive(Debug, Clone)]
pub(crate) struct SearchOutcome {
    pub(crate) hits: Vec<Hit>,
    pub(crate) files_scanned: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct SearchOptions {
    /// Max bytes of node text to include per hit.
    pub(crate) text_budget: usize,
    /// Max number of hits to return. `None` = unlimited.
    pub(crate) limit: Option<usize>,
    /// Files larger than this (in bytes) are skipped without being read,
    /// so a single huge or binary file can't blow up memory or stall the
    /// parser.
    pub(crate) max_file_bytes: u64,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            text_budget: 256,
            limit: Some(500),
            max_file_bytes: 1024 * 1024,
        }
    }
}

/// Run `query` against every file under `root` whose extension matches the
/// query's language. Best-effort: an entry the walker can't read (a file
/// changing under a concurrent build/git op, a transient stat failure, a
/// permission error) is skipped, NOT fatal — aborting the whole walk on one
/// bad entry would silently turn a populated repo into an empty result.
pub(crate) fn search(query: &Query, root: &Path, opts: &SearchOptions) -> SearchOutcome {
    let mut hits = Vec::new();
    let mut files_scanned = 0;
    let strip_base = strip_base(root);
    let Ok(walker) = walk_nofollow(root, &WalkOptions::default()) else {
        return SearchOutcome {
            hits,
            files_scanned,
        };
    };
    for entry in walker {
        if hits.len() >= opts.limit.unwrap_or(usize::MAX) {
            break;
        }
        // Skip a per-entry walk error rather than aborting the scan.
        let Ok(entry) = entry else { continue };
        if entry.kind != WalkEntryKind::File {
            continue;
        }
        let path = &entry.path;
        let Some(lang) = super::language::detect_from_path(path) else {
            continue;
        };
        if lang != query.language {
            continue;
        }
        if entry.len > opts.max_file_bytes {
            continue;
        }
        // Skip files we can't read as UTF-8 (binary, vanished, locked).
        let Ok(source) = capabilities_core::workspace_fs::read_to_string_nofollow(path, "search")
        else {
            continue;
        };
        // Count only files we actually parse — past every filter above.
        files_scanned += 1;
        let file = rel_path(path, strip_base);
        search_file(query, &file, &source, opts, &mut hits);
    }
    SearchOutcome {
        hits,
        files_scanned,
    }
}

/// Run several queries — potentially for different languages — against every file
/// under `root`, walking the tree exactly ONCE. Grouping files by language
/// and running queries of that language prevents re-walking and re-parsing.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn search_all(
    queries: &[&Query],
    root: &Path,
    opts: &SearchOptions,
) -> Vec<SearchOutcome> {
    if queries.is_empty() {
        return Vec::new();
    }

    // Group queries by language: language -> Vec<(original_query_index, &Query)>
    let mut queries_by_lang: HashMap<Language, Vec<(usize, &Query)>> = HashMap::new();
    for (idx, q) in queries.iter().enumerate() {
        queries_by_lang
            .entry(q.language)
            .or_default()
            .push((idx, q));
    }

    let limit = opts.limit.unwrap_or(usize::MAX);
    let mut hits: Vec<Vec<Hit>> = queries.iter().map(|_| Vec::new()).collect();
    let mut files_scanned = vec![0; queries.len()];
    let strip_base = strip_base(root);
    let Ok(walker) = walk_nofollow(root, &WalkOptions::default()) else {
        return queries
            .iter()
            .map(|_| SearchOutcome {
                hits: Vec::new(),
                files_scanned: 0,
            })
            .collect();
    };

    for entry in walker {
        if hits.iter().all(|h| h.len() >= limit) {
            break;
        }
        let Ok(entry) = entry else { continue };
        if entry.kind != WalkEntryKind::File {
            continue;
        }
        let path = &entry.path;
        let Some(lang) = super::language::detect_from_path(path) else {
            continue;
        };

        let Some(lang_queries) = queries_by_lang.get(&lang) else {
            continue;
        };

        if entry.len > opts.max_file_bytes {
            continue;
        }

        let Ok(source) = capabilities_core::workspace_fs::read_to_string_nofollow(path, "search")
        else {
            continue;
        };

        let file = rel_path(path, strip_base);
        let ast = AstGrep::new(&source, lang);
        let root_node = ast.root();

        for &(query_idx, query) in lang_queries {
            files_scanned[query_idx] += 1;
            let bucket = &mut hits[query_idx];
            if bucket.len() >= limit {
                continue;
            }
            for matched in root_node.find_all(&query.inner) {
                if bucket.len() >= limit {
                    break;
                }
                bucket.push(hit_from_match(&file, &matched, opts));
            }
        }
    }

    hits.into_iter()
        .zip(files_scanned)
        .map(|(h, count)| SearchOutcome {
            hits: h,
            files_scanned: count,
        })
        .collect()
}

/// Build a [`Hit`] from a single ast-grep match — the truncate-text +
/// capture-extraction logic shared by [`search_file`] and [`search_all`].
fn hit_from_match(
    file: &str,
    matched: &ast_grep_core::NodeMatch<'_, impl ast_grep_core::Doc>,
    opts: &SearchOptions,
) -> Hit {
    let pos = matched.start_pos();
    let end = matched.end_pos();
    let raw_text = matched.text();
    let truncated = truncate_text(raw_text.as_ref(), opts.text_budget);

    // Extract `$NAME` / `$$$NAME` captures. Anonymous metavars
    // (`$_`, `$$$`) are not surfaced.
    let mut captures: HashMap<String, String> = HashMap::new();
    let env = matched.get_env();
    for var in env.get_matched_variables() {
        use ast_grep_core::meta_var::MetaVariable;
        let name = match var {
            MetaVariable::Capture(id, _) | MetaVariable::MultiCapture(id) => id,
            MetaVariable::Dropped(_) | MetaVariable::Multiple => continue,
        };
        if let Some(node) = env.get_match(&name) {
            captures.insert(name, node.text().to_string());
        }
    }

    Hit {
        file: file.to_string(),
        line: pos.line() + 1,
        end_line: end.line() + 1,
        text: truncated,
        captures,
    }
}

/// The prefix to strip from matched paths so hit `file` fields are relative.
/// When `root` is a single file, stripping `root` itself yields an empty
/// string, so we strip its parent instead — leaving the bare filename.
pub(crate) fn strip_base(root: &Path) -> &Path {
    if capabilities_core::workspace_fs::metadata_nofollow(root, "search")
        .is_ok_and(|metadata| metadata.is_file())
    {
        root.parent().unwrap_or(root)
    } else {
        root
    }
}

pub(crate) fn rel_path(path: &Path, strip_base: &Path) -> String {
    path.strip_prefix(strip_base)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn search_file(query: &Query, file: &str, source: &str, opts: &SearchOptions, hits: &mut Vec<Hit>) {
    let ast = AstGrep::new(source, query.language);
    let root = ast.root();
    let limit = opts.limit.unwrap_or(usize::MAX);

    for matched in root.find_all(&query.inner) {
        if hits.len() >= limit {
            break;
        }
        hits.push(hit_from_match(file, &matched, opts));
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn truncate_text(text: &str, budget: usize) -> String {
    if text.len() <= budget {
        return text.to_string();
    }
    let mut s = String::with_capacity(budget + 3);
    s.push_str(&text.chars().take(budget).collect::<String>());
    s.push_str("...");
    s
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use tempfile::tempdir;

    fn write_file(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        path
    }

    #[test]
    fn finds_function_definitions_by_pattern() {
        // ast-grep is strict about visibility: a bare
        // `fn $NAME($$$) { $$$ }` matches non-`pub` functions only.
        // The tool description tells the model to use the `pub` form
        // when it wants those too.
        let tmp = tempdir().unwrap();
        write_file(
            tmp.path(),
            "src/main.rs",
            r"
fn main() {}
fn helper() {}
struct Foo {}
",
        );
        let q = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
        let outcome = search(&q, tmp.path(), &SearchOptions::default());
        let names: Vec<&str> = outcome
            .hits
            .iter()
            .filter_map(|h| h.captures.get("NAME").map(String::as_str))
            .collect();
        assert!(names.contains(&"main"), "got {names:?}");
        assert!(names.contains(&"helper"), "got {names:?}");
        assert!(!names.contains(&"Foo"));
    }

    #[test]
    fn matches_method_call_pattern() {
        let tmp = tempdir().unwrap();
        write_file(
            tmp.path(),
            "src/lib.rs",
            "pub fn run() { let x = foo.unwrap(); x.unwrap(); }\n",
        );
        let q = Query::new(Language::Rust, "$X.unwrap()").unwrap();
        let outcome = search(&q, tmp.path(), &SearchOptions::default());
        assert_eq!(outcome.hits.len(), 2);
        assert_eq!(outcome.files_scanned, 1, "one .rs file was parsed");
    }

    #[test]
    #[expect(
        clippy::format_push_string,
        reason = "test fixture data; performance does not matter"
    )]
    fn respects_limit_option() {
        let tmp = tempdir().unwrap();
        let mut body = String::new();
        for i in 0..50 {
            body.push_str(&format!("fn f{i}() {{}}\n"));
        }
        write_file(tmp.path(), "src/lib.rs", &body);
        let q = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
        let outcome = search(
            &q,
            tmp.path(),
            &SearchOptions {
                text_budget: 256,
                limit: Some(5),
                max_file_bytes: 1024 * 1024,
            },
        );
        assert_eq!(outcome.hits.len(), 5);
    }

    #[test]
    fn oversized_files_are_skipped() {
        let tmp = tempdir().unwrap();
        write_file(tmp.path(), "src/lib.rs", "fn helper() {}\n");
        let q = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
        let outcome = search(
            &q,
            tmp.path(),
            &SearchOptions {
                text_budget: 256,
                limit: Some(500),
                max_file_bytes: 4,
            },
        );
        assert!(
            outcome.hits.is_empty(),
            "file above the byte cap should be skipped"
        );
        assert_eq!(
            outcome.files_scanned, 0,
            "an oversized file is filtered out, not scanned"
        );
    }

    #[test]
    fn unsupported_extensions_are_skipped() {
        let tmp = tempdir().unwrap();
        write_file(tmp.path(), "src/notes.md", "# notes\n");
        let q = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
        let outcome = search(&q, tmp.path(), &SearchOptions::default());
        assert!(outcome.hits.is_empty());
        assert_eq!(
            outcome.files_scanned, 0,
            "a non-Rust file is not a scanned Rust file"
        );
    }

    #[test]
    fn unreadable_file_is_skipped_not_fatal() {
        // Regression: a file the walker/reader chokes on (here a non-UTF-8
        // `.rs`, standing in for a file changing under a concurrent build/git
        // op) must be SKIPPED, not abort the whole scan. Before the fix this
        // returned 0 hits (a silent empty result); now the good file's symbol
        // is still found.
        let tmp = tempdir().unwrap();
        write_file(tmp.path(), "good.rs", "fn good() {}\n");
        std::fs::write(tmp.path().join("bad.rs"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
        let q = Query::new(Language::Rust, "fn $NAME($$$) { $$$ }").unwrap();
        let outcome = search(&q, tmp.path(), &SearchOptions::default());
        let names: Vec<&str> = outcome
            .hits
            .iter()
            .filter_map(|h| h.captures.get("NAME").map(String::as_str))
            .collect();
        assert!(names.contains(&"good"), "got {names:?}");
        // The unreadable file is filtered out before parsing, so only the
        // good file counts as scanned.
        assert_eq!(outcome.files_scanned, 1, "only the readable .rs is scanned");
    }

    #[test]
    fn polyglot_python_function_definitions() {
        let tmp = tempdir().unwrap();
        write_file(
            tmp.path(),
            "src/app.py",
            r"
def main():
    print('hi')

def helper(x, y):
    return x + y

class Foo:
    pass
",
        );
        let q = Query::new(Language::Python, "def $NAME($$$): $$$").unwrap();
        let outcome = search(&q, tmp.path(), &SearchOptions::default());
        let names: Vec<&str> = outcome
            .hits
            .iter()
            .filter_map(|h| h.captures.get("NAME").map(String::as_str))
            .collect();
        assert!(names.contains(&"main"), "got {names:?}");
        assert!(names.contains(&"helper"), "got {names:?}");
        assert!(!names.contains(&"Foo"));
    }

    #[test]
    fn polyglot_typescript_arrow_functions() {
        let tmp = tempdir().unwrap();
        write_file(
            tmp.path(),
            "src/app.ts",
            "const greet = (name: string) => `hi, ${name}`;\nconst add = (a: number, b: number) => a + b;\n",
        );
        let q = Query::new(Language::TypeScript, "const $NAME = ($$$) => $$$").unwrap();
        let outcome = search(&q, tmp.path(), &SearchOptions::default());
        let names: Vec<&str> = outcome
            .hits
            .iter()
            .filter_map(|h| h.captures.get("NAME").map(String::as_str))
            .collect();
        assert!(names.contains(&"greet"), "got {names:?}");
        assert!(names.contains(&"add"), "got {names:?}");
    }

    #[test]
    fn search_all_finds_polyglot_symbols_in_one_run() {
        let tmp = tempdir().unwrap();
        write_file(tmp.path(), "src/lib.rs", "pub fn rust_fn() {}\n");
        write_file(tmp.path(), "src/app.py", "def py_fn(): pass\n");

        let q1 = Query::new(Language::Rust, "pub fn $NAME($$$) { $$$ }").unwrap();
        let q2 = Query::new(Language::Python, "def $NAME($$$): $$$").unwrap();

        let outcomes = search_all(&[&q1, &q2], tmp.path(), &SearchOptions::default());
        assert_eq!(outcomes.len(), 2);

        let rust_names: Vec<&str> = outcomes[0]
            .hits
            .iter()
            .filter_map(|h| h.captures.get("NAME").map(String::as_str))
            .collect();
        assert!(rust_names.contains(&"rust_fn"), "got {rust_names:?}");

        let py_names: Vec<&str> = outcomes[1]
            .hits
            .iter()
            .filter_map(|h| h.captures.get("NAME").map(String::as_str))
            .collect();
        assert!(py_names.contains(&"py_fn"), "got {py_names:?}");
    }
}
