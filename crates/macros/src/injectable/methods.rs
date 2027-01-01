//! `#[cron(..)]`, `#[on_event(..)]`, `#[on(..)]` and the like: methods that a crate on top of the core calls.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote, quote_spanned};
use syn::{
    Attribute, Expr, FnArg, Ident, ImplItem, ImplItemFn, ItemImpl, Meta, Path, Token, Type,
    ext::IdentExt,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
};

use super::Scope;
use crate::hooks::reject_call;
use crate::receiver::add_receiver;
use crate::support::{
    Errors, at, carried_attributes, display, generated, is_attribute, reject_cfg, type_name,
};

/// The attributes that are the call of a function of the same name.
const NAMES: [&str; 9] = [
    "cron",
    "interval",
    "timeout",
    "on_event",
    "process",
    "saga",
    "command_handler",
    "query_handler",
    "events_handler",
];

/// One argument of such an attribute.
enum Argument {
    /// An argument of the function.
    Plain(Expr),
    /// `name = value`, a call of the method `name` on what the function returns.
    Option(Ident, Expr),
}

impl Parse for Argument {
    /// Reads `name = value` or an expression.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        if input.peek(Ident) && input.peek2(Token![=]) && !input.peek2(Token![==]) {
            let name = input.parse()?;
            input.parse::<Token![=]>()?;
            return Ok(Self::Option(name, input.parse()?));
        }
        input.parse().map(Self::Plain)
    }
}

/// Tells whether an attribute is `#[on]` or one of [`NAMES`], as one word or behind the path of a crate of pravel.
fn is_claimed(attribute: &Attribute) -> bool {
    let segments = &attribute.path().segments;
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return false;
    };
    let is_ours = segments.len() == 1 || first.ident.to_string().starts_with("pravel_");
    is_attribute(attribute, "on") || (is_ours && NAMES.iter().any(|name| last.ident == name))
}

/// Removes these attributes from the methods of a block, adds the `&self` that such a method leaves out, and writes
/// `impl Discoverable`, or nothing without any. In a place where they cannot work, they are reported.
pub fn take_methods(block: &mut ItemImpl, scope: Scope, errors: &mut Errors) -> TokenStream {
    if block.trait_.is_some() {
        let advice =
            "belongs on a method of an `impl X` block, not in the implementation of a trait";
        reject_methods(block, advice, errors);
    } else if scope == Scope::Request {
        let advice = "runs without a request. Move the method to an injectable class without `scope = REQUEST`";
        reject_methods(block, advice, errors);
    }
    let class = &block.self_ty;
    let owner = type_name(class).map_or_else(|| display(class), |name| name.unraw().to_string());
    let mut binds = Vec::new();
    for item in &mut block.items {
        if let ImplItem::Fn(method) = item {
            let claimed: Vec<_> = method.attrs.extract_if(.., |one| is_claimed(one)).collect();
            if !claimed.is_empty() {
                add_receiver(method);
                binds.extend(bind(method, &claimed, &owner, errors));
            }
        }
    }
    if binds.is_empty() {
        return TokenStream::new();
    }
    let (parameters, _, conditions) = block.generics.split_for_impl();
    quote_spanned! {at(Span::call_site())=>
        #[automatically_derived]
        impl #parameters ::pravel::Discoverable for #class #conditions {
            /// Adds the methods that another crate calls.
            fn discover(
                self: &::std::sync::Arc<Self>,
                __pravel_found: &mut ::pravel::Discovered,
            ) {
                #(#binds)*
            }
        }
    }
}

/// Removes these attributes from every method of a block, and reports each with its name and `advice`.
pub fn reject_methods(block: &mut ItemImpl, advice: &str, errors: &mut Errors) {
    for item in &mut block.items {
        if let ImplItem::Fn(method) = item {
            for attribute in method.attrs.extract_if(.., |one| is_claimed(one)) {
                let name = display(attribute.path());
                errors.push(&attribute, format!("`#[{name}]` {advice}"));
            }
        }
    }
}

/// Writes one call of `bind` for each attribute of a method. Returns nothing after reporting a mistake.
fn bind(
    method: &ImplItemFn,
    claimed: &[Attribute],
    owner: &str,
    errors: &mut Errors,
) -> Vec<TokenStream> {
    let mut own = Errors::default();
    for one in claimed {
        if let Some(message) = reject_call(&method.sig.ident, &display(one.path())) {
            own.push(one, message);
        }
    }
    let types = read_parameters(method, &mut own);
    let triggers = claimed.iter().filter_map(|one| read_trigger(one, &mut own));
    let triggers: Vec<_> = triggers.collect();
    let is_valid = own.is_empty();
    errors.extend(own);
    if !is_valid {
        return Vec::new();
    }
    let name = &method.sig.ident;
    let span = at(name.span());
    let label = format!("{owner}::{}", name.unraw());
    let carried = carried_attributes(&method.attrs);
    let arguments: Vec<_> = (0..types.len())
        .map(|index| generated(format_args!("arg_{index}"), name.span()))
        .collect();
    let wait = method.sig.asyncness.map(|_| quote_spanned!(span=> .await));
    let binds = triggers.iter().map(|trigger| {
        quote_spanned! {span=>
            #(#carried)*
            {
                let __pravel_this = ::std::sync::Arc::clone(self);
                #trigger.bind(__pravel_found, #label, move |#(#arguments: #types),*| {
                    let __pravel_this = ::std::sync::Arc::clone(&__pravel_this);
                    async move { Self::#name(&__pravel_this #(, #arguments)*) #wait }
                });
            }
        }
    });
    binds.collect()
}

/// Returns the types of the parameters behind `&self`, and reports what a caller without a request cannot give.
fn read_parameters<'a>(method: &'a ImplItemFn, errors: &mut Errors) -> Vec<&'a Type> {
    let mut types = Vec::new();
    if method.sig.ident == "new" {
        let message = "`new` creates the class. Put the attribute on another method";
        errors.push(&method.sig.ident, message);
        return types;
    }
    for input in &method.sig.inputs {
        match input {
            FnArg::Receiver(receiver) => {
                let is_shared =
                    matches!(&*receiver.ty, Type::Reference(one) if one.mutability.is_none());
                if !is_shared {
                    errors.push(
                        receiver,
                        "this method is called on a shared class: write `&self`",
                    );
                }
            }
            FnArg::Typed(parameter) => {
                reject_cfg(&parameter.attrs, "a parameter", "method", errors);
                if let Type::Reference(borrowed) = &*parameter.ty
                    && borrowed
                        .lifetime
                        .as_ref()
                        .is_none_or(|one| one.ident != "static")
                {
                    let owned = display(&borrowed.elem);
                    let message = format!("this method is called with values: write `{owned}`");
                    errors.push(borrowed, message);
                }
                types.push(&*parameter.ty);
            }
        }
    }
    types
}

/// Writes the expression that an attribute stands for: `cron("e").time_zone("z")` for `#[cron("e", time_zone = "z")]`,
/// and `e` for `#[on(e)]`. Returns `None` after reporting arguments that cannot be read.
fn read_trigger(attribute: &Attribute, errors: &mut Errors) -> Option<TokenStream> {
    let path = attribute.path();
    if is_attribute(attribute, "on") {
        let trigger = attribute.parse_args::<Expr>();
        let example =
            "`#[on]` takes one expression that has a method `bind`: `#[on(cron(\"0 0 3 * * *\"))]`";
        return match trigger {
            Ok(call @ (Expr::Call(_) | Expr::MethodCall(_))) => Some(call.into_token_stream()),
            Ok(other) => Some(quote!((#other))),
            Err(_) => {
                errors.push(attribute, example);
                None
            }
        };
    }
    let parser = Punctuated::<Argument, Token![,]>::parse_terminated;
    let arguments = match &attribute.meta {
        Meta::Path(_) => Ok(Punctuated::new()),
        Meta::List(list) => list.parse_args_with(parser),
        Meta::NameValue(_) => {
            let message = format!(
                "write the arguments in parentheses: `#[{}(..)]`",
                display(path)
            );
            errors.push(attribute, message);
            return None;
        }
    };
    let arguments = arguments.map_err(|error| errors.add(error)).ok()?;
    Some(call(path, arguments))
}

/// Writes the call of the function at `path` with the plain arguments, and one more call for each option.
fn call(path: &Path, arguments: impl IntoIterator<Item = Argument>) -> TokenStream {
    let (mut plain, mut options) = (Vec::new(), TokenStream::new());
    for argument in arguments {
        match argument {
            Argument::Plain(value) => plain.push(value),
            Argument::Option(name, value) => options.extend(quote!(.#name(#value))),
        }
    }
    quote!(#path(#(#plain),*) #options)
}
