//! The texts of generated files. They are in `rustfmt` format and every function in them has a `///` description.

/// The `Cargo.toml` of a new application. `pravel` and `pravel_testing` are complete dependency values such as
/// `{ path = '/x/crates/pravel' }` or `"0.1.0"`.
pub fn cargo_toml(package: &str, pravel: &str, pravel_testing: &str) -> String {
    format!(
        r#"[package]
name = "{package}"
version = "0.1.0"
edition = "2024"

[dependencies]
pravel = {pravel}
tracing-subscriber = {{ version = "0.3", default-features = false, features = ["fmt"] }}

[dev-dependencies]
pravel-testing = {pravel_testing}
tokio = {{ version = "1", features = ["macros", "rt"] }}
"#
    )
}

/// The `.vscode/settings.json` of a new application: the editor hides the files that `pravel` commands replace. The
/// files stay on disk, so every tool works.
pub fn vscode_settings() -> String {
    "{\n  \"files.exclude\": {\n    \"Cargo.toml\": true,\n    \"Cargo.lock\": true,\n    \"target\": true\n  }\n}\n"
        .to_owned()
}

/// The `.gitignore` of a new application.
pub fn gitignore() -> String {
    "/target\n".to_owned()
}

/// The `src/main.rs` of a new application whose library is `krate`.
pub fn main_rs(krate: &str) -> String {
    format!(
        r#"//! Entry point of the application.

use pravel::prelude::*;

use {krate}::app_module::AppModule;

/// Installs the logger, then serves the application on port 3000 until SIGINT or SIGTERM. Fails when initialization
/// or serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {{
    // pravel logs through `tracing`; nothing is printed without a subscriber such as this one.
    tracing_subscriber::fmt().init();
    let mut app = Factory::create::<AppModule>().await?;
    app.enable_shutdown_hooks();
    app.listen(3000).await
}}
"#
    )
}

/// The `src/lib.rs` of a new application.
pub fn lib_rs() -> String {
    "//! The application. The code lives in a library, so that both `main.rs` and the tests can use it.\n\n\
     pub mod app_controller;\npub mod app_module;\npub mod app_service;\n"
        .to_owned()
}

/// The `src/app_module.rs` of a new application.
pub fn app_module_rs() -> String {
    r#"//! Root module.

use pravel::prelude::*;

use crate::{app_controller::AppController, app_service::AppService};

/// Root module. It gathers the controllers, providers and other modules of the application.
#[module(controllers = [AppController], providers = [AppService])]
pub struct AppModule;
"#
    .to_owned()
}

/// The `src/app_controller.rs` of a new application.
pub fn app_controller_rs() -> String {
    r#"//! HTTP routes of the application.

use pravel::prelude::*;

use crate::app_service::AppService;

/// Serves `/`.
#[controller("")]
impl AppController {
    fn constructor(app_service: AppService);

    /// Answers `GET /` with the greeting of the service.
    #[get]
    pub fn get_hello() -> String {
        self.app_service.get_hello()
    }
}
"#
    .to_owned()
}

/// The `src/app_service.rs` of a new application.
pub fn app_service_rs() -> String {
    r#"//! Business logic of the application.

use pravel::prelude::*;

/// Provides the greeting that the controller returns.
#[injectable]
impl AppService {
    /// Returns the greeting.
    pub fn get_hello(&self) -> String {
        "Hello World!".to_owned()
    }
}
"#
    .to_owned()
}

/// The `tests/app.rs` of a new application whose library is `krate`.
pub fn app_test_rs(krate: &str) -> String {
    format!(
        r#"//! Tests the application in process: no port is opened.

use pravel_testing::{{Test, request}};

use {krate}::app_module::AppModule;

/// `GET /` answers with the greeting.
#[tokio::test]
async fn get_root_returns_hello_world() {{
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let response = request(&app).get("/").send().await.unwrap();
    assert_eq!(response.text(), "Hello World!");
    app.close().await.unwrap();
}}
"#
    )
}

/// The `src/<snake>/mod.rs` of a new feature: it lists the files of the folder and exports their types.
pub fn feature_mod_rs(snake: &str, pascal: &str) -> String {
    format!(
        r#"//! The {snake} feature. This file lists the files of the folder and exports their types, like an `index.ts`.

pub mod {snake}_module;

pub use self::{snake}_module::{pascal}Module;
"#
    )
}

/// The `src/<snake>/<snake>_module.rs` of a new feature.
pub fn feature_module_rs(snake: &str, pascal: &str) -> String {
    format!(
        r#"//! Module of the {snake} feature.

use pravel::prelude::*;

/// Owns the {snake} feature.
#[module()]
pub struct {pascal}Module;
"#
    )
}

/// The `src/<snake>/<snake>_controller.rs` of a new feature, serving the route `kebab`.
pub fn feature_controller_rs(snake: &str, pascal: &str, kebab: &str) -> String {
    format!(
        r#"//! HTTP routes of the {snake} feature.

use pravel::prelude::*;

/// Serves `/{kebab}`.
#[controller("{kebab}")]
impl {pascal}Controller {{}}
"#
    )
}

/// The `src/<snake>/<snake>_service.rs` of a new feature.
pub fn feature_service_rs(snake: &str, pascal: &str) -> String {
    format!(
        r#"//! Business logic of the {snake} feature.

use pravel::prelude::*;

/// Business logic of the {snake} feature.
#[injectable]
impl {pascal}Service {{}}
"#
    )
}

/// The `src/<feature>/<snake>.rs` of a new provider.
pub fn provider_rs(feature: &str, pascal: &str) -> String {
    format!(
        r#"//! `{pascal}`, a provider of the {feature} feature.

use pravel::prelude::*;

/// A provider of the {feature} feature.
#[injectable]
impl {pascal} {{}}
"#
    )
}

/// The `src/<feature>/guards/mod.rs` of a feature that gets its first guard.
pub fn guards_mod_rs(feature: &str, snake: &str, pascal: &str) -> String {
    format!(
        r#"//! Guards of the {feature} feature.

pub mod {snake}_guard;

pub use self::{snake}_guard::{pascal}Guard;
"#
    )
}

/// The `src/<feature>/guards/<snake>_guard.rs` of a new guard.
pub fn guard_rs(feature: &str, pascal: &str) -> String {
    format!(
        r#"//! `{pascal}Guard`, a guard of the {feature} feature.

use pravel::prelude::*;

/// Decides who may call the routes it is used on. It lets everybody in until `can_activate` is written.
#[injectable]
impl CanActivate for {pascal}Guard {{
    /// Allows every request.
    async fn can_activate(_ctx: &ExecutionContext) -> Result<bool> {{
        Ok(true)
    }}
}}
"#
    )
}

/// The `src/<snake>/mod.rs` of a new resource.
pub fn resource_mod_rs(snake: &str, pascal: &str) -> String {
    format!(
        r#"//! The {snake} feature. This file lists the files of the folder and exports their types, like an `index.ts`.

pub mod {snake}_controller;
pub mod {snake}_module;
pub mod {snake}_service;

pub use self::{snake}_controller::{pascal}Controller;
pub use self::{snake}_module::{pascal}Module;
pub use self::{snake}_service::{pascal}Service;
"#
    )
}

/// The `src/<snake>/<snake>_module.rs` of a new resource, which lists its controller and service.
pub fn resource_module_rs(snake: &str, pascal: &str) -> String {
    format!(
        r#"//! Module of the {snake} feature.

use pravel::prelude::*;

use super::{pascal}Controller;
use super::{pascal}Service;

/// Owns the {snake} feature.
#[module(controllers = [{pascal}Controller], providers = [{pascal}Service])]
pub struct {pascal}Module;
"#
    )
}

/// The `src/<snake>/<snake>_controller.rs` of a new resource, with one route that asks the service.
pub fn resource_controller_rs(snake: &str, pascal: &str, kebab: &str) -> String {
    format!(
        r#"//! HTTP routes of the {snake} feature.

use pravel::prelude::*;

use super::{pascal}Service;

/// Serves `/{kebab}`.
#[controller("{kebab}")]
impl {pascal}Controller {{
    fn constructor({snake}_service: {pascal}Service);

    /// Answers `GET /{kebab}`.
    #[get]
    pub fn find_all() -> String {{
        self.{snake}_service.find_all()
    }}
}}
"#
    )
}

/// The `src/<snake>/<snake>_service.rs` of a new resource, with the method behind that route.
pub fn resource_service_rs(snake: &str, pascal: &str, kebab: &str) -> String {
    format!(
        r#"//! Business logic of the {snake} feature.

use pravel::prelude::*;

/// Business logic of the {snake} feature.
#[injectable]
impl {pascal}Service {{
    /// Returns the text of the first route.
    pub fn find_all(&self) -> String {{
        "This action returns all {kebab}".to_owned()
    }}
}}
"#
    )
}
