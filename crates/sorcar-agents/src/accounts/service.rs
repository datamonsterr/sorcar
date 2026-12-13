//! [`AccountService`]: SO's accounts, driven over the Operator connection (ADR-0020).
//!
//! SO is the only source of truth. Every method is one or a few RPCs plus the pure view
//! model of this module. Nothing here reads a credential file, and no value returned, logged
//! or written by the service carries file content or a token (ACCT-004).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use so_core::Harness;
use so_core::proto::{
    AccountAddParams, AccountFlagParams, AccountFlagUntil, HarnessesView, RouteResult, StatusResult,
};
use sorcar_so::{SoConnection, SoError};

use super::names::{check_account_name, next_account_name, shadows_command};
use super::rows::{AccountRow, AccountsView, DEFAULT_LOW_PCT, build_accounts_view};
use super::signin::SignIn;
use super::statusbar::{StatusBar, status_bar};

/// What can go wrong in an account action.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// The name breaks SO's rule (cites it); nothing was created.
    #[error("{0}")]
    InvalidName(String),
    /// The name would shadow an existing command on `PATH`; nothing was created.
    #[error("account name `{0}` would shadow a command on PATH")]
    ShadowsCommand(String),
    /// Every `<harness>-<n>` name is taken.
    #[error("no free account name for harness {0}")]
    NoFreeName(Harness),
    /// The typed confirmation is not the account name; nothing was removed.
    #[error("typed name does not match `{expected}`; nothing was removed")]
    ConfirmationMismatch {
        /// The account that was to be removed.
        expected: String,
    },
    /// A flag duration must be at least one hour.
    #[error("a cooldown must last at least 1 hour")]
    InvalidDuration,
    /// SO refused or could not be reached.
    #[error(transparent)]
    So(#[from] SoError),
    /// Scanning or importing homes failed locally.
    #[error("{0}")]
    Scan(String),
}

impl AccountError {
    /// The text to show a user: SO's own message for SO errors (without the RPC code).
    pub fn user_message(&self) -> String {
        match self {
            Self::So(SoError::Rpc { message, .. }) => message.clone(),
            other => other.to_string(),
        }
    }
}

/// Tunables of the service; tests shorten the timings.
#[derive(Debug, Clone)]
pub struct AccountServiceOptions {
    /// How often a sign-in is polled (ACCT-003: 2 s).
    pub poll_interval: Duration,
    /// Upper bound for the status bar's daemon probe (ACCT-013: 5 s).
    pub status_timeout: Duration,
    /// SO's `low_pct` for headroom warnings.
    pub low_pct: f64,
    /// `PATH` used to pre-check that a new account name would not shadow a command (SO checks
    /// again). `None` skips the pre-check.
    pub path_var: Option<OsString>,
    /// The user's home directory, for the import scan (`~/.codex`, `~/.claude`, ...).
    pub home: Option<PathBuf>,
}

impl Default for AccountServiceOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(2),
            status_timeout: Duration::from_secs(5),
            low_pct: DEFAULT_LOW_PCT,
            path_var: std::env::var_os("PATH"),
            home: std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from),
        }
    }
}

/// The account service: cheap to clone, shares the SO connection.
#[derive(Debug, Clone)]
pub struct AccountService {
    pub(super) conn: SoConnection,
    pub(super) options: AccountServiceOptions,
}

fn is_executable_file(p: &Path) -> bool {
    p.is_file()
}

impl AccountService {
    /// A service over `conn` with default options.
    pub fn new(conn: SoConnection) -> Self {
        Self::with_options(conn, AccountServiceOptions::default())
    }

    /// A service over `conn` with explicit options.
    pub fn with_options(conn: SoConnection, options: AccountServiceOptions) -> Self {
        Self { conn, options }
    }

    /// The SO connection (shared with the chat service).
    pub fn connection(&self) -> &SoConnection {
        &self.conn
    }

    /// The accounts list: one row per SO account plus the model catalog (ACCT-001).
    pub async fn accounts(&self) -> Result<AccountsView, AccountError> {
        let view = self.conn.list_harnesses(false).await?;
        Ok(build_accounts_view(&view, Utc::now(), self.options.low_pct))
    }

    /// The status bar. When no daemon answers within the status timeout it is `SO unavailable`
    /// (ACCT-013); the call itself never fails.
    pub async fn status_bar(&self) -> StatusBar {
        let probe = async {
            let status: StatusResult = self.conn.status().await?;
            let view: Option<HarnessesView> = self.conn.list_harnesses(false).await.ok();
            Ok::<_, SoError>((status, view))
        };
        let result = tokio::time::timeout(self.options.status_timeout, probe).await;
        match result {
            Ok(Ok((status, view))) => status_bar(
                Some(&status),
                view.as_ref(),
                self.options.low_pct,
                Utc::now(),
            ),
            _ => status_bar(None, None, self.options.low_pct, Utc::now()),
        }
    }

    /// Adds an account (ACCT-002). With no `name` the lowest free `<harness>-<n>` is used.
    /// The name is validated here first; SO validates again and its error text is kept.
    /// `home` links an existing credential home instead of the default `~/.<name>`.
    pub async fn add(
        &self,
        harness: Harness,
        name: Option<String>,
        home: Option<String>,
    ) -> Result<AccountRow, AccountError> {
        let name = match name {
            Some(n) => {
                check_account_name(&n)
                    .map_err(|error| AccountError::InvalidName(error.to_string()))?;
                if self.shadows(&n) {
                    return Err(AccountError::ShadowsCommand(n));
                }
                n
            }
            None => {
                let list = self.conn.account_list().await?;
                let existing: Vec<&str> = list.accounts.iter().map(|a| a.name.as_str()).collect();
                next_account_name(harness, &existing, &|n| self.shadows(n))
                    .ok_or(AccountError::NoFreeName(harness))?
            }
        };
        let view = self
            .conn
            .account_add(AccountAddParams {
                name,
                harness,
                home,
                cap: None,
                priority: None,
                pools: None,
            })
            .await?;
        Ok(AccountRow::from_view(
            &view,
            Utc::now(),
            self.options.low_pct,
        ))
    }

    fn shadows(&self, name: &str) -> bool {
        self.options
            .path_var
            .as_deref()
            .is_some_and(|p| shadows_command(name, p, &is_executable_file))
    }

    /// Starts signing in to `name` (ACCT-003). See [`SignIn`].
    pub async fn sign_in(&self, name: &str) -> Result<SignIn, AccountError> {
        let start = self.conn.account_login_start(name).await?;
        Ok(SignIn::new(
            self.conn.clone(),
            name.to_string(),
            start,
            self.options.poll_interval,
        ))
    }

    /// Enables an account for routing (ACCT-005).
    pub async fn enable(&self, name: &str) -> Result<AccountRow, AccountError> {
        let v = self.conn.account_enable(name).await?;
        Ok(self.row(&v))
    }

    /// Disables an account: auto routing no longer picks it (ACCT-005).
    pub async fn disable(&self, name: &str) -> Result<AccountRow, AccountError> {
        let v = self.conn.account_disable(name).await?;
        Ok(self.row(&v))
    }

    /// Removes an account, only when `typed_confirmation` is exactly `name`. Without `purge`
    /// the credential home stays on disk (ACCT-005). Returns whether SO removed it.
    pub async fn remove(
        &self,
        name: &str,
        typed_confirmation: &str,
        purge: bool,
    ) -> Result<bool, AccountError> {
        check_remove_confirmation(name, typed_confirmation)?;
        Ok(self.conn.account_remove(name, purge).await?.removed)
    }

    /// Flags (cools down) an account for `hours` (ACCT-006).
    pub async fn flag(&self, name: &str, hours: u32) -> Result<AccountRow, AccountError> {
        if hours == 0 {
            return Err(AccountError::InvalidDuration);
        }
        let until = Utc::now() + chrono::Duration::hours(i64::from(hours));
        let v = self
            .conn
            .account_flag(AccountFlagParams {
                name: name.to_string(),
                pool: None,
                until: Some(AccountFlagUntil::At(until)),
                clear: false,
                reason: None,
            })
            .await?;
        Ok(self.row(&v))
    }

    /// Clears the cooldown of an account (ACCT-006).
    pub async fn clear_flag(&self, name: &str) -> Result<AccountRow, AccountError> {
        let v = self
            .conn
            .account_flag(AccountFlagParams {
                name: name.to_string(),
                pool: None,
                until: None,
                clear: true,
                reason: None,
            })
            .await?;
        Ok(self.row(&v))
    }

    /// Which harness, account and model SO would pick for `prompt`, with the rationale and
    /// alternatives. SO's `route` creates no run (ACCT-011).
    pub async fn route_preview(
        &self,
        prompt: impl Into<String>,
    ) -> Result<RouteResult, AccountError> {
        Ok(self.conn.route(prompt).await?)
    }

    fn row(&self, v: &so_core::proto::AccountView) -> AccountRow {
        AccountRow::from_view(v, Utc::now(), self.options.low_pct)
    }
}

/// The typed-confirmation check of a removal: only the exact account name passes (ACCT-005).
/// Pure; [`AccountService::remove`] runs it before any SO call.
pub fn check_remove_confirmation(name: &str, typed: &str) -> Result<(), AccountError> {
    if typed == name {
        Ok(())
    } else {
        Err(AccountError::ConfirmationMismatch {
            expected: name.to_string(),
        })
    }
}

/// The text to show when a dispatch fails (ACCT-010). SO's `UNAVAILABLE` becomes
/// `only reserved accounts available` when every enabled account is reserved for the
/// orchestrator; any other error keeps SO's own message.
pub fn explain_unavailable(err: &SoError, accounts: &AccountsView) -> String {
    if err.is_unavailable() {
        let enabled: Vec<&AccountRow> = accounts.rows.iter().filter(|r| !r.disabled).collect();
        if !enabled.is_empty() && enabled.iter().all(|r| r.reserved) {
            return "only reserved accounts available".to_string();
        }
    }
    match err {
        SoError::Rpc { message, .. } => message.clone(),
        other => other.to_string(),
    }
}
