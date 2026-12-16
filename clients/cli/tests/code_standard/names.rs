//! The naming rules (GUIDELINES.md, "Code standard"), read from a file's
//! items and tokens: how many child modules a module has, whether two of
//! them share a meaning, the names that say nothing, the short forms, the
//! parameters of a type not named its word, the calls that pass bare
//! `bool`s, and the ticket and rule numbers of comments.
//! Every item is walked with `syn`'s visitor, also in a function body; a
//! macro's body is not read. The token rules read macro bodies too.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{
    Attribute, FnArg, GenericArgument, ImplItem, Item, Pat, PathArguments, Signature, TraitItem,
    Type, TypeParamBound,
};

use super::items::is_cfg_test;
use super::module_folder;

/// A module may have at most this many child modules.
pub(crate) const MAX_CHILD_MODULES: usize = 20;

/// Words that mean the same in a module's name: two siblings do not take
/// one each.
const SYNONYMS: &[&[&str]] = &[
    &["end", "ending", "finish", "done"],
    &["log", "record", "journal"],
    &["start", "begin", "open"],
    &["stop", "cancel", "abort"],
    &["check", "verify", "validate"],
    &["build", "make", "create"],
];

/// Module names that say nothing of what the module holds.
const VAGUE_MODULES: &[&str] = &[
    "util", "utils", "helper", "helpers", "misc", "common", "support", "types", "manager",
    "handlers", "base", "stuff",
];

/// Type-name endings that say a type exists, not what it is.
const VAGUE_TYPE_ENDS: &[&str] = &[
    "Manager", "Helper", "Util", "Utils", "Info", "Handler", "Wrapper", "Impl",
];

/// Function names that are a verb with no object.
const VAGUE_FUNCTIONS: &[&str] = &[
    "handle", "process", "execute", "perform", "go", "work", "run_with", "do_it",
];

/// Function-name beginnings and endings that say nothing of what it does.
/// `run_with_` keeps its underscore, so `run_within` says what it runs in.
const VAGUE_FUNCTION_STARTS: &[&str] = &["handle_", "do_", "run_with_"];
const VAGUE_FUNCTION_ENDS: &[&str] = &["_inner", "_impl", "_helper", "_2"];

/// Short forms a name does not use, in production code or tests: the full
/// word is written. They are `clippy.toml`'s `disallowed-names`, which clippy
/// reads for a binding and this rule for every use, so there is one list.
fn short_forms() -> &'static [String] {
    static FORMS: OnceLock<Vec<String>> = OnceLock::new();
    FORMS.get_or_init(|| {
        let path = super::repository_root().join("clippy.toml");
        let toml = std::fs::read_to_string(&path).expect("the repository's clippy.toml");
        disallowed_names(&toml)
    })
}

/// The names of `toml`'s `disallowed-names` list: each one quoted, the list
/// a key of its own line that ends at its first `]`.
fn disallowed_names(toml: &str) -> Vec<String> {
    let (_, rest) = toml
        .split_once("\ndisallowed-names = [")
        .expect("clippy.toml's disallowed-names");
    let (list, _) = rest.split_once(']').expect("the end of disallowed-names");
    list.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// The one word a parameter of each type is called, or ends in after `_`.
const PARAM_WORDS: &[(&str, &str)] = &[
    ("SessionView", "session_view"),
    ("Tokens", "tokens"),
    ("TraceMetrics", "metrics"),
    ("RowPaint", "paint"),
    ("Cursor", "cursor"),
    ("Formatter", "formatter"),
    ("CapabilityContext", "ctx"),
    ("Config", "cfg"),
    ("Capability", "capability"),
    ("CompletionRequest", "request"),
    ("SessionId", "session_id"),
    ("EventOut", "event_tx"),
    ("OpenRun", "run"),
    ("Shell", "shell"),
    ("AgentEvent", "event"),
    ("ModelRef", "model"),
    ("ProviderName", "provider"),
    ("BackendProtocol", "protocol"),
    ("SessionMemory", "memory"),
    ("ConfigWriter", "writer"),
];

/// The keywords a parenthesis can follow that make it no call (`if (a, b)`,
/// `return (true, false)`, `in (..)`).
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while", "yield",
];

/// What the naming rules find in one file.
pub(crate) struct NameReport {
    /// Its rows, each `(rule, key, count)`.
    pub(crate) rows: Vec<(String, String, usize)>,
    /// The structs, enums, unions, traits and type aliases its production
    /// code declares, for the glossary's `glossary-type`.
    pub(crate) types: Vec<String>,
}

/// What the naming rules find in one file. `test_file` makes the whole file
/// test code, which the production rules do not read.
pub(crate) fn report(
    path: &str,
    syntax: &syn::File,
    stream: &TokenStream,
    comments: &[String],
    test_file: bool,
) -> NameReport {
    let in_test = test_file || is_cfg_test(&syntax.attrs);
    let children = if in_test {
        Vec::new()
    } else {
        child_modules(&syntax.items)
    };
    let mut walk = Walk {
        in_test,
        aliases: param_aliases(&syntax.items),
        ..Walk::default()
    };
    walk.visit_file(syntax);
    let mut rows = Vec::new();
    let mut row = |rule: &str, key: String, count: usize| {
        if count > 0 {
            rows.push((rule.to_string(), key, count));
        }
    };
    let stem = module_name(path);
    let vague_stem = !in_test && VAGUE_MODULES.contains(&stem);
    row(
        "vague-name",
        path.to_string(),
        walk.vague + usize::from(vague_stem),
    );
    row("short-name", path.to_string(), short_names(stream.clone()));
    row("param-name", path.to_string(), walk.misnamed_params);
    row(
        "bool-literals",
        path.to_string(),
        bool_calls(stream.clone()),
    );
    let tickets = comments.iter().map(|comment| ticket_numbers(comment)).sum();
    row("ticket-number", path.to_string(), tickets);
    if children.len() > MAX_CHILD_MODULES {
        row("wide-module", path.to_string(), children.len());
    }
    for pair in sibling_pairs(&children) {
        row(
            "sibling-names",
            format!("{}::{pair}", module_folder(path)),
            1,
        );
    }
    NameReport {
        rows,
        types: walk.types,
    }
}

/// The name of the module a file holds: its stem, or its folder's name for a
/// `mod.rs`.
fn module_name(path: &str) -> &str {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default();
    match file {
        "mod.rs" => parts.next().unwrap_or_default(),
        _ => file.strip_suffix(".rs").unwrap_or(file),
    }
}

/// What a walk over every item of a file counts.
#[derive(Default)]
struct Walk {
    /// Within test code: a test file, or a `#[cfg(test)]` item.
    in_test: bool,
    /// Production names on the lists of names that say nothing.
    vague: usize,
    /// Parameters of a type of [`PARAM_WORDS`] not named its word, tests
    /// included.
    misnamed_params: usize,
    /// The types production code declares.
    types: Vec<String>,
    /// The file's type aliases of a type of [`PARAM_WORDS`], with its word:
    /// `type Cfg = Config` makes a `Cfg` parameter a `cfg`.
    aliases: Vec<(String, &'static str)>,
}

impl Walk {
    /// Walks what `attributes` mark, as test code when they hold
    /// `#[cfg(test)]`.
    fn within(&mut self, attributes: &[Attribute], walk: impl FnOnce(&mut Self)) {
        let outer = self.in_test;
        self.in_test |= is_cfg_test(attributes);
        walk(self);
        self.in_test = outer;
    }
}

impl<'ast> Visit<'ast> for Walk {
    fn visit_item(&mut self, item: &'ast Item) {
        self.within(item_attributes(item), |walk| {
            if !walk.in_test && vague_item(item) {
                walk.vague += 1;
            }
            if let Some(name) = declared_type(item).filter(|_| !walk.in_test) {
                walk.types.push(name.to_string());
            }
            visit::visit_item(walk, item);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attributes = match item {
            ImplItem::Const(item) => &item.attrs[..],
            ImplItem::Fn(item) => &item.attrs,
            ImplItem::Type(item) => &item.attrs,
            ImplItem::Macro(item) => &item.attrs,
            _ => &[],
        };
        self.within(attributes, |walk| visit::visit_impl_item(walk, item));
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let attributes = match item {
            TraitItem::Const(item) => &item.attrs[..],
            TraitItem::Fn(item) => &item.attrs,
            TraitItem::Type(item) => &item.attrs,
            TraitItem::Macro(item) => &item.attrs,
            _ => &[],
        };
        self.within(attributes, |walk| visit::visit_trait_item(walk, item));
    }

    fn visit_signature(&mut self, signature: &'ast Signature) {
        if !self.in_test && vague_function(&signature.ident.to_string()) {
            self.vague += 1;
        }
        self.misnamed_params += signature
            .inputs
            .iter()
            .filter(|input| match input {
                FnArg::Typed(typed) => misnamed_param(typed, &self.aliases),
                FnArg::Receiver(_) => false,
            })
            .count();
        visit::visit_signature(self, signature);
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.misnamed_params += closure
            .inputs
            .iter()
            .filter(
                |input| matches!(input, Pat::Type(typed) if misnamed_param(typed, &self.aliases)),
            )
            .count();
        visit::visit_expr_closure(self, closure);
    }
}

/// An item's own attributes.
fn item_attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

/// A type named for being a type ([`VAGUE_TYPE_ENDS`], or `Base`), or an
/// inline module named in [`VAGUE_MODULES`]; a function is read by its
/// signature.
fn vague_item(item: &Item) -> bool {
    if let Item::Mod(module) = item {
        return module.content.is_some()
            && VAGUE_MODULES.contains(&module.ident.to_string().as_str());
    }
    declared_type(item).is_some_and(|name| vague_type(&name.to_string()))
}

/// The name of the type `item` declares: a struct, enum, union, trait or
/// type alias.
fn declared_type(item: &Item) -> Option<&syn::Ident> {
    match item {
        Item::Struct(item) => Some(&item.ident),
        Item::Enum(item) => Some(&item.ident),
        Item::Union(item) => Some(&item.ident),
        Item::Trait(item) => Some(&item.ident),
        Item::Type(item) => Some(&item.ident),
        _ => None,
    }
}

/// `Base`, or a name whose last word (from its last capital) is one of
/// [`VAGUE_TYPE_ENDS`]: `JobInfo`, `McpManager`.
fn vague_type(name: &str) -> bool {
    let last_word = name
        .rfind(|letter: char| letter.is_ascii_uppercase())
        .map_or(name, |at| &name[at..]);
    name == "Base" || VAGUE_TYPE_ENDS.contains(&last_word)
}

/// A function named a verb with no object ([`VAGUE_FUNCTIONS`]), or
/// beginning or ending in a word that says nothing (`handle_key`,
/// `load_inner`).
fn vague_function(name: &str) -> bool {
    VAGUE_FUNCTIONS.contains(&name)
        || VAGUE_FUNCTION_STARTS
            .iter()
            .any(|start| name.starts_with(start))
        || VAGUE_FUNCTION_ENDS.iter().any(|end| name.ends_with(end))
}

/// Each pair of `children` one of which is the other with an `s`, or both of
/// one group of [`SYNONYMS`], as `a+b` in alphabetical order.
fn sibling_pairs(children: &[String]) -> Vec<String> {
    let names: BTreeSet<&str> = children.iter().map(String::as_str).collect();
    let names: Vec<&str> = names.into_iter().collect();
    let mut pairs = Vec::new();
    for (at, first) in names.iter().enumerate() {
        for second in &names[at + 1..] {
            if share_a_meaning(first, second) {
                pairs.push(format!("{first}+{second}"));
            }
        }
    }
    pairs
}

/// Whether two module names are one word: a plural of the other, or two
/// words of one group of [`SYNONYMS`].
fn share_a_meaning(first: &str, second: &str) -> bool {
    let plural = |one: &str, other: &str| other.strip_suffix('s') == Some(one);
    plural(first, second)
        || plural(second, first)
        || SYNONYMS
            .iter()
            .any(|group| group.contains(&first) && group.contains(&second))
}

/// The production child modules of a module whose items are `items`, in
/// source order: each `mod name;` and `mod name { .. }` but a
/// `#[cfg(test)]` one.
pub(crate) fn child_modules(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Mod(module) if !is_cfg_test(&module.attrs) => Some(module.ident.to_string()),
            _ => None,
        })
        .collect()
}

/// A parameter, of a function or a closure, bound to a name whose type is
/// one of [`PARAM_WORDS`] (or an alias of one in `aliases`), and whose name
/// is not the type's word and does not end in `_<word>`.
fn misnamed_param(typed: &syn::PatType, aliases: &[(String, &'static str)]) -> bool {
    let Pat::Ident(binding) = &*typed.pat else {
        return false;
    };
    let name = binding.ident.unraw().to_string();
    tabled_word(&typed.ty, aliases)
        .is_some_and(|word| name != word && !name.ends_with(&format!("_{word}")))
}

/// The type aliases of `items`, at any depth, that name a type of
/// [`PARAM_WORDS`], each with that type's word.
fn param_aliases(items: &[Item]) -> Vec<(String, &'static str)> {
    let mut aliases = Vec::new();
    for item in items {
        match item {
            Item::Type(alias) => {
                if let Some(word) = tabled_word(&alias.ty, &[]) {
                    aliases.push((alias.ident.to_string(), word));
                }
            }
            Item::Mod(module) => {
                if let Some((_, items)) = &module.content {
                    aliases.extend(param_aliases(items));
                }
            }
            _ => {}
        }
    }
    aliases
}

/// The word of [`PARAM_WORDS`] for the type `written` names, read through
/// `&`, `&mut`, `Option`, `Arc`, `Box`, `impl` and `dyn`, by its last name,
/// or through one of the file's `aliases`.
fn tabled_word(written: &Type, aliases: &[(String, &'static str)]) -> Option<&'static str> {
    let bounds = |bounds: &syn::punctuated::Punctuated<TypeParamBound, syn::Token![+]>| {
        bounds.iter().find_map(|bound| match bound {
            TypeParamBound::Trait(bound) => word_of(bound.path.segments.last()?, aliases),
            _ => None,
        })
    };
    match written {
        Type::Reference(reference) => tabled_word(&reference.elem, aliases),
        Type::Paren(inner) => tabled_word(&inner.elem, aliases),
        Type::Group(inner) => tabled_word(&inner.elem, aliases),
        Type::ImplTrait(written) => bounds(&written.bounds),
        Type::TraitObject(written) => bounds(&written.bounds),
        Type::Path(path) => {
            let last = path.path.segments.last()?;
            if !matches!(last.ident.to_string().as_str(), "Option" | "Arc" | "Box") {
                return word_of(last, aliases);
            }
            match &last.arguments {
                PathArguments::AngleBracketed(arguments) => match arguments.args.first() {
                    Some(GenericArgument::Type(inner)) => tabled_word(inner, aliases),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    }
}

/// The word of [`PARAM_WORDS`] for a type named `segment`, or of the type
/// one of `aliases` names.
fn word_of(segment: &syn::PathSegment, aliases: &[(String, &'static str)]) -> Option<&'static str> {
    PARAM_WORDS
        .iter()
        .find(|(name, _)| segment.ident == name)
        .map(|(_, word)| *word)
        .or_else(|| {
            aliases
                .iter()
                .find(|(name, _)| segment.ident == name)
                .map(|(_, word)| *word)
        })
}

/// The identifiers of `stream` that are one of [`short_forms`], at every
/// nesting level, a raw one (`r#ws`) too, but a field or method after `.`
/// and a name after `::` (another crate's, or a path's).
fn short_names(stream: TokenStream) -> usize {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut count = 0;
    for (at, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Group(group) => count += short_names(group.stream()),
            TokenTree::Ident(ident) => {
                let name = ident.unraw().to_string();
                let before = |back: usize| at.checked_sub(back).map(|before| &trees[before]);
                let after_dot = before(1).is_some_and(|tree| is_punct(tree, '.'));
                let after_path = before(1).is_some_and(|tree| is_punct(tree, ':'))
                    && before(2).is_some_and(|tree| is_punct(tree, ':'));
                if short_forms().contains(&name) && !after_dot && !after_path {
                    count += 1;
                }
            }
            _ => {}
        }
    }
    count
}

fn is_punct(tree: &TokenTree, expected: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == expected)
}

/// The calls of `stream`, at every nesting level, macro bodies included,
/// that pass two or more arguments that are the bare literal `true` or
/// `false`: a parenthesis right after a name that is no keyword (`f(..)`,
/// `.fold(..)`, `Self(..)`), or after a turbofish (`f::<T>(..)`). A macro's
/// own arguments (`assert_eq!(a, true)`) and a tuple are not a call.
fn bool_calls(stream: TokenStream) -> usize {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut count = 0;
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        count += bool_calls(group.stream());
        let called = callee_end(&trees, at).is_some_and(|before| {
            matches!(&trees[before], TokenTree::Ident(name)
                if !KEYWORDS.contains(&name.to_string().as_str()))
        });
        if called && group.delimiter() == Delimiter::Parenthesis && bare_bools(group.stream()) >= 2
        {
            count += 1;
        }
    }
    count
}

/// Where the callee's name ends before the group at `at`: the token before
/// it, or, past a turbofish `::<..>`, the token before the `::`.
fn callee_end(trees: &[TokenTree], at: usize) -> Option<usize> {
    let before = at.checked_sub(1)?;
    if !is_punct(&trees[before], '>') {
        return Some(before);
    }
    let mut depth = 0_usize;
    let mut back = before;
    loop {
        if is_punct(&trees[back], '>') {
            depth += 1;
        } else if is_punct(&trees[back], '<') {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        back = back.checked_sub(1)?;
    }
    let colons = back.checked_sub(2)?;
    if is_punct(&trees[colons], ':') && is_punct(&trees[colons + 1], ':') {
        colons.checked_sub(1)
    } else {
        None
    }
}

/// How many of the comma-separated arguments in `arguments` are the bare
/// literal `true` or `false`.
fn bare_bools(arguments: TokenStream) -> usize {
    let trees: Vec<TokenTree> = arguments.into_iter().collect();
    trees
        .split(|tree| is_punct(tree, ','))
        .filter(|argument| {
            matches!(argument, [TokenTree::Ident(literal)] if literal == "true" || literal == "false")
        })
        .count()
}

/// Ticket numbers in a comment: `#` and two to four digits, the number
/// ending there: not five digits, nor a colour of hex digits, nor in a code
/// span closed on the line, which quotes code or what it shows
/// (`[Image #10]`).
pub(crate) fn ticket_numbers(comment: &str) -> usize {
    let bytes = comment.as_bytes();
    let ticks: Vec<usize> = (0..bytes.len()).filter(|&at| bytes[at] == b'`').collect();
    let quoted = |at: usize| {
        ticks
            .as_chunks::<2>()
            .0
            .iter()
            .any(|[open, close]| (*open..*close).contains(&at))
    };
    (0..bytes.len())
        .filter(|&at| {
            if quoted(at) {
                return false;
            }
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            bytes[at] == b'#'
                && (2..=4).contains(&digits)
                && !bytes
                    .get(at + 1 + digits)
                    .is_some_and(|&byte| is_word_byte(byte))
        })
        .count()
}

/// Rule numbers in a comment: a capital `R` and one or two digits as a word,
/// not inside a longer word (`HR12`, `R2D2`) and not with three digits.
pub(crate) fn comment_rule_numbers(comment: &str) -> usize {
    let bytes = comment.as_bytes();
    (0..bytes.len())
        .filter(|&at| {
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            bytes[at] == b'R'
                && (1..=2).contains(&digits)
                && !at
                    .checked_sub(1)
                    .is_some_and(|before| is_word_byte(bytes[before]))
                && !bytes
                    .get(at + 1 + digits)
                    .is_some_and(|&byte| is_word_byte(byte))
        })
        .count()
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
