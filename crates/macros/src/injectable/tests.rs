//! Unit tests of `#[injectable]` on token streams.

use super::*;
use crate::support::testing::{assert_contains, assert_errors, messages};

/// Expands `#[injectable]` without arguments.
fn injectable(item: TokenStream) -> TokenStream {
    expand(&TokenStream::new(), item)
}

/// The parameters of `new` become the dependencies, and generics are copied.
#[test]
fn plain_constructor() {
    let output = injectable(quote! {
        impl<T: Row> Repository<T> where T: Clone {
            fn new(pool: Arc<Pool>, clock: Arc<dyn Clock>) -> Self { todo() }
        }
    });
    assert!(messages(output.clone()).is_empty());
    assert_contains(
        &output,
        quote!(impl<T: Row> ::pravel::Injectable for Repository<T> where T: Clone),
    );
    assert_contains(
        &output,
        quote!(
            type Dependencies = (Arc<Pool>, Arc<dyn Clock>);
        ),
    );
    assert_contains(
        &output,
        quote!(inject((__pravel_arg_0, __pravel_arg_1): Self::Dependencies)),
    );
    assert_contains(
        &output,
        quote!(::std::result::Result::Ok(Self::new(
            ::pravel::__private::injected(__pravel_arg_0),
            ::pravel::__private::injected(__pravel_arg_1)
        ))),
    );
}

/// `async` and `Result` add `.await` and `?`, whatever path or name the return type uses.
#[test]
fn async_and_fallible_constructors() {
    for (constructor, call) in [
        (
            quote!(
                async fn new() -> Self {}
            ),
            quote!(Ok(Self::new().await)),
        ),
        (
            quote!(
                fn new() -> A {}
            ),
            quote!(Ok(Self::new())),
        ),
        (
            quote!(
                fn new() -> io::Result<Self> {}
            ),
            quote!(let __pravel_instance = Self::new()?;),
        ),
        (
            quote!(
                async fn new() -> Result<a::A, E> {}
            ),
            quote!(let __pravel_instance = Self::new().await?;),
        ),
    ] {
        let output = injectable(quote!(impl A { #constructor }));
        assert!(messages(output.clone()).is_empty(), "{constructor}");
        assert_contains(&output, call);
    }
}

/// Every misuse has its message.
#[test]
fn misuse() {
    let signature = "`new` must be an associated function without generics";
    let returned = "`new` must return `Self`";
    let many = vec![quote!(Arc<B>); 17];
    assert_errors([
        (
            injectable(quote!(
                enum A {}
            )),
            "`#[injectable]` goes on a struct, or on the `impl X`",
        ),
        (
            injectable(quote!(impl A { fn new(self) -> Self {} })),
            signature,
        ),
        (
            injectable(quote!(impl A { fn new<T>() -> Self {} })),
            signature,
        ),
        (injectable(quote!(impl A { fn new() {} })), returned),
        (
            injectable(quote!(impl A { fn new() -> Option<Self> {} })),
            returned,
        ),
        (
            injectable(quote!(impl A { fn new() -> Result<B> {} })),
            returned,
        ),
        (
            injectable(quote!(impl A { fn new(b: &B) -> Self {} })),
            "constructor parameters are owned: write `Arc<B>`",
        ),
        (
            injectable(quote!(impl A { #[cfg(test)] fn new() -> Self {} })),
            "`#[cfg]` is not supported on `new`. Write the `impl` block twice",
        ),
        (
            injectable(quote!(impl A { fn new(#[cfg(test)] b: Arc<B>) -> Self {} })),
            "`#[cfg]` is not supported on a parameter. Write the `impl` block twice",
        ),
        (
            injectable(quote!(
                #[controller("a")]
                impl A {
                    fn new() -> Self {}
                }
            )),
            "`#[controller]` already makes the class injectable",
        ),
        (
            injectable(quote!(
                #[controller("a")]
                impl A {}
            )),
            "`#[injectable]` does not belong on this block, because it has no `new`",
        ),
        (
            injectable(quote!(
                struct A {
                    b: &'static B,
                }
            )),
            "injected fields are owned: write `Arc<B>`",
        ),
        (
            injectable(quote!(
                struct A(#[cfg_attr(test, cfg(unix))] Arc<B>);
            )),
            "`#[cfg]` is not supported on an injected field. Write the struct twice",
        ),
        (
            injectable(quote!(struct A(#(#many),*);)),
            "a class takes at most 16 dependencies",
        ),
        (
            injectable(quote!(union A { b: B })),
            "`#[injectable]` goes on a struct",
        ),
        (
            expand(
                &quote!(x),
                quote!(
                    struct A;
                ),
            ),
            "`#[injectable]` takes only `scope = REQUEST`",
        ),
    ]);
}

/// An error leaves a stand-in, so that the module listing the class reports nothing.
#[test]
fn stand_ins() {
    for item in [
        quote!(
            struct A {
                b: &'static B,
            }
        ),
        quote!(impl A { fn new() {} }),
    ] {
        let output = injectable(item);
        assert_eq!(messages(output.clone()).len(), 1);
        assert_contains(&output, quote!(impl ::pravel::Injectable for A));
        assert_contains(
            &output,
            quote!(
                type Dependencies = ();
            ),
        );
    }
}

/// W4: every field becomes a dependency, in order. Defaults of generics are left out, attributes are not copied
/// except those about lints.
#[test]
fn structs() {
    let class = quote! {
        pub struct Cats<T: Row = u8, const N: usize = 1> where T: Clone {
            /// Text.
            #[deprecated]
            pub database: Arc<Database>,
            r#type: Arc<Repository<T, N>>,
        }
    };
    let output = injectable(class.clone());
    assert!(messages(output.clone()).is_empty());
    for part in [
        class,
        quote! {
            #[automatically_derived]
            #[allow(deprecated)]
            impl<T: Row, const N: usize> ::pravel::Injectable for Cats<T, N> where T: Clone
        },
        quote!(
            type Dependencies = (Arc<Database>, Arc<Repository<T, N>>);
        ),
        quote!(Self {
            database: ::pravel::__private::injected(__pravel_arg_0),
            r#type: ::pravel::__private::injected(__pravel_arg_1)
        }),
    ] {
        assert_contains(&output, part);
    }
    for (class, dependencies, instance) in [
        (
            quote!(
                struct A;
            ),
            quote!(()),
            quote!(Self {}),
        ),
        (
            quote!(
                struct A {}
            ),
            quote!(()),
            quote!(Self {}),
        ),
        (
            quote!(
                struct A();
            ),
            quote!(()),
            quote!(Self {}),
        ),
        (
            quote!(
                struct A {
                    b: Arc<B>,
                }
            ),
            quote!((Arc<B>,)),
            quote!(Self { b: __pravel_arg_0 }),
        ),
        (
            quote!(
                struct A(Arc<B>, Reflector);
            ),
            quote!((Arc<B>, Reflector)),
            quote!(Self(
                ::pravel::__private::injected(__pravel_arg_0),
                ::pravel::__private::injected(__pravel_arg_1)
            )),
        ),
    ] {
        let output = injectable(class);
        assert!(messages(output.clone()).is_empty());
        assert_contains(&output, quote!(type Dependencies = #dependencies;));
        assert_contains(&output, quote!(::std::result::Result::Ok(#instance)));
    }
}

/// G2-a: tokens that are not an item come back unchanged, with the error.
#[test]
fn unreadable_item() {
    let output = injectable(quote!(impl A { fn }));
    assert!(output.to_string().starts_with("impl A { fn }"));
    assert_eq!(messages(output).len(), 1);
}

/// A class that another macro creates, or whose struct may have the attribute too, gets only the error.
#[test]
fn no_stand_ins() {
    for (item, expected) in [
        (
            quote!(
                #[controller]
                impl A {}
            ),
            "`#[injectable]` does not belong on this block",
        ),
        (
            quote!(
                #[pravel::module()]
                struct A;
            ),
            "pravel creates a module itself",
        ),
    ] {
        let output = injectable(item);
        assert!(!output.to_string().contains("pravel :: Injectable"));
        assert_errors([(output, expected)]);
    }
}

/// DM6-c: a `PhantomData` field is written, not injected, at its place among the others.
#[test]
fn markers_are_not_dependencies() {
    let named = expand(
        &quote!(),
        quote!(
            struct A<O> {
                first: PhantomData<O>,
                pool: Arc<Pool>,
                second: std::marker::PhantomData<fn() -> O>,
            }
        ),
    );
    assert_contains(
        &named,
        quote!(
            type Dependencies = (Arc<Pool>,);
        ),
    );
    assert_contains(
        &named,
        quote!(Self {
            first: ::std::marker::PhantomData,
            pool: __pravel_arg_0,
            second: ::std::marker::PhantomData
        }),
    );
    let tuple = expand(
        &quote!(),
        quote!(
            struct A<O>(::core::marker::PhantomData<O>, other::PhantomData<O>);
        ),
    );
    assert_contains(
        &tuple,
        quote!(
            type Dependencies = (other::PhantomData<O>,);
        ),
    );
    assert_contains(
        &tuple,
        quote!(Self(::std::marker::PhantomData, __pravel_arg_0)),
    );
    let only = expand(
        &quote!(),
        quote!(
            struct A<O>(PhantomData<O>);
        ),
    );
    assert_contains(
        &only,
        quote!(
            type Dependencies = ();
        ),
    );
    assert_contains(&only, quote!(Self(::std::marker::PhantomData)));
}

/// Expands `#[injectable(scope = REQUEST)]`.
fn request_scoped(item: TokenStream) -> TokenStream {
    expand(&quote!(scope = REQUEST), item)
}

/// RS: the parameter with `#[context]` is not a dependency, and keeps its place in the call of `new`.
#[test]
fn request_scope() {
    let output = request_scoped(quote! {
        impl<T: Row> Repo<T> {
            async fn new(a: Arc<A>, #[context] ctx: &ExecutionContext, b: Arc<B>) -> Result<Self> {}
        }
    });
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(async fn new(a: Arc<A>, ctx: &ExecutionContext, b: Arc<B>)),
        quote!(impl<T: Row> ::pravel::RequestScoped for Repo<T>),
        quote!(
            type Dependencies = (Arc<A>, Arc<B>);
        ),
        quote!(async fn create(
            (__pravel_arg_0, __pravel_arg_1): Self::Dependencies,
            __pravel_ctx: &::pravel::ExecutionContext
        ) -> ::pravel::Result<Self>),
        quote!(
            Self::new(
                ::pravel::__private::injected(__pravel_arg_0),
                __pravel_ctx,
                ::pravel::__private::injected(__pravel_arg_1)
            )
            .await?
        ),
    ] {
        assert_contains(&output, part);
    }
    let output = request_scoped(quote!(impl A { fn new() -> Self {} }));
    assert_contains(&output, quote!(::std::result::Result::Ok(Self::new())));
}

/// RS-X1 to RS-X3: every misuse of a scope has its message.
#[test]
fn scope_misuse() {
    let block = || quote!(impl A { fn new() -> Self {} });
    assert_errors([
        (
            request_scoped(quote!(
                struct A {
                    b: Arc<B>,
                }
            )),
            "a request-scoped class needs the request: write",
        ),
        (
            expand(&quote!(scope = TRANSIENT), block()),
            "only `scope = REQUEST` is supported; TRANSIENT is not",
        ),
        (
            expand(&quote!(lifetime = REQUEST), block()),
            "`#[injectable]` takes only `scope = REQUEST`",
        ),
        (
            request_scoped(quote!(impl A {
                fn new(#[context] a: &ExecutionContext, #[context] b: &ExecutionContext) -> Self {}
            })),
            "`new` takes the context once",
        ),
        (
            request_scoped(quote!(impl A { fn new(#[context] a: ExecutionContext) -> Self {} })),
            "the context is borrowed: write `&ExecutionContext`",
        ),
        (
            request_scoped(quote!(impl A { fn new(a: &ExecutionContext) -> Self {} })),
            "only a request-scoped class takes the context: put `#[context]`",
        ),
        (
            request_scoped(quote!(impl A {})),
            "`A` has no `new` in this block, and a request-scoped class",
        ),
    ]);
}

/// CT-X1 to CT-X8: every mistake in a constructor has one message.
#[test]
fn constructor_mistakes() {
    let list = "`constructor` only lists the dependencies";
    let names = (0..17).map(|index| quote::format_ident!("a{index}"));
    assert_errors([
        (
            injectable(quote!(impl A { fn constructor(); fn new() -> Self {} })),
            "`constructor` already creates the class. Remove it or `new`",
        ),
        (injectable(quote!(impl A { fn constructor() {} })), list),
        (injectable(quote!(impl A { fn constructor(&self); })), list),
        (
            injectable(quote!(impl A { fn constructor() -> Self; })),
            "`constructor` only lists the dependencies. Rename `constructor` to `new`",
        ),
        (injectable(quote!(impl A { async fn constructor(); })), list),
        (injectable(quote!(impl A { fn constructor<T>(); })), list),
        (
            injectable(quote!(impl A { fn constructor(); fn constructor(); })),
            "`constructor` is given twice",
        ),
        (
            injectable(quote!(impl A { fn constructor(_: Arc<B>); })),
            "a dependency has a plain name",
        ),
        (
            injectable(quote!(impl A { #[inline] fn constructor(); })),
            "`constructor` takes no attributes",
        ),
        (
            request_scoped(quote!(impl A { fn constructor(); })),
            "a request-scoped class needs the request",
        ),
        (
            injectable(quote!(impl A<u8> { fn constructor(); })),
            "`constructor` declares the class here",
        ),
        (
            injectable(quote!(impl a::A { fn constructor(); })),
            "`constructor` declares the class here",
        ),
        (
            injectable(quote!(impl A { fn constructor(b: &B); })),
            "a dependency is written as its plain type, and pravel shares it: write `b: B`",
        ),
        (
            injectable(quote!(impl A { fn constructor(clock: impl Clock + Send); })),
            "a dependency is written as its plain type, and pravel shares it: write `clock: dyn Clock + Send`",
        ),
        (
            injectable(quote!(impl A { fn constructor(#[cfg(unix)] b: Arc<B>); })),
            "`#[cfg]` is not supported on an injected field. Write the `impl` block twice",
        ),
        (
            injectable(quote!(impl A { fn constructor(#(#names: Arc<B>),*); })),
            "a class takes at most 16 dependencies",
        ),
    ]);
}

/// CT-R2: next to `new`, a function `constructor` with a body is an ordinary one. Without a body, it is a mistake.
#[test]
fn constructor_with_a_body_next_to_new() {
    let block =
        quote!(impl A { fn new() -> Self { Self::constructor() } fn constructor() -> Self { A } });
    let output = injectable(block.clone());
    assert!(messages(output.clone()).is_empty());
    assert_contains(&output, block);
    assert_contains(&output, quote!(Ok(Self::new())));
    assert!(!output.to_string().contains("struct A"));
}

/// CT-R17: a class gets its `Arc`, and what has one or needs none is left as it is.
#[test]
fn constructor_types() {
    for (written, field) in [
        (quote!(A), quote!(::std::sync::Arc<A>)),
        (quote!(a::A<B>), quote!(::std::sync::Arc<a::A<B>>)),
        (quote!(dyn A + Send), quote!(::std::sync::Arc<dyn A + Send>)),
        (
            quote!(ClientProxy<A>),
            quote!(::std::sync::Arc<ClientProxy<A>>),
        ),
        (quote!(Arc<A>), quote!(Arc<A>)),
        (quote!((Arc<A>)), quote!(Arc<A>)),
        (quote!((A)), quote!(::std::sync::Arc<A>)),
        (quote!(std::sync::Arc<dyn A>), quote!(std::sync::Arc<dyn A>)),
        (quote!(pravel::Reflector), quote!(pravel::Reflector)),
        (quote!(PhantomData<A>), quote!(PhantomData<A>)),
    ] {
        let output = injectable(quote!(impl X { fn constructor(a: #written); }));
        assert!(messages(output.clone()).is_empty(), "{written}");
        assert_contains(&output, quote!(pub struct X { a: #field }));
    }
}

/// CT-X8, CT-X9: pointers and values.
#[test]
fn constructor_type_mistakes() {
    for (written, message) in [
        (quote!(Box<dyn A>), "write `a: dyn A`"),
        (quote!(&Arc<A>), "write `a: A`"),
        (quote!(&mut Rc<A>), "write `a: A`"),
        (quote!(&(dyn A + Send)), "write `a: dyn A + Send`"),
        (
            quote!(Option<Arc<A>>),
            "there is no optional dependency. Provide `A`",
        ),
        (quote!(u16), "`u16` is a value, not a class"),
        (quote!(&'static str), "`str` is a value, not a class"),
        (quote!((A, B)), "is a value, not a class"),
    ] {
        let found = messages(injectable(quote!(impl X { fn constructor(a: #written); })));
        assert!(
            matches!(found.as_slice(), [only] if only.contains(message)),
            "{found:?}"
        );
    }
}

/// TB1: a trait implementation with a constructor gives what the two blocks give.
#[test]
fn trait_block_with_constructor() {
    let output = injectable(quote! {
        /// Logs.
        impl Interceptor for Logging {
            fn constructor(log: Log);
            async fn intercept(ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> { next.handle().await }
        }
    });
    let class = injectable(quote!(
        #[doc = r" Logs."]
        impl Logging {
            fn constructor(log: Log);
        }
    ));
    let class = class.to_string().replacen("impl Logging { }", "", 1);
    let block = quote! {
        impl Interceptor for Logging {
            async fn intercept(&self, ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
                next.handle().await
            }
        }
    };
    let expected = format!("{block}{class}").replace(' ', "");
    assert_eq!(output.to_string().replace(' ', ""), expected);
}

/// TB2, TB3: without a constructor there is no class. In a trait of pravel every method gets `&self`, and in another one
/// those that use it.
#[test]
fn trait_block_without_constructor() {
    for (name, first) in [
        (quote!(OnModuleInit), quote!(&self)),
        (quote!(pravel::Middleware), quote!(&self)),
        (quote!(PipeTransform<u8>), quote!(&self)),
        (quote!(::pravel_common::Middleware), quote!(&self)),
        (quote!(Greeter), quote!()),
        (quote!(mine::Middleware), quote!()),
        (quote!(self::Interceptor), quote!()),
    ] {
        let output = injectable(quote!(impl #name for A { fn a() {} fn b() { self.c } }));
        assert!(messages(output.clone()).is_empty());
        assert_contains(
            &output,
            quote!(impl #name for A { fn a(#first) {} fn b(&self) { self.c } }),
        );
        assert_contains(&output, quote!(impl __PravelCheck for A));
        assert!(!output.to_string().contains("struct"));
    }
}

/// SF-R9: an inherent block without a constructor gets its receivers and the check, and creates nothing.
#[test]
fn helper_block() {
    let output = injectable(quote!(
        impl<T: Row> A<T> {
            fn a() {
                self.b
            }
            fn c() {}
        }
    ));
    assert!(messages(output.clone()).is_empty());
    assert_contains(
        &output,
        quote!(
            impl<T: Row> A<T> {
                fn a(&self) {
                    self.b
                }
                fn c() {}
            }
        ),
    );
    assert_contains(&output, quote!(impl<T: Row> __PravelCheck<T> for A<T>));
    assert!(!output.to_string().contains("impl < T : Row > :: pravel"));
}

/// EC-R1, EC-R5: without a constructor, an empty class stands behind a glob import, with the documentation and the
/// attributes of the block.
#[test]
fn hidden_class() {
    let output = injectable(quote!(
        /// Lets in.
        #[cfg(test)]
        impl CanActivate for A {
            fn a() {}
        }
    ));
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(#[cfg(test)] #[allow(non_snake_case)] mod __pravel_no_constructor_A_CanActivate_),
        quote!(
            #[doc = r" Lets in."]
            pub struct A {}
        ),
        quote!(::pravel::Injectable for A),
        quote!(
            pub use __pravel_no_constructor_A_CanActivate_
        ),
        // The block keeps its own.
        quote!(#[doc = r" Lets in."] #[cfg(test)] impl CanActivate for A),
    ] {
        assert_contains(&output, part);
    }
}

/// EC-R1: two blocks of one class have modules of different names, whatever they differ in, and a block always has the
/// same name.
#[test]
fn hidden_class_names() {
    let name = |block: &TokenStream| {
        let output = injectable(block.clone()).to_string();
        let mut words = output.split(' ').skip_while(|word| *word != "mod");
        words.nth(1).unwrap().to_owned()
    };
    let blocks = [
        quote!(impl PipeTransform<u8> for A {}),
        quote!(impl PipeTransform<i8> for A {}),
        quote!(impl A { fn a() {} }),
        quote!(impl A { #[cfg(unix)] fn a() {} }),
        quote!(impl A { const B: u8 = 1; }),
        quote!(impl A { const C: u8 = 1; }),
        quote!(impl A { items!(b); }),
        quote!(impl A { items!(c); }),
        quote!(impl A {}),
    ];
    let names: Vec<_> = blocks.iter().map(name).collect();
    assert_eq!(names, blocks.iter().map(name).collect::<Vec<_>>());
    for (index, one) in names.iter().enumerate() {
        assert!(one.starts_with("__pravel_no_constructor_A_"), "{one}");
        assert!(
            !names.iter().skip(index + 1).any(|other| other == one),
            "{one}"
        );
    }
    assert!(names.first().unwrap().contains("_A_PipeTransform_"));
}

/// EC-R1 to EC-R3: a class with type arguments or a path, with fields, or with a hook is declared elsewhere.
#[test]
fn no_hidden_class() {
    for block in [
        quote!(impl A<u8> {}),
        quote!(impl a::A {}),
        quote!(impl A { fn a() { self.b; } }),
        quote!(impl OnModuleInit for A {}),
        quote!(impl pravel::OnApplicationShutdown for A {}),
        quote!(impl A { fn new() -> Self {} }),
        quote!(impl A { fn constructor(); }),
    ] {
        let output = injectable(block.clone()).to_string();
        assert!(!output.contains("no_constructor"), "{block}");
    }
}
