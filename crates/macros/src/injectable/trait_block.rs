//! `#[injectable]` on a trait implementation, such as `impl Interceptor for LoggingInterceptor`.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote, quote_spanned};
use syn::{GenericParam, ImplItem, ItemImpl, spanned::Spanned};

use super::{Scope, fallback, implement, take_constructor};
use crate::receiver::{add_receivers, takes_self};
use crate::support::{Errors, at, display};

/// Adds the receivers. With a `constructor`, also declares the class and implements `Injectable`. Without one, the class
/// is declared elsewhere or empty, and the expansion checks that it is injectable. Fails when the class of a `constructor`
/// cannot be declared.
pub fn expand(block: &mut ItemImpl, scope: Scope, errors: &mut Errors) -> Result<TokenStream, ()> {
    let Some((_, path, _)) = block.trait_.clone() else {
        return Ok(TokenStream::new());
    };
    let is_known = takes_self(&path);
    let declared = take_constructor(block, scope, errors)?;
    let mut is_checked = declared.is_none() && scope == Scope::Singleton;
    if is_known {
        // Another trait may have a function `new` of its own.
        block.items.retain(|item| match item {
            ImplItem::Fn(function) if function.sig.ident == "new" => {
                if declared.is_none() {
                    let message = format!(
                        "`{}` has no `new`. Put it in a block of its own, `#[injectable] impl {} {{ .. }}`",
                        display(&path),
                        display(&block.self_ty)
                    );
                    errors.push(&function.sig.ident, message);
                    is_checked = false;
                }
                false
            }
            _ => true,
        });
    }
    add_receivers(block, |_| is_known);
    Ok(match declared {
        // The struct that the user has written may have the attribute, which would conflict with a stand-in.
        Some((None, _)) => TokenStream::new(),
        Some((class, creation)) => {
            let implementation = implement(&block.generics, &block.self_ty, &creation, scope);
            quote!(#class #implementation)
        }
        None if is_checked => {
            let class = fallback(block, errors);
            let check = check(block);
            quote!(#class #check)
        }
        None => TokenStream::new(),
    })
}

/// Writes a check that the class of a block is injectable. The attribute alone does not make it so, and without the
/// check, only the module would tell.
///
/// It is in an `impl`, because the `where` clause of the block may name `Self`. The trait repeats the parameters of the
/// block, because those that only the user's trait has would not be allowed there otherwise.
pub fn check(block: &ItemImpl) -> TokenStream {
    let class = &block.self_ty;
    let (parameters, arguments, conditions) = block.generics.split_for_impl();
    let names = block
        .generics
        .params
        .iter()
        .map(|parameter| match parameter {
            GenericParam::Lifetime(one) => one.lifetime.to_token_stream(),
            GenericParam::Type(one) => {
                let name = &one.ident;
                quote!(#name: ?::std::marker::Sized)
            }
            GenericParam::Const(one) => {
                let (name, ty) = (&one.ident, &one.ty);
                quote!(const #name: #ty)
            }
        });
    quote_spanned! {at(class.span())=>
        const _: () = {
            fn __pravel_injectable<T: ::pravel::Injectable>() {}
            trait __PravelCheck<#(#names),*> {
                fn __pravel_check();
            }
            impl #parameters __PravelCheck #arguments for #class #conditions {
                fn __pravel_check() {
                    __pravel_injectable::<Self>();
                }
            }
        };
    }
}
