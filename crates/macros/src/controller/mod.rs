//! `#[controller]`: reads the attributes of an `impl` block and writes `impl Controller`.

mod attributes;
mod expand;
mod infer;
#[cfg(test)]
mod infer_tests;
#[cfg(test)]
mod message_tests;
mod params;
mod parse;
#[cfg(test)]
mod tests;
mod version;
#[cfg(test)]
mod version_tests;

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::{Expr, Generics, Item, ItemImpl, Type};

use crate::{
    hooks::take_hooks,
    injectable::{
        Creation, Scope, fallback, implement, item_name, read_constructor, reject_methods,
        take_constructor, with_controller,
    },
    receiver::add_receivers,
    support::{Errors, parse_item, take_attribute, with_attributes},
};
use attributes::Decorations;
pub use attributes::take_inert;
pub use infer::is_single_value;
use parse::Route;
use version::Version;

/// Everything `#[controller]` read from an `impl` block.
struct ControllerInput {
    generics: Generics,
    self_ty: Type,
    path: Option<Expr>,
    version: Option<Version>,
    decorations: Decorations,
    routes: Vec<Route>,
    /// How the class is created, or `None` when the block does not say it.
    creation: Option<Creation>,
}

/// Expands `#[controller]`. `has_microservices` is the state of the feature `microservices`.
pub fn expand(arguments: TokenStream, item: TokenStream, has_microservices: bool) -> TokenStream {
    let mut errors = Errors::default();
    let (path, version) = version::parse_arguments(arguments, &mut errors);
    let mut item = match parse_item(item, &mut errors) {
        Ok(item) => item,
        Err(expansion) => return expansion,
    };
    let implementation = match &mut item {
        Item::Impl(block) if block.trait_.is_none() => {
            remove_injectable(block, &mut errors);
            let advice = "is not for a class that handles requests. Move the method to an `#[injectable]` class, and \
                          list that in `providers`";
            reject_methods(block, advice, &mut errors);
            let Ok(declared) = take_constructor(block, Scope::Singleton, &mut errors) else {
                return errors.to_compile_errors();
            };
            let decorations = Decorations::take(&mut block.attrs, &mut errors);
            add_receivers(block, parse::is_route);
            let (class, declared) = declared.unzip();
            let mut class = class.flatten().to_token_stream();
            let creation = if declared.is_some() {
                declared
            } else if parse::is_constructor_a_route(block) {
                Some(Creation::Invalid)
            } else {
                let creation = read_constructor(block, Scope::Singleton, &mut errors);
                if creation.is_none() {
                    // `Injectable` comes from an attribute that this macro cannot see, or the class is empty.
                    class = fallback(block, &mut errors);
                }
                creation
            };
            let hooks = take_hooks(block, Scope::Singleton, &mut errors);
            let routes = parse::take_routes(block, path.as_ref(), has_microservices, &mut errors);
            let input = ControllerInput {
                generics: block.generics.clone(),
                self_ty: (*block.self_ty).clone(),
                path,
                version,
                decorations,
                routes,
                creation,
            };
            let classes = input.classes(&mut errors);
            let creation = input.creation.as_ref();
            let injectable = creation.map(|creation| {
                implement(&input.generics, &input.self_ty, creation, Scope::Singleton)
            });
            let controller = if classes.has_too_many {
                expand::stand_in(&input.generics, &input.self_ty)
            } else {
                input.expand(&classes)
            };
            with_attributes(&block.attrs, quote!(#class #injectable #controller #hooks))
        }
        other => {
            let place = match &*other {
                Item::Impl(block) => {
                    let path = block.trait_.as_ref().map(|(_, path, _)| path);
                    path.to_token_stream()
                }
                other => item_name(other),
            };
            errors.push(
                place,
                "`#[controller]` goes on the `impl X` block that contains the routes",
            );
            TokenStream::new()
        }
    };
    let errors = errors.to_compile_errors();
    quote!(#item #implementation #errors)
}

/// Removes and reports `#[injectable]`, which belongs on the struct or is not needed.
fn remove_injectable(block: &mut ItemImpl, errors: &mut Errors) {
    let message = with_controller(block);
    take_attribute(&mut block.attrs, "injectable", message, errors);
}
