//! Sign-in flow of one account (ACCT-003), over SO's `account_login_*` RPCs.
//!
//! SO either runs the login itself (`Running`, for example the Codex device login: URL and a
//! bounded, redacted output tail come back) or hands back a command for a terminal
//! (`Manual`: the UI opens the terminal, SO watches the account's auth file). Either way the
//! service polls SO until the account is signed in or the login ends.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use so_core::proto::{
    AccountLoginMode, AccountLoginStart, AccountLoginState, AccountLoginStatus, SignInState,
};
use sorcar_so::{SoConnection, SoError};

/// A command the UI runs in a terminal for a manual sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRequest {
    /// Account being signed in.
    pub account: String,
    /// The login command as SO displays it (shell-quoted, with its `env` prefix, redacted).
    pub command: String,
    /// What to do in the terminal, for example ``run `/login` inside the session``.
    pub note: Option<String>,
}

/// One poll of a sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInProgress {
    /// Whether SO runs the login or the user does in a terminal.
    pub mode: AccountLoginMode,
    /// SO's state of the login.
    pub state: AccountLoginState,
    /// Whether the account is signed in right now.
    pub signed_in: Option<SignInState>,
    /// The URL to open, once the login printed one.
    pub url: Option<String>,
    /// Last lines of the login's output (SO redacts secrets); empty in manual mode.
    pub output_tail: String,
    /// Exit code of the login process, once it ended.
    pub exit_code: Option<i32>,
}

impl From<AccountLoginStatus> for SignInProgress {
    fn from(s: AccountLoginStatus) -> Self {
        Self {
            mode: s.mode,
            state: s.state,
            signed_in: s.signed_in,
            url: s.url,
            output_tail: s.output_tail,
            exit_code: s.exit_code,
        }
    }
}

/// How a sign-in ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignInOutcome {
    /// The account is signed in.
    SignedIn,
    /// The login ended but the account still is not signed in (it exited 0 without
    /// credentials, or failed with `exit_code`).
    Failed {
        /// Exit code of the login process, when there was one.
        exit_code: Option<i32>,
        /// Last lines of output.
        output_tail: String,
    },
    /// The login was cancelled (the terminal closed, or [`SignIn::cancel`]).
    Cancelled,
    /// SO gave up waiting (15 minutes).
    Expired,
}

/// A running sign-in. Poll it with [`SignIn::wait_until_signed_in`] or [`SignIn::poll`].
#[derive(Debug, Clone)]
pub struct SignIn {
    conn: SoConnection,
    account: String,
    start: AccountLoginStart,
    interval: Duration,
}

impl SignIn {
    pub(super) fn new(
        conn: SoConnection,
        account: String,
        start: AccountLoginStart,
        interval: Duration,
    ) -> Self {
        Self {
            conn,
            account,
            start,
            interval,
        }
    }

    /// SO's id of this login.
    pub fn login_id(&self) -> &str {
        &self.start.login_id
    }

    /// The account being signed in.
    pub fn account(&self) -> &str {
        &self.account
    }

    /// Whether SO runs the login itself or the UI opens a terminal.
    pub fn mode(&self) -> AccountLoginMode {
        self.start.mode
    }

    /// The URL to open, when SO already saw one (`Running` mode).
    pub fn url(&self) -> Option<&str> {
        self.start.url.as_deref()
    }

    /// The terminal to open: `Some` in manual mode only.
    pub fn terminal_request(&self) -> Option<TerminalRequest> {
        terminal_request_for(&self.account, &self.start)
    }

    /// One poll of SO's login state.
    pub async fn poll(&self) -> Result<SignInProgress, SoError> {
        Ok(self
            .conn
            .account_login_poll(&self.start.login_id)
            .await?
            .into())
    }

    /// Polls every interval (2 s by default) and calls `on_progress` with each answer, until
    /// the account is signed in or the login ends.
    pub async fn wait_until_signed_in(
        &self,
        mut on_progress: impl FnMut(&SignInProgress),
    ) -> Result<SignInOutcome, SoError> {
        loop {
            let p = self.poll().await?;
            on_progress(&p);
            if let Some(outcome) = sign_in_outcome(&p) {
                return Ok(outcome);
            }
            tokio::time::sleep(self.interval).await;
        }
    }

    /// Cancels the login (the terminal was closed). Returns its final state.
    pub async fn cancel(&self) -> Result<SignInProgress, SoError> {
        Ok(self
            .conn
            .account_login_cancel(&self.start.login_id)
            .await?
            .into())
    }
}

/// The terminal a login start asks for: `Some` in manual mode only (pure).
pub fn terminal_request_for(account: &str, start: &AccountLoginStart) -> Option<TerminalRequest> {
    (start.mode == AccountLoginMode::Manual).then(|| TerminalRequest {
        account: account.to_string(),
        command: start.command.clone(),
        note: start.note.clone(),
    })
}

/// The outcome once the poll shows the login is over (or the account is signed in); `None`
/// while it is still going (pure).
pub fn sign_in_outcome(p: &SignInProgress) -> Option<SignInOutcome> {
    match p.state {
        // A manual login runs until the auth file shows up; SO's own login process is only
        // done when it exits (an already signed-in account is not a finished login).
        AccountLoginState::Running => (p.mode == AccountLoginMode::Manual
            && p.signed_in == Some(SignInState::SignedIn))
        .then_some(SignInOutcome::SignedIn),
        AccountLoginState::Succeeded if p.signed_in != Some(SignInState::SignedOut) => {
            Some(SignInOutcome::SignedIn)
        }
        AccountLoginState::Succeeded | AccountLoginState::Failed => Some(SignInOutcome::Failed {
            exit_code: p.exit_code,
            output_tail: p.output_tail.clone(),
        }),
        AccountLoginState::Cancelled => Some(SignInOutcome::Cancelled),
        AccountLoginState::Expired => Some(SignInOutcome::Expired),
    }
}
