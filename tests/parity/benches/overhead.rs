//! Benchmarks B1 and B2.
//!
//! B1: what pravel adds to one request, compared with the same route in plain Axum. Requests run in process on
//! one thread: no socket, no HTTP parsing. Since 0.6 it has three more rows (RG6-d of `docs/design/0.6-tests.md`):
//! one pass-through middleware, and header versioning with one and with three candidates for the route, the
//! request asking for the last one. Every row sees the same request, which carries the version header. B2: what `listen` adds, compared with the same router passed to
//! `axum::serve`, over one keep-alive loopback connection, with a tenth of the requests. The numbers are only
//! meaningful as differences between the variants, not as request rates.
//!
//! ```text
//! cargo bench -p pravel-parity --bench overhead                  # 40 rounds of 20000 requests
//! cargo bench -p pravel-parity --bench overhead -- 100 5000      # 100 rounds of 5000 requests
//! ```
//!
//! Allocations are counted by glibc's `libmemusage.so` (Debian and Ubuntu: package `libc-devtools`),
//! preloaded into a child process. A counting global allocator would need `unsafe`, which the workspace
//! forbids. Set `MEMUSAGE_LIB` when the library is elsewhere. Without it, allocations are not measured.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{hint::black_box, process::Command, sync::Arc, time::Instant};

use axum::{Router, body::Body, extract::Path, http::Request, response::Response, routing::get};
use http_body_util::BodyExt;
use pravel::{HttpResponse, Route, VersioningOptions, prelude::*};
use pravel_parity::{Node, Setup, TestController, app, create, guard, router, start};
use serde::Serialize;
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tower::ServiceExt;

/// Variant with a guard and an interceptor that does nothing else.
const GUARDED: usize = 2;

/// Variant with one middleware that only runs the next step, on the route without guards or interceptors.
const MIDDLEWARE: usize = 4;

/// Variant with header versioning and one version declared for the route.
const ONE_VERSION: usize = 5;

/// Variant with header versioning and three versions declared for the route; the request asks for the last.
const THREE_VERSIONS: usize = 6;

/// The version that the requests ask for.
const REQUESTED_VERSION: &str = "3";

/// Default location of the allocation counter.
const MEMUSAGE_LIB: &str = "/usr/lib/x86_64-linux-gnu/libmemusage.so";

/// Name of each variant. The first one is the baseline.
const VARIANTS: [&str; 7] = [
    "plain axum",
    "pravel, no enhancer",
    "pravel, guard + pass-through interceptor",
    "pravel, guard + map_data interceptor",
    "pravel, one pass-through middleware",
    "pravel, header versioning, 1 candidate",
    "pravel, header versioning, 3 candidates",
];

/// Response body.
#[derive(Serialize)]
struct Cat {
    id: i64,
    name: &'static str,
}

/// Runs the timing, then the allocation count. With `--count <variant> <requests>`, only sends requests.
fn main() {
    let arguments: Vec<String> = std::env::args()
        .skip(1)
        .filter(|argument| argument != "--bench")
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    if let [flag, variant, requests] = arguments.as_slice()
        && flag == "--count"
    {
        let variant: usize = variant.parse().unwrap();
        let requests = requests.parse().unwrap();
        return runtime.block_on(async { run(&build(variant).await, requests).await });
    }
    let mut numbers = arguments.iter().map(|argument| argument.parse().unwrap());
    let rounds: usize = numbers.next().unwrap_or(40);
    let requests: usize = numbers.next().unwrap_or(20_000);

    println!("B1: {rounds} rounds of {requests} requests per variant, interleaved, one thread");
    let times = runtime.block_on(measure(rounds, requests));
    let allocations: Vec<Option<f64>> = (0..VARIANTS.len()).map(count_allocations).collect();

    let baseline = median(times.first().unwrap());
    let baseline_allocations = allocations.first().copied().flatten();
    println!(
        "{:<40} {:>10} {:>10} {:>11} {:>8} {:>8}",
        "variant", "median ns", "min ns", "added ns", "allocs", "added"
    );
    for ((name, times), allocations) in VARIANTS.iter().zip(&times).zip(&allocations) {
        let median = median(times);
        let minimum = times.iter().copied().fold(f64::INFINITY, f64::min);
        let added = allocations
            .zip(baseline_allocations)
            .map(|(count, baseline)| count - baseline);
        println!(
            "{name:<40} {median:>10.0} {minimum:>10.0} {:>+11.0} {:>8} {:>8}",
            median - baseline,
            show(*allocations),
            show(added),
        );
    }

    let requests = (requests / 10).max(1);
    println!("\nB2: {rounds} rounds of {requests} requests per server, interleaved, over loopback");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let [direct, listen] = runtime.block_on(measure_served(rounds, requests));
    let (direct, listen) = (median(&direct), median(&listen));
    println!(
        "axum::serve {direct:.0} ns, listen {listen:.0} ns (medians), added {:+.0} ns",
        listen - direct
    );
}

/// Returns nanoseconds per request of every round, through `axum::serve` and through `listen`.
async fn measure_served(rounds: usize, requests: usize) -> [Vec<f64>; 2] {
    let bind = || TcpListener::bind("127.0.0.1:0");
    let (first, second) = (bind().await.unwrap(), bind().await.unwrap());
    let addresses = [first.local_addr().unwrap(), second.local_addr().unwrap()];
    let direct = build(GUARDED).await;
    tokio::spawn(async move { axum::serve(first, direct).await });
    let application = app(controller(GUARDED)).await;
    tokio::spawn(application.listen(second));

    let mut connections = Vec::new();
    for address in addresses {
        let mut connection = TcpStream::connect(address).await.unwrap();
        connection.set_nodelay(true).unwrap();
        run_served(&mut connection, requests).await;
        connections.push(connection);
    }
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..rounds {
        for (connection, times) in connections.iter_mut().zip(&mut times) {
            let start = Instant::now();
            run_served(connection, requests).await;
            times.push(start.elapsed().as_nanos() as f64 / requests as f64);
        }
    }
    times
}

/// Sends requests one after the other on a connection. Fails on an unexpected answer.
async fn run_served(connection: &mut TcpStream, requests: usize) {
    const REQUEST: &[u8] = b"GET /cats/42 HTTP/1.1\r\nhost: bench\r\nx-role: reader\r\n\r\n";
    let mut answer = Vec::with_capacity(1024);
    for _ in 0..requests {
        connection.write_all(REQUEST).await.unwrap();
        answer.clear();
        // The body is a flat JSON object, so the first closing brace is the end.
        while !answer.ends_with(b"}") {
            assert!(connection.read_buf(&mut answer).await.unwrap() > 0);
        }
        assert!(answer.starts_with(b"HTTP/1.1 200"));
    }
}

/// Formats a count, or says that it was not measured.
fn show(count: Option<f64>) -> String {
    count.map_or_else(|| "n/a".to_owned(), |count| format!("{count:.1}"))
}

/// Returns nanoseconds per request of every round, for each variant. Rounds of the variants alternate,
/// so that slow phases of the machine affect all of them.
async fn measure(rounds: usize, requests: usize) -> Vec<Vec<f64>> {
    let mut routers = Vec::new();
    for variant in 0..VARIANTS.len() {
        let router = build(variant).await;
        run(&router, requests).await;
        routers.push((router, Vec::with_capacity(rounds)));
    }
    for _ in 0..rounds {
        for (router, times) in &mut routers {
            let start = Instant::now();
            run(router, requests).await;
            times.push(start.elapsed().as_nanos() as f64 / requests as f64);
        }
    }
    routers.into_iter().map(|(_, times)| times).collect()
}

/// Returns the median of the values.
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    *sorted.get(sorted.len() / 2).unwrap()
}

/// Sends requests one after the other and reads every answer. Fails on an unexpected answer.
async fn run(router: &Router, requests: usize) {
    for _ in 0..requests {
        let request = Request::get("/cats/42")
            .header("x-role", "reader")
            .header("x-api-version", REQUESTED_VERSION);
        let request = black_box(request.body(Body::empty()).unwrap());
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(black_box(body).len() > 10);
    }
}

/// Builds the route `GET /cats/{id}` for a variant.
async fn build(variant: usize) -> Router {
    match variant {
        0 => Router::new().route("/cats/{id}", get(plain_axum)),
        MIDDLEWARE => build_with_middleware().await,
        ONE_VERSION | THREE_VERSIONS => build_versioned(variant).await,
        _ => router(controller(variant)).await,
    }
}

/// Builds the route of variant 1 with one middleware bound to `cats`.
async fn build_with_middleware() -> Router {
    let mut routes = Some(controller(1));
    let setup = Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes);
            module.apply(Skip).for_routes(["cats"]);
        }
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    start(&mut app).await
}

/// Builds the route of variant 1 under header versioning, with the number of candidates of the variant.
async fn build_versioned(variant: usize) -> Router {
    let versions: &[&'static str] = if variant == THREE_VERSIONS {
        &["1", "2", REQUESTED_VERSION]
    } else {
        &[REQUESTED_VERSION]
    };
    let controller = versions
        .iter()
        .fold(ControllerBuilder::new("cats"), |controller, version| {
            controller.route(cats_route(Some(version)))
        });
    let mut routes = Some(controller);
    let setup = Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes);
        }
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    app.enable_versioning(VersioningOptions::header("x-api-version"));
    start(&mut app).await
}

/// Middleware that only runs the next step.
struct Skip;

impl Middleware for Skip {
    /// Returns the response of the rest of the chain. Never fails.
    async fn handle(&self, _: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        Ok(next.run().await)
    }
}

/// Describes `GET /cats/{id}` with its pipe, for the version given, or for none.
fn cats_route(version: Option<&'static str>) -> Route<TestController> {
    let route = RouteBuilder::get(":id");
    let route = match version {
        Some(version) => route.version(version),
        None => route,
    };
    let handler = |_: Arc<TestController>, id: i64| async move { Ok::<_, Exception>(cat(id)) };
    route
        .params((param("id").pipe(ParseIntPipe),))
        .handler(handler)
}

/// Describes the pravel controller of a variant.
fn controller(variant: usize) -> ControllerBuilder<TestController> {
    let allow = guard(|ctx| {
        let request = ctx.switch_to_http()?.get_request();
        let role = request.headers().get("x-role");
        Ok(role.is_some_and(|role| role == "reader"))
    });
    let controller = ControllerBuilder::new("cats");
    let controller = match variant {
        2 => controller.use_guards(allow).use_interceptors(PassThrough),
        3 => controller.use_guards(allow).use_interceptors(Wrap),
        _ => controller,
    };
    controller.route(cats_route(None))
}

/// Interceptor that only calls the next step.
struct PassThrough;

impl Interceptor for PassThrough {
    /// Returns the result of the inner steps.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        next.handle().await
    }
}

/// Interceptor that wraps the data in a `data` field. Its response is larger than that of plain Axum.
struct Wrap;

impl Interceptor for Wrap {
    /// Runs the inner steps, then wraps their data. Fails when they fail.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let reply = next.handle().await?;
        reply.map_data(|data| json!({ "data": data }))
    }
}

/// Answers like the pravel handler, with the means of Axum alone.
async fn plain_axum(Path(id): Path<i64>) -> Response {
    let body = serde_json::to_vec(&cat(id)).unwrap();
    let mut response = Response::new(Body::from(body));
    let content_type = HeaderValue::from_static("application/json; charset=utf-8");
    response.headers_mut().insert("content-type", content_type);
    response
}

/// Creates the response data.
fn cat(id: i64) -> Cat {
    Cat { id, name: "Tom" }
}

/// Returns the allocations per request of a variant, or `None` when the counter is not available.
/// Startup costs cancel out, because two runs of different length are compared.
fn count_allocations(variant: usize) -> Option<f64> {
    const SHORT: u64 = 1_000;
    const LONG: u64 = 11_000;
    let difference =
        total_allocations(variant, LONG)?.checked_sub(total_allocations(variant, SHORT)?)?;
    Some(difference as f64 / (LONG - SHORT) as f64)
}

/// Runs this program under the counter. Returns its number of `malloc`, `realloc` and `calloc` calls.
fn total_allocations(variant: usize, requests: u64) -> Option<u64> {
    let library = std::env::var("MEMUSAGE_LIB").unwrap_or_else(|_| MEMUSAGE_LIB.to_owned());
    if !std::path::Path::new(&library).exists() {
        return None;
    }
    let output = Command::new(std::env::current_exe().ok()?)
        .args(["--count", &variant.to_string(), &requests.to_string()])
        .env("LD_PRELOAD", library)
        .output()
        .ok()?;
    let report = String::from_utf8_lossy(&output.stderr);
    let count = |function: &str| -> Option<u64> {
        let line = report.lines().find(|line| {
            line.split('|')
                .next()
                .is_some_and(|name| name.trim_end().ends_with(function))
        })?;
        // The first word may be an escape sequence for colour.
        let mut words = line.split('|').nth(1)?.split_whitespace();
        words.find_map(|word| word.parse().ok())
    };
    Some(count("malloc")? + count("realloc")? + count("calloc")?)
}
