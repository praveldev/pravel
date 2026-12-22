//! Unit tests of the methods that other crates call, on token streams.

use proc_macro2::TokenStream;
use quote::quote;

use super::expand;
use crate::support::testing::{assert_contains, assert_errors, messages};

/// Expands `#[injectable]` on a class with these items.
fn class(items: TokenStream) -> TokenStream {
    expand(&TokenStream::new(), quote!(impl Tasks { #items }))
}

/// Asserts that an expansion contains tokens, whatever the spaces. They need not be complete.
#[track_caller]
fn assert_part(output: &TokenStream, part: &str) {
    let (output, part) = (output.to_string().replace(' ', ""), part.replace(' ', ""));
    assert!(output.contains(&part), "{part}\nis not in\n{output}");
}

/// The example of section 0.0, except that each `bind` has a block of its own.
#[test]
fn expansion_of_the_spec() {
    let output = class(quote! {
        fn constructor(orders: OrdersService);
        #[cron("0 0 3 * * *", time_zone = "Europe/Paris")]
        async fn clean_up() -> Result<()> { self.orders.clean_up().await }
        #[on_event("order.created")]
        fn on_created(event: OrderCreated) {}
    });
    assert!(messages(output.clone()).is_empty(), "{output}");
    assert_contains(
        &output,
        quote! {
            async fn clean_up(&self) -> Result<()> { self.orders.clean_up().await }
            fn on_created(&self, event: OrderCreated) {}
        },
    );
    assert_contains(
        &output,
        quote! {
            impl ::pravel::Discoverable for Tasks {
                /// Adds the methods that another crate calls.
                fn discover(self: &::std::sync::Arc<Self>, __pravel_found: &mut ::pravel::Discovered,) {
                    {
                        let __pravel_this = ::std::sync::Arc::clone(self);
                        cron("0 0 3 * * *").time_zone("Europe/Paris").bind(__pravel_found, "Tasks::clean_up", move | | {
                            let __pravel_this = ::std::sync::Arc::clone(&__pravel_this);
                            async move { Self::clean_up(&__pravel_this).await }
                        });
                    }
                    {
                        let __pravel_this = ::std::sync::Arc::clone(self);
                        on_event("order.created").bind(
                            __pravel_found, "Tasks::on_created", move |__pravel_arg_0: OrderCreated| {
                            let __pravel_this = ::std::sync::Arc::clone(&__pravel_this);
                            async move { Self::on_created(&__pravel_this, __pravel_arg_0) }
                        });
                    }
                }
            }
        },
    );
}

/// DM-R2: what each attribute stands for.
#[test]
fn attributes_are_expressions() {
    for (attribute, expected) in [
        (quote!(interval), quote!(interval())),
        (quote!(interval()), quote!(interval())),
        (
            quote!(timeout(5, name = "a", disabled = x == y)),
            quote!(timeout(5).name("a").disabled(x == y)),
        ),
        (
            quote!(cron(time_zone = "z", "e")),
            quote!(cron("e").time_zone("z")),
        ),
        (quote!(cron(a == b)), quote!(cron(a == b))),
        (
            quote!(pravel_schedule::cron(HOURLY)),
            quote!(pravel_schedule::cron(HOURLY)),
        ),
        (quote!(process("mail")), quote!(process("mail"))),
        (quote!(saga), quote!(saga())),
        (quote!(command_handler), quote!(command_handler())),
        (quote!(query_handler), quote!(query_handler())),
        (quote!(events_handler), quote!(events_handler())),
        (quote!(on(cron("e"))), quote!(cron("e"))),
        (quote!(pravel::on(a::b(1).c())), quote!(a::b(1).c())),
        (quote!(on(TRIGGER)), quote!((TRIGGER))),
    ] {
        let output = class(quote!(#[#attribute] fn f() {}));
        assert!(messages(output.clone()).is_empty(), "{attribute}");
        assert_part(
            &output,
            &format!("{expected}.bind(__pravel_found, \"Tasks::f\","),
        );
    }
}

/// DM-R1: other attributes stay where they are, also those with the same name in another crate.
#[test]
fn other_attributes_are_left_alone() {
    for attribute in [
        quote!(instrument),
        quote!(ntest::timeout(100)),
        quote!(other::on(x)),
        quote!(task),
    ] {
        let output = class(quote!(#[#attribute] #[interval(1)] fn f() {}));
        assert_contains(&output, quote!(#[#attribute] fn f(&self) {}));
        let output = class(quote!(#[#attribute] fn f() {}));
        assert_contains(&output, quote!(#[#attribute] fn f() {}));
        assert!(!output.to_string().contains("Discoverable"), "{attribute}");
    }
}

/// DM-R5: several attributes on one method, and lint attributes and conditions that also cover each `bind`.
#[test]
fn several_and_conditional() {
    let output = class(quote! {
        #[cfg(unix)]
        #[interval(1)]
        #[deprecated]
        #[interval(2)]
        fn f() {}
    });
    assert_contains(
        &output,
        quote!(
            #[cfg(unix)]
            #[deprecated]
            fn f(&self) {}
        ),
    );
    let start = "#[cfg(unix)] #[allow(deprecated)] {
        let __pravel_this = ::std::sync::Arc::clone(self);"
        .replace('\n', "");
    assert_part(&output, &format!("{start} interval(1).bind("));
    assert_part(&output, &format!("{start} interval(2).bind("));
}

/// The parameters of a generic class are repeated, and its name in the log has none.
#[test]
fn generic_class() {
    let output = expand(
        &TokenStream::new(),
        quote!(
            impl<T: Row> Cache<T>
            where
                T: Clone,
            {
                #[interval(1)]
                fn f(&self) {}
            }
        ),
    );
    assert_contains(
        &output,
        quote!(impl<T: Row> ::pravel::Discoverable for Cache<T> where T: Clone),
    );
    assert_contains(&output, quote!("Cache::f"));
}

/// DM-R3, DM-R5: every misuse has one error, and the attribute does not stay behind for rustc.
#[test]
fn misuse() {
    let request = quote!(scope = REQUEST);
    let created = quote!(
        fn new() -> Self {
            Self
        }
    );
    assert_errors([
        (
            class(quote!(
                #[on_event("a")]
                fn f(event: &a::Event) {}
            )),
            "this method is called with values: write `a::Event`",
        ),
        (
            class(quote!(
                #[interval(1)]
                fn f(&mut self) {}
            )),
            "this method is called on a shared class: write `&self`",
        ),
        (
            class(quote!(
                #[interval(1)]
                fn f(self) {}
            )),
            "this method is called on a shared class",
        ),
        (
            class(quote!(#[interval(1)] #created)),
            "`new` creates the class",
        ),
        (
            class(quote!(
                #[on]
                fn f() {}
            )),
            "`#[on]` takes one expression",
        ),
        (
            class(quote!(
                #[on(a, b)]
                fn f() {}
            )),
            "`#[on]` takes one expression",
        ),
        (
            class(quote!(
                #[cron = "e"]
                fn f() {}
            )),
            "write the arguments in parentheses: `#[cron(..)]`",
        ),
        (
            class(quote!(
                #[on_event("a")]
                fn f(#[cfg(unix)] event: Event) {}
            )),
            "`#[cfg]` is not supported on a parameter",
        ),
        (
            expand(
                &request,
                quote!(impl A { #created #[cron("e")] fn f(&self) {} }),
            ),
            "`#[cron]` runs without a request",
        ),
        (
            expand(
                &TokenStream::new(),
                quote!(impl OnModuleInit for A { #[cron("e")] fn on_module_init() {} }),
            ),
            "`#[cron]` belongs on a method of an `impl X` block",
        ),
        (
            crate::controller::expand(
                quote!("a"),
                quote!(impl A { #[pravel_schedule::cron("e")] fn f(&self) {} }),
                false,
            ),
            "`#[pravel_schedule::cron]` is not for a class that handles requests",
        ),
        (
            crate::controller::expand(
                quote!("a"),
                quote!(impl A { #[get] #[on(x())] fn f(&self) {} }),
                false,
            ),
            "`#[on]` is not for a class that handles requests",
        ),
    ]);
    let output = class(quote!(
        #[on_event("a")]
        fn f(name: &'static str) {}
    ));
    assert!(messages(output).is_empty());
}
