//! Unit tests of `#[interface]` on token streams.

use proc_macro2::TokenStream;
use quote::quote;

use super::interface::expand;
use crate::testing::{assert_contains, assert_errors, messages};

/// Expands `#[interface(..)]` on a struct with one field that has these attributes.
fn field(arguments: TokenStream, attributes: TokenStream) -> TokenStream {
    let output = expand(arguments, quote!(struct Page { #attributes limit: i64 }));
    assert!(messages(output.clone()).is_empty(), "{output}");
    output
}

/// IF1: each word becomes what a user writes by hand.
#[test]
fn words() {
    let (serde, path) = (
        quote!(::pravel::__private::serde),
        quote!(crate = "::pravel::__private::serde"),
    );
    let both = quote!(#[derive(#serde::Serialize, #serde::Deserialize)]);
    for (words, derives, keys) in [
        (quote!(), both.clone(), quote!()),
        (quote!(request, response), both.clone(), quote!()),
        (
            quote!(request),
            quote!(#[derive(#serde::Deserialize)]),
            quote!(),
        ),
        (
            quote!(response),
            quote!(#[derive(#serde::Serialize)]),
            quote!(),
        ),
        (
            quote!(camel_case),
            both.clone(),
            quote!(, rename_all = "camelCase"),
        ),
        (
            quote!(snake_case),
            both.clone(),
            quote!(, rename_all = "snake_case"),
        ),
        (
            quote!(lowercase),
            both.clone(),
            quote!(, rename_all = "lowercase"),
        ),
        (
            quote!(forbid_non_whitelisted),
            both,
            quote!(, deny_unknown_fields),
        ),
    ] {
        let output = field(words, quote!());
        let expected = quote!(#derives #[serde(#path #keys)] struct Page { limit: i64 });
        assert_eq!(output.to_string(), expected.to_string());
    }
}

/// Section 4: each attribute of a field becomes one of serde. Others stay.
#[test]
fn attributes() {
    for (written, by_hand) in [
        (quote!(#[exclude]), quote!(#[serde(skip_serializing)])),
        (
            quote!(#[expose(name = "max")]),
            quote!(#[serde(rename = "max")]),
        ),
        (quote!(#[default]), quote!(#[serde(default)])),
        (quote!(#[flatten]), quote!(#[serde(flatten)])),
        (
            quote!(#[serde(alias = "max")]),
            quote!(#[serde(alias = "max")]),
        ),
        (
            quote!(#[doc = " A."] #[default(20)] #[allow(dead_code)]),
            quote!(#[doc = " A."] #[serde(default = "Page::__pravel_default_limit")] #[allow(dead_code)]),
        ),
    ] {
        let output = field(quote!(), written);
        assert_contains(&output, quote!(struct Page { #by_hand limit: i64 }));
    }
}

/// IF6: the value stands in a function of the type, with the parameters of the type and the `#[cfg]` of the field.
#[test]
fn default_values() {
    let output = expand(
        quote!(),
        quote!(
            enum Message<T: Clone> {
                #[cfg(unix)]
                Sent {
                    #[default("x")]
                    text: String,
                },
                Read(#[default(T::new())] T),
            }
        ),
    );
    assert_contains(
        &output,
        quote!(#[serde(default = "Message::<T>::__pravel_default_text")]),
    );
    assert_contains(
        &output,
        quote!(
            impl<T: Clone> Message<T> {
                #[cfg(unix)]
                #[doc = "Returns the value of `text` when the JSON lacks it."]
                fn __pravel_default_text() -> String {
                    ::std::convert::Into::into("x")
                }
                #[doc = "Returns the value of `0` when the JSON lacks it."]
                fn __pravel_default_0() -> T {
                    T::new()
                }
            }
        ),
    );
}

/// IF3: a trait that is derived below is not derived again, and an own path of serde stays the only one.
#[test]
fn traits_of_the_user() {
    let output = expand(
        quote!(response),
        quote!(
            #[derive(Debug, serde::Deserialize)]
            #[serde(crate = "own")]
            struct A {
                #[default]
                a: u8,
            }
        ),
    );
    // Apart, because rustfmt would join it with the other one.
    let derive = quote!(#[derive(::pravel::__private::serde::Serialize)]);
    let expected = quote!(
        #derive
        #[derive(Debug, serde::Deserialize)]
        #[serde(crate = "own")]
        struct A {
            #[serde(default)]
            a: u8,
        }
    );
    assert_eq!(output.to_string(), expected.to_string());
}

/// IF3: when both traits are derived below, what is for serde stands below them, or the compiler warns that no derive
/// before it knows the attribute.
#[test]
fn both_traits_of_the_user() {
    let output = expand(
        quote!(camel_case),
        quote!(
            #[derive(Serialize, Deserialize)]
            struct A {
                a: u8,
            }
        ),
    );
    let expected = quote!(
        #[derive(Serialize, Deserialize)]
        #[serde(crate = "::pravel::__private::serde", rename_all = "camelCase")]
        struct A {
            a: u8,
        }
    );
    assert_eq!(output.to_string(), expected.to_string());
}

/// Section 5: the word for the macros of other crates adds the schema, and hides an excluded field from that of an
/// answer. In a type that is read too, a request has to show it.
#[test]
fn schemas() {
    let schemars = quote!(schemars = ::other::schemars);
    let output = field(quote!(response, #schemars), quote!(#[exclude]));
    assert_contains(
        &output,
        quote!(
            ::pravel::__private::serde::Serialize,
            ::other::schemars::JsonSchema
        ),
    );
    assert_contains(&output, quote!(#[schemars(crate = "::other::schemars")]));
    assert_contains(
        &output,
        quote!(#[serde(skip_serializing)] #[schemars(skip)]),
    );
    let output = field(schemars, quote!(#[exclude]));
    assert!(!output.to_string().contains("schemars (skip)"));
}

/// IF9: all mistakes are reported together, `#[default]` on a variant is not of pravel, and what is right stays.
#[test]
fn mistakes() {
    let output = expand(
        quote!(request, lower, camel_case, lowercase),
        quote!(
            enum A {
                #[default]
                #[expose]
                B {
                    #[exclude]
                    #[default]
                    c: u8,
                },
            }
        ),
    );
    assert_eq!(messages(output.clone()).len(), 4);
    assert_contains(
        &output,
        quote!(
            enum A {
                #[default]
                B {
                    #[serde(default)]
                    c: u8,
                },
            }
        ),
    );
    assert_errors([
        (
            expand(
                quote!(),
                quote!(
                    trait Mailer {}
                ),
            ),
            "a trait is the interface of a service",
        ),
        (
            expand(quote!(), quote!(impl A {})),
            "`#[interface]` goes on a struct or an enum",
        ),
    ]);
}
