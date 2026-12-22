//! Fifth rule: the layout of a capability crate. Each package under
//! `capabilities/` implements `Capability` once outside test code, in
//! `src/capability.rs`; its `src/lib.rs` is a map, holding docs, attributes,
//! `mod x;` (no inline module), `use`, `pub const ID` and `pub fn register`
//! or `pub fn register_*` and nothing else; and
//! each type that implements `Capability` names in its `fn hooks` (as
//! `<field>: Some(self)`) exactly the hook traits it implements anywhere in
//! the package, its tests included, so no hook is written and never asked.
//! A tool's arguments live with the tools: a `#[derive(ToolArgs)]` is in
//! `src/tools/` or `src/tools.rs`.
//!
//! The scans read tokens, not syntax: comments and literals are blanked
//! first, and a type is known by the last segment of its path, so two types
//! of one name in a package count as one.

use super::rust::{
    blank_comments_and_literals, is_ident, item_end, match_tokens, matching_close, skip_generics,
    skip_whitespace, starts_word, word_offsets,
};
use super::scans::capability_impls;
use super::*;

/// The seven hook traits, each with the `Hooks` field that names it.
const HOOK_TRAITS: &[(&str, &str)] = &[
    ("TurnHooks", "turn"),
    ("RequestHooks", "request"),
    ("ToolGates", "gates"),
    ("ToolResultHooks", "results"),
    ("FinishHooks", "finish"),
    ("SlashCommands", "slash"),
    ("Lifecycle", "lifecycle"),
];

/// How many packages `capabilities/` holds: a package that leaves the
/// folder, or a new one, is a change this test is told of.
const CAPABILITY_PACKAGES: usize = 15;

#[test]
fn every_capability_crate_keeps_the_layout() {
    let workspace = load_workspace();
    let capabilities = workspace
        .packages
        .iter()
        .filter(|package| package.folder == Some(Folder::Capabilities))
        .count();
    assert_eq!(capabilities, CAPABILITY_PACKAGES);
    let violations = capability_crate_violations(&workspace);
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

/// Every way a package under `capabilities/` breaks the layout.
fn capability_crate_violations(workspace: &Workspace) -> Vec<String> {
    let mut violations = Vec::new();
    for package in workspace
        .packages
        .iter()
        .filter(|package| package.folder == Some(Folder::Capabilities))
    {
        let dir = workspace.root.join(&package.dir);
        violations.extend(impl_violations(workspace, package));
        violations.extend(lib_violations(package, &dir.join("src/lib.rs")));
        violations.extend(hook_violations(package, &dir));
        violations.extend(args_violations(package, &dir));
    }
    violations
}

// ---------------------------------------------------------------------------
// One `impl Capability`, in `src/capability.rs`.
// ---------------------------------------------------------------------------

fn impl_violations(workspace: &Workspace, package: &Package) -> Vec<String> {
    let impls = capability_impls(&package.roots);
    let home = workspace.root.join(&package.dir).join("src/capability.rs");
    if impls.len() == 1 && impls[0].0 == home {
        return Vec::new();
    }
    let at = impls
        .iter()
        .map(|(file, line)| {
            let file = file.strip_prefix(&workspace.root).unwrap_or(file);
            format!("{}:{line}", file.to_string_lossy().replace('\\', "/"))
        })
        .collect::<Vec<_>>();
    let found = if at.is_empty() {
        "nowhere".to_owned()
    } else {
        format!("at {}", at.join(", "))
    };
    vec![format!(
        "`{}` (capabilities/) implements `Capability` {found}: a capability crate \
         implements it once, in src/capability.rs",
        package.name
    )]
}

// ---------------------------------------------------------------------------
// `src/lib.rs` is a map.
// ---------------------------------------------------------------------------

fn lib_violations(package: &Package, lib: &Path) -> Vec<String> {
    let source =
        fs::read_to_string(lib).unwrap_or_else(|error| panic!("read {}: {error}", lib.display()));
    let code = blank_comments_and_literals(&source);
    off_the_map(&code)
        .into_iter()
        .map(|(offset, item)| {
            let line = source[..offset].matches('\n').count() + 1;
            format!(
                "`{}` (capabilities/) has `{item}` in src/lib.rs:{line}: a capability crate's \
                 lib.rs holds only docs, attributes, `mod x;`, `use`, `pub const ID` and \
                 `pub fn register*`",
                package.name
            )
        })
        .collect()
}

/// The top-level items of `code` (a file, comments and literals blanked)
/// that a map does not hold, as `(offset, what it is)`.
fn off_the_map(code: &[u8]) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut at = skip_whitespace(code, 0);
    while at < code.len() {
        if code[at] == b'#' {
            at = attribute_end(code, at);
        } else if code[at] == b';' {
            at += 1;
        } else {
            let start = at;
            // `pub` alone: `pub(crate)` and `pub(super)` are no part of the
            // crate's surface, and `ID` and `register` are.
            let mut public = starts_word(code, at, b"pub");
            let mut visibility = String::new();
            if public {
                at = skip_whitespace(code, at + 3);
                if code.get(at) == Some(&b'(') {
                    let close = paren_end(code, at);
                    visibility = format!("pub{} ", String::from_utf8_lossy(&code[at..close]));
                    public = false;
                    at = skip_whitespace(code, close);
                }
            }
            let keyword = word_at(code, at);
            let name_at = skip_whitespace(code, at + keyword.len());
            let name = word_at(code, name_at);
            let declared = code.get(skip_whitespace(code, name_at + name.len())) == Some(&b';');
            let allowed = match keyword.as_str() {
                // `mod name;`: a module in a file of its own, never one inline.
                "mod" => declared,
                "use" => true,
                "const" => public && name == "ID",
                "fn" => public && (name == "register" || name.starts_with("register_")),
                _ => false,
            };
            if !allowed {
                let item = if keyword.is_empty() {
                    String::from_utf8_lossy(&code[at..=at]).into_owned()
                } else if keyword == "mod" {
                    format!("{visibility}mod {name} {{ .. }}")
                } else {
                    format!("{visibility}{keyword}")
                };
                found.push((start, item));
            }
            at = if keyword == "use" {
                code[at..]
                    .iter()
                    .position(|byte| *byte == b';')
                    .map_or(code.len(), |offset| at + offset + 1)
            } else {
                item_end(code, at).max(at + 1)
            };
        }
        at = skip_whitespace(code, at);
    }
    found
}

/// The offset just past the attribute (`#[..]` or `#![..]`) at `at`.
fn attribute_end(code: &[u8], at: usize) -> usize {
    let Some(open) = code[at..]
        .iter()
        .position(|byte| *byte == b'[')
        .map(|offset| at + offset)
    else {
        return code.len();
    };
    let mut depth = 0usize;
    for (offset, byte) in code.iter().enumerate().skip(open) {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return offset + 1;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// The offset just past the `)` matching the `(` at `open`.
fn paren_end(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (offset, byte) in code.iter().enumerate().skip(open) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return offset + 1;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// The identifier that starts at `at`, or nothing.
fn word_at(code: &[u8], at: usize) -> String {
    let end = code[at.min(code.len())..]
        .iter()
        .position(|byte| !is_ident(*byte))
        .map_or(code.len(), |offset| at + offset);
    String::from_utf8_lossy(&code[at.min(end)..end]).into_owned()
}

// ---------------------------------------------------------------------------
// Each hook trait a type implements is named in its `fn hooks`.
// ---------------------------------------------------------------------------

/// What one package says of each type: the hook fields its impls stand
/// for, and the ones its `fn hooks` names, with where each was seen.
#[derive(Default)]
struct HookSides {
    implemented: BTreeMap<&'static str, String>,
    named: BTreeMap<&'static str, String>,
    capability: bool,
}

fn hook_violations(package: &Package, dir: &Path) -> Vec<String> {
    let mut types: BTreeMap<String, HookSides> = BTreeMap::new();
    for file in rust_files(dir) {
        let source = fs::read_to_string(&file)
            .unwrap_or_else(|error| panic!("read {}: {error}", file.display()));
        let code = blank_comments_and_literals(&source);
        let relative = file
            .strip_prefix(dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let place =
            |offset: usize| format!("{relative}:{}", source[..offset].matches('\n').count() + 1);
        for (offset, trait_name, type_name, body) in trait_impls(&code) {
            let sides = types.entry(type_name).or_default();
            if trait_name == "Capability" {
                sides.capability = true;
                for (field, at) in named_hooks(&code, body) {
                    sides.named.entry(field).or_insert_with(|| place(at));
                }
            } else if let Some((_, field)) =
                HOOK_TRAITS.iter().find(|(name, _)| *name == trait_name)
            {
                sides
                    .implemented
                    .entry(field)
                    .or_insert_with(|| place(offset));
            }
        }
    }
    let mut violations = Vec::new();
    for (type_name, sides) in &types {
        for (field, at) in &sides.implemented {
            if !sides.named.contains_key(field) {
                let trait_name = trait_of(field);
                let why = if sides.capability {
                    format!("its `fn hooks` does not name `{field}: Some(self)`")
                } else {
                    "it implements no `Capability` to name it".to_owned()
                };
                violations.push(format!(
                    "`{}` (capabilities/): `{type_name}` implements `{trait_name}` at {at}, \
                     and {why}: a hook a capability does not name is never asked",
                    package.name
                ));
            }
        }
        for (field, at) in &sides.named {
            if !sides.implemented.contains_key(field) {
                violations.push(format!(
                    "`{}` (capabilities/): `{type_name}` names `{field}` in `fn hooks` at {at}, \
                     and the package has no `impl {} for {type_name}`",
                    package.name,
                    trait_of(field)
                ));
            }
        }
    }
    violations
}

fn trait_of(field: &str) -> &'static str {
    HOOK_TRAITS
        .iter()
        .find(|(_, name)| *name == field)
        .map_or("?", |(trait_name, _)| trait_name)
}

// ---------------------------------------------------------------------------
// A tool's arguments, in `src/tools/` or `src/tools.rs`.
// ---------------------------------------------------------------------------

/// Each `#[derive(.., ToolArgs, ..)]` of the package in `dir` outside its
/// `src/tools/` folder and its `src/tools.rs`.
fn args_violations(package: &Package, dir: &Path) -> Vec<String> {
    let mut violations = Vec::new();
    for file in rust_files(dir) {
        let relative = file
            .strip_prefix(dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if relative == "src/tools.rs" || relative.starts_with("src/tools/") {
            continue;
        }
        let source = fs::read_to_string(&file)
            .unwrap_or_else(|error| panic!("read {}: {error}", file.display()));
        let code = blank_comments_and_literals(&source);
        for at in word_offsets(&code, b"ToolArgs") {
            if in_derive(&code, at) {
                let line = source[..at].matches('\n').count() + 1;
                violations.push(format!(
                    "`{}` (capabilities/): `#[derive(ToolArgs)]` at {relative}:{line}: a tool's \
                     arguments live in `src/tools/` or `src/tools.rs`",
                    package.name
                ));
            }
        }
    }
    violations
}

/// Whether the word at `at` stands in a `#[derive(..)]`: the last `[`
/// before it opens an attribute that says `derive` and has not closed.
fn in_derive(code: &[u8], at: usize) -> bool {
    code[..at]
        .iter()
        .rposition(|&byte| byte == b'[')
        .is_some_and(|open| {
            let inside = &code[open..at];
            !inside.contains(&b']') && !word_offsets(inside, b"derive").is_empty()
        })
}

/// Every `.rs` file under `dir`, build output left out.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut queue = vec![dir.to_path_buf()];
    while let Some(folder) = queue.pop() {
        let entries = fs::read_dir(&folder)
            .unwrap_or_else(|error| panic!("read {}: {error}", folder.display()));
        for entry in entries {
            let path = entry.expect("read a folder entry").path();
            if path.is_dir() {
                if path.file_name().is_none_or(|name| name != "target") {
                    queue.push(path);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Each `impl <Trait> for <Type>` in `code` whose trait is `Capability` or
/// a hook trait, as `(offset, trait, type, (block open, block close))`.
fn trait_impls(code: &[u8]) -> Vec<(usize, String, String, (usize, usize))> {
    let mut found = Vec::new();
    for start in word_offsets(code, b"impl") {
        let mut at = skip_whitespace(code, start + 4);
        if code.get(at) == Some(&b'<') {
            at = skip_generics(code, at);
        }
        at = skip_whitespace(code, at);
        let path_start = at;
        while at < code.len() && (is_ident(code[at]) || code[at] == b':') {
            at += 1;
        }
        let path = String::from_utf8_lossy(&code[path_start..at]).into_owned();
        let trait_name = path.rsplit(':').next().unwrap_or("").to_owned();
        let wanted =
            trait_name == "Capability" || HOOK_TRAITS.iter().any(|(name, _)| *name == trait_name);
        at = skip_whitespace(code, at);
        if !wanted || !starts_word(code, at, b"for") {
            continue;
        }
        at = skip_whitespace(code, at + 3);
        let type_start = at;
        while at < code.len() && (is_ident(code[at]) || code[at] == b':') {
            at += 1;
        }
        let type_path = String::from_utf8_lossy(&code[type_start..at]).into_owned();
        let type_name = type_path.rsplit(':').next().unwrap_or("").to_owned();
        let Some(open) = code[at..]
            .iter()
            .position(|byte| *byte == b'{')
            .map(|offset| at + offset)
        else {
            continue;
        };
        found.push((
            start,
            trait_name,
            type_name,
            (open, matching_close(code, open)),
        ));
    }
    found
}

/// The `Hooks` fields the `fn hooks` inside the impl block `body` names as
/// `<field>: Some(self)`, each with its offset.
fn named_hooks(code: &[u8], (open, close): (usize, usize)) -> Vec<(&'static str, usize)> {
    let Some(hooks) = word_offsets(&code[..close], b"fn")
        .into_iter()
        .filter(|at| *at > open)
        .find(|at| {
            match_tokens(code, *at, &["fn", "hooks"]).is_some_and(|end| !is_ident(code[end]))
        })
    else {
        return Vec::new();
    };
    let Some(body_open) = code[hooks..close]
        .iter()
        .position(|byte| *byte == b'{')
        .map(|offset| hooks + offset)
    else {
        return Vec::new();
    };
    let body_close = matching_close(code, body_open);
    let mut named = Vec::new();
    for (_, field) in HOOK_TRAITS {
        let found = word_offsets(&code[..body_close], field.as_bytes())
            .into_iter()
            .filter(|at| *at > body_open)
            .find(|at| match_tokens(code, *at, &[*field, ":", "Some", "(", "self", ")"]).is_some());
        if let Some(at) = found {
            named.push((*field, at));
        }
    }
    named
}

// ---------------------------------------------------------------------------
// Each rule broken on purpose.
// ---------------------------------------------------------------------------

/// A throwaway package under `capabilities/`: `files` are `(path under the
/// package, contents)`, with the library root at `src/lib.rs`.
fn capability_crate(root: &Path, name: &str, files: &[(&str, &str)]) -> Package {
    let dir = format!("capabilities/{name}");
    for (path, contents) in files {
        let path = root.join(&dir).join(path);
        fs::create_dir_all(path.parent().expect("a file sits in a directory"))
            .expect("create the package's directories");
        fs::write(&path, contents).expect("write a package file");
    }
    Package {
        roots: vec![root.join(&dir).join("src/lib.rs")],
        ..package(&format!("capability-{name}"), &dir, &[])
    }
}

fn check(root: &Path, package: Package) -> Vec<String> {
    capability_crate_violations(&Workspace {
        root: root.to_path_buf(),
        packages: vec![package],
    })
}

const MAP: &str = "//! A capability.\n\
     #![expect(deprecated, reason = \"a crate attribute\")]\n\
     use std::sync::Arc;\n\
     mod capability;\n\
     #[cfg(test)]\n\
     mod tests;\n\
     pub use capability::Feature;\n\
     /// Its name.\n\
     pub const ID: &str = \"feature\";\n\
     #[must_use]\n\
     pub fn register() -> Arc<Feature> {\n    Arc::new(Feature)\n}\n\
     pub fn register_quiet() -> Arc<Feature> {\n    Arc::new(Feature)\n}\n";

const CAPABILITY: &str = "pub struct Feature;\n\
     impl Capability for Feature {\n\
     \x20   fn hooks(&self) -> Hooks<'_> {\n\
     \x20       Hooks { turn: Some(self), ..Hooks::default() }\n\
     \x20   }\n\
     }\n\
     impl TurnHooks for Feature {}\n";

#[test]
fn a_capability_crate_that_keeps_the_layout_passes() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    let fine = capability_crate(
        root,
        "fine",
        &[
            ("src/lib.rs", MAP),
            ("src/capability.rs", CAPABILITY),
            ("src/tests.rs", "impl Capability for Double {}\n"),
        ],
    );
    assert_eq!(check(root, fine), Vec::<String>::new());
}

#[test]
fn a_capability_impl_twice_or_outside_capability_rs_fails() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    let elsewhere = capability_crate(
        root,
        "elsewhere",
        &[
            ("src/lib.rs", "mod capability;\nmod feature;\n"),
            ("src/capability.rs", "pub struct Unused;\n"),
            (
                "src/feature.rs",
                "pub struct Feature;\nimpl Capability for Feature {}\n",
            ),
        ],
    );
    assert_eq!(
        check(root, elsewhere),
        [
            "`capability-elsewhere` (capabilities/) implements `Capability` at \
             capabilities/elsewhere/src/feature.rs:2: a capability crate implements it \
             once, in src/capability.rs"
        ]
    );

    let twice = capability_crate(
        root,
        "twice",
        &[
            ("src/lib.rs", "mod capability;\n"),
            (
                "src/capability.rs",
                "impl Capability for First {}\nimpl Capability for Second {}\n",
            ),
        ],
    );
    assert_eq!(
        check(root, twice),
        [
            "`capability-twice` (capabilities/) implements `Capability` at \
             capabilities/twice/src/capability.rs:1, capabilities/twice/src/capability.rs:2: \
             a capability crate implements it once, in src/capability.rs"
        ]
    );
}

#[test]
fn a_lib_that_is_more_than_a_map_fails() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    let lib = format!(
        "{MAP}macro_rules! twice {{ ($x:expr) => {{ $x; $x }}; }}\n\
         static COUNT: u8 = 0;\n\
         pub const OTHER: &str = \"other\";\n\
         pub fn helper() {{}}\n\
         mod inline {{ fn helper() {{}} }}\n\
         pub(crate) const ID: &str = \"feature\";\n\
         pub(super) fn register_more() {{}}\n\
         pub fn registered() {{}}\n"
    );
    let crowded = capability_crate(
        root,
        "crowded",
        &[
            ("src/lib.rs", lib.as_str()),
            ("src/capability.rs", CAPABILITY),
        ],
    );
    let rule = "a capability crate's lib.rs holds only docs, attributes, `mod x;`, `use`, \
                `pub const ID` and `pub fn register*`";
    let has = |item: &str, line: usize| {
        format!("`capability-crowded` (capabilities/) has `{item}` in src/lib.rs:{line}: {rule}")
    };
    assert_eq!(
        check(root, crowded),
        [
            has("macro_rules", 17),
            has("static", 18),
            has("const", 19),
            has("fn", 20),
            has("mod inline { .. }", 21),
            has("pub(crate) const", 22),
            has("pub(super) fn", 23),
            has("fn", 24),
        ]
    );
}

#[test]
fn a_hook_trait_a_capability_does_not_name_fails() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    // `request: Some(self)` outside `fn hooks` names nothing.
    let capability = format!(
        "{CAPABILITY}impl RequestHooks for Feature {{}}\n\
         impl Feature {{\n\
         \x20   fn look_alike(&self) -> Hooks<'_> {{\n\
         \x20       Hooks {{ request: Some(self), ..Hooks::default() }}\n\
         \x20   }}\n\
         }}\n"
    );
    let unnamed = capability_crate(
        root,
        "unnamed",
        &[
            ("src/lib.rs", MAP),
            ("src/capability.rs", capability.as_str()),
            (
                "src/tests.rs",
                "impl Capability for Double {\n\
                 \x20   fn hooks(&self) -> Hooks<'_> {\n\
                 \x20       Hooks { finish: Some(self), ..Hooks::default() }\n\
                 \x20   }\n\
                 }\n\
                 impl Lifecycle for Double {}\n",
            ),
        ],
    );
    assert_eq!(
        check(root, unnamed),
        [
            "`capability-unnamed` (capabilities/): `Double` implements `Lifecycle` at \
             src/tests.rs:6, and its `fn hooks` does not name `lifecycle: Some(self)`: a hook \
             a capability does not name is never asked",
            "`capability-unnamed` (capabilities/): `Double` names `finish` in `fn hooks` at \
             src/tests.rs:3, and the package has no `impl FinishHooks for Double`",
            "`capability-unnamed` (capabilities/): `Feature` implements `RequestHooks` at \
             src/capability.rs:8, and its `fn hooks` does not name `request: Some(self)`: a \
             hook a capability does not name is never asked",
        ]
    );
}

#[test]
fn tool_arguments_outside_tools_fail() {
    let root = tempfile::TempDir::new().expect("temp workspace");
    let root = root.path();
    let derive = "#[derive(Debug, Deserialize, tool_macro::ToolArgs)]\nstruct Args {}\n";
    let capability = format!("{CAPABILITY}{derive}");
    // In `src/tools/` and `src/tools.rs` it is at home; an import, a bound
    // and another attribute are no derive.
    let elsewhere = "use tool_macro::ToolArgs;\n#[derive(Debug)]\nstruct Kept;\n\
                     fn read<A: ToolArgs>() {}\n#[expect(dead_code, reason = \"ToolArgs\")]\n\
                     fn quiet() {}\n";
    let args = capability_crate(
        root,
        "args",
        &[
            ("src/lib.rs", MAP),
            ("src/capability.rs", capability.as_str()),
            ("src/tools.rs", derive),
            ("src/tools/read.rs", derive),
            ("src/lookup.rs", elsewhere),
        ],
    );
    assert_eq!(
        check(root, args),
        [
            "`capability-args` (capabilities/): `#[derive(ToolArgs)]` at src/capability.rs:8: \
             a tool's arguments live in `src/tools/` or `src/tools.rs`"
        ]
    );
}
