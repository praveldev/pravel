//! Unit tests for the versions of controllers and routes.

use quote::quote;

use super::tests::{controller, expand};
use crate::support::testing::{assert_contains, assert_errors, messages};

/// VR4: every form of a version becomes one builder call.
#[test]
fn versions() {
    let neutral =
        quote!(.version(::pravel::Version::with_neutral(::std::convert::Into::into(["1", "2"]))));
    for (written, on_route, expected) in [
        (quote!("1"), quote!("1"), quote!(.version("1"))),
        (
            quote!(["1", "2"]),
            quote!("1", "2"),
            quote!(.version(["1", "2"])),
        ),
        (
            quote!(["1", VERSION_NEUTRAL, "2"]),
            quote!("1", "2", pravel::VERSION_NEUTRAL),
            neutral,
        ),
        (
            quote!(VERSION_NEUTRAL),
            quote!(VERSION_NEUTRAL),
            quote!(.version(VERSION_NEUTRAL)),
        ),
        (
            quote!([VERSION_NEUTRAL]),
            quote!([VERSION_NEUTRAL]),
            quote!(.version(VERSION_NEUTRAL)),
        ),
        (quote!({ OLD }), quote!(OLD), quote!(.version(OLD))),
    ] {
        let item = quote!(impl Cats { #[get] #[version(#on_route)] fn f(&self) {} });
        let output = expand(quote!("cats", version = #written), item.clone());
        assert!(messages(output.clone()).is_empty(), "{written}");
        assert_contains(
            &output,
            quote!(::pravel::ControllerBuilder::new("cats") #expected),
        );
        assert_contains(&output, quote!(.name("f") #expected));
        let output = expand(quote!(version = #written), item);
        assert_contains(
            &output,
            quote!(::pravel::ControllerBuilder::new("") #expected),
        );
    }
}

/// VR-X1 and VR-X2: every misuse of a version has its message.
#[test]
fn version_misuse() {
    let block = || quote!(impl Cats {});
    assert_errors([
        (
            controller(quote!(
                #[message_pattern("a")]
                #[version("1")]
                fn f(&self) {}
            )),
            "`#[version]` is for HTTP routes",
        ),
        (
            controller(quote!(
                #[get]
                #[version]
                fn f(&self) {}
            )),
            "`#[version]` needs a version: `#[version(\"2\")]`",
        ),
        (
            controller(quote!(
                #[get]
                #[version()]
                fn f(&self) {}
            )),
            "`#[version]` needs a version",
        ),
        (
            controller(quote!(
                #[get]
                #[version("1")]
                #[version("2")]
                fn f(&self) {}
            )),
            "`#[version]` is given twice. List all versions in one attribute",
        ),
        (
            controller(quote!(
                #[get]
                #[version("1", 2)]
                fn f(&self) {}
            )),
            "a version is a string: `#[version(\"2\")]`",
        ),
        (
            expand(quote!("cats", version = 1), block()),
            "a version is a string: `version = \"1\"`",
        ),
        (
            expand(quote!(version = "1", version = "2"), block()),
            "`version` is given twice",
        ),
        (
            expand(quote!("cats", host = "a"), block()),
            "unknown key `host`; a controller takes a path and `version`",
        ),
        (
            expand(quote!(version = "1", "cats"), block()),
            "`version = \"1\", \"cats\"` is not a path",
        ),
        (
            expand(
                quote!(),
                quote!(
                    #[version("1")]
                    impl Cats {}
                ),
            ),
            "`#[version]` belongs on a route method, not on the controller. Write `#[controller(\"cats\", version",
        ),
    ]);
}
