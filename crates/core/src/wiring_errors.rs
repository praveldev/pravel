//! Wiring mistakes that must not compile (T1 to T7 of the design notes), in hand-written form.
//!
//! As in `compile_errors.rs`, each `compile_fail` test is followed by a twin that compiles and differs only in the
//! line marked `MARK`. The error codes were checked by hand: stable rustdoc does not compare them.

/// T1: a provider whose dependency the module does not provide.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// struct Scope { value: Arc<Provided>, service: ProviderCell<Service> }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
///     }
/// }
/// type Provided = String; // MARK
/// impl Resolve<Provided, Own> for Scope {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Provided>>> {
///         Box::pin(std::future::ready(Ok(self.value.clone())))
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
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// struct Scope { value: Arc<Provided>, service: ProviderCell<Service> }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
///     }
/// }
/// type Provided = Database; // MARK
/// impl Resolve<Provided, Own> for Scope {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Provided>>> {
///         Box::pin(std::future::ready(Ok(self.value.clone())))
///     }
/// }
/// ```
const MISSING_PROVIDER: () = ();

/// T1: a provider whose dependency the import does not export.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct FirstModule;
/// # impl Module for FirstModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for FirstModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct SecondModule;
/// # impl Module for SecondModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// struct Scope { imported: Arc<Imported>, service: ProviderCell<Service> }
/// type Imported = SecondModule; // MARK
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     Imported: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.imported.get::<T>())))
///     }
/// }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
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
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct FirstModule;
/// # impl Module for FirstModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for FirstModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct SecondModule;
/// # impl Module for SecondModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// struct Scope { imported: Arc<Imported>, service: ProviderCell<Service> }
/// type Imported = FirstModule; // MARK
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     Imported: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.imported.get::<T>())))
///     }
/// }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
///     }
/// }
/// ```
const IMPORT_DOES_NOT_EXPORT: () = ();

/// T4: two providers that need each other. The constant reports it, also under `cargo check`.
///
/// ```compile_fail,E0391
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct First { second: Arc<Second> }
/// impl Injectable for First {
///     type Dependencies = (Arc<Second>,);
///     async fn inject((second,): Self::Dependencies) -> Result<Self> { Ok(Self { second }) }
/// }
/// struct Second;
/// impl Injectable for Second {
///     type Dependencies = (Arc<First>,); // MARK
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self) }
/// }
/// struct Scope { first: ProviderCell<First>, second: ProviderCell<Second> }
/// impl Resolve<First, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<First as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<First>>> {
///         Box::pin(self.first.get_or_init(async { Ok(Arc::new(inject::<First, _, _>(self).await?)) }))
///     }
/// }
/// impl Resolve<Second, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Second as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Second>>> {
///         Box::pin(self.second.get_or_init(async { Ok(Arc::new(inject::<Second, _, _>(self).await?)) }))
///     }
/// }
/// const _: usize = <Scope as Resolve<First, Own>>::DEPTH;
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct First { second: Arc<Second> }
/// impl Injectable for First {
///     type Dependencies = (Arc<Second>,);
///     async fn inject((second,): Self::Dependencies) -> Result<Self> { Ok(Self { second }) }
/// }
/// struct Second;
/// impl Injectable for Second {
///     type Dependencies = (); // MARK
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self) }
/// }
/// struct Scope { first: ProviderCell<First>, second: ProviderCell<Second> }
/// impl Resolve<First, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<First as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<First>>> {
///         Box::pin(self.first.get_or_init(async { Ok(Arc::new(inject::<First, _, _>(self).await?)) }))
///     }
/// }
/// impl Resolve<Second, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Second as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Second>>> {
///         Box::pin(self.second.get_or_init(async { Ok(Arc::new(inject::<Second, _, _>(self).await?)) }))
///     }
/// }
/// const _: usize = <Scope as Resolve<First, Own>>::DEPTH;
/// ```
const PROVIDER_CYCLE: () = ();

/// T5: a dependency offered both by an import and by the module itself.
///
/// ```compile_fail,E0283
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # #[derive(Default)]
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct FirstModule;
/// # impl Module for FirstModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for FirstModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct SecondModule;
/// # impl Module for SecondModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// struct Scope { imported: Arc<FirstModule>, service: ProviderCell<Service> }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     FirstModule: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.imported.get::<T>())))
///     }
/// }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
///     }
/// }
/// type Provided = Database; // MARK
/// impl Resolve<Provided, Own> for Scope {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Provided>>> {
///         Box::pin(std::future::ready(Ok(Arc::new(Provided::default()))))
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
/// # #[derive(Default)]
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct FirstModule;
/// # impl Module for FirstModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for FirstModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct SecondModule;
/// # impl Module for SecondModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// struct Scope { imported: Arc<FirstModule>, service: ProviderCell<Service> }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     FirstModule: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.imported.get::<T>())))
///     }
/// }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
///     }
/// }
/// type Provided = String; // MARK
/// impl Resolve<Provided, Own> for Scope {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Provided>>> {
///         Box::pin(std::future::ready(Ok(Arc::new(Provided::default()))))
///     }
/// }
/// ```
const TWO_SOURCES: () = ();

/// T5: a dependency exported by two imports.
///
/// ```compile_fail,E0283
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct FirstModule;
/// # impl Module for FirstModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for FirstModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct ThirdModule;
/// # impl Module for ThirdModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for ThirdModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct SecondModule;
/// # impl Module for SecondModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// type Second = ThirdModule; // MARK
/// struct Scope { first: Arc<FirstModule>, second: Arc<Second>, service: ProviderCell<Service> }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     FirstModule: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.first.get::<T>())))
///     }
/// }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<1>> for Scope
/// where
///     Second: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.second.get::<T>())))
///     }
/// }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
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
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct FirstModule;
/// # impl Module for FirstModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for FirstModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct ThirdModule;
/// # impl Module for ThirdModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # impl Export<Database> for ThirdModule {
/// #     fn export(&self) -> Arc<Database> { Arc::new(Database) }
/// # }
/// # struct SecondModule;
/// # impl Module for SecondModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service { database: Arc<Database> }
/// impl Injectable for Service {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> { Ok(Self { database }) }
/// }
/// type Second = SecondModule; // MARK
/// struct Scope { first: Arc<FirstModule>, second: Arc<Second>, service: ProviderCell<Service> }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for Scope
/// where
///     FirstModule: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.first.get::<T>())))
///     }
/// }
/// impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<1>> for Scope
/// where
///     Second: Export<T>,
/// {
///     const DEPTH: usize = 0;
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
///         Box::pin(std::future::ready(Ok(self.second.get::<T>())))
///     }
/// }
/// impl Resolve<Service, Own> for Scope {
///     const DEPTH: usize = dependency_depth::<<Service as Injectable>::Dependencies, Self, _>();
///     fn resolve(&self) -> BoxFuture<'_, Result<Arc<Service>>> {
///         Box::pin(self.service.get_or_init(async { Ok(Arc::new(inject::<Service, _, _>(self).await?)) }))
///     }
/// }
/// ```
const TWO_IMPORTS: () = ();

/// T6: creating a type that is not injectable.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Plain;
/// struct Scope;
/// async fn create(scope: &Scope) -> Result<()> {
///     let provider = inject::<Plain, _, _>(scope).await?; // MARK
///     Ok(())
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Plain;
/// struct Scope;
/// async fn create(scope: &Scope) -> Result<()> {
///     let provider = inject::<Database, _, _>(scope).await?; // MARK
///     Ok(())
/// }
/// ```
const NOT_INJECTABLE: () = ();

/// T7: a constructor parameter that is neither a shared provider nor `Reflector`.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service;
/// impl Injectable for Service {
///     type Dependencies = (u16,); // MARK
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self) }
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # struct Database;
/// # impl Injectable for Database {
/// #     type Dependencies = ();
/// #     async fn inject((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// struct Service;
/// impl Injectable for Service {
///     type Dependencies = (Arc<u16>,); // MARK
///     async fn inject(_: Self::Dependencies) -> Result<Self> { Ok(Self) }
/// }
/// ```
const NOT_INJECTED: () = ();
