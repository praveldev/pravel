//! Handler arguments: the macro-free form of the parameter decorators.

use std::{borrow::Cow, future::Future};

use pravel_common::{
    ArgumentMetadata, ContextType, DeserializePipe, ExecutionContext, HeaderMap, HttpRequest,
    ParamType, PipeTransform, Result, Value, urlencoded_to_value,
};
use serde::{Serialize, de::DeserializeOwned};

use crate::{ParamInfo, RoutePipes, TypeRef};

/// Source of one handler argument. Implement it for custom parameter decorators.
pub trait ParamSource: Send + Sync + 'static {
    /// Type passed to the handler.
    type Output: Send + 'static;

    /// Produces one handler argument. An error prevents the handler from running.
    ///
    /// The framework cannot run the route-level pipes on an arbitrary type, so the source does it: pass a JSON
    /// value to `pipes.apply` with metadata of kind `ParamType::Custom`, before any conversion.
    /// A source that does not call it skips the global, controller and method pipes.
    fn resolve(
        &self,
        ctx: &ExecutionContext,
        pipes: RoutePipes<'_>,
    ) -> impl Future<Output = Result<Self::Output>> + Send;

    /// Lists the path parameters this source reads, so that `init` can check them against the path.
    /// The default lists none, which skips the check. Called once at startup.
    fn path_params(&self) -> Vec<&str> {
        Vec::new()
    }

    /// Tells which kind of context this source reads, so that `init` can reject it on a route of another kind.
    /// The default, `None`, works everywhere or skips the check. Called once at startup.
    fn context_type(&self) -> Option<ContextType> {
        None
    }

    /// Describes the argument for documentation. The default, `None`, means that it is not read from the request, or
    /// that the source does not say. Called once at startup.
    fn describe(&self) -> Option<ParamInfo> {
        None
    }
}

/// Private building block of the sealed trait [`ParamSources`].
mod sealed {
    /// Implemented for the tuples of sources and for nothing else.
    pub trait Sealed {}
}

/// Sources of all handler arguments: tuples of 0 to 8 [`ParamSource`]. Sealed.
pub trait ParamSources: sealed::Sealed + Send + Sync + 'static {
    /// Tuple of the arguments.
    type Output: Send + 'static;

    /// Resolves the arguments left to right, stopping at the first error.
    fn resolve(
        &self,
        ctx: &ExecutionContext,
        pipes: RoutePipes<'_>,
    ) -> impl Future<Output = Result<Self::Output>> + Send;

    /// Lists the path parameters read by all sources. Called once at startup.
    fn path_params(&self) -> Vec<&str>;

    /// Lists the kinds of context the sources read. Called once at startup.
    fn context_types(&self) -> Vec<ContextType> {
        Vec::new()
    }

    /// Describes the arguments that say how they are read. Called once at startup.
    fn describe(&self) -> Vec<ParamInfo> {
        Vec::new()
    }
}

impl sealed::Sealed for () {}

impl ParamSources for () {
    type Output = ();

    /// Resolves nothing.
    async fn resolve(&self, _ctx: &ExecutionContext, _pipes: RoutePipes<'_>) -> Result<()> {
        Ok(())
    }

    /// Lists nothing.
    fn path_params(&self) -> Vec<&str> {
        Vec::new()
    }
}

/// Implements [`ParamSources`] for one tuple size.
macro_rules! impl_param_sources {
    ($($source:ident $index:tt)+) => {
        impl<$($source: ParamSource),+> sealed::Sealed for ($($source,)+) {}

        impl<$($source: ParamSource),+> ParamSources for ($($source,)+) {
            type Output = ($($source::Output,)+);

            /// Resolves the arguments left to right, stopping at the first error.
            async fn resolve(
                &self,
                ctx: &ExecutionContext,
                pipes: RoutePipes<'_>,
            ) -> Result<Self::Output> {
                Ok(($(self.$index.resolve(ctx, pipes).await?,)+))
            }

            /// Concatenates the lists of all sources.
            fn path_params(&self) -> Vec<&str> {
                let mut names = Vec::new();
                $(names.extend(self.$index.path_params());)+
                names
            }

            /// Collects the kinds of context the sources read.
            fn context_types(&self) -> Vec<ContextType> {
                let mut kinds = Vec::new();
                $(kinds.extend(self.$index.context_type());)+
                kinds
            }

            /// Collects what the sources say about their arguments.
            fn describe(&self) -> Vec<ParamInfo> {
                let mut params = Vec::new();
                $(params.extend(self.$index.describe());)+
                params
            }
        }
    };
}

impl_param_sources!(A 0);
impl_param_sources!(A 0 B 1);
impl_param_sources!(A 0 B 1 C 2);
impl_param_sources!(A 0 B 1 C 2 D 3);
impl_param_sources!(A 0 B 1 C 2 D 3 E 4);
impl_param_sources!(A 0 B 1 C 2 D 3 E 4 F 5);
impl_param_sources!(A 0 B 1 C 2 D 3 E 4 F 5 G 6);
impl_param_sources!(A 0 B 1 C 2 D 3 E 4 F 5 G 6 H 7);

/// Argument read from the request or message, followed by its own pipes `P`.
pub struct Arg<P> {
    metadata: ArgumentMetadata,
    pipe: P,
    /// Whether the value is read from the payload of a message instead of an HTTP request.
    payload: bool,
}

/// Creates an argument without pipes of its own.
fn arg(kind: ParamType, name: Option<&'static str>) -> Arg<Identity> {
    Arg {
        metadata: ArgumentMetadata::new(kind, name.map(Cow::Borrowed)),
        pipe: Identity,
        payload: false,
    }
}

/// Reads the whole payload of a message (`@Payload()`). Its metadata has `ParamType::Body`, as in NestJS.
pub fn payload() -> Arg<Identity> {
    Arg {
        payload: true,
        ..arg(ParamType::Body, None)
    }
}

/// Reads one field of the payload; `Null` when it is missing or the payload is not an object (`@Payload('id')`).
pub fn payload_field(name: &'static str) -> Arg<Identity> {
    Arg {
        payload: true,
        ..arg(ParamType::Body, Some(name))
    }
}

/// Reads one path parameter as a string value (`@Param('id')`).
pub fn param(name: &'static str) -> Arg<Identity> {
    arg(ParamType::Param, Some(name))
}

/// Reads one query value; missing is `Null`, repeated keys become an array (`@Query('page')`).
pub fn query(name: &'static str) -> Arg<Identity> {
    arg(ParamType::Query, Some(name))
}

/// Reads the whole query as an object (`@Query()`).
pub fn query_all() -> Arg<Identity> {
    arg(ParamType::Query, None)
}

/// Reads the parsed body (`@Body()`).
pub fn body() -> Arg<Identity> {
    arg(ParamType::Body, None)
}

/// Reads one field of the parsed body; missing is `Null` (`@Body('name')`).
pub fn body_field(name: &'static str) -> Arg<Identity> {
    arg(ParamType::Body, Some(name))
}

/// Reads one header; missing is `Null`. Route-level pipes do not apply (`@Headers('x')`).
/// Repeated headers are merged as Node.js does: some keep only the first value, `cookie` is joined with `"; "`,
/// and the others with `", "`.
pub fn header(name: &'static str) -> Arg<Identity> {
    arg(ParamType::Header, Some(name))
}

impl<P: PipeTransform<Value>> Arg<P> {
    /// Appends a pipe for this argument only (`@Param('id', ParseIntPipe)`).
    pub fn pipe<Q: PipeTransform<P::Output>>(self, pipe: Q) -> Arg<Chain<P, Q>> {
        Arg {
            metadata: self.metadata,
            payload: self.payload,
            pipe: Chain {
                first: self.pipe,
                second: pipe,
            },
        }
    }
}

impl<P: PipeTransform<Value, Output = Value>> Arg<P> {
    /// Deserializes the value into `T`, like a DTO-typed argument with `ValidationPipe`.
    /// Fails at request time with 400 when it does not fit.
    pub fn to<T: DeserializeOwned + Send + 'static>(self) -> Arg<Chain<P, DeserializePipe<T>>> {
        self.pipe(DeserializePipe::new())
    }
}

impl<P: PipeTransform<Value>> ParamSource for Arg<P> {
    type Output = P::Output;

    /// Extracts the value, then runs the route-level pipes (except for headers) and the argument's own pipes.
    /// A whole JSON body that only a decoder reads is decoded from its bytes, without the tree.
    async fn resolve(&self, ctx: &ExecutionContext, pipes: RoutePipes<'_>) -> Result<P::Output> {
        let whole_body =
            !self.payload && self.metadata.kind == ParamType::Body && self.metadata.data.is_none();
        // `body()` alone hands the tree over, so nothing is tried for it.
        if whole_body && pipes.is_empty() && !self.pipe.keeps_value() {
            let request = ctx.switch_to_http()?.get_request();
            if let Some(body) = request.unparsed_json().await?
                && let Some(decoded) = self.pipe.decode_body(&body)
            {
                return decoded;
            }
        }
        let mut value = if self.payload {
            extract_payload(ctx, self.metadata.data.as_deref())?
        } else {
            extract(ctx.switch_to_http()?.get_request(), &self.metadata).await?
        };
        if self.metadata.kind != ParamType::Header {
            value = pipes.apply(value, &self.metadata).await?;
        }
        self.pipe.transform(value, &self.metadata).await
    }

    /// Lists the name of a `param(..)` argument.
    fn path_params(&self) -> Vec<&str> {
        match self.metadata.kind {
            ParamType::Param => self.metadata.data.as_deref().into_iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Returns `Rpc` for a payload and `Http` for everything else.
    fn context_type(&self) -> Option<ContextType> {
        Some(if self.payload {
            ContextType::Rpc
        } else {
            ContextType::Http
        })
    }

    /// Describes the argument, unless it reads the payload of a message.
    fn describe(&self) -> Option<ParamInfo> {
        (!self.payload).then(|| ParamInfo {
            has_default: self.pipe.has_default(),
            ..ParamInfo::new(self.metadata.clone(), TypeRef::of::<P::Output>())
        })
    }
}

/// Reads the payload of a message, or one field of it. Fails when the context is not RPC. A field is copied alone,
/// not with the rest of the payload.
fn extract_payload(ctx: &ExecutionContext, name: Option<&str>) -> Result<Value> {
    let message = ctx.switch_to_rpc()?;
    match name {
        None => message.get_data(),
        Some(name) => Ok(message.get_data_field(name).unwrap_or_default()),
    }
}

/// Reads the raw value described by `metadata`. Fails when the body or the query cannot be read.
async fn extract(request: &HttpRequest, metadata: &ArgumentMetadata) -> Result<Value> {
    match (metadata.kind, metadata.data.as_deref()) {
        (ParamType::Param, Some(name)) => Ok(request.param(name).into()),
        (ParamType::Header, Some(name)) => Ok(header_value(request.headers(), name)),
        (ParamType::Body, Some(name)) => request.body_field(name).await,
        (ParamType::Body, None) => request.body_value().await,
        (ParamType::Query, Some(name)) => request.query_field(name),
        (ParamType::Query, None) => {
            urlencoded_to_value(request.uri().query().unwrap_or_default().as_bytes())
        }
        _ => Ok(Value::Null),
    }
}

/// Request headers of which Node.js keeps only the first value.
const FIRST_VALUE_HEADERS: [&str; 18] = [
    "authorization",
    "proxy-authorization",
    "content-type",
    "content-length",
    "host",
    "from",
    "referer",
    "user-agent",
    "max-forwards",
    "if-modified-since",
    "if-unmodified-since",
    "etag",
    "expires",
    "last-modified",
    "location",
    "retry-after",
    "server",
    "age",
];

/// Merges all values of a header as Node.js does. Returns `Null` when it is absent.
fn header_value(headers: &HeaderMap, name: &str) -> Value {
    let is = |known: &str| known.eq_ignore_ascii_case(name);
    let count = match FIRST_VALUE_HEADERS.into_iter().any(is) {
        true => 1,
        false => usize::MAX,
    };
    let values = headers.get_all(name).iter().take(count);
    let texts = values.map(|value| String::from_utf8_lossy(value.as_bytes()));
    let separator = if is("cookie") { "; " } else { ", " };
    let joined = texts.reduce(|all, next| (all.into_owned() + separator + &next).into());
    joined.into()
}

/// Pipe that returns its input. Start of every argument's pipe chain.
#[derive(Debug, Clone, Copy, Default)]
pub struct Identity;

impl PipeTransform for Identity {
    type Output = Value;

    /// Returns the value unchanged.
    async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<Value> {
        Ok(value)
    }

    /// Returns `true`.
    fn keeps_value(&self) -> bool {
        true
    }
}

/// Two pipes run one after the other.
#[derive(Debug, Clone, Copy)]
pub struct Chain<P, Q> {
    first: P,
    second: Q,
}

impl<P: PipeTransform<Value>, Q: PipeTransform<P::Output>> PipeTransform for Chain<P, Q> {
    type Output = Q::Output;

    /// Runs the first pipe, then the second on its result. Fails with the first error.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Q::Output> {
        let value = self.first.transform(value, metadata).await?;
        self.second.transform(value, metadata).await
    }

    /// Asks the second pipe when the first changes nothing.
    fn decode_body(&self, body: &[u8]) -> Option<Result<Q::Output>> {
        if self.first.keeps_value() {
            self.second.decode_body(body)
        } else {
            None
        }
    }

    /// Asks both pipes.
    fn has_default(&self) -> bool {
        self.first.has_default() || self.second.has_default()
    }
}

/// Argument holding the whole context. Created by [`context()`].
#[derive(Debug, Clone, Copy)]
pub struct ContextArg;

/// Passes an owned `ExecutionContext` to the handler (`@Req()` and similar).
pub fn context() -> ContextArg {
    ContextArg
}

impl ParamSource for ContextArg {
    type Output = ExecutionContext;

    /// Clones the context, which is cheap.
    async fn resolve(
        &self,
        ctx: &ExecutionContext,
        _pipes: RoutePipes<'_>,
    ) -> Result<ExecutionContext> {
        Ok(ctx.clone())
    }
}

/// Argument computed by a closure, followed by its own pipes `P`. Created by [`custom()`].
#[derive(Debug, Clone, Copy)]
pub struct CustomArg<F, P> {
    compute: F,
    pipe: P,
}

/// Computes an argument from the context (`createParamDecorator`). The result is converted to a JSON value, then
/// passes through the route-level pipes and the argument's own pipes. Fails with the closure's error, or with a
/// non-HTTP error when the result cannot be serialized.
///
/// The handler receives a [`Value`], unless `pipe` or `to` changes it. For a value that is not JSON, such as an
/// `Arc`, use [`custom_typed()`].
pub fn custom<T, F>(f: F) -> CustomArg<F, Identity>
where
    T: Serialize + Send + 'static,
    F: Fn(&ExecutionContext) -> Result<T> + Send + Sync + 'static,
{
    CustomArg {
        compute: f,
        pipe: Identity,
    }
}

impl<F, P: PipeTransform<Value>> CustomArg<F, P> {
    /// Appends a pipe for this argument only (`@User(ParseIntPipe)`).
    pub fn pipe<Q: PipeTransform<P::Output>>(self, pipe: Q) -> CustomArg<F, Chain<P, Q>> {
        CustomArg {
            compute: self.compute,
            pipe: Chain {
                first: self.pipe,
                second: pipe,
            },
        }
    }
}

impl<F, P: PipeTransform<Value, Output = Value>> CustomArg<F, P> {
    /// Deserializes the value into `T`, like a DTO-typed argument with `ValidationPipe`.
    /// Fails at request time with 400 when it does not fit.
    pub fn to<T: DeserializeOwned + Send + 'static>(
        self,
    ) -> CustomArg<F, Chain<P, DeserializePipe<T>>> {
        self.pipe(DeserializePipe::new())
    }
}

impl<T, F, P> ParamSource for CustomArg<F, P>
where
    T: Serialize + Send + 'static,
    F: Fn(&ExecutionContext) -> Result<T> + Send + Sync + 'static,
    P: PipeTransform<Value>,
{
    type Output = P::Output;

    /// Computes the value, then runs the route-level pipes and the argument's own pipes.
    /// Fails with the closure's error, a serialization error or the first pipe error.
    async fn resolve(&self, ctx: &ExecutionContext, pipes: RoutePipes<'_>) -> Result<P::Output> {
        let metadata = ArgumentMetadata::new(ParamType::Custom, None);
        let value = serde_json::to_value((self.compute)(ctx)?)?;
        let value = pipes.apply(value, &metadata).await?;
        self.pipe.transform(value, &metadata).await
    }
}

/// Argument of any type computed by a closure. Created by [`custom_typed()`].
#[derive(Debug, Clone, Copy)]
pub struct TypedArg<F> {
    compute: F,
}

/// Computes an argument of any type from the context. No pipe applies, not even a global one, because pipes
/// work on JSON values. Fails with the closure's error.
///
/// It has no NestJS counterpart; the closest to `createParamDecorator` is [`custom()`].
pub fn custom_typed<T, F>(f: F) -> TypedArg<F>
where
    T: Send + 'static,
    F: Fn(&ExecutionContext) -> Result<T> + Send + Sync + 'static,
{
    TypedArg { compute: f }
}

impl<T, F> ParamSource for TypedArg<F>
where
    T: Send + 'static,
    F: Fn(&ExecutionContext) -> Result<T> + Send + Sync + 'static,
{
    type Output = T;

    /// Calls the closure. Fails with its error.
    async fn resolve(&self, ctx: &ExecutionContext, _pipes: RoutePipes<'_>) -> Result<T> {
        (self.compute)(ctx)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pravel_common::{
        ArgumentsHost, Body, ClassInfo, HandlerInfo, HeaderName, HeaderValue, Metadata, Method,
        Uri, Validate, ValidationPipe,
    };
    use serde::{Deserialize, Deserializer, de};
    use serde_json::json;

    use super::*;
    use crate::pipeline::ErasedPipe;

    /// Whether an array was read from the bytes: only the parsed tree knows its length.
    struct Direct(bool);

    impl<'de> Deserialize<'de> for Direct {
        /// Reads an array. Fails for anything else.
        fn deserialize<D: Deserializer<'de>>(value: D) -> Result<Self, D::Error> {
            value.deserialize_seq(Direct(false))
        }
    }

    impl<'de> de::Visitor<'de> for Direct {
        type Value = Direct;

        /// Names what is read.
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an array")
        }

        /// Looks whether the length is known. Fails on an element that is not a number.
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Direct, A::Error> {
            let direct = seq.size_hint().is_none();
            while seq.next_element::<u8>()?.is_some() {}
            Ok(Direct(direct))
        }
    }

    impl Validate for Direct {
        /// Breaks the rule when the value was read from the bytes, to show that it was validated.
        fn validate(&self) -> Vec<String> {
            self.0.then(|| "direct".to_owned()).into_iter().collect()
        }
    }

    /// A pipe after the decoder.
    struct Keep;

    impl PipeTransform<Direct> for Keep {
        type Output = Direct;

        /// Returns the value unchanged. Never fails.
        async fn transform(&self, value: Direct, _: &ArgumentMetadata) -> Result<Direct> {
            Ok(value)
        }
    }

    /// Creates a POST request with a body.
    fn post(content_type: &'static str, body: &'static str) -> ExecutionContext {
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static(content_type));
        let request = HttpRequest::new(
            Method::POST,
            Uri::from_static("/"),
            headers,
            Vec::new(),
            Body::new(body.to_owned()),
            1024,
        );
        ExecutionContext::new(
            ArgumentsHost::http(request),
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
        )
    }

    /// Resolves an argument on a route without pipes.
    async fn resolve<S: ParamSource>(source: S, ctx: &ExecutionContext) -> Result<S::Output> {
        source.resolve(ctx, RoutePipes { pipes: &[] }).await
    }

    /// A whole JSON body that only a decoder reads is decoded from its bytes, and validated.
    #[tokio::test]
    async fn a_json_body_is_decoded_from_its_bytes() {
        let ctx = post("Application/JSON; charset=utf-8", "[1]");
        assert!(resolve(body().to::<Direct>(), &ctx).await.unwrap().0);
        // Again, and after it as a tree.
        assert!(resolve(body().to::<Direct>(), &ctx).await.unwrap().0);
        assert_eq!(resolve(body(), &ctx).await.unwrap(), json!([1]));
        let after = body().to::<Direct>().pipe(Keep);
        assert!(!resolve(after, &ctx).await.unwrap().0);
        let validated = resolve(body().pipe(ValidationPipe::<Direct>::new()), &ctx).await;
        let error = validated.err().unwrap();
        assert_eq!(error.as_http().unwrap().get_status(), 400);
    }

    /// A pipe of the route or before the decoder, a cached tree and another content type keep the tree.
    #[tokio::test]
    async fn the_tree_is_kept_when_something_needs_it() {
        let ctx = post("application/json", "[1]");
        let route: [Arc<dyn ErasedPipe>; 1] = [Arc::new(Identity)];
        let pipes = RoutePipes { pipes: &route };
        assert!(!body().to::<Direct>().resolve(&ctx, pipes).await.unwrap().0);
        let before = body().pipe(Identity).to::<Direct>();
        assert!(!resolve(before, &ctx).await.unwrap().0);
        let shared = body().pipe(Arc::new(DeserializePipe::<Direct>::new()));
        assert!(!resolve(shared, &ctx).await.unwrap().0);
        resolve(body_field("a"), &ctx).await.unwrap();
        assert!(!resolve(body().to::<Direct>(), &ctx).await.unwrap().0);
        let form = post("application/x-www-form-urlencoded", "a=1");
        let fields = resolve(body().to::<Value>(), &form).await.unwrap();
        assert_eq!(fields, json!({ "a": "1" }));
    }

    /// A body that cannot be decoded answers as it does through the tree.
    #[tokio::test]
    async fn a_refused_body_keeps_its_error() {
        for (content_type, text) in [
            ("application/json", "[[1]]"),
            ("application/json", "[1"),
            ("application/json", "7"),
            ("application/json", ""),
            ("text/plain", "[1]"),
        ] {
            let ctx = post(content_type, text);
            let direct = resolve(body().to::<Vec<u8>>(), &ctx).await.unwrap_err();
            let tree = body().pipe(Identity).to::<Vec<u8>>();
            let tree = resolve(tree, &ctx).await.unwrap_err();
            assert_eq!(direct.to_string(), tree.to_string(), "{text}");
            let status = |error: &pravel_common::Exception| error.as_http().unwrap().get_status();
            assert_eq!(status(&direct), status(&tree), "{text}");
        }
    }

    /// Repeated headers keep the first value or are joined, whatever the case of the requested name.
    #[test]
    fn repeated_headers() {
        let mut headers = HeaderMap::new();
        for name in ["host", "cookie", "x-tag"] {
            for value in ["a", "b"] {
                let name = HeaderName::from_static(name);
                headers.append(name, HeaderValue::from_static(value));
            }
        }
        assert_eq!(header_value(&headers, "Host"), json!("a"));
        assert_eq!(header_value(&headers, "Cookie"), json!("a; b"));
        assert_eq!(header_value(&headers, "x-tag"), json!("a, b"));
        assert_eq!(header_value(&headers, "x-none"), Value::Null);
        for name in ["x-one", "host"] {
            let mut one = HeaderMap::new();
            one.insert(name, HeaderValue::from_static("a"));
            assert_eq!(header_value(&one, name), json!("a"), "{name}");
        }
    }

    /// Several query arguments of one request read the same query, and `query_all` beside them.
    #[tokio::test]
    async fn several_query_arguments() {
        let uri = "/?one=a+b&many=1&m%61ny=%C3%A9&many=3&empty=";
        let request = HttpRequest::new(
            Method::GET,
            Uri::from_static(uri),
            HeaderMap::new(),
            Vec::new(),
            Body::default(),
            0,
        );
        let ctx = ExecutionContext::new(
            ArgumentsHost::http(request),
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
        );
        let sources = (
            query("one"),
            query("many"),
            query("none"),
            query("empty"),
            query_all(),
        );
        let pipes = RoutePipes { pipes: &[] };
        let (one, many, none, empty, all) = sources.resolve(&ctx, pipes).await.unwrap();
        assert_eq!(one, json!("a b"));
        assert_eq!(many, json!(["1", "\u{e9}", "3"]));
        assert_eq!((none, empty), (Value::Null, json!("")));
        let expected = json!({ "one": "a b", "many": ["1", "\u{e9}", "3"], "empty": "" });
        assert_eq!(all, expected);
    }

    /// The other response-like headers also keep only the first value.
    #[test]
    fn repeated_headers_keeping_first_value() {
        let names = ["etag", "expires", "last-modified", "location"];
        let names = names.into_iter().chain(["retry-after", "server", "age"]);
        for name in names {
            let mut headers = HeaderMap::new();
            for value in ["a", "b"] {
                let name = HeaderName::from_static(name);
                headers.append(name, HeaderValue::from_static(value));
            }
            assert_eq!(header_value(&headers, name), json!("a"), "{name}");
        }
    }

    /// Payload arguments read the RPC context, the other arguments of `Arg` the HTTP one, and the rest none.
    #[test]
    fn listed_context_types() {
        let sources = (
            payload(),
            payload_field("id").to::<u8>(),
            param("id"),
            body(),
        );
        let rpc = ContextType::Rpc;
        let http = ContextType::Http;
        assert_eq!(sources.context_types(), [rpc, rpc, http, http]);
        assert_eq!(context().context_type(), None);
        assert_eq!(custom(|_| Ok(1)).context_type(), None);
        assert!(().context_types().is_empty());
        assert_eq!(payload().metadata.kind, ParamType::Body);
    }

    /// Only `param` arguments list a path parameter, with or without pipes.
    #[test]
    fn listed_path_parameters() {
        let sources = (param("id"), query("page"), body(), param("name").to::<u8>());
        assert_eq!(sources.path_params(), ["id", "name"]);
        assert!(().path_params().is_empty());
    }
}
