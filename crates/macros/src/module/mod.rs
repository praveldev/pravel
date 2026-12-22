//! `#[module]`: reads the lists of a module and writes the scope that wires its providers.

mod expand;
mod generics;
mod middleware;
mod parse;
mod provider;
mod scope;
#[cfg(test)]
mod tests;

use proc_macro2::TokenStream;
use quote::quote;
use syn::Item;

use crate::{
    injectable::WITH_MODULE,
    support::{Errors, take_attribute},
};

/// Expands `#[module]`.
pub fn expand(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let mut errors = Errors::default();
    let mut item = match syn::parse2::<Item>(item.clone()) {
        Ok(item) => item,
        Err(error) => {
            errors.add(error);
            let errors = errors.to_compile_errors();
            return quote!(#item #errors);
        }
    };
    if let Item::Struct(class) = &mut item {
        take_attribute(&mut class.attrs, "injectable", WITH_MODULE, &mut errors);
    }
    let lists = parse::parse_lists(arguments, &mut errors);
    let class = parse::check_struct(&item, &mut errors);
    match class {
        Some(class) if errors.is_empty() => expand::expand(class, &lists),
        _ => {
            // Without the implementations, every module that imports this one would report errors too.
            let stand_in = expand::stand_in(&item, &lists);
            if let Item::Struct(class) = &mut item {
                expand::add_marker(class);
            }
            let errors = errors.to_compile_errors();
            quote!(#item #stand_in #errors)
        }
    }
}
