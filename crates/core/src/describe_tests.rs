//! The extension points for documentation: what the probes find, what a source says about its argument, what a
//! compiled route keeps of its types, and `App::on_routes` (groups T-OA-20 and T-OA-21 of the design notes).

// The probes need the extra reference: it is what puts the answer for a type without a description behind the other.
#![allow(clippy::needless_borrow)]

use std::{any::Any, cell::RefCell, sync::Arc};

use pravel_common::{
    ArgumentMetadata, BoxFuture, DefaultValuePipe, MetadataKey, OnModuleInit, ParamType,
    ParseArrayPipe, ParseIntPipe, Result, StatusCode, Validate, Value,
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

use crate::{
    __private::{
        DetectDescription as _, DetectValidate as _, PlainReturnType as _, ReturnProbe,
        SkipDescription as _, TypeProbe, ValidateProbe,
    },
    App, AppError, Controller, ControllerBuilder, Decorators, DescribedBy, Factory, HttpAdapter,
    HttpRoutes, Module, ModuleBuilder, ParamSource, ParamSources, RouteBuilder, ServeOptions,
    TypeDescription, TypeRef, Typed, Version, VersioningOptions, body, body_field, context, custom,
    header, param, payload, payload_field, query, query_all,
    test_log::Captured,
};

/// The name of the describing crate in these tests.
struct Demo;

/// Types that `Demo` can describe.
trait Described {}

impl Described for u8 {}
impl Described for Order {}

impl<T: Described + 'static> DescribedBy<Demo> for Typed<T> {
    /// Appends the name of the type to the list in `target`.
    fn describe(target: &mut dyn Any) {
        if let Some(names) = target.downcast_mut::<Vec<&'static str>>() {
            names.push(std::any::type_name::<T>());
        }
    }
}

/// A body and an answer.
#[derive(Serialize, Deserialize)]
struct Order {
    id: u8,
}

/// Returns the name that the description of the probed type writes, or `None` when it has no description.
fn described(description: Option<TypeDescription>) -> Option<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    description?.describe(&mut names);
    names.first().copied()
}

/// T-OA-21: a type that a crate describes gets a description, any other type none.
#[test]
fn the_probe_finds_the_description_of_a_type() {
    let found = described((&TypeProbe::<u8>::new()).__pravel_described());
    assert_eq!(found, Some("u8"));
    assert!(described((&TypeProbe::<String>::new()).__pravel_described()).is_none());
    let description = (&TypeProbe::<u8>::new()).__pravel_described();
    assert_eq!(
        description.map(|found| found.ty()),
        Some(TypeRef::of::<u8>())
    );
}

/// T-OA-21: the type of a `Result` is its `Ok`, and a plain type is itself.
#[test]
fn the_return_probe_looks_inside_a_result() {
    let first = (&ReturnProbe::<Result<u8>>::new().__pravel_value()).__pravel_described();
    let second = (&ReturnProbe::<core::result::Result<u8, String>>::new().__pravel_value())
        .__pravel_described();
    let third = (&ReturnProbe::<u8>::new().__pravel_value()).__pravel_described();
    let fourth = (&ReturnProbe::<Result<String>>::new().__pravel_value()).__pravel_described();
    let fifth = (&ReturnProbe::<Result<()>>::new().__pravel_value()).__pravel_described();
    assert_eq!(described(first), Some("u8"));
    assert_eq!(described(second), Some("u8"));
    assert_eq!(described(third), Some("u8"));
    assert!(described(fourth).is_none());
    assert!(described(fifth).is_none());
}

/// Returns what a source says about its argument, as the kind, the name, the type and `has_default`.
fn says(source: &impl ParamSource) -> Option<(ParamType, Option<String>, TypeRef, bool)> {
    let info = source.describe()?;
    let name = info.metadata.data.map(|name| name.into_owned());
    Some((info.metadata.kind, name, info.ty, info.has_default))
}

/// T-OA-20: the sources that read the request say where and what, the others say nothing.
#[test]
fn sources_describe_their_arguments() {
    let value = TypeRef::of::<Value>();
    assert_eq!(
        says(&param("id")),
        Some((ParamType::Param, Some("id".into()), value, false))
    );
    assert_eq!(
        says(&query_all()),
        Some((ParamType::Query, None, value, false))
    );
    assert_eq!(
        says(&header("x-key")),
        Some((ParamType::Header, Some("x-key".into()), value, false))
    );
    assert_eq!(
        says(&body_field("name").to::<Order>()),
        Some((
            ParamType::Body,
            Some("name".into()),
            TypeRef::of::<Order>(),
            false
        ))
    );
    assert_eq!(says(&body()).map(|says| says.1), Some(None));
    assert_eq!(says(&payload()), None);
    assert_eq!(says(&payload_field("id")), None);
    assert!(context().describe().is_none());
    assert!(custom(|_| Ok(1)).describe().is_none());
}

/// T-OA-20: a pipe that supplies a value is seen through `pipe` chains.
#[test]
fn defaults_are_seen_through_pipes() {
    let page = query("page")
        .pipe(DefaultValuePipe::new(1))
        .pipe(ParseIntPipe);
    let plain = query("page").pipe(ParseIntPipe);
    let tags = query("tags").pipe(ParseArrayPipe::new().items::<i64>().optional());
    let required = query("tags").pipe(ParseArrayPipe::new());
    assert_eq!(says(&page).map(|says| says.3), Some(true));
    assert_eq!(says(&plain).map(|says| says.3), Some(false));
    assert_eq!(says(&tags).map(|says| says.3), Some(true));
    assert_eq!(says(&required).map(|says| says.3), Some(false));
    let values = query("tags").pipe(ParseArrayPipe::new().optional());
    assert_eq!(says(&values).map(|says| says.3), Some(true));
    let shared = query("page").pipe(Arc::new(DefaultValuePipe::new(1)));
    assert_eq!(says(&shared).map(|says| says.3), Some(true));
}

/// A body with a rule.
#[derive(Deserialize)]
struct Checked;

impl Validate for Checked {
    /// Breaks no rule.
    fn validate(&self) -> Vec<String> {
        Vec::new()
    }
}

/// T-OA-20: a source that validates says what the source inside says.
#[test]
fn a_validating_source_describes_its_source() {
    let source = body().to::<Checked>();
    let validated = (&ValidateProbe::of(&source)).__pravel_validated(source);
    assert_eq!(
        says(&validated),
        Some((ParamType::Body, None, TypeRef::of::<Checked>(), false))
    );
}

/// The list that `push_metadata` writes in these tests.
const NOTES: MetadataKey<Vec<u8>> = MetadataKey::new("notes");

/// A module whose one handler has a list in its metadata, built in three steps.
struct Noted;

impl Module for Noted {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }

    /// Declares the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&Arc::new(Notes), ());
    }
}

/// The controller of `Noted`.
struct Notes;

impl Notes {
    /// Answers nothing.
    async fn find(self: Arc<Self>) -> Result<()> {
        Ok(())
    }
}

impl Controller for Notes {
    type Injectables = ();

    /// Declares `GET notes` with values pushed around and inside an applied set.
    fn routes((): ()) -> ControllerBuilder<Self> {
        let inner = Decorators::new().push_metadata(&NOTES, 2);
        let outer = Decorators::new()
            .push_metadata(&NOTES, 1)
            .apply(inner)
            .push_metadata(&NOTES, 3);
        let find = RouteBuilder::get("").apply(outer).handler(Notes::find);
        ControllerBuilder::new("notes").route(find)
    }
}

/// `Decorators::push_metadata` keeps the order of the values, also across `apply`.
#[tokio::test]
async fn decorators_push_to_a_list() {
    let mut app = Factory::create_with_adapter::<Noted, _>(Quiet)
        .await
        .unwrap();
    app.init().await.unwrap();
    let route = &app.routes().unwrap()[0];
    let handler = &route.descriptions().next().unwrap().handler;
    assert_eq!(handler.metadata().get(&NOTES), Some(&vec![1, 2, 3]));
}

/// T-OA-20: a tuple lists only the arguments that say something, in order.
#[test]
fn a_tuple_lists_the_arguments_that_describe_themselves() {
    let sources = (param("id"), context(), body().to::<Order>(), payload());
    let kinds: Vec<_> = sources
        .describe()
        .iter()
        .map(|info| info.metadata.kind)
        .collect();
    assert_eq!(kinds, [ParamType::Param, ParamType::Body]);
    assert!(().describe().is_empty());
    let info = ArgumentMetadata::new(ParamType::Query, None);
    assert!(!crate::ParamInfo::new(info, TypeRef::of::<u8>()).has_default);
}

thread_local! {
    /// What happened in the current test. Each test runs on its own thread.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Appends an event to the log of the current test.
fn record(event: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(event.into()));
}

/// Returns the events so far and clears the log.
fn take_log() -> Vec<String> {
    LOG.take()
}

/// Adapter that accepts the routes and serves nothing.
struct Quiet;

impl HttpAdapter for Quiet {
    type Service = ();

    /// Accepts the routes.
    fn build(self, _routes: HttpRoutes) -> Result<(), AppError> {
        Ok(())
    }

    /// Never serves.
    async fn serve(
        _service: (),
        _listener: TcpListener,
        _options: ServeOptions,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<()> {
        shutdown.await;
        Ok(())
    }
}

/// A module with one controller. Its init hook records `hook`.
struct Shop;

impl Module for Shop {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }

    /// Declares the controller and the hook.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&Arc::new(Orders), ());
        module.on_module_init(self);
    }
}

impl OnModuleInit for Shop {
    /// Records that the hook ran.
    async fn on_module_init(&self) -> Result<()> {
        record("hook");
        Ok(())
    }
}

/// The controller of the tests.
struct Orders;

impl Orders {
    /// Answers the order that was sent.
    async fn create(self: Arc<Self>, _page: i64, order: Order) -> Result<Order> {
        Ok(order)
    }
}

impl Controller for Orders {
    type Injectables = ();

    /// Declares `POST orders/:id` with its comment and a described type.
    fn routes((): ()) -> ControllerBuilder<Self> {
        let described = (&TypeProbe::<Order>::new()).__pravel_described();
        let create = RouteBuilder::post(":id")
            .params((
                query("page")
                    .pipe(DefaultValuePipe::new(1))
                    .pipe(ParseIntPipe),
                body().to::<Order>(),
            ))
            .comment(" Places an order.")
            .types(described)
            .handler(Orders::create);
        ControllerBuilder::new("orders").route(create)
    }
}

/// A module whose controller has two handlers for one route, of two versions.
struct Zoo;

impl Module for Zoo {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }

    /// Declares the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&Arc::new(Cats), ());
    }
}

/// The controller of `Zoo`.
struct Cats;

impl Cats {
    /// Answers nothing.
    async fn find(self: Arc<Self>) -> Result<()> {
        Ok(())
    }
}

impl Controller for Cats {
    type Injectables = ();

    /// Declares `GET cats` for the versions 1 and 2.
    fn routes((): ()) -> ControllerBuilder<Self> {
        let one = RouteBuilder::get("").version("1").handler(Cats::find);
        let two = RouteBuilder::get("").version("2").handler(Cats::find);
        ControllerBuilder::new("cats").route(one).route(two)
    }
}

/// Creates the application of the tests.
async fn shop() -> App<Shop, Quiet> {
    Factory::create_with_adapter::<Shop, _>(Quiet)
        .await
        .unwrap()
}

/// T-OA-20: a compiled route keeps the types, the comment, the status and the class of its handlers.
#[tokio::test]
async fn compiled_routes_keep_what_the_types_say() {
    let mut app = shop().await;
    app.init().await.unwrap();
    let route = &app.routes().unwrap()[0];
    let descriptions: Vec<_> = route.descriptions().collect();
    assert_eq!(descriptions.len(), 1);
    let description = descriptions[0];
    assert_eq!(description.handler.name(), "create");
    assert_eq!(description.class.name(), "Orders");
    assert_eq!(
        description.class.type_name(),
        std::any::type_name::<Orders>()
    );
    assert_eq!(description.status, StatusCode::CREATED);
    assert!(description.version.is_none());
    let types = &description.types;
    assert_eq!(types.comment, Some(" Places an order."));
    assert_eq!(types.returns, TypeRef::of::<Order>());
    assert_eq!(types.known.len(), 1);
    assert_eq!(types.known[0].ty(), TypeRef::of::<Order>());
    let params: Vec<_> = types
        .params
        .iter()
        .map(|info| (info.ty, info.has_default))
        .collect();
    let page = (TypeRef::of::<i64>(), true);
    assert_eq!(params, [page, (TypeRef::of::<Order>(), false)]);
}

/// T-OA-20: with versions outside the path, every handler of a route is listed, the first one first.
#[tokio::test]
async fn a_route_lists_every_handler_it_may_choose() {
    let mut app = Factory::create_with_adapter::<Zoo, _>(Quiet).await.unwrap();
    app.enable_versioning(VersioningOptions::header("x-version"));
    app.init().await.unwrap();
    let routes = app.routes().unwrap();
    assert_eq!(routes.len(), 1);
    let versions: Vec<_> = routes[0]
        .descriptions()
        .map(|d| d.version.clone())
        .collect();
    assert_eq!(
        versions,
        [Some(Version::from("1")), Some(Version::from("2"))]
    );
}

/// T-OA-20: `on_routes` runs once, before any hook, and sees the compiled routes.
#[tokio::test]
async fn on_routes_runs_before_the_hooks() {
    let mut app = shop().await;
    app.on_routes(|routes| {
        routes.iter().for_each(|route| record(route.path()));
        Ok(())
    });
    app.init().await.unwrap();
    assert_eq!(take_log(), ["/orders/:id", "hook"]);
}

/// T-OA-20: an error of `on_routes` fails `init`, as `Extension`, and no hook runs.
#[tokio::test]
async fn an_error_of_on_routes_fails_init() {
    let mut app = shop().await;
    app.on_routes(|_| Err(AppError::extension("demo", "cannot start")));
    let error = app.init().await.unwrap_err();
    assert!(matches!(error, AppError::Extension { name: "demo", .. }));
    assert_eq!(error.to_string(), "demo: cannot start");
    assert!(take_log().is_empty());
    assert!(matches!(app.init().await, Err(AppError::InitFailed)));
}

/// T-OA-20: after `init`, `on_routes` warns and the function is not called.
#[tokio::test]
async fn on_routes_after_init_warns() {
    let mut app = shop().await;
    app.init().await.unwrap();
    let (captured, _capturing) = Captured::install();
    take_log();
    app.on_routes(|_| {
        record("late");
        Ok(())
    });
    let warned = captured
        .events()
        .iter()
        .any(|(level, text)| *level == tracing::Level::WARN && text.contains("on_routes"));
    assert!(warned);
    assert!(take_log().is_empty());
}
