//! Adds the `&self` that a method leaves out, and finds what methods use of `self`.

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::{ImplItem, ImplItemFn, ItemImpl, Path, parse_quote_spanned};

/// The traits of pravel for classes that handle requests. Their methods all take `&self`.
const ENHANCERS: [&str; 5] = [
    "CanActivate",
    "Interceptor",
    "PipeTransform",
    "ExceptionFilter",
    "Middleware",
];

/// The traits of pravel for lifecycle hooks. Their methods all take `&self`.
const HOOKS: [&str; 5] = [
    "OnModuleInit",
    "OnApplicationBootstrap",
    "OnModuleDestroy",
    "BeforeApplicationShutdown",
    "OnApplicationShutdown",
];

/// Tells whether every method of a trait takes `&self`, which is known for those of pravel, by name.
pub fn takes_self(path: &Path) -> bool {
    is_one_of(path, &ENHANCERS) || is_hook(path)
}

/// Tells whether a trait is a lifecycle hook of pravel.
pub fn is_hook(path: &Path) -> bool {
    is_one_of(path, &HOOKS)
}

/// Tells whether a path names one of these traits of pravel. A longer path must begin with the crate, because an
/// application may have a `Middleware` of its own.
fn is_one_of(path: &Path, traits: &[&str]) -> bool {
    let (Some(first), Some(last)) = (path.segments.first(), path.segments.last()) else {
        return false;
    };
    let is_ours =
        path.segments.len() == 1 || first.ident == "pravel" || first.ident == "pravel_common";
    is_ours && traits.iter().any(|one| last.ident == one)
}

/// Adds `&self` to the functions of a block that have no receiver and need one: those for which `is_method` holds, and
/// those whose body or attributes use `self`. `new` never gets one.
pub fn add_receivers(block: &mut ItemImpl, is_method: impl Fn(&ImplItemFn) -> bool) {
    for item in &mut block.items {
        let ImplItem::Fn(method) = item else {
            continue;
        };
        if is_method(method) || needs_receiver(method) {
            add_receiver(method);
        }
    }
}

/// Adds `&self` to a function that has no receiver and is not `new`.
pub fn add_receiver(method: &mut ImplItemFn) {
    if method.sig.ident != "new" && method.sig.receiver().is_none() {
        let span = receiver_span(method.sig.paren_token.span.open());
        let receiver = parse_quote_spanned!(span=> &self);
        method.sig.inputs.insert(0, receiver);
    }
}

/// Returns the span of an added receiver: the place after the parenthesis `open`, where the user would write it, so
/// that the changes rustc proposes make sense. `self` in the body must find it, so it resolves as the user's tokens.
fn receiver_span(open: Span) -> Span {
    let place = if proc_macro::is_available() {
        open.unwrap().end().into()
    } else {
        open
    };
    Span::call_site().located_at(place)
}

/// Tells whether the attributes or the body of a method use `self`.
fn needs_receiver(method: &ImplItemFn) -> bool {
    let mut attributes = method.attrs.iter();
    attributes.any(|attribute| uses_self(attribute.meta.to_token_stream(), false))
        || uses_self(method.block.to_token_stream(), false)
}

/// Tells whether a method of a block reads a field of its class: `self.name` that is not a call, or `Self { name, .. }`,
/// which also takes a value apart.
pub fn reads_field(block: &ItemImpl) -> bool {
    block.items.iter().any(|item| {
        let ImplItem::Fn(method) = item else {
            return false;
        };
        let mut attributes = method.attrs.iter();
        attributes.any(|one| contains(one.meta.to_token_stream(), false, &is_field))
            || contains(method.block.to_token_stream(), false, &is_field)
    })
}

/// Tells whether `word`, with the tokens `rest` behind it, is a use of a field.
fn is_field(word: &str, rest: &[TokenTree]) -> bool {
    match (word, rest) {
        ("Self", [TokenTree::Group(fields), ..]) => {
            // `Self {}` and `Self { .. }` have none.
            let first = fields.stream().into_iter().next();
            let is_named = matches!(first, Some(TokenTree::Ident(_)));
            match fields.delimiter() {
                Delimiter::Brace => is_named,
                Delimiter::Parenthesis => first.is_some(),
                _ => false,
            }
        }
        ("self", [TokenTree::Punct(dot), name, after @ ..]) if dot.as_char() == '.' => {
            let is_call = match after {
                [TokenTree::Group(group), ..] => group.delimiter() == Delimiter::Parenthesis,
                // `self.get::<T>()`.
                [TokenTree::Punct(one), TokenTree::Punct(two), ..] => {
                    one.as_char() == ':' && two.as_char() == ':'
                }
                _ => false,
            };
            matches!(name, TokenTree::Literal(_))
                || (matches!(name, TokenTree::Ident(_)) && !is_call)
        }
        _ => false,
    }
}

/// Tells whether tokens use the value `self`. A path such as `self::hash` does not.
fn uses_self(tokens: TokenStream, at_start: bool) -> bool {
    contains(tokens, at_start, &|word, rest| {
        word == "self"
            && !matches!(rest.first(), Some(TokenTree::Punct(colon)) if colon.as_char() == ':')
    })
}

/// Tells whether `is_match` holds for a word of a method, given the tokens behind it. The items nested in the body are
/// left out, because they cannot reach its `self`. `at_start` tells whether a statement, and so an item, can start at
/// the first token.
fn contains(
    tokens: TokenStream,
    mut at_start: bool,
    is_match: &impl Fn(&str, &[TokenTree]) -> bool,
) -> bool {
    let mut tokens = tokens.into_iter().peekable();
    let mut after_hash = false;
    while let Some(token) = tokens.next() {
        let is_attribute = std::mem::take(&mut after_hash);
        let word = match token {
            TokenTree::Group(group) => {
                let delimiter = group.delimiter();
                let is_braced = delimiter == Delimiter::Brace;
                // A fragment of `macro_rules!`, such as `$item`, is where its tokens would be.
                let is_fragment = delimiter == Delimiter::None;
                if contains(
                    group.stream(),
                    is_braced || (is_fragment && at_start),
                    is_match,
                ) {
                    return true;
                }
                at_start = is_braced || (at_start && (is_attribute || is_fragment));
                continue;
            }
            TokenTree::Punct(mark) => {
                if mark.as_char() == '-' && tokens.next_if(|next| is_mark(next, '>')).is_some() {
                    // The braces after `|| -> Self` are the body of the closure.
                    tokens.next_if(|next| is_mark(next, '&'));
                    tokens.next_if(|next| matches!(next, TokenTree::Ident(word) if word == "Self"));
                }
                after_hash = mark.as_char() == '#';
                at_start = mark.as_char() == ';' || (at_start && after_hash);
                continue;
            }
            TokenTree::Ident(word) => word.to_string(),
            TokenTree::Literal(_) => {
                at_start = false;
                continue;
            }
        };
        let next = tokens.peek();
        let is_item = match word.as_str() {
            // A type `fn(u8)` is not an item.
            "fn" => matches!(next, Some(TokenTree::Ident(_))),
            // A macro may use these words for something else: `tag!(use href = self.name())`.
            "use" | "impl" | "trait" | "mod" | "macro_rules" => at_start,
            "pub" => {
                tokens.next_if(|next| is_group(next, Delimiter::Parenthesis));
                continue;
            }
            "unsafe" => continue,
            _ if is_match(&word, &tokens.clone().take(4).collect::<Vec<_>>()) => return true,
            _ => false,
        };
        if is_item {
            // `use a::{self, B};` ends at the semicolon, the others at their braces.
            let ends = |token: &TokenTree| {
                matches!(token, TokenTree::Punct(end) if end.as_char() == ';')
                    || (word != "use" && is_group(token, Delimiter::Brace))
            };
            tokens.by_ref().find(ends);
        }
        at_start = is_item;
    }
    false
}

/// Tells whether a token is this punctuation mark.
fn is_mark(token: &TokenTree, mark: char) -> bool {
    matches!(token, TokenTree::Punct(found) if found.as_char() == mark)
}

/// Tells whether a token is a group with these delimiters.
fn is_group(token: &TokenTree, delimiter: Delimiter) -> bool {
    matches!(token, TokenTree::Group(group) if group.delimiter() == delimiter)
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    /// SF3: closures, `async` blocks, nested blocks and macro calls use the `self` of the method.
    #[test]
    fn uses() {
        for body in [
            quote!({ self.a }),
            quote!({ list.map(|x| self.b(x)) }),
            quote!({ async move { self.a }.await }),
            quote!({
                if x {
                    { self }
                }
            }),
            quote!({ format!("{}", self.name) }),
            quote!({
                use a::{self, B};
                self.a
            }),
            quote!({
                fn g() {}
                let f: fn(u8) = g;
                self.f(f)
            }),
            quote!({
                pub(crate) struct A;
                impl A {
                    fn x(&self) {}
                }
                A { b: self }
            }),
        ] {
            assert!(uses_self(body.clone(), false), "{body}");
        }
    }

    /// SF4: paths, imports, visibilities, nested items, `Self` and text do not.
    #[test]
    fn no_uses() {
        for body in [
            quote!({
                self::f();
                crate::g(self::X)
            }),
            quote!({
                use self::b;
                use std::fmt::{self, Write};
            }),
            quote!({
                pub(self) struct A;
                pub(in self::b) struct B;
            }),
            quote!({
                fn g(self) -> u8 {
                    self.a
                }
            }),
            quote!({
                impl<T> A<T> {
                    fn x(&self) {
                        self.y()
                    }
                }
            }),
            quote!({
                trait B {
                    fn x(&self);
                }
                mod c {
                    use self::d;
                }
            }),
            quote!({
                macro_rules! m {
                    ($x:expr) => {
                        self.a
                    };
                }
            }),
            quote!({ Self::f(Self { a }) }),
            quote!({ format!("{self}") }),
        ] {
            assert!(!uses_self(body.clone(), false), "{body}");
        }
    }

    /// EC-R2: a field is read by name, by position, in a macro call or by taking the value apart. Calls are no fields.
    #[test]
    fn fields() {
        for (body, expected) in [
            (quote!({ self.a }), true),
            (quote!({ self.a.b() }), true),
            (quote!({ self.0 }), true),
            (quote!({ (self.f)() }), true),
            (quote!({ self.a[0] }), true),
            (quote!({ self.a: u8 }), true),
            (quote!({ format!("{}", self.a) }), true),
            (
                quote!({
                    let Self { a } = self;
                }),
                true,
            ),
            (
                quote!({
                    let Self(a) = self;
                }),
                true,
            ),
            (quote!({ Self { a: 1 } }), true),
            (quote!({ self.b() }), false),
            (quote!({ self.b::<u8>() }), false),
            (quote!({ self }), false),
            (quote!({ self..self }), false),
            (quote!({ x.a }), false),
            (quote!({ Self {} }), false),
            (quote!({ || -> Self { build() } }), false),
            (quote!({ || -> &Self { build() } }), false),
            (quote!({ || -> Self { Self { a: 1 } } }), true),
            (quote!({ m!(x -> self.a) }), true),
            (
                quote!({
                    let Self { .. } = self;
                }),
                false,
            ),
            (
                quote!({
                    impl A {
                        fn x(&self) {
                            self.a
                        }
                    }
                }),
                false,
            ),
        ] {
            let block = syn::parse_quote!(impl A { fn f() { g!(#body) } });
            assert_eq!(reads_field(&block), expected, "{body}");
        }
    }

    /// SF3: an attribute of the method may use `self` too.
    #[test]
    fn attributes() {
        for (method, expected) in [
            (
                quote!(
                    #[instrument(fields(id = self.id()))]
                    fn a() {}
                ),
                true,
            ),
            (
                quote!(
                    #[instrument(skip(self))]
                    fn a() {}
                ),
                true,
            ),
            (
                quote!(
                    #[use_guards(self::Guard)]
                    fn a() {}
                ),
                false,
            ),
            (
                quote!(
                    /** Uses self. */
                    fn a() {}
                ),
                false,
            ),
        ] {
            let method: ImplItemFn = syn::parse_quote!(#method);
            assert_eq!(
                needs_receiver(&method),
                expected,
                "{}",
                method.to_token_stream()
            );
        }
    }
}
