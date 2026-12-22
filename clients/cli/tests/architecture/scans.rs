//! The source scans: a name in the tree's files, and `Capability` impls in each crate's modules.

use super::rust::{
    blank_comments_and_literals, is_ident, item_end, match_tokens, matching_close, skip_generics,
    skip_whitespace, starts_word, word_offsets,
};
use super::*;

/// Collect every line under `dir` that spells one of [`REMOVED_BROWSER_NAMES`].
pub(super) fn scan_for_removed_names(
    root: &Path,
    dir: &Path,
    this: &Path,
    found: &mut Vec<String>,
) {
    let entries = fs::read_dir(dir).expect("read a workspace folder");
    for entry in entries {
        let path = entry.expect("read a folder entry").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "target" | "node_modules" | ".git") {
                scan_for_removed_names(root, &path, this, found);
            }
            continue;
        }
        let text_file = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext,
                    "rs" | "toml" | "md" | "txt" | "json" | "yaml" | "yml" | "lock"
                )
            });
        let relative = path
            .strip_prefix(root)
            .expect("under the root")
            .to_string_lossy()
            .replace('\\', "/");
        if !text_file
            || relative.ends_with(&this.to_string_lossy().replace('\\', "/"))
            || REMOVED_BROWSER_NAMES_ALLOWED.contains(&relative.as_str())
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            if let Some(name) = REMOVED_BROWSER_NAMES
                .iter()
                .find(|name| line.contains(**name))
            {
                found.push(format!("{relative}:{}: `{name}`", number + 1));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rule 2: nothing in `sdk/` implements `Capability`.
// ---------------------------------------------------------------------------

pub(super) fn capability_violations(workspace: &Workspace) -> Vec<String> {
    let sdk: Vec<&Package> = workspace
        .packages
        .iter()
        .filter(|listed| listed.folder == Some(Folder::Sdk))
        .collect();
    let mut violations = Vec::new();
    for package in &sdk {
        let impls = capability_impls(&package.roots);
        if !impls.is_empty() {
            let at = impls
                .iter()
                .map(|(file, line)| {
                    let file = file.strip_prefix(&workspace.root).unwrap_or(file);
                    format!("{}:{line}", file.to_string_lossy().replace('\\', "/"))
                })
                .collect::<Vec<_>>()
                .join(", ");
            violations.push(format!(
                "`{}` (sdk/) implements `Capability` at {at}: nothing in sdk/ may \
                 implement `Capability`; a feature belongs in capabilities/",
                package.name
            ));
        }
    }
    violations
}

/// Every `impl ... Capability for` outside test code in the module trees
/// under `roots`, as `(file, line)`.
pub(super) fn capability_impls(roots: &[PathBuf]) -> Vec<(PathBuf, usize)> {
    let mut found = Vec::new();
    let mut queue: Vec<(PathBuf, PathBuf)> = roots
        .iter()
        .map(|root| {
            let dir = root.parent().expect("a source root sits in a directory");
            (root.clone(), dir.to_path_buf())
        })
        .collect();
    let mut seen = BTreeSet::new();
    while let Some((file, module_dir)) = queue.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let source = fs::read_to_string(&file)
            .unwrap_or_else(|error| panic!("read {}: {error}", file.display()));
        let mut code = blank_comments_and_literals(&source);
        blank_test_items(&mut code);
        for offset in capability_impl_offsets(&code) {
            let line = source[..offset].matches('\n').count() + 1;
            found.push((file.clone(), line));
        }
        queue.extend(file_modules(&code, &source, &file, &module_dir));
    }
    found.sort();
    found
}

/// The `mod name;` declarations in `code`, resolved to `(file, module dir)`.
fn file_modules(
    code: &[u8],
    source: &str,
    file: &Path,
    module_dir: &Path,
) -> Vec<(PathBuf, PathBuf)> {
    // Inline modules, for the directory their file modules live in.
    let mut inline: Vec<(usize, usize, String)> = Vec::new();
    let mut declared: Vec<(usize, String)> = Vec::new();
    for start in word_offsets(code, b"mod") {
        let mut at = skip_whitespace(code, start + 3);
        let name_start = at;
        while at < code.len() && is_ident(code[at]) {
            at += 1;
        }
        if at == name_start || code[name_start].is_ascii_digit() {
            continue; // `mod` inside a macro body, such as `mod $name;`
        }
        let name = String::from_utf8_lossy(&code[name_start..at]).into_owned();
        at = skip_whitespace(code, at);
        match code.get(at) {
            Some(b';') => declared.push((start, name)),
            Some(b'{') => inline.push((at, matching_close(code, at), name)),
            _ => {}
        }
    }
    declared
        .into_iter()
        .map(|(offset, name)| {
            if let Some(path) = path_attribute(code, source, offset) {
                let target = file
                    .parent()
                    .expect("a source file sits in a directory")
                    .join(path);
                let dir = target
                    .parent()
                    .expect("a module file sits in a directory")
                    .to_path_buf();
                return (target, dir);
            }
            let mut dir = module_dir.to_path_buf();
            let mut enclosing: Vec<&(usize, usize, String)> = inline
                .iter()
                .filter(|(open, close, _)| *open < offset && offset < *close)
                .collect();
            enclosing.sort_by_key(|(open, _, _)| *open);
            for (_, _, inline_name) in enclosing {
                dir.push(inline_name);
            }
            let flat = dir.join(format!("{name}.rs"));
            let nested = dir.join(&name).join("mod.rs");
            let target = if flat.is_file() {
                flat
            } else if nested.is_file() {
                nested
            } else {
                panic!(
                    "{}: `mod {name};` resolves to neither {} nor {}",
                    file.display(),
                    flat.display(),
                    nested.display()
                )
            };
            (target, dir.join(name))
        })
        .collect()
}

/// The value of a `#[path = "..."]` attribute on the item that starts at
/// `offset`, read from the attributes since the previous item.
fn path_attribute(code: &[u8], source: &str, offset: usize) -> Option<String> {
    let head = code[..offset]
        .iter()
        .rposition(|byte| matches!(byte, b';' | b'{' | b'}'))
        .map_or(0, |i| i + 1);
    let mut at = head;
    while at < offset {
        if let Some(after) = match_tokens(code, at, &["#", "[", "path", "=", "\""]) {
            let close = after + code[after..].iter().position(|byte| *byte == b'"')?;
            return Some(source[after..close].to_owned());
        }
        at += 1;
    }
    None
}

/// Offsets of each `impl` whose trait path ends in `Capability`.
fn capability_impl_offsets(code: &[u8]) -> Vec<usize> {
    word_offsets(code, b"impl")
        .into_iter()
        .filter(|start| {
            let mut at = skip_whitespace(code, start + 4);
            if code.get(at) == Some(&b'<') {
                at = skip_generics(code, at);
            }
            at = skip_whitespace(code, at);
            let path_start = at;
            while at < code.len() && (is_ident(code[at]) || code[at] == b':') {
                at += 1;
            }
            let path = &code[path_start..at];
            let last = path.rsplit(|byte| *byte == b':').next().unwrap_or(path);
            last == b"Capability" && starts_word(code, skip_whitespace(code, at), b"for")
        })
        .collect()
}

/// Blank every item marked `#[cfg(test)]`: a module, function, impl, `use`,
/// statement, field or variant.
fn blank_test_items(code: &mut [u8]) {
    let mut i = 0;
    while i < code.len() {
        let Some(after) = match_tokens(code, i, &["#", "[", "cfg", "(", "test", ")", "]"]) else {
            i += 1;
            continue;
        };
        let end = item_end(code, after);
        for byte in &mut code[i..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        i = end;
    }
}
