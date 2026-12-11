//! The rules read from a file's items, parsed with `syn`: struct sizes (T2),
//! the types a file declares and the inherent `impl`s it writes (T1, N2), and
//! `pub fn`s that fail with a `String` (E1).

use syn::{
    Attribute, Fields, GenericArgument, ImplItem, Item, PathArguments, ReturnType, Signature, Type,
    Visibility,
};

/// A struct may have at most this many named fields (T2).
pub(crate) const MAX_FIELDS: usize = 20;

/// What one file's items say, per rule.
#[derive(Debug, Default)]
pub(crate) struct ItemFacts {
    /// T2: `(struct, named fields)` for each struct over [`MAX_FIELDS`],
    /// test code included.
    pub(crate) big_structs: Vec<(String, usize)>,
    /// The structs, enums, unions and traits production code declares.
    pub(crate) declared: Vec<String>,
    /// The types production code writes an inherent `impl` for.
    pub(crate) inherent_impls: Vec<String>,
    /// E1: production `pub fn`s that return `Result<_, String>`.
    pub(crate) string_errors: usize,
}

/// The facts of `file`'s items; all of them are test code when `test_file`.
pub(crate) fn facts(file: &syn::File, test_file: bool) -> ItemFacts {
    let mut facts = ItemFacts::default();
    walk(&file.items, test_file, &mut facts);
    facts
}

fn walk(items: &[Item], in_test: bool, facts: &mut ItemFacts) {
    for item in items {
        match item {
            Item::Struct(item) => {
                if let Fields::Named(fields) = &item.fields {
                    if fields.named.len() > MAX_FIELDS {
                        facts
                            .big_structs
                            .push((item.ident.to_string(), fields.named.len()));
                    }
                }
                declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident);
            }
            Item::Enum(item) => declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident),
            Item::Union(item) => declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident),
            Item::Trait(item) => declare(facts, in_test || is_cfg_test(&item.attrs), &item.ident),
            Item::Fn(item) => {
                let production = !in_test && !is_cfg_test(&item.attrs);
                if production && is_string_error(&item.vis, &item.sig) {
                    facts.string_errors += 1;
                }
            }
            Item::Impl(item) if item.trait_.is_none() => {
                if in_test || is_cfg_test(&item.attrs) {
                    continue;
                }
                if let Some(name) = type_name(&item.self_ty) {
                    facts.inherent_impls.push(name);
                }
                facts.string_errors += item
                    .items
                    .iter()
                    .filter(|member| match member {
                        ImplItem::Fn(method) => {
                            !is_cfg_test(&method.attrs) && is_string_error(&method.vis, &method.sig)
                        }
                        _ => false,
                    })
                    .count();
            }
            Item::Mod(item) => {
                if let Some((_, content)) = &item.content {
                    walk(content, in_test || is_cfg_test(&item.attrs), facts);
                }
            }
            _ => {}
        }
    }
}

fn declare(facts: &mut ItemFacts, in_test: bool, name: &syn::Ident) {
    if !in_test {
        facts.declared.push(name.to_string());
    }
}

/// Whether `attrs` hold `#[cfg(test)]`.
fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .meta
                .require_list()
                .is_ok_and(|list| list.tokens.to_string() == "test")
    })
}

/// The last name of a path type: `Shell` for `Shell`, `crate::Shell` or
/// `Shell<T>`.
fn type_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

/// E1: a `pub` (not `pub(crate)`) function returning `Result<_, String>`.
fn is_string_error(vis: &Visibility, sig: &Signature) -> bool {
    if !matches!(vis, Visibility::Public(_)) {
        return false;
    }
    let ReturnType::Type(_, ty) = &sig.output else {
        return false;
    };
    let Type::Path(path) = &**ty else {
        return false;
    };
    let Some(result) = path.path.segments.last() else {
        return false;
    };
    let PathArguments::AngleBracketed(arguments) = &result.arguments else {
        return false;
    };
    let types: Vec<&Type> = arguments
        .args
        .iter()
        .filter_map(|argument| match argument {
            GenericArgument::Type(ty) => Some(ty),
            _ => None,
        })
        .collect();
    result.ident == "Result"
        && types.len() == 2
        && matches!(types[1], Type::Path(error) if error.path.segments.last().is_some_and(
            |last| last.ident == "String" && last.arguments.is_none()
        ))
}
