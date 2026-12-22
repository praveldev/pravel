//! Mistakes that must not compile (group OX of the design notes).
//!
//! Each `compile_fail` test names the error it expects, and is followed by a twin that compiles and differs only in
//! the marked line.

/// OX1: a provider that is a concrete type takes an `Arc` of that type, not the value.
///
/// ```compile_fail,E0308
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<Database>().use_value(Database).compile().await?; // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<Database>().use_value(Arc::new(Database)).compile().await?; // MARK
/// # Ok(()) }
/// ```
const OX1: () = ();

/// OX2: the replacement of a `dyn` token has to implement the interface.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<dyn Clock>().use_value(Arc::new(NotAClock)).compile().await?; // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<dyn Clock>().use_value(Arc::new(FixedClock)).compile().await?; // MARK
/// # Ok(()) }
/// ```
const OX2: () = ();

/// OX3: a concrete class cannot be replaced by another type.
///
/// ```compile_fail,E0308
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<CatsService>().use_value(Arc::new(MockCatsService)).compile().await?; // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<CatsService>().use_value(Arc::new(CatsService)).compile().await?; // MARK
/// # Ok(()) }
/// ```
const OX3: () = ();

/// OX4: the type named by `override_guard` has to be a guard.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_guard::<NotAGuard>().use_value(Allow).compile().await?; // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_guard::<Allow>().use_value(Allow).compile().await?; // MARK
/// # Ok(()) }
/// ```
const OX4_TARGET: () = ();

/// OX4: the replacement of a guard has to be a guard.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_guard::<Allow>().use_value(NotAGuard).compile().await?; // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_guard::<Allow>().use_value(Allow).compile().await?; // MARK
/// # Ok(()) }
/// ```
const OX4_REPLACEMENT: () = ();

/// OX6: an override without a replacement cannot be compiled.
///
/// ```compile_fail,E0599
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<Database>().compile().await?; // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// Test::create_testing_module::<AppModule>().override_provider::<Database>().use_value(Arc::new(Database)).compile().await?; // MARK
/// # Ok(()) }
/// ```
const OX6: () = ();

/// OX7: a module that became an application cannot be asked for providers.
///
/// ```compile_fail,E0382
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// let module = Test::create_testing_module::<AppModule>().compile().await?; let _app = module.create_application(); let _ = module.get::<Database>(); // MARK
/// # Ok(()) }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::*;
/// # use pravel_core::*;
/// # use pravel_testing::Test;
/// # struct AppModule;
/// # impl Module for AppModule {
/// #     type Imports = ();
/// #     async fn create((): ()) -> Result<Self> { Ok(Self) }
/// # }
/// # struct Database;
/// # trait Clock: Send + Sync {}
/// # struct FixedClock;
/// # impl Clock for FixedClock {}
/// # struct NotAClock;
/// # struct CatsService;
/// # struct MockCatsService;
/// # struct Allow;
/// # impl CanActivate for Allow { async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> { Ok(true) } }
/// # struct NotAGuard;
/// # async fn run() -> std::result::Result<(), AppError> {
/// let module = Test::create_testing_module::<AppModule>().compile().await?; let _ = module.get::<Database>(); let _app = module.create_application(); // MARK
/// # Ok(()) }
/// ```
const OX7: () = ();
