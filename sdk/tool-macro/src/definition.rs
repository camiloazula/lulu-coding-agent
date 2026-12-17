//! What `#[tool]` writes: the method as it is, and a builder of its
//! `model::Tool` from the attribute and the method's parameters.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::ImplItemFn;

use crate::attr::ToolAttr;
use crate::signature::ToolSignature;

/// `method` unchanged, then `<method>_tool(&self)`, which builds the tool
/// `attr` describes, decoding the model's arguments as `signature`'s.
pub(crate) fn definition(
    method: &ImplItemFn,
    attr: &ToolAttr,
    signature: &ToolSignature,
) -> TokenStream {
    let sig = &method.sig;
    let method_ident = &sig.ident;
    let ToolAttr {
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
    } = attr;
    let ToolSignature {
        ctx_name,
        arg_name,
        arg_ty,
        metadata_check,
    } = signature;

    // How a person sees a call: a declared verb, or (with none) the canonical
    // identity's.
    let display_call = match verb {
        Some(verb) => {
            let target = target
                .clone()
                .unwrap_or_else(|| quote!(model::ToolTarget::None));
            quote!(.with_display(model::ToolDisplay::new(#verb, #target)))
        }
        None => quote!(),
    };
    let canonical_display = if *canonical {
        quote! {
            let def = match capabilities_core::ToolIdentity::parse(#name) {
                Some(identity) => def.with_display(identity.display()),
                None => def,
            };
        }
    } else {
        quote!()
    };

    let call = if let Some(ctx_name) = ctx_name {
        quote!(this.#method_ident(#ctx_name, #arg_name).await)
    } else {
        quote!(this.#method_ident(#arg_name).await)
    };
    let ctx_binding = ctx_name
        .as_ref()
        .map_or_else(|| quote!(let _ = ctx;), |ident| quote!(let #ident = ctx;));

    // Description now comes from the attribute, so every non-`#[tool]`
    // attribute (incl. `#[tracing::instrument]` and any `///` rustdoc) is kept
    // on the real method verbatim.
    let kept_attrs = &method.attrs;
    let vis = &method.vis;
    let block = &method.block;
    let builder_name = format_ident!("{}_tool", method_ident);

    let read_only_call = if *read_only {
        quote!(.read_only())
    } else {
        quote!()
    };
    let external_call = if *external_content {
        quote!(.external_content())
    } else {
        quote!()
    };
    let deferred_call = if *deferred {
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
}
