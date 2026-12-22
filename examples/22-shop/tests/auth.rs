//! Registration, login and the guards.

mod common;

use common::{customer, get, no_database, post, shop_alone, token};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use pravel::prelude::*;
use serde_json::json;
use shop::users::Role;
use sqlx::PgPool;

/// E1: register, log in, use the token. The same email in capitals is taken. E2: a wrong password and an unknown
/// email look the same, and no answer shows the hash.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e1_e2_register_and_log_in(pool: PgPool) {
    let mut app = shop_alone(pool).await;
    let account = |email: &str, password: &str| json!({ "email": email, "password": password });
    let good = account(" Ann@example.com", "test-password-1");
    let registered = post(&app, "/auth/register", "", good.clone()).await;
    assert_eq!(registered.status, StatusCode::CREATED);
    let user: Value = registered.json().unwrap();
    assert_eq!(
        (&user["email"], &user["role"]),
        (&json!("ann@example.com"), &json!("customer"))
    );
    let again = account("ANN@example.com", "test-password-1");
    assert_eq!(
        post(&app, "/auth/register", "", again).await.status,
        StatusCode::CONFLICT
    );

    let login = post(&app, "/auth/login", "", good).await;
    assert_eq!(login.status, StatusCode::OK);
    let answer: Value = login.json().unwrap();
    assert_eq!(answer["expires_in"], 900);
    let bearer = format!("Bearer {}", answer["access_token"].as_str().unwrap());
    assert_eq!(get(&app, "/orders", &bearer).await.status, StatusCode::OK);

    let wrong = post(
        &app,
        "/auth/login",
        "",
        account("ann@example.com", "test-password-2"),
    )
    .await;
    let unknown = post(
        &app,
        "/auth/login",
        "",
        account("bob@example.com", "test-password-1"),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        (wrong.status, wrong.text()),
        (unknown.status, unknown.text())
    );
    for text in [registered.text(), login.text(), wrong.text()] {
        assert!(!text.contains("password_hash") && !text.contains("argon2"));
    }
    app.close().await.unwrap();
}

/// E3: every bad token gives the same 401. No database is needed, because the guard runs first.
#[tokio::test]
async fn e3_bad_tokens_are_refused() {
    let mut app = shop_alone(no_database()).await;
    let sign = |secret: &str, exp: u64| {
        let claims = json!({ "sub": "1", "role": "admin", "exp": exp });
        let key = EncodingKey::from_secret(secret.as_bytes()).unwrap();
        encode(&Header::new(Algorithm::HS256), &claims, &key).unwrap()
    };
    let right = "test-secret-test-secret-test-secret";
    let later = jsonwebtoken::get_current_timestamp() + 600;
    // {"alg":"none","typ":"JWT"} and {"sub":"1","role":"admin","exp":9999999999}, without a signature.
    let unsigned = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiIxIiwicm9sZSI6ImFkbWluIiwiZXhwIjo5OTk5OTk5OTk5fQ.";
    let valid = format!("Bearer {}", sign(right, later));
    assert_eq!(
        post(&app, "/orders", &valid, json!({})).await.status,
        StatusCode::BAD_REQUEST
    );
    for header in [
        String::new(),
        "Bearer".to_owned(),
        "Bearer x.y.z".to_owned(),
        format!("Basic {}", sign(right, later)),
        format!("Bearer {}", sign(right, later - 602)),
        format!("Bearer {}", sign("another-secret-another-secret-12", later)),
        format!("Bearer {unsigned}"),
    ] {
        let refused = post(&app, "/orders", &header, json!({})).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{header}");
        assert_eq!(
            refused.text(),
            r#"{"message":"Unauthorized","statusCode":401}"#
        );
    }
    app.close().await.unwrap();
}

/// E4: only an administrator adds products, and a name is taken once.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e4_roles(pool: PgPool) {
    let customer = customer(&pool, "ann@example.com").await;
    let mut app = shop_alone(pool).await;
    let mug = json!({ "name": "Mug", "price_cents": 900, "stock": 3 });
    let admin = token(1, Role::Admin);
    for (caller, status) in [
        (&customer, StatusCode::FORBIDDEN),
        (&admin, StatusCode::CREATED),
        (&admin, StatusCode::CONFLICT),
    ] {
        assert_eq!(
            post(&app, "/products", caller, mug.clone()).await.status,
            status
        );
    }
    app.close().await.unwrap();
}
