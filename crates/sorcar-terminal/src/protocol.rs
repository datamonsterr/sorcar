//! Wire protocol, length-prefixed JSON framing, and local IPC transport for `sorcar-ptyd`.

pub mod frame;
pub mod messages;
pub mod transport;

pub use frame::{MAX_FRAME_BYTES, read_frame, write_frame};
pub use messages::{
    ClientMessage, ErrorBody, ErrorCode, Event, PROTOCOL_VERSION, Request, Response, ServerMessage,
    SpawnRequest, TerminalInfo, TerminalState,
};
pub use transport::{ConnReader, ConnWriter, Connection, Endpoint, Listener, connect};
