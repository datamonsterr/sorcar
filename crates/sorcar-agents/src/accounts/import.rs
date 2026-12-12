//! Import scan (ACCT-014): existing signed-in credential homes (`~/.codex`, `~/.claude`, Orca
//! managed homes, ...) are offered, and accepting one links it as an SO account.
//!
//! The scan is SO's own (`so_accounts::scan_new_report`, as in `so account import --scan`):
//! it only looks for the usual auth files and reads identity hints to tell duplicates apart.
//! Nothing it reads is returned here, and importing links the home through `account_add`
//! with `home` set, so no credential is ever copied.

use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use so_accounts::{HostEnv, scan_new_report};
use so_core::{Harness, Paths, Platform};

use super::rows::AccountRow;
use super::service::{AccountError, AccountService};
use so_core::proto::AccountAddParams;

/// The scan itself, without SO: `paths` is SO's config directory (to tell accounts it already
/// has), `home_dir` the user's home, `path_var` the `PATH` for SO's Orca CLI lookup. Only
/// paths and names come back; no credential file is read into the result (ACCT-004).
pub fn scan_homes(
    paths: &Paths,
    home_dir: &Path,
    path_var: Option<String>,
) -> Result<ImportScan, AccountError> {
    let host = HostEnv {
        home: home_dir.to_path_buf(),
        path_var,
        platform: Platform::current(),
    };
    let report = scan_new_report(paths, &host).map_err(|e| AccountError::Scan(e.to_string()))?;
    Ok(ImportScan {
        logins: report
            .candidates
            .into_iter()
            .map(|c| ImportableLogin {
                name: c.name,
                harness: c.harness,
                home: c.home,
            })
            .collect(),
        duplicates: report
            .duplicates
            .into_iter()
            .map(|d| ImportDuplicate {
                name: d.name,
                harness: d.harness,
                current_home: d.current_home,
                found_home: d.orca_home,
            })
            .collect(),
    })
}

/// A signed-in login that is not an SO account yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportableLogin {
    /// The account name SO suggests, for example `codex-acc1`.
    pub name: String,
    /// Harness of the login.
    pub harness: Harness,
    /// The credential home that would be linked.
    pub home: PathBuf,
}

/// An existing SO account that already uses the same login as a discovered home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDuplicate {
    /// The SO account.
    pub name: String,
    /// Its harness.
    pub harness: Harness,
    /// The home the SO account uses now.
    pub current_home: PathBuf,
    /// The discovered home with the same login.
    pub found_home: PathBuf,
}

/// Result of an import scan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportScan {
    /// Logins that can be imported.
    pub logins: Vec<ImportableLogin>,
    /// Logins SO already has under another account.
    pub duplicates: Vec<ImportDuplicate>,
}

impl AccountService {
    /// Scans `home_dir` (the user's home) for importable logins (ACCT-014). `PATH` from the
    /// service options lets SO ask the Orca CLI for its managed accounts, as SO does.
    pub async fn import_scan(&self, home_dir: &Path) -> Result<ImportScan, AccountError> {
        let paths = self.conn.config().paths.clone();
        let home = home_dir.to_path_buf();
        let path_var = self
            .options
            .path_var
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        tokio::task::spawn_blocking(move || scan_homes(&paths, &home, path_var))
            .await
            .map_err(|e| AccountError::Scan(e.to_string()))?
    }

    /// Scans the home directory from the service options (`$HOME`).
    pub async fn import_scan_default(&self) -> Result<ImportScan, AccountError> {
        let home = self
            .options
            .home
            .clone()
            .ok_or_else(|| AccountError::Scan("no home directory".into()))?;
        self.import_scan(&home).await
    }

    /// Links `login` as an SO account: `account_add` with `home` set to its credential
    /// home. Nothing is copied.
    pub async fn import(&self, login: &ImportableLogin) -> Result<AccountRow, AccountError> {
        let view = self
            .conn
            .account_add(AccountAddParams {
                name: login.name.clone(),
                harness: login.harness,
                home: Some(login.home.to_string_lossy().into_owned()),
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
}
