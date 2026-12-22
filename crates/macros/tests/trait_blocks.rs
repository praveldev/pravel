//! `#[injectable]` on trait implementations, compiled and run.

#![deny(
    warnings,
    missing_docs,
    refining_impl_trait_internal,
    refining_impl_trait_reachable
)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

mod common;

use std::{marker::PhantomData, sync::Mutex};

use common::{get, request, send, service};
use pravel::{HttpResponse, prelude::*};

/// What the classes recorded.
#[derive(Default)]
pub struct Log(Mutex<Vec<String>>);

impl Log {
    /// Records a text.
    fn add(&self, text: impl Into<String>) {
        self.0.lock().unwrap().push(text.into());
    }
}

/// Records the time around a handler.
#[injectable]
impl Interceptor for LoggingInterceptor {
    /// Goes nowhere.
    fn constructor(log: Log);

    async fn intercept(context: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        self.log
            .add(format!("before {}", context.get_handler().name()));
        let reply = next.handle().await;
        self.finish();
        reply
    }
}

/// TB2: another trait on the class that is declared above.
#[injectable]
impl OnModuleInit for LoggingInterceptor {
    async fn on_module_init() -> Result<()> {
        self.log.add("init");
        Ok(())
    }
}

/// SF-R9: helper functions of a class that is declared above.
#[injectable]
impl LoggingInterceptor {
    /// Records the end.
    fn finish() {
        self.log.add(Self::end());
    }

    /// Does not use `self`.
    fn end() -> &'static str {
        "after"
    }
}

/// Lets everyone in who asks nicely. Uses no `self`.
#[injectable]
impl CanActivate for PoliteGuard {
    fn constructor();

    async fn can_activate(ctx: &ExecutionContext) -> Result<bool> {
        let request = ctx.switch_to_http()?.get_request();
        Ok(request.uri().query() != Some("rude"))
    }
}

/// Adds a number, and keeps the lifetimes of the trait.
#[injectable]
impl pravel::PipeTransform<i64> for AddPipe {
    pub fn constructor(amount: Amount);

    type Output = i64;

    async fn transform(value: i64, _metadata: &ArgumentMetadata) -> Result<i64> {
        Ok(value + self.amount.0)
    }
}

/// A number to add.
pub struct Amount(i64);

/// Answers every error of one type. `matches` is not `async`.
#[injectable]
impl ExceptionFilter for TeapotFilter {
    fn constructor(log: Log);

    type Exception = Exception;

    fn matches(_exception: &Exception) -> bool {
        self.log.0.lock().is_ok()
    }

    async fn catch(_exception: &Exception, _host: &ArgumentsHost) -> Result<Reply> {
        Ok(Reply::data("teapot"))
    }
}

/// Counts requests.
#[injectable]
impl Middleware for CountMiddleware {
    fn constructor(log: Log);

    async fn handle(host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        let _ = host;
        self.log.add("request");
        Ok(next.run().await)
    }
}

/// Trait of the application, with a function that has no receiver and one called `new`.
pub trait Greeter: Send + Sync + 'static {
    /// Name of the language.
    fn language() -> &'static str;

    /// Creates a text.
    #[allow(clippy::new_ret_no_self)]
    fn new(name: &str) -> String;

    /// Greets.
    fn greet(&self, name: &str) -> String;
}

/// Greets in the language of `L`.
#[injectable]
impl<L: Send + Sync + 'static> Greeter for English<L>
where
    L: Default,
{
    fn constructor(log: Log, language: PhantomData<L>);

    fn language() -> &'static str {
        "en"
    }

    fn new(name: &str) -> String {
        format!("hello {name}")
    }

    fn greet(name: &str) -> String {
        self.log.add(Self::language());
        <Self as Greeter>::new(name)
    }
}

/// TB2: a generic class, and the hook for one type only.
#[injectable]
impl OnModuleInit for English<u8> {
    async fn on_module_init() -> Result<()> {
        self.log.add("english");
        Ok(())
    }
}

/// TB2: a struct with the attribute, and a trait with a parameter of its own.
#[injectable]
pub struct Echo;

/// SF-R9: functions of a struct with the attribute.
#[injectable]
impl Echo {
    /// Uses `self`.
    fn same<T>(value: T) -> T {
        let _: &Self = self;
        value
    }
}

#[injectable]
impl<T: Send + 'static> PipeTransform<T> for Echo {
    type Output = T;

    async fn transform(value: T, _metadata: &ArgumentMetadata) -> Result<T> {
        Ok(self.same(value))
    }
}

/// Uses them.
#[controller("traits")]
#[use_guards(PoliteGuard)]
#[use_interceptors(LoggingInterceptor)]
#[use_filters(TeapotFilter)]
impl TraitsController {
    fn constructor(greeter: English<u8>);

    /// Greets.
    #[get("greet/:name")]
    fn greet(name: String) -> String {
        self.greeter.greet(&name)
    }

    /// Adds.
    #[get("add/:n")]
    fn add(#[param("n", ParseIntPipe, AddPipe, Echo)] n: i64) -> i64 {
        n
    }
}

/// Lists everything.
#[module(
    controllers = [TraitsController],
    providers = [
        { provide: Log, use_value: Log::default() },
        { provide: Amount, use_value: Amount(2) },
        English<u8>,
        LoggingInterceptor,
        CountMiddleware,
    ],
    exports = [Log],
    middleware = [{ apply: [CountMiddleware], for_routes: [TraitsController] }],
)]
pub struct AppModule;

/// TB1: every class is created with its dependencies, and every method runs.
#[tokio::test]
async fn enhancers_run() {
    let service = service::<AppModule>().await;
    let ok = |body: &str| (StatusCode::OK, body.to_owned());
    assert_eq!(get(&service, "/traits/greet/Tom").await, ok("hello Tom"));
    assert_eq!(get(&service, "/traits/add/5").await, ok("7"));
    let answer = send(&service, request("GET", "/traits/add/x", "", &[])).await;
    assert_eq!(answer.2, "teapot");
    let answer = send(&service, request("GET", "/traits/add/5?rude", "", &[])).await;
    assert_eq!(answer.2, "teapot");
}

/// TB1, TB2: hooks and receivers use the fields.
#[tokio::test]
async fn hooks_run() {
    let mut app = Factory::create::<AppModule>().await.unwrap();
    app.init().await.unwrap();
    let log = app.get::<Log>();
    let http = app.get_http_service().unwrap();
    get(&http, "/traits/greet/Tom").await;
    let found = log.0.lock().unwrap().clone();
    assert!(found.contains(&"english".to_owned()), "{found:?}");
    assert!(found.contains(&"init".to_owned()), "{found:?}");
    let last = found.get(found.len() - 4..).unwrap();
    assert_eq!(last, ["request", "before greet", "en", "after"]);
}

/// Traits of the application with the names that pravel uses.
mod own {
    /// Has nothing to do with HTTP.
    pub trait Middleware {
        /// Returns a name.
        fn name() -> &'static str;

        /// Creates a number.
        #[allow(clippy::new_ret_no_self)]
        fn new() -> u8;

        /// Is not the constructor of pravel.
        fn constructor() -> &'static str;
    }
}

/// TB3: the functions of the trait keep their form.
#[injectable]
impl own::Middleware for Echo {
    fn name() -> &'static str {
        "echo"
    }

    fn new() -> u8 {
        1
    }

    fn constructor() -> &'static str {
        "built"
    }
}

/// Has parameters of every kind.
#[injectable]
pub struct Sized3<T: Send + Sync + 'static, const N: usize>(PhantomData<[T; N]>);

/// TB2: conditions on `Self`, in an inherent block.
#[injectable]
impl<T: Send + Sync + 'static, const N: usize> Sized3<T, N>
where
    Self: Sized,
{
    /// Uses `self`.
    pub fn size() -> usize {
        let _ = &self.0;
        N
    }
}

/// TB2: conditions on `Self`, with parameters that only the trait has.
#[injectable]
impl<'a, T: Send + Sync + 'static, U: ?Sized, const N: usize, const M: bool> Holds<'a, U, M>
    for Sized3<T, N>
where
    Self: Sized,
{
    fn holds(value: &'a U) -> (&'a U, bool) {
        let _ = &self.0;
        (value, M)
    }
}

/// Trait with parameters.
pub trait Holds<'a, U: ?Sized, const M: bool> {
    /// Returns the value.
    fn holds(&self, value: &'a U) -> (&'a U, bool);
}

/// TB2, TB3: what the blocks above declare can be called.
#[test]
fn other_traits() {
    use own::Middleware;
    assert_eq!((Echo::name(), <Echo as Middleware>::new()), ("echo", 1));
    assert_eq!(Echo::constructor(), "built");
    let sized = Sized3::<u8, 3>(PhantomData);
    assert_eq!(sized.size(), 3);
    let held: (&str, bool) = Holds::<_, true>::holds(&sized, "a");
    assert_eq!(held, ("a", true));
}
