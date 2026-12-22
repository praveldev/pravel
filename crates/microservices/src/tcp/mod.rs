//! The TCP transport, compatible with the `Transport.TCP` of NestJS.

mod client;
pub(crate) mod frame;
mod server;

use std::{net::SocketAddr, sync::Arc};

pub use client::TcpClient;
pub use server::TcpServer;

/// The default limit for the text of one message: 16 MiB, the one of NestJS 12.
const DEFAULT_MAX_MESSAGE_SIZE: usize = 16 * 1024 * 1024;

/// Describes a message received over TCP (`TcpContext`).
#[derive(Debug, Clone)]
pub struct TcpContext {
    pattern: Arc<str>,
    peer: SocketAddr,
}

impl TcpContext {
    /// Creates the context of a message from `peer` sent to `pattern`, for a test or a transport that stands in for
    /// TCP.
    pub fn new(pattern: impl Into<Arc<str>>, peer: SocketAddr) -> Self {
        Self {
            pattern: pattern.into(),
            peer,
        }
    }

    /// Returns the pattern as text: a string pattern itself, JSON text for any other (`getPattern`).
    pub fn get_pattern(&self) -> &str {
        &self.pattern
    }

    /// Returns the address of the caller.
    pub fn peer_address(&self) -> SocketAddr {
        self.peer
    }
}
