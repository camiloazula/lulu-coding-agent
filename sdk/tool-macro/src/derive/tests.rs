//! The derives' compile errors, `values` as the enum, and the schema attribute.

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
        expanded
            .contains(r#"# [schemars (description = "A language." , extend ("enum" = NAMES))]"#),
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
