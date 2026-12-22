//! What the current call looks like to guards, interceptors, pipes and filters.

use std::{
    any::Any,
    borrow::Cow,
    collections::HashMap,
    error::Error,
    fmt,
    ops::Deref,
    sync::{Arc, Mutex, OnceLock, PoisonError, RwLock},
};

use http::{Extensions, HeaderMap, HeaderName, HeaderValue, request::Parts};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{BadRequestException, HttpRequest, Metadata, Result};

/// Kind of context a pipeline runs in (`ContextType`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextType {
    /// An HTTP request.
    Http,
    /// A microservice message.
    Rpc,
    /// A transport defined outside pravel, with its name.
    Custom(&'static str),
}

/// The context was viewed as a kind it does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextTypeError {
    expected: &'static str,
    actual: ContextType,
}

impl fmt::Display for ContextTypeError {
    /// Names the expected and the actual kind.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "expected a context of type {}, found {:?}",
            self.expected, self.actual
        )
    }
}

impl Error for ContextTypeError {}

/// Arguments of the current call, independent of the transport (`ArgumentsHost`). Cloning copies one `Arc`.
#[derive(Clone)]
pub struct ArgumentsHost {
    inner: Arc<HostInner>,
}

/// Shared content of an [`ArgumentsHost`].
struct HostInner {
    args: Args,
    extensions: RwLock<Extensions>,
    /// Values that live until the pipeline is done, by key.
    scoped: Mutex<Scoped>,
    /// Headers that guards set for the response. Made on the first one, so a request that sets none pays one atomic
    /// load.
    response_headers: OnceLock<Mutex<HeaderMap>>,
}

/// The request-scoped values of a host. Most requests never store one, so the map is made on the first.
enum Scoped {
    /// Nothing stored yet.
    Empty,
    /// The values stored so far.
    Values(HashMap<u64, Arc<dyn Any + Send + Sync>>),
    /// The pipeline is done: nothing is kept any more.
    Released,
}

/// Arguments of each kind of context.
#[expect(
    clippy::large_enum_variant,
    reason = "it lives in an `Arc`; boxing would add an allocation to every request"
)]
enum Args {
    /// An HTTP request.
    Http(HttpRequest),
    /// A microservice message.
    Rpc(RpcMessage),
    /// A value from another transport.
    Custom {
        /// Name of the transport.
        kind: &'static str,
        /// Its arguments.
        value: Box<dyn Any + Send + Sync>,
    },
}

impl ArgumentsHost {
    /// Creates a host for an HTTP request. The request's extensions become the host's.
    pub fn http(mut request: HttpRequest) -> Self {
        let extensions = std::mem::take(&mut request.extensions);
        Self::new(Args::Http(request), extensions)
    }

    /// Creates a host for an RPC message.
    pub fn rpc(message: RpcMessage) -> Self {
        Self::new(Args::Rpc(message), Extensions::new())
    }

    /// Creates a host for a transport defined outside pravel.
    pub fn custom<T: Send + Sync + 'static>(kind: &'static str, value: T) -> Self {
        let value = Box::new(value);
        Self::new(Args::Custom { kind, value }, Extensions::new())
    }

    /// Creates a host from its parts.
    fn new(args: Args, extensions: Extensions) -> Self {
        Self {
            inner: Arc::new(HostInner {
                args,
                extensions: RwLock::new(extensions),
                scoped: Mutex::new(Scoped::Empty),
                response_headers: OnceLock::new(),
            }),
        }
    }

    /// Returns the kind of the current context (`getType`).
    pub fn get_type(&self) -> ContextType {
        match &self.inner.args {
            Args::Http(_) => ContextType::Http,
            Args::Rpc(_) => ContextType::Rpc,
            Args::Custom { kind, .. } => ContextType::Custom(kind),
        }
    }

    /// Returns the HTTP view (`switchToHttp`). Fails with [`ContextTypeError`] when the context is not HTTP.
    pub fn switch_to_http(&self) -> Result<HttpArgumentsHost<'_>> {
        match &self.inner.args {
            Args::Http(request) => Ok(HttpArgumentsHost { request }),
            _ => Err(self.type_error("Http")),
        }
    }

    /// Returns the RPC view (`switchToRpc`). Fails with [`ContextTypeError`] when the context is not RPC.
    pub fn switch_to_rpc(&self) -> Result<RpcArgumentsHost<'_>> {
        match &self.inner.args {
            Args::Rpc(message) => Ok(RpcArgumentsHost {
                message,
                host: self,
            }),
            _ => Err(self.type_error("Rpc")),
        }
    }

    /// Returns the value of a custom context (`getArgs`). Fails with [`ContextTypeError`] when the type differs.
    pub fn switch_to_custom<T: Send + Sync + 'static>(&self) -> Result<&T> {
        match &self.inner.args {
            Args::Custom { value, .. } => value.downcast_ref(),
            _ => None,
        }
        .ok_or_else(|| self.type_error(std::any::type_name::<T>()))
    }

    /// Stores a per-request value, replacing one of the same type (`request.user = ...` in NestJS).
    pub fn set_extension<T: Clone + Send + Sync + 'static>(&self, value: T) {
        self.inner
            .extensions
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(value);
    }

    /// Returns the value stored under `key`, first storing the one `make` returns when there is none, or `None`
    /// once the pipeline has released the host ([`ArgumentsHost::release_scoped`]). The check and the store happen
    /// under one lock, so concurrent callers share one value. `make` must be quick and must not use this host. The
    /// type of an existing value must be `T`, or the call returns `None` too. Used by request scope.
    pub fn scoped_or_insert_with<T: Send + Sync + 'static>(
        &self,
        key: u64,
        make: impl FnOnce() -> T,
    ) -> Option<Arc<T>> {
        let mut scoped = self
            .inner
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Scoped::Empty = *scoped {
            *scoped = Scoped::Values(HashMap::new());
        }
        let Scoped::Values(values) = &mut *scoped else {
            return None;
        };
        let value = values.entry(key).or_insert_with(|| Arc::new(make()));
        value.clone().downcast().ok()
    }

    /// Drops every value of [`ArgumentsHost::scoped_or_insert_with`] and refuses new ones. The pipeline calls it when
    /// it is done or dropped, because a value that holds a clone of the context would otherwise keep the host alive
    /// for ever.
    pub fn release_scoped(&self) {
        let released = std::mem::replace(
            &mut *self
                .inner
                .scoped
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Scoped::Released,
        );
        // Dropped outside the lock: a value may drop the last clone of this host.
        drop(released);
    }

    /// Sets a header of the HTTP response, whatever produces it: the handler, a filter or the default filter
    /// (`res.setHeader` in a guard). A later call for the same name replaces the value. A header that the response
    /// has already is kept. Does nothing in a context that is not HTTP.
    pub fn set_response_header(&self, name: HeaderName, value: HeaderValue) {
        if !matches!(self.inner.args, Args::Http(_)) {
            return;
        }
        let headers = self.inner.response_headers.get_or_init(Mutex::default);
        headers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name, value);
    }

    /// Moves the headers of [`set_response_header`](Self::set_response_header) into `headers`, except names that are
    /// there. Called by the pipeline.
    pub fn apply_response_headers(&self, headers: &mut HeaderMap) {
        let Some(set) = self.inner.response_headers.get() else {
            return;
        };
        let set = std::mem::take(&mut *set.lock().unwrap_or_else(PoisonError::into_inner));
        // A name with several values yields `None` for the later ones: they follow the decision for the first.
        let mut keep: Option<HeaderName> = None;
        for (name, value) in set {
            if let Some(name) = name {
                keep = (!headers.contains_key(&name)).then_some(name);
            }
            if let Some(name) = &keep {
                headers.append(name.clone(), value);
            }
        }
    }

    /// Returns a clone of a per-request value, or `None` when nothing stored it.
    pub fn extension<T: Clone + Send + Sync + 'static>(&self) -> Option<T> {
        self.inner
            .extensions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get()
            .cloned()
    }

    /// Creates the error for a failed `switch_to_*`.
    fn type_error(&self, expected: &'static str) -> crate::Exception {
        ContextTypeError {
            expected,
            actual: self.get_type(),
        }
        .into()
    }
}

/// [`ArgumentsHost`] plus the route being executed (`ExecutionContext`). Dereferences to `ArgumentsHost`.
#[derive(Clone)]
pub struct ExecutionContext {
    host: ArgumentsHost,
    handler: Arc<HandlerInfo>,
    class: Arc<ClassInfo>,
}

impl ExecutionContext {
    /// Combines a host with the route about to run. Called by the pipeline and by unit tests.
    pub fn new(host: ArgumentsHost, handler: Arc<HandlerInfo>, class: Arc<ClassInfo>) -> Self {
        Self {
            host,
            handler,
            class,
        }
    }

    /// Returns the handler description, including its metadata (`getHandler`).
    pub fn get_handler(&self) -> &HandlerInfo {
        &self.handler
    }

    /// Returns the controller description, including its metadata (`getClass`).
    pub fn get_class(&self) -> &ClassInfo {
        &self.class
    }
}

impl Deref for ExecutionContext {
    type Target = ArgumentsHost;

    /// Returns the host, as `ExecutionContext extends ArgumentsHost` in NestJS.
    fn deref(&self) -> &ArgumentsHost {
        &self.host
    }
}

/// The HTTP request that opened the connection a message came over. A transport that starts with an HTTP upgrade
/// stores it with [`ArgumentsHost::set_extension`] before the pipeline runs. Cloning copies one `Arc`.
#[derive(Clone)]
pub struct Handshake {
    head: Arc<Parts>,
    has_left: bool,
}

impl Handshake {
    /// Describes a connection that is open.
    pub fn new(head: Arc<Parts>) -> Self {
        Self {
            head,
            has_left: false,
        }
    }

    /// Describes a connection that has ended, for the handler that cleans up after it.
    pub fn left(head: Arc<Parts>) -> Self {
        Self {
            head,
            has_left: true,
        }
    }

    /// Returns the head of the request. The peer address is in its extensions as a `SocketAddr`.
    pub fn head(&self) -> &Parts {
        &self.head
    }

    /// Tells whether the connection has ended. A guard that refuses then only prevents the cleanup.
    pub fn has_left(&self) -> bool {
        self.has_left
    }
}

/// HTTP view of a context (`HttpArgumentsHost`).
pub struct HttpArgumentsHost<'a> {
    request: &'a HttpRequest,
}

impl<'a> HttpArgumentsHost<'a> {
    /// Returns the request being processed (`getRequest`).
    pub fn get_request(&self) -> &'a HttpRequest {
        self.request
    }
}

/// RPC view of a context (`RpcArgumentsHost`).
pub struct RpcArgumentsHost<'a> {
    message: &'a RpcMessage,
    host: &'a ArgumentsHost,
}

impl<'a> RpcArgumentsHost<'a> {
    /// Deserializes the message payload (`getData`). Fails with `BadRequestException` when it does not fit `T`.
    pub fn get_data<T: DeserializeOwned>(&self) -> Result<T> {
        T::deserialize(&self.message.data)
            .map_err(|error| BadRequestException::new(error.to_string()).into())
    }

    /// Returns a copy of one field of the message payload, `None` when the payload is not an object or has no such
    /// field (`getData()[name]`). Unlike [`get_data`](Self::get_data) it copies only that field, not the whole payload.
    pub fn get_data_field(&self, name: &str) -> Option<Value> {
        self.message.data.get(name).cloned()
    }

    /// Returns the pattern the message was sent to.
    pub fn get_pattern(&self) -> &'a str {
        &self.message.pattern
    }

    /// Returns what the transport tells about the message (`getContext`), such as `TcpContext`.
    /// `None` when the transport provides another type.
    ///
    /// A transport stores its context with [`ArgumentsHost::set_extension`] before the pipeline runs.
    pub fn get_context<T: Clone + Send + Sync + 'static>(&self) -> Option<T> {
        self.host.extension::<T>()
    }
}

/// A microservice message.
#[derive(Debug, Clone)]
pub struct RpcMessage {
    pattern: String,
    data: Value,
}

impl RpcMessage {
    /// Creates a message for `pattern` carrying `data`.
    pub fn new(pattern: impl Into<String>, data: Value) -> Self {
        Self {
            pattern: pattern.into(),
            data,
        }
    }
}

/// Description of a route handler, what `getHandler()` gives access to in NestJS.
pub struct HandlerInfo {
    name: Cow<'static, str>,
    metadata: Metadata,
}

impl HandlerInfo {
    /// Creates a handler description.
    pub fn new(name: impl Into<Cow<'static, str>>, metadata: Metadata) -> Self {
        Self {
            name: name.into(),
            metadata,
        }
    }

    /// Returns the handler name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the handler metadata.
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }
}

/// Description of a controller, what `getClass()` gives access to in NestJS.
pub struct ClassInfo {
    name: Cow<'static, str>,
    type_name: Cow<'static, str>,
    metadata: Metadata,
}

impl ClassInfo {
    /// Creates a controller description.
    pub fn new(name: impl Into<Cow<'static, str>>, metadata: Metadata) -> Self {
        let name = name.into();
        Self {
            type_name: name.clone(),
            name,
            metadata,
        }
    }

    /// Sets the full name of the class, which the core does for every controller.
    #[doc(hidden)]
    pub fn with_type_name(mut self, type_name: &'static str) -> Self {
        self.type_name = Cow::Borrowed(type_name);
        self
    }

    /// Returns the name of the class with its modules, as `std::any::type_name` writes it, to tell apart classes
    /// that [`name`](Self::name) does not (the identity of the `getClass()` object). Unique among the classes of a
    /// program, except for types declared inside function bodies, and equal on all nodes that run the same build;
    /// not promised to be equal between compiler versions. For a description made with [`new`](Self::new) it is the
    /// name given there.
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    /// Returns the controller name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the controller metadata.
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Each view works only on its own kind of context.
    #[test]
    fn views_are_checked() {
        let rpc = ArgumentsHost::rpc(RpcMessage::new("sum", json!([1, 2])));
        assert_eq!(rpc.get_type(), ContextType::Rpc);
        let view = rpc.switch_to_rpc().unwrap();
        assert_eq!(view.get_pattern(), "sum");
        assert_eq!(view.get_data::<Vec<u8>>().unwrap(), [1, 2]);
        assert!(view.get_data::<String>().is_err());
        let error = rpc.switch_to_http().err().unwrap();
        assert!(error.downcast_ref::<ContextTypeError>().is_some());

        let custom = ArgumentsHost::custom("ws", 7_u8);
        assert_eq!(custom.get_type(), ContextType::Custom("ws"));
        assert_eq!(*custom.switch_to_custom::<u8>().unwrap(), 7);
        assert!(custom.switch_to_custom::<u16>().is_err());
    }

    /// One field of the payload is read alone; a missing field and a payload that is no object give `None`.
    #[test]
    fn a_payload_field_is_read_alone() {
        let host = ArgumentsHost::rpc(RpcMessage::new(
            "sum",
            serde_json::json!({"id": 4, "rest": [1, 2]}),
        ));
        let view = host.switch_to_rpc().unwrap();
        assert_eq!(view.get_data_field("id"), Some(serde_json::json!(4)));
        assert_eq!(view.get_data_field("none"), None);
        let list = ArgumentsHost::rpc(RpcMessage::new("sum", serde_json::json!([1])));
        assert_eq!(list.switch_to_rpc().unwrap().get_data_field("0"), None);
    }

    /// The context of the transport is read by type, and only when the transport stored one.
    #[test]
    fn rpc_context_is_read_by_type() {
        /// What a transport might store.
        #[derive(Clone, Debug, PartialEq)]
        struct Peer(u8);

        let host = ArgumentsHost::rpc(RpcMessage::new("sum", Value::Null));
        assert_eq!(host.switch_to_rpc().unwrap().get_context::<Peer>(), None);
        host.set_extension(Peer(4));
        let view = host.switch_to_rpc().unwrap();
        assert_eq!(view.get_context::<Peer>(), Some(Peer(4)));
        assert_eq!(view.get_context::<u8>(), None);
    }

    /// Scoped values are stored once per key, and not any more after the release.
    #[test]
    fn scoped_values_end_with_the_release() {
        let host = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
        let first = host.scoped_or_insert_with(1, || 10_u8).unwrap();
        assert_eq!(*host.scoped_or_insert_with(1, || 20_u8).unwrap(), 10);
        assert_eq!(*host.scoped_or_insert_with(2, || 30_u8).unwrap(), 30);
        assert!(host.scoped_or_insert_with(1, || 0_u16).is_none());
        host.release_scoped();
        assert!(host.scoped_or_insert_with(1, || 10_u8).is_none());
        assert_eq!(Arc::strong_count(&first), 1);
    }

    /// Clones of a host share their extensions.
    #[test]
    fn extensions_are_shared() {
        let host = ArgumentsHost::custom("test", ());
        host.clone().set_extension(1_u8);
        host.set_extension(2_u8);
        assert_eq!(host.extension::<u8>(), Some(2));
        assert_eq!(host.extension::<u16>(), None);
    }

    /// A header set twice keeps the later value, and one the response has already is not replaced.
    #[test]
    fn response_headers_are_moved_unless_present() {
        let host = ArgumentsHost::http(HttpRequest::new(
            http::Method::GET,
            http::Uri::from_static("/"),
            HeaderMap::new(),
            Vec::new(),
            crate::Body::empty(),
            1024,
        ));
        host.set_response_header(
            HeaderName::from_static("x-a"),
            HeaderValue::from_static("1"),
        );
        host.set_response_header(
            HeaderName::from_static("x-a"),
            HeaderValue::from_static("2"),
        );
        host.set_response_header(
            HeaderName::from_static("x-b"),
            HeaderValue::from_static("3"),
        );
        let mut headers = HeaderMap::new();
        headers.insert("x-b", HeaderValue::from_static("own"));
        host.apply_response_headers(&mut headers);
        assert_eq!(headers.get("x-a").unwrap(), "2");
        assert_eq!(headers.get("x-b").unwrap(), "own");
        assert_eq!(headers.len(), 2);
        // The headers are moved, not copied.
        let mut again = HeaderMap::new();
        host.apply_response_headers(&mut again);
        assert!(again.is_empty());
    }

    /// A context that is not HTTP ignores the call, and a host that set nothing leaves the headers alone.
    #[test]
    fn response_headers_need_http() {
        let rpc = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
        rpc.set_response_header(
            HeaderName::from_static("x-a"),
            HeaderValue::from_static("1"),
        );
        let mut headers = HeaderMap::new();
        rpc.apply_response_headers(&mut headers);
        assert!(headers.is_empty());
    }

    /// A description made by hand has the name given as its full name, until the full one is set.
    #[test]
    fn a_class_has_a_full_name() {
        let class = ClassInfo::new("Cats", Metadata::new());
        assert_eq!(class.type_name(), "Cats");
        let class = class.with_type_name("app::cats::Cats");
        assert_eq!(
            (class.name(), class.type_name()),
            ("Cats", "app::cats::Cats")
        );
    }

    /// A handshake tells whether the connection has ended and gives the request head.
    #[test]
    fn a_handshake_knows_whether_it_has_left() {
        let (head, ()) = http::Request::new(()).into_parts();
        let head = Arc::new(head);
        assert!(!Handshake::new(head.clone()).has_left());
        let left = Handshake::left(head.clone());
        assert!(left.has_left());
        assert_eq!(left.head().uri, head.uri);
    }
}
