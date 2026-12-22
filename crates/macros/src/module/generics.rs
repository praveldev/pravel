//! The type parameters of a module: which ones are accepted, and the hidden field that uses them.

use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::{GenericParam, Generics, spanned::Spanned};

use crate::support::{Errors, at, generated, reject_cfg, tuple};

/// Reports the parameters that a module cannot have. Tells whether there is none.
pub fn check_generics(generics: &Generics, errors: &mut Errors) -> bool {
    let mut is_valid = true;
    for parameter in &generics.params {
        let message = match parameter {
            GenericParam::Type(parameter) => {
                is_valid &= reject_cfg(&parameter.attrs, "a type parameter", "module", errors);
                // With any bound, only rustc knows whether it includes `'static`.
                if !parameter.bounds.is_empty() || generics.where_clause.is_some() {
                    continue;
                }
                &format!(
                    "a module lives for the whole application, so `{0}` must too. Write `{0}: 'static`, or a trait \
                     that requires it",
                    parameter.ident
                )
            }
            GenericParam::Lifetime(_) => {
                "a module cannot have lifetime parameters: it lives for the whole application"
            }
            GenericParam::Const(_) => {
                "const parameters are not supported on a module; use a marker type"
            }
        };
        errors.push(parameter, message);
        is_valid = false;
    }
    is_valid
}

/// Returns the name and type of the hidden field that uses every parameter, or `None` when there are none.
///
/// Rust rejects a parameter that no field uses. `fn() -> T` keeps the module `Send + Sync` whatever `T` is.
pub fn marker(generics: &Generics, span: Span) -> Option<(syn::Ident, TokenStream)> {
    let uses = generics.params.iter().filter_map(|parameter| {
        let span = at(parameter.span());
        match parameter {
            GenericParam::Type(parameter) => {
                let name = &parameter.ident;
                Some(quote_spanned!(span=> fn() -> #name))
            }
            // Already reported. Without its use, rustc would add an error about the hidden field.
            GenericParam::Lifetime(parameter) => {
                let name = &parameter.lifetime;
                Some(quote_spanned!(span=> &#name ()))
            }
            GenericParam::Const(_) => None,
        }
    });
    let mut uses = uses.peekable();
    uses.peek()?;
    let uses = tuple(uses, at(span));
    let ty = quote_spanned!(at(span)=> ::std::marker::PhantomData<#uses>);
    Some((generated("marker", span), ty))
}

/// Writes the value of the field of [`marker`] in a struct literal.
pub fn marker_value(generics: &Generics, span: Span) -> Option<TokenStream> {
    let (name, _) = marker(generics, span)?;
    Some(quote_spanned!(at(span)=> #name: ::std::marker::PhantomData,))
}

/// Returns the parameters with their bounds, and the conditions of the `where` clause, each followed by a comma. They
/// go into an `impl` that has parameters of its own.
pub fn to_extend(generics: &Generics) -> (TokenStream, TokenStream) {
    let parameters = generics.params.iter().cloned().map(|mut parameter| {
        if let GenericParam::Type(parameter) = &mut parameter {
            parameter.eq_token = None;
            parameter.default = None;
        }
        parameter
    });
    let conditions = generics.where_clause.iter();
    let conditions = conditions.flat_map(|clause| &clause.predicates);
    (quote!(#(#parameters,)*), quote!(#(#conditions,)*))
}
