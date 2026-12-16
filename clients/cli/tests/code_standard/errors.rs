//! The error rules, read from a file's items with `syn`: an error written as
//! text (`string-error`), a variant that only carries words
//! (`opaque-error`), code that branches on words written for a reader
//! (`prose-match`), and an error made text on its way up
//! (`stringified-error`). The caller hands over production items only, and
//! walks a module's items itself.

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, Fields, FnArg, GenericArgument, GenericParam, ImplItem, Item,
    PathArguments, ReturnType, Signature, Token, TraitItem, Type, TypeParamBound, WherePredicate,
};

use super::items::is_cfg_test;

/// The places in `item`, a production item, where an error is written as
/// text: a function's signature and its body (each counts once), a field of a
/// struct, a union or a variant, and a `type` alias, of a trait's or an
/// `impl`'s too. An alias of `String` itself is counted, so that the error
/// cannot hide behind a name.
pub(crate) fn text_errors(item: &Item) -> usize {
    match item {
        Item::Fn(function) if !is_cfg_test(&function.attrs) => {
            function_errors(&function.sig, Some(&function.block))
        }
        Item::Trait(declared) if !is_cfg_test(&declared.attrs) => declared
            .items
            .iter()
            .map(|member| match member {
                TraitItem::Fn(method) if !is_cfg_test(&method.attrs) => {
                    function_errors(&method.sig, method.default.as_ref())
                }
                TraitItem::Type(associated) if !is_cfg_test(&associated.attrs) => associated
                    .default
                    .as_ref()
                    .map_or(0, |(_, written)| usize::from(holds(written))),
                _ => 0,
            })
            .sum(),
        Item::Impl(implementation) if !is_cfg_test(&implementation.attrs) => implementation
            .items
            .iter()
            .map(|member| match member {
                ImplItem::Fn(method) if !is_cfg_test(&method.attrs) => {
                    function_errors(&method.sig, Some(&method.block))
                }
                ImplItem::Type(associated) if !is_cfg_test(&associated.attrs) => {
                    usize::from(holds(&associated.ty))
                }
                _ => 0,
            })
            .sum(),
        Item::Struct(declared) if !is_cfg_test(&declared.attrs) => field_errors(&declared.fields),
        Item::Enum(declared) if !is_cfg_test(&declared.attrs) => declared
            .variants
            .iter()
            .filter(|variant| !is_cfg_test(&variant.attrs))
            .map(|variant| field_errors(&variant.fields))
            .sum(),
        Item::Union(declared) if !is_cfg_test(&declared.attrs) => declared
            .fields
            .named
            .iter()
            .filter(|field| !is_cfg_test(&field.attrs) && holds(&field.ty))
            .count(),
        Item::Type(alias) if !is_cfg_test(&alias.attrs) => {
            usize::from(holds(&alias.ty) || is_named(&alias.ty, "String"))
        }
        _ => 0,
    }
}

/// The variants of `item`, a production enum that derives `thiserror::Error`,
/// that only carry words: one field, text ([`is_text`]), and the message
/// that field alone (`{0}`, or `{name}` of a named one). A tuple or named
/// struct that derives it and is only that counts once too.
pub(crate) fn opaque_errors(item: &Item) -> usize {
    match item {
        Item::Enum(declared) if derives_error(&declared.attrs) => declared
            .variants
            .iter()
            .filter(|variant| {
                !is_cfg_test(&variant.attrs) && only_words(&variant.attrs, &variant.fields)
            })
            .count(),
        Item::Struct(declared)
            if !is_cfg_test(&declared.attrs) && derives_error(&declared.attrs) =>
        {
            usize::from(only_words(&declared.attrs, &declared.fields))
        }
        _ => 0,
    }
}

/// Whether `attributes` derive a macro named `Error` (`thiserror::Error`,
/// or `Error` imported from it), and not under `cfg(test)`.
fn derives_error(attributes: &[Attribute]) -> bool {
    !is_cfg_test(attributes)
        && attributes.iter().any(|attribute| {
            attribute.path().is_ident("derive")
                && attribute
                    .parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
                    .is_ok_and(|derived| {
                        derived.iter().any(|path| {
                            path.segments
                                .last()
                                .is_some_and(|last| last.ident == "Error")
                        })
                    })
        })
}

/// One field of text, shown by `#[error(..)]` as itself and nothing more:
/// `{0}` or `{name}`, or `"{}"` with the field (`.0`, `.name`).
fn only_words(attributes: &[Attribute], fields: &Fields) -> bool {
    let mut each = fields.iter();
    let (Some(field), None) = (each.next(), each.next()) else {
        return false;
    };
    let member = field.ident.clone().map_or_else(
        || syn::Member::Unnamed(syn::Index::from(0)),
        syn::Member::Named,
    );
    is_text(&field.ty)
        && attributes.iter().any(|attribute| {
            attribute.path().is_ident("error")
                && attribute
                    .parse_args_with(|input: syn::parse::ParseStream<'_>| {
                        shows_alone(input, &member)
                    })
                    .unwrap_or(false)
        })
}

/// Whether an `#[error(..)]`'s arguments show `member` and nothing else:
/// `"{0}"`, `"{name}"`, or `"{}", .0` and `"{}", .name`.
fn shows_alone(input: syn::parse::ParseStream<'_>, member: &syn::Member) -> syn::Result<bool> {
    let message: syn::LitStr = input.parse()?;
    if input.is_empty() {
        let alone = match member {
            syn::Member::Named(name) => format!("{{{name}}}"),
            syn::Member::Unnamed(index) => format!("{{{}}}", index.index),
        };
        return Ok(message.value() == alone);
    }
    input.parse::<Token![,]>()?;
    input.parse::<Token![.]>()?;
    let shown: syn::Member = input.parse()?;
    let _: Option<Token![,]> = input.parse()?;
    Ok(message.value() == "{}" && shown == *member && input.is_empty())
}

/// The methods that read words: called on an error's words with a literal,
/// they branch on prose.
const PROSE_METHODS: &[&str] = &[
    "contains",
    "starts_with",
    "ends_with",
    "find",
    "strip_prefix",
    "strip_suffix",
    "eq_ignore_ascii_case",
];

/// The last names of a value that holds words written for a reader: an
/// error's, a refusal's, a result's summary. Another program's words
/// (`stderr`, `stdout`) have no type to read instead, and `text` and `line`
/// are any words; neither is counted.
const READER_WORDS: &[&str] = &[
    "error", "err", "message", "reason", "refusal", "failure", "summary", "words",
];

/// The places in `item`, a production item but a module (the caller walks
/// those), that branch on words written for a reader: a call of a
/// [`PROSE_METHODS`] method with a string literal, or `==` or `!=` against
/// one, on a value whose last name is one of [`READER_WORDS`]. A test item in
/// it is not read; a macro's body is not read.
pub(crate) fn prose_matches(item: &Item) -> usize {
    read_body(item).prose
}

/// The places in `item`, a production item but a module (the caller walks
/// those), that make an error text on its way up: a `map_err` whose argument
/// is a closure that is only a `to_string()` call or a `format!`, or a path
/// to a `to_string` (`ToString::to_string`). A test item in it is not read; a
/// macro's body is not read.
pub(crate) fn stringified_errors(item: &Item) -> usize {
    read_body(item).stringified
}

fn read_body(item: &Item) -> Reading {
    let mut reading = Reading::default();
    if !matches!(item, Item::Mod(_)) {
        reading.visit_item(item);
    }
    reading
}

/// What the code of an item counts: [`prose_matches`] and
/// [`stringified_errors`].
#[derive(Default)]
struct Reading {
    prose: usize,
    stringified: usize,
}

impl<'ast> Visit<'ast> for Reading {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if PROSE_METHODS.contains(&call.method.to_string().as_str())
            && call.args.iter().any(is_str_literal)
            && holds_reader_words(&call.receiver)
        {
            self.prose += 1;
        }
        if call.method == "map_err" && call.args.iter().any(makes_text) {
            self.stringified += 1;
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_binary(&mut self, binary: &'ast syn::ExprBinary) {
        let compares = matches!(binary.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_));
        if compares
            && ((is_str_literal(&binary.left) && holds_reader_words(&binary.right))
                || (is_str_literal(&binary.right) && holds_reader_words(&binary.left)))
        {
            self.prose += 1;
        }
        visit::visit_expr_binary(self, binary);
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !is_cfg_test(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if !is_cfg_test(&function.attrs) {
            visit::visit_item_fn(self, function);
        }
    }

    fn visit_item_impl(&mut self, implementation: &'ast syn::ItemImpl) {
        if !is_cfg_test(&implementation.attrs) {
            visit::visit_item_impl(self, implementation);
        }
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        if !is_cfg_test(&method.attrs) {
            visit::visit_impl_item_fn(self, method);
        }
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        if !is_cfg_test(&method.attrs) {
            visit::visit_trait_item_fn(self, method);
        }
    }
}

/// Whether `argument`, given to `map_err`, makes the error text: a path to a
/// `to_string`, or a closure that is only a `to_string()` call or a
/// `format!`.
fn makes_text(argument: &Expr) -> bool {
    match argument {
        Expr::Path(path) => path
            .path
            .segments
            .last()
            .is_some_and(|last| last.ident == "to_string"),
        Expr::Closure(closure) => is_only_text(&closure.body),
        _ => false,
    }
}

/// A `to_string()` call or a `format!`, alone or alone in a block.
fn is_only_text(body: &Expr) -> bool {
    match body {
        Expr::MethodCall(call) => call.method == "to_string" && call.args.is_empty(),
        Expr::Macro(called) => is_format(&called.mac),
        Expr::Paren(inner) => is_only_text(&inner.expr),
        Expr::Group(inner) => is_only_text(&inner.expr),
        Expr::Block(block) => match &block.block.stmts[..] {
            [syn::Stmt::Expr(inner, None)] => is_only_text(inner),
            [syn::Stmt::Macro(called)] => called.semi_token.is_none() && is_format(&called.mac),
            _ => false,
        },
        _ => false,
    }
}

fn is_format(called: &syn::Macro) -> bool {
    called
        .path
        .segments
        .last()
        .is_some_and(|last| last.ident == "format")
}

fn is_str_literal(expression: &Expr) -> bool {
    match expression {
        Expr::Lit(literal) => matches!(literal.lit, syn::Lit::Str(_)),
        Expr::Reference(reference) => is_str_literal(&reference.expr),
        Expr::Paren(inner) => is_str_literal(&inner.expr),
        Expr::Group(inner) => is_str_literal(&inner.expr),
        _ => false,
    }
}

/// The methods that only change how words are held, not whose they are:
/// `error.to_string().contains(..)` reads the error's words.
const WORD_VIEWS: &[&str] = &["to_string", "as_str", "to_lowercase"];

/// Whether `expression`'s last name is one of [`READER_WORDS`]: a binding or
/// path (`error`), a field (`envelope.summary`), through `&`, `*`,
/// parentheses and a [`WORD_VIEWS`] call.
fn holds_reader_words(expression: &Expr) -> bool {
    let name = match expression {
        Expr::Path(path) => path.path.segments.last().map(|last| last.ident.to_string()),
        Expr::Field(field) => match &field.member {
            syn::Member::Named(name) => Some(name.to_string()),
            syn::Member::Unnamed(_) => None,
        },
        Expr::Reference(reference) => return holds_reader_words(&reference.expr),
        Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Deref(_)) => {
            return holds_reader_words(&unary.expr)
        }
        Expr::Paren(inner) => return holds_reader_words(&inner.expr),
        Expr::Group(inner) => return holds_reader_words(&inner.expr),
        Expr::MethodCall(call)
            if call.args.is_empty() && WORD_VIEWS.contains(&call.method.to_string().as_str()) =>
        {
            return holds_reader_words(&call.receiver)
        }
        _ => None,
    };
    name.is_some_and(|name| READER_WORDS.contains(&name.as_str()))
}

/// A signature with a text error counts once, and so does a body that writes
/// one (a `let`'s annotation, a closure's result, a turbofish, on a call or on
/// a variant: `Ok::<_, String>`).
fn function_errors(signature: &Signature, body: Option<&Block>) -> usize {
    usize::from(has_string_error(signature)) + usize::from(body.is_some_and(body_holds))
}

fn field_errors(fields: &Fields) -> usize {
    fields
        .iter()
        .filter(|field| !is_cfg_test(&field.attrs) && holds(&field.ty))
        .count()
}

/// Whether a type written in `block` holds a text error; a test module or a
/// test function declared in it is not read.
fn body_holds(block: &Block) -> bool {
    let mut body = Body { found: false };
    body.visit_block(block);
    body.found
}

struct Body {
    found: bool,
}

impl<'ast> Visit<'ast> for Body {
    fn visit_type(&mut self, written: &'ast Type) {
        if holds(written) {
            self.found = true;
        } else {
            visit::visit_type(self, written);
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if names_text_error(path) {
            self.found = true;
        } else {
            visit::visit_path(self, path);
        }
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !is_cfg_test(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if !is_cfg_test(&function.attrs) {
            visit::visit_item_fn(self, function);
        }
    }
}

/// A text error anywhere in a signature: its result, a parameter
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

/// Whether `written` is or contains a `Result` whose error is text.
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

/// A path in an expression that names its error as text through a
/// turbofish: `Ok::<_, String>`, `Err::<u8, &str>`, `Result::<_, String>::Ok`.
fn names_text_error(path: &syn::Path) -> bool {
    path.segments.iter().any(|segment| {
        ["Ok", "Err", "Result"]
            .iter()
            .any(|name| segment.ident == name)
            && error_is_text(&segment.arguments)
    })
}

/// `Result<_, E>` itself, with `E` text ([`is_text`]).
fn is_string_result(path: &syn::Path) -> bool {
    let Some(result) = path.segments.last() else {
        return false;
    };
    result.ident == "Result" && error_is_text(&result.arguments)
}

/// Two type arguments, the second text ([`is_text`]): a result's `<_, E>`.
fn error_is_text(arguments: &PathArguments) -> bool {
    let PathArguments::AngleBracketed(arguments) = arguments else {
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
    types.len() == 2 && is_text(types[1])
}

/// Text: `String`, `&str` with any lifetime, `Box<str>` or `Cow<str>`.
fn is_text(written: &Type) -> bool {
    match written {
        Type::Reference(reference) => is_named(&reference.elem, "str"),
        Type::Paren(inner) => is_text(&inner.elem),
        Type::Group(inner) => is_text(&inner.elem),
        Type::Path(path) => path.path.segments.last().is_some_and(|last| {
            match &last.arguments {
                PathArguments::None => last.ident == "String",
                PathArguments::AngleBracketed(arguments)
                    if last.ident == "Box" || last.ident == "Cow" =>
                {
                    arguments.args.iter().any(|argument| {
                        matches!(argument, GenericArgument::Type(inner) if is_named(inner, "str"))
                    })
                }
                _ => false,
            }
        }),
        _ => false,
    }
}

/// Whether `written` is the plain path whose last name is `name`.
fn is_named(written: &Type, name: &str) -> bool {
    matches!(written, Type::Path(path) if path.qself.is_none() && path.path.segments.last().is_some_and(
        |last| last.ident == name && last.arguments.is_none()
    ))
}
