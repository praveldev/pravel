//! The users routes on SQLite in memory, without a port.

#![allow(clippy::unwrap_used)]

use orm::app_module::AppModule;
use pravel::prelude::*;
use pravel_testing::{Test, request};

/// Creates, reads, changes and removes a user.
#[tokio::test]
async fn a_user_goes_through_crud() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let body = json!({ "name": "Ada", "email": "ada@example.com" });
    let created = agent
        .post("/users")
        .json(body.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(created.status, StatusCode::CREATED);
    // `active` is not in the body: the default of its column fills it in.
    assert_eq!(
        created.json::<Value>().unwrap(),
        json!({ "id": 1, "name": "Ada", "email": "ada@example.com", "active": true })
    );
    let taken = agent.post("/users").json(body).send().await.unwrap();
    assert_eq!(taken.status, StatusCode::CONFLICT);

    let renamed = agent.patch("/users/1").json(json!({ "name": "Ada L." }));
    assert_eq!(renamed.send().await.unwrap().status, StatusCode::OK);
    let all = agent.get("/users").send().await.unwrap();
    assert_eq!(
        all.json::<Value>().unwrap(),
        json!([{ "id": 1, "name": "Ada L.", "email": "ada@example.com", "active": true }])
    );

    let removed = agent.delete("/users/1").send().await.unwrap();
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let gone = agent.get("/users/1").send().await.unwrap();
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    app.close().await.unwrap();
}

/// A body that breaks a rule is refused, when a user is created and when one is changed.
#[tokio::test]
async fn a_broken_rule_is_refused() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let body = json!({ "name": "", "email": "no" });
    let refused = agent.post("/users").json(body).send().await.unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let renamed = agent.patch("/users/1").json(json!({ "name": "" }));
    assert_eq!(
        renamed.send().await.unwrap().status,
        StatusCode::BAD_REQUEST
    );
    app.close().await.unwrap();
}
