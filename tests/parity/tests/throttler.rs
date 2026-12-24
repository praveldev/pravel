//! `pravel-throttler` against `@nestjs/throttler` 6.8.0.
//!
//! The package is not installed and was not run. The tables were worked out by hand from its published
//! `throttler.guard.js` and `throttler.service.js` (`increment`, `incrementWithoutBlock`, `resetBlockedRequest`),
//! read on unpkg. Time is paused Tokio time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use pravel::{ModuleOptions, prelude::*};
use pravel_parity::*;
use pravel_throttler::{Throttler, ThrottlerGuard, ThrottlerModule, ThrottlerOptions};
use serde_json::json;
use tokio::time::advance;

/// Two requests in ten seconds, with the block of `BLOCK` seconds, or without one of its own when `BLOCK` is -1.
struct Limit<const BLOCK: i64>;

impl<const BLOCK: i64> ModuleOptions for Limit<BLOCK> {
    type Options = ThrottlerOptions;
    type Imports = ();

    /// Returns the limit.
    async fn create((): ()) -> Result<ThrottlerOptions> {
        let limit = Throttler::new(2, Duration::from_secs(10));
        let limit = match u64::try_from(BLOCK) {
            Ok(seconds) => limit.block_duration(Duration::from_secs(seconds)),
            Err(_) => limit,
        };
        Ok(ThrottlerOptions::new([limit]))
    }
}

/// The limited route.
#[controller("")]
impl Api {
    /// Records the call.
    #[get("a")]
    fn a() -> &'static str {
        record("handler");
        "a"
    }
}

/// The block is as long as the `ttl`.
#[module(
    imports = [ThrottlerModule<Limit<-1>>],
    controllers = [Api],
    providers = [{ provide: APP_GUARD, use_class: ThrottlerGuard<Limit<-1>> }],
)]
struct Absent;

/// The block is longer than the `ttl`.
#[module(
    imports = [ThrottlerModule<Limit<30>>],
    controllers = [Api],
    providers = [{ provide: APP_GUARD, use_class: ThrottlerGuard<Limit<30>> }],
)]
struct Longer;

/// There is no block.
#[module(
    imports = [ThrottlerModule<Limit<0>>],
    controllers = [Api],
    providers = [{ provide: APP_GUARD, use_class: ThrottlerGuard<Limit<0>> }],
)]
struct Zero;

/// Sends a request at each second of `seconds` and describes each answer: `200 limit/remaining/reset` or
/// `429 retry-after`.
async fn table<M: Module>(seconds: &[u64]) -> Vec<String> {
    let router = serve::<M>().await;
    let mut now = 0;
    let mut rows = Vec::new();
    for &second in seconds {
        advance(Duration::from_secs(second - now)).await;
        now = second;
        let answer = call("GET", "/a").send(&router).await;
        let header = |name: &str| answer.header(name).unwrap_or("-").to_owned();
        let rest = if answer.status.as_u16() == 429 {
            header("retry-after")
        } else {
            format!(
                "{}/{}/{}",
                header("x-ratelimit-limit"),
                header("x-ratelimit-remaining"),
                header("x-ratelimit-reset")
            )
        };
        rows.push(format!("t{second} {} {rest}", answer.status.as_u16()));
    }
    rows
}

/// TH-21: the refusal is the body and `Retry-After` of `ThrottlerException`, without the other headers, and the
/// handler does not run.
#[tokio::test(start_paused = true)]
async fn a_refusal_has_the_body_and_retry_after_only() {
    let router = serve::<Absent>().await;
    for _ in 0..2 {
        call("GET", "/a").send(&router).await;
    }
    let answer = call("GET", "/a").send(&router).await;
    assert_eq!(
        answer.json(),
        (
            429,
            json!({ "statusCode": 429, "message": "ThrottlerException: Too Many Requests" })
        )
    );
    assert_eq!(answer.header("retry-after"), Some("10"));
    assert_eq!(answer.header("x-ratelimit-limit"), None);
    assert_eq!(answer.header("x-ratelimit-remaining"), None);
    assert_eq!(take_journal(), ["handler", "handler"]);
}

/// TH-10 and TH-12: without `blockDuration` the block is the `ttl`, and the count starts again after it. The refused
/// request of t11 has already started the next window, as `increment` of NestJS does.
#[tokio::test(start_paused = true)]
async fn without_block_duration() {
    assert_eq!(
        table::<Absent>(&[0, 1, 2, 11, 12]).await,
        [
            "t0 200 2/1/10",
            "t1 200 2/0/9",
            "t2 429 10",
            "t11 429 1",
            "t12 200 2/1/9",
        ]
    );
}

/// TH-10: a block longer than the `ttl` lasts its own time.
#[tokio::test(start_paused = true)]
async fn block_longer_than_ttl() {
    assert_eq!(
        table::<Longer>(&[0, 1, 2, 20, 32]).await,
        [
            "t0 200 2/1/10",
            "t1 200 2/0/9",
            "t2 429 30",
            "t20 429 12",
            "t32 200 2/1/10",
        ]
    );
}

/// TH-11: with `blockDuration: 0` a refused request is not counted, and the oldest hit makes room.
#[tokio::test(start_paused = true)]
async fn block_of_zero() {
    assert_eq!(
        table::<Zero>(&[0, 1, 2, 9, 10, 10]).await,
        [
            "t0 200 2/1/10",
            "t1 200 2/0/9",
            "t2 429 8",
            "t9 429 1",
            "t10 200 2/0/10",
            "t10 429 1",
        ]
    );
}
