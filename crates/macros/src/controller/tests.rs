//! Unit tests of `#[controller]` on token streams.

use proc_macro2::TokenStream;
use quote::quote;

use crate::support::testing::{assert_contains, assert_errors, messages};

/// Expands `#[controller]` with the feature `microservices`.
pub(super) fn expand(arguments: TokenStream, item: TokenStream) -> TokenStream {
    super::expand(arguments, item, true)
}

/// Expands `#[controller]` on an `impl` block with these items.
pub(super) fn controller(items: TokenStream) -> TokenStream {
    expand(TokenStream::new(), quote!(impl Cats { #items }))
}

/// Attributes become builder calls, and classes are listed once in `Injectables`.
#[test]
fn builder_calls() {
    let output = expand(
        quote!("cats"),
        quote! {
            #[use_guards(Roles, Limit::new(5))]
            impl Cats {
                #[post("a")]
                #[use_guards(Roles)]
                #[set_metadata(KEY, 1)]
                #[http_code(StatusCode::OK)]
                async fn create(&self, #[body] dto: Dto, #[param("id", ParseIntPipe)] id: i64) -> Cat {}
            }
        },
    );
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(impl Cats {
            async fn create(&self, dto: Dto, id: i64) -> Cat {}
        }),
        quote!(
            type Injectables = (::std::sync::Arc<Roles>, ::std::sync::Arc<ParseIntPipe>);
        ),
        quote!(::pravel::ControllerBuilder::new("cats")),
        quote!(.use_guards(Limit::new(5))),
        quote!(::pravel::RouteBuilder::post("a").name("create")),
        // The bottom attribute first.
        quote!(.set_metadata(&KEY, 1).use_guards(::std::clone::Clone::clone(&__pravel_roles)).http_code(StatusCode::OK)),
        quote!(::pravel::body().to::<Dto>()),
        quote!(::pravel::__private::argument::<i64, _>(__pravel_arg_1)),
        quote!(Self::create(&__pravel_controller, __pravel_arg_0, __pravel_arg_1).await),
    ] {
        assert_contains(&output, part);
    }
}

/// Each source attribute calls its own builder function.
#[test]
fn sources() {
    for (attribute, call) in [
        (
            quote!(#[param("a")]),
            quote!(::pravel::param("a").to::<T>()),
        ),
        (quote!(#[query]), quote!(::pravel::query_all().to::<T>())),
        (
            quote!(#[query("a")]),
            quote!(::pravel::query("a").to::<T>()),
        ),
        (quote!(#[body]), quote!(::pravel::body().to::<T>())),
        (
            quote!(#[body("a")]),
            quote!(::pravel::body_field("a").to::<T>()),
        ),
        (
            quote!(#[header("a")]),
            quote!(::pravel::header("a").to::<T>()),
        ),
        (
            quote!(#[body(P::new())]),
            quote!(::pravel::body().pipe(P::new())),
        ),
        (
            quote!(#[query("a", { P })]),
            quote!(::pravel::query("a").pipe(P)),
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
        let output = controller(quote!(#[get] fn f(&self, #attribute t: T) {}));
        assert!(messages(output.clone()).is_empty(), "{attribute}");
        assert_contains(&output, call);
    }
}

/// PV-R1 to PV-R3: an attribute that is neither of pravel nor of Rust is a call of the user's function. It is a source,
/// so the other parameter is the body.
#[test]
fn named_sources() {
    let named = |attribute| {
        controller(
            quote!(#[post] fn f(&self, #[allow(unused)] #[clippy::x] #attribute user: User, dto: Dto) {}),
        )
    };
    for (attribute, call) in [
        (quote!(#[current_user]), quote!(current_user())),
        (
            quote!(#[auth::claim("sub", 1)]),
            quote!(auth::claim("sub", 1)),
        ),
        (quote!(#[body::part]), quote!(body::part())),
    ] {
        let written = controller(quote!(
            #[post]
            fn f(
                &self,
                #[allow(unused)]
                #[clippy::x]
                #[custom(#call)]
                user: User,
                #[body] dto: Dto,
            ) {
            }
        ));
        assert!(messages(written.clone()).is_empty());
        // Without the hash in the name of the hidden module.
        let routes = |output: TokenStream| {
            output
                .to_string()
                .split_once("impl :: pravel :: Controller")
                .unwrap()
                .1
                .to_owned()
        };
        assert_eq!(routes(named(attribute)), routes(written));
    }
    assert_errors([
        (
            named(quote!(#[current_user = 1])),
            "a source is a function: write `#[current_user]`",
        ),
        (
            named(quote!(#[cfg_attr(a, current_user)])),
            "`#[current_user]` is not supported inside `#[cfg_attr]`",
        ),
        (
            named(quote!(#[current_user] #[custom(a())])),
            "a parameter has one source",
        ),
        (
            named(quote!(#[use_guards(A)] #[current_user])),
            "`#[use_guards]` belongs on the method",
        ),
    ]);
    // On a message, too.
    let output = controller(quote!(
        #[message_pattern("a")]
        fn f(&self, #[claim] a: A) {}
    ));
    assert_contains(&output, quote!(let __pravel_arg_0 = claim();));
}

/// U14 to U22: every misuse has its message.
#[test]
fn misuse() {
    let receiver = "a route method takes `&self` or `self: Arc<Self>`";
    let many = (0..9).map(|index| quote::format_ident!("a{index}"));
    let classes = (0..17).map(|index| quote::format_ident!("G{index}"));
    assert_errors([
        (
            expand(
                quote!(),
                quote!(
                    struct A;
                ),
            ),
            "`#[controller]` goes on the `impl X`",
        ),
        (
            expand(quote!(), quote!(impl B for A {})),
            "`#[controller]` goes on the `impl X`",
        ),
        (
            expand(quote!("a", "b"), quote!(impl A {})),
            "`\"a\", \"b\"` is not a path",
        ),
        (
            controller(quote!(
                #[get]
                fn f(self) {}
            )),
            receiver,
        ),
        (
            controller(quote!(
                #[get]
                fn f(&mut self) {}
            )),
            receiver,
        ),
        (
            controller(quote!(
                #[get]
                fn f(self: Rc<Self>) {}
            )),
            receiver,
        ),
        (
            controller(quote!(
                #[get]
                fn f<T>(&self) {}
            )),
            receiver,
        ),
        (
            controller(quote!(
                #[get]
                fn f(&self, ctx: ExecutionContext) {}
            )),
            "add `#[context]` to `ctx`",
        ),
        (
            controller(quote!(
                #[get]
                fn f(
                    &self,
                    #[body]
                    #[query]
                    a: A,
                ) {
                }
            )),
            "a parameter has one source",
        ),
        (
            controller(quote!(
                #[get]
                #[post]
                fn f(&self) {}
            )),
            "a method has one route",
        ),
        (
            controller(quote!(
                #[get]
                fn f(&self, #[param] a: A) {}
            )),
            "`#[param]` needs a name",
        ),
        (
            controller(quote!(
                #[get]
                fn f(&self, #[header(P)] a: A) {}
            )),
            "`#[header]` needs a",
        ),
        (
            controller(quote!(
                #[get]
                fn f(&self, #[query(page)] a: A) {}
            )),
            "the name goes in quotes: `#[query(\"page\")]`",
        ),
        (
            controller(quote!(
                #[get]
                fn f(
                    &self,
                    #[cfg(test)]
                    #[query]
                    a: A,
                ) {
                }
            )),
            "`#[cfg]` is not supported on a parameter. Write the method twice",
        ),
        (
            controller(quote!(
                #[get]
                #[cfg_attr(test, use_guards(A))]
                fn f(&self) {}
            )),
            "`#[use_guards]` is not supported inside `#[cfg_attr]`",
        ),
        (
            controller(quote!(
                #[get]
                #[cfg_attr(test, must_use, cfg_attr(unix, pravel::use_guards(A)))]
                fn f(&self) {}
            )),
            "`#[use_guards]` is not supported inside `#[cfg_attr]`",
        ),
        (
            controller(quote!(
                #[get]
                fn f(
                    &self,
                    #[cfg_attr(test, cfg(unix))]
                    #[query]
                    a: A,
                ) {
                }
            )),
            "`#[cfg]` is not supported on a parameter",
        ),
        (
            controller(quote!(
                #[cfg_attr(test, get)]
                fn f(&self) {}
            )),
            "`#[get]` is not supported inside `#[cfg_attr]`",
        ),
        (
            controller(quote!(
                #[get]
                fn new(&self) {}
            )),
            "`new` is the constructor and cannot be a route. Remove `#[get]`",
        ),
        (
            expand(
                quote!(),
                quote!(
                    #[injectable]
                    impl A {
                        fn new() -> Self {}
                    }
                ),
            ),
            "`#[controller]` already makes the class injectable",
        ),
        (
            controller(quote!(
                #[get]
                fn f(&self, #[query("a")] a: &str) {}
            )),
            "route parameters are owned: write `String`",
        ),
        (
            controller(quote!(
                #[get]
                #[use_pipes(A)]
                #[use_pipes(B)]
                fn f(&self) {}
            )),
            "`#[use_pipes]` is given twice. List all pipes",
        ),
        (
            controller(quote!(
                #[get]
                #[set_metadata(A)]
                fn f(&self) {}
            )),
            "`#[set_metadata]` needs a key and a value",
        ),
        (
            controller(quote!(
                #[use_guards(A)]
                fn f(&self) {}
            )),
            "`f` has no route",
        ),
        (
            controller(quote!(
                fn f(&self, #[body] a: A) {}
            )),
            "`f` has no route",
        ),
        (
            controller(quote!(
                #[post]
                #[http_code(204)]
                fn f(&self) {}
            )),
            "write a `StatusCode`",
        ),
        (
            controller(quote!(#[get] fn f(&self, #(#[query] #many: A),*) {})),
            "a route takes at most 8 parameters. Group `a8: A`",
        ),
        (
            controller(quote!(
                #[get]
                #[use_guards(#(#classes),*)]
                fn f(&self) {}
            )),
            "a controller uses at most 16 enhancer classes",
        ),
    ]);
}

/// G1-b: errors leave the block without inert attributes, and the valid routes in `impl Controller`.
#[test]
fn errors_keep_the_valid_parts() {
    let output = controller(quote! {
        fn new(&self) -> Self {}
        #[get("bad")]
        fn bad(&self, #[param] id: i64) {}
        #[get("good")]
        fn good(&self, #[body] dto: Dto) {}
    });
    assert_eq!(messages(output.clone()).len(), 2);
    assert_contains(
        &output,
        quote!(impl Cats {
            fn new(&self) -> Self {}
            fn bad(&self, id: i64) {}
            fn good(&self, dto: Dto) {}
        }),
    );
    assert_contains(&output, quote!(impl ::pravel::Injectable for Cats));
    assert_contains(&output, quote!(::pravel::RouteBuilder::get("good")));
    assert!(!output.to_string().contains("RouteBuilder :: get (\"bad\")"));
}

/// The attributes of a route stand on the statement that adds it, and other attributes of the user do not move.
#[test]
fn attributes_of_a_route() {
    let output = controller(quote! {
        #[cfg(test)]
        #[deprecated]
        #[must_use]
        #[cfg_attr(all(unix, true), doc = "Text.", deprecated, cfg_attr(windows, expect(unused)))]
        #[cfg_attr(unix, must_use)]
        #[get]
        fn old(&self) -> u8 {}
    });
    assert!(messages(output.clone()).is_empty());
    assert_contains(
        &output,
        quote!(#[cfg(test)] #[allow(deprecated)]
            #[cfg_attr(all(unix, true), allow(deprecated), cfg_attr(windows, allow(unused)))]
            let __pravel_builder = __pravel_builder.route),
    );
}

/// K1, EC: a block with `new` makes its class injectable. Without it, only the hidden empty class is, because a struct
/// elsewhere may have the attribute. None is written for a class with fields.
#[test]
fn injectable_needs_new() {
    let hidden = quote!(
        pub use __pravel_no_constructor_Cats_
    );
    let empty = controller(quote!(
        #[get]
        fn index() {}
    ));
    assert_contains(&empty, hidden);
    assert_contains(
        &empty,
        quote!(
            pub struct Cats {}
        ),
    );
    let with_field = controller(quote!(
        #[get]
        fn index() -> u8 {
            self.count
        }
    ));
    assert!(!with_field.to_string().contains("pravel :: Injectable"));
    let with_new = controller(quote!(
        fn new() -> Self {}
        fn index() {}
    ));
    assert_contains(&with_new, quote!(::pravel::Injectable for Cats));
    assert!(!with_new.to_string().contains("no_constructor"));
    let output = expand(
        quote!(),
        quote!(
            #[injectable]
            impl Cats {}
        ),
    );
    assert!(messages(output)[0].starts_with("`#[injectable]` does not belong on this block"));
}

/// RS: `#[request_scoped]` takes the value from its provider, which is listed once among the classes.
#[test]
fn request_scoped_parameters() {
    let output = controller(quote! {
        #[get]
        fn f(&self, #[request_scoped] db: Arc<TenantDb>, filter: Filter) {}
        #[message_pattern("m")]
        fn m(&self, #[request_scoped] db: std::sync::Arc<TenantDb>) {}
    });
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(
            type Injectables = (::std::sync::Arc<::pravel::RequestScopedArg<TenantDb>>,);
        ),
        quote!(let __pravel_arg_0 = ::std::clone::Clone::clone(&__pravel_request_scoped_arg);),
        quote!(::pravel::__private::argument::<Arc<TenantDb>, _>(
            __pravel_arg_0
        )),
        quote!(::pravel::query_all().to::<Filter>()),
    ] {
        assert_contains(&output, part);
    }
    let shared = |ty| controller(quote!(#[get] fn f(&self, #[request_scoped] db: #ty) {}));
    let message = "a request-scoped value is shared: write `Arc<TenantDb>`";
    let unclear = "`db` is shared, so it is not read from the request. Add `#[request_scoped]`";
    assert_errors([
        (shared(quote!(TenantDb)), message),
        (shared(quote!(&TenantDb)), message),
        (shared(quote!(&Arc<TenantDb>)), message),
        (
            controller(quote!(
                #[get]
                fn f(&self, #[request_scoped(A)] db: Arc<A>) {}
            )),
            "`#[request_scoped]` takes no arguments",
        ),
        (
            controller(quote!(
                #[post]
                fn f(&self, db: Arc<TenantDb>, dto: Dto) {}
            )),
            unclear,
        ),
        (
            controller(quote!(
                #[all]
                fn f(&self, db: Arc<TenantDb>) {}
            )),
            unclear,
        ),
        (
            controller(quote!(
                #[event_pattern("e")]
                fn f(&self, db: Arc<TenantDb>) {}
            )),
            unclear,
        ),
    ]);
}

/// CT1-a, CT5-a: a constructor gives the struct with its docs, and the expansion of that struct with `#[injectable]`.
#[test]
fn constructor_line() {
    let route = quote!(
        #[get]
        fn list(&self) {}
    );
    let output = expand(
        quote!("cats"),
        quote! {
            /// Lists cats.
            #[allow(unused)]
            impl<T: Row> Cats<T> where T: Clone {
                /// Dropped.
                pub(crate) fn constructor(
                    /// Database.
                    db: Arc<Db>,
                    marker: PhantomData<T>
                );
                #route
            }
        },
    );
    assert!(messages(output.clone()).is_empty());
    let class = quote! {
        /// Lists cats.
        pub(crate) struct Cats<T: Row> where T: Clone {
            /// Database.
            db: Arc<Db>,
            marker: PhantomData<T>
        }
    };
    assert_contains(&output, quote!(#[allow(unused)] #class));
    assert!(!output.to_string().contains("Dropped"));

    let on_struct = crate::injectable::expand(&quote!(), class.clone()).to_string();
    let injectable = on_struct.replacen(&class.to_string(), "", 1);
    let block = quote!(#[allow(unused)] impl<T: Row> Cats<T> where T: Clone { #route });
    let plain = expand(quote!("cats"), block).to_string();
    let output = output.to_string();
    let (before, after) = output.split_once(injectable.trim()).unwrap();
    let class = quote!(#[allow(unused)] #class #[allow(unused)]).to_string();
    assert_eq!(
        before.replacen(&class, "", 1).replace(' ', "") + &after.replace(' ', ""),
        plain.replace(' ', "")
    );
}

/// SF1-a: a route without a receiver expands as one with `&self`, whether it uses `self` or not.
#[test]
fn routes_without_receiver() {
    for body in [quote!({ self.count }), quote!({ 1 })] {
        let output = controller(quote!(#[get(":id")] async fn count(id: i64) -> u8 #body));
        let written = controller(quote!(#[get(":id")] async fn count(&self, id: i64) -> u8 #body));
        assert_eq!(output.to_string(), written.to_string());
    }
}

/// SF5: helpers keep the receiver they have, and those that do not use `self` get none.
#[test]
fn helpers() {
    let items = quote! {
        fn new() -> Self { self.a }
        fn change(&mut self) { self.a = 1; }
        fn share(self: Arc<Self>) { self.a; }
        fn hash(text: &str) -> u8 { Self::seed() }
    };
    assert_contains(&controller(items.clone()), quote!(impl Cats { #items }));
}

/// T-OA-22: an HTTP route has the text of its `///` and a probe for each type it reads or returns, a message handler none.
#[test]
fn descriptions() {
    let probe = |ty: TokenStream| {
        let probe = quote!(&::pravel::__private::TypeProbe::<#ty>::new());
        quote!(.types((#probe).__pravel_described()))
    };
    let returned = |ty: TokenStream| {
        let probe = quote!(&::pravel::__private::ReturnProbe::<#ty>::new().__pravel_value());
        quote!(.types((#probe).__pravel_described()))
    };
    let output = controller(quote! {
        /// Places an order.
        ///
        /// For the caller.
        #[doc = include_str!("order.md")]
        #[doc(alias = "buy")]
        #[post(":id")]
        fn place(id: i64, #[context] ctx: ExecutionContext, #[custom(user())] user: User, dto: Dto) -> Result<Order> {}
    });
    assert!(messages(output.clone()).is_empty(), "{output}");
    let (id, dto, order) = (
        probe(quote!(i64)),
        probe(quote!(Dto)),
        returned(quote!(Result<Order>)),
    );
    let comment = " Places an order.\n\n For the caller.";
    assert_contains(&output, quote!(.comment(#comment) #id #dto #order .params));

    let nothing = returned(quote!(()));
    for route in [quote!(get), quote!(route(RouteBuilder::get("a")))] {
        let output = controller(quote!(#[#route] fn f() {}));
        assert_contains(&output, quote!(#nothing .handler));
    }
    for hidden in [quote!(impl IntoReply), quote!(Result<Json<impl Serialize>>)] {
        let output = controller(quote!(#[get] fn f() -> #hidden {}));
        assert_contains(&output, quote!(.name("f").handler));
    }
    let output = controller(quote!(
        /// Adds.
        #[message_pattern("sum")]
        fn sum(#[payload] numbers: Vec<i64>) -> i64 {}
    ));
    let output = output.to_string();
    assert!(!output.contains("Probe :: <") && !output.contains(". comment"));
}
