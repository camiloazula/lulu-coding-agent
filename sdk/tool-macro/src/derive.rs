//! `#[derive(ToolArgs)]` and `#[derive(ToolResult)]`: the model-facing schema of
//! a tool's arguments and of its result payload, written as attributes only.
//!
//! A derive cannot add attributes that another derive reads, so these emit the
//! schema themselves: a private mirror struct carries the original fields'
//! `#[serde]` attributes (so `required`, renames and `skip_serializing_if` match
//! serde) plus a `#[schemars(...)]` attribute built from each field's
//! `#[field(...)]`, and the real type's `JsonSchema` impl delegates to the
//! mirror. Doc comments are never copied, so a field's description can only come
//! from `#[field(description = "...")]`, and a field without one is a compile
//! error. A container's description is likewise given with
//! `#[schemars(description = "...")]`: its doc comment is not copied either.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Attribute, Data, DeriveInput, Expr, Fields, Ident, LitStr};

/// Which marker trait the derive implements, and so which bound it satisfies.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// `capabilities_core::ToolArgs`: the arguments of a `#[tool]` method.
    Args,
    /// `capabilities_core::ToolResult`: a payload inside a tool's result envelope.
    Result,
}

/// Expand one of the two derives for a non-generic struct with named fields.
pub(crate) fn expand(input: &DeriveInput, kind: Kind) -> syn::Result<TokenStream> {
    let name = &input.ident;
    let derive_name = match kind {
        Kind::Args => "ToolArgs",
        Kind::Result => "ToolResult",
    };
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            format!("`{derive_name}` supports only non-generic structs"),
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            name,
            format!("`{derive_name}` derives on a struct with named fields"),
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            name,
            format!("`{derive_name}` derives on a struct with named fields"),
        ));
    };

    let mirror_fields = fields
        .named
        .iter()
        .map(mirror_field)
        .collect::<syn::Result<Vec<_>>>()?;
    let container_attrs = input.attrs.iter().filter(|attr| is_serde_or_schemars(attr));
    let marker = match kind {
        Kind::Args => quote!(capabilities_core::ToolArgs),
        Kind::Result => quote!(capabilities_core::ToolResult),
    };

    Ok(quote! {
        const _: () = {
            #[derive(schemars::JsonSchema)]
            #(#container_attrs)*
            #[expect(dead_code, reason = "the mirror only describes the fields; it is never built")]
            struct __ToolSchema {
                #(#mirror_fields,)*
            }

            impl schemars::JsonSchema for #name {
                fn schema_name() -> ::std::borrow::Cow<'static, str> {
                    ::std::borrow::Cow::Borrowed(stringify!(#name))
                }

                fn schema_id() -> ::std::borrow::Cow<'static, str> {
                    ::std::borrow::Cow::Borrowed(concat!(module_path!(), "::", stringify!(#name)))
                }

                fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                    <__ToolSchema as schemars::JsonSchema>::json_schema(generator)
                }
            }

            impl capabilities_core::sealed::Sealed for #name {}
            impl #marker for #name {}
        };
    })
}

/// One field of the mirror struct: its type and serde/schemars attributes
/// copied verbatim, plus the `#[schemars(...)]` built from its `#[field(...)]`.
fn mirror_field(field: &syn::Field) -> syn::Result<TokenStream> {
    let Some(ident) = field.ident.as_ref() else {
        return Err(syn::Error::new_spanned(field, "expected a named field"));
    };
    let spec = FieldSpec::parse(field, ident)?;
    let passthrough = field.attrs.iter().filter(|attr| is_serde_or_schemars(attr));
    let schemars_attr = spec.schemars_attr();
    let ty = &field.ty;
    Ok(quote! {
        #(#passthrough)*
        #schemars_attr
        #ident: #ty
    })
}

/// A field's `#[field(...)]` arguments.
struct FieldSpec {
    description: LitStr,
    min: Option<Expr>,
    max: Option<Expr>,
    default: Option<Expr>,
    /// Any expression `serde_json::json!` takes, written into the property as
    /// its `enum`. The macro does not look at it or at the field's type: the
    /// author keeps the two in step.
    values: Option<Expr>,
}

impl FieldSpec {
    fn parse(field: &syn::Field, ident: &Ident) -> syn::Result<Self> {
        let mut attrs = field
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("field"));
        let Some(attr) = attrs.next() else {
            return Err(syn::Error::new_spanned(
                ident,
                format!(
                    "field `{ident}` needs a `#[field(description = \"...\")]`: the model-facing \
                     description is an attribute, not a doc comment"
                ),
            ));
        };
        if let Some(extra) = attrs.next() {
            return Err(syn::Error::new_spanned(
                extra,
                "a field takes one `#[field(...)]` attribute",
            ));
        }

        let mut description = None;
        let mut min = None;
        let mut max = None;
        let mut default = None;
        let mut values = None;
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("description") {
                let value: LitStr = meta.value()?.parse()?;
                if value.value().trim().is_empty() {
                    return Err(meta.error("`description` must not be empty"));
                }
                set_once(&mut description, value, &meta)
            } else if meta.path.is_ident("min") {
                set_once(&mut min, meta.value()?.parse::<Expr>()?, &meta)
            } else if meta.path.is_ident("max") {
                set_once(&mut max, meta.value()?.parse::<Expr>()?, &meta)
            } else if meta.path.is_ident("default") {
                set_once(&mut default, meta.value()?.parse::<Expr>()?, &meta)
            } else if meta.path.is_ident("values") {
                set_once(&mut values, meta.value()?.parse::<Expr>()?, &meta)
            } else {
                Err(meta.error(
                    "unknown `#[field]` key: expected `description`, `min`, `max`, `default` \
                     or `values`",
                ))
            }
        })?;

        let Some(description) = description else {
            return Err(syn::Error::new_spanned(
                attr,
                format!("field `{ident}`: `#[field]` needs `description = \"...\"`"),
            ));
        };
        Ok(Self {
            description,
            min,
            max,
            default,
            values,
        })
    }

    /// `#[schemars(description = "...", range(min = .., max = ..), extend("default" = ..))]`,
    /// with `extend("enum" = ..)` for `values`.
    fn schemars_attr(&self) -> TokenStream {
        let mut parts = vec![{
            let description = &self.description;
            quote!(description = #description)
        }];
        match (&self.min, &self.max) {
            (None, None) => {}
            (Some(min), None) => parts.push(quote!(range(min = #min))),
            (None, Some(max)) => parts.push(quote!(range(max = #max))),
            (Some(min), Some(max)) => parts.push(quote!(range(min = #min, max = #max))),
        }
        if let Some(default) = &self.default {
            parts.push(quote!(extend("default" = #default)));
        }
        if let Some(values) = &self.values {
            parts.push(quote!(extend("enum" = #values)));
        }
        quote!(#[schemars(#(#parts),*)])
    }
}

/// Store a `#[field]` key's value, refusing a repeat.
fn set_once<T>(
    slot: &mut Option<T>,
    value: T,
    meta: &syn::meta::ParseNestedMeta,
) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error("this `#[field]` key is given twice"));
    }
    *slot = Some(value);
    Ok(())
}

/// Whether an attribute is a `serde` or `schemars` one (the only attributes
/// the mirror struct inherits: doc comments and `#[field]` never are).
fn is_serde_or_schemars(attr: &Attribute) -> bool {
    attr.path().is_ident("serde") || attr.path().is_ident("schemars")
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::{expand, Kind};

    fn error_of(input: &syn::DeriveInput, kind: Kind) -> String {
        match expand(input, kind) {
            Ok(tokens) => panic!("expected a compile error, got: {tokens}"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn a_field_without_a_description_is_a_compile_error() {
        let input: syn::DeriveInput = parse_quote! {
            struct Args {
                /// A doc comment is not a description.
                path: String,
            }
        };
        let message = error_of(&input, Kind::Args);
        assert!(
            message.contains("field `path` needs a `#[field(description"),
            "{message}"
        );
        // The same rule holds for a result payload.
        assert!(error_of(&input, Kind::Result).contains("field `path` needs"));
    }

    #[test]
    fn an_empty_description_is_a_compile_error() {
        let input: syn::DeriveInput = parse_quote! {
            struct Args {
                #[field(description = "   ")]
                path: String,
            }
        };
        assert!(error_of(&input, Kind::Args).contains("must not be empty"));
    }

    #[test]
    fn unknown_or_repeated_field_keys_are_compile_errors() {
        let unknown: syn::DeriveInput = parse_quote! {
            struct Args {
                #[field(description = "A path.", maximum = 3)]
                path: u32,
            }
        };
        assert!(error_of(&unknown, Kind::Args).contains("unknown `#[field]` key"));

        let repeated: syn::DeriveInput = parse_quote! {
            struct Args {
                #[field(description = "A path.", description = "Again.")]
                path: u32,
            }
        };
        assert!(error_of(&repeated, Kind::Args).contains("given twice"));
    }

    #[test]
    fn values_becomes_the_schemas_enum_as_written() {
        let input: syn::DeriveInput = parse_quote! {
            struct Args {
                #[field(description = "A language.", values = NAMES)]
                language: String,
            }
        };
        let expanded = expand(&input, Kind::Args)
            .expect("a valid struct expands")
            .to_string();
        assert!(
            expanded.contains(
                r#"# [schemars (description = "A language." , extend ("enum" = NAMES))]"#
            ),
            "{expanded}"
        );
    }

    #[test]
    fn item_values_is_not_a_key() {
        let input: syn::DeriveInput = parse_quote! {
            struct Args {
                #[field(description = "Languages.", item_values = NAMES)]
                languages: Vec<String>,
            }
        };
        assert!(error_of(&input, Kind::Args).contains("unknown `#[field]` key"));
    }

    #[test]
    fn only_non_generic_structs_with_named_fields_derive() {
        let generic: syn::DeriveInput = parse_quote! {
            struct Args<T> {
                #[field(description = "A value.")]
                value: T,
            }
        };
        assert!(error_of(&generic, Kind::Args).contains("non-generic"));

        let tuple: syn::DeriveInput = parse_quote! { struct Args(u32); };
        assert!(error_of(&tuple, Kind::Args).contains("named fields"));

        let enumeration: syn::DeriveInput = parse_quote! { enum Args { A } };
        assert!(error_of(&enumeration, Kind::Args).contains("named fields"));
    }

    #[test]
    fn the_schemars_attribute_carries_the_description_and_bounds() {
        let input: syn::DeriveInput = parse_quote! {
            struct Args {
                #[field(description = "Seconds.", min = 1, max = MAX, default = DEFAULT)]
                timeout: Option<u32>,
                #[serde(rename = "cmd")]
                #[field(description = "Command.")]
                command: String,
            }
        };
        let expanded = expand(&input, Kind::Args)
            .expect("a valid struct expands")
            .to_string();
        assert!(
            expanded.contains(
                r#"# [schemars (description = "Seconds." , range (min = 1 , max = MAX) , extend ("default" = DEFAULT))]"#
            ),
            "{expanded}"
        );
        assert!(
            expanded.contains(r#"# [schemars (description = "Command.")]"#),
            "{expanded}"
        );
        // serde's attributes are kept on the mirror so the schema agrees with
        // the wire form; the `#[field]` helper is not.
        assert!(
            expanded.contains(r#"# [serde (rename = "cmd")]"#),
            "{expanded}"
        );
        assert!(!expanded.contains("field ("), "{expanded}");
        assert!(
            expanded.contains("capabilities_core :: ToolArgs for Args"),
            "{expanded}"
        );
    }
}
