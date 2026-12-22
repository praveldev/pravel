//! User code whose names, traits or attributes could disturb the generated code.

#![deny(warnings)]
#![allow(non_upper_case_globals, non_camel_case_types)]

mod common;

use std::sync::Arc;

use common::{get, service};
use pravel::prelude::*;

/// Defines a trait that gives every type the methods, taking `self` by value like the most eager extension trait.
macro_rules! blanket {
    ($($method:ident),+ $(,)?) => {
        /// Extension trait for every type.
        trait Everything: Sized {
            $(
                /// Does nothing.
                #[allow(dead_code)]
                fn $method(self) {}
            )+
        }
        impl<T> Everything for T {}
    };
}

// The first 19 lines are the methods that generated code calls with method syntax; the unit test
// `method_calls` in `src/lib.rs` keeps them complete. The others were called that way before, or could be.
blanket!(
    apply,
    exclude,
    for_controller,
    for_routes,
    version,
    route,
    name,
    http_code,
    params,
    handler,
    to,
    pipe,
    set_metadata,
    use_guards,
    use_interceptors,
    use_pipes,
    use_filters,
    comment,
    types, //
    clone,
    create,
    get_or_init,
    controller,
    app_guard,
    app_interceptor,
    app_pipe,
    app_filter,
    resolve,
    resolve_from,
    export,
    into_result,
    inject,
    configure,
    routes,
    detect_on_module_init,
    detect_on_application_bootstrap,
    detect_on_module_destroy,
    detect_before_application_shutdown,
    detect_on_application_shutdown,
    detect_discover,
    discover,
    discovered,
    add,
    bind,
    on_module_init,
    on_application_bootstrap,
    on_module_destroy,
    before_application_shutdown,
    on_application_shutdown,
    register,
    into,
    boxed,
    cats_service,
);

/// Constants with the names of variables. In a pattern, a constant is compared instead of bound.
mod constants {
    /// Declares the constants.
    macro_rules! constants {
        ($($name:ident),+ $(,)?) => {$(
            /// A constant in lower case.
            #[allow(dead_code)]
            pub const $name: u8 = 0;
        )+};
    }
    constants!(
        builder,
        module,
        controller,
        probe,
        scope,
        enhancers,
        instance,
        shared,
        create,
        factory,
        arg_0,
        inject_0,
        import_0,
        middleware_0,
        export_0,
        field_clock,
        app_guard_0,
        this,
        cats_service,
        allow,
    );
}
#[allow(unused_imports)]
use constants::*;

/// Guard and pipe, whose name gives the variable `allow`.
#[injectable]
struct Allow;

impl CanActivate for Allow {
    /// Allows every call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

impl PipeTransform for Allow {
    type Output = serde_json::Value;

    /// Returns the value unchanged.
    async fn transform(
        &self,
        value: serde_json::Value,
        _metadata: &pravel::ArgumentMetadata,
    ) -> Result<serde_json::Value> {
        Ok(value)
    }
}

/// Declares classes without fields.
macro_rules! classes {
    ($($name:ident),+ $(,)?) => {$(
        /// A provider whose name resembles a generated one.
        #[injectable]
        struct $name;
    )+};
}
classes!(
    Builder,
    Module_,
    Scope,
    Enhancers,
    Clock,
    FieldClock,
    FieldType,
    HomeInjectables,
    HomeRegister,
    Import0,
    Import_0,
    Export0,
    Export_0,
    AppGuard0,
    AppGuard_0,
    r#Self_,
    r#type,
    ClockRegister,
    Probe,
    Instance,
    Controller_,
    This,
);

/// Service with one dependency.
struct CatsService {
    clock: Arc<Clock>,
}

#[injectable]
impl CatsService {
    /// Creates the service.
    fn new(clock: Arc<Clock>) -> Self {
        Self { clock }
    }
}

/// Controller with one route of every form of argument.
struct Home {
    service: Arc<CatsService>,
}

#[controller]
#[use_guards(Allow)]
impl Home {
    /// Creates the controller.
    fn new(service: Arc<CatsService>) -> Self {
        Self { service }
    }

    /// Returns a plain value.
    #[get(":id")]
    #[http_code(StatusCode::OK)]
    #[set_metadata(LEVEL, 1)]
    fn r#type(
        &self,
        #[param("id", ParseIntPipe)] id: i64,
        #[query("n", Allow)] n: serde_json::Value,
    ) -> String {
        let count = Arc::strong_count(&self.service.clock);
        format!("{id} {n} {}", count > 0)
    }

    /// Returns a result.
    #[get]
    async fn index(&self, #[query("x")] x: Option<u8>) -> Result<u8> {
        Ok(x.unwrap_or(1))
    }
}

/// Metadata of the route.
static LEVEL: MetadataKey<u8> = MetadataKey::new("level");

/// Module named like the generic parameter of an import.
#[module(providers = [Clock], exports = [Clock])]
struct T;

/// Module with a raw name and a raw field.
#[module(imports = [T], providers = [r#type], exports = [Clock])]
struct r#mod {
    /// Field with a raw name.
    r#type: Arc<r#type>,
}

/// A function for the factory.
async fn make(_clock: Arc<Clock>) -> Result<u32> {
    Ok(3)
}

/// Trait for a value.
trait Marker: Send + Sync {}
impl Marker for u16 {}

/// Module with every provider whose name could clash.
#[module(
    imports = [r#mod],
    controllers = [Home],
    providers = [
        Builder, Module_, Scope, Enhancers, FieldClock, FieldType, HomeInjectables, HomeRegister,
        Import0, Import_0, Export0, Export_0, AppGuard0, AppGuard_0, Self_, ClockRegister, Probe,
        Instance, Controller_, This, CatsService,
        { provide: APP_GUARD, use_class: Allow },
        { provide: APP_GUARD, use_value: Allow },
        { provide: APP_PIPE, use_existing: Pass },
        { provide: u32, use_factory: make, inject: [Clock] },
        { provide: dyn Marker, use_value: 5 },
        Pass,
    ],
    exports = [Export0, Export_0, CatsService],
)]
struct Root {
    /// Next to the provider `FieldClock`.
    clock: Arc<Clock>,
    /// Next to the provider `CatsService`.
    cats_service: Arc<CatsService>,
}

/// Global pipe.
#[injectable]
struct Pass;

impl PipeTransform for Pass {
    type Output = serde_json::Value;

    /// Returns the value unchanged.
    async fn transform(
        &self,
        value: serde_json::Value,
        _metadata: &pravel::ArgumentMetadata,
    ) -> Result<serde_json::Value> {
        Ok(value)
    }
}

/// W6, W12, W14, K3: names, raw identifiers, constants and extension traits of the user do not reach generated code.
#[tokio::test]
async fn names_do_not_clash() {
    let service = service::<Root>().await;
    let answer = get(&service, "/4?n=2").await;
    assert_eq!(answer, (StatusCode::OK, "4 \"2\" true".to_owned()));
    assert_eq!(get(&service, "/").await, (StatusCode::OK, "1".to_owned()));

    let base = Arc::new(<T as Module>::create(()).await.unwrap());
    let raw = <r#mod as Module>::create((base,)).await.unwrap();
    let _: &r#type = &raw.r#type;
    let root = <Root as Module>::create((Arc::new(raw),)).await.unwrap();
    assert!(Arc::ptr_eq(&root.clock, &root.cats_service.clock));
}

/// Items marked as deprecated or with other lints. This file denies warnings, so it does not compile when the
/// generated code causes one.
mod deprecated {
    use super::*;

    /// Deprecated service.
    #[deprecated]
    #[injectable]
    pub struct OldService;

    /// Deprecated controller with a deprecated constructor and route.
    #[deprecated(note = "use another one")]
    pub struct OldController;

    #[allow(deprecated)]
    #[controller("old")]
    impl OldController {
        /// Creates the controller.
        #[deprecated]
        fn new() -> Self {
            Self
        }
    }

    /// Controller whose constructor and one route are deprecated.
    pub struct Mixed;

    #[controller("mixed")]
    impl Mixed {
        /// Creates the controller.
        #[deprecated]
        fn new() -> Self {
            Self
        }

        /// Deprecated route.
        #[deprecated]
        #[get]
        fn old(&self) -> u8 {
            1
        }

        /// Current route.
        #[get("new")]
        fn current(&self) -> u8 {
            2
        }

        /// Route that is deprecated under a condition that holds.
        #[cfg_attr(all(), deprecated)]
        #[get("conditional")]
        fn conditional(&self) -> u8 {
            3
        }
    }

    /// Deprecated module. It uses deprecated classes, which needs the user's attribute.
    #[deprecated]
    #[expect(deprecated)]
    #[module(controllers = [OldController, Mixed], providers = [OldService], exports = [OldService])]
    pub struct OldModule;

    /// The routes of deprecated items work.
    #[tokio::test]
    async fn deprecated_items() {
        #[allow(deprecated)]
        let service = service::<OldModule>().await;
        assert_eq!(get(&service, "/mixed").await.1, "1");
        assert_eq!(get(&service, "/mixed/new").await.1, "2");
        assert_eq!(get(&service, "/mixed/conditional").await.1, "3");
    }
}

/// Types of the user with the names of a type of pravel and of types that generated code needs from `std`.
mod own_types {
    use std::sync::Arc;

    use pravel::{Factory, controller, injectable, module};

    /// A telescope, not the `Reflector` of pravel.
    #[injectable]
    pub struct Reflector;

    /// Hides the trait of `std`.
    #[injectable]
    pub struct Sized;

    /// Hides the primitive type.
    #[injectable]
    pub struct usize;

    /// Takes the user's own class.
    pub struct Telescope {
        reflector: Arc<Reflector>,
    }

    #[injectable]
    impl Telescope {
        /// Creates the telescope.
        fn new(reflector: Arc<Reflector>) -> Self {
            Self { reflector }
        }
    }

    /// Controller without routes.
    #[injectable]
    pub struct Home;

    #[controller]
    impl Home {}

    /// Exports the classes.
    #[module(providers = [Reflector, Sized, usize], exports = [Reflector, Sized])]
    pub struct OpticsModule;

    /// Uses them.
    #[module(imports = [OpticsModule], controllers = [Home], providers = [Telescope], exports = [Telescope])]
    pub struct SkyModule {
        reflector: Arc<Reflector>,
        sized: Arc<Sized>,
    }

    /// G3-h: the user's types are injected, and do not disturb the generated code.
    #[tokio::test]
    async fn own_types_are_ordinary() {
        let app = Factory::create::<SkyModule>().await.unwrap();
        let telescope = app.get::<Telescope>();
        assert!(Arc::strong_count(&telescope.reflector) > 1);
        let _fields = |module: &SkyModule| (module.reflector.clone(), module.sized.clone());
    }
}

/// G3-g: a pipe class with the name of a generated argument, on two arguments of one route.
mod argument_names {
    use super::*;

    /// Pipe that returns the value unchanged.
    #[injectable]
    pub struct Arg_0;

    impl PipeTransform for Arg_0 {
        type Output = serde_json::Value;

        /// Returns the value unchanged.
        async fn transform(
            &self,
            value: serde_json::Value,
            _metadata: &pravel::ArgumentMetadata,
        ) -> Result<serde_json::Value> {
            Ok(value)
        }
    }

    /// Controller with one route.
    #[injectable]
    pub struct Home;

    #[controller]
    impl Home {
        /// Returns both arguments.
        #[get]
        fn index(
            &self,
            #[query("a", Arg_0)] a: serde_json::Value,
            #[query("b", Arg_0)] b: serde_json::Value,
        ) -> String {
            format!("{a} {b}")
        }
    }

    /// Lists the controller.
    #[module(controllers = [Home])]
    pub struct HomeModule;

    /// Each argument gets its own value.
    #[tokio::test]
    async fn arguments_keep_their_values() {
        let service = service::<HomeModule>().await;
        assert_eq!(get(&service, "/?a=1&b=2").await.1, "\"1\" \"2\"");
    }
}

/// G3-i: names of fields next to constants and a function with names from generated code.
mod injected_fields {
    use super::*;

    /// Constant with the name of a generated variable.
    #[allow(dead_code)]
    pub const arg_0: u8 = 0;
    /// Constant with the name of a field.
    #[allow(dead_code)]
    pub const scope: u8 = 0;
    /// Constant with the name of a field.
    #[allow(dead_code)]
    pub const instance: u8 = 0;

    /// Function with the name of one that generated code calls.
    #[allow(dead_code)]
    fn injected() {}

    /// Class with fields named like generated variables.
    #[injectable]
    struct Fields {
        instance: Arc<Clock>,
        arg_0: Arc<CatsService>,
        scope: Arc<Clock>,
    }

    /// Lists the class.
    #[module(providers = [Clock, CatsService, Fields], exports = [Clock, CatsService, Fields])]
    struct FieldsModule;

    /// Every field gets the provider of its type.
    #[tokio::test]
    async fn fields_get_their_values() {
        let app = Factory::create::<FieldsModule>().await.unwrap();
        let (fields, clock) = (app.get::<Fields>(), app.get::<Clock>());
        assert!(Arc::ptr_eq(&fields.instance, &clock));
        assert!(Arc::ptr_eq(&fields.scope, &clock));
        assert!(Arc::ptr_eq(&fields.arg_0, &app.get::<CatsService>()));
    }
}

/// G4-g: injected fields that are deprecated, or whose class is. This file denies warnings.
mod deprecated_fields {
    use super::*;

    /// Deprecated class.
    #[deprecated]
    #[injectable]
    struct OldClock;

    /// Class with a deprecated field.
    #[injectable]
    struct OldField {
        /// The deprecated field.
        #[deprecated]
        clock: Arc<Clock>,
        /// Another field.
        service: Arc<CatsService>,
    }

    /// Class with a field of a deprecated class.
    #[injectable]
    struct OldType {
        /// The field.
        #[allow(deprecated)]
        clock: Arc<OldClock>,
        /// Another field.
        service: Arc<CatsService>,
    }

    /// Class whose attribute stands on the struct.
    #[allow(deprecated)]
    #[injectable]
    struct OldTuple(Arc<OldClock>);

    /// Lists the classes.
    #[allow(deprecated)]
    #[module(providers = [Clock, CatsService, OldClock, OldField, OldType, OldTuple],
 exports = [OldField, OldType, OldTuple])]
    struct OldFieldsModule;

    /// The classes are created, with one instance of each dependency.
    #[allow(deprecated)]
    #[tokio::test]
    async fn deprecated_fields_are_injected() {
        let app = Factory::create::<OldFieldsModule>().await.unwrap();
        let (field, class) = (app.get::<OldField>(), app.get::<OldType>());
        assert!(Arc::ptr_eq(&field.clock, &field.service.clock));
        assert!(Arc::ptr_eq(&field.service, &class.service));
        assert!(Arc::ptr_eq(&class.clock, &app.get::<OldTuple>().0));
    }
}

/// G6-b: `#[allow(deprecated)]` of the user reaches the generated code that names the same types. This file denies
/// warnings, so every module here fails to compile without it.
mod allowed_uses {
    use super::*;

    /// Deprecated provider, guard and pipe.
    #[deprecated]
    #[injectable]
    pub struct Old;

    #[allow(deprecated)]
    impl CanActivate for Old {
        /// Lets everyone in.
        async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
            Ok(true)
        }
    }

    #[allow(deprecated)]
    impl PipeTransform<serde_json::Value> for Old {
        type Output = serde_json::Value;

        /// Returns the value.
        async fn transform(
            &self,
            value: serde_json::Value,
            _: &ArgumentMetadata,
        ) -> Result<serde_json::Value> {
            Ok(value)
        }
    }

    /// Module that exports the deprecated provider.
    #[allow(deprecated)]
    #[module(providers = [Old], exports = [Old])]
    pub struct OldModule;

    /// The parameters of `new`, in a class and in a controller.
    mod constructor {
        use super::*;

        /// Class whose constructor takes a deprecated type.
        pub struct Service;

        #[injectable]
        impl Service {
            /// Creates the class.
            #[allow(deprecated)]
            fn new(_old: Arc<Old>) -> Self {
                Self
            }
        }

        /// Controller whose constructor takes a deprecated type.
        pub struct Home;

        #[controller("constructor")]
        impl Home {
            /// Creates the controller.
            #[allow(deprecated)]
            fn new(_old: Arc<Old>, _service: Arc<Service>) -> Self {
                Self
            }

            /// Answers.
            #[get]
            fn index(&self) -> u8 {
                1
            }
        }

        /// Lists the classes.
        #[module(imports = [OldModule], controllers = [Home], providers = [Service])]
        pub struct Root;
    }

    /// The enhancers named on a route.
    mod route {
        use super::*;

        /// Controller with a deprecated guard on one route.
        #[injectable]
        pub struct Home;

        #[controller("route")]
        impl Home {
            /// Answers behind the guard.
            #[get]
            #[allow(deprecated)]
            #[use_guards(Old)]
            fn index(&self) -> u8 {
                2
            }
        }

        /// Lists the controller.
        #[module(controllers = [Home])]
        pub struct Root;
    }

    /// The pipes named on a parameter.
    mod parameter {
        use super::*;

        /// Controller with a deprecated pipe on one parameter.
        #[injectable]
        pub struct Home;

        #[controller("parameter")]
        impl Home {
            /// Returns the parameter.
            #[get]
            fn index(
                &self,
                #[allow(deprecated)]
                #[query("n", Old)]
                n: serde_json::Value,
            ) -> serde_json::Value {
                n
            }
        }

        /// Lists the controller.
        #[module(controllers = [Home])]
        pub struct Root;
    }

    /// The fields of a module.
    mod module_field {
        use super::*;

        /// Module with a deprecated field and a field of a deprecated type.
        #[module(imports = [OldModule], providers = [Clock])]
        pub struct Root {
            /// Deprecated field.
            #[deprecated]
            pub clock: Arc<Clock>,
            /// Field of a deprecated type.
            #[allow(deprecated)]
            pub old: Arc<Old>,
            /// Field that a condition leaves out.
            #[cfg_attr(all(), cfg(any()))]
            pub absent: Arc<Missing>,
        }
    }

    /// The routes work.
    #[tokio::test]
    async fn allowed_uses_work() {
        let constructor = service::<constructor::Root>().await;
        assert_eq!(get(&constructor, "/constructor").await.1, "1");
        let route = service::<route::Root>().await;
        assert_eq!(get(&route, "/route").await.1, "2");
        let parameter = service::<parameter::Root>().await;
        assert_eq!(get(&parameter, "/parameter?n=x").await.1, "x");
    }

    /// The fields of the module hold the providers.
    #[allow(deprecated)]
    #[tokio::test]
    async fn module_fields_are_injected() {
        let old = Arc::new(<OldModule as Module>::create(()).await.unwrap());
        let root = <module_field::Root as Module>::create((Clone::clone(&old),))
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&root.old, &Export::<Old>::export(&*old)));
        assert_eq!(Arc::strong_count(&root.clock), 2);
    }
}
