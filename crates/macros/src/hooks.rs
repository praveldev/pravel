//! The lifecycle hooks in the block of a class: each becomes the implementation of its trait.

use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote_spanned};
use syn::{
    FnArg, Ident, ImplItem, ImplItemFn, ItemImpl, ReturnType, Type, Visibility, parse_quote_spanned,
};

use crate::{
    controller::take_inert,
    injectable::Scope,
    receiver::{add_receiver, takes_self},
    support::{Errors, at, carried_attributes, display},
};

/// The lifecycle hooks: the name of the method, that of the trait, and whether it takes the signal.
pub const HOOKS: [(&str, &str, bool); 5] = [
    ("on_module_init", "OnModuleInit", false),
    ("on_application_bootstrap", "OnApplicationBootstrap", false),
    ("on_module_destroy", "OnModuleDestroy", false),
    (
        "before_application_shutdown",
        "BeforeApplicationShutdown",
        true,
    ),
    ("on_application_shutdown", "OnApplicationShutdown", true),
];

/// Returns the error for an attribute that calls a method, when the method is a lifecycle hook.
pub fn reject_call(method: &Ident, attribute: &str) -> Option<String> {
    let is_hook = HOOKS.iter().any(|(name, ..)| method == name);
    is_hook.then(|| {
        format!(
            "`{method}` is a lifecycle hook, which pravel calls itself. Remove `#[{attribute}]`, or rename the method"
        )
    })
}

/// Tells whether a block has a lifecycle hook: a method of its own, or that of a trait of pravel.
pub fn has_hook(block: &ItemImpl) -> bool {
    let of_pravel = block
        .trait_
        .as_ref()
        .is_none_or(|(_, path, _)| takes_self(path));
    let is_hook = |item: &ImplItem| matches!(item, ImplItem::Fn(method) if HOOKS.iter().any(|(name, ..)| method.sig.ident == name));
    of_pravel && block.items.iter().any(is_hook)
}

/// Removes the lifecycle hooks from a block and returns an implementation of the trait of each. A wrong hook is
/// removed and reported. In the implementation of a trait, the method of that trait stays, and one that is not of pravel
/// keeps all of its methods.
pub fn take_hooks(block: &mut ItemImpl, scope: Scope, errors: &mut Errors) -> TokenStream {
    let implemented = block.trait_.as_ref().map(|(_, path, _)| path);
    if implemented.is_some_and(|path| !takes_self(path)) {
        return TokenStream::new();
    }
    let implemented = implemented.and_then(|path| path.segments.last());
    let implemented = implemented.map(|last| last.ident.to_string());
    let mut hooks = TokenStream::new();
    let (parameters, _, conditions) = block.generics.split_for_impl();
    let class = &block.self_ty;
    block.items.retain_mut(|item| {
        let ImplItem::Fn(method) = item else {
            return true;
        };
        let name = &method.sig.ident;
        let hook = HOOKS.iter().find(|(known, ..)| name == known);
        let Some((_, hook, has_signal)) =
            hook.filter(|(_, hook, _)| implemented.as_deref() != Some(hook))
        else {
            return true;
        };
        let mut own = Errors::default();
        if scope == Scope::Request {
            let message = format!(
                "a request-scoped class has no lifecycle hooks. Put `{name}` in a class without `scope = REQUEST`"
            );
            own.push(name, message);
        } else {
            check_hook(method, *has_signal, &mut own);
        }
        if own.is_empty() {
            add_receiver(method);
            let span = at(method.sig.ident.span());
            if *has_signal && method.sig.inputs.len() == 1 {
                let signal = quote_spanned!(span=> ::std::option::Option<::pravel::ShutdownSignal>);
                let signal = parse_quote_spanned!(span=> _: #signal);
                method.sig.inputs.push(signal);
            }
            let carried = carried_attributes(&method.attrs);
            let hook = format_ident!("{hook}", span = span);
            hooks.extend(quote_spanned! {span=>
                #(#carried)*
                impl #parameters ::pravel::#hook for #class #conditions { #method }
            });
        }
        errors.extend(own);
        false
    });
    hooks
}

/// Reports what a lifecycle hook cannot have, and removes the attributes that belong to a request.
fn check_hook(method: &mut ImplItemFn, has_signal: bool, errors: &mut Errors) {
    let name = method.sig.ident.clone();
    let form = format!("write `async fn {name}() -> Result<()>`");
    let output = match &method.sig.output {
        ReturnType::Default => Some(name.to_token_stream()),
        ReturnType::Type(_, ty) if display(ty) == "()" => Some(ty.to_token_stream()),
        ReturnType::Type(..) => None,
    };
    let returns_future =
        matches!(&method.sig.output, ReturnType::Type(_, ty) if matches!(**ty, Type::ImplTrait(_)));
    if let Some(output) = output {
        let effect = if has_signal || name == "on_module_destroy" {
            "is logged"
        } else {
            "stops the start"
        };
        let message = format!("a lifecycle hook returns a result, and an error {effect}: {form}");
        errors.push(output, message);
    } else if method.sig.asyncness.is_none() && !returns_future {
        let message = format!("a lifecycle hook is `async`: {form}");
        errors.push(method.sig.fn_token, message);
    }
    if !matches!(method.vis, Visibility::Inherited) {
        errors.push(&method.vis, "pravel calls a lifecycle hook: remove `pub`");
    }
    let generics = &method.sig.generics;
    let message = "a lifecycle hook has no generics";
    if !generics.params.is_empty() {
        errors.push(generics, message);
    } else if let Some(conditions) = &generics.where_clause {
        errors.push(conditions, message);
    }

    let mut attributes = take_inert(&mut method.attrs, errors);
    let mut count = 0;
    for input in &mut method.sig.inputs {
        let accepted = match input {
            FnArg::Receiver(receiver) => {
                if !matches!(&*receiver.ty, Type::Reference(one) if one.mutability.is_none()) {
                    let message =
                        "a lifecycle hook runs on a shared class: write `&self`, or leave it out";
                    errors.push(&*receiver, message);
                }
                &mut receiver.attrs
            }
            FnArg::Typed(parameter) if has_signal && count == 0 => {
                count += 1;
                &mut parameter.attrs
            }
            FnArg::Typed(parameter) => {
                let message = if has_signal {
                    format!("`{name}` takes at most the signal: `signal: Option<ShutdownSignal>`")
                } else {
                    format!("`{name}` takes no parameters. List what it needs in `constructor`")
                };
                errors.push(parameter, message);
                continue;
            }
        };
        attributes.extend(take_inert(accepted, errors));
    }
    for one in attributes {
        let call = one.kind.is_route().then(|| reject_call(&name, &one.name));
        let message = call.flatten().unwrap_or_else(|| {
            let name = &one.name;
            format!("a lifecycle hook runs without a request. Remove `#[{name}]`")
        });
        errors.push(&one.attribute, message);
    }
}
