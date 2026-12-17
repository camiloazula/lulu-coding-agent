//! The method a `#[tool]` is on: the shapes it may take, and the bounds its
//! arguments and its result must meet.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{FnArg, GenericArgument, Ident, Pat, PathArguments, ReturnType, Signature, Type};

use crate::attr::refuse;

/// A tool method's parameters, after `&self`: its arguments and, before
/// them, the `CapabilityContext` when it takes one.
pub(crate) struct ToolSignature {
    pub(crate) ctx_name: Option<Ident>,
    pub(crate) arg_name: Ident,
    pub(crate) arg_ty: Box<Type>,
    /// The bound check the builder starts with ([`metadata_check`]).
    pub(crate) metadata_check: TokenStream,
}

impl ToolSignature {
    /// The parameters of `sig`, refused unless it is
    /// `fn name(&self, args: ArgTy) -> Result<T, E>` or
    /// `fn name(&self, ctx: CapabilityContext, args: ArgTy) -> Result<T, E>`.
    pub(crate) fn check(sig: &Signature) -> syn::Result<Self> {
        let mut has_receiver = false;
        let mut typed_args: Vec<(Ident, Box<Type>)> = Vec::new();
        for input in &sig.inputs {
            match input {
                FnArg::Receiver(_) => has_receiver = true,
                FnArg::Typed(pat_ty) => match pat_ty.pat.as_ref() {
                    Pat::Ident(id) => typed_args.push((id.ident.clone(), pat_ty.ty.clone())),
                    other => {
                        return refuse(other, "#[tool] arg must be a plain `name: Type` parameter")
                    }
                },
            }
        }
        if !has_receiver {
            return refuse(sig, "#[tool] method must take `&self`");
        }
        let (ctx_name, arg_name, arg_ty) = match typed_args.as_slice() {
            [(arg_name, arg_ty)] => (None, arg_name.clone(), arg_ty.clone()),
            [(ctx_name, _ctx_ty), (arg_name, arg_ty)] => {
                (Some(ctx_name.clone()), arg_name.clone(), arg_ty.clone())
            }
            _ => {
                return refuse(
                    sig,
                    "#[tool] method must take args, or CapabilityContext plus args",
                )
            }
        };
        // The model-facing metadata bounds: the arguments derive `ToolArgs`, and the
        // payload inside the `Ok` type derives `ToolResult`.
        let metadata_check = metadata_check(&sig.output, &arg_ty)?;
        Ok(Self {
            ctx_name,
            arg_name,
            arg_ty,
            metadata_check,
        })
    }
}

/// The compile-time bound check `#[tool]` puts at the top of its builder: the
/// arguments are `ToolArgs` and the `Ok` type of the return is `ToolResult`.
fn metadata_check(output: &ReturnType, arg_ty: &Type) -> syn::Result<TokenStream> {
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
