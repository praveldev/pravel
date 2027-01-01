//! Tells which `impl` blocks make the macros of pravel write an empty class, as `#[injectable]`, `#[controller]`,
//! `#[gateway]` and `#[commands]` do (rules EC-R1 to EC-R3 of the design notes). It follows `pravel-macros` by its
//! description, not by its code: where the two could differ, this errs towards saying that no class is written, because
//! a block missed is better than a false alarm.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{Attribute, Ident, ImplItem, ItemImpl, Meta, Path, Type};

use crate::sources::mentions;

/// The macros that write an empty class for a block that has no constructor.
const MACROS: [&str; 4] = ["injectable", "controller", "gateway", "commands"];

/// The crates that these macros come from, when the attribute has a path.
const CRATES: [&str; 6] = [
    "pravel",
    "pravel_macros",
    "pravel_websockets",
    "pravel_websockets_macros",
    "pravel_app",
    "pravel_app_macros",
];

/// The traits of the lifecycle hooks. A hook belongs to a class that has another block.
const HOOKS: [&str; 5] = [
    "OnModuleInit",
    "OnApplicationBootstrap",
    "OnModuleDestroy",
    "BeforeApplicationShutdown",
    "OnApplicationShutdown",
];

/// Returns the class of a block when it is a name alone, without a path or type arguments.
pub fn class(block: &ItemImpl) -> Option<&Ident> {
    let Type::Path(path) = &*block.self_ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    path.path.get_ident().filter(|name| *name != "Self")
}

/// Returns the macro that an attribute names, when it is one of those that write a class.
pub fn macro_of(attribute: &Attribute) -> Option<&'static str> {
    let path = attribute.path();
    let last = path.segments.last()?;
    let name = MACROS.iter().find(|name| last.ident == **name)?;
    let is_known = match path.segments.first() {
        Some(first) if path.segments.len() > 1 => CRATES.iter().any(|krate| first.ident == krate),
        _ => true,
    };
    is_known.then_some(*name)
}

/// Tells whether a block has a function called `name`, written with a body or as `fn name(..);`.
pub fn has_function(block: &ItemImpl, name: &str) -> bool {
    block.items.iter().any(|item| match item {
        ImplItem::Fn(function) => function.sig.ident == name,
        ImplItem::Verbatim(tokens) => mentions(tokens.clone(), &[name]),
        _ => false,
    })
}

/// Tells whether a path is the trait of a lifecycle hook.
fn is_hook(path: &Path) -> bool {
    path.segments
        .last()
        .is_some_and(|last| HOOKS.iter().any(|hook| last.ident == hook))
}

/// Tells whether `#[injectable(..)]` asks for `scope = REQUEST`, which has no empty class.
pub fn is_request_scoped(attribute: &Attribute) -> bool {
    match &attribute.meta {
        Meta::List(list) => mentions(list.tokens.clone(), &["scope", "REQUEST"]),
        _ => false,
    }
}

/// Tells whether the macro of a block writes an empty class: it has one of the macros, no `new` and no `constructor`,
/// its class is a plain name, it is no lifecycle hook, and no method reads a field. `trees` are the tokens of the block.
pub fn declares_class(block: &ItemImpl, trees: &[TokenTree]) -> bool {
    if class(block).is_none() {
        return false;
    }
    let macros: Vec<&Attribute> = block
        .attrs
        .iter()
        .filter(|attribute| macro_of(attribute).is_some())
        .collect();
    let [attribute] = macros.as_slice() else {
        return false;
    };
    let is_injectable = macro_of(attribute) == Some("injectable");
    if block.trait_.is_some() && !is_injectable {
        return false;
    }
    if is_injectable && is_request_scoped(attribute) {
        return false;
    }
    if has_function(block, "new") || has_function(block, "constructor") {
        return false;
    }
    if let Some((_, path, _)) = &block.trait_
        && is_hook(path)
    {
        return false;
    }
    // The body is the last token tree. Without it, nothing is known.
    let Some(TokenTree::Group(body)) = trees.last() else {
        return false;
    };
    body.delimiter() == Delimiter::Brace && !reads_field(body.stream())
}

/// Tells whether tokens read a field of the class: `self.name` that is not a call, `self.0`, or `Self { name, .. }` and
/// `Self(value)`, which take a value apart or make one. It looks everywhere, also in nested items and macro calls, so
/// it says yes more often than the macro does.
fn reads_field(stream: TokenStream) -> bool {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    tokens.iter().enumerate().any(|(at, token)| {
        let rest = tokens.get(at + 1..).unwrap_or_default();
        match token {
            TokenTree::Ident(word) if word == "self" => is_self_field(rest),
            TokenTree::Ident(word) if word == "Self" => is_self_value(rest),
            TokenTree::Group(group) => reads_field(group.stream()),
            _ => false,
        }
    })
}

/// Tells whether `rest` follows `self` as `.name` without a call, or as `.0`.
fn is_self_field(rest: &[TokenTree]) -> bool {
    let [TokenTree::Punct(dot), name, after @ ..] = rest else {
        return false;
    };
    if dot.as_char() != '.' {
        return false;
    }
    let is_call = match after {
        [TokenTree::Group(group), ..] => group.delimiter() == Delimiter::Parenthesis,
        // `self.get::<T>()`.
        [TokenTree::Punct(one), TokenTree::Punct(two), ..] => {
            one.as_char() == ':' && two.as_char() == ':'
        }
        _ => false,
    };
    matches!(name, TokenTree::Literal(_)) || (matches!(name, TokenTree::Ident(_)) && !is_call)
}

/// Tells whether `rest` follows `Self` as `{ name .. }` or `(value ..)`: `Self {}` and `Self()` have no fields.
fn is_self_value(rest: &[TokenTree]) -> bool {
    let Some(TokenTree::Group(fields)) = rest.first() else {
        return false;
    };
    let first = fields.stream().into_iter().next();
    match fields.delimiter() {
        Delimiter::Brace => matches!(first, Some(TokenTree::Ident(_))),
        Delimiter::Parenthesis => first.is_some(),
        _ => false,
    }
}
