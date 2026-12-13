//! The rules read from a file's items, parsed with `syn`: struct sizes, the
//! types a file declares and the inherent `impl`s it writes, the signatures
//! that fail with a `String`, the views it draws and the drawing functions
//! that take a `&mut`, and which of its modules are test code.

use syn::{
    Attribute, Expr, Fields, FnArg, GenericArgument, GenericParam, ImplItem, Item, Lit, Meta,
    PathArguments, ReturnType, Signature, TraitItem, Type, TypeParamBound, Visibility,
    WherePredicate,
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
    /// The types production code writes an inherent `impl` for.
    pub(crate) inherent_impls: Vec<String>,
    /// Production functions, visible beyond their module, with
    /// `Result<_, String>` in their signature.
    pub(crate) string_errors: usize,
    /// The types production code writes `impl Render for`.
    pub(crate) renders: Vec<String>,
    /// For each production free function that returns an element, the types
    /// it takes by `&mut`; the package's views among them make it a
    /// `mutable-draw`.
    pub(crate) mutable_draws: Vec<Vec<String>>,
    /// The file is `#![cfg(test)]`.
    pub(crate) test_only: bool,
    /// The out-of-line modules the file declares as test code.
    pub(crate) test_modules: Vec<TestModule>,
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
        match item {
            Item::Struct(item) => {
                if let Fields::Named(fields) = &item.fields {
                    if fields.named.len() > MAX_FIELDS {
                        facts
                            .wide_structs
                            .push((item.ident.to_string(), fields.named.len()));
                    }
                }
                declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident);
            }
            Item::Enum(item) => declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident),
            Item::Union(item) => declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident),
            Item::Trait(item) => {
                let test = in_test || is_cfg_test(&item.attrs);
                declare(facts, test, &item.ident);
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
                if production && returns_element(&item.sig.output) {
                    facts.mutable_draws.push(mutable_types(&item.sig));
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
                let render = item.trait_.as_ref().is_some_and(|(_, path, _)| {
                    path.segments
                        .last()
                        .is_some_and(|last| last.ident == "Render")
                });
                if render && !in_test && !is_cfg_test(&item.attrs) {
                    facts.renders.extend(last_ident(&item.self_ty));
                }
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
            let mut inner = within.to_vec();
            inner.push(name);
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

/// Whether `attributes` hold `#[cfg(test)]` (or `#![cfg(test)]`).
fn is_cfg_test(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .meta
                .require_list()
                .is_ok_and(|list| list.tokens.to_string() == "test")
    })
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
const ELEMENTS: &[&str] = &["IntoElement", "AnyElement", "Div", "Stateful"];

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

/// The types a signature's parameters take by `&mut`, by their last name.
fn mutable_types(signature: &Signature) -> Vec<String> {
    signature
        .inputs
        .iter()
        .filter_map(|input| match input {
            FnArg::Typed(typed) => match &*typed.ty {
                Type::Reference(reference) if reference.mutability.is_some() => {
                    last_ident(&reference.elem)
                }
                _ => None,
            },
            FnArg::Receiver(_) => None,
        })
        .collect()
}

/// The last name of a type written as a path: `Shell` of `super::Shell`.
fn last_ident(written: &Type) -> Option<String> {
    match written {
        Type::Path(path) => path.path.segments.last().map(|last| last.ident.to_string()),
        _ => None,
    }
}
