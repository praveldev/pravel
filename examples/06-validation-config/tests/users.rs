//! Settings and rules, with variables of the test instead of the environment.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_config::ConfigService;
use pravel_testing::{Test, request};
use serde_json::json;
use validation_config::app_module::AppModule;

/// A good body is accepted until the limit, and a bad one lists every broken rule.
#[tokio::test]
async fn rules_and_limit_apply() {
    let variables = ConfigService::from_vars([("APP_NAME", "Test"), ("MAX_USERS", "1")]);
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<ConfigService>()
        .use_value(Arc::new(variables))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let bad = json!({ "name": "", "email": "no", "age": 7 });
    let refused = agent.post("/users").json(bad).send().await.unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let messages = refused.json::<Value>().unwrap();
    assert_eq!(
        messages
            .pointer("/message")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(3)
    );

    let good = json!({ "name": "Ada", "email": "ada@example.com", "age": 36 });
    let first = agent
        .post("/users")
        .json(good.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(first.text(), "Test: welcome Ada (ada@example.com), user 1");
    let second = agent.post("/users").json(good).send().await.unwrap();
    assert_eq!(second.status, StatusCode::CONFLICT);
    app.close().await.unwrap();
}
