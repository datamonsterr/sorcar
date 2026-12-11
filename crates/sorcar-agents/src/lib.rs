//! Headless, I/O-free chat and account model: agent chats are SO runs.
//!
//! Everything here is plain data plus pure reducers and functions, so a service layer can
//! drive it from SO events and a GPUI view can render [`view::ChatViewModel`]. There is no
//! socket, process, file or clock access in this crate.

pub mod accounts;
pub mod composer;
pub mod history;
pub mod naming;
pub mod notify;
pub mod session;
pub mod spawn;
pub mod status;
pub mod streaming;
pub mod tools;
pub mod transcript;
pub mod view;
