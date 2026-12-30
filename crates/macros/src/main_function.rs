//! `#[main]`: runs an `async fn main` on a runtime.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::{ItemFn, parse_quote};

use crate::support::{Errors, at};

/// Expands `#[main]`: the body moves into an async function, whose future `pravel::run` runs. In an `async` block, rustc
/// would not know the return type and would report a wrong value at the whole body.
pub fn expand(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let mut errors = Errors::default();
    if !arguments.is_empty() {
        let message = "`#[pravel::main]` takes no arguments. Set the number of threads with the environment \
                       variable `TOKIO_WORKER_THREADS`";
        errors.push(arguments, message);
    }
    let mut function = match syn::parse2::<ItemFn>(item.clone()) {
        Ok(function) => function,
        Err(_) => {
            errors.push(&item, "`#[pravel::main]` goes on `async fn main()`");
            let errors = errors.to_compile_errors();
            return quote!(#item #errors);
        }
    };
    if function.sig.ident != "main" {
        let message = "`#[pravel::main]` goes on the function `main`, where the program starts";
        errors.push(&function.sig.ident, message);
        // Its callers still find it.
        let errors = errors.to_compile_errors();
        return quote!(#item #errors);
    }
    let is_valid = check_signature(&function, &mut errors);
    let signature = &mut function.sig;
    signature.asyncness = None;
    if is_valid {
        let (output, body) = (&signature.output, &function.block);
        let run = quote_spanned!(at(signature.ident.span())=> {
            async fn __pravel_main() #output #body
            ::pravel::run(__pravel_main())
        });
        function.block = parse_quote!(#run);
    } else {
        // `main` is still there, and nothing else is reported for it.
        signature.inputs.clear();
        signature.generics = syn::Generics::default();
        function.block = parse_quote!({ loop {} });
    }
    let errors = errors.to_compile_errors();
    quote!(#function #errors)
}

/// Reports what is wrong with the signature of `main`. Tells whether it can be run.
fn check_signature(function: &ItemFn, errors: &mut Errors) -> bool {
    let signature = &function.sig;
    let mut own = Errors::default();
    if signature.asyncness.is_none() {
        let message = "`#[pravel::main]` runs an async function: write `async fn main()`";
        own.push(signature.fn_token, message);
    }
    if !signature.generics.params.is_empty() {
        own.push(&signature.generics, "`main` has no generics. Remove them");
    }
    if !signature.inputs.is_empty() {
        let message =
            "`main` takes no parameters. Read the arguments of the program with `std::env::args()`";
        own.push(&signature.inputs, message);
    }
    let is_valid = own.is_empty();
    errors.extend(own);
    is_valid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::testing::{assert_contains, assert_errors, messages};

    /// NM1: the attributes, the visibility and the return type stay, and the body moves.
    #[test]
    fn moves_the_body() {
        let output = expand(
            quote!(),
            quote! {
                /// Starts.
                #[allow(unused)]
                pub async fn main() -> Result<(), AppError> { start().await }
            },
        );
        assert!(messages(output.clone()).is_empty());
        assert_contains(
            &output,
            quote! {
                /// Starts.
                #[allow(unused)]
                pub fn main() -> Result<(), AppError> {
                    async fn __pravel_main() -> Result<(), AppError> { start().await }
                    ::pravel::run(__pravel_main())
                }
            },
        );
    }

    /// NM-X1 to NM-X6: every mistake has one message.
    #[test]
    fn mistakes() {
        assert_errors([
            (
                expand(
                    quote!(flavor = "x"),
                    quote!(
                        async fn main() {}
                    ),
                ),
                "`#[pravel::main]` takes no arguments. Set the number of threads with the environment variable `TOKIO_WORKER_THREADS`",
            ),
            (
                expand(
                    quote!(),
                    quote!(
                        fn main() {}
                    ),
                ),
                "`#[pravel::main]` runs an async function",
            ),
            (
                expand(
                    quote!(),
                    quote!(
                        async fn main(a: u8) {}
                    ),
                ),
                "`main` takes no parameters",
            ),
            (
                expand(
                    quote!(),
                    quote!(
                        async fn main<T>() {}
                    ),
                ),
                "`main` has no generics",
            ),
            (
                expand(
                    quote!(),
                    quote!(
                        async fn start() {}
                    ),
                ),
                "`#[pravel::main]` goes on the function `main`",
            ),
            (
                expand(
                    quote!(),
                    quote!(
                        struct Main;
                    ),
                ),
                "`#[pravel::main]` goes on `async fn main()`",
            ),
        ]);
    }
}
