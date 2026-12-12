//! Accounts: the view model of SO's accounts, headroom labels, status bar, new-account names
//! and agent CLI detection (ACCT-001, 002, 006, 007, 008, 012, 013). SO is the source of
//! truth; the view model is a pure function of SO's replies. [`AccountService`] drives SO's
//! account RPCs on top of it (add, sign in, enable/disable, remove, flag, route preview,
//! import scan; ACCT-002..006, 010, 011, 014) and never reads or returns credential contents.

mod import;
mod labels;
mod names;
mod route;
mod rows;
mod service;
mod signin;
mod statusbar;

pub use import::{ImportDuplicate, ImportScan, ImportableLogin, scan_homes};
pub use labels::{
    format_reset_duration, reset_chip_label, reset_label, valid_reset_at, window_label,
};
pub use names::{
    CliProbe, CliStatus, NAME_RULE, check_account_name, detect_cli, next_account_name,
    shadows_command,
};
pub use route::{RouteChoice, RoutePreview};
pub use rows::{
    AccountRow, AccountsView, DEFAULT_LOW_PCT, HeadroomSummary, build_accounts_view,
    choices_for_harness, cooldown_label,
};
pub use service::{
    AccountError, AccountService, AccountServiceOptions, check_remove_confirmation,
    explain_unavailable,
};
pub use signin::{
    SignIn, SignInOutcome, SignInProgress, TerminalRequest, sign_in_outcome, terminal_request_for,
};
pub use statusbar::{
    AccountWarning, DaemonStatus, HarnessExhausted, StatusBar, daemon_status,
    earliest_reset_for_harness, flags_label, status_bar,
};
