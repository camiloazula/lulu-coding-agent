//! `#[tool]` — turn an inherent async method on a capability into a
//! `model::Tool`. Given:
//!
//! ```ignore
//! impl MyCap {
//!     #[tool(name = "my_tool", description = "What it does, shown to the model.", read_only)]
//!     #[tracing::instrument(name = "tool.my", skip_all, fields(x = %args.x))]
//!     async fn my_tool(&self, args: MyArgs) -> Result<MyOut, ToolFault> { ... }
//! }
//! ```
//!
//! it leaves the method untouched and additionally generates a
//! `my_tool_tool(&self) -> model::Tool<CapabilityContext>` builder. `MyArgs`
//! supplies the JSON schema via `#[derive(ToolArgs)]`, whose `#[field(description)]`
//! attributes are the schema descriptions (doc comments are not sent to the model);
//! `MyOut` is a `ToolResult`. The framework decodes the model's JSON arguments into
//! `MyArgs` and re-serializes the result — see `model::Tool::typed`. The error is
//! any `E: Into<model::ToolFault>`, whose `Display` the model reads: the
//! capability's own error type with `impl From<MyError> for ToolFault`, or
//! `ToolFault::failed(error)`; words written for the model are
//! `ToolFault::Words`, which a `String` becomes.
//!
//! `MyArgs` and the result payload carry their model-facing schema as attributes:
//! `#[derive(ToolArgs)]` (arguments) and `#[derive(ToolResult)]` (a payload
//! inside `ToolResponse`), each field with `#[field(description = "...")]` and
//! optional `min`, `max`, `default`, and `values` (an expression written into
//! the schema as the property's `enum`; the macro does not check it against the
//! field's type); a field without a description does not compile. `#[tool]`
//! requires `MyArgs: capabilities_core::ToolArgs` and the method's `Ok` type
//! `ToolResult`.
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
//! registered either way). `guards(reads = "path", writes = "path", address =
//! "url", command = "command", text = "text")` names the arguments a guard
//! reads before a call runs and what each holds (`model::GuardedArg`: a
//! path the call reads or writes, an address, a shell line, text that
//! leaves the machine): the approval gate judges the call by that, not by
//! the tool's name. The attribute adds **no** tracing span of its own:
//! every non-doc attribute (notably `#[tracing::instrument]`) is preserved on the
//! real method, so each tool keeps the exact span it declares.

mod attr;
mod definition;
mod derive;
mod signature;

use proc_macro::TokenStream;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{parse_macro_input, DeriveInput, ImplItemFn, Meta, Token};

use attr::ToolAttr;
use definition::definition;
use signature::ToolSignature;

/// Derive the model-facing argument schema: `capabilities_core::ToolArgs` and
/// `schemars::JsonSchema` for a struct whose every field has
/// `#[field(description = "...")]`, with optional `min`, `max` and `default`
/// (the expressions become `#[schemars(range(..), extend("default" = ..))]`),
/// and `values = LIST`, which becomes `extend("enum" = LIST)` as written (the
/// macro does not check `LIST` against the field's type).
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
    expand_tool(attr.into(), item.into()).into()
}

/// What `#[tool]` expands to, on `proc_macro2` tokens so a test can call it:
/// the method kept as written and its builder, or the compile error that
/// refuses it.
fn expand_tool(
    attr: proc_macro2::TokenStream,
    item: proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    expand(attr, item).unwrap_or_else(syn::Error::into_compile_error)
}

/// [`expand_tool`], or the first error: the method's, the attribute's, then
/// the method's shape.
fn expand(
    attr: proc_macro2::TokenStream,
    item: proc_macro2::TokenStream,
) -> syn::Result<proc_macro2::TokenStream> {
    let method: ImplItemFn = syn::parse2(item)?;
    let args = Punctuated::<Meta, Token![,]>::parse_terminated.parse2(attr)?;
    let attr = ToolAttr::parse(&args, &method.sig)?;
    let signature = ToolSignature::check(&method.sig)?;
    Ok(definition(&method, &attr, &signature))
}

#[cfg(test)]
mod expand_tests;
