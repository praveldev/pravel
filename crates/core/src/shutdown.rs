//! Where to listen and when to stop.

use std::{
    future::Future,
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

use pravel_common::{BoxFuture, ShutdownSignal};
use tokio::{net::TcpListener, sync::Notify};

/// Address accepted by `App::listen`: a port on all interfaces, a socket address or a bound listener.
#[derive(Debug)]
#[non_exhaustive]
pub enum ListenAddress {
    /// An address to bind.
    Address(SocketAddr),
    /// A listener that is already bound.
    Listener(TcpListener),
}

impl ListenAddress {
    /// Names the address for error messages.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Address(address) => address.to_string(),
            Self::Listener(listener) => listener.local_addr().map_or_else(
                |_| "a bound listener".to_owned(),
                |address| address.to_string(),
            ),
        }
    }

    /// Returns a bound listener. Fails when the address cannot be bound.
    pub(crate) async fn bind(self) -> io::Result<TcpListener> {
        match self {
            Self::Address(address) => TcpListener::bind(address).await,
            Self::Listener(listener) => Ok(listener),
        }
    }
}

impl From<u16> for ListenAddress {
    /// Selects a port on every IPv4 interface.
    fn from(port: u16) -> Self {
        Self::Address((Ipv4Addr::UNSPECIFIED, port).into())
    }
}

impl From<SocketAddr> for ListenAddress {
    /// Selects one address.
    fn from(address: SocketAddr) -> Self {
        Self::Address(address)
    }
}

impl From<TcpListener> for ListenAddress {
    /// Uses a bound listener.
    fn from(listener: TcpListener) -> Self {
        Self::Listener(listener)
    }
}

/// Stops a listening application from another task, like calling `app.close()` in NestJS.
#[derive(Debug, Clone, Default)]
pub struct ShutdownHandle {
    /// Stores one permit, so a request made before `listen` waits is not lost.
    requested: Arc<Notify>,
}

impl ShutdownHandle {
    /// Requests a graceful shutdown. Later calls do nothing.
    pub fn shutdown(&self) {
        self.requested.notify_one();
    }

    /// Waits for a shutdown request.
    async fn requested(&self) {
        self.requested.notified().await;
    }
}

/// The first request to stop, from a signal or a [`ShutdownHandle`]. One value covers initialization and
/// serving, so a request made in between is not lost.
pub(crate) struct StopRequest {
    first: BoxFuture<'static, Option<ShutdownSignal>>,
    /// Set once received. The inner option is empty for a request without a signal.
    received: Option<Option<ShutdownSignal>>,
}

impl StopRequest {
    /// Waits for the given signals, if any, and for the handle.
    pub(crate) fn new(signals: Option<Signals>, handle: ShutdownHandle) -> Self {
        Self::from_future(async move {
            tokio::select! {
                signal = next_signal(signals) => Some(signal),
                () = handle.requested() => None,
            }
        })
    }

    /// Creates a request that never comes.
    pub(crate) fn never() -> Self {
        Self::from_future(std::future::pending())
    }

    /// Creates a request that comes when the future resolves.
    fn from_future(first: impl Future<Output = Option<ShutdownSignal>> + Send + 'static) -> Self {
        Self {
            first: Box::pin(first),
            received: None,
        }
    }

    /// Waits until the application was asked to stop. Returns at once afterwards. Can be cancelled and repeated.
    pub(crate) async fn received(&mut self) {
        if self.received.is_none() {
            self.received = Some((&mut self.first).await);
        }
    }

    /// Reports whether the application was asked to stop.
    pub(crate) async fn is_received(&mut self) -> bool {
        tokio::select! {
            biased;
            () = self.received() => true,
            () = std::future::ready(()) => false,
        }
    }

    /// Returns the signal that asked to stop, or `None` when there was no request or it had no signal.
    pub(crate) fn signal(&self) -> Option<ShutdownSignal> {
        self.received.flatten()
    }
}

/// Waits for a signal, or forever when signals are not handled.
async fn next_signal(signals: Option<Signals>) -> ShutdownSignal {
    match signals {
        Some(mut signals) => signals.next().await,
        None => std::future::pending().await,
    }
}

/// Listens for operating system signals. Creating it replaces the default action of ending the process, for good.
/// Signals that arrive while nobody waits are kept.
#[cfg(unix)]
pub(crate) struct Signals {
    interrupt: tokio::signal::unix::Signal,
    terminate: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Signals {
    /// Installs the signal handlers. Fails when the operating system refuses.
    pub(crate) fn new() -> io::Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
        })
    }

    /// Waits for SIGINT or SIGTERM.
    async fn next(&mut self) -> ShutdownSignal {
        tokio::select! {
            _ = self.interrupt.recv() => ShutdownSignal::Sigint,
            _ = self.terminate.recv() => ShutdownSignal::Sigterm,
        }
    }
}

/// Listens for Ctrl+C, the only signal available on this platform. Presses while nobody waits are kept.
#[cfg(not(unix))]
pub(crate) struct Signals {
    interrupt: tokio::signal::windows::CtrlC,
}

#[cfg(not(unix))]
impl Signals {
    /// Installs the handler. Fails when the operating system refuses.
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            interrupt: tokio::signal::windows::ctrl_c()?,
        })
    }

    /// Waits for Ctrl+C.
    async fn next(&mut self) -> ShutdownSignal {
        self.interrupt.recv().await;
        ShutdownSignal::Sigint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request made before anybody waits is kept, and can be asked for repeatedly.
    #[tokio::test]
    async fn stop_request_is_kept() {
        let handle = ShutdownHandle::default();
        let mut stop = StopRequest::new(None, handle.clone());
        assert!(!stop.is_received().await);
        handle.shutdown();
        assert!(stop.is_received().await && stop.is_received().await);
        assert_eq!(stop.signal(), None);
        assert!(!StopRequest::never().is_received().await);
    }
}
