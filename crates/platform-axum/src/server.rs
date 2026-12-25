//! The accept loop: hyper's HTTP/1 connections, served directly so that the header timeout can be set.
//!
//! `axum::serve` builds its hyper connections without a timer, so hyper ignores any header timeout. This module
//! does the same work with the settings of [`ServeOptions`].
//!
//! # One connection
//!
//! Each connection is a task. Each request on it runs in a task of its own, so a client that leaves does not
//! cancel a handler (rule D1). When the server is asked to stop:
//!
//! - a connection that has seen no request is dropped at once, because hyper would wait for a head until the
//!   header timeout, or for ever without one;
//! - any other connection goes through hyper's graceful shutdown: an idle one closes at once, one with a running
//!   request closes after its response, however slowly the client reads it. Hyper also closes a connection
//!   that holds half a head of a further request. The shutdown timeout of the application is the only limit.
//!
//! The one case this can lose is a request that is still in the socket buffer, unread, at that moment. The
//! listener is closing as well, so the client sees the same as if it had connected a moment later.
//!
//! # TLS
//!
//! With the feature `tls` and `ServeOptions::https`, each accepted socket goes through the TLS handshake inside the
//! task of its connection, so a slow or silent client never holds up the accept loop, and a failed handshake only
//! ends its own connection. The handshake has the time limit of `header_read_timeout`, or one minute when that is
//! `None`, because a handshake that never ends would hold a socket for ever. Hyper starts its own header timer once
//! the handshake is done, so a client may take up to twice the limit to deliver its first request head. When the
//! server is asked to stop, a connection still in its handshake is dropped, like one that has seen no request.
//!
//! # Limit on connections
//!
//! With `ServeOptions::max_connections`, the server does not accept while that many connection tasks are alive, so
//! further clients wait in the queue of the operating system. A task lives from `accept` until its connection ends
//! or is upgraded; requests of departed clients do not count.

use std::{
    convert::Infallible,
    io,
    net::SocketAddr,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::Router;
use hyper::{
    Request,
    body::Incoming,
    server::conn::http1,
    service::{Service, service_fn},
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use pravel_common::BoxFuture;
use pravel_core::ServeOptions;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    task::{JoinError, JoinSet},
    time::sleep,
};

use crate::internal_error;

#[cfg(feature = "tls")]
mod tls;
#[cfg(feature = "tls")]
use tls::Tls;

/// Without the feature `tls` there is no TLS setting, so no value of this type exists.
#[cfg(not(feature = "tls"))]
#[derive(Clone)]
enum Tls {}

/// How long a TLS handshake may take when the application sets no header timeout.
#[cfg(feature = "tls")]
const DEFAULT_HANDSHAKE_LIMIT: Duration = Duration::from_secs(60);

/// How long the server waits after a failed `accept`, unless the error concerns one peer only.
const ACCEPT_RETRY: Duration = Duration::from_secs(1);

/// What every connection needs besides its socket.
#[derive(Clone)]
struct Shared {
    /// The router, as a hyper service.
    service: TowerToHyperService<Router>,
    /// How long a client may take to send a request head.
    header_read_timeout: Option<Duration>,
    /// Held by every running request; the sender is gone once none is left.
    running: mpsc::Sender<()>,
    /// Becomes `true` when the server asks connections to stop.
    stopped: watch::Receiver<bool>,
}

/// Accepts connections until `shutdown` resolves, then stops accepting, closes connections as described in the
/// module documentation and waits for every running request, also those whose client has left.
pub(crate) async fn serve(
    service: Router,
    listener: TcpListener,
    options: ServeOptions,
    mut shutdown: BoxFuture<'static, ()>,
) -> io::Result<()> {
    // Nothing is ever sent: `recv` returns `None` once every running request has dropped its sender.
    let (running, mut idle) = mpsc::channel::<()>(1);
    let (stop, stopped) = watch::channel(false);
    let shared = Shared {
        service: TowerToHyperService::new(service),
        header_read_timeout: options.header_read_timeout.filter(|limit| fits(*limit)),
        running,
        stopped,
    };
    let tls = tls_for(&options, shared.header_read_timeout)?;
    let mut connections: JoinSet<()> = JoinSet::new();
    let limit = options.max_connections.unwrap_or(usize::MAX);
    let mut limit_reached = false;
    loop {
        tokio::select! {
            biased;
            () = &mut shutdown => break,
            Some(ended) = connections.join_next(), if !connections.is_empty() => log_ended(ended),
            accepted = listener.accept(), if connections.len() < limit => match accepted {
                Ok((stream, peer)) => {
                    connections.spawn(accept_connection(stream, peer, shared.clone(), tls.clone()));
                    // Only the first time: a server at its limit would repeat this for every client.
                    if !limit_reached && connections.len() >= limit {
                        limit_reached = true;
                        tracing::warn!("{limit} connections are open, the limit; further clients wait");
                    }
                }
                Err(error) if concerns_one_peer(&error) => {
                    tracing::debug!("a connection was lost before it was accepted: {error}");
                }
                Err(error) => {
                    tracing::warn!("cannot accept a connection, trying again in a second: {error}");
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = sleep(ACCEPT_RETRY) => {}
                    }
                }
            },
        }
    }
    drop(listener);
    stop.send_replace(true);
    while let Some(ended) = connections.join_next().await {
        log_ended(ended);
    }
    // The connections are gone, and with them their senders; what is left is requests of departed clients.
    drop(shared);
    idle.recv().await;
    Ok(())
}

/// Prepares TLS when the options ask for it. Fails with `InvalidData` when the PEM is not usable.
#[cfg(feature = "tls")]
fn tls_for(
    options: &ServeOptions,
    header_read_timeout: Option<Duration>,
) -> io::Result<Option<Tls>> {
    let limit = header_read_timeout.unwrap_or(DEFAULT_HANDSHAKE_LIMIT);
    options
        .https
        .as_ref()
        .map(|https| Tls::new(https, limit))
        .transpose()
}

/// Without the feature, no TLS is prepared, and `check_serve_options` has refused the options that ask for it.
#[cfg(not(feature = "tls"))]
fn tls_for(
    _options: &ServeOptions,
    _header_read_timeout: Option<Duration>,
) -> io::Result<Option<Tls>> {
    Ok(None)
}

/// Checks the settings before the port is bound: the limit on connections must not be 0, and HTTPS needs the feature
/// `tls` and a usable certificate and key.
pub(crate) fn check_options(options: &ServeOptions) -> io::Result<()> {
    if options.max_connections == Some(0) {
        let message = "the limit on connections must not be 0; `None` means no limit";
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    }
    #[cfg(feature = "tls")]
    if let Some(https) = &options.https {
        return tls::check(https);
    }
    #[cfg(not(feature = "tls"))]
    if options.https.is_some() {
        return Err(io::Error::other(
            "HTTPS needs the `tls` feature of pravel-platform-axum",
        ));
    }
    let _ = options;
    Ok(())
}

/// Tells whether a time limit can be added to the current time. Hyper panics on every connection when it cannot,
/// so a limit that does not fit counts as none.
fn fits(limit: Duration) -> bool {
    tokio::time::Instant::now().checked_add(limit).is_some()
}

/// Tells whether a failed `accept` concerns one peer only: a connection that was refused, aborted or reset before
/// it was accepted. The next `accept` is not affected, so the server tries again at once.
fn concerns_one_peer(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// Logs a connection task that ended by a panic or was cancelled.
fn log_ended(ended: Result<(), JoinError>) {
    if let Err(error) = ended {
        if error.is_panic() {
            tracing::error!("a connection task panicked: {error}");
        } else {
            tracing::debug!("a connection task was cancelled: {error}");
        }
    }
}

/// Resolves when the server asks connections to stop, or has gone away.
async fn stop_requested(stop: &mut watch::Receiver<bool>) {
    // An error means the sender is gone, which also means: stop.
    let _ = stop.wait_for(|requested| *requested).await.is_ok();
}

/// Completes the TLS handshake when there is one, then serves the connection. A stop request ends a handshake that
/// has not finished.
async fn accept_connection(stream: TcpStream, peer: SocketAddr, shared: Shared, tls: Option<Tls>) {
    if let Err(error) = stream.set_nodelay(true) {
        tracing::debug!("cannot set TCP_NODELAY: {error}");
    }
    let Some(tls) = tls else {
        return serve_connection(stream, peer, shared).await;
    };
    #[cfg(feature = "tls")]
    {
        let mut stopped = shared.stopped.clone();
        let secured = tokio::select! {
            biased;
            () = stop_requested(&mut stopped) => return,
            secured = tls.accept(stream) => secured,
        };
        if let Some(secured) = secured {
            serve_connection(secured, peer, shared).await;
        }
    }
    #[cfg(not(feature = "tls"))]
    match tls {}
}

/// Serves one connection until it ends, as described in the module documentation.
async fn serve_connection<S>(stream: S, peer: SocketAddr, shared: Shared)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Shared {
        service,
        header_read_timeout,
        running,
        mut stopped,
    } = shared;
    let seen = Arc::new(AtomicBool::new(false));
    let request_seen = seen.clone();
    let hyper_service = service_fn(move |mut request: Request<Incoming>| {
        request_seen.store(true, Ordering::Relaxed);
        request.extensions_mut().insert(peer);
        let (service, running) = (service.clone(), running.clone());
        async move {
            // The task is not cancelled when the client leaves; the only error is a panic.
            let task = tokio::spawn(async move {
                let _running = running;
                service.call(request).await
            });
            match task.await {
                Ok(Ok(response)) => Ok(response),
                Ok(Err(never)) => match never {},
                Err(_) => Ok::<_, Infallible>(internal_error()),
            }
        }
    });
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout);
    let mut connection = pin!(
        builder
            .serve_connection(TokioIo::new(stream), hyper_service)
            .with_upgrades()
    );
    tokio::select! {
        biased;
        result = connection.as_mut() => return log_closed(result),
        () = stop_requested(&mut stopped) => {}
    }
    if !seen.load(Ordering::Relaxed) {
        return;
    }
    connection.as_mut().graceful_shutdown();
    log_closed(connection.await);
}

/// Logs how a connection ended when hyper reports an error, for example a client that left.
fn log_closed(result: Result<(), hyper::Error>) {
    if let Err(error) = result {
        tracing::debug!("a connection ended with an error: {error}");
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[cfg(feature = "tls")]
mod tls_tests;
