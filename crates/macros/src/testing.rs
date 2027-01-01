//! Helpers for the unit tests of all macros.

use proc_macro2::{TokenStream, TokenTree};

/// Returns the messages of all `compile_error!` calls in an expansion.
pub fn messages(expansion: TokenStream) -> Vec<String> {
    let mut messages = Vec::new();
    let mut follows_name = false;
    for token in expansion {
        match token {
            TokenTree::Group(group) => {
                if follows_name {
                    let text: syn::LitStr = syn::parse2(group.stream()).unwrap();
                    messages.push(text.value());
                    follows_name = false;
                } else {
                    messages.extend(self::messages(group.stream()));
                }
            }
            TokenTree::Ident(ident) => follows_name = ident == "compile_error",
            _ => {}
        }
    }
    messages
}

/// Asserts that `expansion` contains `part`, whatever the spaces.
#[track_caller]
pub fn assert_contains(expansion: &TokenStream, part: TokenStream) {
    let (expansion, part) = (expansion.to_string(), part.to_string());
    // `>>` is written `> >` when the tokens were parsed in between.
    let expansion = expansion.replace(' ', "");
    let part = part.replace(' ', "");
    assert!(expansion.contains(&part), "{part}\nis not in\n{expansion}");
}

/// Asserts that every input gives exactly one error, which starts with the given text.
#[track_caller]
pub fn assert_errors<const N: usize>(cases: [(TokenStream, &str); N]) {
    for (expansion, expected) in cases {
        let messages = messages(expansion);
        assert!(
            matches!(messages.as_slice(), [only] if only.starts_with(expected)),
            "expected `{expected}`, found {messages:?}"
        );
    }
}
