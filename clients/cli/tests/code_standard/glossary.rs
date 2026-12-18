//! The glossary (`docs/glossary.md`) read as data: each entry is
//! "**word**: meaning", citing the files and items that carry the word,
//! and an optional "Also used for:" line, the collisions. The test fails
//! when an entry cannot be read, a cited path is gone, an item cited as
//! "`Name` (`path`)" (or "(`Name`, `path`)", "(`path`, `Name`)") is not
//! declared in that file (a file declares the module it is), an entry's meaning cites no path, or the
//! headwords are out of alphabetical order. Two rules count what is left:
//! `word-collision`, a headword's collisions, a ratchet that only shrinks,
//! and `glossary-type`, a production type named a headword outside the
//! files its meaning cites, a limit held at zero.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use syn::visit::{self, Visit};

use super::ratchet::Rows;

/// The glossary, from the repository root.
pub(crate) const GLOSSARY: &str = "docs/glossary.md";

/// What sets the collisions of an entry apart from its meaning.
const ALSO: &str = "Also used for: ";

/// One entry of the glossary.
#[derive(Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) word: String,
    /// The repository paths the meaning cites.
    pub(crate) cites: Vec<String>,
    /// Every path the entry cites, its collisions' too.
    pub(crate) paths: Vec<String>,
    /// `(item, path)` for each item the entry cites with a Rust file.
    pub(crate) items: Vec<(String, String)>,
    /// The items of its "Also used for:" line.
    pub(crate) collisions: usize,
}

/// The entries of `text`, or the paragraph that is not one. The paragraphs
/// before the first entry are the page's title and preface.
pub(crate) fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for paragraph in text.split("\n\n").map(str::trim) {
        let joined = paragraph.lines().collect::<Vec<_>>().join(" ");
        let Some(rest) = joined.strip_prefix("**") else {
            if entries.is_empty() || paragraph.is_empty() {
                continue;
            }
            return Err(format!("not an entry, `**word**: meaning`: {joined:?}"));
        };
        let Some((word, body)) = rest.split_once("**: ") else {
            return Err(format!("not an entry, `**word**: meaning`: {joined:?}"));
        };
        let (meaning, also) = body.split_once(ALSO).unwrap_or((body, ""));
        let spans = code_spans(body)?;
        entries.push(Entry {
            word: word.to_string(),
            cites: code_spans(meaning)?
                .into_iter()
                .filter(|span| is_path(span.text))
                .map(|span| span.text.to_string())
                .collect(),
            paths: spans
                .iter()
                .filter(|span| is_path(span.text))
                .map(|span| span.text.to_string())
                .collect(),
            items: cited_items(body, &spans),
            collisions: collisions(also),
        });
    }
    if entries.is_empty() {
        return Err("no entry, `**word**: meaning`, was found".to_string());
    }
    Ok(entries)
}

/// A code span of an entry: its text, and where it starts and ends in the
/// entry, its backticks included.
struct Span<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// The code spans of `text`; an error when a backtick is left open.
fn code_spans(text: &str) -> Result<Vec<Span<'_>>, String> {
    let mut spans = Vec::new();
    let mut rest = 0;
    while let Some(open) = text[rest..].find('`').map(|at| rest + at) {
        let Some(close) = text[open + 1..].find('`').map(|at| open + 1 + at) else {
            return Err(format!("a backtick left open: {text:?}"));
        };
        spans.push(Span {
            text: &text[open + 1..close],
            start: open,
            end: close + 1,
        });
        rest = close + 1;
    }
    Ok(spans)
}

/// A repository path: path characters only, with a `/` or a `.md` or `.rs`
/// ending, not hidden and not absolute (`.lulu/` is a project's folder).
fn is_path(text: &str) -> bool {
    let characters = text
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || "_./-".contains(ch));
    characters
        && !text.starts_with(['.', '/'])
        && (text.contains('/') || has_extension(text, "md") || has_extension(text, "rs"))
}

fn has_extension(path: &str, extension: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|found| found == extension)
}

/// A Rust item as the glossary writes one: a path of identifiers, maybe
/// called (`sandbox::enter()`).
fn is_item(text: &str) -> bool {
    let text = text.strip_suffix("()").unwrap_or(text);
    !text.is_empty()
        && text.split("::").all(|segment| {
            segment
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
                && segment
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
}

/// `(item, path)` for each item cited with a Rust file: "`Name` (`path`",
/// "(`Name`, `path`)" or "(`path`, `Name`)".
fn cited_items(text: &str, spans: &[Span<'_>]) -> Vec<(String, String)> {
    let mut items = Vec::new();
    for pair in spans.windows(2) {
        let [first, second] = pair else {
            continue;
        };
        let between = &text[first.end..second.start];
        let opened = text[..first.start].ends_with('(');
        let closed = text[second.end..].starts_with(')');
        let cited = |item: &Span<'_>, path: &Span<'_>| {
            is_item(item.text) && is_path(path.text) && has_extension(path.text, "rs")
        };
        if between == " (" && cited(first, second) {
            items.push((first.text.to_string(), second.text.to_string()));
        } else if between == ", " && opened && closed {
            if cited(first, second) {
                items.push((first.text.to_string(), second.text.to_string()));
            } else if cited(second, first) {
                items.push((second.text.to_string(), first.text.to_string()));
            }
        }
    }
    items
}

/// The items of an "Also used for:" line: its parts between `;`, outside
/// brackets and code spans.
fn collisions(also: &str) -> usize {
    let mut depth = 0_i32;
    let mut in_code = false;
    let mut parts = vec![String::new()];
    for ch in also.chars() {
        match ch {
            '`' => in_code = !in_code,
            '(' if !in_code => depth += 1,
            ')' if !in_code => depth -= 1,
            ';' if !in_code && depth == 0 => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(part) = parts.last_mut() {
            part.push(ch);
        }
    }
    parts.iter().filter(|part| !part.trim().is_empty()).count()
}

/// What the glossary states that is not so: a cited path gone, a cited item
/// not declared in its file, a meaning that cites no path, a headword out of
/// order. `exists` says whether a repository path is there; `declared`
/// gives the names a Rust file declares, or why it cannot be read.
pub(crate) fn faults(
    entries: &[Entry],
    exists: &dyn Fn(&str) -> bool,
    declared: &dyn Fn(&str) -> Result<BTreeSet<String>, String>,
) -> Vec<String> {
    let mut faults = Vec::new();
    for pair in entries.windows(2) {
        if pair[0].word >= pair[1].word {
            faults.push(format!(
                "**{}** is after **{}**: the headwords are in alphabetical order",
                pair[1].word, pair[0].word
            ));
        }
    }
    for entry in entries {
        let word = &entry.word;
        if entry.cites.is_empty() {
            faults.push(format!("**{word}** cites no path for its meaning"));
        }
        for path in entry.paths.iter().filter(|path| !exists(path)) {
            faults.push(format!("**{word}** cites `{path}`, which is not there"));
        }
        for (item, path) in &entry.items {
            let name = item.strip_suffix("()").unwrap_or(item);
            let name = name.rsplit("::").next().unwrap_or(name);
            match declared(path) {
                Ok(names) if names.contains(name) || module_of(path) == name => {}
                Ok(_) => faults.push(format!(
                    "**{word}** cites `{item}` in `{path}`, which does not declare `{name}`"
                )),
                Err(why) => faults.push(format!("**{word}** cites `{path}`: {why}")),
            }
        }
    }
    faults
}

/// The module a Rust file is: its stem, or its folder's name for a
/// `mod.rs`. A file declares the module it is.
fn module_of(path: &str) -> &str {
    let mut parts = path.trim_end_matches(".rs").rsplit('/');
    match parts.next() {
        Some("mod") => parts.next().unwrap_or_default(),
        stem => stem.unwrap_or_default(),
    }
}

/// The glossary's ratchet rows: `word-collision` per headword, and
/// `glossary-type` per headword's type name, counting the production types
/// so named (`types`, `(path, name)`) outside the files its meaning cites.
pub(crate) fn rows(entries: &[Entry], types: &[(String, String)]) -> Rows {
    let mut rows = Rows::new();
    for entry in entries.iter().filter(|entry| entry.collisions > 0) {
        rows.insert(
            ("word-collision".to_string(), entry.word.clone()),
            entry.collisions,
        );
    }
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        let name = type_name(&entry.word);
        let outside = types
            .iter()
            .filter(|(path, declared)| *declared == name && !entry.cites.contains(path))
            .count();
        if outside > 0 {
            *named.entry(name).or_default() += outside;
        }
    }
    for (name, count) in named {
        rows.insert(("glossary-type".to_string(), name), count);
    }
    rows
}

/// A headword in camel case: `OpLoop` of "op loop".
fn type_name(word: &str) -> String {
    word.split(' ')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect::<String>()
            })
        })
        .collect()
}

/// Every name `file` declares: its items, variants and named fields, the
/// methods, constants and types of its `impl`s and traits, and its
/// `macro_rules!`, at any depth but inside a macro's body.
pub(crate) fn declared_names(file: &syn::File) -> BTreeSet<String> {
    let mut names = Names::default();
    names.visit_file(file);
    names.0
}

#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    fn add(&mut self, name: &syn::Ident) {
        self.0.insert(name.to_string());
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_signature(&mut self, node: &'ast syn::Signature) {
        self.add(&node.ident);
        visit::visit_signature(self, node);
    }
    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.add(&node.ident);
        visit::visit_item_struct(self, node);
    }
    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.add(&node.ident);
        visit::visit_item_enum(self, node);
    }
    fn visit_item_union(&mut self, node: &'ast syn::ItemUnion) {
        self.add(&node.ident);
        visit::visit_item_union(self, node);
    }
    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.add(&node.ident);
        visit::visit_item_trait(self, node);
    }
    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        self.add(&node.ident);
        visit::visit_item_type(self, node);
    }
    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.add(&node.ident);
        visit::visit_item_const(self, node);
    }
    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.add(&node.ident);
        visit::visit_item_static(self, node);
    }
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.add(&node.ident);
        visit::visit_item_mod(self, node);
    }
    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        if let Some(name) = &node.ident {
            self.add(name);
        }
        visit::visit_item_macro(self, node);
    }
    fn visit_variant(&mut self, node: &'ast syn::Variant) {
        self.add(&node.ident);
        visit::visit_variant(self, node);
    }
    fn visit_field(&mut self, node: &'ast syn::Field) {
        if let Some(name) = &node.ident {
            self.add(name);
        }
        visit::visit_field(self, node);
    }
    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        self.add(&node.ident);
        visit::visit_impl_item_const(self, node);
    }
    fn visit_impl_item_type(&mut self, node: &'ast syn::ImplItemType) {
        self.add(&node.ident);
        visit::visit_impl_item_type(self, node);
    }
    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        self.add(&node.ident);
        visit::visit_trait_item_const(self, node);
    }
    fn visit_trait_item_type(&mut self, node: &'ast syn::TraitItemType) {
        self.add(&node.ident);
        visit::visit_trait_item_type(self, node);
    }
}
