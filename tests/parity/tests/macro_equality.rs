//! Equality of the macro form with the hand-written one: scenarios Q1.
//!
//! The macro form is the sample application itself. The hand-written form is its 0.1 source, kept here; both use the
//! same service, guard, interceptor and database class. The sample injects their private fields, so the hand-written
//! modules create them with `Injectable::inject`; W4-f in `macro_wiring.rs` compares that with a hand-written one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use cats_app::{
    cats::{
        cats_controller::CatsController,
        cats_module::CatsModule,
        cats_service::CatsService,
        guards::roles_guard::{ROLES, RolesGuard},
    },
    common::{db_error_filter::DbErrorFilter, transform_interceptor::TransformInterceptor},
    database::{database::Database, database_module::DatabaseModule},
};
use pravel::{Injectable, prelude::*};
use pravel_parity::*;
use serde_json::json;

/// The modules and the controller of the sample application, without macros.
mod by_hand {
    use std::sync::Arc;

    use cats_app::{
        cats::{
            cats_service::CatsService,
            dto::create_cat_dto::CreateCatDto,
            guards::roles_guard::{ROLES, RolesGuard},
        },
        common::transform_interceptor::TransformInterceptor,
        database::database::{Cat, Database},
    };
    use pravel::{Injectable, prelude::*};

    /// Owns the [`Database`] and exports it.
    pub struct DatabaseModule {
        database: Arc<Database>,
    }

    impl Module for DatabaseModule {
        type Imports = ();

        /// Creates the database client, which connects later, in `on_module_init`. Never fails.
        async fn create((): Self::Imports) -> Result<Self> {
            Ok(Self {
                database: Arc::new(Database::new()),
            })
        }

        /// Registers the hooks of the database.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module
                .on_module_init(&self.database)
                .on_application_shutdown(&self.database);
        }
    }

    impl Export<Database> for DatabaseModule {
        /// Hands out the shared database.
        fn export(&self) -> Arc<Database> {
            self.database.clone()
        }
    }

    /// Owns the cats feature.
    pub struct CatsModule {
        controller: Arc<CatsController>,
        roles_guard: Arc<RolesGuard>,
    }

    impl Module for CatsModule {
        type Imports = (Arc<DatabaseModule>,);

        /// Builds the providers in dependency order. Never fails.
        async fn create((database,): Self::Imports) -> Result<Self> {
            let service = Arc::new(CatsService::inject((database.get::<Database>(),)).await?);
            Ok(Self {
                controller: Arc::new(CatsController::new(service)),
                roles_guard: Arc::new(RolesGuard::inject((Reflector,)).await?),
            })
        }

        /// Registers the controller.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(&self.controller, (self.roles_guard.clone(),));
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

        /// Returns one cat. Fails with `NotFoundException` when the id is unknown.
        async fn find_one(self: Arc<Self>, id: i64) -> Result<Cat> {
            self.cats.find_one(id).await
        }

        /// Describes one cat in a sentence: the second version of the route.
        async fn describe(self: Arc<Self>, id: i64) -> Result<String> {
            let cat = self.cats.find_one(id).await?;
            Ok(format!("{} is {} years old", cat.name, cat.age))
        }
    }

    impl Controller for CatsController {
        type Injectables = (Arc<RolesGuard>,);

        /// Describes the routes under `/cats`.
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
                .route(
                    RouteBuilder::get(":id")
                        .version("2")
                        .set_metadata(&ROLES, vec!["reader".to_owned()])
                        .params((param("id").to::<i64>(),))
                        .handler(Self::describe),
                )
        }
    }
}

/// Requests sent to every form, in order: the later ones depend on the cat created by the first.
fn requests() -> Vec<(&'static str, u16, Call)> {
    let tom = r#"{"name":"Tom","age":3}"#;
    let reader = |method, path| call(method, path).header("x-role", "reader");
    vec![
        ("create", 201, call("POST", "/cats").json(tom)),
        ("conflict", 409, call("POST", "/cats").json(tom)),
        ("read", 200, reader("GET", "/cats/1")),
        ("trailing slash", 200, reader("GET", "/cats/1/")),
        ("head", 200, reader("HEAD", "/cats/1")),
        ("missing role", 403, call("GET", "/cats/1")),
        (
            "wrong role",
            403,
            call("GET", "/cats/1").header("x-role", "x"),
        ),
        ("bad id", 400, reader("GET", "/cats/abc")),
        ("unknown id", 404, reader("GET", "/cats/99")),
        ("describe", 200, reader("GET", "/v2/cats/1")),
        ("describe without a role", 403, call("GET", "/v2/cats/1")),
        ("describe a bad id", 400, reader("GET", "/v2/cats/abc")),
        ("describe an unknown id", 404, reader("GET", "/v2/cats/99")),
        (
            "missing field",
            400,
            call("POST", "/cats").json(r#"{"name":"Tom"}"#),
        ),
        ("bad syntax", 400, call("POST", "/cats").json("{")),
        ("no body", 400, call("POST", "/cats")),
        (
            "text body",
            415,
            call("POST", "/cats").body("text/plain", tom),
        ),
        ("unknown path", 404, call("GET", "/dogs")),
        ("unknown method", 404, reader("PUT", "/cats/1")),
    ]
}

/// Name, status, content type and body of one answer.
type Row = (&'static str, u16, Option<String>, String);

/// Creates the application like the sample's `main` and sends [`requests`] to it.
async fn answers<M: Module>() -> Vec<Row> {
    let mut app = Factory::create::<M>().await.unwrap();
    app.use_global_filters(DbErrorFilter);
    app.enable_versioning(VersioningOptions::uri());
    let router = start(&mut app).await;
    let mut rows = Vec::new();
    for (name, _, request) in requests() {
        let answer = request.send(&router).await;
        let body = answer.text().to_owned();
        rows.push((name, answer.status.as_u16(), answer.content_type, body));
    }
    rows
}

/// Q1-a: both forms give the same status, content type and body for every request.
#[tokio::test]
async fn q1_a_same_answers() {
    let expected = answers::<by_hand::CatsModule>().await;
    let statuses: Vec<_> = expected.iter().map(|row| (row.0, row.1)).collect();
    let wanted: Vec<_> = requests().iter().map(|row| (row.0, row.1)).collect();
    assert_eq!(statuses, wanted);
    assert_eq!(answers::<CatsModule>().await, expected);
}

/// Returns the method and the path of every route.
async fn routes<M: Module>() -> Vec<String> {
    let mut app = Factory::create::<M>().await.unwrap();
    app.set_global_prefix("api");
    app.enable_versioning(VersioningOptions::uri());
    app.init().await.unwrap();
    let routes = app.routes().unwrap().iter();
    routes
        .map(|route| format!("{} {}", route.method(), route.path()))
        .collect()
}

/// Q1-b: both forms declare the same routes in the same order.
#[tokio::test]
async fn q1_b_same_routes() {
    let expected = [
        "POST /api/cats",
        "GET /api/cats/:id",
        "GET /api/v2/cats/:id",
    ];
    assert_eq!(routes::<by_hand::CatsModule>().await, expected);
    assert_eq!(routes::<CatsModule>().await, expected);
}

/// Returns what a global guard reads from the context: handler, class and roles.
async fn contexts<M: Module>() -> Vec<String> {
    let log = Log::new();
    let events = log.clone();
    let mut app = Factory::create::<M>().await.unwrap();
    app.enable_versioning(VersioningOptions::uri());
    app.use_global_guards(guard(move |ctx| {
        let (handler, class) = (ctx.get_handler(), ctx.get_class());
        let roles = Reflector.get(&ROLES, handler);
        let class_roles = Reflector.get(&ROLES, class);
        let names = (handler.name(), class.name());
        events.push(format!("{names:?} {roles:?} {class_roles:?}"));
        Ok(true)
    }));
    let router = start(&mut app).await;
    call("POST", "/cats").send(&router).await;
    call("GET", "/cats/1").send(&router).await;
    call("GET", "/v2/cats/1").send(&router).await;
    log.events()
}

/// Q1-c: a guard sees the same handler name, class name and metadata in both forms.
#[tokio::test]
async fn q1_c_same_context() {
    let expected = [
        r#"("create", "CatsController") None None"#,
        r#"("find_one", "CatsController") Some(["reader"]) None"#,
        r#"("describe", "CatsController") Some(["reader"]) None"#,
    ];
    assert_eq!(contexts::<by_hand::CatsModule>().await, expected);
    assert_eq!(contexts::<CatsModule>().await, expected);
}

/// Macro module importing a hand-written one. Exports what it received.
#[module(imports = [by_hand::DatabaseModule], exports = [Database])]
struct MacroOverHand;

/// Root of a macro module and the hand-written one it imports.
#[module(imports = [MacroOverHand, by_hand::DatabaseModule])]
struct MixedRoot;

/// Hand-written module importing a macro one.
struct HandOverMacro {
    database: Arc<Database>,
}

impl Module for HandOverMacro {
    type Imports = (Arc<DatabaseModule>, Arc<CatsModule>);

    /// Takes the database of the macro module. Never fails.
    async fn create((database, _cats): Self::Imports) -> Result<Self> {
        let database = database.get::<Database>();
        Ok(Self { database })
    }
}

impl Export<Database> for HandOverMacro {
    /// Hands out the database.
    fn export(&self) -> Arc<Database> {
        self.database.clone()
    }
}

/// Q1-d: modules of both forms import each other, and the provider is shared.
#[tokio::test]
async fn q1_d_mixed_imports() {
    let app = Factory::create_application_context::<HandOverMacro>().await;
    let database = app.unwrap().get::<Database>();
    assert!(database.is_connected());

    let owner = Arc::new(by_hand::DatabaseModule::create(()).await.unwrap());
    let importer = MacroOverHand::create((owner.clone(),)).await.unwrap();
    let (exported, own) = (importer.get::<Database>(), owner.get::<Database>());
    assert!(Arc::ptr_eq(&exported, &own));
    MixedRoot::create((Arc::new(importer), owner))
        .await
        .unwrap();
}

/// Hand-written module registering the macro controller.
struct HandModuleMacroController {
    controller: Arc<CatsController>,
    injectables: <CatsController as Controller>::Injectables,
}

impl Module for HandModuleMacroController {
    type Imports = (Arc<DatabaseModule>,);

    /// Builds the service, the controller and the enhancers it names, in attribute order. Never fails.
    async fn create((database,): Self::Imports) -> Result<Self> {
        let service = Arc::new(CatsService::inject((database.get::<Database>(),)).await?);
        Ok(Self {
            controller: Arc::new(CatsController::inject((service,)).await?),
            injectables: (
                Arc::new(RolesGuard::inject((Reflector,)).await?),
                Arc::new(TransformInterceptor),
                Arc::new(ParseIntPipe),
            ),
        })
    }

    /// Registers the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.controller, self.injectables.clone());
    }
}

/// Q1-e: a hand-written module can register a macro controller.
#[tokio::test]
async fn q1_e_macro_controller_in_hand_written_module() {
    let expected = answers::<by_hand::CatsModule>().await;
    assert_eq!(answers::<HandModuleMacroController>().await, expected);
}

/// Hand-written provider.
struct Greeter {
    name: Arc<String>,
}

impl Injectable for Greeter {
    type Dependencies = (Arc<String>,);

    /// Keeps the name. Never fails.
    async fn inject((name,): Self::Dependencies) -> Result<Self> {
        Ok(Self { name })
    }
}

/// Hand-written controller without enhancer classes.
struct GreetingController {
    greeter: Arc<Greeter>,
}

impl Injectable for GreetingController {
    type Dependencies = (Arc<Greeter>,);

    /// Keeps the provider. Never fails.
    async fn inject((greeter,): Self::Dependencies) -> Result<Self> {
        Ok(Self { greeter })
    }
}

impl Controller for GreetingController {
    type Injectables = ();

    /// Declares one route.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("greeting").route(RouteBuilder::get("").handler(
            |controller: Arc<Self>| async move {
                Ok::<_, Exception>(format!("Hello {}", controller.greeter.name))
            },
        ))
    }
}

/// Macro module made of hand-written classes.
#[module(
    controllers = [GreetingController],
    providers = [Greeter, { provide: String, use_value: "Tom".to_owned() }],
)]
struct GreetingModule;

/// Q1-f: a macro module lists a hand-written controller and a hand-written provider.
#[tokio::test]
async fn q1_f_hand_written_classes_in_macro_module() {
    let router = serve::<GreetingModule>().await;
    let answer = call("GET", "/greeting").send(&router).await;
    assert_eq!(answer.plain(), (200, "Hello Tom"));
}

/// Q1-h: names of handlers have no `r#` in either form, as in NestJS, where a method can be
/// called `type`.
#[tokio::test]
async fn q1_h_raw_identifier_as_handler_name() {
    /// Macro form.
    #[injectable]
    struct Raw;

    #[controller("macro")]
    impl Raw {
        /// Returns the name of the handler.
        #[get]
        async fn r#type(&self, #[context] ctx: ExecutionContext) -> String {
            ctx.get_handler().name().to_owned()
        }
    }

    /// Hand-written form.
    struct RawByHand;

    #[injectable]
    impl RawByHand {
        /// Creates the controller.
        fn new() -> Self {
            Self
        }

        /// Returns the name of the handler.
        async fn r#type(self: Arc<Self>, ctx: ExecutionContext) -> Result<String> {
            Ok(ctx.get_handler().name().to_owned())
        }
    }

    impl Controller for RawByHand {
        type Injectables = ();

        /// Declares one route.
        fn routes((): ()) -> ControllerBuilder<Self> {
            let route = RouteBuilder::get("").params((context(),));
            ControllerBuilder::new("by-hand").route(route.handler(Self::r#type))
        }
    }

    /// Serves both.
    #[module(controllers = [Raw, RawByHand])]
    struct RawModule;

    let router = serve::<RawModule>().await;
    let with_macros = call("GET", "/macro").send(&router).await;
    let by_hand = call("GET", "/by-hand").send(&router).await;
    let names = json!([with_macros.text(), by_hand.text()]);
    assert_eq!(names, json!(["type", "type"]));
}
