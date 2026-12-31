//! What the tests share. Each test file is a program of its own and uses a part of it.
// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(dead_code, clippy::unwrap_used)]

use std::sync::{Mutex, PoisonError};

use pravel::prelude::*;
use pravel_auth::{JwtOptions, JwtService};
use pravel_config::ConfigService;
use pravel_orm::{Database, sea_orm::SqlxPostgresConnector};
use pravel_testing::{Test, TestMicroservice, TestResponse, request};
use serde_json::json;
use shop::{
    app_module::AppModule,
    auth::{Claims, Jwt},
    config::Config,
    database::MainDb,
    fulfilment::{FulfilmentModule, Shop},
    messages::{SHIPMENT_DISPATCHED, ShipmentDispatched},
    shipping::Fulfilment,
    users::Role,
};
use sqlx::PgPool;

/// The shop under test.
pub type Shopfront = App<AppModule, AxumAdapter>;

/// Returns fixed settings. The secret is a test value, and nothing listens at the addresses.
pub fn test_config() -> Config {
    let address = "127.0.0.1:1";
    ConfigService::from_vars([
        ("DATABASE_URL", "postgres://127.0.0.1:1/unused"),
        ("JWT_SECRET", "test-secret-test-secret-test-secret"),
        ("SHOP_HTTP_ADDRESS", address),
        ("SHOP_TCP_ADDRESS", address),
        ("FULFILMENT_TCP_ADDRESS", address),
    ])
    .read()
    .unwrap()
}

/// Creates the shop on the database of a test, with fixed settings and the given fulfilment service.
/// Panics when an override replaces nothing or a hook fails.
pub async fn shop(pool: PgPool, fulfilment: ClientProxy<Fulfilment>) -> Shopfront {
    let mut app = Test::create_testing_module::<AppModule>()
        .override_provider::<Config>()
        .use_value(Arc::new(test_config()))
        .override_provider::<Database<MainDb>>()
        .use_value(database(pool))
        .override_provider::<ClientProxy<Fulfilment>>()
        .use_value(Arc::new(fulfilment))
        .compile()
        .await
        .unwrap()
        .create_application();
    app.init().await.unwrap();
    app
}

/// Wraps the pool of a test as the database of the shop, which connects nowhere else and runs no migrations.
pub fn database(pool: PgPool) -> Arc<Database<MainDb>> {
    let connection = SqlxPostgresConnector::from_sqlx_postgres_pool(pool);
    Arc::new(Database::from_connection(connection))
}

/// Creates the shop with a fulfilment service that cannot be reached, for tests that place no order.
pub async fn shop_alone(pool: PgPool) -> Shopfront {
    shop(pool, ClientProxy::new(TcpClient::new("127.0.0.1", 1))).await
}

/// Returns the pool of a database that does not exist. It connects on first use, which must not happen.
pub fn no_database() -> PgPool {
    PgPool::connect_lazy("postgres://127.0.0.1:1/unused").unwrap()
}

/// Signs a token for a user, as a login does.
pub fn token(id: i64, role: Role) -> String {
    let secret = test_config().jwt_secret.expose().clone();
    let jwt = JwtService::<Jwt>::new(Arc::new(JwtOptions::secret(secret))).unwrap();
    let claims = Claims {
        sub: id.to_string(),
        role,
    };
    format!("Bearer {}", jwt.sign(&claims).unwrap())
}

/// Stores a customer without a usable password and returns a token.
pub async fn customer(pool: &PgPool, email: &str) -> String {
    let sql = "INSERT INTO users (email, password_hash) VALUES ($1, '-') RETURNING id";
    let id = sqlx::query_scalar(sql)
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap();
    token(id, Role::Customer)
}

/// Stores a product with a price of 1000 cents and returns its id.
pub async fn product(pool: &PgPool, name: &str, stock: i64) -> i64 {
    let sql = "INSERT INTO products (name, price_cents, stock) VALUES ($1, 1000, $2) RETURNING id";
    let insert = sqlx::query_scalar(sql).bind(name).bind(stock);
    insert.fetch_one(pool).await.unwrap()
}

/// Returns the result of a query with one number.
pub async fn number(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

/// Sends `GET path` with a token, which may be empty.
pub async fn get(app: &Shopfront, path: &str, token: &str) -> TestResponse {
    let get = request(app).get(path).header("authorization", token);
    get.send().await.unwrap()
}

/// Sends `POST path` with a token, which may be empty, and a JSON body.
pub async fn post(app: &Shopfront, path: &str, token: &str, body: Value) -> TestResponse {
    let post = request(app).post(path).header("authorization", token);
    post.json(body).send().await.unwrap()
}

/// Orders one piece of each product, to a country.
pub async fn order(app: &Shopfront, token: &str, country: &str, products: &[i64]) -> TestResponse {
    let items = products
        .iter()
        .map(|id| json!({ "product_id": id, "quantity": 1 }));
    let body = json!({ "country": country, "items": items.collect::<Vec<_>>() });
    post(app, "/orders", token, body).await
}

/// The tracking codes, in order.
#[derive(Default)]
pub struct Codes(Mutex<Vec<String>>);

/// Stands in for the shop: notes the shipments it is told about.
#[controller]
impl ShopFake {
    fn constructor(dispatched: Codes);

    /// Notes a shipment.
    #[event_pattern(SHIPMENT_DISPATCHED)]
    pub fn dispatched(#[payload] event: ShipmentDispatched) {
        let mut codes = self
            .dispatched
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        codes.push(event.tracking_code);
    }
}

/// Owns the stand-in.
#[module(
    controllers = [ShopFake],
    providers = [{ provide: Codes, use_value: Codes::default() }],
)]
pub struct ShopFakeModule;

/// The real fulfilment service in memory, which reports to a [`ShopFake`].
pub struct Fakes {
    fulfilment: TestMicroservice,
    shop: TestMicroservice,
    codes: Arc<Codes>,
}

impl Fakes {
    /// Starts both services. Panics when one does not start.
    pub async fn start() -> Self {
        let shop = Test::create_testing_module::<ShopFakeModule>()
            .compile()
            .await
            .unwrap();
        let codes = shop.get::<Codes>().unwrap();
        let shop = shop.start_microservice().await.unwrap();
        let fulfilment = Test::create_testing_module::<FulfilmentModule>()
            .override_provider::<ClientProxy<Shop>>()
            .use_value(Arc::new(shop.client()))
            .compile()
            .await
            .unwrap();
        let fulfilment = fulfilment.start_microservice().await.unwrap();
        Self {
            fulfilment,
            shop,
            codes,
        }
    }

    /// Returns a client of the fulfilment service.
    pub fn client(&self) -> ClientProxy<Fulfilment> {
        self.fulfilment.client()
    }

    /// Returns the tracking codes that the shop was told.
    pub fn dispatched(&self) -> Vec<String> {
        self.codes
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Stops both services. Panics when a shutdown hook fails.
    pub async fn close(self) {
        self.fulfilment.close().await.unwrap();
        self.shop.close().await.unwrap();
    }
}
