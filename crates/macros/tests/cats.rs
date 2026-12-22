//! The cats feature written twice, by hand and with macros, must behave the same.

mod common;

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicI64, Ordering},
};

use common::{request, send, service};
use pravel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Roles allowed to call a route.
pub static ROLES: MetadataKey<Vec<String>> = MetadataKey::new("roles");

/// A stored cat.
#[derive(Debug, Clone, Serialize)]
pub struct Cat {
    /// Primary key.
    pub id: i64,
    /// Name.
    pub name: String,
}

/// Body of `POST /cats`.
#[derive(Debug, Deserialize)]
pub struct CreateCatDto {
    /// Name.
    pub name: String,
}

/// Stand-in for a database client.
#[derive(Default)]
pub struct Database {
    connected: AtomicBool,
    next_id: AtomicI64,
}

#[injectable]
impl Database {
    /// Creates a client that is not connected.
    pub fn new() -> Self {
        Self::default()
    }
}

impl OnModuleInit for Database {
    /// Connects. Never fails.
    async fn on_module_init(&self) -> Result<()> {
        self.connected.store(true, Ordering::SeqCst);
        Ok(())
    }
}

impl OnApplicationShutdown for Database {
    /// Disconnects. Never fails.
    async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
        self.connected.store(false, Ordering::SeqCst);
        Ok(())
    }
}

/// Business logic of the feature.
pub struct CatsService {
    database: Arc<Database>,
}

#[injectable]
impl CatsService {
    /// Creates the service with its dependency.
    pub fn new(database: Arc<Database>) -> Self {
        Self { database }
    }

    /// Stores a cat. Fails with 409 for the name `taken`, and with 503 while the database is not connected.
    pub async fn create(&self, dto: CreateCatDto) -> Result<Cat> {
        if !self.database.connected.load(Ordering::SeqCst) {
            return Err(ServiceUnavailableException::new("not connected").into());
        }
        if dto.name == "taken" {
            return Err(ConflictException::new("Already exists").into());
        }
        let id = self.database.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(Cat { id, name: dto.name })
    }

    /// Returns a cat. Fails with 404 for an id above 10.
    pub async fn find_one(&self, id: i64) -> Result<Cat> {
        if id > 10 {
            return Err(NotFoundException::new(format!("Cat {id} not found")).into());
        }
        let name = "Tom".to_owned();
        Ok(Cat { id, name })
    }
}

/// Rejects callers without a role the route asks for.
pub struct RolesGuard {
    reflector: Reflector,
}

#[injectable]
impl RolesGuard {
    /// Creates the guard.
    pub fn new(reflector: Reflector) -> Self {
        Self { reflector }
    }
}

impl CanActivate for RolesGuard {
    /// Allows the request when no role is required or the caller has one. Fails outside HTTP.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let Some(roles) = self
            .reflector
            .get_all_and_override(&ROLES, &[ctx.get_handler(), ctx.get_class()])
        else {
            return Ok(true);
        };
        let request = ctx.switch_to_http()?.get_request();
        let role = request.headers().get("x-role");
        Ok(role.is_some_and(|role| roles.iter().any(|allowed| role == allowed.as_str())))
    }
}

/// Wraps every reply, with the names of the class and the handler.
#[injectable]
pub struct TransformInterceptor;

impl Interceptor for TransformInterceptor {
    /// Runs the handler and wraps its data. Fails when the handler fails.
    async fn intercept(&self, ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let handler = ctx.get_handler().name().to_owned();
        let reply = next.handle().await?;
        reply.map_data(|data| json!({ "handler": handler, "data": data }))
    }
}

/// The feature by hand.
mod by_hand {
    use super::*;

    /// Owns the database.
    pub struct DatabaseModule {
        database: Arc<Database>,
    }

    impl Module for DatabaseModule {
        type Imports = ();

        /// Creates the client. Never fails.
        async fn create((): Self::Imports) -> Result<Self> {
            let database = Arc::new(Database::new());
            Ok(Self { database })
        }

        /// Registers the hooks of the client.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module
                .on_module_init(&self.database)
                .on_application_shutdown(&self.database);
        }
    }

    impl Export<Database> for DatabaseModule {
        /// Returns the shared client.
        fn export(&self) -> Arc<Database> {
            self.database.clone()
        }
    }

    /// Owns the feature.
    pub struct CatsModule {
        controller: Arc<CatsController>,
        roles_guard: Arc<RolesGuard>,
        database: Arc<Database>,
    }

    impl Module for CatsModule {
        type Imports = (Arc<DatabaseModule>,);

        /// Creates the providers in dependency order. Never fails.
        async fn create((database,): Self::Imports) -> Result<Self> {
            let database = database.get::<Database>();
            let service = Arc::new(CatsService::new(database.clone()));
            Ok(Self {
                controller: Arc::new(CatsController::new(service)),
                roles_guard: Arc::new(RolesGuard::new(Reflector)),
                database,
            })
        }

        /// Registers the controller.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(&self.controller, (self.roles_guard.clone(),));
        }
    }

    impl Export<Database> for CatsModule {
        /// Returns the shared client.
        fn export(&self) -> Arc<Database> {
            self.database.clone()
        }
    }

    /// Serves `/cats`.
    pub struct CatsController {
        cats: Arc<CatsService>,
    }

    impl CatsController {
        /// Creates the controller with its dependency.
        pub fn new(cats: Arc<CatsService>) -> Self {
            Self { cats }
        }

        /// Creates a cat. Fails when the name is taken.
        async fn create(self: Arc<Self>, dto: CreateCatDto) -> Result<Cat> {
            self.cats.create(dto).await
        }

        /// Returns one cat. Fails when the id is unknown.
        async fn find_one(self: Arc<Self>, id: i64) -> Result<Cat> {
            self.cats.find_one(id).await
        }
    }

    impl Controller for CatsController {
        type Injectables = (Arc<RolesGuard>,);

        /// Describes the routes.
        fn routes((roles_guard,): Self::Injectables) -> ControllerBuilder<Self> {
            ControllerBuilder::new("cats")
                .use_guards(roles_guard)
                .use_interceptors(TransformInterceptor)
                .route(
                    RouteBuilder::post("")
                        .params((body().to::<CreateCatDto>(),))
                        .handler(Self::create),
                )
                .route(
                    RouteBuilder::get(":id")
                        .set_metadata(&ROLES, vec!["reader".to_owned()])
                        .params((param("id").pipe(ParseIntPipe),))
                        .handler(Self::find_one),
                )
        }
    }
}

/// The feature with macros.
mod with_macros {
    use super::*;

    /// Owns the database.
    #[module(providers = [Database], exports = [Database])]
    pub struct DatabaseModule;

    /// Owns the feature.
    #[module(
        imports = [DatabaseModule],
        controllers = [CatsController],
        providers = [CatsService],
        exports = [Database],
    )]
    pub struct CatsModule;

    /// Serves `/cats`.
    pub struct CatsController {
        cats: Arc<CatsService>,
    }

    #[controller("cats")]
    #[use_guards(RolesGuard)]
    #[use_interceptors(TransformInterceptor)]
    impl CatsController {
        /// Creates the controller with its dependency.
        pub fn new(cats: Arc<CatsService>) -> Self {
            Self { cats }
        }

        /// Creates a cat. Fails when the name is taken.
        #[post]
        pub async fn create(&self, #[body] dto: CreateCatDto) -> Result<Cat> {
            self.cats.create(dto).await
        }

        /// Returns one cat. Fails when the id is unknown.
        #[get(":id")]
        #[set_metadata(ROLES, vec!["reader".to_owned()])]
        pub async fn find_one(&self, #[param("id", ParseIntPipe)] id: i64) -> Result<Cat> {
            self.cats.find_one(id).await
        }
    }
}

/// Every request gets the same status, content type and body from both forms.
#[tokio::test]
async fn same_answers() {
    let by_hand = service::<by_hand::CatsModule>().await;
    let with_macros = service::<with_macros::CatsModule>().await;
    let reader = [("x-role", "reader")];
    let none: [(&str, &str); 0] = [];
    for (method, path, body, headers, status) in [
        ("POST", "/cats", r#"{"name":"Tom"}"#, &none[..], 201),
        ("POST", "/cats", r#"{"name":"taken"}"#, &none, 409),
        ("POST", "/cats", r#"{"title":1}"#, &none, 400),
        ("POST", "/cats", "{", &none, 400),
        ("GET", "/cats/1", "", &reader, 200),
        ("GET", "/cats/11", "", &reader, 404),
        ("GET", "/cats/abc", "", &reader, 400),
        ("GET", "/cats/1", "", &none, 403),
        ("GET", "/dogs", "", &none, 404),
        ("PUT", "/cats/1", "", &reader, 404),
    ] {
        let expected = send(&by_hand, request(method, path, body, headers)).await;
        let actual = send(&with_macros, request(method, path, body, headers)).await;
        assert_eq!(expected.0.as_u16(), status, "{method} {path} {body}");
        assert_eq!(actual, expected, "{method} {path} {body}");
    }
}

/// The macro module shares one database, and connects and disconnects it like the hand-written one.
#[tokio::test]
async fn same_lifecycle() {
    let mut by_hand = Factory::create::<by_hand::CatsModule>().await.unwrap();
    let mut with_macros = Factory::create::<with_macros::CatsModule>().await.unwrap();
    let databases = [by_hand.get::<Database>(), with_macros.get::<Database>()];
    let connected = || {
        databases
            .each_ref()
            .map(|one| one.connected.load(Ordering::SeqCst))
    };
    assert_eq!(connected(), [false, false]);
    by_hand.init().await.unwrap();
    with_macros.init().await.unwrap();
    assert_eq!(connected(), [true, true]);
    by_hand.close().await.unwrap();
    with_macros.close().await.unwrap();
    assert_eq!(connected(), [false, false]);
}
