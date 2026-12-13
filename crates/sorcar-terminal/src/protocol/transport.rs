//! Local transport used by the terminal protocol.

pub use sorcar_rpc::transport::local::{
    ConnReader, ConnWriter, Connection, Listener, LocalEndpoint as Endpoint, connect,
};
