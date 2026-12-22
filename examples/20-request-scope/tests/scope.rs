//! One instance for each request, without a port.

#![allow(clippy::unwrap_used)]

use pravel::prelude::*;
use pravel_testing::{Test, request};
use request_scope::app_module::AppModule;

/// Two requests get two instances, and a request without a tenant is refused.
#[tokio::test]
async fn each_request_has_its_own_instance() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);
    let acme = agent.get("/cats").header("x-tenant", "acme");
    assert_eq!(
        acme.send().await.unwrap().text(),
        "cats of acme (instance 1)"
    );
    let globex = agent.get("/cats").header("x-tenant", "globex");
    assert_eq!(
        globex.send().await.unwrap().text(),
        "cats of globex (instance 2)"
    );
    let nobody = agent.get("/cats").send().await.unwrap();
    assert_eq!(nobody.status, StatusCode::BAD_REQUEST);
    app.close().await.unwrap();
}
