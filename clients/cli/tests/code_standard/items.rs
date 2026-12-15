//! The rules read from a file's items, parsed with `syn`: struct sizes, the
//! types a file declares and the inherent `impl`s it writes, the signatures
//! that fail with a `String`, the views it draws, the drawing functions and
//! methods that take a `&mut`, its type aliases, its inline modules, and which
//! of its modules are test code.

use syn::punctuated::Punctuated;
use syn::{
    Attribute, Block, Expr, Fields, FnArg, GenericArgument, GenericParam, ImplItem, Item, ItemImpl,
    Lit, Meta, PathArguments, ReturnType, Signature, Stmt, Token, TraitItem, Type, TypeParamBound,
    Visibility, WherePredicate,
};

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
    /// each type by its last name ([`held_type`]).
    pub(crate) held: Vec<(String, Vec<String>)>,
    /// Production functions, visible beyond their module, with
    /// `Result<_, String>` in their signature.
    pub(crate) string_errors: usize,
    /// The types production code writes `impl Render for`.
    pub(crate) renders: Vec<String>,
    /// For each production function or method that returns an element (but
    /// a `render` of `impl Render` or `impl RenderOnce`), the types it takes
    /// by `&mut`, `&mut self` as its `impl`'s type; the package's views among
    /// them make it a `mutable-draw`.
    pub(crate) mutable_draws: Vec<Vec<String>>,
    /// `(alias, aliased)` for each production `type` alias of a path, by
    /// their last names: a view taken by an alias is still a view.
    pub(crate) aliases: Vec<(String, String)>,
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
        ..ItemFacts::default()
    };
    let in_test = test_file || facts.test_only;
    walk(&file.items, &[], in_test, &mut facts);
    facts
}

fn walk(items: &[Item], within: &[String], in_test: bool, facts: &mut ItemFacts) {
    for item in items {
        bodies(item, within, in_test, facts);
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
                        let held = fields.named.iter().filter_map(|field| held_type(&field.ty));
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
                if !test && is_visible(&item.vis) {
                    facts.string_errors += item
                        .items
                        .iter()
                        .filter(|member| {
                            matches!(member, TraitItem::Fn(method)
                                if !is_cfg_test(&method.attrs) && has_string_error(&method.sig))
                        })
                        .count();
                }
            }
            Item::Fn(item) => {
                let production = !in_test && !is_cfg_test(&item.attrs);
                if production && is_visible(&item.vis) && has_string_error(&item.sig) {
                    facts.string_errors += 1;
                }
                if production {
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
                facts.string_errors += item
                    .items
                    .iter()
                    .filter(|member| {
                        matches!(member, ImplItem::Fn(method)
                            if !is_cfg_test(&method.attrs)
                                && is_visible(&method.vis)
                                && has_string_error(&method.sig))
                    })
                    .count();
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
}

fn declare(facts: &mut ItemFacts, in_test: bool, name: &syn::Ident) {
    if !in_test {
        facts.declared.push(name.to_string());
    }
}

/// Visible beyond its module: `pub`, `pub(crate)`, `pub(super)` or
/// `pub(in …)`.
fn is_visible(visibility: &Visibility) -> bool {
    !matches!(visibility, Visibility::Inherited)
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

/// `Result<_, String>` anywhere in a signature: its result, a parameter
/// (`impl FnOnce() -> Result<(), String>`), or a generic bound.
fn has_string_error(signature: &Signature) -> bool {
    returns_string_error(&signature.output)
        || signature.inputs.iter().any(|input| match input {
            FnArg::Typed(typed) => holds(&typed.ty),
            FnArg::Receiver(_) => false,
        })
        || signature
            .generics
            .params
            .iter()
            .any(|parameter| match parameter {
                GenericParam::Type(parameter) => parameter.bounds.iter().any(bound_holds),
                _ => false,
            })
        || signature
            .generics
            .where_clause
            .iter()
            .flat_map(|clause| &clause.predicates)
            .any(|predicate| match predicate {
                WherePredicate::Type(predicate) => {
                    holds(&predicate.bounded_ty) || predicate.bounds.iter().any(bound_holds)
                }
                _ => false,
            })
}

fn returns_string_error(output: &ReturnType) -> bool {
    match output {
        ReturnType::Type(_, returned) => holds(returned),
        ReturnType::Default => false,
    }
}

/// Whether `written` is or contains `Result<_, String>`.
fn holds(written: &Type) -> bool {
    match written {
        Type::Path(path) => path_holds(&path.path),
        Type::Reference(reference) => holds(&reference.elem),
        Type::Ptr(pointer) => holds(&pointer.elem),
        Type::Slice(slice) => holds(&slice.elem),
        Type::Array(array) => holds(&array.elem),
        Type::Paren(inner) => holds(&inner.elem),
        Type::Group(inner) => holds(&inner.elem),
        Type::Tuple(tuple) => tuple.elems.iter().any(holds),
        Type::ImplTrait(bounds) => bounds.bounds.iter().any(bound_holds),
        Type::TraitObject(bounds) => bounds.bounds.iter().any(bound_holds),
        Type::BareFn(function) => {
            function.inputs.iter().any(|input| holds(&input.ty))
                || returns_string_error(&function.output)
        }
        _ => false,
    }
}

fn bound_holds(bound: &TypeParamBound) -> bool {
    matches!(bound, TypeParamBound::Trait(bound) if path_holds(&bound.path))
}

fn path_holds(path: &syn::Path) -> bool {
    is_string_result(path)
        || path
            .segments
            .iter()
            .any(|segment| match &segment.arguments {
                PathArguments::AngleBracketed(arguments) => {
                    arguments.args.iter().any(|argument| match argument {
                        GenericArgument::Type(written) => holds(written),
                        GenericArgument::AssocType(associated) => holds(&associated.ty),
                        _ => false,
                    })
                }
                PathArguments::Parenthesized(arguments) => {
                    arguments.inputs.iter().any(holds) || returns_string_error(&arguments.output)
                }
                PathArguments::None => false,
            })
}

/// `Result<_, String>` itself.
fn is_string_result(path: &syn::Path) -> bool {
    let Some(result) = path.segments.last() else {
        return false;
    };
    let PathArguments::AngleBracketed(arguments) = &result.arguments else {
        return false;
    };
    let types: Vec<&Type> = arguments
        .args
        .iter()
        .filter_map(|argument| match argument {
            GenericArgument::Type(written) => Some(written),
            _ => None,
        })
        .collect();
    result.ident == "Result"
        && types.len() == 2
        && matches!(types[1], Type::Path(error) if error.path.segments.last().is_some_and(
            |last| last.ident == "String" && last.arguments.is_none()
        ))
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
fn held_type(written: &Type) -> Option<String> {
    let Type::Path(path) = written else {
        return None;
    };
    let last = path.path.segments.last()?;
    if !matches!(last.ident.to_string().as_str(), "Option" | "Vec" | "Box") {
        return Some(last.ident.to_string());
    }
    match &last.arguments {
        PathArguments::AngleBracketed(arguments) => match arguments.args.first() {
            Some(GenericArgument::Type(inner)) => held_type(inner),
            _ => None,
        },
        _ => None,
    }
}

/// The last name of a type written as a path: `Shell` of `super::Shell`.
fn last_ident(written: &Type) -> Option<String> {
    match written {
        Type::Path(path) => path.path.segments.last().map(|last| last.ident.to_string()),
        _ => None,
    }
}
