//! Unit tests of the lifecycle hooks in the block of a class.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::{ItemImpl, parse_quote};

use crate::{
    hooks::{has_hook, take_hooks},
    injectable::Scope,
    support::Errors,
    testing::assert_contains,
};

/// Takes the hooks out of a block without mistakes. Returns the block and the implementations.
fn take(mut block: ItemImpl) -> (TokenStream, TokenStream) {
    let mut errors = Errors::default();
    let hooks = take_hooks(&mut block, Scope::Singleton, &mut errors);
    assert!(errors.is_empty(), "{}", errors.to_compile_errors());
    (block.into_token_stream(), hooks)
}

/// HK1 to HK4: each hook leaves the block and implements its trait, with `&self`, the signal, its attributes and the
/// generics of the block. The other functions keep their order.
#[test]
fn expansion() {
    let (block, hooks) = take(parse_quote! {
        impl<T: Clone> Database<T> where T: Send {
            fn a() {}
            /// Connects.
            #[cfg(unix)]
            #[instrument]
            async fn on_module_init() -> Result<()> { self.connect().await }
            async fn on_application_bootstrap(&self) -> Result<()> { Ok(()) }
            fn on_module_destroy() -> impl Future<Output = Result<()>> { ready(Ok(())) }
            fn b() {}
            async fn before_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> { Ok(()) }
            async fn on_application_shutdown() -> Result<()> { Ok(()) }
        }
    });
    assert!(
        block.to_string().ends_with("{ fn a () { } fn b () { } }"),
        "{block}"
    );
    for (hook, method) in [
        (
            quote!(OnModuleInit),
            quote! {
                #[doc = r" Connects."]
                #[cfg(unix)]
                #[instrument]
                async fn on_module_init(&self) -> Result<()> { self.connect().await }
            },
        ),
        (
            quote!(OnApplicationBootstrap),
            quote!(
                async fn on_application_bootstrap(&self) -> Result<()> {
                    Ok(())
                }
            ),
        ),
        (
            quote!(OnModuleDestroy),
            quote!(
                fn on_module_destroy(&self) -> impl Future<Output = Result<()>> {
                    ready(Ok(()))
                }
            ),
        ),
        (
            quote!(BeforeApplicationShutdown),
            quote! {
                async fn before_application_shutdown(&self, signal: Option<ShutdownSignal>) -> Result<()> { Ok(()) }
            },
        ),
        (
            quote!(OnApplicationShutdown),
            quote! {
                async fn on_application_shutdown(&self, _: ::std::option::Option<::pravel::ShutdownSignal>)
                    -> Result<()> { Ok(()) }
            },
        ),
    ] {
        let expected =
            quote!(impl<T: Clone> ::pravel::#hook for Database<T> where T: Send { #method });
        assert_contains(&hooks, expected);
    }
    assert_contains(
        &hooks,
        quote!(#[cfg(unix)] impl<T: Clone> ::pravel::OnModuleInit),
    );
}

/// Section 4: the block of a hook keeps its own method, that of an enhancer gives all of them, and that of a foreign
/// trait none.
#[test]
fn trait_blocks() {
    let init = quote!(
        async fn on_module_init(&self) -> Result<()> {
            Ok(())
        }
    );
    let destroy = quote!(
        async fn on_module_destroy(&self) -> Result<()> {
            Ok(())
        }
    );
    let (block, hooks) = take(parse_quote!(impl pravel::OnModuleInit for A { #init #destroy }));
    assert_contains(&block, init.clone());
    assert!(!hooks.to_string().contains("OnModuleInit"));
    assert_contains(&hooks, destroy);
    let (block, hooks) = take(parse_quote!(impl Interceptor for A { #init }));
    assert_contains(&block, quote!(impl Interceptor for A {}));
    assert!(!hooks.is_empty());
    let (block, hooks) = take(parse_quote!(impl Clock for A { #init }));
    assert_contains(&block, init);
    assert!(hooks.is_empty());
}

/// A block has a hook when `take_hooks` finds one, or when it is the block of one.
#[test]
fn blocks_with_a_hook() {
    for (block, expected) in [
        (parse_quote!(impl A { async fn on_module_init() {} }), true),
        (
            parse_quote!(impl OnModuleInit for A { async fn on_module_init() {} }),
            true,
        ),
        (
            parse_quote!(impl Interceptor for A { async fn on_module_destroy() {} }),
            true,
        ),
        (
            parse_quote!(impl Clock for A { async fn on_module_init() {} }),
            false,
        ),
        (parse_quote!(impl A { async fn init() {} }), false),
    ] {
        let block: ItemImpl = block;
        assert_eq!(has_hook(&block), expected);
    }
}

/// HK11: a wrong hook is reported and leaves the block, and all of its mistakes are reported.
#[test]
fn mistakes() {
    let mut block: ItemImpl =
        parse_quote!(impl A { pub fn on_module_init(&mut self, a: u8) {} fn b() {} });
    let mut errors = Errors::default();
    let hooks = take_hooks(&mut block, Scope::Singleton, &mut errors);
    assert!(hooks.is_empty());
    assert_eq!(block.items.len(), 1);
    let messages = crate::testing::messages(errors.to_compile_errors());
    assert_eq!(messages.len(), 4, "{messages:?}");
}
