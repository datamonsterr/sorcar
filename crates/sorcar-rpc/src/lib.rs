//! JSON-RPC 2.0 runtime server, client, discovery, locking, and local IPC transport.

pub mod client;
pub mod discovery;
pub mod events;
pub mod framing;
pub mod lock;
pub mod profile;
pub mod proto;
pub mod registry;
pub mod server;
pub mod transport;

pub use client::{CallOptions, Client, EventSubscription, require_capability};
pub use discovery::{Endpoint, EndpointKind, RuntimeInfo};
pub use events::EventBus;
pub use lock::ProfileLock;
pub use profile::Profile;
pub use proto::{
    ErrorCode, Notification, PROTOCOL_VERSION, Request, Response, ResponseMeta, RpcError,
};
pub use registry::{CallContext, Handler, HandlerFuture, Registry, RpcModule};
pub use server::{Server, ServerConfig};
