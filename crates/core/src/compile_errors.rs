//! Mistakes that must not compile (C1 to C4 of the design notes).
//!
//! A `compile_fail` test passes on any error, so each one is followed by a twin that compiles and differs
//! only in the line marked `MARK`. The expected causes were checked by hand; see the test document.

/// C1-a: a provider constructor called without its dependency.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Database;
/// struct CatsService { database: Arc<Database> }
/// impl CatsService {
///     fn new(database: Arc<Database>) -> Self { Self { database } }
/// }
/// struct CatsModule { service: Arc<CatsService> }
/// impl Module for CatsModule {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> {
///         let database = Arc::new(Database);
///         let service = CatsService::new(); // MARK
///         Ok(Self { service: Arc::new(service) })
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Database;
/// struct CatsService { database: Arc<Database> }
/// impl CatsService {
///     fn new(database: Arc<Database>) -> Self { Self { database } }
/// }
/// struct CatsModule { service: Arc<CatsService> }
/// impl Module for CatsModule {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> {
///         let database = Arc::new(Database);
///         let service = CatsService::new(database); // MARK
///         Ok(Self { service: Arc::new(service) })
///     }
/// }
/// ```
const MISSING_DEPENDENCY: () = ();

/// C1-b: getting a provider the imported module does not export.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// struct CatsModule;
/// impl Module for CatsModule {
///     type Imports = (Arc<DatabaseModule>,);
///     async fn create((database,): Self::Imports) -> Result<Self> {
///         let provider = database.get::<Pool>(); // MARK
///         Ok(Self)
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// struct CatsModule;
/// impl Module for CatsModule {
///     type Imports = (Arc<DatabaseModule>,);
///     async fn create((database,): Self::Imports) -> Result<Self> {
///         let provider = database.get::<Database>(); // MARK
///         Ok(Self)
///     }
/// }
/// ```
const NOT_EXPORTED: () = ();

/// C1-c: reading the private provider field of another module.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// struct CatsModule;
/// impl Module for CatsModule {
///     type Imports = (Arc<DatabaseModule>,);
///     async fn create((database,): Self::Imports) -> Result<Self> {
///         let provider = database.database.clone(); // MARK
///         Ok(Self)
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// struct CatsModule;
/// impl Module for CatsModule {
///     type Imports = (Arc<DatabaseModule>,);
///     async fn create((database,): Self::Imports) -> Result<Self> {
///         let provider = database.get::<Database>(); // MARK
///         Ok(Self)
///     }
/// }
/// ```
const PRIVATE_PROVIDER: () = ();

/// C1-d: using a module that is not in `Imports`.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// struct CatsModule;
/// impl Module for CatsModule {
///     type Imports = (); // MARK
///     async fn create(imports: Self::Imports) -> Result<Self> {
///         let database: Arc<DatabaseModule> = imports.0;
///         Ok(Self)
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// struct CatsModule;
/// impl Module for CatsModule {
///     type Imports = (Arc<DatabaseModule>,); // MARK
///     async fn create(imports: Self::Imports) -> Result<Self> {
///         let database: Arc<DatabaseModule> = imports.0;
///         Ok(Self)
///     }
/// }
/// ```
const NOT_IMPORTED: () = ();

/// C2-a: two providers that need each other.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A { b: Option<Arc<B>> }
/// struct B { a: Arc<A> }
/// struct Both { a: Arc<A>, b: Arc<B> }
/// impl Module for Both {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> {
///         let a = Arc::new(A { b: Some(b.clone()) }); // MARK
///         let b = Arc::new(B { a: a.clone() });
///         Ok(Self { a, b })
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A { b: Option<Arc<B>> }
/// struct B { a: Arc<A> }
/// struct Both { a: Arc<A>, b: Arc<B> }
/// impl Module for Both {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> {
///         let a = Arc::new(A { b: None }); // MARK
///         let b = Arc::new(B { a: a.clone() });
///         Ok(Self { a, b })
///     }
/// }
/// ```
const CIRCULAR_PROVIDERS: () = ();

/// C2-b: modules importing each other, reported when `Factory` uses the root.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (Arc<A>,); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<A>();
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<A>();
/// ```
const CIRCULAR_MODULES: () = ();

/// C2-c: the same cycle, reported by the `const _` line alone.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (Arc<A>,); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// const _: usize = module_depth::<A>();
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// const _: usize = module_depth::<A>();
/// ```
const CIRCULAR_MODULES_CONST: () = ();

/// The same cycle with the hidden constant of `#[module]` set by hand, which must not hide it.
///
/// ```compile_fail,E0391
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     const IMPORT_CYCLE_CHECK: usize = 0;
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (Arc<A>,); // MARK
///     const IMPORT_CYCLE_CHECK: usize = 0;
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// const _: usize = module_depth::<A>();
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     const IMPORT_CYCLE_CHECK: usize = 0;
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (); // MARK
///     const IMPORT_CYCLE_CHECK: usize = 0;
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// const _: usize = module_depth::<A>();
/// ```
const CIRCULAR_MODULES_OVERRIDE: () = ();

/// C2-d: a cycle through three modules.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (Arc<C>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct C;
/// impl Module for C {
///     type Imports = (Arc<A>,); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<A>();
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A;
/// impl Module for A {
///     type Imports = (Arc<B>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct B;
/// impl Module for B {
///     type Imports = (Arc<C>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// struct C;
/// impl Module for C {
///     type Imports = (); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<A>();
/// ```
const CIRCULAR_MODULES_THREE: () = ();

/// C3-a: a handler argument whose type differs from the pipe output.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats").route(
///             RouteBuilder::get(":id")
///                 .params((param("id").pipe(ParseBoolPipe),)) // MARK
///                 .handler(Cats::find_one),
///         )
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats").route(
///             RouteBuilder::get(":id")
///                 .params((param("id").pipe(ParseIntPipe),)) // MARK
///                 .handler(Cats::find_one),
///         )
///     }
/// }
/// ```
const WRONG_ARGUMENT_TYPE: () = ();

/// C3-b: a handler with fewer arguments than declared params.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats").route(
///             RouteBuilder::get(":id")
///                 .params((param("id").pipe(ParseIntPipe), body())) // MARK
///                 .handler(Cats::find_one),
///         )
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats").route(
///             RouteBuilder::get(":id")
///                 .params((param("id").pipe(ParseIntPipe),)) // MARK
///                 .handler(Cats::find_one),
///         )
///     }
/// }
/// ```
const MISSING_ARGUMENT: () = ();

/// C3-c: a route-level pipe whose output is not a `Value`.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Trim;
/// impl PipeTransform for Trim {
///     type Output = Value;
///     async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> { Ok(value) }
/// }
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats")
///             .use_pipes(ParseIntPipe) // MARK
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Trim;
/// impl PipeTransform for Trim {
///     type Output = Value;
///     async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> { Ok(value) }
/// }
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats")
///             .use_pipes(Trim) // MARK
///     }
/// }
/// ```
const ROUTE_PIPE_OUTPUT: () = ();

/// C3-d: registering a controller with the wrong injectables.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Service;
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = Arc<Service>;
///     fn routes(_: Arc<Service>) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats")
///     }
/// }
/// fn configure(cats: &Arc<Cats>, module: &mut ModuleBuilder) {
///     module.controller(cats, ()); // MARK
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Service;
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = Arc<Service>;
///     fn routes(_: Arc<Service>) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats")
///     }
/// }
/// fn configure(cats: &Arc<Cats>, module: &mut ModuleBuilder) {
///     module.controller(cats, Arc::new(Service)); // MARK
/// }
/// ```
const WRONG_INJECTABLES: () = ();

/// C3-e: getting a provider the root module does not export.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// fn read<A: HttpAdapter>(app: &App<DatabaseModule, A>) {
///     let provider = app.get::<Pool>(); // MARK
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// mod database {
///     use std::sync::Arc;
///     use pravel_common::*;
///     use pravel_core::*;
///     pub struct Database;
///     pub struct Pool;
///     pub struct DatabaseModule { database: Arc<Database>, pool: Arc<Pool> }
///     impl Module for DatabaseModule {
///         type Imports = ();
///         async fn create((): ()) -> Result<Self> {
///             Ok(Self { database: Arc::new(Database), pool: Arc::new(Pool) })
///         }
///     }
///     impl Export<Database> for DatabaseModule {
///         fn export(&self) -> Arc<Database> { self.database.clone() }
///     }
/// }
/// use database::*;
/// fn read<A: HttpAdapter>(app: &App<DatabaseModule, A>) {
///     let provider = app.get::<Database>(); // MARK
/// }
/// ```
const ROOT_DOES_NOT_EXPORT: () = ();

/// C4-a: using a type that is not a guard as a guard.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Guard;
/// impl CanActivate for Guard {
///     async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> { Ok(true) }
/// }
/// struct NotAGuard;
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats")
///             .use_guards(NotAGuard) // MARK
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Guard;
/// impl CanActivate for Guard {
///     async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> { Ok(true) }
/// }
/// struct NotAGuard;
/// struct Cats;
/// impl Cats {
///     async fn find_one(self: Arc<Self>, id: i64) -> Result<i64> { Ok(id) }
/// }
/// impl Controller for Cats {
///     type Injectables = ();
///     fn routes((): ()) -> ControllerBuilder<Self> {
///         ControllerBuilder::new("cats")
///             .use_guards(Guard) // MARK
///     }
/// }
/// ```
const NOT_A_GUARD: () = ();

/// DM-X8: a cycle between providers inside a generic module, found through the root that imports it. The module folds
/// the depth of its providers into `IMPORT_CYCLE_CHECK`, as `#[module]` does.
///
/// ```compile_fail,E0391
/// # use std::{marker::PhantomData, sync::Arc};
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A<O>(PhantomData<fn() -> O>);
/// struct B<O>(PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Injectable for A<O> {
///     type Dependencies = (Arc<B<O>>,);
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// impl<O: Send + Sync + 'static> Injectable for B<O> {
///     type Dependencies = (Arc<A<O>>,); // MARK
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// struct Scope<O> { a: ProviderCell<A<O>> }
/// impl<O: Send + Sync + 'static> Resolve<A<O>, Own> for Scope<O> {
///     const DEPTH: usize = dependency_depth::<<A<O> as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<A<O>>>> {
///         Box::pin(async move {
///             let create = async { Ok(Arc::new(inject::<A<O>, _, _>(self).await?)) };
///             self.a.get_or_init(create).await
///         })
///     }
/// }
/// impl<O: Send + Sync + 'static> Resolve<B<O>, Own> for Scope<O> {
///     const DEPTH: usize = dependency_depth::<<B<O> as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<B<O>>>> {
///         Box::pin(async { Err(Exception::from(std::io::Error::other("unreachable"))) })
///     }
/// }
/// struct Generic<O>(PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Module for Generic<O> {
///     type Imports = ();
///     const IMPORT_CYCLE_CHECK: usize = <Scope<O> as Resolve<A<O>, Own>>::DEPTH;
///     async fn create((): ()) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// struct Root;
/// impl Module for Root {
///     type Imports = (Arc<Generic<u8>>,);
///     const IMPORT_CYCLE_CHECK: usize = <Generic<u8> as ModuleDepth>::DEPTH;
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<Root>();
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::{marker::PhantomData, sync::Arc};
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct A<O>(PhantomData<fn() -> O>);
/// struct B<O>(PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Injectable for A<O> {
///     type Dependencies = (Arc<B<O>>,);
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// impl<O: Send + Sync + 'static> Injectable for B<O> {
///     type Dependencies = (); // MARK
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// struct Scope<O> { a: ProviderCell<A<O>> }
/// impl<O: Send + Sync + 'static> Resolve<A<O>, Own> for Scope<O> {
///     const DEPTH: usize = dependency_depth::<<A<O> as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<A<O>>>> {
///         Box::pin(async move {
///             let create = async { Ok(Arc::new(inject::<A<O>, _, _>(self).await?)) };
///             self.a.get_or_init(create).await
///         })
///     }
/// }
/// impl<O: Send + Sync + 'static> Resolve<B<O>, Own> for Scope<O> {
///     const DEPTH: usize = dependency_depth::<<B<O> as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<B<O>>>> {
///         Box::pin(async { Err(Exception::from(std::io::Error::other("unreachable"))) })
///     }
/// }
/// struct Generic<O>(PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Module for Generic<O> {
///     type Imports = ();
///     const IMPORT_CYCLE_CHECK: usize = <Scope<O> as Resolve<A<O>, Own>>::DEPTH;
///     async fn create((): ()) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// struct Root;
/// impl Module for Root {
///     type Imports = (Arc<Generic<u8>>,);
///     const IMPORT_CYCLE_CHECK: usize = <Generic<u8> as ModuleDepth>::DEPTH;
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<Root>();
/// ```
const CIRCULAR_PROVIDERS_IN_A_GENERIC_MODULE: () = ();

/// DM-X8: a cycle of modules that goes through a generic module, found when the root is created.
///
/// ```compile_fail,E0391
/// # use std::{marker::PhantomData, sync::Arc};
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Generic<O>(PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Module for Generic<O> {
///     type Imports = (Arc<Root>,); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// struct Root;
/// impl Module for Root {
///     type Imports = (Arc<Generic<u8>>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<Root>();
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::{marker::PhantomData, sync::Arc};
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Generic<O>(PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Module for Generic<O> {
///     type Imports = (); // MARK
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self(PhantomData)) }
/// }
/// struct Root;
/// impl Module for Root {
///     type Imports = (Arc<Generic<u8>>,);
///     async fn create(_: Self::Imports) -> Result<Self> { Ok(Self) }
/// }
/// let creation = Factory::create_application_context::<Root>();
/// ```
const CIRCULAR_MODULES_IN_A_GENERIC_MODULE: () = ();

/// DM-X7: two instances of a module export the same non-generic type, and a provider asks for it. The scope cannot
/// tell which import is meant (E0283), as it cannot for two different modules that export one type.
///
/// ```compile_fail,E0283
/// # use std::{marker::PhantomData, sync::Arc};
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Database;
/// struct Primary;
/// struct Replica;
/// struct DbModule<O>(Arc<Database>, PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Module for DbModule<O> {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> { Ok(Self(Arc::new(Database), PhantomData)) }
/// }
/// impl<O: Send + Sync + 'static> Export<Database> for DbModule<O> {
///     fn export(&self) -> Arc<Database> { self.0.clone() }
/// }
/// struct Consumer;
/// impl Injectable for Consumer {
///     type Dependencies = (Arc<Database>,);
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self) }
/// }
/// struct Scope {
///     primary: Arc<DbModule<Primary>>,
///     replica: Arc<DbModule<Replica>>,
/// }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     DbModule<Primary>: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.primary.get::<T>())))
///     }
/// }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<1>> for Scope
/// where
///     DbModule<Replica>: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.replica.get::<T>())))
///     }
/// }
/// async fn create(scope: &Scope) -> Result<Consumer> {
///     inject::<Consumer, _, _>(scope).await // MARK
/// }
/// ```
///
/// The twin compiles when the exported type is told apart, here by exporting only from one instance:
///
/// ```
/// # use std::{marker::PhantomData, sync::Arc};
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Database;
/// struct Primary;
/// struct Replica;
/// struct DbModule<O>(Arc<Database>, PhantomData<fn() -> O>);
/// impl<O: Send + Sync + 'static> Module for DbModule<O> {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> { Ok(Self(Arc::new(Database), PhantomData)) }
/// }
/// impl<O: Send + Sync + 'static> Export<Database> for DbModule<O> {
///     fn export(&self) -> Arc<Database> { self.0.clone() }
/// }
/// struct Consumer;
/// impl Injectable for Consumer {
///     type Dependencies = (Arc<Database>,);
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self) }
/// }
/// struct Scope {
///     primary: Arc<DbModule<Primary>>,
///     replica: Arc<DbModule<Replica>>,
/// }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     DbModule<Primary>: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.primary.get::<T>())))
///     }
/// }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<1>> for Scope
/// where
///     DbModule<Replica>: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.replica.get::<T>())))
///     }
/// }
/// async fn create(scope: &Scope) -> Result<Consumer> {
///     Consumer::inject((scope.primary.get::<Database>(),)).await // MARK
/// }
/// ```
const TWO_INSTANCES_EXPORT_ONE_TYPE: () = ();

/// MW-X2: a type that is not middleware given to `apply`.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Guard;
/// impl CanActivate for Guard {
///     async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> { Ok(true) }
/// }
/// struct Root;
/// impl Module for Root {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> { Ok(Self) }
///     fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
///         module.apply(Guard).for_routes(["cats"]); // MARK
///     }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Logger;
/// impl Middleware for Logger {
///     async fn handle(&self, _: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
///         Ok(next.run().await)
///     }
/// }
/// struct Root;
/// impl Module for Root {
///     type Imports = ();
///     async fn create((): ()) -> Result<Self> { Ok(Self) }
///     fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
///         module.apply(Logger).for_routes(["cats"]); // MARK
///     }
/// }
/// ```
const NOT_MIDDLEWARE: () = ();

/// RS-X5 (core trait): a provider of a type that is not request-scoped.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Plain;
/// fn argument(provider: Arc<RequestProvider<Plain>>) { // MARK
///     let _ = request_scoped(provider);
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
///
/// struct Scoped;
/// impl RequestScoped for Scoped {
///     type Dependencies = ();
///     async fn create((): (), _: &ExecutionContext) -> Result<Self> { Ok(Self) }
/// }
/// fn argument(provider: Arc<RequestProvider<Scoped>>) { // MARK
///     let _ = request_scoped(provider);
/// }
/// ```
const NOT_REQUEST_SCOPED: () = ();

/// RS-X6 (core part): a module that does not provide `RequestProvider<T>` cannot create the argument of a handler.
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_core::__private::InjectableCache;
///
/// struct Tenant;
/// impl RequestScoped for Tenant {
///     type Dependencies = ();
///     async fn create((): (), _: &ExecutionContext) -> Result<Self> { Ok(Self) }
/// }
/// struct Other;
/// struct Scope;
/// type Provided = Other; // MARK
/// impl Resolve<Provided, Own> for Scope {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Provided>>> { Box::pin(std::future::pending()) }
/// }
/// async fn controller_arguments(scope: &Scope) -> Result<(Arc<RequestScopedArg<Tenant>>,)> {
///     InjectableCache::default().create(scope).await
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_core::__private::InjectableCache;
///
/// struct Tenant;
/// impl RequestScoped for Tenant {
///     type Dependencies = ();
///     async fn create((): (), _: &ExecutionContext) -> Result<Self> { Ok(Self) }
/// }
/// struct Other;
/// struct Scope;
/// type Provided = RequestProvider<Tenant>; // MARK
/// impl Resolve<Provided, Own> for Scope {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Provided>>> { Box::pin(std::future::pending()) }
/// }
/// async fn controller_arguments(scope: &Scope) -> Result<(Arc<RequestScopedArg<Tenant>>,)> {
///     InjectableCache::default().create(scope).await
/// }
/// ```
const MODULE_WITHOUT_REQUEST_PROVIDER: () = ();
