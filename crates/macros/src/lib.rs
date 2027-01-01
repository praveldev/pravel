//! Attribute macros of pravel: a syntax shell over its builders.
//!
//! Every macro writes what a user could write by hand; nothing is possible only through a macro. Use them through
//! the `pravel` crate, which re-exports them: the generated code refers to `::pravel`.

mod controller;
mod enhancer;
mod hooks;
#[cfg(test)]
mod hooks_tests;
mod injectable;
mod interface;
#[cfg(test)]
mod interface_tests;
mod main_function;
mod marker;
mod module;
mod receiver;
mod support;
#[cfg(test)]
mod testing;

use proc_macro::TokenStream;

/// Turns a struct into a module (`@Module()`).
///
/// ```
/// # use std::sync::Arc;
/// # use pravel::prelude::*;
/// # #[module(providers = [Database], exports = [Database])]
/// # struct DatabaseModule;
/// # #[injectable]
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # #[injectable]
/// # struct SystemClock;
/// # impl Clock for SystemClock {}
/// # #[injectable]
/// # struct CatsService;
/// # #[injectable]
/// # struct CatsController;
/// # #[controller("cats")]
/// # impl CatsController {}
/// #[module(
///     imports = [DatabaseModule],
///     controllers = [CatsController],
///     providers = [CatsService, { provide: dyn Clock, use_class: SystemClock }],
///     exports = [CatsService],
/// )]
/// struct CatsModule;
/// ```
///
/// Every key is optional. A custom provider has `provide` and one of `use_class`, `use_value`, `use_factory` (with an
/// optional `inject: [..]`) and `use_existing`. `provide` is a type, `dyn Trait`, `APP_GUARD`, `APP_INTERCEPTOR`,
/// `APP_PIPE` or `APP_FILTER`. Named fields of the struct are injected, like the constructor of a NestJS module.
///
/// `middleware` binds middleware to routes (`configure(consumer)`). `apply` lists classes that the module provides or
/// imports, and instances. `for_routes` lists controllers, and paths or `RouteInfo` values; `exclude`, which is
/// optional, lists only the latter. A name alone is a class, so a constant needs braces: `{ PATH }`.
///
/// ```
/// # use pravel::prelude::*;
/// # use pravel::{HttpResponse, Method};
/// # #[injectable]
/// # struct CatsController;
/// # #[controller("cats")]
/// # impl CatsController {}
/// # #[injectable]
/// # struct LoggerMiddleware;
/// # impl Middleware for LoggerMiddleware {
/// #     async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> { Ok(next.run().await) }
/// # }
/// #[module(
///     controllers = [CatsController],
///     providers = [LoggerMiddleware],
///     middleware = [{
///         apply: [LoggerMiddleware],
///         exclude: [RouteInfo::new(Method::GET, "cats/health")],
///         for_routes: [CatsController, "dogs"],
///     }],
/// )]
/// struct AppModule;
/// ```
///
/// The struct may have type parameters, for a module that the application configures (`forRoot`). They need the bound
/// `'static`, or a trait that requires it. Each set of arguments is a module of its own:
///
/// ```
/// # use std::marker::PhantomData;
/// # use pravel::{ModuleOptions, OptionsModule, prelude::*};
/// # struct DbConfig { url: String }
/// #[injectable]
/// struct Database<O: ModuleOptions<Options = DbConfig>> {
///     config: Arc<DbConfig>,
///     marker: PhantomData<fn() -> O>,
/// }
///
/// #[module(imports = [OptionsModule<O>], providers = [Database<O>], exports = [Database<O>])]
/// struct DbModule<O: ModuleOptions<Options = DbConfig>>;
///
/// struct MainDb;
///
/// impl ModuleOptions for MainDb {
///     type Options = DbConfig;
///     type Imports = ();
///
///     async fn create((): ()) -> Result<DbConfig> {
///         Ok(DbConfig { url: "postgres://localhost/main".into() })
///     }
/// }
///
/// #[module(imports = [DbModule<MainDb>])]
/// struct AppModule;
/// ```
///
/// A lifecycle hook of the module itself is a method in a further block, with `#[module]` alone above it:
///
/// ```
/// # use pravel::prelude::*;
/// # #[module]
/// # struct AppModule;
/// #[module]
/// impl AppModule {
///     async fn on_module_init() -> Result<()> {
///         println!("ready");
///         Ok(())
///     }
/// }
/// ```
///
/// In a generic module, the implementation of a lifecycle hook must not have bounds beyond those of the module. The
/// hook of such a provider, for example `impl OnModuleInit for Database<MainDb>`, is **skipped without an error**.
///
/// Providers that need each other in a cycle do not compile. In a generic module, the error appears where a module
/// without type parameters imports it, directly or through others.
#[proc_macro_attribute]
pub fn module(arguments: TokenStream, item: TokenStream) -> TokenStream {
    module::expand(arguments.into(), item.into(), cfg!(feature = "global")).into()
}

/// Makes the exports of a module available in every module of the application (`@Global()`). It stands on a struct with
/// `#[module(..)]`, above or below it, and needs the feature `global` of `pravel`.
///
/// ```ignore
/// #[global]
/// #[module(imports = [ConfigModule], providers = [Database], exports = [Database])]
/// pub struct DatabaseModule;
///
/// // `CatsService` injects `Database`, and nothing is imported for it.
/// #[module(providers = [CatsService])]
/// pub struct CatsModule;
/// ```
///
/// - By hand: `impl Global<Key> for Database` in place of `Export`, with a type `Key` of the application.
/// - List the module in the `imports` of the root, where a reader looks for it. It is created without that too.
/// - A global module sees another one only when it imports it.
/// - A type has one source. When a module provides or imports a type that is global too, rustc says "type annotations
///   needed" (E0283): remove one of them.
/// - A global module has no type parameters: write a module around the generic one, which imports it.
#[proc_macro_attribute]
pub fn global(arguments: TokenStream, item: TokenStream) -> TokenStream {
    module::expand_global(&arguments.into(), item.into()).into()
}

/// Lets a module create a class (`@Injectable()`).
///
/// ```
/// # use std::sync::Arc;
/// # use pravel::prelude::*;
/// # struct Database;
/// #[injectable]
/// struct CatsService {
///     database: Arc<Database>,
/// }
/// ```
///
/// On a struct, every field is a dependency, except a `PhantomData`, and a function `new` is not called.
///
/// On an `impl` block, `fn constructor(..);` lists the dependencies, as the constructor of a NestJS class does. The
/// macro writes the struct, with one private field for each:
///
/// ```
/// # use pravel::prelude::*;
/// # #[injectable]
/// # pub struct Database;
/// # impl Database { fn count(&self, _table: &str) -> u64 { 0 } }
/// /// Counts dogs.
/// #[injectable]
/// impl DogsService {
///     fn constructor(database: Database);
///
///     pub fn count() -> u64 {
///         self.database.count(Self::table())
///     }
///
///     fn table() -> &'static str {
///         "dogs"
///     }
/// }
/// ```
///
/// - A dependency is written as its plain type, `database: Database` or `clock: dyn Clock`, and its field is an `Arc`:
///   `self.database.clone()` is an `Arc<Database>`, which a spawned task can take. `Arc<Database>` may be written too.
///   `Reflector` and `PhantomData` stay as they are, so a class of yours called `Reflector` needs `Arc<Reflector>`.
/// - A number or a text needs a type of its own, `struct Port(u16);`, which a module provides.
/// - An alias of an `Arc`, such as `type Db = Arc<Database>`, becomes an `Arc` of an `Arc`. Write the class.
/// - The struct is `pub`, unless the constructor says otherwise: `pub(crate) fn constructor(..);`, or `pub(self)` for a
///   private one. The doc comment of the block becomes its own.
/// - A class without dependencies needs no `constructor`: when no class of that name is declared in the module or
///   imported by name, the block declares an empty one. Where a value is needed, write `PublicGuard {}`, or
///   `fn constructor();`, which makes the name a value.
/// - Derives, public fields and fields that are not dependencies need a struct written by hand.
///
/// A function in such a block needs no `&self`: one that uses `self` gets it, and one that does not is called as
/// `Self::table()`. The text of a format string is not searched, so write `format!("{}", self.name)`. `&mut self` and
/// `self: Arc<Self>` are always written, and so is `&self` in blocks without an attribute of pravel.
///
/// The block may be the implementation of a trait, so that a guard, an interceptor, a pipe, a filter or middleware is
/// one block (`class LoggingInterceptor implements NestInterceptor`):
///
/// ```
/// # use pravel::prelude::*;
/// # #[injectable]
/// # pub struct Logger;
/// # impl Logger { fn log(&self, _text: &str) {} }
/// #[injectable]
/// impl Interceptor for LoggingInterceptor {
///     fn constructor(logger: Logger);
///
///     async fn intercept(context: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
///         self.logger.log(context.get_handler().name());
///         next.handle().await
///     }
///
///     async fn on_module_init() -> Result<()> {
///         self.logger.log("ready");
///         Ok(())
///     }
/// }
/// ```
///
/// - A method called `on_module_init`, `on_application_bootstrap`, `on_module_destroy`, `before_application_shutdown` or
///   `on_application_shutdown` is a lifecycle hook, as if it stood in `impl OnModuleInit for ..`, which works too. The
///   last two may take `signal: Option<ShutdownSignal>`. In a generic class, write it in the block with `constructor`.
///   The block of a trait that is not of pravel has no hooks.
/// - One block of a class has the `constructor`. On any other block of the class, such as an `impl` block with helper
///   functions, the attribute only adds `&self`, takes the hooks, and checks that the class is injectable. It does not
///   check a block with a lifecycle hook, because a class that `use_factory` or `use_value` creates has hooks too; a
///   module that lists the class in `providers` without either reports it.
/// - A class without dependencies needs `fn constructor();` in one block when it has two blocks that are not lifecycle
///   hooks, or only hooks. Without it, rustc reports that the name "is ambiguous" or that it cannot find the type.
/// - "Is ambiguous" also comes up when the class arrives through `use super::*`. Import it by name.
/// - "Is never constructed" at a block means that nothing names its class, which is empty: the name may be mistyped, or
///   the `use` of the class is missing. rustc does not say it about a class that other crates can reach.
/// - "Cannot find type" at a block that reads `self.logger` means that the `constructor` with `logger` is missing.
/// - Every method of an enhancer, of middleware and of a lifecycle hook gets `&self`. In the implementation of any other
///   trait, those that use `self` get it.
/// - `new` belongs in an `impl` block of the class.
///
/// A class with other fields, or with an `async` or fallible constructor, has a function `new` in the block. Its
/// parameters are then the dependencies:
///
/// ```
/// # use std::sync::{Arc, Mutex};
/// # use pravel::prelude::*;
/// # struct Database;
/// struct Counter {
///     database: Arc<Database>,
///     count: Mutex<u64>,
/// }
///
/// #[injectable]
/// impl Counter {
///     fn new(database: Arc<Database>) -> Self {
///         Self { database, count: Mutex::new(0) }
///     }
/// }
/// ```
///
/// A method may be called by a crate on top of the core, such as `pravel-schedule` or `pravel-event-emitter`. The class is
/// listed in `providers`:
///
/// | Written | Becomes, in `impl Discoverable` |
/// |---|---|
/// | `#[cron("0 0 3 * * *", time_zone = "Europe/Paris")]` | `cron("0 0 3 * * *").time_zone("Europe/Paris").bind(..)` |
/// | `#[on_event("order.created")]` | `on_event("order.created").bind(..)` |
/// | `#[on(expression)]`, for any other crate | `expression.bind(..)` |
///
/// - `bind` takes the `Discovered`, the name `"Class::method"` and a closure, which takes the parameters of the method and
///   returns a future of its result.
/// - `cron`, `interval`, `timeout`, `on_event`, `process`, `saga`, `command_handler`, `query_handler` and
///   `events_handler` are functions, which the file imports: `use pravel_schedule::cron;`. The path may also be written
///   in the attribute.
/// - The method gets `&self` when it is left out, takes its parameters by value, and may be `async` or not. A method may
///   have several of these attributes, and all methods with one are in the same block of the class.
/// - Guards, interceptors, pipes and filters do not run.
///
/// With `scope = REQUEST`, the class is created once for each request that asks for it (`Scope.REQUEST`). It then needs
/// the `impl` block with `new`. Its dependencies are singletons, and one parameter may take the context. A module provides it as
/// `RequestProvider<TenantDb>`, and a handler takes it with `#[request_scoped]`:
///
/// ```
/// # use pravel::prelude::*;
/// # struct Pools;
/// struct TenantDb {
///     pools: Arc<Pools>,
///     path: String,
/// }
///
/// #[injectable(scope = REQUEST)]
/// impl TenantDb {
///     async fn new(pools: Arc<Pools>, #[context] ctx: &ExecutionContext) -> Result<Self> {
///         let path = ctx.switch_to_http()?.get_request().uri().path().to_owned();
///         Ok(Self { pools, path })
///     }
/// }
///
/// # #[injectable]
/// # struct CatsController;
/// #[controller("cats")]
/// impl CatsController {
///     #[get]
///     async fn find_all(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
///         db.path.clone()
///     }
/// }
/// ```
#[proc_macro_attribute]
pub fn injectable(arguments: TokenStream, item: TokenStream) -> TokenStream {
    injectable::expand(&arguments.into(), item.into()).into()
}

/// Turns an `impl` block into a controller (`@Controller()`).
///
/// ```
/// # use std::sync::Arc;
/// # use pravel::prelude::*;
/// # #[injectable]
/// # pub struct RolesGuard;
/// # impl CanActivate for RolesGuard {
/// #     async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) }
/// # }
/// # #[injectable]
/// # pub struct CatsService;
/// # impl CatsService { async fn find_one(&self, id: i64) -> Result<i64> { Ok(id) } }
/// #[controller("cats")]
/// #[use_guards(RolesGuard)]
/// impl CatsController {
///     fn constructor(cats: CatsService);
///
///     #[get(":id")]
///     pub async fn find_one(#[param("id", ParseIntPipe)] id: i64) -> Result<i64> {
///         self.cats.find_one(id).await
///     }
/// }
/// ```
///
/// `fn constructor(..);` lists the dependencies and declares the struct, as `#[injectable]` describes. A
/// controller without dependencies does not need it. A struct written by hand carries `#[injectable]`, unless the block
/// contains `new`.
///
/// Routes and handlers get `&self` when it is left out, and so do other functions that use `self`. Lifecycle hooks work
/// as in `#[injectable]`.
///
/// It reads `#[get]`, `#[post]`, `#[put]`, `#[patch]`, `#[delete]`, `#[head]`, `#[options]`, `#[all]`, `#[sse]`,
/// `#[http_code]`, `#[version]`, `#[use_guards]`, `#[use_interceptors]`, `#[use_pipes]`, `#[use_filters]`, `#[set_metadata]` and
/// `#[apply]` on methods, and `#[param]`, `#[query]`, `#[body]`, `#[header]`, `#[context]`, `#[custom]` and
/// `#[request_scoped]` on their parameters.
///
/// Any other attribute on a parameter is a function of yours that returns a source (`createParamDecorator`). A type that
/// implements `Validate` is validated after it is decoded, unless the attribute has pipes of its own:
///
/// | Written | By hand |
/// |---|---|
/// | `#[current_user] user: User` | `#[custom(current_user())] user: User` |
/// | `#[auth::claim("sub")] sub: String` | `#[custom(auth::claim("sub"))] sub: String` |
/// | `#[body] dto: Dto`, or `dto: Dto` | `#[body(ValidationPipe::<Dto>::new())] dto: Dto` when `Dto: Validate` |
///
/// `#[apply(..)]` takes a `Decorators`, usually from a function of yours (`applyDecorators`). Attributes take effect
/// from the bottom one to the top one, as in NestJS. `#[route(..)]` takes the start of a route, such as
/// `RouteBuilder::get("cats")`, instead of `#[get]` and the others.
///
/// The `///` of an HTTP route is its `.comment(..)`. With a crate that describes types, such as `pravel-openapi`, `.types(..)`
/// gets the descriptions of what the route reads and returns, except for `impl Trait`.
///
/// With versioning enabled, `#[controller("cats", version = "1")]` and `#[version("2")]` on a method say which versions
/// a route answers. The method wins. Several are a list: `version = ["1", "2"]`, `#[version("2", VERSION_NEUTRAL)]`.
///
/// A parameter without an attribute is the path parameter of the same name. One more is the whole query for `#[get]`,
/// `#[sse]`, `#[delete]` and `#[head]`, and the whole body for `#[post]`, `#[put]` and `#[patch]`:
///
/// ```
/// # use pravel::prelude::*;
/// # #[derive(serde::Deserialize)]
/// # struct UpdateCatDto { name: String }
/// # #[injectable]
/// # struct CatsController;
/// #[controller("cats")]
/// impl CatsController {
///     #[put(":id")]
///     pub async fn update(&self, id: i64, dto: UpdateCatDto) -> String {
///         format!("{id}: {}", dto.name)
///     }
/// }
/// ```
///
/// Only names are visible here, not types: an alias of a single value, such as `type Name = String`, is taken for a
/// struct, and answers with status 400.
///
/// With the feature `microservices` of `pravel`, a method can handle messages instead of HTTP requests. It has
/// `#[message_pattern]` or `#[event_pattern]`, and its parameters have `#[payload]`, `#[ctx]`, `#[context]` or
/// `#[custom]`:
///
/// ```
/// # use pravel::prelude::*;
/// #[injectable]
/// struct MathController;
///
/// #[controller]
/// impl MathController {
///     #[message_pattern("sum")]
///     pub async fn sum(&self, #[payload] numbers: Vec<i64>) -> i64 {
///         numbers.iter().sum()
///     }
///
///     #[event_pattern("user_created")]
///     pub async fn user_created(&self, #[payload("id", ParseIntPipe)] id: i64, #[ctx] context: TcpContext) {
///         println!("user {id}, reported by {}", context.get_pattern());
///     }
/// }
/// ```
///
#[proc_macro_attribute]
pub fn controller(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let has_microservices = cfg!(feature = "microservices");
    controller::expand(arguments.into(), item.into(), has_microservices).into()
}

/// Lets plain data be written to JSON and read from it, such as the claims of a token, a message or the data of a job
/// (`interface JwtPayload { .. }`). It goes on a struct or an enum. `request` only reads, `response` only writes.
///
/// ```
/// # use pravel::prelude::*;
/// #[interface(camel_case)]
/// struct Session {
///     user_id: i64,
///     #[expose(name = "roles")]
///     role_names: Vec<String>,
///     #[default(3600)]
///     expires_in: i64,
/// }
/// ```
///
/// | Written | By hand, with the derives of `pravel::serde` |
/// |---|---|
/// | `#[exclude]` on a field: never written | `#[serde(skip_serializing)]` |
/// | `#[expose(name = "id")]` on a field or a variant | `#[serde(rename = "id")]` |
/// | `#[default]`, `#[default(20)]` on a field that the JSON may lack | `#[serde(default)]`, `#[serde(default = "..")]` |
/// | `#[flatten]` on a field | `#[serde(flatten)]` |
/// | `camel_case`, `snake_case` or `lowercase` in the brackets | `#[serde(rename_all = "..")]` |
/// | `forbid_non_whitelisted` in the brackets | `#[serde(deny_unknown_fields)]` |
///
/// - `#[serde(..)]` works beside them, for everything else.
/// - What has an `#[exclude]` cannot be read back, unless the field has a `#[default]` too.
/// - For macros of other crates, `schemars = path` derives `JsonSchema` of the crate schemars at that path.
#[proc_macro_attribute]
pub fn interface(arguments: TokenStream, item: TokenStream) -> TokenStream {
    interface::expand(arguments.into(), item.into()).into()
}

/// Starts an application: runs `async fn main` on a multi-thread Tokio runtime. Every application needs it.
///
/// ```no_run
/// # use pravel::prelude::*;
/// # #[module()]
/// # struct AppModule;
/// #[pravel::main]
/// async fn main() -> Result<(), AppError> {
///     let app = Factory::create::<AppModule>().await?;
///     app.listen(3000).await
/// }
/// ```
///
/// It is required: in a program that starts with `#[tokio::main]`, `Factory::create` fails with
/// `AppError::NotStartedByMain`. The form without the macro is `pravel::run(future)`, called from an ordinary `fn main`.
///
/// It takes no arguments. The environment variable `TOKIO_WORKER_THREADS` sets the number of threads.
/// It is not in the prelude, where a name such as `main` would be a surprise.
#[proc_macro_attribute]
pub fn main(arguments: TokenStream, item: TokenStream) -> TokenStream {
    main_function::expand(arguments.into(), item.into()).into()
}

/// Lists guards (`@UseGuards()`). `#[controller]` reads it, so it stands below `#[controller]` or on a route method.
#[proc_macro_attribute]
pub fn use_guards(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    marker::misplaced("use_guards", &item.into()).into()
}

/// Lists interceptors (`@UseInterceptors()`). `#[controller]` reads it, so it stands below `#[controller]` or on a
/// route method.
#[proc_macro_attribute]
pub fn use_interceptors(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    marker::misplaced("use_interceptors", &item.into()).into()
}

/// Lists pipes (`@UsePipes()`). `#[controller]` reads it, so it stands below `#[controller]` or on a route method.
#[proc_macro_attribute]
pub fn use_pipes(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    marker::misplaced("use_pipes", &item.into()).into()
}

/// Lists exception filters (`@UseFilters()`). `#[controller]` reads it, so it stands below `#[controller]` or on a
/// route method.
#[proc_macro_attribute]
pub fn use_filters(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    marker::misplaced("use_filters", &item.into()).into()
}

/// Attaches metadata (`@SetMetadata()`). `#[controller]` reads it, so it stands below `#[controller]` or on a route
/// method.
#[proc_macro_attribute]
pub fn set_metadata(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    marker::misplaced("set_metadata", &item.into()).into()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proc_macro2::{TokenStream, TokenTree};
    use quote::quote;

    /// Method names that generated code may call as `value.method(..)`.
    ///
    /// A trait of the user for every type wins over a method that takes `&self`. The methods here take `self` by value
    /// or have a prefix. `tests/names.rs` defines such a trait with the names that have none: keep both lists equal.
    const ALLOWED: [&str; 19] = [
        "apply",
        "comment",
        "exclude",
        "for_controller",
        "for_routes",
        "handler",
        "http_code",
        "name",
        "params",
        "pipe",
        "route",
        "set_metadata",
        "to",
        "types",
        "use_filters",
        "use_guards",
        "use_interceptors",
        "use_pipes",
        "version",
    ];

    /// Adds the names of all methods called in `tokens`.
    fn collect_methods(tokens: TokenStream, found: &mut BTreeSet<String>) {
        let tokens: Vec<_> = tokens.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            if let TokenTree::Group(group) = token {
                collect_methods(group.stream(), found);
            }
            let (Some(TokenTree::Ident(name)), Some(next)) =
                (tokens.get(index + 1), tokens.get(index + 2))
            else {
                continue;
            };
            let is_dot = matches!(token, TokenTree::Punct(dot) if dot.as_char() == '.');
            let is_call = matches!(next.to_string().chars().next(), Some('(' | ':'));
            if is_dot && is_call {
                found.insert(name.to_string());
            }
        }
    }

    /// K3: generated code calls everything through a path, except methods that no trait of the user can hide.
    #[test]
    fn method_calls() {
        let controller = quote! {
            #[use_guards(A, b)]
            #[use_filters(A)]
            #[use_interceptors(A)]
            impl Cats {
                fn new(a: Arc<A>) -> Result<Self> {}
                /// Text.
                #[post]
                #[http_code(StatusCode::OK)]
                #[version("1", VERSION_NEUTRAL)]
                #[set_metadata(KEY, 1)]
                #[apply(d())]
                #[use_pipes(A)]
                async fn f(&self, #[body] a: A, #[query("b", P)] b: B, #[context] c: C, #[request_scoped] d: Arc<D>) -> A {}
                #[message_pattern("m")]
                async fn m(&self, #[payload] a: A, #[payload("b", P)] b: B, #[ctx] c: C) -> A {}
            }
        };
        let lists = quote!(
            imports = [Other],
            controllers = [Cats],
            providers = [
                A,
                { provide: B, use_value: b },
                { provide: dyn B, use_value: b },
                { provide: C, use_factory: c, inject: [A] },
                { provide: dyn D, use_existing: A },
                { provide: APP_GUARD, use_value: b },
                { provide: APP_PIPE, use_class: A },
                { provide: APP_FILTER, use_existing: A },
            ],
            exports = [A],
            middleware = [{ apply: [A, a()], exclude: ["a"], for_routes: [Cats, "b"] }],
        );
        let class = quote!(
            struct M {
                a: Arc<A>,
            }
        );
        let mut found = BTreeSet::new();
        collect_methods(
            super::controller::expand(quote!(version = ["1", VERSION_NEUTRAL]), controller, true),
            &mut found,
        );
        collect_methods(super::module::expand(lists, class, true), &mut found);
        found.retain(|name| !name.starts_with("__pravel_"));
        assert_eq!(found, ALLOWED.map(str::to_owned).into());
    }
}

/// Compiles and runs the Rust blocks of the agent skill as doctests. It is here because this crate has all of the
/// framework among its dev-dependencies.
#[cfg(doctest)]
#[doc = include_str!("../../../skills/pravel/SKILL.md")]
struct SkillDoctests;
