//! `#[global]`: a module whose exports every module can inject.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Ident, Item, ext::IdentExt, parse_quote};

use super::parse::Lists;
use crate::{
    injectable::item_name,
    support::{Errors, arguments_of, at, is_attribute, parse_item, take_attribute},
};

/// The error for a second attribute.
const TWICE: &str = "`#[global]` is written twice";

/// What a module has to do with global modules.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Globals {
    /// Nothing: the feature `global` is off.
    Off,
    /// It can inject what they export.
    Reads,
    /// It is one. It sees the others only through its `imports`.
    Is,
}

/// Expands `#[global]` above `#[module]`, which reads it: moves it below. Without `#[module]`, it is an error.
pub fn expand(arguments: &TokenStream, item: TokenStream) -> TokenStream {
    let mut errors = Errors::default();
    let mut item = match parse_item(item, &mut errors) {
        Ok(item) => item,
        Err(expansion) => return expansion,
    };
    match &mut item {
        Item::Struct(class) if class.attrs.iter().any(|one| is_attribute(one, "module")) => {
            take_attribute(&mut class.attrs, "global", TWICE, &mut errors);
            let arguments = (!arguments.is_empty()).then(|| quote!((#arguments)));
            class.attrs.push(parse_quote!(#[global #arguments]));
        }
        other => {
            let message = "`#[global]` goes on a struct with `#[module(..)]`";
            errors.push(item_name(other), message);
        }
    }
    let errors = errors.to_compile_errors();
    quote!(#item #errors)
}

/// Removes `#[global]` from a module and tells what the module has to do with global ones. `is_enabled` is the state of
/// the feature. After a mistake, which is reported, the module is an ordinary one.
pub fn take_global(
    item: &mut Item,
    lists: &Lists,
    is_enabled: bool,
    errors: &mut Errors,
) -> Globals {
    let ordinary = if is_enabled {
        Globals::Reads
    } else {
        Globals::Off
    };
    let Item::Struct(class) = item else {
        return ordinary;
    };
    let mut found = class
        .attrs
        .extract_if(.., |one| is_attribute(one, "global"));
    let Some(attribute) = found.next() else {
        return ordinary;
    };
    let mut own = Errors::default();
    for second in found {
        own.push(second, TWICE);
    }
    if !is_enabled {
        let message = "`#[global]` needs the feature `global`: `pravel = { version = \"..\", features = [\"global\"] }`";
        own.push(&attribute, message);
    }
    if let Some(arguments) = arguments_of(&attribute.meta) {
        own.push(arguments, "`#[global]` takes no arguments");
    }
    if !class.generics.params.is_empty() {
        let message = "a global module has no type parameters. Write a module around it: `#[global] #[module(imports \
                       = [DbModule<MainDb>], exports = [..])]`";
        own.push(&class.generics.params, message);
    }
    // After another mistake in the lists, an export may only have been left out.
    if lists.exports.is_empty() && errors.is_empty() {
        let message = "a global module shares its `exports`, and this one has none. Add them, or remove `#[global]`";
        own.push(&attribute, message);
    }
    let is_valid = own.is_empty();
    errors.extend(own);
    if is_valid { Globals::Is } else { ordinary }
}

/// Returns the name of the type that makes the implementations of `Global` those of this module.
pub fn key(module: &Ident) -> Ident {
    format_ident!("__Pravel{}Global", module.unraw(), span = at(module.span()))
}
