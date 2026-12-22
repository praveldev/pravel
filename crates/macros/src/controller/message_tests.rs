//! Unit tests of message and event handlers in `#[controller]`, on token streams.

use proc_macro2::TokenStream;
use quote::quote;

use super::tests::{controller, expand};
use crate::support::testing::{assert_contains, assert_errors, messages};

/// MK1 and MK2: a message handler is a route that starts with another builder function.
#[test]
fn message_handlers() {
    let output = controller(quote! {
        #[cfg(test)]
        #[message_pattern(json!({ "cmd": "sum" }))]
        #[use_guards(Roles)]
        #[set_metadata(KEY, 1)]
        async fn sum(&self, #[payload] numbers: Vec<i64>) -> i64 {}
        #[pravel::event_pattern({ CREATED })]
        fn created(&self) {}
        #[get("health")]
        fn health(&self) {}
    });
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(
            async fn sum(&self, numbers: Vec<i64>) -> i64 {}
        ),
        quote!(#[cfg(test)] let __pravel_builder = __pravel_builder.route),
        quote!(
            ::pravel::message_pattern(json!({ "cmd": "sum" }))
                .name("sum")
                .set_metadata(&KEY, 1)
                .use_guards
        ),
        quote!(.params(({
            let __pravel_source = ::pravel::payload().to::<Vec<i64>>();
            (&::pravel::__private::ValidateProbe::of(&__pravel_source)).__pravel_validated(__pravel_source)
        },)).handler),
        quote!(Self::sum(&__pravel_controller, __pravel_arg_0).await),
        quote!(::pravel::event_pattern(CREATED).name("created").handler),
        quote!(::pravel::RouteBuilder::get("health").name("health")),
    ] {
        assert_contains(&output, part);
    }
}

/// MK2: each source of a message handler calls its own builder function.
#[test]
fn message_sources() {
    for (attribute, call) in [
        (quote!(#[payload]), quote!(::pravel::payload().to::<T>())),
        (
            quote!(#[payload("id")]),
            quote!(::pravel::payload_field("id").to::<T>()),
        ),
        (
            quote!(#[payload("id", P::new(), { Q })]),
            quote!(::pravel::payload_field("id").pipe(P::new()).pipe(Q)),
        ),
        (
            quote!(#[payload(P::new())]),
            quote!(::pravel::payload().pipe(P::new())),
        ),
        (
            quote!(#[ctx]),
            quote!(.params((::pravel::rpc_context::<T>(),))),
        ),
        (
            quote!(#[context]),
            quote!(let __pravel_arg_0 = ::pravel::context();),
        ),
        (
            quote!(#[custom(user())]),
            quote!(let __pravel_arg_0 = user();),
        ),
    ] {
        let output = controller(quote!(#[message_pattern("m")] fn f(&self, #attribute t: T) {}));
        assert!(messages(output.clone()).is_empty(), "{attribute}");
        assert_contains(&output, call);
    }
}

/// MK4-a: without the feature a handler gives U40 once and is left out; with it, nothing. HTTP routes do not need it.
#[test]
fn mk4_a_feature() {
    for name in ["message_pattern", "event_pattern"] {
        let attribute = quote::format_ident!("{name}");
        let block = quote!(impl Cats {
            #[#attribute("sum")]
            fn sum(&self, #[payload] a: A, #[ctx] b: B) {}
            #[get]
            fn find(&self) {}
        });
        let output = super::expand(quote!(), block.clone(), false);
        assert_eq!(
            messages(output.clone()),
            [format!(
                "`#[{name}]` needs the feature `microservices`: \
                 `pravel = {{ version = \"..\", features = [\"microservices\"] }}`"
            )]
        );
        assert_contains(&output, quote!(::pravel::RouteBuilder::get("")));
        assert!(!output.to_string().contains(":: pravel :: message_pattern"));
        assert!(messages(super::expand(quote!(), block, true)).is_empty());
    }
}

/// U41 to U44: the mistakes that only message handlers allow.
#[test]
fn message_misuse() {
    let message =
        |arguments: TokenStream| controller(quote!(#[message_pattern #arguments] fn f(&self) {}));
    let on_message = |source: TokenStream| {
        controller(quote!(#[message_pattern("m")] fn f(&self, #source a: A) {}))
    };
    let on_http = |source: TokenStream| controller(quote!(#[get] fn f(&self, #source a: A) {}));
    let no_pattern = "`#[message_pattern]` needs one pattern: `#[message_pattern(\"sum\")]`";
    assert_errors([
        (message(quote!()), no_pattern),
        (message(quote!(())), no_pattern),
        (message(quote!(("a", "b"))), no_pattern),
        (message(quote!(({ cmd: "sum" }))), no_pattern),
        (
            controller(quote!(
                #[event_pattern]
                fn f(&self) {}
            )),
            "`#[event_pattern]` needs one pattern: `#[event_pattern(\"user_created\")]`",
        ),
        (
            on_message(quote!(#[body])),
            "`#[body]` reads an HTTP request, but `f` handles messages. Use `#[payload]`",
        ),
        (
            on_message(quote!(#[body("x")])),
            "`#[body]` reads an HTTP request, but `f` handles messages. Use `#[payload(\"x\")]`",
        ),
        (
            on_message(quote!(#[param("x", P)])),
            "`#[param]` reads an HTTP request, but `f` handles messages. Use `#[payload(\"x\")]`",
        ),
        (
            on_message(quote!(#[query("x")])),
            "`#[query]` reads an HTTP request, but `f` handles messages. Use `#[payload(\"x\")]`",
        ),
        (
            on_message(quote!(#[header("x")])),
            "`#[header]` reads an HTTP request, but `f` handles messages. Use `#[payload(\"x\")]`",
        ),
        (
            on_http(quote!(#[payload])),
            "`#[payload]` reads a message, but `f` handles HTTP requests. Use `#[body]`",
        ),
        (
            on_http(quote!(#[payload("x")])),
            "`#[payload]` reads a message, but `f` handles HTTP requests. Use `#[body(\"x\")]`",
        ),
        (
            on_http(quote!(#[ctx])),
            "`#[ctx]` reads a message, but `f` handles HTTP requests. Use `#[context]`",
        ),
        (
            controller(quote!(
                #[message_pattern("m")]
                #[http_code(StatusCode::OK)]
                fn f(&self) {}
            )),
            "a message has no HTTP status. Remove `#[http_code]`",
        ),
        (
            on_message(quote!(#[ctx(TcpContext)])),
            "`#[ctx]` takes no arguments. Remove them",
        ),
    ]);
}

/// Mistakes on message handlers: their messages name the attributes of messages where that helps.
#[test]
fn known_misuse_on_messages() {
    let many = (0..9).map(|index| quote::format_ident!("a{index}"));
    assert_errors([
        (
            controller(quote!(
                #[message_pattern("m")]
                fn f(&self, a: A) {}
            )),
            "pravel does not know where `a` comes from. Add `#[payload]`, `#[ctx]`, `#[context]` or `#[custom(..)]`",
        ),
        (
            controller(quote!(
                #[get]
                #[message_pattern("m")]
                fn f(&self) {}
            )),
            "a method has one route",
        ),
        (
            controller(quote!(
                fn f(&self, #[payload] a: A) {}
            )),
            "`f` has no route",
        ),
        (
            controller(quote!(#[message_pattern("m")] fn f(&self, #(#[payload] #many: A),*) {})),
            "a handler takes at most 8 parameters. Group `a8: A` and others in one `#[payload]` struct",
        ),
        (
            controller(quote!(
                #[message_pattern("m")]
                #[payload]
                fn f(&self) {}
            )),
            "`#[payload]` belongs on a parameter of the method",
        ),
        (
            controller(quote!(
                #[message_pattern("m")]
                fn f(
                    &self,
                    #[use_pipes(P)]
                    #[payload]
                    a: A,
                ) {
                }
            )),
            "`#[use_pipes]` belongs on the method. For a pipe on one parameter, write `#[payload(\"id\", ParseIntPipe)]`",
        ),
        (
            expand(
                quote!(),
                quote!(
                    #[event_pattern("m")]
                    impl A {}
                ),
            ),
            "`#[event_pattern]` belongs on a route method, not on the controller",
        ),
        (
            controller(quote!(
                #[message_pattern("m")]
                fn f(&self, #[payload(id)] a: A) {}
            )),
            "the name goes in quotes: `#[payload(\"id\")]`",
        ),
        (
            controller(quote!(
                #[message_pattern("m")]
                fn new(&self) {}
            )),
            "`new` is the constructor and cannot be a route. Remove `#[message_pattern]`",
        ),
        (
            controller(quote!(
                #[cfg_attr(test, message_pattern("m"))]
                fn f(&self) {}
            )),
            "`#[message_pattern]` is not supported inside `#[cfg_attr]`",
        ),
    ]);
}
