//! `#[controller]`: receivers, return types, parameters and enhancers.

mod common;

use std::{marker::PhantomData, sync::Arc};

use common::{get, request, send, service};
use pravel::{DeserializePipe as ToDto, Identity, ParamSource, prelude::*};
use serde::{Deserialize, Serialize};

/// Error type that could be serialized by mistake.
#[derive(Serialize)]
struct Teapot;

impl From<Teapot> for Exception {
    /// Answers 418.
    fn from(_: Teapot) -> Self {
        ImATeapotException::new("teapot").into()
    }
}

/// Alias that hides the `Result`.
type Brewed<T> = std::result::Result<T, Teapot>;

/// Controller without fields and without `new`.
#[injectable]
struct ShapesController;

/// Path given by a constant.
const ALIAS: &str = "alias";

#[controller("shapes")]
impl ShapesController {
    /// `&self`, sync, plain value.
    #[get("1")]
    fn sync_plain(&self) -> u8 {
        1
    }

    /// `&self`, async, `Result`.
    #[get("2")]
    async fn async_result(&self) -> Result<u8> {
        Ok(1)
    }

    /// `Arc<Self>`, sync, `Reply`.
    #[get("3")]
    fn arc_sync(self: Arc<Self>) -> Reply {
        Reply::data(1)
    }

    /// `Arc<Self>`, async, `Result<Reply>`.
    #[get("4")]
    async fn arc_async(self: Arc<Self>) -> Result<Reply> {
        Ok(Reply::data(1))
    }

    /// Fails through an alias of `Result`.
    #[get(ALIAS)]
    async fn alias(&self) -> Brewed<u8> {
        Err(Teapot)
    }

    /// Overrides the status.
    #[post]
    #[http_code(StatusCode::NO_CONTENT)]
    fn no_content(&self) {}

    /// Uses the other methods.
    #[put("put")]
    fn put(&self) -> u8 {
        self.helper()
    }

    /// Same path, other method.
    #[patch("put")]
    fn patch(&self) -> u8 {
        2
    }

    /// Same path, other method.
    #[delete("put")]
    fn delete(&self) -> u8 {
        3
    }

    /// Never compiled, and not a route.
    #[cfg(any())]
    #[get("missing")]
    #[use_guards(ParamGuard)]
    fn missing(&self) -> Missing {}

    /// Last route, compiled conditionally.
    #[cfg(test)]
    #[get("last")]
    fn last(&self) -> u8 {
        4
    }

    /// Not a route.
    fn helper(&self) -> u8 {
        1
    }
}

/// Body or query with one field.
#[derive(Deserialize)]
struct Named {
    name: String,
}

/// Trims a string value.
struct TrimPipe;

#[injectable]
impl TrimPipe {
    /// Creates the pipe with a dependency.
    fn new(_reflector: Reflector) -> Self {
        Self
    }
}

impl PipeTransform<Value> for TrimPipe {
    type Output = Value;

    /// Trims every string of an object. Never fails.
    async fn transform(&self, mut value: Value, _: &ArgumentMetadata) -> Result<Value> {
        if let Some(fields) = value.as_object_mut() {
            for field in fields.values_mut() {
                if let Some(text) = field.as_str().map(str::trim) {
                    *field = Value::from(text);
                }
            }
        }
        Ok(value)
    }
}

/// Reusable parameter decorator.
fn user_agent() -> impl ParamSource<Output = String> {
    custom(|ctx| Ok(ctx.get_handler().name().to_owned())).to::<String>()
}

/// Controller for the sources of parameters.
#[injectable]
struct ParamsController;

#[controller("params")]
impl ParamsController {
    /// Converts, pipes and reads optional values.
    #[get("path/:id/:flag")]
    fn path(
        &self,
        #[param("id")] id: i64,
        #[param("flag", ParseBoolPipe)] flag: bool,
        #[query("page")] page: Option<u32>,
    ) -> String {
        format!("{id} {flag} {page:?}")
    }

    /// Reads a whole query, one key raw, a header, the context and custom sources.
    #[get("many")]
    #[allow(clippy::too_many_arguments)]
    async fn many(
        self: Arc<Self>,
        #[query] Named { name }: Named,
        #[query("tag", Identity)] tag: Value,
        #[header("x-role")] role: Option<String>,
        #[context] ctx: ExecutionContext,
        #[custom(user_agent())] handler: String,
        #[custom(custom_typed(|_| Ok(PhantomData::<u8>)))] _marker: PhantomData<u8>,
        #[query("name", { Identity })] _raw: Value,
        #[query("missing")] missing: Option<String>,
    ) -> Result<String> {
        let class = ctx.get_class().name();
        Ok(format!(
            "{name} {tag} {role:?} {class} {handler} {missing:?}"
        ))
    }

    /// Reads a repeated key.
    #[get("tags")]
    fn tags(&self, #[query("tag", Identity)] tag: Value) -> Value {
        tag
    }

    /// Reads one field of the body and the trimmed body.
    #[post("body")]
    fn body(
        &self,
        #[body("name")] raw: String,
        #[body(TrimPipe, ToDto::<Named>::new())] dto: Named,
    ) -> String {
        format!("[{raw}] [{}]", dto.name)
    }
}

/// Adds its text to the `x-log` header of the context.
struct Tag<T>(String, PhantomData<T>);

/// First kind of [`Tag`].
struct Fast;

#[injectable]
impl Tag<Fast> {
    /// Creates the guard as a class.
    fn new() -> Self {
        Self::named("class")
    }
}

impl<T> Tag<T> {
    /// Creates the guard as an instance.
    fn named(text: &str) -> Self {
        Self(text.to_owned(), PhantomData)
    }
}

/// Texts of the guards that ran.
#[derive(Clone, Default)]
struct Log(Vec<String>);

impl<T: Send + Sync + 'static> CanActivate for Tag<T> {
    /// Appends the text and allows the request.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let mut log = ctx.extension::<Log>().unwrap_or_default();
        log.0.push(self.0.clone());
        ctx.set_extension(log);
        Ok(true)
    }
}

/// Guard without a dependency.
#[injectable]
struct ParamGuard;

impl CanActivate for ParamGuard {
    /// Rejects everything.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(false)
    }
}

/// Guard kept in a constant.
const DENY: ParamGuard = ParamGuard;

/// Path of a generic controller.
trait Resource: Send + Sync + 'static {
    /// Path of the controller.
    const PATH: &'static str;
}

impl Resource for u8 {
    const PATH: &'static str = "bytes";
}

impl Resource for String {
    const PATH: &'static str = "texts";
}

/// Generic controller.
struct CrudController<T>(PhantomData<T>);

#[controller(T::PATH)]
#[use_guards(Tag<Fast>, Tag::<u8>::named("first"), Tag::<u8>(String::from("second"), PhantomData))]
impl<T: Resource> CrudController<T> {
    /// Creates the controller.
    fn new() -> Self {
        Self(PhantomData)
    }

    /// Returns what the guards recorded.
    #[get]
    #[use_guards(Tag<Fast>)]
    fn log(&self, #[context] ctx: ExecutionContext) -> String {
        ctx.extension::<Log>()
            .map(|log| log.0.join(" "))
            .unwrap_or_default()
    }

    /// Always forbidden.
    #[get("denied")]
    #[use_guards({ DENY })]
    fn denied(&self) {}
}

/// Lists all controllers.
#[module(controllers = [
    ShapesController,
    ParamsController,
    CrudController<u8>,
    CrudController<String>,
])]
struct TestModule;

/// Every receiver and return type gives the same answer, and errors behind an alias stay errors.
#[tokio::test]
async fn receivers_and_return_types() {
    let http = service::<TestModule>().await;
    for path in ["1", "2", "3", "4"] {
        let answer = get(&http, &format!("/shapes/{path}")).await;
        assert_eq!(answer, (StatusCode::OK, "1".to_owned()), "{path}");
    }
    assert_eq!(get(&http, "/shapes/alias").await.0, StatusCode::IM_A_TEAPOT);
    assert_eq!(get(&http, "/shapes/missing").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&http, "/shapes/last").await.1, "4");
    for (method, path, status, body) in [
        ("POST", "/shapes", 204, ""),
        ("PUT", "/shapes/put", 200, "1"),
        ("PATCH", "/shapes/put", 200, "2"),
        ("DELETE", "/shapes/put", 200, "3"),
    ] {
        let answer = send(&http, request(method, path, "", &[])).await;
        assert_eq!(
            (answer.0.as_u16(), answer.2.as_str()),
            (status, body),
            "{method}"
        );
    }
}

/// Every source of a parameter delivers its value.
#[tokio::test]
async fn parameters() {
    let http = service::<TestModule>().await;
    for (path, status, body) in [
        ("/params/path/5/true?page=2", 200, "5 true Some(2)"),
        ("/params/path/5/false", 200, "5 false None"),
    ] {
        let answer = get(&http, path).await;
        assert_eq!(
            (answer.0.as_u16(), answer.1.as_str()),
            (status, body),
            "{path}"
        );
    }
    for path in [
        "/params/path/x/true",
        "/params/path/5/x",
        "/params/path/5/true?page=x",
    ] {
        assert_eq!(get(&http, path).await.0, StatusCode::BAD_REQUEST, "{path}");
    }
    let many = request("GET", "/params/many?name=a&tag=b", "", &[("x-role", "r")]);
    let expected = r#"a "b" Some("r") ParamsController many None"#;
    assert_eq!(send(&http, many).await.2, expected);
    assert_eq!(
        get(&http, "/params/tags?tag=b&tag=c").await.1,
        r#"["b","c"]"#
    );
    let body = request("POST", "/params/body", r#"{"name":" a "}"#, &[]);
    assert_eq!(send(&http, body).await.2, "[ a ] [a]");
}

/// Classes and instances run in the written order; a generic controller serves each of its types.
#[tokio::test]
async fn enhancers() {
    let http = service::<TestModule>().await;
    for path in ["/bytes", "/texts"] {
        assert_eq!(get(&http, path).await.1, "class first second class");
        let denied = get(&http, &format!("{path}/denied")).await;
        assert_eq!(denied.0, StatusCode::FORBIDDEN);
    }
}

/// Metadata that a route sets twice.
static LEVEL: MetadataKey<u8> = MetadataKey::new("level");

/// Controller that sets one key under two names.
#[injectable]
struct LevelController;

#[controller("level")]
impl LevelController {
    /// Returns the level of this route.
    #[get]
    #[set_metadata(LEVEL, 1)]
    #[set_metadata(self::LEVEL, 2)]
    fn level(&self, #[context] context: ExecutionContext) -> Option<u8> {
        Reflector.get(&LEVEL, context.get_handler()).copied()
    }
}

/// Lists the controller.
#[module(controllers = [LevelController])]
struct LevelModule;

/// U19-b: keys are compared as written, so two names of one key are accepted. The top value wins, as in
/// NestJS, because attributes take effect from the bottom one to the top one.
#[tokio::test]
async fn top_metadata_wins() {
    let service = service::<LevelModule>().await;
    assert_eq!(get(&service, "/level").await.1, "1");
}
