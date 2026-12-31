//! Login and the protected route, without a port.

#![allow(clippy::unwrap_used)]

use auth_jwt::app_module::AppModule;
use pravel::prelude::*;
use pravel_testing::{Test, request};
use serde_json::json;

/// The profile needs the token that a right password gives.
#[tokio::test]
async fn login_then_profile() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let anonymous = agent.get("/auth/profile").send().await.unwrap();
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    let wrong = json!({ "username": "john", "password": "no" });
    let refused = agent.post("/auth/login").json(wrong).send().await.unwrap();
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    let empty = json!({ "username": "john", "password": "" });
    let invalid = agent.post("/auth/login").json(empty).send().await.unwrap();
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);

    let right = json!({ "username": "john", "password": "changeme" });
    let login = agent.post("/auth/login").json(right).send().await.unwrap();
    assert_eq!(login.status, StatusCode::OK);
    let body = login.json::<Value>().unwrap();
    let token = body.get("access_token").and_then(Value::as_str).unwrap();
    let profile = agent
        .get("/auth/profile")
        .header("authorization", &format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        profile.json::<Value>().unwrap(),
        json!({ "sub": "1", "username": "john" })
    );
    app.close().await.unwrap();
}
