//! Unit tests of `#[module]` on token streams.

use proc_macro2::TokenStream;
use quote::quote;

use crate::testing::{assert_contains, assert_errors, messages};

/// Expands `#[module]` without the feature `global`.
fn expand(arguments: TokenStream, item: TokenStream) -> TokenStream {
    super::expand(arguments, item, false)
}

/// Expands `#[module(..)]` on an empty struct.
fn module(arguments: TokenStream) -> TokenStream {
    expand(
        arguments,
        quote!(
            pub struct CatsModule;
        ),
    )
}

/// A module that only imports others keeps its struct and needs no scope.
#[test]
fn imports_only() {
    let output = module(quote!(imports = [A, B]));
    assert_contains(
        &output,
        quote!(
            pub struct CatsModule;
        ),
    );
    assert_contains(
        &output,
        quote!(
            type Imports = (::std::sync::Arc<A>, ::std::sync::Arc<B>);
        ),
    );
    assert!(!output.to_string().contains("__PravelCatsModuleScope"));
}

/// Every form of provider gets its place in the scope and is created through a cell of its token. All but aliases get
/// a field.
#[test]
fn providers() {
    let output = module(quote!(providers = [
        CatsService,
        { provide: dyn Clock, use_class: SystemClock },
        { provide: Config, use_value: Config::read()? },
        { provide: Pool, use_factory: connect, inject: [Config] },
        { provide: dyn Time, use_existing: SystemClock },
    ]));
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(__pravel_cats_service: ::std::sync::Arc<CatsService>),
        quote!(__pravel_system_clock_class: ::std::option::Option<::std::sync::Arc<SystemClock>>),
        quote!(__pravel_system_clock: ::pravel::ProviderCell<dyn Clock>),
        quote!(__pravel_system_clock_class: ::std::sync::OnceLock<::std::sync::Arc<SystemClock>>),
        quote!(__pravel_time: ::pravel::ProviderCell<dyn Time>),
        quote!(let _ = __PravelCatsModuleScope::__pravel_time(&__pravel_scope).await?;),
        quote!(__pravel_config: ::std::sync::Arc<Config>),
        quote!(__pravel_pool: ::std::sync::Arc<Pool>),
        quote!(__pravel_cats_service: ::pravel::ProviderCell<CatsService>),
        quote!(impl ::pravel::Resolve<dyn Clock, ::pravel::Own> for __PravelCatsModuleScope),
        quote!(let __pravel_create = async {
            let __pravel_value: ::std::sync::Arc<Config> = ::std::sync::Arc::new(Config::read()?);
            ::std::result::Result::Ok(__pravel_value)
        };),
        quote!(let __pravel_config: ::std::sync::Arc<Config> =
            ::pravel::ProviderCell::get_or_init(&::pravel::ProviderCell::new(), __pravel_create).await?;),
        quote!(finish_factory::<Pool, _>(__pravel_factory(__pravel_inject_0)).await),
        quote!(<Self as ::pravel::Resolve<SystemClock, _>>::resolve(self).await?),
    ] {
        assert_contains(&output, part);
    }
    let output = output.to_string();
    // The hooks have a field of their own.
    assert!(!output.contains("__pravel_system_clock : :: std :: sync :: Arc"));
    assert!(!output.contains("__pravel_time : :: std :: sync :: Arc"));
    // Only a class behind another token is kept apart.
    assert!(!output.contains("__pravel_cats_service_class"));
}

/// Global components are registered in the order of the list.
#[test]
fn global_components() {
    let output = module(quote!(providers = [
        { provide: APP_GUARD, use_value: Limit::new(5) },
        { provide: APP_PIPE, use_class: Trim },
    ]));
    let output = output.to_string();
    let guard = output.find("app_guard (__pravel_module , __pravel_app_guard_0)");
    let pipe = output.find("app_pipe (__pravel_module ,");
    assert!(guard.is_some() && guard < pipe, "{output}");
}

/// U7 to U13: every misuse has its message.
#[test]
fn misuse() {
    let shape = "`#[module]` needs a struct that is empty";
    let needs = "a custom provider needs `provide` and exactly one of";
    let too_many = (0..17).map(|index| quote::format_ident!("M{index}"));
    assert_errors([
        (
            expand(
                quote!(),
                quote!(
                    enum A {}
                ),
            ),
            shape,
        ),
        (
            expand(
                quote!(),
                quote!(
                    struct A(B);
                ),
            ),
            shape,
        ),
        (
            expand(
                quote!(),
                quote!(
                    struct A<T: 'static>(T);
                ),
            ),
            shape,
        ),
        (
            expand(
                quote!(),
                quote!(
                    struct A<'a>;
                ),
            ),
            "a module cannot have lifetime parameters",
        ),
        (
            expand(
                quote!(),
                quote!(
                    struct A<T: 'static, const N: usize>;
                ),
            ),
            "const parameters are not supported on a module",
        ),
        (
            expand(
                quote!(),
                quote!(
                    struct A<#[cfg(test)] T: 'static>;
                ),
            ),
            "`#[cfg]` is not supported on a type parameter",
        ),
        (
            expand(
                quote!(),
                quote!(
                    struct A<T>;
                ),
            ),
            "a module lives for the whole application, so `T` must too. Write `T: 'static`",
        ),
        (
            module(quote!(provider = [A])),
            "unknown key `provider`; expected `imports`",
        ),
        (
            module(quote!(imports = [], imports = [])),
            "`imports` is given twice",
        ),
        (module(quote!(imports: [A])), "write `imports = [..]`"),
        (
            module(quote!(imports = [{ provide: A }])),
            "only `providers` takes",
        ),
        (
            module(quote!(exports = [A<B>, A<B>])),
            "`A<B>` is listed twice",
        ),
        (
            module(quote!(providers = [A, { provide: A, use_value: a }])),
            "`A` is listed twice",
        ),
        (
            module(quote!(providers = [{ provide: "CONFIG", use_value: a }])),
            "a token is a type, and `\"CONFIG\"` is a value",
        ),
        (
            module(quote!(exports = ["CONFIG"])),
            "a token is a type, and `\"CONFIG\"` is a value",
        ),
        (
            module(quote!(
                providers = [
                    #[cfg(test)]
                    A
                ]
            )),
            "`#[cfg]` is not supported inside `#[module]`. For a conditional entry",
        ),
        (
            module(quote!(
                #[cfg(test)]
                providers = [A]
            )),
            "`#[cfg]` is not supported inside `#[module]`. For a conditional entry",
        ),
        (
            module(quote!(providers = [5])),
            "a token is a type, and `5` is a value",
        ),
        (
            module(quote!(imports = ["cats"])),
            "`imports` lists the types of modules, and `\"cats\"` is a value",
        ),
        (
            module(quote!(controllers = ["cats"])),
            "`controllers` lists the types of controllers, and `\"cats\"` is a value",
        ),
        (
            module(quote!(
                providers = [
                    #[doc = "Text."]
                    A
                ]
            )),
            "a doc comment is not supported inside `#[module]`",
        ),
        (
            module(quote!(
                imports = [
                    #[allow(unused)]
                    A
                ]
            )),
            "`#[allow]` is not supported inside `#[module]`. Remove it",
        ),
        (module(quote!(providers = [{ use_class: A }])), needs),
        (module(quote!(providers = [{ provide: A }])), needs),
        (
            module(quote!(providers = [{ provide: A, use_class: B, use_value: b }])),
            needs,
        ),
        (
            module(quote!(providers = [{ provide: A, useClass: B }])),
            "unknown key `useClass`: a",
        ),
        (
            module(quote!(providers = [{ provide: A, use_class: B, inject: [C] }])),
            "`inject` belongs to `use_factory`",
        ),
        (
            module(quote!(providers = [{ provide: APP_GUARD, use_factory: f }])),
            "`APP_GUARD` cannot use a factory",
        ),
        (
            module(quote!(imports = [A], exports = [A])),
            "`A` is an imported module",
        ),
        (
            module(quote!(imports = [#(#too_many),*])),
            "a module can import at most 16",
        ),
    ]);
}

/// Raw names are used without `r#`, and the attributes of the module reach the generated items.
#[test]
fn raw_names_and_attributes() {
    let class = quote!(
        #[expect(deprecated)]
        #[doc = "Text."]
        struct r#mod {
            r#type: Arc<Clock>,
        }
    );
    let output = expand(quote!(providers = [Clock]), class);
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(#[allow(deprecated)] impl __PravelmodScope),
        quote!(#[allow(deprecated)] #[automatically_derived] impl ::pravel::Module for r#mod),
        quote!(r#type: __pravel_field_type),
    ] {
        assert_contains(&output, part);
    }
}

/// Errors in several lists are reported together, and the module can still be imported by others.
#[test]
fn errors_are_collected() {
    let output = module(quote!(
        imports = [A, A],
        providers = [{ provide: B }, { provide: C, use_class: D, use_value: e }],
        exports = [B],
    ));
    assert_eq!(messages(output.clone()).len(), 3);
    assert_contains(
        &output,
        quote!(
            pub struct CatsModule;
        ),
    );
    assert_contains(&output, quote!(impl ::pravel::Module for CatsModule));
    assert_contains(&output, quote!(impl ::pravel::Export<B> for CatsModule));
}

/// A generic module: every generated item has its parameters and conditions, and a hidden field uses them.
#[test]
fn generic_module() {
    let class = quote!(
        pub struct DbModule<O: Options, T: 'static = u8>
        where
            T: Send;
    );
    let lists = quote!(
        imports = [OptionsModule<O>],
        providers = [Database<O>, { provide: T, use_value: value() }],
        exports = [Database<O>],
    );
    let output = expand(lists, class);
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(pub struct DbModule<O: Options, T: 'static = u8> where T: Send),
        quote!(__pravel_marker: ::std::marker::PhantomData<(fn() -> O, fn() -> T)>),
        quote!(struct __PravelDbModuleScope<O: Options, T: 'static> where T: Send),
        quote!(impl<O: Options, T: 'static> __PravelDbModuleScope<O, T> where T: Send),
        quote!(+ 'static, O: Options, T: 'static,>
            ::pravel::Resolve<__PravelT, ::pravel::Import<0usize>> for __PravelDbModuleScope<O, T>
            where OptionsModule<O>: ::pravel::Export<__PravelT>, T: Send,),
        quote!(impl<O: Options, T: 'static> ::pravel::Resolve<Database<O>, ::pravel::Own>
            for __PravelDbModuleScope<O, T> where T: Send),
        quote!(impl<O: Options, T: 'static> ::pravel::Module for DbModule<O, T> where T: Send),
        quote!(impl<O: Options, T: 'static> ::pravel::Export<Database<O>> for DbModule<O, T> where T: Send),
        quote!(let __pravel_scope = __PravelDbModuleScope::<O, T>),
        quote!(= <OptionsModule<O> as ::pravel::ModuleDepth>::DEPTH + <__PravelDbModuleScope<O, T> as),
    ] {
        assert_contains(&output, part);
    }
    // A constant outside the module cannot name its parameters.
    assert!(!output.to_string().contains("const _"));
}

/// The depths of all providers but values are in the constant of the module, which is evaluated once.
#[test]
fn cycle_check() {
    let output = module(quote!(
        providers = [A, { provide: B, use_value: b }, { provide: C, use_existing: A }],
    ));
    assert_contains(
        &output,
        quote!(
            const IMPORT_CYCLE_CHECK: ::std::primitive::usize =
                <__PravelCatsModuleScope as ::pravel::Resolve<A, ::pravel::Own>>::DEPTH
                    + <__PravelCatsModuleScope as ::pravel::Resolve<C, ::pravel::Own>>::DEPTH;
        ),
    );
    assert_eq!(output.to_string().matches("const _").count(), 1);
}

/// A generic module with an error still is a module, so that rustc adds nothing to the error.
#[test]
fn generic_module_with_error() {
    let output = expand(
        quote!(imports = [A, A]),
        quote!(
            struct M<O: Options>;
        ),
    );
    assert_eq!(messages(output.clone()).len(), 1);
    assert_contains(&output, quote!(PhantomData<(fn() -> O,)>));
    assert_contains(&output, quote!(::pravel::Module for M<O>));
}

/// MW7: a binding becomes one chain of calls in `configure`, and a class is resolved once.
#[test]
fn middleware() {
    let output = module(quote!(
        providers = [Logger],
        middleware = [
            {
                apply: [Logger, Limit::new(5)],
                exclude: [RouteInfo::new(Method::GET, "cats/health"), "x"],
                for_routes: [Cats, "dogs", { PATH }],
            },
            { apply: [Logger], for_routes: [cats::Cats<A>] },
        ],
    ));
    assert!(messages(output.clone()).is_empty());
    for part in [
        quote!(let __pravel_middleware_0 =
            <__PravelCatsModuleScope as ::pravel::Resolve<Logger, _>>::resolve(&__pravel_scope).await?;),
        quote!(::pravel::ModuleBuilder::apply(__pravel_module, ::std::clone::Clone::clone(&self.__pravel_middleware_0))
            .apply(Limit::new(5))
            .exclude(RouteInfo::new(Method::GET, "cats/health"))
            .exclude("x")
            .for_controller::<Cats>()
            .for_routes([
                ::std::convert::Into::<::pravel::RouteInfo>::into("dogs"),
                ::std::convert::Into::<::pravel::RouteInfo>::into(PATH)
            ]);),
        quote!(::pravel::ModuleBuilder::apply(__pravel_module, ::std::clone::Clone::clone(&self.__pravel_middleware_0))
            .for_controller::<cats::Cats<A> >();),
    ] {
        assert_contains(&output, part);
    }
    assert!(!output.to_string().contains("__pravel_middleware_1"));
}

/// MW-X3 and MW-X4: every misuse of a binding has its message.
#[test]
fn middleware_misuse() {
    let bind = |binding: TokenStream| module(quote!(middleware = [#binding]));
    assert_errors([
        (
            bind(quote!({ apply: [A], exclude: [Cats], for_routes: ["a"] })),
            "`exclude` takes paths and `RouteInfo` values, such as `\"cats/health\"`; NestJS does not exclude controllers",
        ),
        (
            bind(quote!({ apply: [A], routes: ["a"] })),
            "unknown key `routes`; expected `apply`, `exclude` or `for_routes`",
        ),
        (bind(quote!({ apply: [A] })), "a binding needs `for_routes`"),
        (
            bind(quote!({ apply: [], for_routes: ["a"] })),
            "a binding needs `apply`",
        ),
        (
            bind(quote!({ apply: [A], apply: [B], for_routes: ["a"] })),
            "`apply` is given twice. Put all entries in one list",
        ),
        (
            bind(quote!(LoggerMiddleware)),
            "`middleware` lists bindings, such as `{ apply:",
        ),
        (
            bind(quote!({ #[cfg(test)] apply: [A], for_routes: ["a"] })),
            "`#[cfg]` is not supported inside `#[module]`",
        ),
    ]);
}

/// A block of a module gives its hooks and `&self`, and no module.
#[test]
fn block() {
    let output = expand(
        quote!(),
        quote!(
            impl AppModule {
                async fn on_module_init() -> Result<()> {
                    self.check()
                }
                fn check() -> Result<()> {
                    self.x
                }
            }
        ),
    );
    assert!(messages(output.clone()).is_empty(), "{output}");
    let output = output.to_string();
    assert!(output.starts_with("impl AppModule { fn check (& self)"));
    assert!(output.contains("impl :: pravel :: OnModuleInit for AppModule"));
}

/// GL1 and GL5: what the feature and `#[global]` add, and that nothing changes without the feature.
#[test]
fn globals() {
    let class = quote!(
        #[global]
        pub(crate) struct A;
    );
    let lists = quote!(imports = [B], providers = [C], exports = [C]);
    let output = super::expand(lists.clone(), class, true);
    assert!(messages(output.clone()).is_empty(), "{output}");
    assert_contains(
        &output,
        quote!(
            pub(crate) struct __PravelAGlobal;
        ),
    );
    assert_contains(
        &output,
        quote!(impl ::pravel::Global<__PravelAGlobal> for C { type Module = A; })
            .into_iter()
            .take(9)
            .collect(),
    );
    assert_contains(
        &output,
        quote!(__PravelT: ::pravel::Global<__PravelK, Module = B>),
    );
    let text = output.to_string();
    assert!(!text.contains("ViaGlobal") && !text.contains("impl :: pravel :: Export"));

    let class = quote!(
        pub struct A;
    );
    let output = super::expand(lists.clone(), class.clone(), true);
    assert_contains(&output, quote!(::pravel::ViaGlobal<__PravelK>));
    assert_contains(&output, quote!(impl ::pravel::Export<C> for A));
    let output = super::expand(lists, class, false).to_string();
    assert!(!output.contains("Global"));
}

/// GL-X1 to GL-X5: every misuse has its message, whatever the order of the attributes.
#[test]
fn misuse_of_global() {
    let lists = || quote!(exports = [C]);
    assert_errors([
        (
            super::expand(
                lists(),
                quote!(
                    #[global]
                    struct A;
                ),
                false,
            ),
            "`#[global]` needs the feature",
        ),
        (
            super::expand_global(
                &quote!(),
                quote!(
                    struct A;
                ),
            ),
            "`#[global]` goes on a struct",
        ),
        (
            super::expand(
                lists(),
                quote!(
                    #[global(a)]
                    struct A;
                ),
                true,
            ),
            "`#[global]` takes no arguments",
        ),
        (
            super::expand(
                lists(),
                quote!(
                    #[global]
                    #[pravel::global]
                    struct A;
                ),
                true,
            ),
            "`#[global]` is written twice",
        ),
        (
            super::expand(
                lists(),
                quote!(
                    #[global]
                    struct A<T: B>;
                ),
                true,
            ),
            "a global module has no type parameters",
        ),
        (
            super::expand(
                quote!(),
                quote!(
                    #[global]
                    struct A;
                ),
                true,
            ),
            "a global module shares its `exports`",
        ),
    ]);
    let output = super::expand_global(
        &quote!(),
        quote!(
            #[module(x)]
            #[allow(y)]
            struct A;
        ),
    );
    assert_eq!(
        output.to_string(),
        quote!(
            #[module(x)]
            #[allow(y)]
            #[global]
            struct A;
        )
        .to_string()
    );
}
