//! Traits, context, replies and exceptions shared by every pravel crate.
//!
//! This crate corresponds to `@nestjs/common`. It knows nothing about modules, routing or servers.

mod body;
mod context;
mod decode;
mod direct;
mod enhancers;
mod exception;
mod file;
mod http_exceptions;
mod lifecycle;
mod metadata;
mod middleware;
mod pipes;
mod reply;
mod request;
mod sse;
#[cfg(test)]
mod test_util;
mod urlencoded;
mod validation;

use std::{future::Future, pin::Pin};

/// The name the framework goes by in everything it sends or stores: the events of the WebSocket protocol
/// (`<NAMESPACE>:recover`), the keys and channels of the Redis parts (`<NAMESPACE>:ws:..`) and the prefix of its
/// messages. Code that runs builds those names from it, so the framework has one place to rename.
///
/// Changing it after a release breaks clients that speak the protocol and data that was stored under the old name.
pub const NAMESPACE: &str = "pravel";

pub use bytes::Bytes;
pub use http::{Extensions, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
/// The crates behind JSON, so that an application and the code of macros name the versions that pravel uses.
pub use serde;
pub use serde_json;
pub use serde_json::Value;

pub use body::Body;
pub use context::{
    ArgumentsHost, ClassInfo, ContextType, ContextTypeError, ExecutionContext, HandlerInfo,
    Handshake, HttpArgumentsHost, RpcArgumentsHost, RpcMessage,
};
pub use enhancers::{
    ArgumentMetadata, CallHandler, CanActivate, ExceptionFilter, Interceptor, NextHandler,
    ParamType, PipeTransform,
};
pub use exception::{Catch, Exception, Outcome, RpcException, default_exception_reply};
pub use file::StreamableFile;
pub use http_exceptions::*;
pub use lifecycle::{
    BeforeApplicationShutdown, OnApplicationBootstrap, OnApplicationShutdown, OnModuleDestroy,
    OnModuleInit, ShutdownSignal,
};
pub use metadata::{Metadata, MetadataKey};
pub use middleware::{Middleware, Next};
pub use pipes::{
    ArrayItems, DefaultValuePipe, DeserializePipe, ParseArrayPipe, ParseBoolPipe, ParseIntPipe,
};
pub use reply::{IntoReply, Reply};
pub use request::{BODY_LIMIT, HttpRequest};
pub use sse::MessageEvent;
#[doc(hidden)]
pub use urlencoded::urlencoded_to_value;
pub use validation::{Validate, ValidationPipe, ensure_valid};

/// Result used across pravel. The error defaults to [`Exception`].
pub type Result<T, E = Exception> = std::result::Result<T, E>;

/// Boxed, sendable future used at type-erasure points.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// HTTP response produced by the pipeline.
pub type HttpResponse = http::Response<Body>;

#[cfg(test)]
mod namespace_tests {
    /// The namespace has the value that the documented wire format and the stored data use.
    #[test]
    fn the_namespace_is_the_one_of_the_documented_wire_format() {
        assert_eq!(super::NAMESPACE, "pravel");
    }
}
