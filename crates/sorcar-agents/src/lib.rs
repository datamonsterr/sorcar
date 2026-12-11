//! Chat and account model and services: agent chats are SO runs.
//!
//! Everything here is plain data plus pure reducers and functions, so a service layer can
//! drive it from SO events and a GPUI view can render [`view::ChatViewModel`]. Only
//! [`service`] (the async chat service over SO), [`store`] (its SQLite record) and
//! [`accounts::AccountService`] do I/O.

pub mod accounts;
pub mod composer;
pub mod history;
pub mod naming;
pub mod notify;
pub mod service;
pub mod session;
pub mod spawn;
pub mod status;
pub mod store;
pub mod streaming;
pub mod tools;
pub mod transcript;
pub mod view;
