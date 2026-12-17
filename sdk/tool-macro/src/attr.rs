//! The `#[tool(...)]` attribute: the values it gives, read and checked.

use proc_macro2::TokenStream;
use quote::{format_ident, quote, ToTokens};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprLit, Lit, Meta, MetaList, MetaNameValue, Signature, Token};

/// What a `#[tool(...)]` says of its method: the tool's name and
/// description, how a person sees a call, its flags, the arguments a guard
/// reads and the result fields only a frontend shows.
pub(crate) struct ToolAttr {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) read_only: bool,
    pub(crate) external_content: bool,
    pub(crate) deferred: bool,
    /// The call is shown by its canonical identity: no `verb` and no `target`.
    pub(crate) canonical: bool,
    /// One word in sentence case; `None` only with `canonical`.
    pub(crate) verb: Option<String>,
    /// A `model::ToolTarget` expression.
    pub(crate) target: Option<TokenStream>,
    /// Each a `model::GuardedArg` expression.
    pub(crate) guards: Vec<TokenStream>,
    pub(crate) display_only: Vec<String>,
}

impl ToolAttr {
    /// The values of `args`, refused with the error the first one that
    /// breaks a rule gets; the ones `sig`'s method must have are checked
    /// after them all, in the method's name.
    pub(crate) fn parse(args: &Punctuated<Meta, Token![,]>, sig: &Signature) -> syn::Result<Self> {
        let mut name: Option<String> = None;
        let mut description: Option<String> = None;
        let mut read_only = false;
        let mut external_content = false;
        let mut deferred = false;
        let mut canonical = false;
        let mut verb: Option<String> = None;
        let mut target = None;
        let mut guards: Vec<TokenStream> = Vec::new();
        let mut display_only: Vec<String> = Vec::new();
        for meta in args {
            match meta {
                Meta::Path(path) if path.is_ident("read_only") => read_only = true,
                Meta::Path(path) if path.is_ident("external_content") => external_content = true,
                Meta::Path(path) if path.is_ident("deferred") => deferred = true,
                Meta::Path(path) if path.is_ident("canonical") => canonical = true,
                Meta::NameValue(nv) if nv.path.is_ident("verb") => match lit_str(&nv.value) {
                    Some(text) if is_one_word_verb(&text) => verb = Some(text),
                    _ => {
                        return refuse(
                            &nv.value,
                            "#[tool] `verb` must be one word in sentence case, like \"Read\" or \"Map\"",
                        )
                    }
                },
                Meta::NameValue(nv) if nv.path.is_ident("target") => {
                    let value = &nv.value;
                    // A string is a template; anything else a `ToolTarget`.
                    target = Some(lit_str(value).map_or_else(
                        || quote!(#value),
                        |template| quote!(model::ToolTarget::Text(#template)),
                    ));
                }
                Meta::List(list) if list.path.is_ident("guards") => guards.extend(guarded(list)?),
                Meta::List(list) if list.path.is_ident("display_only") => {
                    let Ok(keys) =
                        list.parse_args_with(Punctuated::<syn::Ident, Token![,]>::parse_terminated)
                    else {
                        return refuse(
                            list,
                            "#[tool] `display_only` takes the names of result `data` fields, like `display_only(before, after)`",
                        );
                    };
                    display_only.extend(keys.iter().map(ToString::to_string));
                }
                Meta::NameValue(nv) if nv.path.is_ident("name") => match lit_str(&nv.value) {
                    Some(text) => name = Some(text),
                    None => return refuse(&nv.value, "#[tool] `name` must be a string literal"),
                },
                Meta::NameValue(nv) if nv.path.is_ident("description") => {
                    match lit_str(&nv.value) {
                        Some(text) => description = Some(text),
                        None => {
                            return refuse(
                                &nv.value,
                                "#[tool] `description` must be a string literal",
                            )
                        }
                    }
                }
                other => {
                    return refuse(
                        other,
                        "unknown #[tool] argument (expected `name = \"...\"`, `description = \"...\"`, `verb = \"...\"`, `target = ...`, `canonical`, `read_only`, `external_content`, `deferred`, `guards(...)`, `display_only(...)`)",
                    )
                }
            }
        }

        // name + description are mandatory and must be non-empty.
        let Some(name) = name.filter(|text| !text.trim().is_empty()) else {
            return refuse(sig, "#[tool] requires a non-empty `name = \"...\"`");
        };
        let Some(description) = description.filter(|text| !text.trim().is_empty()) else {
            return refuse(sig, "#[tool] requires a non-empty `description = \"...\"`");
        };
        // How a person sees a call: a declared verb, or the canonical identity's.
        match (&verb, canonical) {
            (Some(_), false) => {}
            (None, true) if target.is_none() => {}
            (None, false) => {
                return refuse(
                    sig,
                    "#[tool] requires `verb = \"...\"` (one word, like \"Read\") or `canonical`",
                )
            }
            _ => {
                return refuse(
                    sig,
                    "#[tool] takes `canonical` or `verb`/`target`, not both",
                )
            }
        }
        Ok(Self {
            name,
            description,
            read_only,
            external_content,
            deferred,
            canonical,
            verb,
            target,
            guards,
            display_only,
        })
    }
}

/// The arguments `guards(kind = "argument", ...)` names, each a
/// `model::GuardedArg` expression.
fn guarded(list: &MetaList) -> syn::Result<Vec<TokenStream>> {
    let Ok(pairs) = list.parse_args_with(Punctuated::<MetaNameValue, Token![,]>::parse_terminated)
    else {
        return refuse(
            list,
            "#[tool] `guards` takes `kind = \"argument\"` pairs, the kind one of `reads`, `writes`, `address`, `command`, `text`",
        );
    };
    let mut guards = Vec::new();
    for pair in pairs {
        let Some(arg) = lit_str(&pair.value) else {
            return refuse(
                &pair.value,
                "#[tool] a guarded argument is its name, a string literal",
            );
        };
        let kind = [
            ("reads", "path_read"),
            ("writes", "path_written"),
            ("address", "address"),
            ("command", "command"),
            ("text", "text"),
        ]
        .into_iter()
        .find(|(key, _)| pair.path.is_ident(key));
        let Some((_, kind)) = kind else {
            return refuse(
                &pair.path,
                "#[tool] a guarded argument's kind is `reads`, `writes`, `address`, `command` or `text`",
            );
        };
        let kind = format_ident!("{kind}");
        guards.push(quote!(model::GuardedArg::#kind(#arg)));
    }
    Ok(guards)
}

/// The error that refuses the attribute or the method, at `tokens`.
pub(crate) fn refuse<T>(tokens: impl ToTokens, message: &str) -> syn::Result<T> {
    Err(syn::Error::new_spanned(tokens, message))
}

/// Whether `verb` is one word in sentence case (`Read`, `Map`). Mirrors
/// `model::tool_display::is_one_word_verb`, which a proc-macro crate cannot
/// depend on; `capabilities_core::check_tool_display` checks the same at
/// test time.
fn is_one_word_verb(verb: &str) -> bool {
    let mut chars = verb.chars();
    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && chars.all(|ch| ch.is_ascii_lowercase())
}

/// Extract a `String` from a string-literal expression, else `None`.
fn lit_str(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(literal),
            ..
        }) => Some(literal.value()),
        _ => None,
    }
}
