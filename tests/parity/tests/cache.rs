//! `pravel-cache` against `CacheInterceptor` of `@nestjs/cache-manager`.
//!
//! The package is not installed and nothing was recorded. From section 2.1 of `docs/design/0.9-cqrs-cache-http.md`,
//! read from `cache.interceptor.ts`: only `GET` is cached, per URL, and `X-Cache` says `HIT` or `MISS`. The
//! deviations are CA-9, CA-10 and CA-12.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::Router;
use pravel::prelude::*;
use pravel_cache::{CacheInterceptor, CacheModule, cache_public};
use pravel_parity::*;

/// Routes that record each run.
#[controller("p")]
#[use_interceptors(CacheInterceptor)]
impl Products {
    /// Is cached.
    #[get]
    fn list() -> &'static str {
        record("list");
        "list"
    }

    /// Is not cached.
    #[post]
    fn create() -> &'static str {
        record("create");
        "created"
    }

    /// Says that every caller gets the same answer.
    #[get("open")]
    #[apply(cache_public())]
    fn open() -> &'static str {
        record("open");
        "open"
    }

    /// Fails.
    #[get("bad")]
    fn bad() -> Result<()> {
        record("bad");
        Err(NotFoundException::new("no").into())
    }
}

/// The application.
#[module(imports = [CacheModule], controllers = [Products])]
struct AppModule;

/// Sends a request twice and returns `X-Cache` of both and how often the handler ran.
async fn twice(
    router: &Router,
    method: &'static str,
    path: &str,
    header: Option<(&'static str, &str)>,
) -> (Vec<String>, usize) {
    let mut marks = Vec::new();
    for _ in 0..2 {
        let request = call(method, path);
        let request = match header {
            Some((name, value)) => request.header(name, value),
            None => request,
        };
        let answer = request.send(router).await;
        marks.push(answer.header("x-cache").unwrap_or("-").to_owned());
    }
    (marks, take_journal().len())
}

/// CA-8 and CA-14: the second `GET` of a URL is a hit, and another query is another entry.
#[tokio::test]
async fn a_get_is_cached_by_its_url() {
    let router = serve::<AppModule>().await;
    assert_eq!(
        twice(&router, "GET", "/p", None).await,
        (vec!["MISS".into(), "HIT".into()], 1)
    );
    assert_eq!(
        twice(&router, "GET", "/p?page=2", None).await,
        (vec!["MISS".into(), "HIT".into()], 1)
    );
}

/// CA-8: a `POST` is never cached.
#[tokio::test]
async fn a_post_is_not_cached() {
    let router = serve::<AppModule>().await;
    assert_eq!(
        twice(&router, "POST", "/p", None).await,
        (vec!["-".into(), "-".into()], 2)
    );
}

/// CA-9, a documented deviation: a request with `Authorization` or a cookie is not cached. NestJS caches it.
#[tokio::test]
async fn credentials_are_not_cached() {
    let router = serve::<AppModule>().await;
    for header in [("authorization", "Bearer a"), ("cookie", "s=1")] {
        assert_eq!(
            twice(&router, "GET", "/p", Some(header)).await,
            (vec!["-".into(), "-".into()], 2),
            "{header:?}"
        );
    }
    assert_eq!(
        twice(
            &router,
            "GET",
            "/p/open",
            Some(("authorization", "Bearer a"))
        )
        .await,
        (vec!["MISS".into(), "HIT".into()], 1)
    );
}

/// CA-12: an error is not stored. NestJS caches only what the handler returns, so it is the same there.
#[tokio::test]
async fn an_error_is_not_stored() {
    let router = serve::<AppModule>().await;
    let (_, runs) = twice(&router, "GET", "/p/bad", None).await;
    assert_eq!(runs, 2);
}
