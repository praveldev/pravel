//! Message and event patterns, transports and a TCP transport for pravel.
//!
//! This crate corresponds to `@nestjs/microservices`. Handlers are declared like HTTP routes, with
//! [`message_pattern`] and [`event_pattern`]; a [`Transport`] delivers messages to a [`MessageRouter`]; a
//! [`ClientProxy`] sends messages to another service. [`TcpServer`] and [`TcpClient`] speak the wire format of
//! NestJS's `Transport.TCP`.

mod client;
#[cfg(doctest)]
mod compile_errors;
mod handlers;
mod microservice;
mod packet;
mod pattern;
mod router;
mod tcp;
#[cfg(test)]
mod test_log;
#[cfg(test)]
mod testing;
mod transport;

pub use client::{ClientError, ClientProxy};
pub use handlers::{RpcContextArg, event_pattern, message_pattern, rpc_context};
pub use microservice::{
    ConnectMicroservice, Microservice, MicroserviceOptions, create_microservice,
};
pub use packet::{PacketError, RequestKind, RequestPacket, ResponsePacket};
pub use pattern::Pattern;
pub use router::{EventOutcome, MessageRouter};
pub use tcp::{TcpClient, TcpContext, TcpServer};
pub use transport::{ClientTransport, HandlerKind, Transport};
