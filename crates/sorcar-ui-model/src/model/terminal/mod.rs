//! Window-free PTY host, sessions, and workspace terminal retention.

mod grid;
mod host;
mod palette;
mod restore;
mod selection;
mod session;
mod workspaces;

pub use grid::{Span, styled_rows, styled_rows_with_palette};
pub use host::{HostError, TerminalHost};
pub use palette::{DEFAULT_BG, DEFAULT_FG};
pub use restore::{MAX_SAVED_LINES, SavedTerminal};
pub use selection::{CellPos, Selection};
pub use session::{TerminalSession, TerminalSessionError};
pub use workspaces::WorkspaceTerminals;
