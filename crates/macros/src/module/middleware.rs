//! The key `middleware` of `#[module]`: reads the bindings and writes the calls that make them.

use proc_macro2::{Group, TokenStream};
use quote::quote_spanned;
use syn::{
    Ident, Token, Type, braced, bracketed,
    ext::IdentExt,
    parse::{Parse, ParseStream},
    spanned::Spanned,
};

use super::parse::reject_attributes;
use crate::{
    enhancer::Enhancer,
    support::{Errors, Names, at, display},
};

/// One `{ apply: [..], exclude: [..], for_routes: [..] }`.
#[derive(Default)]
pub struct Binding {
    /// The middleware: classes of the module's scope, and instances.
    apply: Vec<Enhancer>,
    /// Expressions only.
    exclude: Vec<Enhancer>,
    /// Classes, which are controllers, and expressions.
    for_routes: Vec<Enhancer>,
}

/// Reads the list. Invalid entries are reported and left out. Fails when the rest of the list cannot be read.
pub fn parse_bindings(input: ParseStream, errors: &mut Errors) -> syn::Result<Vec<Binding>> {
    let mut bindings = Vec::new();
    while !input.is_empty() {
        reject_attributes(input, errors)?;
        if input.peek(syn::token::Brace) {
            let entry: Group = input.fork().parse()?;
            let content;
            braced!(content in input);
            match Binding::parse(&content, &entry, errors) {
                Ok(binding) => bindings.extend(binding),
                Err(error) => {
                    errors.add(error);
                    content.parse::<TokenStream>()?;
                }
            }
        } else {
            let message = "`middleware` lists bindings, such as \
                           `{ apply: [LoggerMiddleware], for_routes: [CatsController, \"dogs\"] }`";
            errors.push(input.call(Enhancer::parse)?, message);
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(bindings)
}

impl Binding {
    /// Reads the keys of `entry`. Returns `None` after reporting an error, and fails when a list cannot be read.
    fn parse(input: ParseStream, entry: &Group, errors: &mut Errors) -> syn::Result<Option<Self>> {
        let mut binding = Self::default();
        let mut seen: Vec<Ident> = Vec::new();
        let mut own = Errors::default();
        while !input.is_empty() {
            reject_attributes(input, &mut own)?;
            let key = input.call(Ident::parse_any)?;
            input.parse::<Token![:]>()?;
            let list = match key.to_string().as_str() {
                "apply" => &mut binding.apply,
                "exclude" => &mut binding.exclude,
                "for_routes" => &mut binding.for_routes,
                _ => {
                    own.push(
                        &key,
                        format!("unknown key `{key}`; expected `apply`, `exclude` or `for_routes`"),
                    );
                    errors.extend(own);
                    // The value has no known form, so the rest of the entry cannot be read.
                    input.parse::<TokenStream>()?;
                    return Ok(None);
                }
            };
            let content;
            bracketed!(content in input);
            let entries = content.parse_terminated(Enhancer::parse, Token![,])?;
            if seen.contains(&key) {
                own.push(
                    &key,
                    format!("`{key}` is given twice. Put all entries in one list"),
                );
            }
            list.extend(entries);
            seen.push(key);
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        for one in &binding.exclude {
            if let Enhancer::Class(ty) = one {
                let message = "`exclude` takes paths and `RouteInfo` values, such as `\"cats/health\"`; NestJS does \
                               not exclude controllers either";
                own.push(ty, message);
            }
        }
        if binding.apply.is_empty() {
            own.push(
                entry,
                "a binding needs `apply`, such as `apply: [LoggerMiddleware]`",
            );
        }
        if binding.for_routes.is_empty() {
            own.push(entry, "a binding needs `for_routes`");
        }
        let is_valid = own.is_empty();
        errors.extend(own);
        Ok(is_valid.then_some(binding))
    }

    /// Writes the calls for `configure`. `fields` holds the middleware classes and the fields with their instances.
    pub fn expand(&self, fields: &[(&Type, Ident)]) -> TokenStream {
        let mut calls = TokenStream::new();
        for (index, middleware) in self.apply.iter().enumerate() {
            let span = at(middleware.span());
            let value = match middleware {
                Enhancer::Instance(instance) => quote_spanned!(span=> #instance),
                Enhancer::Class(ty) => {
                    let field = field_of(fields, ty);
                    quote_spanned!(span=> ::std::clone::Clone::clone(&self.#field))
                }
            };
            calls.extend(if index == 0 {
                quote_spanned!(span=> ::pravel::ModuleBuilder::apply(__pravel_module, #value))
            } else {
                quote_spanned!(span=> .apply(#value))
            });
        }
        for route in &self.exclude {
            calls.extend(quote_spanned!(at(route.span())=> .exclude(#route)));
        }
        let mut routes = Vec::new();
        for target in &self.for_routes {
            let span = at(target.span());
            match target {
                Enhancer::Class(ty) => {
                    calls.extend(quote_spanned!(span=> .for_controller::<#ty>()))
                }
                // The entries may have different types, but an array has one.
                Enhancer::Instance(route) => routes.push(quote_spanned! {span=>
                    ::std::convert::Into::<::pravel::RouteInfo>::into(#route)
                }),
            }
        }
        if let Some(first) = routes.first() {
            calls.extend(quote_spanned!(first.span()=> .for_routes([#(#routes),*])));
        }
        calls
    }
}

/// Returns every middleware class once, with a name for the field that holds its instance.
pub fn classes<'a>(bindings: &'a [Binding], names: &mut Names) -> Vec<(&'a Type, Ident)> {
    let mut classes = Vec::new();
    for middleware in bindings.iter().flat_map(|binding| &binding.apply) {
        if let Enhancer::Class(ty) = middleware
            && field_of(&classes, ty).is_none()
        {
            let name = names.unique(&format!("middleware_{}", classes.len()), ty.span());
            classes.push((ty, name));
        }
    }
    classes
}

/// Returns the field that holds the instance of a class.
fn field_of<'a>(fields: &'a [(&Type, Ident)], ty: &Type) -> Option<&'a Ident> {
    let wanted = display(ty);
    let found = fields.iter().find(|(known, _)| display(known) == wanted);
    found.map(|(_, field)| field)
}
