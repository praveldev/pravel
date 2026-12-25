//! The boundary between the core and an HTTP library.

use std::{fmt, future::Future, sync::Arc, time::Duration};

use pravel_common::{
    ArgumentsHost, BadRequestException, BoxFuture, Exception, HandlerInfo, HttpResponse, Method,
    NotFoundException,
};
use tokio::net::TcpListener;

use crate::{
    AppError, Pipeline, RouteDescription,
    pipeline::{ErasedFilter, exception_response},
    versioning::VersionSource,
};

/// Connects the core to an HTTP library (`AbstractHttpAdapter`).
pub trait HttpAdapter: Send + Sized + 'static {
    /// Whether routes are compiled for this adapter. Only `NoHttp` sets it to `false`.
    #[doc(hidden)]
    const SERVES_HTTP: bool = true;

    /// Request service built from the routes.
    type Service: Clone + Send + Sync + 'static;

    /// Builds the request service. Fails when the platform cannot register a route.
    fn build(self, routes: HttpRoutes) -> Result<Self::Service, AppError>;

    /// Checks the settings before the port is bound. `listen` fails with `AppError::Listen`, carrying this error,
    /// when it returns one. The default refuses `https`, as an adapter that cannot serve HTTPS must.
    fn check_serve_options(options: &ServeOptions) -> std::io::Result<()> {
        match options.https {
            Some(_) => Err(std::io::Error::other("this adapter does not serve HTTPS")),
            None => Ok(()),
        }
    }

    /// Serves connections until `shutdown` resolves, then waits for running requests. Fails on a server I/O error.
    ///
    /// `options` carries the settings the application chose; an adapter should honour all of them.
    ///
    /// A request that has started must run to completion even when its client disconnects, as in NestJS, where a
    /// promise cannot be cancelled. The returned future must not resolve before all such requests are done, so that
    /// shutdown can wait for them.
    fn serve(
        service: Self::Service,
        listener: TcpListener,
        options: ServeOptions,
        shutdown: BoxFuture<'static, ()>,
    ) -> impl Future<Output = std::io::Result<()>> + Send + 'static;
}

/// Settings of the server, chosen on the application and handed to `HttpAdapter::serve`.
///
/// The type is `#[non_exhaustive]`: start from `ServeOptions::default()` and set the fields you need.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// How long a client may take to send a complete request head (`server.headersTimeout` in Node).
    /// `None` means no limit.
    pub header_read_timeout: Option<Duration>,
    /// Serve HTTPS with these keys. `None`, the default, serves plain HTTP.
    pub https: Option<HttpsOptions>,
    /// How many connections may be open at once (`server.maxConnections` in Node). `None` means no limit.
    pub max_connections: Option<usize>,
}

/// A certificate chain and private key for HTTPS (`httpsOptions`), as PEM.
#[derive(Clone)]
#[non_exhaustive]
pub struct HttpsOptions {
    cert_pem: Vec<u8>,
    key_pem: Vec<u8>,
}

impl HttpsOptions {
    /// Takes PEM bytes of the certificate chain and of the private key. They are parsed by the adapter at `listen`.
    pub fn from_pem(cert_pem: impl Into<Vec<u8>>, key_pem: impl Into<Vec<u8>>) -> Self {
        Self {
            cert_pem: cert_pem.into(),
            key_pem: key_pem.into(),
        }
    }

    /// Returns the PEM bytes of the certificate chain.
    pub fn cert_pem(&self) -> &[u8] {
        &self.cert_pem
    }

    /// Returns the PEM bytes of the private key.
    pub fn key_pem(&self) -> &[u8] {
        &self.key_pem
    }
}

impl fmt::Debug for HttpsOptions {
    /// Writes the type name only, so that the private key never reaches a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpsOptions").finish_non_exhaustive()
    }
}

/// How long a client may take to send a request head unless told otherwise.
pub(crate) const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(60);

impl Default for ServeOptions {
    /// Returns the defaults: a header timeout of 60 seconds.
    fn default() -> Self {
        Self {
            header_read_timeout: Some(DEFAULT_HEADER_READ_TIMEOUT),
            https: None,
            max_connections: None,
        }
    }
}

/// Everything an adapter needs to serve requests. Only the core creates it.
#[non_exhaustive]
pub struct HttpRoutes {
    /// Every route of the application.
    pub routes: Vec<CompiledRoute>,
    /// Answers requests that match no route.
    pub not_found: Arc<NotFoundHandler>,
    /// Maximum body size in bytes, to pass to `HttpRequest::new`.
    pub body_limit: usize,
}

/// One route handed to the adapter.
///
/// Under HEADER and MEDIA_TYPE versioning, routes that share a method and a path are one `CompiledRoute` with
/// several candidates, and the request's version picks one.
#[derive(Clone)]
pub struct CompiledRoute {
    pub(crate) method: Method,
    pub(crate) path: String,
    /// The chain of the first candidate, which answers when there is only one.
    pub(crate) first: Arc<Pipeline>,
    pub(crate) candidates: Arc<[Candidate]>,
    /// Where the version of a request is read, for the kinds of versioning that do not put it in the path.
    pub(crate) source: Option<VersionSource>,
    pub(crate) not_found: Arc<NotFoundHandler>,
}

/// One handler that may answer a route, with the version it declares.
pub(crate) struct Candidate {
    pub(crate) pipeline: Arc<Pipeline>,
    /// What the handler declares, with the version in effect.
    pub(crate) description: RouteDescription,
}

impl CompiledRoute {
    /// Returns the HTTP method.
    pub fn method(&self) -> &Method {
        &self.method
    }

    /// Returns the full path in NestJS syntax, prefix and version included and literal segments percent-encoded.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the chain that answers every request of the route, when there is no choice to make: the version, if
    /// any, is in the path, so the route has one handler. `None` when `dispatch_http` has to pick among several. An
    /// adapter that takes this chain runs it directly and skips the pick, which a request would otherwise pay for.
    pub fn pipeline(&self) -> Option<&Arc<Pipeline>> {
        self.source.is_none().then_some(&self.first)
    }

    /// Runs the route for an HTTP request: picks the candidate for the request's version, then runs its chain.
    /// Answers 404 through the global filters when no candidate matches.
    pub async fn dispatch_http(&self, host: ArgumentsHost) -> HttpResponse {
        let chosen = match &self.source {
            Some(source) => source.choose(&self.candidates, &host),
            None => self.candidates.first(),
        };
        match chosen {
            Some(candidate) => candidate.pipeline.dispatch_http(host).await,
            None => self.not_found.dispatch_http(host).await,
        }
    }

    /// Answers a request whose path parameters could not be decoded, through the global filters.
    pub async fn reject_http(
        &self,
        host: ArgumentsHost,
        error: BadRequestException,
    ) -> HttpResponse {
        self.first.reject_http(host, error).await
    }

    /// Returns the handlers of the route in the order of their choice, with what is known of their types.
    pub fn descriptions(&self) -> impl Iterator<Item = &RouteDescription> {
        self.candidates
            .iter()
            .map(|candidate| &candidate.description)
    }

    /// Returns the handlers of the route, for logs and tests.
    pub fn handlers(&self) -> impl Iterator<Item = &HandlerInfo> {
        self.candidates
            .iter()
            .map(|candidate| candidate.pipeline.handler())
    }
}

/// Answers unmatched requests, like the handler NestJS registers after all routes.
pub struct NotFoundHandler {
    pub(crate) filters: Box<[Arc<dyn ErasedFilter>]>,
}

impl NotFoundHandler {
    /// Answers an unmatched request with `Cannot <METHOD> <path and query>`, through the global filters.
    pub async fn dispatch_http(&self, host: ArgumentsHost) -> HttpResponse {
        let _release = crate::pipeline::Release(&host);
        exception_response(&self.filters, &self.filters, not_found(&host), &host).await
    }
}

/// Creates the exception for an unmatched request, or a context error when the host is not HTTP.
fn not_found(host: &ArgumentsHost) -> Exception {
    match host.switch_to_http() {
        Ok(http) => {
            let request = http.get_request();
            let uri = request.uri();
            let target = uri
                .path_and_query()
                .map_or(uri.path(), |full| full.as_str());
            NotFoundException::new(format!("Cannot {} {target}", request.method())).into()
        }
        Err(error) => error,
    }
}
