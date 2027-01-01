//! `#[module]`: reads the lists of a module and writes the scope that wires its providers.

mod expand;
mod generics;
mod global;
mod middleware;
mod parse;
mod provider;
mod scope;
#[cfg(test)]
mod tests;

pub use global::expand as expand_global;

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Item, ItemImpl};

use crate::{
    hooks::take_hooks,
    injectable::{Scope, WITH_MODULE, creator_name},
    receiver::add_receivers,
    support::{Errors, parse_item, take_attribute, with_attributes},
};

/// Expands `#[module]`. `has_global` is the state of the feature `global`.
pub fn expand(arguments: TokenStream, item: TokenStream, has_global: bool) -> TokenStream {
    let mut errors = Errors::default();
    let mut item = match parse_item(item, &mut errors) {
        Ok(item) => item,
        Err(expansion) => return expansion,
    };
    if let Item::Impl(block) = &mut item
        && block.trait_.is_none()
    {
        let hooks = expand_block(&arguments, block, &mut errors);
        let errors = errors.to_compile_errors();
        return quote!(#item #hooks #errors);
    }
    if let Item::Struct(class) = &mut item {
        take_attribute(&mut class.attrs, "injectable", WITH_MODULE, &mut errors);
    }
    let lists = parse::parse_lists(arguments, &mut errors);
    let is_valid = parse::check_struct(&item, &mut errors).is_some() && errors.is_empty();
    // A mistake about `#[global]` leaves an ordinary module.
    let globals = global::take_global(&mut item, &lists, has_global, &mut errors);
    match &mut item {
        Item::Struct(class) if is_valid => {
            let module = expand::expand(class, &lists, globals);
            let errors = errors.to_compile_errors();
            quote!(#module #errors)
        }
        _ => {
            // Without the implementations, every module that imports this one would report errors too.
            let stand_in = expand::stand_in(&item, &lists, globals);
            if let Item::Struct(class) = &mut item {
                expand::add_marker(class);
            }
            let errors = errors.to_compile_errors();
            quote!(#item #stand_in #errors)
        }
    }
}

/// Expands `#[module]` on a further block of a module: adds the `&self` that is left out, and writes the lifecycle
/// hooks. A function that creates the module is reported and removed.
fn expand_block(arguments: &TokenStream, block: &mut ItemImpl, errors: &mut Errors) -> TokenStream {
    if !arguments.is_empty() {
        let message = "the lists of a module go on its struct. On a block, write `#[module]` alone";
        errors.push(arguments, message);
    }
    block.items.retain(|item| {
        let creator = creator_name(item);
        if let Some(name) = &creator {
            let message = "pravel creates a module itself: put the dependencies into the fields of the struct";
            errors.push(name, message);
        }
        creator.is_none()
    });
    add_receivers(block, |_| false);
    let hooks = take_hooks(block, Scope::Singleton, errors);
    with_attributes(&block.attrs, hooks)
}
