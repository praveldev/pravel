//! What leaves the server, without a port.

#![allow(clippy::unwrap_used)]

use pravel::prelude::*;
use pravel_testing::{Test, request};
use serde_json::json;
use serializer::app_module::AppModule;

/// The password never leaves, the role is a name, and the email is for administrators.
#[tokio::test]
async fn fields_are_hidden_and_reshaped() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let public = agent.get("/users/me").send().await.unwrap();
    assert_eq!(
        public.json::<Value>().unwrap(),
        json!({ "id": 1, "firstName": "Kamil", "lastName": "Mysliwiec", "role": "admin" })
    );
    let admin = agent.get("/users/me").header("x-role", "admin");
    let admin = admin.send().await.unwrap().json::<Value>().unwrap();
    assert_eq!(admin.get("email"), Some(&json!("kamil@example.com")));
    assert_eq!(admin.get("password"), None);
    app.close().await.unwrap();
}
