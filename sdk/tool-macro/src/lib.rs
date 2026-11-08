//! `#[tool]` — turn an inherent async method on a capability into a
//! `model::Tool`. Given:
//!
//! ```ignore
//! impl MyCap {
//!     #[tool(name = "my_tool", description = "What it does, shown to the model.", read_only)]
//!     #[tracing::instrument(name = "tool.my", skip_all, fields(x = %args.x))]
//!     async fn my_tool(&self, args: MyArgs) -> Result<MyOut, String> { ... }
//! }
//! ```
//!
//! it leaves the method untouched and additionally generates a
//! `my_tool_tool(&self) -> model::Tool<CapabilityContext>` builder. `MyArgs`
//! supplies the JSON schema via `#[derive(ToolArgs)]`, whose `#[field(description)]`
//! attributes are the schema descriptions (doc comments are not sent to the model);
//! `MyOut` is a `ToolResult`. The framework decodes the model's JSON arguments into
//! `MyArgs` and re-serializes the result — see `model::Tool::typed`.
//!
//! `MyArgs` and the result payload carry their model-facing schema as attributes:
//! `#[derive(ToolArgs)]` (arguments) and `#[derive(ToolResult)]` (a payload
//! inside `ToolResponse`), each field with `#[field(description = "...")]` and
//! optional `min`, `max`, `default`; a field without a description does not
//! compile. `#[tool]` requires `MyArgs: capabilities_core::ToolArgs` and the
//! method's `Ok` type `ToolResult`.
//!
//! `name` and `description` are REQUIRED and must be non-empty string literals
//! — a missing or empty one is a compile error, so a tool can never silently
//! ship without a name or description (and the explicit name decouples the
//! model-facing tool name from the Rust method name).
//!
//! So is how a person sees a call (design spec §9.6): `verb = "Map"`, one
//! word in sentence case (checked here: `repo_map` or `Look up` will not
//! compile), with an optional `target`: a string is a `model::ToolTarget::Text`
//! template (`"web: {query}"`), anything else a `model::ToolTarget`
//! expression (`model::ToolTarget::Path("path")`); no `target`, no target.
//! A tool with a canonical identity says `canonical` instead and takes
//! `capabilities_core::ToolIdentity::display`. A tool that serves one of the
//! canonical contracts (`web_search`) says `contract =
//! capabilities_core::WEB_SEARCH` and nothing else of what the model reads:
//! the contract is its name, description, schema, flags and display, the one
//! source a plugin's alias of the name is published from too
//! (`capabilities_core::ToolContract`). `read_only`, `external_content`
//! and `deferred` are optional flags — `read_only` runs the tool without an
//! approval prompt; `external_content` has the run loop mark its results as
//! web text (evidence, never instructions); `deferred` withholds it from the
//! advertised tool list until the `search_tools` meta-tool loads it (it stays
//! registered either way). `guards(reads = "path", writes = "path", address =
//! "url", command = "command", text = "text")` names the arguments a guard
//! reads before a call runs and what each holds (`model::GuardedArg`: a
//! path the call reads or writes, an address, a shell line, text that
//! leaves the machine): the approval gate judges the call by that, not by
//! the tool's name. The attribute adds **no** tracing span of its own:
//! every non-doc attribute (notably `#[tracing::instrument]`) is preserved on the
//! real method, so each tool keeps the exact span it declares.

mod derive;

use proc_macro::TokenStream;
use quote::{format_ident, quote, ToTokens};
use syn::punctuated::Punctuated;
use syn::MetaNameValue;
use syn::{
    parse_macro_input, DeriveInput, Expr, ExprLit, FnArg, GenericArgument, ImplItemFn, Lit, Meta,
    Pat, PathArguments, ReturnType, Token, Type,
};

/// Derive the model-facing argument schema: `capabilities_core::ToolArgs` and
/// `schemars::JsonSchema` for a struct whose every field has
/// `#[field(description = "...")]`, with optional `min`, `max` and `default`
/// (the expressions become `#[schemars(range(..), extend("default" = ..))]`).
/// Derive `serde::Deserialize` alongside it.
#[proc_macro_derive(ToolArgs, attributes(field, schemars))]
pub fn derive_tool_args(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derive::expand(&input, derive::Kind::Args)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Derive the model-facing result schema: `capabilities_core::ToolResult` and
/// `schemars::JsonSchema` for a payload struct, fields described as for
/// [`ToolArgs`].
#[proc_macro_derive(ToolResult, attributes(field, schemars))]
pub fn derive_tool_result(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derive::expand(&input, derive::Kind::Result)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Attribute macro for capability tool methods. Requires
/// `name = "..."`, `description = "..."` and either `verb = "..."` (with an
/// optional `target`) or `canonical`; accepts optional `read_only` and
/// `deferred` flags, `guards(...)` for the arguments a guard reads, and
/// `display_only(...)` for the result `data` fields only a frontend shows.
#[proc_macro_attribute]
pub fn tool(attr: TokenStream, item: TokenStream) -> TokenStream {
    let method = parse_macro_input!(item as ImplItemFn);
    let args = parse_macro_input!(attr with Punctuated::<Meta, Token![,]>::parse_terminated);

    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut read_only = false;
    let mut external_content = false;
    let mut deferred = false;
    let mut canonical = false;
    let mut verb: Option<String> = None;
    let mut target = None;
    let mut guards: Vec<proc_macro2::TokenStream> = Vec::new();
    let mut display_only: Vec<String> = Vec::new();
    let mut contract: Option<Expr> = None;
    for meta in &args {
        match meta {
            Meta::NameValue(nv) if nv.path.is_ident("contract") => contract = Some(nv.value.clone()),
            Meta::Path(p) if p.is_ident("read_only") => read_only = true,
            Meta::Path(p) if p.is_ident("external_content") => external_content = true,
            Meta::Path(p) if p.is_ident("deferred") => deferred = true,
            Meta::Path(p) if p.is_ident("canonical") => canonical = true,
            Meta::NameValue(nv) if nv.path.is_ident("verb") => match lit_str(&nv.value) {
                Some(s) if is_one_word_verb(&s) => verb = Some(s),
                _ => {
                    return compile_err(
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
            Meta::List(list) if list.path.is_ident("guards") => {
                let Ok(pairs) = list
                    .parse_args_with(Punctuated::<MetaNameValue, Token![,]>::parse_terminated)
                else {
                    return compile_err(
                        list,
                        "#[tool] `guards` takes `kind = \"argument\"` pairs, the kind one of `reads`, `writes`, `address`, `command`, `text`",
                    );
                };
                for pair in pairs {
                    let Some(arg) = lit_str(&pair.value) else {
                        return compile_err(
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
                        return compile_err(
                            &pair.path,
                            "#[tool] a guarded argument's kind is `reads`, `writes`, `address`, `command` or `text`",
                        );
                    };
                    let kind = format_ident!("{kind}");
                    guards.push(quote!(model::GuardedArg::#kind(#arg)));
                }
            }
            Meta::List(list) if list.path.is_ident("display_only") => {
                let Ok(keys) =
                    list.parse_args_with(Punctuated::<syn::Ident, Token![,]>::parse_terminated)
                else {
                    return compile_err(
                        list,
                        "#[tool] `display_only` takes the names of result `data` fields, like `display_only(before, after)`",
                    );
                };
                display_only.extend(keys.iter().map(ToString::to_string));
            }
            Meta::NameValue(nv) if nv.path.is_ident("name") => match lit_str(&nv.value) {
                Some(s) => name = Some(s),
                None => return compile_err(&nv.value, "#[tool] `name` must be a string literal"),
            },
            Meta::NameValue(nv) if nv.path.is_ident("description") => match lit_str(&nv.value) {
                Some(s) => description = Some(s),
                None => {
                    return compile_err(&nv.value, "#[tool] `description` must be a string literal")
                }
            },
            other => {
                return compile_err(
                    other,
                    "unknown #[tool] argument (expected `name = \"...\"`, `description = \"...\"`, `verb = \"...\"`, `target = ...`, `canonical`, `contract = ...`, `read_only`, `external_content`, `deferred`, `guards(...)`, `display_only(...)`)",
                )
            }
        }
    }

    let sig = &method.sig;
    let method_ident = sig.ident.clone();

    // A contract says everything the model reads and every flag: nothing of
    // it may be said a second time beside it.
    if contract.is_some()
        && (name.is_some()
            || description.is_some()
            || verb.is_some()
            || target.is_some()
            || canonical
            || read_only
            || external_content
            || deferred)
    {
        return compile_err(
            sig,
            "#[tool] `contract` gives the name, description, flags and display: give none of them beside it",
        );
    }
    let (name, description) = if contract.is_some() {
        (String::new(), String::new())
    } else {
        // name + description are mandatory and must be non-empty.
        let Some(name) = name.filter(|s| !s.trim().is_empty()) else {
            return compile_err(sig, "#[tool] requires a non-empty `name = \"...\"`");
        };
        let Some(description) = description.filter(|s| !s.trim().is_empty()) else {
            return compile_err(sig, "#[tool] requires a non-empty `description = \"...\"`");
        };
        (name, description)
    };
    // How a person sees a call: a declared verb, or the canonical identity's.
    let display_call = match (verb, canonical || contract.is_some()) {
        (Some(verb), false) => {
            let target = target.unwrap_or_else(|| quote!(model::ToolTarget::None));
            quote!(.with_display(model::ToolDisplay::new(#verb, #target)))
        }
        (None, true) if target.is_none() => quote!(),
        (None, false) => {
            return compile_err(
                sig,
                "#[tool] requires `verb = \"...\"` (one word, like \"Read\") or `canonical`",
            )
        }
        _ => {
            return compile_err(
                sig,
                "#[tool] takes `canonical` or `verb`/`target`, not both",
            )
        }
    };
    let canonical_display = if canonical {
        quote! {
            let def = match capabilities_core::ToolIdentity::parse(#name) {
                Some(identity) => def.with_display(identity.display()),
                None => def,
            };
        }
    } else {
        quote!()
    };

    // The method must be either `fn name(&self, args: ArgTy) -> ...` or
    // `fn name(&self, ctx: CapabilityContext, args: ArgTy) -> ...`.
    let mut has_receiver = false;
    let mut typed_args: Vec<(syn::Ident, Box<Type>)> = Vec::new();
    for input in &sig.inputs {
        match input {
            FnArg::Receiver(_) => has_receiver = true,
            FnArg::Typed(pat_ty) => match pat_ty.pat.as_ref() {
                Pat::Ident(id) => typed_args.push((id.ident.clone(), pat_ty.ty.clone())),
                other => {
                    return compile_err(other, "#[tool] arg must be a plain `name: Type` parameter")
                }
            },
        }
    }
    if !has_receiver {
        return compile_err(sig, "#[tool] method must take `&self`");
    }
    let (ctx_name, arg_name, arg_ty) = match typed_args.as_slice() {
        [(arg_name, arg_ty)] => (None, arg_name, arg_ty),
        [(ctx_name, _ctx_ty), (arg_name, arg_ty)] => (Some(ctx_name), arg_name, arg_ty),
        _ => {
            return compile_err(
                sig,
                "#[tool] method must take args, or CapabilityContext plus args",
            )
        }
    };
    let call = if let Some(ctx_name) = ctx_name {
        quote!(this.#method_ident(#ctx_name, #arg_name).await)
    } else {
        quote!(this.#method_ident(#arg_name).await)
    };
    let ctx_binding =
        ctx_name.map_or_else(|| quote!(let _ = ctx;), |ident| quote!(let #ident = ctx;));

    // The model-facing metadata bounds: the arguments derive `ToolArgs`, and the
    // payload inside the `Ok` type derives `ToolResult`.
    let metadata_check = match metadata_check(&sig.output, arg_ty) {
        Ok(check) => check,
        Err(error) => return error.to_compile_error().into(),
    };

    // Description now comes from the attribute, so every non-`#[tool]`
    // attribute (incl. `#[tracing::instrument]` and any `///` rustdoc) is kept
    // on the real method verbatim.
    let kept_attrs = &method.attrs;
    let vis = &method.vis;
    let block = &method.block;
    let builder_name = format_ident!("{}_tool", method_ident);

    let read_only_call = if read_only {
        quote!(.read_only())
    } else {
        quote!()
    };
    let external_call = if external_content {
        quote!(.external_content())
    } else {
        quote!()
    };
    let deferred_call = if deferred {
        quote!(.deferred())
    } else {
        quote!()
    };
    let guards_call = if guards.is_empty() {
        quote!()
    } else {
        quote!(.guarding([#(#guards),*]))
    };
    let display_only_call = if display_only.is_empty() {
        quote!()
    } else {
        quote!(.display_only([#(#display_only),*]))
    };

    // A canonical tool's contract (`capabilities_core::ToolContract<Args>`)
    // is the definition and the flags; the type annotation makes a method
    // whose argument type is not the contract's fail to compile.
    if let Some(contract) = contract {
        return quote! {
            #(#kept_attrs)*
            #vis #sig #block

            #vis fn #builder_name(&self) -> model::Tool<capabilities_core::CapabilityContext> {
                #metadata_check
                let this = (*self).clone();
                let contract: &capabilities_core::ToolContract<#arg_ty> = &#contract;
                let def = contract.tool_def() #guards_call #display_only_call;
                contract.conform(model::Tool::typed(
                    def,
                    move |ctx: capabilities_core::CapabilityContext, #arg_name: #arg_ty| {
                        #ctx_binding
                        let this = this.clone();
                        async move { #call }
                    },
                ))
            }
        }
        .into();
    }

    quote! {
        #(#kept_attrs)*
        #vis #sig #block

        #vis fn #builder_name(&self) -> model::Tool<capabilities_core::CapabilityContext> {
            #metadata_check
            let this = (*self).clone();
            let def = model::ToolDef::new(
                #name,
                #description,
                model::slim_schema(
                    serde_json::to_value(schemars::schema_for!(#arg_ty))
                        .unwrap_or_else(|_| serde_json::json!({ "type": "object" })),
                ),
            )#deferred_call #guards_call #display_only_call #display_call;
            #canonical_display
            model::Tool::typed(
                def,
                move |ctx: capabilities_core::CapabilityContext, #arg_name: #arg_ty| {
                    #ctx_binding
                    let this = this.clone();
                    async move { #call }
                },
            )#read_only_call #external_call
        }
    }
    .into()
}

/// Whether `verb` is one word in sentence case (`Read`, `Map`). Mirrors
/// `model::tool_display::is_one_word_verb`, which a proc-macro crate cannot
/// depend on; `capabilities_core::check_tool_display` checks the same at
/// test time.
fn is_one_word_verb(verb: &str) -> bool {
    let mut chars = verb.chars();
    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_lowercase())
}

/// The compile-time bound check `#[tool]` puts at the top of its builder: the
/// arguments are `ToolArgs` and the `Ok` type of the return is `ToolResult`.
fn metadata_check(output: &ReturnType, arg_ty: &Type) -> syn::Result<proc_macro2::TokenStream> {
    let Some(result_ty) = ok_type(output) else {
        return Err(syn::Error::new_spanned(
            output,
            "#[tool] returns `Result<T, E>`, whose `T` must derive `ToolResult`",
        ));
    };
    Ok(quote! {
        {
            fn __assert_tool_metadata<
                A: capabilities_core::ToolArgs,
                R: capabilities_core::ToolResult,
            >() {}
            __assert_tool_metadata::<#arg_ty, #result_ty>();
        }
    })
}

/// The `T` of a `-> Result<T, E>` return type (`None` for any other shape).
fn ok_type(output: &ReturnType) -> Option<&Type> {
    let ReturnType::Type(_, ty) = output else {
        return None;
    };
    let Type::Path(path) = ty.as_ref() else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != "Result" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

/// Extract a `String` from a string-literal expression, else `None`.
fn lit_str(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Some(s.value()),
        _ => None,
    }
}

fn compile_err(tokens: impl ToTokens, msg: &str) -> TokenStream {
    syn::Error::new_spanned(tokens, msg)
        .to_compile_error()
        .into()
}

#[cfg(test)]
mod tests {
    use quote::ToTokens;
    use syn::{parse_quote, ReturnType, Type};

    use super::{metadata_check, ok_type};

    fn tokens(tokens: impl ToTokens) -> String {
        tokens.to_token_stream().to_string()
    }

    #[test]
    fn a_migrated_tool_checks_its_arguments_and_its_payload() {
        let output: ReturnType = parse_quote! { -> Result<ToolResponse<BashData>, String> };
        let arg: Type = parse_quote! { BashArgs };
        let check = tokens(metadata_check(&output, &arg).expect("a Result checks"));
        assert!(check.contains("__assert_tool_metadata"), "{check}");
        assert!(
            check.contains("__assert_tool_metadata :: < BashArgs , ToolResponse < BashData > >"),
            "{check}"
        );
    }

    #[test]
    fn a_migrated_tool_must_return_a_result() {
        let output: ReturnType = parse_quote! { -> String };
        let arg: Type = parse_quote! { Args };
        let error = metadata_check(&output, &arg).expect_err("a String return is refused");
        assert!(
            error.to_string().contains("returns `Result<T, E>`"),
            "{error}"
        );
    }

    #[test]
    fn ok_type_is_the_first_argument_of_a_result() {
        let plain: ReturnType = parse_quote! { -> Result<ToolResponse<ReadData>, String> };
        assert_eq!(
            tokens(ok_type(&plain).expect("a Result has an Ok type")),
            "ToolResponse < ReadData >"
        );
        // A `Result` alias with one argument, such as `io::Result<T>`.
        let alias: ReturnType = parse_quote! { -> io::Result<Payload> };
        assert_eq!(
            tokens(ok_type(&alias).expect("an alias has one")),
            "Payload"
        );
        // Not a `Result` at all.
        let option: ReturnType = parse_quote! { -> Option<Payload> };
        assert!(ok_type(&option).is_none());
        let unit: ReturnType = parse_quote! {};
        assert!(ok_type(&unit).is_none());
    }
}
