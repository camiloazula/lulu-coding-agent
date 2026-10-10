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
//! supplies the JSON schema (via its `schemars::JsonSchema` derive — the field
//! doc-comments become the schema descriptions); `MyOut` is any
//! `serde::Serialize`. The framework decodes the model's JSON arguments into
//! `MyArgs` and re-serializes the result — see `model::Tool::typed`.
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
//! `capabilities_core::ToolIdentity::display`. `read_only`, `external_content`
//! and `deferred` are optional flags — `read_only` runs the tool without an
//! approval prompt; `external_content` has the run loop mark its results as
//! web text (evidence, never instructions); `deferred` withholds it from the
//! advertised tool list until the `search_tools` meta-tool loads it (it stays
//! registered either way). The attribute adds **no** tracing span of its own:
//! every non-doc attribute (notably `#[tracing::instrument]`) is preserved on the
//! real method, so each tool keeps the exact span it declares.

use proc_macro::TokenStream;
use quote::{format_ident, quote, ToTokens};
use syn::punctuated::Punctuated;
use syn::{parse_macro_input, Expr, ExprLit, FnArg, ImplItemFn, Lit, Meta, Pat, Token};

/// Attribute macro for capability tool methods. Requires
/// `name = "..."`, `description = "..."` and either `verb = "..."` (with an
/// optional `target`) or `canonical`; accepts optional `read_only` and
/// `deferred` flags.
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
    for meta in &args {
        match meta {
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
                    "unknown #[tool] argument (expected `name = \"...\"`, `description = \"...\"`, `verb = \"...\"`, `target = ...`, `canonical`, `read_only`, `external_content`, or `deferred`)",
                )
            }
        }
    }

    let sig = &method.sig;
    let method_ident = sig.ident.clone();

    // name + description are mandatory and must be non-empty.
    let Some(name) = name.filter(|s| !s.trim().is_empty()) else {
        return compile_err(sig, "#[tool] requires a non-empty `name = \"...\"`");
    };
    let Some(description) = description.filter(|s| !s.trim().is_empty()) else {
        return compile_err(sig, "#[tool] requires a non-empty `description = \"...\"`");
    };
    // How a person sees a call: a declared verb, or the canonical identity's.
    let display_call = match (verb, canonical) {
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
    let mut typed_args: Vec<(syn::Ident, Box<syn::Type>)> = Vec::new();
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

    quote! {
        #(#kept_attrs)*
        #vis #sig #block

        #vis fn #builder_name(&self) -> model::Tool<capabilities_core::CapabilityContext> {
            let this = (*self).clone();
            let def = model::ToolDef::new(
                #name,
                #description,
                model::slim_schema(
                    serde_json::to_value(schemars::schema_for!(#arg_ty))
                        .unwrap_or_else(|_| serde_json::json!({ "type": "object" })),
                ),
            )#deferred_call #display_call;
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
