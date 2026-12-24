//! One application that imports the extension crates together: config, validation, auth, throttler, cache,
//! event-emitter, cqrs, schedule and openapi. It starts, answers over a socket and shuts down.
//!
//! Nothing here was recorded from NestJS: it checks that the crates live together, and the order of P1 to P6 with
//! the guards and the interceptor that they bring.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use pravel::{ModuleOptions, prelude::*};
use pravel_auth::{AuthGuard, Strategy, public};
use pravel_cache::{CacheInterceptor, CacheModule};
use pravel_config::{ConfigFeature, ConfigModule, EnvReader, FromEnv};
use pravel_cqrs::{Command, CommandBus, CqrsModule, command_handler};
use pravel_event_emitter::{EventEmitter, EventEmitterModule, on_event};
use pravel_openapi::{DocumentBuilder, JsonSchema, SwaggerModule};
use pravel_parity::*;
use pravel_schedule::{ScheduleModule, interval};
use pravel_throttler::{Throttler, ThrottlerGuard, ThrottlerModule, ThrottlerOptions};
use pravel_validation::Validate;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

/// The settings of the application.
pub struct Settings {
    name: String,
}

impl FromEnv for Settings {
    /// Reads the name of the package, which cargo sets for every test.
    fn from_env(env: &mut EnvReader<'_>) -> Option<Self> {
        let name = env.required("CARGO_PKG_NAME")?;
        Some(Self { name })
    }
}

/// A generous limit.
pub struct Limits;

impl ModuleOptions for Limits {
    type Options = ThrottlerOptions;
    type Imports = ();

    /// Returns the limit.
    async fn create((): ()) -> Result<ThrottlerOptions> {
        Ok(ThrottlerOptions::new([Throttler::new(
            100,
            Duration::from_secs(60),
        )]))
    }
}

/// Allows every request that has `x-user`.
pub struct ByHeader;

#[injectable]
impl ByHeader {
    /// Creates the strategy.
    fn new() -> Self {
        Self
    }
}

impl Strategy for ByHeader {
    type User = String;

    /// Returns the caller of `x-user`.
    async fn authenticate(&self, ctx: &ExecutionContext) -> Result<Option<String>> {
        let http = ctx.switch_to_http()?;
        let value = http.get_request().headers().get("x-user");
        Ok(value
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned))
    }
}

/// A new order.
#[derive(Deserialize, JsonSchema, Validate)]
pub struct CreateOrder {
    #[is_not_empty]
    name: String,
}

/// An order.
#[derive(Serialize, JsonSchema)]
pub struct Order {
    name: String,
}

/// Places an order.
pub struct Place(String);
impl Command for Place {
    type Output = String;
}

/// The handler of the command, a listener and a job.
#[injectable]
impl Orders {
    /// Takes the settings and the emitter.
    fn constructor(settings: Settings, events: EventEmitter);

    /// Places the order and tells the listeners.
    #[command_handler]
    async fn place(command: Place) -> Result<String> {
        self.events.emit_async("order.placed", ()).await;
        Ok(format!("{} of {}", command.0, self.settings.name))
    }

    /// Records the event.
    #[on_event("order.placed")]
    fn audit() {
        record("event");
    }

    /// A job that is far away.
    #[interval(3_600_000)]
    fn tick() {}
}

/// The routes.
#[controller("orders")]
#[use_interceptors(CacheInterceptor)]
impl OrdersApi {
    /// Takes the bus.
    fn constructor(commands: CommandBus<Place>);

    /// Places an order.
    #[post]
    async fn create(dto: CreateOrder) -> Result<Order> {
        let name = self.commands.execute(Place(dto.name)).await?;
        Ok(Order { name })
    }

    /// A cached and public route.
    #[get]
    #[apply(public())]
    fn list() -> Vec<Order> {
        record("list");
        Vec::new()
    }
}

/// The application.
#[module(
    imports = [
        ConfigModule, ConfigFeature<Settings>, ThrottlerModule<Limits>, CacheModule,
        EventEmitterModule, CqrsModule, ScheduleModule,
    ],
    controllers = [OrdersApi],
    providers = [
        ByHeader, Orders,
        { provide: APP_GUARD, use_class: ThrottlerGuard<Limits> },
        { provide: APP_GUARD, use_class: AuthGuard<ByHeader> },
    ],
)]
struct AppModule;

/// The application starts, each crate does its part over a socket, and it shuts down.
#[tokio::test]
async fn every_crate_together_starts_answers_and_shuts_down() {
    start_journal();
    let mut app = Factory::create::<AppModule>().await.unwrap();
    let config = DocumentBuilder::new().set_title("All").build();
    SwaggerModule::setup("api", &mut app, config);
    app.init().await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stop = app.shutdown_handle();
    let serving = tokio::spawn(app.listen(listener));

    let document = within("document", exchange(address, "GET", "/api-json", &[])).await;
    assert_eq!(document.status, 200);
    assert!(
        document.text().contains("OrdersApi_create"),
        "{}",
        document.text()
    );

    let first = within("list", exchange(address, "GET", "/orders", &[])).await;
    let second = within("list again", exchange(address, "GET", "/orders", &[])).await;
    assert_eq!(
        (first.header("x-cache"), second.header("x-cache")),
        (Some("MISS"), Some("HIT"))
    );
    assert_eq!(second.header("x-ratelimit-limit"), Some("100"));

    let refused = within("refused", exchange(address, "POST", "/orders", &[])).await;
    assert_eq!(refused.status, 401);

    let router_answer = within("post", post(address, r#"{"name":""}"#)).await;
    assert!(router_answer.contains("400 Bad Request"), "{router_answer}");
    assert!(
        router_answer.contains("name should not be empty"),
        "{router_answer}"
    );
    let router_answer = within("post", post(address, r#"{"name":"tea"}"#)).await;
    assert!(router_answer.contains("201 Created"), "{router_answer}");
    assert!(
        router_answer.contains("tea of pravel-parity"),
        "{router_answer}"
    );
    assert_eq!(take_journal(), ["list", "event"]);

    stop.shutdown();
    within("shutdown", serving).await.unwrap().unwrap();
}

/// Sends `POST /orders` as a known caller and returns the whole answer.
async fn post(address: std::net::SocketAddr, body: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!(
        "POST /orders HTTP/1.1\r\nhost: test\r\nconnection: close\r\nx-user: ann\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}
