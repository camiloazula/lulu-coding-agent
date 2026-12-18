//! The rules read from a file's items, parsed with `syn`: struct sizes, the
//! types a file declares and the inherent `impl`s it writes, the places that
//! write an error as text, the views it draws, the drawing functions and
//! methods that take a `&mut`, its type aliases, its inline modules, and which
//! of its modules are test code.

use std::collections::BTreeSet;

use syn::punctuated::Punctuated;
use syn::{
    Attribute, Block, Expr, Fields, FnArg, GenericArgument, ImplItem, Item, ItemImpl, Lit, Meta,
    PathArguments, ReturnType, Signature, Stmt, Token, TraitItem, Type, TypeParamBound, TypePath,
    UseTree,
};

use super::errors;

/// A struct may have at most this many named fields.
pub(crate) const MAX_FIELDS: usize = 20;

/// What one file's items say, per rule.
#[derive(Debug, Default)]
pub(crate) struct ItemFacts {
    /// `(struct, named fields)` for each struct over [`MAX_FIELDS`], test
    /// code included.
    pub(crate) wide_structs: Vec<(String, usize)>,
    /// The structs, enums, unions and traits production code declares.
    pub(crate) declared: Vec<String>,
    /// The structs with named fields and the enums production code declares:
    /// the types that may be a part. A tuple or newtype struct (`NodeId(u64)`)
    /// is an id, and a unit struct holds nothing.
    pub(crate) parts: Vec<String>,
    /// The types production code writes an inherent `impl` for.
    pub(crate) inherent_impls: Vec<String>,
    /// `(struct, the types of its named fields)` for each production struct,
    /// each type by its last name ([`held_type`]), but a type from outside
    /// the crate.
    pub(crate) held: Vec<(String, Vec<String>)>,
    /// The names the file's `use`s bring in from outside the crate
    /// ([`foreign_names`]).
    pub(crate) foreign: BTreeSet<String>,
    /// The places production code writes an error as text
    /// ([`errors::text_errors`]).
    pub(crate) string_errors: usize,
    /// The error variants production code declares that only carry words
    /// ([`errors::opaque_errors`]).
    pub(crate) opaque_errors: usize,
    /// The places production code branches on words written for a reader
    /// ([`errors::prose_matches`]).
    pub(crate) prose_matches: usize,
    /// The places production code makes an error text on its way up
    /// ([`errors::stringified_errors`]).
    pub(crate) stringified_errors: usize,
    /// The types production code writes `impl Render for`.
    pub(crate) renders: Vec<String>,
    /// For each production function or method that returns an element (but
    /// a `render` of `impl Render` or `impl RenderOnce`), the types it takes
    /// by `&mut`, `&mut self` as its `impl`'s type; the package's views among
    /// them make it a `mutable-draw`.
    pub(crate) mutable_draws: Vec<Vec<String>>,
    /// The production functions and methods that take a parameter whose
    /// type ends in `Frame` and another by `&mut` (`&mut self` too): a
    /// terminal's `mutable-draw`.
    pub(crate) frame_draws: usize,
    /// `(alias, aliased)` for each production `type` alias of a path, by
    /// their last names: a view taken by an alias is still a view.
    pub(crate) aliases: Vec<(String, String)>,
    /// The structs, enums, unions and `impl`s production code writes, an
    /// inline module's too: what a crate's root file counts for `root-type`.
    pub(crate) type_items: usize,
    /// The file is `#![cfg(test)]`.
    pub(crate) test_only: bool,
    /// The out-of-line modules the file declares as test code.
    pub(crate) test_modules: Vec<TestModule>,
    /// Every inline module, in source order.
    pub(crate) inline_modules: Vec<InlineModule>,
}

/// An inline `mod name { .. }`: where it is, its name, and whether it is a
/// test module of production code (`#[cfg(test)]` on it, outside test code).
#[derive(Debug)]
pub(crate) struct InlineModule {
    /// The inline modules it is declared in, outermost first.
    pub(crate) within: Vec<String>,
    pub(crate) name: String,
    pub(crate) test: bool,
}

/// An out-of-line `#[cfg(test)] mod name;` (or any `mod name;` within test
/// code): its file and folder are test code.
#[derive(Debug)]
pub(crate) struct TestModule {
    /// The inline modules it is declared in, outermost first.
    pub(crate) within: Vec<String>,
    pub(crate) name: String,
    /// Its `#[path = "…"]`, if it has one.
    pub(crate) path: Option<String>,
}

/// The facts of `file`'s items; all of them are test code when `test_file`.
pub(crate) fn facts(file: &syn::File, test_file: bool) -> ItemFacts {
    let mut facts = ItemFacts {
        test_only: is_cfg_test(&file.attrs),
        foreign: foreign_names(&file.items),
        ..ItemFacts::default()
    };
    let in_test = test_file || facts.test_only;
    walk(&file.items, &[], in_test, &mut facts);
    facts
}

fn walk(items: &[Item], within: &[String], in_test: bool, facts: &mut ItemFacts) {
    for item in items {
        bodies(item, within, in_test, facts);
        if !in_test && type_item_attributes(item).is_some_and(|attributes| !is_cfg_test(attributes))
        {
            facts.type_items += 1;
        }
        if !in_test {
            facts.string_errors += errors::text_errors(item);
            facts.opaque_errors += errors::opaque_errors(item);
            facts.prose_matches += errors::prose_matches(item);
            facts.stringified_errors += errors::stringified_errors(item);
        }
        match item {
            Item::Struct(item) => {
                let test = in_test || is_cfg_test(&item.attrs);
                if let Fields::Named(fields) = &item.fields {
                    if fields.named.len() > MAX_FIELDS {
                        facts
                            .wide_structs
                            .push((item.ident.to_string(), fields.named.len()));
                    }
                    if !test {
                        let held = fields
                            .named
                            .iter()
                            .filter_map(|field| held_type(&field.ty, &facts.foreign));
                        facts.held.push((item.ident.to_string(), held.collect()));
                        facts.parts.push(item.ident.to_string());
                    }
                }
                declare(facts, test, &item.ident);
            }
            Item::Enum(item) => {
                let test = in_test || is_cfg_test(&item.attrs);
                if !test {
                    facts.parts.push(item.ident.to_string());
                }
                declare(facts, test, &item.ident);
            }
            Item::Union(item) => declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident),
            Item::Trait(item) => {
                let test = in_test || is_cfg_test(&item.attrs);
                declare(facts, test, &item.ident);
                if !test {
                    for member in &item.items {
                        if let TraitItem::Fn(method) = member {
                            if !is_cfg_test(&method.attrs) {
                                draw(facts, &method.sig, None);
                            }
                        }
                    }
                }
            }
            Item::Fn(item) => {
                if !in_test && !is_cfg_test(&item.attrs) {
                    draw(facts, &item.sig, None);
                }
            }
            Item::Type(item) => {
                if !in_test && !is_cfg_test(&item.attrs) {
                    if let Some(aliased) = last_ident(&item.ty) {
                        facts.aliases.push((item.ident.to_string(), aliased));
                    }
                }
            }
            Item::Impl(item) if item.trait_.is_none() => {
                if in_test || is_cfg_test(&item.attrs) {
                    continue;
                }
                if let Type::Path(path) = &*item.self_ty {
                    if let Some(last) = path.path.segments.last() {
                        facts.inherent_impls.push(last.ident.to_string());
                    }
                }
                impl_draws(item, facts);
            }
            Item::Impl(item) => {
                if in_test || is_cfg_test(&item.attrs) {
                    continue;
                }
                if trait_is(item, &["Render"]) {
                    facts.renders.extend(last_ident(&item.self_ty));
                }
                impl_draws(item, facts);
            }
            Item::Mod(item) => module(item, within, in_test, facts),
            _ => {}
        }
    }
}

/// The attributes of a struct, an enum, a union or an `impl`, or `None` for
/// any other item.
fn type_item_attributes(item: &Item) -> Option<&[Attribute]> {
    match item {
        Item::Struct(declared) => Some(&declared.attrs),
        Item::Enum(declared) => Some(&declared.attrs),
        Item::Union(declared) => Some(&declared.attrs),
        Item::Impl(implementation) => Some(&implementation.attrs),
        _ => None,
    }
}

/// An inline module is walked; an out-of-line one in test code is recorded.
fn module(item: &syn::ItemMod, within: &[String], in_test: bool, facts: &mut ItemFacts) {
    let test = in_test || is_cfg_test(&item.attrs);
    let name = item.ident.to_string();
    match &item.content {
        Some((_, content)) => {
            let inner = inline_module(item, within, in_test, facts);
            walk(content, &inner, test, facts);
        }
        None if test => facts.test_modules.push(TestModule {
            within: within.to_vec(),
            name,
            path: path_attribute(&item.attrs),
        }),
        None => {}
    }
}

/// Records an inline module, and gives the modules its items are within.
fn inline_module(
    item: &syn::ItemMod,
    within: &[String],
    in_test: bool,
    facts: &mut ItemFacts,
) -> Vec<String> {
    facts.inline_modules.push(InlineModule {
        within: within.to_vec(),
        name: item.ident.to_string(),
        test: !in_test && is_cfg_test(&item.attrs),
    });
    let mut inner = within.to_vec();
    inner.push(item.ident.to_string());
    inner
}

/// The inline modules declared in the function bodies of `item`, as
/// statements of the body; a body's other items are read by no rule.
fn bodies(item: &Item, within: &[String], in_test: bool, facts: &mut ItemFacts) {
    let mut body = |block: &Block, attributes: &[Attribute], in_test: bool| {
        let in_test = in_test || is_cfg_test(attributes);
        for statement in &block.stmts {
            if let Stmt::Item(inner) = statement {
                body_item(inner, within, in_test, facts);
            }
        }
    };
    match item {
        Item::Fn(function) => body(&function.block, &function.attrs, in_test),
        Item::Impl(implementation) => {
            let in_test = in_test || is_cfg_test(&implementation.attrs);
            for member in &implementation.items {
                if let ImplItem::Fn(method) = member {
                    body(&method.block, &method.attrs, in_test);
                }
            }
        }
        Item::Trait(declared) => {
            let in_test = in_test || is_cfg_test(&declared.attrs);
            for member in &declared.items {
                if let TraitItem::Fn(method) = member {
                    if let Some(block) = &method.default {
                        body(block, &method.attrs, in_test);
                    }
                }
            }
        }
        _ => {}
    }
}

/// An item of a function body: its inline modules, and the bodies in it.
fn body_item(item: &Item, within: &[String], in_test: bool, facts: &mut ItemFacts) {
    bodies(item, within, in_test, facts);
    if let Item::Mod(module) = item {
        if let Some((_, content)) = &module.content {
            let inner = inline_module(module, within, in_test, facts);
            let in_test = in_test || is_cfg_test(&module.attrs);
            for inner_item in content {
                body_item(inner_item, &inner, in_test, facts);
            }
        }
    }
}

/// The draws of an `impl`'s methods, all but the `render` that `impl Render`
/// and `impl RenderOnce` must write.
fn impl_draws(item: &ItemImpl, facts: &mut ItemFacts) {
    let drawing = trait_is(item, &["Render", "RenderOnce"]);
    let self_name = last_ident(&item.self_ty);
    for member in &item.items {
        if let ImplItem::Fn(method) = member {
            let exempt = drawing && method.sig.ident == "render";
            if !exempt && !is_cfg_test(&method.attrs) {
                draw(facts, &method.sig, self_name.as_deref());
            }
        }
    }
}

/// Whether `item` implements a trait named, by its last name, in `names`.
fn trait_is(item: &ItemImpl, names: &[&str]) -> bool {
    item.trait_.as_ref().is_some_and(|(_, path, _)| {
        path.segments
            .last()
            .is_some_and(|last| names.contains(&last.ident.to_string().as_str()))
    })
}

/// Records a function that returns an element, with what it takes by `&mut`;
/// `Self` is `self_name`.
fn draw(facts: &mut ItemFacts, signature: &Signature, self_name: Option<&str>) {
    if returns_element(&signature.output) {
        facts
            .mutable_draws
            .push(mutable_types(signature, self_name));
    }
    if draws_a_frame_mutably(signature) {
        facts.frame_draws += 1;
    }
}

/// Whether a signature takes a parameter whose type ends in `Frame` (through
/// `&` and `&mut`) and another parameter, or its receiver, by `&mut`.
fn draws_a_frame_mutably(signature: &Signature) -> bool {
    let mut frame = false;
    let mut other_mutable = false;
    for input in &signature.inputs {
        let written = match input {
            FnArg::Typed(typed) => &*typed.ty,
            FnArg::Receiver(receiver) => &*receiver.ty,
        };
        let (taken, mutable) = match written {
            Type::Reference(reference) => (&*reference.elem, reference.mutability.is_some()),
            other => (other, false),
        };
        if last_ident(taken).is_some_and(|name| name.ends_with("Frame")) {
            frame = true;
        } else if mutable {
            other_mutable = true;
        }
    }
    frame && other_mutable
}

fn declare(facts: &mut ItemFacts, in_test: bool, name: &syn::Ident) {
    if !in_test {
        facts.declared.push(name.to_string());
    }
}

/// Whether `attributes` hold `#[cfg(test)]` (or `#![cfg(test)]`), also
/// within an `all` or an `any`: `#[cfg(all(test, unix))]`.
pub(crate) fn is_cfg_test(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .meta
                .require_list()
                .and_then(syn::MetaList::parse_args::<Meta>)
                .is_ok_and(|predicate| names_test(&predicate))
    })
}

/// Whether a `cfg` predicate is `test`, or an `all` or `any` holding one.
fn names_test(predicate: &Meta) -> bool {
    match predicate {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|inner| inner.iter().any(names_test)),
        _ => false,
    }
}

/// The `"…"` of a `#[path = "…"]`.
fn path_attribute(attributes: &[Attribute]) -> Option<String> {
    attributes
        .iter()
        .find_map(|attribute| match &attribute.meta {
            Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
                Expr::Lit(literal) => match &literal.lit {
                    Lit::Str(text) => Some(text.value()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
}

/// The types an element is drawn as: a function returning one of them, also
/// in an `Option` or a `Vec`, draws.
const ELEMENTS: &[&str] = &[
    "IntoElement",
    "Element",
    "AnyElement",
    "AnyView",
    "Div",
    "Stateful",
];

/// Whether a function's result names an element ([`ELEMENTS`]).
fn returns_element(output: &ReturnType) -> bool {
    match output {
        ReturnType::Type(_, returned) => names_element(returned),
        ReturnType::Default => false,
    }
}

fn names_element(written: &Type) -> bool {
    match written {
        Type::Path(path) => path.path.segments.last().is_some_and(|last| {
            ELEMENTS.contains(&last.ident.to_string().as_str())
                || ((last.ident == "Option" || last.ident == "Vec")
                    && matches!(&last.arguments, PathArguments::AngleBracketed(arguments)
                        if arguments.args.iter().any(|argument| matches!(argument,
                            GenericArgument::Type(inner) if names_element(inner)))))
        }),
        Type::ImplTrait(bounds) => bounds.bounds.iter().any(|bound| {
            matches!(bound, TypeParamBound::Trait(bound)
                if bound.path.segments.last().is_some_and(
                    |last| ELEMENTS.contains(&last.ident.to_string().as_str())))
        }),
        Type::Paren(inner) => names_element(&inner.elem),
        Type::Group(inner) => names_element(&inner.elem),
        _ => false,
    }
}

/// The types a signature's parameters take by `&mut`, by their last name,
/// `&mut self` included; `Self` is `self_name`.
fn mutable_types(signature: &Signature, self_name: Option<&str>) -> Vec<String> {
    signature
        .inputs
        .iter()
        .filter_map(|input| {
            let written = match input {
                FnArg::Typed(typed) => &*typed.ty,
                FnArg::Receiver(receiver) => &*receiver.ty,
            };
            match written {
                Type::Reference(reference) if reference.mutability.is_some() => {
                    match last_ident(&reference.elem) {
                        Some(name) if name == "Self" => self_name.map(str::to_string),
                        name => name,
                    }
                }
                _ => None,
            }
        })
        .collect()
}

/// The type a field holds, by its last name, read through `Option`, `Vec`
/// and `Box` only: `Dock` of `Option<Box<dock::Dock>>`, but `Rc` of
/// `Rc<Dock>` and `Entity` of `Entity<Dock>`, for a handle holds no part.
/// A type from outside the crate ([`rooted_outside`]) is none: `Range` of
/// `std::ops::Range<usize>`, or `Point` after `use gpui::Point`, is not the
/// package's own `Range` or `Point`.
fn held_type(written: &Type, foreign: &BTreeSet<String>) -> Option<String> {
    let Type::Path(path) = written else {
        return None;
    };
    let last = path.path.segments.last()?;
    if !matches!(last.ident.to_string().as_str(), "Option" | "Vec" | "Box") {
        return (!rooted_outside(path, foreign)).then(|| last.ident.to_string());
    }
    match &last.arguments {
        PathArguments::AngleBracketed(arguments) => match arguments.args.first() {
            Some(GenericArgument::Type(inner)) => held_type(inner, foreign),
            _ => None,
        },
        _ => None,
    }
}

/// A type path rooted outside the crate: written from `::`, `std`, `core` or
/// `alloc`, or from a name in `foreign` (`Point` after `use gpui::Point`,
/// `ops::Range` after `use std::ops`). Any other root is the crate's.
fn rooted_outside(path: &TypePath, foreign: &BTreeSet<String>) -> bool {
    if path.path.leading_colon.is_some() {
        return true;
    }
    path.path.segments.first().is_some_and(|root| {
        let root = root.ident.to_string();
        matches!(root.as_str(), "std" | "core" | "alloc") || foreign.contains(&root)
    })
}

/// The names the `use`s of `items`, inline modules' too, bind from outside
/// the crate: each name a `use` binds whose path is not rooted at `crate`,
/// `self`, `super` or a module the file declares. `Point` of
/// `use gpui::Point`, `P` of `use gpui::Point as P`, `ops` of
/// `use std::ops`; a glob binds no name it shows.
fn foreign_names(items: &[Item]) -> BTreeSet<String> {
    let mut modules = BTreeSet::new();
    let mut bound = Vec::new();
    uses(items, &mut modules, &mut bound);
    bound
        .into_iter()
        .filter(|(root, _)| {
            !matches!(root.as_str(), "crate" | "self" | "super") && !modules.contains(root)
        })
        .map(|(_, name)| name)
        .collect()
}

/// The modules `items` declare, and `(root, name)` for each name their
/// `use`s bind, `::` as the root of a path from `::`.
fn uses(items: &[Item], modules: &mut BTreeSet<String>, bound: &mut Vec<(String, String)>) {
    for item in items {
        match item {
            Item::Mod(item) => {
                modules.insert(item.ident.to_string());
                if let Some((_, content)) = &item.content {
                    uses(content, modules, bound);
                }
            }
            Item::Use(item) => {
                let root = item.leading_colon.map(|_| "::".to_string());
                use_names(&item.tree, root, None, bound);
            }
            _ => {}
        }
    }
}

/// `(root, name)` for each name `tree` binds, `root` the first name of its
/// path and `parent` the name before `tree` (what `self` in a group binds).
fn use_names(
    tree: &UseTree,
    root: Option<String>,
    parent: Option<String>,
    bound: &mut Vec<(String, String)>,
) {
    match tree {
        UseTree::Path(path) => {
            let name = path.ident.to_string();
            let root = root.unwrap_or_else(|| name.clone());
            use_names(&path.tree, Some(root), Some(name), bound);
        }
        UseTree::Name(named) => {
            let name = named.ident.to_string();
            let name = if name == "self" { parent } else { Some(name) };
            if let Some(name) = name {
                bound.push((root.unwrap_or_else(|| name.clone()), name));
            }
        }
        UseTree::Rename(renamed) => {
            let root = root.unwrap_or_else(|| renamed.ident.to_string());
            bound.push((root, renamed.rename.to_string()));
        }
        UseTree::Glob(_) => {}
        UseTree::Group(group) => {
            for tree in &group.items {
                use_names(tree, root.clone(), parent.clone(), bound);
            }
        }
    }
}

/// The last name of a type written as a path: `Shell` of `super::Shell`.
fn last_ident(written: &Type) -> Option<String> {
    match written {
        Type::Path(path) => path.path.segments.last().map(|last| last.ident.to_string()),
        _ => None,
    }
}
