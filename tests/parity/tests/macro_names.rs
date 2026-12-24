//! Names of the user that resemble generated ones, or that hide names of the standard library: rule G3.
//!
//! Most of the check is that this file compiles. Clashes that do not compile are doctests in `src/name_clashes.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pravel_parity::*;

/// Classes that hide the names generated code could rely on.
mod shadowed {
    use std::sync::Arc as Shared;

    use pravel::{controller, injectable, module};

    /// Defines classes without fields.
    macro_rules! hide {
        ($($name:ident)+) => {$(
            /// Hides a name of the standard library or of pravel.
            #[allow(dead_code)]
            pub struct $name;
        )+};
    }
    hide!(Box Option Result Ok Err Some None Send Sync Vec String From Into Default Clone Fn);
    hide!(Own Import Injectable Module Controller Resolve Export ModuleBuilder HookProbe);

    /// Provider that hides `Arc`.
    #[injectable]
    pub struct Arc;

    /// Guard with an unusual but correct implementation.
    #[injectable]
    pub struct Guard;

    impl pravel::CanActivate for Guard {
        /// Allows every request.
        async fn can_activate(&self, _: &pravel::ExecutionContext) -> pravel::Result<bool> {
            std::result::Result::Ok(true)
        }
    }

    /// Controller whose constructor needs the provider `Arc`.
    pub struct Hidden(Shared<Arc>);

    #[controller("hidden")]
    #[use_guards(Guard)]
    impl Hidden {
        /// Creates the controller.
        fn new(arc: Shared<Arc>) -> Self {
            Self(arc)
        }

        /// Returns the argument.
        #[get(":id")]
        async fn index(&self, #[param("id")] id: i64) -> pravel::Result<i64> {
            let _ = &self.0;
            std::result::Result::Ok(id)
        }
    }

    /// Lists the classes.
    #[module(providers = [Arc, { provide: u8, use_value: 5 }], controllers = [Hidden], exports = [Arc])]
    pub struct HiddenModule;
}

/// G3-a: generated code works where the user hides the names of the standard library and of pravel.
#[tokio::test]
async fn g3_a_hidden_names() {
    let router = serve::<shadowed::HiddenModule>().await;
    let answer = call("GET", "/hidden/5").send(&router).await;
    assert_eq!(answer.plain(), (200, "5"));
}

/// Functions, parameters and classes named like generated variables and functions.
mod generated {
    use std::sync::Arc;

    use pravel::{Identity, Value};

    /// Defines functions returning 1.
    macro_rules! functions {
        ($($name:ident)+) => {$(
            /// Same name as a generated variable.
            fn $name() -> u8 {
                1
            }
        )+};
    }
    functions!(scope module enhancers instance import_0 create factory);

    /// Same name as a generated variable.
    fn builder() -> &'static str {
        "path"
    }

    /// Same name as a generated variable.
    fn arg_0() -> Identity {
        Identity
    }

    /// Defines providers.
    macro_rules! providers {
        ($($name:ident)+) => {$(
            /// Its snake case name is also generated.
            #[pravel::injectable]
            pub struct $name;
        )+};
    }
    providers!(Resolve Create Clone Instance This Probe Import0 Factory Shared Scope Module);

    /// Provider that needs some of the others.
    pub struct Query;

    #[pravel::injectable]
    impl Query {
        /// Creates the provider.
        fn new(_: Arc<Resolve>, _: Arc<Create>, _: Arc<Clone>, _: Arc<Shared>) -> Self {
            Self
        }
    }

    /// Its methods have the names of trait methods that generated code calls.
    #[pravel::injectable]
    pub struct Controller;

    #[pravel::controller("names")]
    impl Controller {
        /// Its parameters are named like generated ones, in the other order.
        #[get(builder())]
        fn routes(
            &self,
            #[query("a", { arg_0() })] arg_1: Value,
            #[query("b", Identity)] arg_0: Value,
            #[query("c", Identity)] controller: Value,
        ) -> String {
            format!("{arg_1} {arg_0} {controller}")
        }

        /// Same name as a function of `Controller`.
        #[get("configure")]
        fn configure(&self) -> u8 {
            scope() + module() + enhancers()
        }

        /// Same name as a function of `Injectable`.
        #[get("inject")]
        fn inject(&self) -> u8 {
            1
        }

        /// Same name as the conversion of return values.
        #[get("into_result")]
        #[allow(clippy::wrong_self_convention)]
        fn into_result(&self) -> u8 {
            1
        }
    }

    /// Its values call the functions.
    #[pravel::module(
        controllers = [Controller],
        providers = [
            Query, Resolve, Create, Clone, Instance, This, Probe, Import0, Factory, Shared, Scope, Module,
            {
                provide: u8,
                use_value: scope() + module() + enhancers() + instance() + import_0() + create() + factory(),
            },
        ],
        exports = [u8],
    )]
    pub struct GeneratedModule;
}

/// G3-b: expressions of the user see the user's functions, not the generated variables of the same name, and
/// parameters keep their order.
#[tokio::test]
async fn g3_b_generated_names() {
    let mut app = launch::<generated::GeneratedModule>().await;
    assert_eq!(*app.get::<u8>(), 7);
    let router = start(&mut app).await;
    for (path, body) in [
        ("/names/path?a=1&b=2&c=3", r#""1" "2" "3""#),
        ("/names/configure", "3"),
        ("/names/inject", "1"),
        ("/names/into_result", "1"),
    ] {
        let answer = call("GET", path).send(&router).await;
        assert_eq!(answer.plain(), (200, body), "{path}");
    }
}

/// A crate with its own `Result`.
mod own_result {
    use pravel::prelude::*;

    /// Error of the crate.
    pub struct Error;

    impl From<Error> for Exception {
        /// Answers 418.
        fn from(_: Error) -> Self {
            ImATeapotException::new("teapot").into()
        }
    }

    /// Hides the `Result` of the prelude of pravel.
    type Result<T, E = Error> = std::result::Result<T, E>;

    /// Provider created by a constructor with that `Result`.
    pub struct Service;

    #[injectable]
    impl Service {
        /// Creates the provider. Never fails.
        fn new() -> Result<Self> {
            Ok(Self)
        }
    }

    /// Controller whose route fails with that `Result`.
    #[injectable]
    pub struct Failing;

    #[controller("failing")]
    impl Failing {
        /// Always fails.
        #[get]
        async fn index(&self) -> Result<u8> {
            Err(Error)
        }
    }

    /// Lists both.
    #[module(controllers = [Failing], providers = [Service])]
    pub struct OwnResultModule;
}

/// G3-c: a `Result` alias of the user with another default error works in constructors and routes.
#[tokio::test]
async fn g3_c_own_result() {
    let router = serve::<own_result::OwnResultModule>().await;
    let answer = call("GET", "/failing").send(&router).await;
    assert_eq!(answer.status, 418);
}

/// Extension traits of the user for every type.
mod extensions {
    use pravel::prelude::*;

    /// Methods with the names of those that generated code calls on its builders and scopes. None of
    /// them is called: if one were, this file would not compile or the answer would be wrong.
    #[allow(dead_code)]
    pub trait Extension: Sized {
        /// Same name as a method of parameter sources.
        fn pipe(self) -> u8 {
            0
        }

        /// Same name as a method of `ControllerBuilder`.
        fn route(self) -> u8 {
            0
        }

        /// Same name as a method of `RouteBuilder`.
        fn handler(self) -> u8 {
            0
        }

        /// Same name as a method of `ProviderCell`.
        fn get_or_init(self) -> u8 {
            0
        }

        /// Same name as a method of `Resolve`.
        fn resolve(self) -> u8 {
            0
        }
    }

    impl<T> Extension for T {}

    /// Uses every builder.
    #[injectable]
    pub struct Extended;

    #[controller("extended")]
    impl Extended {
        /// Returns the parameter.
        #[get(":id")]
        fn index(&self, #[param("id", ParseIntPipe)] id: i64) -> Result<i64> {
            Ok(id + i64::from(id.pipe()))
        }
    }

    /// Lists the controller.
    #[module(controllers = [Extended], providers = [{ provide: u8, use_value: 1 }], exports = [u8])]
    pub struct ExtendedModule;
}

/// G3-d: traits in scope that give every type more methods do not affect generated calls.
#[tokio::test]
async fn g3_d_extension_traits() {
    let router = serve::<extensions::ExtendedModule>().await;
    let answer = call("GET", "/extended/5").send(&router).await;
    assert_eq!(answer.plain(), (200, "5"));
}

/// Defines a whole feature from the arguments of a macro of the user.
macro_rules! feature {
    ($module:ident, $controller:ident, $service:ty, $path:expr, $id:ident: $ty:ty) => {
        /// Controller of the feature.
        struct $controller(std::sync::Arc<$service>);

        #[pravel::controller($path)]
        impl $controller {
            /// Creates the controller.
            fn new(service: std::sync::Arc<$service>) -> Self {
                Self(service)
            }

            /// Returns the id with the length of the service.
            #[get(":id")]
            fn find_one(&self, #[param("id")] $id: $ty) -> $ty {
                $id + self.0.len() as $ty
            }
        }

        /// Module of the feature.
        #[pravel::module(
                            controllers = [$controller],
                            providers = [{ provide: $service, use_value: <$service>::from("abc") }],
                        )]
        struct $module;
    };
}

feature!(FeatureModule, FeatureController, String, concat!("fea", "ture"), id: i64);

/// G3-e: the macros accept items written by a `macro_rules!` of the user, whose fragments arrive in invisible groups.
#[tokio::test]
async fn g3_e_items_from_a_user_macro() {
    let router = serve::<FeatureModule>().await;
    let answer = call("GET", "/feature/5").send(&router).await;
    assert_eq!(answer.plain(), (200, "8"));
}

/// Extension traits with the methods and associated items that generated code calls by path.
mod by_path {
    use std::sync::Arc;

    use pravel::prelude::*;

    /// Gives every sized type methods that take `self` by value.
    trait Methods: Sized {
        /// Hides `Clone::clone`.
        #[allow(dead_code)]
        fn clone(&self) -> u8 {
            0
        }
        /// Hides `ModuleBuilder::on_module_init`.
        #[allow(dead_code)]
        fn on_module_init(self) {}
        /// Hides `ModuleBuilder::app_guard`.
        #[allow(dead_code)]
        fn app_guard(self) {}
        /// Hides `Module::configure`.
        #[allow(dead_code)]
        fn configure(self) {}
    }
    impl<T> Methods for T {}

    /// Gives every type functions without a receiver.
    trait Functions {
        /// Hides a constructor.
        #[allow(clippy::new_ret_no_self)]
        #[allow(dead_code)]
        fn new() -> u8 {
            0
        }
        /// Hides `Injectable::inject`.
        #[allow(dead_code)]
        fn inject() -> u8 {
            0
        }
        /// Hides `Module::create`.
        #[allow(dead_code)]
        fn create() -> u8 {
            0
        }
        /// Hides `Controller::routes`.
        #[allow(dead_code)]
        fn routes() -> u8 {
            0
        }
    }
    impl<T: ?Sized> Functions for T {}

    /// Global guard.
    #[injectable]
    pub struct Open;

    impl CanActivate for Open {
        /// Allows every request.
        async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
            Ok(true)
        }
    }

    /// Controller with routes named like those methods.
    pub struct Home;

    #[controller]
    #[use_guards(Open)]
    impl Home {
        /// Creates the controller.
        fn new(_: Arc<Open>) -> Self {
            Self
        }

        /// Returns a number.
        #[get]
        fn clone(&self) -> u8 {
            7
        }
    }

    /// Lists the classes.
    #[module(controllers = [Home], providers = [Open, { provide: APP_GUARD, use_class: Open }], exports = [Open])]
    pub struct PathModule;
}

/// G3-f: extension traits with the names of the functions that generated code calls by path.
#[tokio::test]
async fn g3_f_extension_traits_with_paths() {
    let router = serve::<by_path::PathModule>().await;
    assert_eq!(call("GET", "/").send(&router).await.text(), "7");
}

/// G3-j: raw names of the struct and of its fields, and names like the generated ones.
#[tokio::test]
#[allow(non_camel_case_types)]
async fn g3_j_names_of_injected_fields() {
    use std::sync::Arc;

    use pravel::prelude::{Module, injectable, module};

    /// Struct with a raw name.
    #[injectable]
    struct r#match;

    /// Named like the associated type. Two fields have the names of generated variables, in the other order.
    #[injectable]
    struct Dependencies {
        __pravel_arg_1: Arc<r#match>,
        __pravel_arg_0: Arc<Plain>,
        inject: Arc<Plain>,
        r#fn: Arc<r#match>,
    }

    /// Named like the variable of the first dependency.
    #[injectable]
    struct Arg_0(Arc<Dependencies>, Arc<Plain>);

    /// Its field has the name of pravel itself.
    #[injectable]
    struct Plain {
        pravel: Arc<r#match>,
    }

    /// Lists the classes.
    #[module(providers = [r#match, Dependencies, Arg_0, Plain])]
    struct NamesModule {
        root: Arc<Arg_0>,
        r#match: Arc<r#match>,
        plain: Arc<Plain>,
    }

    let module = NamesModule::create(()).await.unwrap();
    let Arg_0(dependencies, plain) = &*module.root;
    let plains = [plain, &dependencies.__pravel_arg_0, &dependencies.inject];
    assert!(plains.iter().all(|one| Arc::ptr_eq(one, &module.plain)));
    let raw = [
        &dependencies.__pravel_arg_1,
        &dependencies.r#fn,
        &plain.pravel,
    ];
    assert!(raw.iter().all(|one| Arc::ptr_eq(one, &module.r#match)));
}

/// G3-k: `#[injectable]` structs written by a `macro_rules!` of the user, with fields from the macro and its caller.
#[tokio::test]
async fn g3_k_structs_from_a_user_macro() {
    use std::sync::Arc;

    use pravel::prelude::{Module, injectable, module};

    /// Writes a struct with one more field than the caller names.
    macro_rules! with_base {
        ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty),* }) => {
            $(#[$meta])*
            #[injectable]
            struct $name {
                $($(#[$field_meta])* $field: $ty,)*
                base: Arc<Base>,
            }
        };
    }

    /// Writes a generic tuple struct.
    macro_rules! wrapper {
        ($name:ident<$parameter:ident: $bound:path>($($ty:ty),*)) => {
            /// Struct declared by `wrapper!`.
            #[injectable]
            struct $name<$parameter: $bound + Send + Sync + 'static>($($ty),*);
        };
    }

    /// Provider that all others share.
    #[injectable]
    struct Base;

    with_base!(
        /// Struct declared by `with_base!`.
        #[allow(dead_code)]
        Service {
            /// Documented field.
            #[deprecated]
            old: Arc<Base>,
            other: Arc<Base>
        }
    );
    wrapper!(Wrapper<T: Sized>(Arc<T>, Arc<Base>));

    /// Lists the classes.
    #[module(providers = [Wrapper<Service>, Service, Base])]
    struct WrittenModule {
        wrapper: Arc<Wrapper<Service>>,
        base: Arc<Base>,
    }

    let module = WrittenModule::create(()).await.unwrap();
    let Wrapper(service, base) = &*module.wrapper;
    let all = [base, &service.base, &service.other];
    assert!(all.iter().all(|one| Arc::ptr_eq(one, &module.base)));
}

/// G4-h: lint attributes on injected fields. Generated code causes no warning, and no `#[expect]` stays unfulfilled.
#[tokio::test]
#[deny(warnings)]
async fn g4_h_lint_attributes_on_fields() {
    use std::sync::Arc;

    use pravel::prelude::{Module, injectable, module};

    /// Provider without fields.
    #[injectable]
    struct Base;

    /// One field for each kind of attribute.
    #[injectable]
    struct Fields {
        #[expect(dead_code)]
        expected: Arc<Base>,
        #[expect(non_snake_case)]
        Named: Arc<Base>,
        #[cfg_attr(all(), allow(dead_code))]
        conditional: Arc<Base>,
        #[doc(alias = "base")]
        #[deny(dead_code)]
        denied: Arc<Base>,
    }

    /// The same on a tuple struct.
    #[injectable]
    struct Tuple(#[expect(dead_code)] Arc<Base>, Arc<Base>);

    /// Lists the classes.
    #[module(providers = [Fields, Tuple, Base])]
    struct LintModule {
        fields: Arc<Fields>,
        tuple: Arc<Tuple>,
    }

    let module = LintModule::create(()).await.unwrap();
    assert!(Arc::ptr_eq(&module.fields.Named, &module.fields.denied));
    assert!(Arc::ptr_eq(&module.fields.denied, &module.tuple.1));
}
